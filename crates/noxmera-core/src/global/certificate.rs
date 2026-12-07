//! Prove ownership with Mojang's signed player certificate. Only public data and
//! a domain-separated signature leave the client; bearer/private keys stay here.
use crate::{accounts::MinecraftProfile, network};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde::Deserialize;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Certificate {
    key_pair: KeyPair,
    public_key_signature_v2: String,
    expires_at: String,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct KeyPair {
    public_key: String,
    private_key: String,
}
#[derive(Deserialize)]
struct PublicProfile {
    properties: Vec<Property>,
}
#[derive(Deserialize)]
struct Property {
    name: String,
    value: String,
    signature: Option<String>,
}
fn pem(value: &str) -> Result<Vec<u8>, String> {
    if value.len() > 16384 {
        return Err("Minecraft certificate key is too large".into());
    }
    let encoded = value
        .lines()
        .filter(|line| !line.starts_with("-----"))
        .collect::<String>();
    STANDARD
        .decode(encoded)
        .map_err(|_| "Invalid Minecraft certificate key".into())
}
/// Mojang serves the same profile from the session server about once per minute
/// per IP. Minecraft asks for it at startup to load the player's own skin, so a
/// launcher lookup just before launching leaves the game without its skin (429).
const PROFILE_QUOTA_SECS: u64 = 60;
/// The Worker accepts a signed profile up to 24 h old; reuse it well inside that.
const SIGNED_PROFILE_REUSE_MS: u64 = 20 * 3600 * 1000;
static LAST_PROFILE_LOOKUP: std::sync::Mutex<Option<(String, std::time::Instant)>> =
    std::sync::Mutex::new(None);

/// How long a launch should wait so Minecraft's own profile request is not
/// rate limited by a lookup this launcher made for the same UUID.
pub(crate) fn profile_quota_wait(uuid: &str) -> std::time::Duration {
    let last = LAST_PROFILE_LOOKUP
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    match last.as_ref() {
        Some((seen, at)) if seen.eq_ignore_ascii_case(&uuid.replace('-', "")) => {
            std::time::Duration::from_secs(PROFILE_QUOTA_SECS).saturating_sub(at.elapsed())
        }
        _ => std::time::Duration::ZERO,
    }
}

#[derive(serde::Serialize, Deserialize)]
struct CachedProfile {
    uuid: String,
    value: String,
    signature: String,
}
fn signed_timestamp_ms(value: &str) -> Option<u64> {
    #[derive(Deserialize)]
    struct Textures {
        timestamp: u64,
    }
    let bytes = STANDARD.decode(value).ok()?;
    serde_json::from_slice::<Textures>(&bytes)
        .ok()
        .map(|t| t.timestamp)
}
fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}
/// A cached signed `textures` property for `uuid` that is still fresh enough.
fn cached_profile(path: &std::path::Path, uuid: &str, max_age_ms: u64) -> Option<Property> {
    let bytes = crate::instance_files::read(path, 16384).ok()??;
    let cached: CachedProfile = serde_json::from_slice(&bytes).ok()?;
    let timestamp = signed_timestamp_ms(&cached.value)?;
    let now = now_ms();
    (cached.uuid == uuid && timestamp <= now + 60_000 && now.saturating_sub(timestamp) < max_age_ms)
        .then_some(Property {
            name: "textures".into(),
            value: cached.value,
            signature: Some(cached.signature),
        })
}
fn save_profile(path: &std::path::Path, uuid: &str, property: &Property) {
    let Some(signature) = &property.signature else {
        return;
    };
    let cached = CachedProfile {
        uuid: uuid.into(),
        value: property.value.clone(),
        signature: signature.clone(),
    };
    let Ok(bytes) = serde_json::to_vec(&cached) else {
        return;
    };
    let before = crate::instance_files::read(path, 16384).ok().flatten();
    // Only a cache: a failure just means the next login asks Mojang again.
    if let Err(error) = crate::instance_files::replace(path, &bytes, before.as_deref(), 16384) {
        log::warn!("Global Minecraft profile cache not saved: {error}");
    }
}

async fn signed_profile(http: &reqwest::Client, url: &str) -> Result<PublicProfile, String> {
    for attempt in 0..3 {
        let result = network::response_with_status(
            http.get(url).timeout(std::time::Duration::from_secs(20)),
            16384,
        )
        .await;
        let error = match result {
            Ok((status, bytes)) if status.is_success() => {
                return serde_json::from_slice(&bytes)
                    .map_err(|_| "Invalid signed Minecraft profile".into());
            }
            Ok((status, _)) => {
                // Retrying a 429 only extends Mojang's rate limit (and the game's).
                let retry = matches!(status.as_u16(), 403 | 408 | 500 | 502 | 503 | 504);
                let error = format!("Signed Minecraft profile returned HTTP {}", status.as_u16());
                if !retry || attempt == 2 {
                    return Err(error);
                }
                error
            }
            Err(_) => {
                if attempt == 2 {
                    return Err("Could not fetch the signed Minecraft profile".into());
                }
                "Could not fetch the signed Minecraft profile".into()
            }
        };
        log::warn!(
            "Global Minecraft profile lookup: {error}; retry {}/2",
            attempt + 1
        );
        tokio::time::sleep(std::time::Duration::from_millis(500 * (attempt + 1))).await;
    }
    unreachable!("bounded profile retries return on the final attempt")
}
pub(super) async fn proof(
    http: &reqwest::Client,
    profile: &MinecraftProfile,
    origin: &str,
    id: &str,
    profile_cache: &std::path::Path,
) -> Result<serde_json::Value, String> {
    let uuid = super::uuid(&profile.uuid)?;
    let (status, bytes) = network::response_with_status(
        http.post("https://api.minecraftservices.com/player/certificates")
            .bearer_auth(&profile.access_token)
            .timeout(std::time::Duration::from_secs(20)),
        49152,
    )
    .await
    .map_err(|_| "Could not request the Minecraft certificate")?;
    if !status.is_success() {
        return Err("Minecraft could not issue a Global certificate; check your session and multiplayer permissions".into());
    }
    let certificate: Certificate =
        serde_json::from_slice(&bytes).map_err(|_| "Invalid Minecraft certificate response")?;
    // The signed profile is public and the Worker verifies Mojang's signature and
    // timestamp, so a recent copy is reused instead of asking the session server on
    // every launcher start (that request also rate limits the game's skin lookup).
    let signed = match cached_profile(profile_cache, &uuid, SIGNED_PROFILE_REUSE_MS) {
        Some(cached) => cached,
        None => {
            *LAST_PROFILE_LOOKUP
                .lock()
                .unwrap_or_else(|e| e.into_inner()) =
                Some((uuid.clone(), std::time::Instant::now()));
            // Bounded retries cover transient gateway failures without accepting
            // unsigned data or changing certificate/UUID/nonce validation in the Worker.
            let fetched = signed_profile(
                http,
                &format!(
                    "https://sessionserver.mojang.com/session/minecraft/profile/{uuid}?unsigned=false"
                ),
            )
            .await
            .and_then(|public| {
                public
                    .properties
                    .into_iter()
                    .find(|p| p.name == "textures" && p.signature.is_some())
                    .ok_or_else(|| "Minecraft did not return a signed profile".to_owned())
            });
            match fetched {
                Ok(property) => {
                    save_profile(profile_cache, &uuid, &property);
                    property
                }
                // Rate limited or offline: an older copy still inside the Worker's window.
                Err(error) => {
                    cached_profile(profile_cache, &uuid, 23 * 3600 * 1000).ok_or(error)?
                }
            }
        }
    };
    let data = format!("Noxmera Global certificate v1\n{origin}\n{id}\n{uuid}");
    let id = id.to_owned();
    let packet = tokio::task::spawn_blocking(move || {
        let public_der = pem(&certificate.key_pair.public_key)?;
        let mut private_der = pem(&certificate.key_pair.private_key)?;
        let key = ring::signature::RsaKeyPair::from_pkcs8(&private_der).map_err(|_| "Invalid Minecraft private certificate key")?;
        private_der.fill(0);
        let mut signature = vec![0; key.public().modulus_len()];
        key.sign(&ring::signature::RSA_PKCS1_SHA256, &ring::rand::SystemRandom::new(), data.as_bytes(), &mut signature).map_err(|_| "Could not sign the Global certificate proof")?;
        Ok::<_, String>(serde_json::json!({
            "id": id,
            "certificate": {"public_key": STANDARD.encode(public_der), "signature": certificate.public_key_signature_v2, "expires": certificate.expires_at},
            "signature": STANDARD.encode(signature),
            "profile": {"value": signed.value, "signature": signed.signature},
        }))
    }).await.map_err(|_| "Could not prepare the Minecraft certificate proof")??;
    Ok(packet)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn temporary_profile_gateways_retry_but_denials_and_bad_profiles_do_not() {
        let (url, count, task) = super::super::http_test::responses(vec![
            (504, "{}"),
            (503, "{}"),
            (200, r#"{"properties":[]}"#),
        ])
        .await;
        assert!(
            signed_profile(&reqwest::Client::new(), &url)
                .await
                .unwrap()
                .properties
                .is_empty()
        );
        task.await.unwrap();
        assert_eq!(count.load(std::sync::atomic::Ordering::SeqCst), 3);
        for (status, body) in [(401, "{}"), (429, "{}"), (200, "not-json")] {
            let (url, count, task) = super::super::http_test::responses(vec![(status, body)]).await;
            assert!(signed_profile(&reqwest::Client::new(), &url).await.is_err());
            task.await.unwrap();
            assert_eq!(count.load(std::sync::atomic::Ordering::SeqCst), 1);
        }
    }
    fn textures(timestamp: u64) -> String {
        STANDARD.encode(format!(
            r#"{{"timestamp":{timestamp},"profileId":"{UUID}","profileName":"Test"}}"#
        ))
    }
    const UUID: &str = "0123456789abcdef0123456789abcdef";
    #[test]
    fn signed_profile_cache_is_reused_only_for_the_same_fresh_uuid() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("global-signed-profile.json");
        assert!(cached_profile(&path, UUID, SIGNED_PROFILE_REUSE_MS).is_none());
        let fresh = Property {
            name: "textures".into(),
            value: textures(now_ms() - 3600 * 1000),
            signature: Some("sig".into()),
        };
        save_profile(&path, UUID, &fresh);
        let reused = cached_profile(&path, UUID, SIGNED_PROFILE_REUSE_MS).unwrap();
        assert_eq!(
            (reused.value, reused.signature),
            (fresh.value, fresh.signature)
        );
        assert!(cached_profile(&path, &"f".repeat(32), SIGNED_PROFILE_REUSE_MS).is_none());
        for timestamp in [now_ms() - 21 * 3600 * 1000, now_ms() + 3600 * 1000] {
            let stale = Property {
                name: "textures".into(),
                value: textures(timestamp),
                signature: Some("sig".into()),
            };
            save_profile(&path, UUID, &stale);
            assert!(cached_profile(&path, UUID, SIGNED_PROFILE_REUSE_MS).is_none());
        }
        // Inside the Worker's 24 h window it is still a fallback when Mojang refuses.
        assert!(cached_profile(&path, UUID, 23 * 3600 * 1000).is_none());
        let older = Property {
            name: "textures".into(),
            value: textures(now_ms() - 21 * 3600 * 1000),
            signature: Some("sig".into()),
        };
        save_profile(&path, UUID, &older);
        assert!(cached_profile(&path, UUID, 23 * 3600 * 1000).is_some());
    }
    #[test]
    fn launch_waits_only_after_a_recent_lookup_of_the_same_profile() {
        let dashed = "01234567-89ab-cdef-0123-456789abcdef";
        *LAST_PROFILE_LOOKUP.lock().unwrap() = Some((UUID.into(), std::time::Instant::now()));
        let wait = profile_quota_wait(dashed);
        assert!(
            wait > std::time::Duration::from_secs(55) && wait <= std::time::Duration::from_secs(60)
        );
        assert!(profile_quota_wait(&"f".repeat(32)).is_zero());
        *LAST_PROFILE_LOOKUP.lock().unwrap() = Some((
            UUID.into(),
            std::time::Instant::now() - std::time::Duration::from_secs(61),
        ));
        assert!(profile_quota_wait(UUID).is_zero());
        *LAST_PROFILE_LOOKUP.lock().unwrap() = None;
    }
}
