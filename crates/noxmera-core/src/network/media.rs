//! Unauthenticated public README media, independent of provider/API credentials.
use reqwest::{Client, Url, redirect::Policy};
use std::{net::IpAddr, time::Duration};

pub fn media_url(value: &str) -> Option<String> {
    let mut url = Url::parse(value.trim()).ok()?;
    let host = url.host_str()?;
    if url.scheme() != "https"
        || !url.username().is_empty()
        || url.password().is_some()
        || url.port_or_known_default() != Some(443)
        || !host.contains('.')
        || host.parse::<IpAddr>().is_ok()
        || host.starts_with('[')
        || [".localhost", ".local", ".internal", ".lan"]
            .iter()
            .any(|suffix| host.ends_with(suffix))
    {
        return None;
    }
    url.set_fragment(None);
    Some(url.into())
}
fn public_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => {
            !ip.is_private()
                && !ip.is_loopback()
                && !ip.is_link_local()
                && !ip.is_unspecified()
                && !ip.is_broadcast()
                && !ip.is_documentation()
                && !ip.is_multicast()
                && ip.octets()[0] != 0
                && ip.octets()[0] < 240
                && !(ip.octets()[0] == 100 && (64..128).contains(&ip.octets()[1]))
        }
        IpAddr::V6(ip) => ip.to_ipv4_mapped().map_or_else(
            || {
                !ip.is_loopback()
                    && !ip.is_unspecified()
                    && !ip.is_multicast()
                    && !ip.is_unique_local()
                    && !ip.is_unicast_link_local()
                    && (ip.segments()[0] & 0xe000) == 0x2000
            },
            |ip| public_ip(IpAddr::V4(ip)),
        ),
    }
}
pub async fn public_image_bytes(value: &str, limit: usize) -> Result<Vec<u8>, String> {
    let mut value = value.to_owned();
    for _ in 0..5 {
        let normalized = media_url(&value).ok_or("Invalid image URL")?;
        let url = Url::parse(&normalized).map_err(|_| "Invalid image URL")?;
        let host = url.host_str().ok_or("Missing image host")?;
        let addresses =
            tokio::time::timeout(Duration::from_secs(5), tokio::net::lookup_host((host, 443)))
                .await
                .map_err(|_| "Image host timed out")?
                .map_err(|_| "Image host unavailable")?
                .take(16)
                .collect::<Vec<_>>();
        if addresses.is_empty() || addresses.iter().any(|address| !public_ip(address.ip())) {
            return Err("Image host is not public".into());
        }
        // Pin the validated addresses for this hop, including after redirects.
        let client = Client::builder()
            .no_proxy()
            .redirect(Policy::none())
            .resolve_to_addrs(host, &addresses)
            .user_agent(concat!("NoxmeraLauncher/", env!("CARGO_PKG_VERSION")))
            .timeout(Duration::from_secs(15))
            .build()
            .map_err(|_| "Image client unavailable")?;
        let mut response = client
            .get(url.clone())
            .send()
            .await
            .map_err(|_| "Image unavailable")?;
        if response.status().is_redirection() {
            let location = response
                .headers()
                .get(reqwest::header::LOCATION)
                .and_then(|v| v.to_str().ok())
                .ok_or("Invalid image redirect")?;
            value = url
                .join(location)
                .map_err(|_| "Invalid image redirect")?
                .into();
            continue;
        }
        if !response.status().is_success() {
            return Err("Image unavailable".into());
        }
        if response
            .content_length()
            .is_some_and(|size| size > limit as u64)
        {
            return Err("Image too large".into());
        }
        let mut bytes = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(|_| "Image interrupted")? {
            if chunk.len() > limit.saturating_sub(bytes.len()) {
                return Err("Image too large".into());
            }
            bytes.extend_from_slice(&chunk);
        }
        return Ok(bytes);
    }
    Err("Too many image redirects".into())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn media_requests_require_public_https_without_credentials_or_local_redirects() {
        for value in [
            "file:///secret",
            "data:image/png;base64,x",
            "http://example.com/a",
            "https://localhost/a",
            "https://127.0.0.1/a",
            "https://[::1]/a",
            "https://host.local/a",
            "https://user:pass@example.com/a",
            "https://example.com:444/a",
        ] {
            assert!(media_url(value).is_none(), "{value}");
        }
        assert_eq!(
            media_url("https://cdn.modrinth.com/a.png#preview").unwrap(),
            "https://cdn.modrinth.com/a.png"
        );
        for ip in [
            "127.0.0.1",
            "10.0.0.1",
            "192.168.0.1",
            "169.254.169.254",
            "100.64.0.1",
            "::1",
            "fc00::1",
            "fe80::1",
            "::ffff:127.0.0.1",
        ] {
            assert!(!public_ip(ip.parse().unwrap()), "{ip}");
        }
        assert!(public_ip("1.1.1.1".parse().unwrap()));
        assert!(public_ip("2606:4700::1111".parse().unwrap()));
    }
}
