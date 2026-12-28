//! Downloads what a Minecraft version and its loader need before starting.
use super::{Progress, arguments::*, models::*, progress::Stage};
use crate::{Instance, LauncherPaths, network, storage::safe_relative};
use std::{
    fs::File,
    io::Read,
    path::{Path, PathBuf},
    process::Stdio,
};
const JSON_LIMIT: usize = 2 * 1024 * 1024;
pub async fn vanilla(
    paths: &LauncherPaths,
    version: &str,
    progress: &Progress,
) -> Result<VersionDetails, String> {
    crate::storage::validate_portable_name(version)?;
    let path = safe_relative(paths.root(), &format!("versions/{version}/{version}.json"))?;
    if !path.is_file() {
        progress("Descargando metadatos de Minecraft…");
        let entry = crate::minecraft::all_versions()
            .await?
            .into_iter()
            .find(|entry| entry.id == version)
            .ok_or("Minecraft no aparece en el catálogo oficial")?;
        let bytes = network::get_bytes(&entry.url, JSON_LIMIT).await?;
        let _: VersionDetails =
            serde_json::from_slice(&bytes).map_err(|_| "Metadatos Minecraft inválidos")?;
        write_atomic(path.clone(), bytes).await?;
    }
    read_json(&path, JSON_LIMIT).await
}
pub async fn client(
    paths: &LauncherPaths,
    version: &str,
    details: &VersionDetails,
    progress: &Progress,
) -> Result<PathBuf, String> {
    let path = safe_relative(paths.root(), &format!("versions/{version}/{version}.jar"))?;
    let download = &details
        .downloads
        .as_ref()
        .ok_or("Falta la descarga del cliente en el manifiesto")?
        .client;
    progress("Preparando el cliente de Minecraft…");
    ensure(
        &download.url,
        path.clone(),
        download.sha1.clone(),
        download.size,
    )
    .await?;
    Ok(path)
}
#[path = "install/libraries.rs"]
mod library_downloads;
pub(super) use super::assets::prepare as assets;
pub use library_downloads::prepare as libraries;
pub async fn loader(
    paths: &LauncherPaths,
    instance: &Instance,
    java: &Path,
    progress: &Progress,
) -> Result<Option<VersionDetails>, String> {
    let kind = instance
        .loader
        .as_deref()
        .unwrap_or("vanilla")
        .to_ascii_lowercase();
    if kind == "vanilla" {
        return Ok(None);
    }
    let version = instance
        .loader_version
        .as_deref()
        .ok_or("Falta la versión del modloader")?;
    crate::storage::validate_portable_name(version)?;
    if version == "latest" {
        return Err("Elige una versión concreta del modloader en la instancia".into());
    }
    let profile = safe_relative(
        paths.root(),
        &format!(
            "versions/{}/{}-{}-{}.json",
            instance.version, kind, instance.version, version
        ),
    )?;
    if profile.is_file() {
        return read_json(&profile, JSON_LIMIT).await.map(Some);
    }
    progress(&format!("Preparando {} {}…", kind, version));
    match kind.as_str() {
        "fabric" | "quilt" => {
            let base = if kind == "fabric" {
                "https://meta.fabricmc.net/v2"
            } else {
                "https://meta.quiltmc.org/v3"
            };
            let url = format!(
                "{base}/versions/loader/{}/{version}/profile/json",
                instance.version
            );
            let bytes = network::get_bytes(&url, JSON_LIMIT).await?;
            let details =
                serde_json::from_slice(&bytes).map_err(|_| "Perfil del loader inválido")?;
            write_atomic(profile, bytes).await?;
            Ok(Some(details))
        }
        "forge" | "neoforge" => {
            let (base, group, artifact, coordinates) = if kind == "forge" {
                (
                    "https://maven.minecraftforge.net",
                    "net/minecraftforge",
                    "forge",
                    forge_coordinates(&instance.version, version),
                )
            } else if instance.version == "1.20.1" {
                (
                    "https://maven.neoforged.net/releases",
                    "net/neoforged",
                    "forge",
                    vec![format!("1.20.1-{version}")],
                )
            } else {
                (
                    "https://maven.neoforged.net/releases",
                    "net/neoforged",
                    "neoforge",
                    vec![version.to_owned()],
                )
            };
            let installer = safe_relative(
                paths.root(),
                &format!(
                    "installers/{kind}-{}-{version}/installer.jar",
                    instance.version
                ),
            )?;
            // The first coordinate that exists wins; only a 404 moves to the next.
            let mut found = None;
            for coordinate in coordinates {
                let url = format!(
                    "{base}/{group}/{artifact}/{coordinate}/{artifact}-{coordinate}-installer.jar"
                );
                let (status, body) = network::get_with_status(
                    &format!("{url}.sha1"),
                    // Room for an HTML 404 page; a valid checksum is checked below.
                    16 * 1024,
                )
                .await?;
                if status == reqwest::StatusCode::NOT_FOUND {
                    continue;
                }
                if !status.is_success() {
                    return Err(format!(
                        "No se pudo descargar el instalador de {kind} (HTTP {})",
                        status.as_u16()
                    ));
                }
                found = Some((coordinate, url, body));
                break;
            }
            let (coordinate, url, sha) = found.ok_or_else(|| {
                format!(
                    "{kind} {version} no existe para Minecraft {}",
                    instance.version
                )
            })?;
            let sha = String::from_utf8(sha)
                .map_err(|_| "Checksum del instalador inválido")?
                .trim()
                .to_owned();
            if sha.len() != 40 || !sha.bytes().all(|b| b.is_ascii_hexdigit()) {
                return Err("Checksum del instalador inválido".into());
            }
            ensure(&url, installer.clone(), Some(sha), None).await?;
            let read = installer.clone();
            let libraries = paths.root().join("libraries");
            let minecraft = instance.version.clone();
            let expected = format!("net.minecraftforge:forge:{coordinate}");
            let prepared = tokio::task::spawn_blocking(move || {
                super::legacy::prepare_installer(&read, &libraries, &minecraft, &expected)
            })
            .await
            .map_err(|_| "No se pudo leer el instalador")??;
            let bytes = prepared.bytes;
            let details: VersionDetails =
                serde_json::from_slice(&bytes).map_err(|_| "Perfil del instalador inválido")?;
            if prepared.legacy {
                // Old installers embed their universal JAR and have no processors.
                // Install it without starting their obsolete graphical installer.
                write_atomic(profile, bytes).await?;
                return Ok(Some(details));
            }
            let profiles = safe_relative(paths.root(), "launcher_profiles.json")?;
            if !profiles.is_file() {
                write_atomic(profiles, b"{\"profiles\":{}}".to_vec()).await?;
            }
            progress(&format!("Ejecutando instalador de {}…", kind));
            let root = paths.root().to_path_buf();
            let java = java.to_path_buf();
            let log_path = installer.with_extension("log");
            let log = tokio::task::spawn_blocking(move || {
                File::create(log_path).map_err(|e| e.to_string())
            })
            .await
            .map_err(|_| "No se pudo abrir el log del instalador")??;
            let mut command = tokio::process::Command::new(java);
            command
                .current_dir(&root)
                .arg("-Djava.awt.headless=true")
                .arg("-jar")
                .arg(&installer)
                .arg("--installClient")
                .arg(&root)
                .stdin(Stdio::null())
                .stdout(log.try_clone().map_err(|e| e.to_string())?)
                .stderr(log)
                .kill_on_drop(true);
            #[cfg(target_os = "windows")]
            command.creation_flags(0x08000000);
            let status =
                tokio::time::timeout(std::time::Duration::from_secs(15 * 60), command.status())
                    .await
                    .map_err(|_| "El instalador superó el tiempo máximo de 15 minutos")?
                    .map_err(|e| e.to_string())?;
            if !status.success() {
                return Err(format!(
                    "El instalador de {kind} falló. Revisa su archivo installer.log"
                ));
            }
            write_atomic(profile, bytes).await?;
            Ok(Some(details))
        }
        _ => Err("Modloader desconocido".into()),
    }
}
pub async fn read_json<T: serde::de::DeserializeOwned + Send + 'static>(
    path: &Path,
    limit: usize,
) -> Result<T, String> {
    let path = path.to_path_buf();
    tokio::task::spawn_blocking(move || {
        let mut bytes = Vec::new();
        File::open(path)
            .map_err(|e| e.to_string())?
            .take(limit as u64 + 1)
            .read_to_end(&mut bytes)
            .map_err(|e| e.to_string())?;
        if bytes.len() > limit {
            return Err("JSON demasiado grande".into());
        }
        serde_json::from_slice(&bytes).map_err(|_| "Archivo JSON inválido".into())
    })
    .await
    .map_err(|_| "No se pudo leer el archivo")?
}
async fn write_atomic(path: PathBuf, bytes: Vec<u8>) -> Result<(), String> {
    tokio::task::spawn_blocking(move || {
        use std::io::Write;
        let parent = path.parent().ok_or("Ruta inválida")?;
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        let mut file = tempfile::NamedTempFile::new_in(parent).map_err(|e| e.to_string())?;
        file.write_all(&bytes).map_err(|e| e.to_string())?;
        file.persist(path).map_err(|e| e.to_string())?;
        Ok(())
    })
    .await
    .map_err(|_| "No se pudo guardar el archivo")?
}
pub async fn ensure(
    url: &str,
    path: PathBuf,
    sha: Option<String>,
    size: Option<u64>,
) -> Result<(), String> {
    ensure_bounded(url, path, sha, size, 512 * 1024 * 1024).await
}
pub(super) async fn ensure_bounded(
    url: &str,
    path: PathBuf,
    sha: Option<String>,
    size: Option<u64>,
    maximum: u64,
) -> Result<(), String> {
    if size.is_some_and(|size| size > maximum) {
        return Err("La descarga supera el límite permitido".into());
    }
    let check = path.clone();
    let expected = sha.clone();
    let valid = tokio::task::spawn_blocking(move || {
        use sha1::{Digest, Sha1};
        let Ok(mut file) = File::open(check) else {
            return false;
        };
        let Ok(metadata) = file.metadata() else {
            return false;
        };
        if metadata.len() == 0
            || metadata.len() > maximum
            || size.is_some_and(|size| metadata.len() != size)
        {
            return false;
        }
        if let Some(expected) = expected {
            let mut hash = Sha1::new();
            let mut buffer = [0; 64 * 1024];
            loop {
                match file.read(&mut buffer) {
                    Ok(0) => break,
                    Ok(count) => {
                        hash.update(&buffer[..count]);
                    }
                    Err(_) => return false,
                }
            }
            hex::encode(hash.finalize()).eq_ignore_ascii_case(&expected)
        } else {
            true
        }
    })
    .await
    .map_err(|_| "Verificación de archivo interrumpida")?;
    if !valid {
        network::download_bounded(network::client(), url, &path, sha.as_deref(), size, maximum)
            .await?;
    }
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Cursor, Write};
    #[tokio::test]
    async fn assets_report_each_verified_file_and_drain_the_last_three() {
        use sha1::{Digest, Sha1};
        let root = tempfile::tempdir().unwrap();
        let paths = LauncherPaths::new(root.path());
        let mut objects = serde_json::Map::new();
        for number in 0..103 {
            let bytes = format!("resource-{number}").into_bytes();
            let hash = hex::encode(Sha1::digest(&bytes));
            let file = root
                .path()
                .join(format!("assets/objects/{}/{hash}", &hash[..2]));
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, &bytes).unwrap();
            objects.insert(
                format!("textures/{number}.png"),
                serde_json::json!({"hash":hash,"size":bytes.len()}),
            );
        }
        let index = root.path().join("assets/indexes/fixture.json");
        std::fs::create_dir_all(index.parent().unwrap()).unwrap();
        std::fs::write(
            index,
            serde_json::to_vec(&serde_json::json!({"objects":objects})).unwrap(),
        )
        .unwrap();
        let details = serde_json::from_value(serde_json::json!({"mainClass":"Fixture","libraries":[],"assetIndex":{"id":"fixture","url":"http://127.0.0.1:1/unreachable"}})).unwrap();
        let events = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let capture = events.clone();
        let callback: super::super::PreparationCallback =
            std::sync::Arc::new(move |value| capture.lock().unwrap().push(value));
        assets(
            &paths,
            &details,
            root.path(),
            &Stage::new(&callback, 0.5, 0.95),
        )
        .await
        .unwrap();
        let counts: Vec<_> = events
            .lock()
            .unwrap()
            .iter()
            .filter_map(|value| value.completed)
            .collect();
        assert_eq!(
            counts,
            (0..=103).map(|done| (done, 103)).collect::<Vec<_>>()
        );
    }
    #[tokio::test]
    async fn classifier_only_libraries_download_natives_without_inventing_classpath_artifacts() {
        use sha1::{Digest, Sha1};
        use std::net::TcpListener;
        let root = tempfile::tempdir().unwrap();
        let paths = LauncherPaths::new(root.path());
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        zip.start_file("libfixture.dylib", zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(b"native-fixture").unwrap();
        let native = zip.finish().unwrap().into_inner();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let os = match std::env::consts::OS {
            "macos" => "osx",
            "windows" => "windows",
            _ => "linux",
        };
        let details: VersionDetails = serde_json::from_value(serde_json::json!({
            "mainClass":"Fixture",
            "libraries":[
                {"name":"fixture:main:1", "url":format!("{base}/")},
                {"name":"org.lwjgl.lwjgl:lwjgl-platform:2.9.0",
                 "downloads":{"classifiers":{
                     format!("natives-{os}"):{"path":"fixture/native.jar", "url":format!("{base}/native"),
                         "sha1":hex::encode(Sha1::digest(&native)), "size":native.len()},
                     "natives-other":{"path":"fixture/wrong.jar", "url":format!("{base}/wrong")}
                 }}
                }
            ]
        })).unwrap();
        let server = std::thread::spawn(move || {
            listener.set_nonblocking(true).unwrap();
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
            for _ in 0..2 {
                let mut stream = loop {
                    assert!(
                        std::time::Instant::now() < deadline,
                        "fixture server timed out"
                    );
                    match listener.accept() {
                        Ok((stream, _)) => break stream,
                        Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                            std::thread::sleep(std::time::Duration::from_millis(5))
                        }
                        Err(error) => panic!("{error}"),
                    }
                };
                stream.set_nonblocking(false).unwrap();
                stream
                    .set_read_timeout(Some(std::time::Duration::from_secs(5)))
                    .unwrap();
                let mut request = Vec::new();
                let mut byte = [0];
                while !request.ends_with(b"\r\n\r\n") {
                    stream.read_exact(&mut byte).unwrap();
                    request.push(byte[0]);
                }
                let request = String::from_utf8(request).unwrap();
                let body: &[u8] = if request.starts_with("GET /fixture/main/1/main-1.jar ") {
                    b"main-fixture"
                } else {
                    assert!(request.starts_with("GET /native "), "{request}");
                    &native
                };
                write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                )
                .unwrap();
                stream.write_all(body).unwrap();
            }
        });
        let callback: super::super::PreparationCallback = std::sync::Arc::new(|_| {});
        let progress = Stage::new(&callback, 0., 1.);
        let classpath = libraries(&paths, &details, "x86_64", &progress)
            .await
            .unwrap();
        assert_eq!(
            classpath,
            [root.path().join("libraries/fixture/main/1/main-1.jar")]
        );
        assert!(root.path().join("libraries/fixture/native.jar").is_file());
        assert!(!root.path().join("libraries/fixture/wrong.jar").exists());
        assert!(!root.path().join("libraries/org").exists());
        let output = root.path().join("extracted");
        std::fs::create_dir(&output).unwrap();
        super::super::extract_natives(&paths, &details, "x86_64", &output).unwrap();
        assert_eq!(
            std::fs::read(output.join("libfixture.dylib")).unwrap(),
            b"native-fixture"
        );
        server.join().unwrap();
    }
}

/// Maven coordinates to try for a Forge version. Modpacks (Modrinth, CurseForge)
/// write old versions without the branch suffix that Forge's own coordinate
/// carries for some Minecraft releases: "11.15.1.2318" is published as
/// "1.8.9-11.15.1.2318-1.8.9". The exact form goes first.
fn forge_coordinates(minecraft: &str, version: &str) -> Vec<String> {
    let exact = format!("{minecraft}-{version}");
    let suffix = format!("-{minecraft}");
    if version.ends_with(&suffix) {
        vec![exact]
    } else {
        vec![exact.clone(), format!("{exact}{suffix}")]
    }
}

#[cfg(test)]
mod forge_coordinate_tests {
    use super::forge_coordinates;

    #[test]
    fn short_modpack_versions_also_try_forges_branch_suffix() {
        assert_eq!(
            forge_coordinates("1.8.9", "11.15.1.2318"),
            ["1.8.9-11.15.1.2318", "1.8.9-11.15.1.2318-1.8.9"]
        );
        assert_eq!(
            forge_coordinates("1.8.9", "11.15.1.2318-1.8.9"),
            ["1.8.9-11.15.1.2318-1.8.9"]
        );
        assert_eq!(
            forge_coordinates("1.20.1", "47.4.0"),
            ["1.20.1-47.4.0", "1.20.1-47.4.0-1.20.1"]
        );
    }
}

#[cfg(test)]
mod forge_live_tests {
    /// Real download from Forge's Maven into a temporary folder; no Java or game.
    #[tokio::test]
    #[ignore = "network: downloads the Forge 1.8.9 installer"]
    async fn modpack_style_forge_1_8_9_version_prepares_from_the_suffixed_coordinate() {
        let root = tempfile::tempdir().unwrap();
        let paths = crate::LauncherPaths::new(root.path());
        let mut instance = crate::Instance::new("Pack".into(), "1.8.9".into());
        instance.loader = Some("forge".into());
        instance.loader_version = Some("11.15.1.2318".into());
        let progress: super::Progress = std::sync::Arc::new(|_| {});
        let details = super::loader(&paths, &instance, std::path::Path::new("java"), &progress)
            .await
            .unwrap();
        assert!(details.is_some());
        assert!(
            root.path()
                .join("versions/1.8.9/forge-1.8.9-11.15.1.2318.json")
                .is_file()
        );
    }
}
