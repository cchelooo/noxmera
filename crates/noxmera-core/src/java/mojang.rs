//! Mojang's runtime index and content-addressed raw files, streamed into a staging home.
use super::*;
use std::collections::{BTreeMap, HashSet};
const INDEX: &str = "https://piston-meta.mojang.com/v1/products/java-runtime/2ec0cc96c44e5a76b9c8b7c39df7210883d12871/all.json";
#[derive(Clone, Debug, Deserialize)]
pub(super) struct Artifact {
    pub url: String,
    pub sha1: String,
    pub size: u64,
}
#[derive(Clone, Debug, Deserialize)]
pub(super) struct MojangRelease {
    pub manifest: Artifact,
    pub version: Version,
}
#[derive(Clone, Debug, Deserialize)]
pub(super) struct Version {
    pub name: String,
}
#[derive(Deserialize)]
struct Manifest {
    files: BTreeMap<String, Entry>,
}
#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
enum Entry {
    Directory,
    File {
        downloads: Downloads,
        #[serde(default)]
        executable: bool,
    },
    Link {
        target: String,
    },
}
#[derive(Deserialize)]
struct Downloads {
    raw: Artifact,
}
fn platform(architecture: &str) -> Result<&'static str, String> {
    match (api_os(), api_arch(architecture)?) {
        ("macos", "aarch64") => Ok("mac-os-arm64"),
        ("macos", "x64") => Ok("mac-os"),
        ("windows", "aarch64") => Ok("windows-arm64"),
        ("windows", "x64") => Ok("windows-x64"),
        ("windows", "x86") => Ok("windows-x86"),
        ("linux", "x64") => Ok("linux"),
        ("linux", "x86") => Ok("linux-i386"),
        _ => Err(
            "Mojang no publica Java para esta plataforma/arquitectura; elige otro proveedor".into(),
        ),
    }
}
pub(super) async fn available(requirement: RuntimeRequirement) -> Result<Vec<JavaRelease>, String> {
    type Index = BTreeMap<String, BTreeMap<String, Vec<MojangRelease>>>;
    let index: Index = crate::network::json(
        crate::network::client()
            .get(INDEX)
            .timeout(Duration::from_secs(30)),
    )
    .await?;
    let mut releases = Vec::new();
    let mut seen = HashSet::new();
    if let Some(components) = index.get(platform(&requirement.architecture)?) {
        for (name, versions) in components.iter().take(64) {
            for release in versions.iter().take(32) {
                if major_version(&release.version.name) == Some(requirement.major)
                    && seen.insert(release.manifest.sha1.clone())
                {
                    validate_artifact(&release.manifest, true)?;
                    let bytes = crate::network::response_bytes(
                        crate::network::client()
                            .get(&release.manifest.url)
                            .timeout(Duration::from_secs(30)),
                        2 * 1024 * 1024,
                    )
                    .await?;
                    let manifest = validated_manifest(&bytes, &release.manifest)?;
                    if !runtime_only(&manifest) {
                        continue;
                    }
                    releases.push(JavaRelease {
                        version: release.version.name.clone(),
                        name: name.clone(),
                        package_type: "jre".into(),
                        size: manifest
                            .files
                            .values()
                            .map(|entry| match entry {
                                Entry::File { downloads, .. } => downloads.raw.size,
                                _ => 0,
                            })
                            .sum(),
                        provider: JavaProvider::Mojang,
                        requirement: requirement.clone(),
                        source: catalog::ReleaseSource::Mojang(release.clone()),
                    });
                }
            }
        }
    }
    Ok(releases)
}
// Some Mojang components include a full JDK despite being named java-runtime-*.
fn runtime_only(manifest: &Manifest) -> bool {
    let has_java = manifest.files.keys().any(|name| {
        name == "bin/java"
            || name == "bin/java.exe"
            || name.ends_with("/bin/java")
            || name.ends_with("/bin/java.exe")
    });
    has_java
        && !manifest.files.keys().any(|name| {
            let name = name.to_ascii_lowercase();
            name == "bin/javac"
                || name == "bin/javac.exe"
                || name.ends_with("/bin/javac")
                || name.ends_with("/bin/javac.exe")
        })
}
fn validate_artifact(artifact: &Artifact, manifest: bool) -> Result<(), String> {
    let url = reqwest::Url::parse(&artifact.url).map_err(|_| "URL Mojang inválida")?;
    let host = if manifest {
        "piston-meta.mojang.com"
    } else {
        "piston-data.mojang.com"
    };
    let prefix = if manifest {
        "/v1/packages/"
    } else {
        "/v1/objects/"
    };
    if url.scheme() != "https"
        || url.host_str() != Some(host)
        || !url.username().is_empty()
        || url.password().is_some()
        || url.port().is_some_and(|p| p != 443)
        || artifact.sha1.len() != 40
        || !artifact.sha1.bytes().all(|b| b.is_ascii_hexdigit())
        || !url
            .path()
            .starts_with(&format!("{prefix}{}/", artifact.sha1))
        || artifact.size > MAX_ARCHIVE
        || (manifest && (artifact.size == 0 || artifact.size > 2 * 1024 * 1024))
    {
        return Err("Metadatos Java Mojang inválidos".into());
    }
    Ok(())
}
fn validated_manifest(bytes: &[u8], descriptor: &Artifact) -> Result<Manifest, String> {
    if bytes.len() as u64 != descriptor.size
        || !hex::encode(Sha1::digest(bytes)).eq_ignore_ascii_case(&descriptor.sha1)
    {
        return Err("Falló la verificación del manifiesto Java".into());
    }
    let manifest: Manifest = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
    if manifest.files.len() > MAX_FILES {
        return Err("Demasiados archivos Java".into());
    }
    let mut total = 0u64;
    let mut names = HashSet::new();
    for (name, entry) in &manifest.files {
        if name.len() > 4096
            || !safe_path(Path::new(name))
            || Path::new(name)
                .components()
                .any(|c| !matches!(c, std::path::Component::Normal(_)))
        {
            return Err("Ruta Java inválida".into());
        }
        for part in Path::new(name).components() {
            crate::storage::validate_portable_name(&part.as_os_str().to_string_lossy())?;
        }
        let normalized = if cfg!(target_os = "windows") {
            name.to_lowercase()
        } else {
            name.clone()
        };
        if !names.insert(normalized) {
            return Err("Rutas Java repetidas".into());
        }
        if let Entry::File { downloads, .. } = entry {
            validate_artifact(&downloads.raw, false)?;
            total = total.saturating_add(downloads.raw.size);
        }
        if let Entry::Link { target } = entry {
            #[cfg(not(target_os = "windows"))]
            if !safe_link(Path::new(name), Path::new(target), false) {
                return Err("Enlace fuera del runtime Java".into());
            }
            #[cfg(target_os = "windows")]
            {
                let _ = target;
                return Err("Enlaces no soportados en el runtime Windows".into());
            }
        }
    }
    if total > MAX_EXTRACTED {
        return Err("Runtime Mojang demasiado grande".into());
    }
    Ok(manifest)
}
pub(super) async fn install(
    paths: LauncherPaths,
    requirement: RuntimeRequirement,
    release: MojangRelease,
    control: DownloadControl,
    progress: JavaProgressCallback,
) -> Result<JavaInstallation, String> {
    control.check()?;
    validate_artifact(&release.manifest, true)?;
    if major_version(&release.version.name) != Some(requirement.major) {
        return Err("Versión Java incompatible".into());
    }
    let reporter = Reporter::new(progress);
    reporter.phase(JavaPhase::Resolving, &release.version.name, 0);
    let bytes = tokio::select! { biased;
        _=control.cancelled()=>return Err(crate::mod_catalog::DOWNLOAD_ABORTED.into()),
        bytes=crate::network::response_bytes(crate::network::client().get(&release.manifest.url).timeout(Duration::from_secs(30)),2*1024*1024)=>bytes?,
    };
    let manifest = validated_manifest(&bytes, &release.manifest)?;
    if !runtime_only(&manifest) {
        return Err("El paquete Mojang contiene un JDK; elige un JRE de otro proveedor".into());
    }
    drop(bytes);
    install_manifest(paths, requirement, release, manifest, control, reporter).await
}
async fn install_manifest(
    paths: LauncherPaths,
    requirement: RuntimeRequirement,
    release: MojangRelease,
    manifest: Manifest,
    control: DownloadControl,
    reporter: Reporter,
) -> Result<JavaInstallation, String> {
    let temporary = std::sync::Arc::new(managed::staging(&paths).await?);
    let root = temporary.path().join("runtime");
    tokio::fs::create_dir(&root)
        .await
        .map_err(|e| e.to_string())?;
    let total = manifest
        .files
        .values()
        .filter_map(|e| {
            if let Entry::File { downloads, .. } = e {
                Some(downloads.raw.size)
            } else {
                None
            }
        })
        .sum();
    reporter.phase(JavaPhase::Downloading, &release.version.name, total);
    let mut links = Vec::new();
    let mut pending = tokio::task::JoinSet::new();
    let result = async {
        for (name, entry) in manifest.files {
            control.check()?;
            match entry {
                Entry::Directory => {
                    tokio::fs::create_dir_all(root.join(name))
                        .await
                        .map_err(|e| e.to_string())?;
                }
                Entry::Link { target } => links.push((name, target)),
                Entry::File {
                    downloads,
                    executable,
                } => {
                    while pending.len() >= 4 {
                        finish_file(&mut pending).await?;
                    }
                    let destination = root.join(&name);
                    let control = control.clone();
                    let reporter = reporter.clone();
                    let staging = temporary.clone();
                    pending.spawn(async move {
                        let _staging = staging;
                        if let Some(parent) = destination.parent() {
                            tokio::fs::create_dir_all(parent)
                                .await
                                .map_err(|e| e.to_string())?;
                        }
                        reporter.file(&name);
                        let info = PackageInfo {
                            direct_download_uri: downloads.raw.url,
                            checksum: downloads.raw.sha1,
                            checksum_type: "sha1".into(),
                            checksum_uri: String::new(),
                        };
                        download(&info, downloads.raw.size, &destination, &control, &reporter)
                            .await?;
                        #[cfg(unix)]
                        {
                            use std::os::unix::fs::PermissionsExt;
                            tokio::fs::set_permissions(
                                &destination,
                                fs::Permissions::from_mode(if executable { 0o755 } else { 0o644 }),
                            )
                            .await
                            .map_err(|e| e.to_string())?;
                        }
                        #[cfg(not(unix))]
                        let _ = executable;
                        Ok::<_, String>(())
                    });
                }
            }
        }
        while !pending.is_empty() {
            finish_file(&mut pending).await?;
        }
        Ok::<_, String>(())
    }
    .await;
    if let Err(error) = result {
        pending.abort_all();
        while pending.join_next().await.is_some() {}
        return Err(error);
    }
    reporter.phase(JavaPhase::Extracting, &release.version.name, total);
    tokio::task::spawn_blocking(move || {
        let _temporary = temporary;
        #[cfg(unix)]
        for (name, target) in links {
            control.check()?;
            let destination = crate::storage::safe_relative(&root, &name)?;
            std::os::unix::fs::symlink(target, destination).map_err(|e| e.to_string())?;
        }
        #[cfg(not(unix))]
        if !links.is_empty() {
            return Err("Enlaces Java no soportados".into());
        }
        managed::publish(
            &paths,
            &root,
            &requirement,
            "mojang",
            &release.manifest.sha1,
            &control,
            &reporter,
        )
    })
    .await
    .map_err(|e| e.to_string())?
}
async fn finish_file(pending: &mut tokio::task::JoinSet<Result<(), String>>) -> Result<(), String> {
    pending
        .join_next()
        .await
        .ok_or("Descarga Java interrumpida")?
        .map_err(|e| e.to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;
    fn descriptor(bytes: &[u8]) -> Artifact {
        Artifact {
            url: "unused".into(),
            sha1: hex::encode(Sha1::digest(bytes)),
            size: bytes.len() as u64,
        }
    }
    #[test]
    fn mojang_manifest_verifies_hash_paths_links_and_file_hosts() {
        let hash = "a".repeat(40);
        let file = serde_json::json!({"type":"file","executable":true,"downloads":{"raw":{"url":format!("https://piston-data.mojang.com/v1/objects/{hash}/java"),"sha1":hash,"size":5}}});
        let valid = serde_json::to_vec(&serde_json::json!({"files":{"bin/java":file}})).unwrap();
        assert!(validated_manifest(&valid, &descriptor(&valid)).is_ok());
        let mut wrong = descriptor(&valid);
        wrong.sha1 = "b".repeat(40);
        assert!(validated_manifest(&valid, &wrong).is_err());
        for name in [
            "../outside",
            "/outside",
            "bin/../java",
            "bin/CON",
            "bin/java:stream",
        ] {
            let bytes = serde_json::to_vec(&serde_json::json!({"files":{name:file}})).unwrap();
            assert!(
                validated_manifest(&bytes, &descriptor(&bytes)).is_err(),
                "{name}"
            );
        }
        let bytes = serde_json::to_vec(
            &serde_json::json!({"files":{"jdk/link":{"type":"link","target":"../../outside"}}}),
        )
        .unwrap();
        assert!(validated_manifest(&bytes, &descriptor(&bytes)).is_err());
        let mut artifact = Artifact {
            url: format!(
                "https://piston-data.mojang.com/v1/objects/{}/java",
                "a".repeat(40)
            ),
            sha1: "a".repeat(40),
            size: 5,
        };
        assert!(validate_artifact(&artifact, false).is_ok());
        artifact.url = "https://example.com/java".into();
        assert!(validate_artifact(&artifact, false).is_err());
    }
    #[test]
    fn runtime_catalog_excludes_compiler_bundles_on_all_platforms() {
        for name in [
            "bin/javac",
            "bin/javac.exe",
            "jdk.bundle/Contents/Home/bin/javac",
            "jdk/bin/JAVAC.EXE",
        ] {
            let mut manifest = Manifest {
                files: BTreeMap::new(),
            };
            manifest
                .files
                .insert("MinecraftJava.exe".into(), Entry::Directory);
            assert!(!runtime_only(&manifest));
            manifest.files.insert("bin/java".into(), Entry::Directory);
            assert!(runtime_only(&manifest));
            manifest.files.insert(name.into(), Entry::Directory);
            assert!(!runtime_only(&manifest));
        }
    }
}

#[cfg(test)]
mod installation_tests {
    use super::*;
    use std::{
        io::{Read, Write},
        net::TcpListener,
        sync::Arc,
    };
    async fn fixture_install(
        wrong_architecture: bool,
    ) -> (tempfile::TempDir, Result<JavaInstallation, String>) {
        let root = tempfile::tempdir().unwrap();
        let paths = LauncherPaths::new(root.path());
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let arch = if wrong_architecture {
            "unsupported"
        } else {
            std::env::consts::ARCH
        };
        let release = if wrong_architecture {
            format!("JAVA_VERSION=\"21.0.1\"\nOS_ARCH=\"{arch}\"\n")
        } else {
            "JAVA_VERSION=\"21.0.1\"\n".into()
        }
        .into_bytes();
        // A non-executed header fixture mirrors Mojang's stripped release metadata.
        #[cfg(not(target_os = "windows"))]
        let mut binary = vec![0u8; 64];
        #[cfg(not(target_os = "windows"))]
        {
            binary[..4].copy_from_slice(&[0xcf, 0xfa, 0xed, 0xfe]);
            binary[4..8].copy_from_slice(
                &(if std::env::consts::ARCH == "aarch64" {
                    0x0100000cu32
                } else {
                    0x01000007u32
                })
                .to_le_bytes(),
            );
        }
        #[cfg(target_os = "windows")]
        let mut binary = vec![0u8; 134];
        #[cfg(target_os = "windows")]
        {
            binary[..2].copy_from_slice(b"MZ");
            binary[60..64].copy_from_slice(&128u32.to_le_bytes());
            binary[128..132].copy_from_slice(b"PE\0\0");
            binary[132..134].copy_from_slice(
                &(if std::env::consts::ARCH == "aarch64" {
                    0xaa64u16
                } else {
                    0x8664u16
                })
                .to_le_bytes(),
            );
        }
        let contents = vec![
            ("/release".to_owned(), release),
            ("/binary".to_owned(), binary),
        ];
        let serving = contents.clone();
        let server = std::thread::spawn(move || {
            let until = std::time::Instant::now() + Duration::from_secs(2);
            let mut served = 0;
            while served < 2 && std::time::Instant::now() < until {
                if let Ok((mut stream, _)) = listener.accept() {
                    stream.set_nonblocking(false).unwrap();
                    stream
                        .set_read_timeout(Some(Duration::from_secs(2)))
                        .unwrap();
                    stream
                        .set_write_timeout(Some(Duration::from_secs(2)))
                        .unwrap();
                    served += 1;
                    let mut request = [0; 4096];
                    let mut size = 0;
                    while !request[..size].windows(4).any(|w| w == b"\r\n\r\n") {
                        assert!(size < request.len(), "oversized fixture request");
                        let read = stream.read(&mut request[size..]).unwrap();
                        assert!(read > 0, "incomplete fixture request");
                        size += read;
                    }
                    let request = String::from_utf8_lossy(&request[..size]);
                    let path = request.split_whitespace().nth(1).unwrap();
                    let bytes = &serving.iter().find(|(p, _)| p == path).unwrap().1;
                    let _ = stream.write_all(
                        format!(
                            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            bytes.len()
                        )
                        .as_bytes(),
                    );
                    let _ = stream.write_all(bytes);
                } else {
                    std::thread::sleep(Duration::from_millis(2));
                }
            }
        });
        let mut files = BTreeMap::new();
        for ((route, bytes), name) in contents
            .into_iter()
            .zip(["release".into(), format!("bin/{}", java_name())])
        {
            files.insert(
                name,
                Entry::File {
                    downloads: Downloads {
                        raw: Artifact {
                            url: format!("{base}{route}"),
                            sha1: hex::encode(Sha1::digest(&bytes)),
                            size: bytes.len() as u64,
                        },
                    },
                    executable: route == "/binary",
                },
            );
        }
        let manifest = Manifest { files };
        let release = MojangRelease {
            manifest: Artifact {
                url: "fixture".into(),
                sha1: "a".repeat(40),
                size: 0,
            },
            version: Version {
                name: "21.0.1".into(),
            },
        };
        // Only the URLs are substituted in this local transport fixture. Manifest validation is tested above.
        let result = install_manifest(
            paths.clone(),
            RuntimeRequirement {
                major: 21,
                architecture: std::env::consts::ARCH.into(),
            },
            release,
            manifest,
            DownloadControl::default(),
            Reporter::new(Arc::new(|_| {})),
        )
        .await;
        server.join().unwrap();
        assert!(!fs::read_dir(paths.java()).unwrap().flatten().any(|e| {
            e.file_name()
                .to_string_lossy()
                .starts_with(".noxmera-java-")
        }));
        (root, result)
    }
    #[tokio::test]
    async fn mojang_files_install_atomically_and_are_discoverable() {
        let (root, result) = fixture_install(false).await;
        let java = result.unwrap();
        assert!(
            java.executable
                .starts_with(fs::canonicalize(root.path()).unwrap())
        );
        let inventory = managed::list_installations(&LauncherPaths::new(root.path())).unwrap();
        let entry = inventory
            .iter()
            .find(|j| j.executable == java.executable)
            .unwrap();
        assert_eq!(entry.major, 21);
        assert!(entry.managed_directory.is_some());
        managed::remove_installation(&LauncherPaths::new(root.path()), &java.executable).unwrap();
        assert!(!java.executable.exists());
    }
    #[tokio::test]
    async fn invalid_downloaded_home_never_becomes_an_installation() {
        let (root, result) = fixture_install(true).await;
        assert!(result.is_err());
        assert!(
            !fs::read_dir(LauncherPaths::new(root.path()).java())
                .unwrap()
                .flatten()
                .any(|e| e.file_type().unwrap().is_dir())
        );
    }
}
