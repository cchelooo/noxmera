//! Discovers Java from release metadata and installs a chosen runtime by streaming to disk.
use crate::{LauncherPaths, minecraft::RuntimeRequirement};
use serde::Deserialize;
use sha1::{Digest, Sha1};
use sha2::Sha256;
use std::{
    fs,
    io::Read,
    path::{Path, PathBuf},
    time::Duration,
};
use tokio::io::AsyncWriteExt;
mod catalog;
mod managed;
mod mojang;
mod progress;
pub use crate::mod_catalog::DownloadControl;
mod drafts;
pub use catalog::{JavaProvider, JavaRelease, available_majors, available_releases};
pub use drafts::{DraftProtection, draft_references};
pub use managed::{InstalledJava, list_installations, remove_installation};
use progress::Reporter;
pub use progress::{JavaPhase, JavaProgress, JavaProgressCallback};

const MAX_ARCHIVE: u64 = 512 * 1024 * 1024;
const MAX_EXTRACTED: u64 = 2 * 1024 * 1024 * 1024;
const MAX_FILES: usize = 50_000;
const PROVIDERS: [(&str, &str); 4] = [
    ("temurin", "Adoptium Temurin"),
    ("zulu", "Azul Zulu"),
    ("liberica", "BellSoft Liberica"),
    ("semeru", "IBM Semeru Open"),
];

#[derive(Clone, Debug)]
pub struct JavaInstallation {
    pub executable: PathBuf,
}
/// A custom executable may deliberately override the recommended Java major. Reject a
/// known native architecture mismatch, but preserve support for user-supplied wrappers.
pub fn check_architecture(executable: &Path, required: &str) -> Result<(), String> {
    let actual = executable
        .parent()
        .and_then(Path::parent)
        .and_then(managed::inspect_home)
        .filter(|java| fs::canonicalize(executable).is_ok_and(|p| p == java.executable));
    if let Some(java) = actual
        && normalize_arch(&java.architecture) != normalize_arch(required)
    {
        return Err(format!(
            "Java {} no coincide con la arquitectura requerida {required}",
            java.architecture
        ));
    }
    Ok(())
}

/// Persist only the Java choice after recovery; preserve all other instance settings.
pub fn select_for_instance(
    store: &crate::InstanceStore,
    name: &str,
    minecraft: &str,
    executable: &Path,
    requirement: &RuntimeRequirement,
) -> Result<crate::InstanceDocument, String> {
    let home = executable
        .parent()
        .and_then(Path::parent)
        .ok_or("Ruta Java inválida")?;
    let installed = managed::inspect_home(home).ok_or("No se pudo comprobar el Java descargado")?;
    if installed.major != requirement.major
        || api_arch(&installed.architecture)? != api_arch(&requirement.architecture)?
        || fs::canonicalize(executable).map_err(|e| e.to_string())? != installed.executable
    {
        return Err(
            "El Java seleccionado no coincide con la versión o arquitectura necesarias".into(),
        );
    }
    let document = store.load(name).map_err(|e| e.to_string())?;
    if document.instance.version != minecraft {
        return Err("La versión de Minecraft cambió. Vuelve a lanzar la instancia".into());
    }
    let mut settings = crate::InstanceSettings::from(&document.instance);
    settings.java_bin = Some(installed.executable.to_string_lossy().into_owned());
    store
        .save_settings(name, &settings, Some(document.revision()))
        .map_err(|e| e.to_string())
}
#[derive(Clone, Debug, Deserialize)]
pub struct RuntimePackage {
    id: String,
    pub distribution: String,
    pub java_version: String,
    pub package_type: String,
    // Some historical Foojay entries use -1 for unknown size. Exclude those
    // packages through normal validation, without losing the whole catalog.
    #[serde(default, deserialize_with = "package_size")]
    pub size: u64,
    architecture: String,
    operating_system: String,
    major_version: u32,
    archive_type: String,
    #[serde(default)]
    javafx_bundled: bool,
    #[serde(default)]
    lib_c_type: String,
}
fn package_size<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<u64, D::Error> {
    let number = serde_json::Number::deserialize(deserializer)?;
    Ok(number.as_u64().unwrap_or(0))
}
impl RuntimePackage {
    pub fn label(&self) -> &str {
        PROVIDERS
            .iter()
            .find(|(key, _)| *key == self.distribution)
            .map_or(&self.distribution, |(_, label)| label)
    }
}
#[derive(Deserialize)]
struct Response<T> {
    result: Vec<T>,
}
#[derive(Deserialize)]
struct PackageInfo {
    direct_download_uri: String,
    checksum: String,
    checksum_type: String,
    #[serde(default)]
    checksum_uri: String,
}

fn api_arch(architecture: &str) -> Result<&str, String> {
    match architecture {
        "x86_64" | "amd64" | "x64" => Ok("x64"),
        "aarch64" | "arm64" => Ok("aarch64"),
        "x86" | "i686" => Ok("x86"),
        _ => Err(format!("Arquitectura Java no soportada: {architecture}")),
    }
}
fn api_os() -> &'static str {
    if cfg!(target_os = "windows") {
        "windows"
    } else if cfg!(target_os = "macos") {
        "macos"
    } else {
        "linux"
    }
}
fn archive_type() -> &'static str {
    if cfg!(target_os = "windows") {
        "zip"
    } else {
        "tar.gz"
    }
}

pub async fn available_packages(
    requirement: &RuntimeRequirement,
) -> Result<Vec<RuntimePackage>, String> {
    let arch = api_arch(&requirement.architecture)?;
    let response: Response<RuntimePackage> = crate::network::json(
        crate::network::client()
            .get("https://api.foojay.io/disco/v3.0/packages")
            .timeout(Duration::from_secs(30))
            .query(&[
                ("version", requirement.major.to_string()),
                ("distribution", "temurin,zulu,liberica".into()),
                ("architecture", arch.into()),
                ("operating_system", api_os().into()),
                ("archive_type", archive_type().into()),
                ("latest", "available".into()),
                ("directly_downloadable", "true".into()),
                ("javafx_bundled", "false".into()),
                ("package_type", "jre".into()),
                ("release_status", "ga".into()),
            ]),
    )
    .await?;
    let mut packages = Vec::new();
    for (distribution, _) in PROVIDERS.into_iter().take(3) {
        let package = response
            .result
            .iter()
            .filter(|package| {
                package.distribution == distribution
                    && package.major_version == requirement.major
                    && package.architecture == arch
                    && package.operating_system == api_os()
                    && package.archive_type == archive_type()
                    && !package.javafx_bundled
                    && package.package_type == "jre"
                    && package.size > 0
                    && package.size <= MAX_ARCHIVE
                    && (api_os() != "linux" || package.lib_c_type == "glibc")
            })
            .min_by_key(|package| package.size);
        if let Some(package) = package {
            packages.push(package.clone());
        }
    }
    Ok(packages)
}

pub fn discover(
    paths: &LauncherPaths,
    requirement: &RuntimeRequirement,
) -> Option<JavaInstallation> {
    let roots = discovery_roots(paths);
    let mut budget = 1024;
    for root in roots {
        if let Some(java) = find_in(&root, requirement, 3, &mut budget) {
            return Some(java);
        }
    }
    None
}
fn discovery_roots(paths: &LauncherPaths) -> Vec<PathBuf> {
    let mut roots = vec![paths.java()];
    if let Some(home) = std::env::var_os("JAVA_HOME") {
        roots.push(home.into());
    }
    #[cfg(target_os = "macos")]
    {
        roots.push("/Library/Java/JavaVirtualMachines".into());
        if let Some(home) = dirs::home_dir() {
            roots.push(home.join("Library/Java/JavaVirtualMachines"));
        }
        // Finder's environment may not include Homebrew or the terminal PATH.
        for prefix in ["/opt/homebrew/opt", "/usr/local/opt"] {
            for version in [
                "openjdk".to_string(),
                // Probe common Minecraft and LTS homes without invoking java.
                "openjdk@8".into(),
                "openjdk@11".into(),
                "openjdk@16".into(),
                "openjdk@17".into(),
                "openjdk@21".into(),
                "openjdk@25".into(),
            ] {
                roots.push(Path::new(prefix).join(version).join("libexec/openjdk.jdk"));
            }
        }
    }
    #[cfg(target_os = "linux")]
    {
        roots.extend([
            PathBuf::from("/usr/lib/jvm"),
            PathBuf::from("/usr/java"),
            PathBuf::from("/opt/java"),
        ]);
    }
    #[cfg(target_os = "windows")]
    for programs in ["ProgramFiles", "ProgramFiles(x86)"]
        .into_iter()
        .filter_map(std::env::var_os)
    {
        for vendor in [
            "Eclipse Adoptium",
            "Java",
            "Zulu",
            "BellSoft",
            "Microsoft",
            "Amazon Corretto",
        ] {
            roots.push(Path::new(&programs).join(vendor));
        }
    }
    #[cfg(target_os = "windows")]
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        roots.push(Path::new(&local).join("Programs/Eclipse Adoptium"));
        roots.push(Path::new(&local).join("Programs/Java"));
    }
    if let Some(path) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path).take(64) {
            if let Ok(binary) = fs::canonicalize(dir.join(java_name()))
                && let Some(home) = binary.parent().and_then(Path::parent)
            {
                roots.push(home.to_path_buf());
            }
        }
    }
    roots
}
fn java_name() -> &'static str {
    if cfg!(target_os = "windows") {
        "java.exe"
    } else {
        "java"
    }
}
fn normalize_arch(arch: &str) -> &str {
    match arch {
        "amd64" | "x64" => "x86_64",
        "arm64" => "aarch64",
        "i386" | "i686" => "x86",
        other => other,
    }
}
fn property<'a>(text: &'a str, key: &str) -> Option<&'a str> {
    text.lines().find_map(|line| {
        line.strip_prefix(key)?
            .strip_prefix('=')
            .map(|value| value.trim().trim_matches('"'))
    })
}
fn major_version(version: &str) -> Option<u32> {
    // Mojang's Windows legacy runtime is named 8u51-cacert..., while its
    // release metadata (and other providers) can use 1.8.0_... instead.
    if let Some(update) = version.strip_prefix("8u") {
        update.split(['-', '+']).next()?.parse::<u32>().ok()?;
        return Some(8);
    }
    let mut parts = version.split(['.', '_', '-', '+']);
    let first = parts.next()?.parse().ok()?;
    if first == 1 {
        parts.next()?.parse().ok()
    } else {
        Some(first)
    }
}
fn check_home(home: &Path, requirement: &RuntimeRequirement) -> Option<JavaInstallation> {
    let installed = managed::inspect_home(home)?;
    if installed.major != requirement.major
        || installed.architecture != normalize_arch(&requirement.architecture)
    {
        return None;
    }
    Some(JavaInstallation {
        executable: installed.executable,
    })
}
fn find_in(
    dir: &Path,
    requirement: &RuntimeRequirement,
    depth: usize,
    budget: &mut usize,
) -> Option<JavaInstallation> {
    if *budget == 0 {
        return None;
    }
    *budget -= 1;
    for home in [dir.to_path_buf(), dir.join("Contents/Home")] {
        if let Some(java) = check_home(&home, requirement) {
            return Some(java);
        }
    }
    if depth == 0 {
        return None;
    }
    for entry in fs::read_dir(dir).ok()?.take(128).flatten() {
        // Staging directories must never be used as installed Java homes.
        if entry.file_name().to_string_lossy().starts_with('.') {
            continue;
        }
        if entry.file_type().ok()?.is_dir()
            && let Some(java) = find_in(&entry.path(), requirement, depth - 1, budget)
        {
            return Some(java);
        }
    }
    None
}

/// The UI calls this only after the user explicitly chooses a distribution.
pub async fn install(
    paths: LauncherPaths,
    requirement: RuntimeRequirement,
    package: RuntimePackage,
) -> Result<JavaInstallation, String> {
    install_controlled(
        paths,
        requirement,
        package,
        DownloadControl::default(),
        std::sync::Arc::new(|_| {}),
    )
    .await
}
/// A single installer is shared by creation, settings and the instance picker.
pub async fn install_controlled(
    paths: LauncherPaths,
    requirement: RuntimeRequirement,
    package: RuntimePackage,
    control: DownloadControl,
    progress: JavaProgressCallback,
) -> Result<JavaInstallation, String> {
    let mut cancellation = control.abort_on_drop();
    let result = install_inner(paths, requirement, package, control, progress).await;
    cancellation.finish();
    result
}
async fn install_inner(
    paths: LauncherPaths,
    requirement: RuntimeRequirement,
    package: RuntimePackage,
    control: DownloadControl,
    progress: JavaProgressCallback,
) -> Result<JavaInstallation, String> {
    catalog::validate_package(&package, &requirement)?;
    control.check()?;
    let reporter = Reporter::new(progress);
    reporter.phase(JavaPhase::Resolving, "", package.size);
    let details: Response<PackageInfo> = tokio::select! {
        biased;
        _ = control.cancelled() => return Err(crate::mod_catalog::DOWNLOAD_ABORTED.into()),
        result = crate::network::json(crate::network::client()
            .get(format!("https://api.foojay.io/disco/v3.0/ids/{}",package.id))
            .timeout(Duration::from_secs(30))) => result?,
    };
    let mut info = details
        .result
        .into_iter()
        .next()
        .ok_or("No se encontró el paquete Java")?;
    validate_provider_url(&info.direct_download_uri, &package.distribution)?;
    if info.checksum.is_empty() {
        validate_provider_url(&info.checksum_uri, &package.distribution)?;
        let bytes = tokio::select! {
            biased;
            _ = control.cancelled() => return Err(crate::mod_catalog::DOWNLOAD_ABORTED.into()),
            result = crate::network::response_bytes(crate::network::client().get(&info.checksum_uri).timeout(Duration::from_secs(30)),4096) => result?,
        };
        info.checksum = std::str::from_utf8(&bytes)
            .map_err(|_| "Checksum Java inválido")?
            .split_whitespace()
            .next()
            .ok_or("Checksum Java vacío")?
            .to_owned();
    }
    validate_download(&info, &package.distribution)?;
    let temporary = managed::staging(&paths).await?;
    let archive = temporary.path().join("java.archive");
    reporter.phase(JavaPhase::Downloading, &package.java_version, package.size);
    download(&info, package.size, &archive, &control, &reporter).await?;
    publish_archive(paths, requirement, package, temporary, control, reporter).await
}
async fn publish_archive(
    paths: LauncherPaths,
    requirement: RuntimeRequirement,
    package: RuntimePackage,
    temporary: tempfile::TempDir,
    control: DownloadControl,
    reporter: Reporter,
) -> Result<JavaInstallation, String> {
    let mut cancellation = control.abort_on_drop();
    let result = tokio::task::spawn_blocking(move || {
        reporter.phase(JavaPhase::Extracting, &package.java_version, package.size);
        let archive = temporary.path().join("java.archive");
        let extracted = temporary.path().join("runtime");
        fs::create_dir(&extracted).map_err(|error| error.to_string())?;
        extract_controlled(&archive, &extracted, &control)?;
        managed::publish(
            &paths,
            &extracted,
            &requirement,
            &package.distribution,
            &package.id,
            &control,
            &reporter,
        )
    })
    .await
    .map_err(|error| error.to_string())?;
    cancellation.finish();
    result
}
fn validate_download(info: &PackageInfo, distribution: &str) -> Result<(), String> {
    validate_provider_url(&info.direct_download_uri, distribution)?;
    let length = match info.checksum_type.as_str() {
        "sha256" => 64,
        "sha1" => 40,
        _ => return Err("El proveedor no publicó un checksum compatible".into()),
    };
    if info.checksum.len() != length || !info.checksum.bytes().all(|ch| ch.is_ascii_hexdigit()) {
        return Err("Metadatos de descarga Java inválidos".into());
    }
    Ok(())
}
fn validate_provider_url(uri: &str, distribution: &str) -> Result<(), String> {
    let url = reqwest::Url::parse(uri).map_err(|_| "URL de Java inválida")?;
    let allowed = match distribution {
        "temurin" => url.host_str() == Some("github.com") && url.path().starts_with("/adoptium/"),
        "zulu" => url.host_str() == Some("cdn.azul.com") && url.path().starts_with("/zulu/"),
        "liberica" => {
            (url.host_str() == Some("github.com") && url.path().starts_with("/bell-sw/"))
                || url.host_str() == Some("download.bell-sw.com")
        }
        "semeru" => url.host_str() == Some("github.com") && url.path().starts_with("/ibmruntimes/"),
        _ => false,
    };
    if !allowed
        || url.scheme() != "https"
        || !url.username().is_empty()
        || url.password().is_some()
        || url.port().is_some_and(|p| p != 443)
    {
        return Err("URL de Java fuera del proveedor elegido".into());
    }
    Ok(())
}
async fn download(
    info: &PackageInfo,
    expected_size: u64,
    destination: &Path,
    control: &DownloadControl,
    reporter: &Reporter,
) -> Result<(), String> {
    control.check()?;
    let _slot = tokio::select! {
        biased;
        _ = control.cancelled() => return Err(crate::mod_catalog::DOWNLOAD_ABORTED.into()),
        slot = crate::network::transfer_slot() => slot,
    };
    let mut response = tokio::select! {
        biased;
        _ = control.cancelled() => return Err(crate::mod_catalog::DOWNLOAD_ABORTED.into()),
        response = crate::network::client().get(&info.direct_download_uri).timeout(crate::network::TRANSFER).send() => response.map_err(|e|e.to_string())?.error_for_status().map_err(|e|e.to_string())?,
    };
    let mut file = tokio::fs::File::create(destination)
        .await
        .map_err(|error| error.to_string())?;
    let mut size = 0;
    let mut sha1 = Sha1::new();
    let mut sha256 = Sha256::new();
    loop {
        let chunk = tokio::select! {
            biased;
            _ = control.cancelled() => return Err(crate::mod_catalog::DOWNLOAD_ABORTED.into()),
            chunk = crate::network::next_chunk(&mut response) => chunk?,
        };
        let Some(chunk) = chunk else {
            break;
        };
        size += chunk.len() as u64;
        if size > MAX_ARCHIVE || size > expected_size {
            return Err("La descarga Java supera el tamaño esperado".into());
        }
        if info.checksum_type == "sha256" {
            sha256.update(&chunk);
        } else {
            sha1.update(&chunk);
        }
        file.write_all(&chunk)
            .await
            .map_err(|error| error.to_string())?;
        reporter.downloaded(chunk.len() as u64);
    }
    control.check()?;
    let hash = if info.checksum_type == "sha256" {
        hex::encode(sha256.finalize())
    } else {
        hex::encode(sha1.finalize())
    };
    if size != expected_size || !hash.eq_ignore_ascii_case(&info.checksum) {
        return Err("Falló la verificación del paquete Java".into());
    }
    file.sync_all().await.map_err(|error| error.to_string())?;
    Ok(())
}
fn safe_path(path: &Path) -> bool {
    !path.is_absolute()
        && path.components().all(|component| {
            matches!(
                component,
                std::path::Component::Normal(_) | std::path::Component::CurDir
            )
        })
}
#[cfg(not(target_os = "windows"))]
fn safe_link(path: &Path, link: &Path, hard: bool) -> bool {
    use std::path::Component;
    let base = if hard {
        Path::new("")
    } else {
        path.parent().unwrap_or(Path::new(""))
    };
    let mut depth = base
        .components()
        .filter(|part| matches!(part, Component::Normal(_)))
        .count();
    for component in link.components() {
        match component {
            Component::Normal(_) => depth += 1,
            Component::CurDir => {}
            Component::ParentDir if depth > 0 => depth -= 1,
            _ => return false,
        }
    }
    true
}
#[cfg(not(target_os = "windows"))]
fn extract_controlled(
    archive: &Path,
    target: &Path,
    control: &DownloadControl,
) -> Result<(), String> {
    let reader =
        flate2::read::GzDecoder::new(fs::File::open(archive).map_err(|error| error.to_string())?);
    let mut archive = tar::Archive::new(reader);
    let mut total = 0_u64;
    for (count, entry) in archive
        .entries()
        .map_err(|error| error.to_string())?
        .enumerate()
    {
        control.check()?;
        let mut entry = entry.map_err(|error| error.to_string())?;
        total = total.saturating_add(entry.size());
        if count >= MAX_FILES
            || total > MAX_EXTRACTED
            || !safe_path(&entry.path().map_err(|error| error.to_string())?)
        {
            return Err("Archivo Java fuera de los límites de extracción".into());
        }
        let kind = entry.header().entry_type();
        if !(kind.is_file() || kind.is_dir() || kind.is_symlink() || kind.is_hard_link()) {
            return Err("Tipo de archivo Java no permitido".into());
        }
        if kind.is_symlink() || kind.is_hard_link() {
            let link = entry
                .link_name()
                .map_err(|error| error.to_string())?
                .ok_or("Enlace Java sin destino")?;
            if !safe_link(
                &entry.path().map_err(|error| error.to_string())?,
                &link,
                kind.is_hard_link(),
            ) {
                return Err("Enlace fuera del runtime Java".into());
            }
        }
        // Also reject archive paths traversing a previously extracted symlink.
        if !entry.unpack_in(target).map_err(|error| error.to_string())? {
            return Err("Ruta fuera del runtime Java".into());
        }
    }
    Ok(())
}
#[cfg(target_os = "windows")]
fn extract_controlled(
    archive: &Path,
    target: &Path,
    control: &DownloadControl,
) -> Result<(), String> {
    let mut archive =
        zip::ZipArchive::new(fs::File::open(archive).map_err(|error| error.to_string())?)
            .map_err(|error| error.to_string())?;
    let mut total = 0_u64;
    if archive.len() > MAX_FILES {
        return Err("Demasiados archivos en el paquete Java".into());
    }
    for index in 0..archive.len() {
        control.check()?;
        let mut file = archive.by_index(index).map_err(|error| error.to_string())?;
        total = total.saturating_add(file.size());
        // `enclosed_name` turns an absolute name such as `C:/x` into `x`; the archive is
        // rejected instead, as a runtime package never contains one.
        let raw = file.name().map_err(|error| error.to_string())?.into_owned();
        let path = file
            .enclosed_name()
            .filter(|path| {
                safe_path(Path::new(&raw))
                    && safe_path(path)
                    && path.components().all(|component| {
                        if let std::path::Component::Normal(name) = component {
                            name.to_str().is_some_and(|name| {
                                crate::storage::validate_portable_name(name).is_ok()
                            })
                        } else {
                            true
                        }
                    })
            })
            .ok_or("Ruta ZIP fuera del runtime Java")?
            .to_path_buf();
        if total > MAX_EXTRACTED
            || file
                .unix_mode()
                .is_some_and(|mode| mode & 0o170000 == 0o120000)
        {
            return Err("Paquete ZIP Java inválido".into());
        }
        let destination = target.join(path);
        if file.is_dir() {
            fs::create_dir_all(destination).map_err(|error| error.to_string())?;
        } else {
            fs::create_dir_all(destination.parent().ok_or("Ruta ZIP inválida")?)
                .map_err(|error| error.to_string())?;
            std::io::copy(
                &mut file,
                &mut fs::File::create(destination).map_err(|error| error.to_string())?,
            )
            .map_err(|error| error.to_string())?;
        }
    }
    Ok(())
}

#[cfg(test)]
fn extract(archive: &Path, target: &Path) -> Result<(), String> {
    extract_controlled(archive, target, &DownloadControl::default())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn recovery_selects_matching_java_without_replacing_other_settings() {
        let root = tempfile::tempdir().unwrap();
        let store = crate::InstanceStore::new(LauncherPaths::new(root.path()));
        let mut instance = crate::Instance::new("Legacy".into(), "1.12.2".into());
        instance.java_bin = Some("missing-java".into());
        instance.max_memory = Some(4096);
        instance
            .extra
            .insert("preserve".into(), serde_json::json!({"value":1}));
        store.create(&instance).unwrap();
        let home = root.path().join("java8");
        fs::create_dir_all(home.join("bin")).unwrap();
        let java = home.join("bin").join(java_name());
        fs::write(&java, b"fixture, never executed").unwrap();
        fs::write(
            home.join("release"),
            "JAVA_VERSION=\"1.8.0_472\"\nOS_ARCH=\"x86_64\"\n",
        )
        .unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&java, fs::Permissions::from_mode(0o755)).unwrap();
        }
        let requirement = RuntimeRequirement {
            major: 8,
            architecture: "x86_64".into(),
        };
        let document =
            select_for_instance(&store, "Legacy", "1.12.2", &java, &requirement).unwrap();
        instance.java_bin = Some(
            fs::canonicalize(&java)
                .unwrap()
                .to_string_lossy()
                .into_owned(),
        );
        assert_eq!(document.instance, instance);
        for (version, major, architecture) in [
            ("1.21.1", 8, "x86_64"),
            ("1.12.2", 21, "x86_64"),
            ("1.12.2", 8, "aarch64"),
        ] {
            assert!(
                select_for_instance(
                    &store,
                    "Legacy",
                    version,
                    &java,
                    &RuntimeRequirement {
                        major,
                        architecture: architecture.into()
                    }
                )
                .is_err()
            );
            assert_eq!(store.load("Legacy").unwrap().instance, instance);
        }
    }
    #[test]
    fn major_version_accepts_legacy_mojang_and_standard_release_names() {
        for version in [
            "8u51-cacert462b08",
            "8u74-cacert462b08",
            "8u202",
            "1.8.0_472",
        ] {
            assert_eq!(major_version(version), Some(8), "{version}");
        }
        assert_eq!(major_version("21.0.8+9-LTS"), Some(21));
        for version in ["8u", "8uunknown", "not-a-version"] {
            assert_eq!(major_version(version), None, "{version}");
        }
    }
    #[cfg(windows)]
    #[test]
    fn zip_runtime_extracts_and_rejects_windows_aliases_and_traversal() {
        use std::io::Write;
        let root = tempfile::tempdir().unwrap();
        let archive = root.path().join("java.zip");
        let write = |name: &str| {
            let mut zip = zip::ZipWriter::new(fs::File::create(&archive).unwrap());
            zip.start_file(name, zip::write::SimpleFileOptions::default())
                .unwrap();
            zip.write_all(b"java-fixture").unwrap();
            zip.finish().unwrap();
        };
        write("jdk/bin/java.exe");
        let good = root.path().join("good");
        fs::create_dir(&good).unwrap();
        extract(&archive, &good).unwrap();
        assert_eq!(
            fs::read(good.join("jdk/bin/java.exe")).unwrap(),
            b"java-fixture"
        );
        for (index, name) in [
            "../outside",
            "C:/outside",
            "jdk/bin/java.exe:stream",
            "jdk/CON",
            "jdk/alias.",
        ]
        .iter()
        .enumerate()
        {
            write(name);
            let bad = root.path().join(format!("bad-{index}"));
            fs::create_dir(&bad).unwrap();
            assert!(extract(&archive, &bad).is_err(), "{name}");
            assert_eq!(fs::read_dir(bad).unwrap().count(), 0);
        }
        assert!(!root.path().join("outside").exists());
    }
    #[test]
    fn discovery_checks_major_architecture_and_legacy_version_not_directory_name() {
        let root = tempfile::tempdir().unwrap();
        let home = root.path().join("jdk/Contents/Home");
        fs::create_dir_all(home.join("bin")).unwrap();
        fs::write(home.join("bin").join(java_name()), "fixture").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(home.join("bin/java"), fs::Permissions::from_mode(0o755)).unwrap();
        }
        fs::write(
            home.join("release"),
            "JAVA_VERSION=\"1.8.0_472\"\nOS_ARCH=\"x86_64\"\n",
        )
        .unwrap();
        let mut budget = 100;
        let requirement = RuntimeRequirement {
            major: 8,
            architecture: "x86_64".into(),
        };
        assert!(find_in(root.path(), &requirement, 3, &mut budget).is_some());
        fs::rename(root.path().join("jdk"), root.path().join(".staged-jdk")).unwrap();
        let mut budget = 100;
        assert!(find_in(root.path(), &requirement, 3, &mut budget).is_none());
        fs::rename(root.path().join(".staged-jdk"), root.path().join("jdk")).unwrap();
        assert!(
            check_home(
                &home,
                &RuntimeRequirement {
                    major: 21,
                    ..requirement.clone()
                }
            )
            .is_none()
        );
        assert!(
            check_home(
                &home,
                &RuntimeRequirement {
                    architecture: "aarch64".into(),
                    ..requirement
                }
            )
            .is_none()
        );
    }
    #[tokio::test]
    async fn dropping_installer_during_disk_work_cancels_before_runtime_publication() {
        #[cfg(windows)]
        use std::io::Write;
        use std::sync::{Arc, Mutex};
        let root = tempfile::tempdir().unwrap();
        let paths = LauncherPaths::new(root.path());
        let temporary = managed::staging(&paths).await.unwrap();
        let archive = temporary.path().join("java.archive");
        let release = format!(
            "JAVA_VERSION=\"21.0.1\"\nOS_ARCH=\"{}\"\n",
            std::env::consts::ARCH
        )
        .into_bytes();
        let contents = [
            (
                format!("jdk/bin/{}", java_name()),
                b"fixture never executed".to_vec(),
            ),
            ("jdk/release".into(), release),
        ];
        #[cfg(windows)]
        {
            let mut zip = zip::ZipWriter::new(fs::File::create(&archive).unwrap());
            for (name, bytes) in &contents {
                zip.start_file(
                    name,
                    zip::write::SimpleFileOptions::default().unix_permissions(0o755),
                )
                .unwrap();
                zip.write_all(bytes).unwrap();
            }
            zip.finish().unwrap();
        }
        #[cfg(not(windows))]
        {
            let gzip = flate2::write::GzEncoder::new(
                fs::File::create(&archive).unwrap(),
                flate2::Compression::fast(),
            );
            let mut tar = tar::Builder::new(gzip);
            for (name, bytes) in &contents {
                let mut header = tar::Header::new_gnu();
                header.set_size(bytes.len() as u64);
                header.set_mode(0o755);
                header.set_cksum();
                tar.append_data(&mut header, name, bytes.as_slice())
                    .unwrap();
            }
            tar.into_inner().unwrap().finish().unwrap();
        }
        let lock = fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(paths.java().join(".install.lock"))
            .unwrap();
        lock.lock().unwrap();
        let (entered, waiting) = tokio::sync::oneshot::channel();
        let entered = Arc::new(Mutex::new(Some(entered)));
        let reporter = Reporter::new(Arc::new(move |value| {
            if value.phase == JavaPhase::Extracting
                && let Some(sender) = entered.lock().unwrap().take()
            {
                let _ = sender.send(());
            }
        }));
        let package = RuntimePackage {
            id: "cancel-fixture".into(),
            distribution: "temurin".into(),
            java_version: "21.0.1".into(),
            package_type: "jre".into(),
            size: fs::metadata(&archive).unwrap().len(),
            architecture: api_arch(std::env::consts::ARCH).unwrap().into(),
            operating_system: api_os().into(),
            major_version: 21,
            archive_type: archive_type().into(),
            javafx_bundled: false,
            lib_c_type: "glibc".into(),
        };
        let control = DownloadControl::default();
        let task = tokio::spawn(publish_archive(
            paths.clone(),
            RuntimeRequirement {
                major: 21,
                architecture: std::env::consts::ARCH.into(),
            },
            package,
            temporary,
            control.clone(),
            reporter,
        ));
        tokio::time::timeout(Duration::from_secs(3), waiting)
            .await
            .unwrap()
            .unwrap();
        task.abort();
        assert!(task.await.unwrap_err().is_cancelled());
        assert!(control.is_aborted());
        drop(lock);
        tokio::time::timeout(Duration::from_secs(3), async {
            while fs::read_dir(paths.java())
                .unwrap()
                .flatten()
                .any(|e| e.file_type().unwrap().is_dir())
            {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .unwrap();
        // Only launcher runtimes count: CI machines have system Javas installed.
        assert!(
            managed::list_installations(&paths)
                .unwrap()
                .iter()
                .all(|java| java.managed_directory.is_none())
        );
    }

    #[tokio::test]
    async fn download_abort_is_prompt_and_staging_keeps_existing_runtime() {
        use std::{io::Write, net::TcpListener, sync::Arc};
        let root = tempfile::tempdir().unwrap();
        let paths = LauncherPaths::new(root.path());
        fs::create_dir_all(paths.java()).unwrap();
        fs::write(paths.java().join("existing"), b"keep").unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = [0; 4096];
            let _ = stream.read(&mut request);
            let _ = stream.write_all(
                b"HTTP/1.1 200 OK\r\nContent-Length: 131072\r\nConnection: close\r\n\r\n",
            );
            for _ in 0..16 {
                if stream.write_all(&[b'x'; 8192]).is_err() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
        });
        let control = DownloadControl::default();
        let abort = control.clone();
        let values = Arc::new(std::sync::Mutex::new(Vec::new()));
        let captured = values.clone();
        let reporter = Reporter::new(Arc::new(move |p| {
            captured.lock().unwrap().push(p.downloaded_bytes);
            if p.downloaded_bytes > 0 {
                abort.abort();
            }
        }));
        reporter.phase(JavaPhase::Downloading, "archive", 131072);
        let temporary = managed::staging(&paths).await.unwrap();
        let result = download(
            &PackageInfo {
                direct_download_uri: url,
                checksum: "a".repeat(64),
                checksum_type: "sha256".into(),
                checksum_uri: String::new(),
            },
            131072,
            &temporary.path().join("archive"),
            &control,
            &reporter,
        )
        .await;
        assert_eq!(result.unwrap_err(), crate::mod_catalog::DOWNLOAD_ABORTED);
        drop(temporary);
        server.join().unwrap();
        let values = values.lock().unwrap();
        assert!(values.iter().any(|n| *n > 0 && *n < 131072));
        assert!(values.windows(2).all(|p| p[0] <= p[1]));
        assert_eq!(fs::read(paths.java().join("existing")).unwrap(), b"keep");
        assert_eq!(fs::read_dir(paths.java()).unwrap().count(), 1);
    }
    #[tokio::test]
    async fn abort_cancels_waiting_for_response_headers() {
        use std::{io::Write, net::TcpListener, sync::Arc};
        let root = tempfile::tempdir().unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let (received, wait_for_request) = tokio::sync::oneshot::channel();
        let (release_headers, wait_for_release) = std::sync::mpsc::channel();
        let sent = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let sent_in_server = sent.clone();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = [0; 4096];
            let _ = stream.read(&mut request);
            let _ = received.send(());
            let _ = wait_for_release.recv_timeout(Duration::from_secs(3));
            sent_in_server.store(true, std::sync::atomic::Ordering::SeqCst);
            let _ = stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n");
        });
        let control = DownloadControl::default();
        let abort = control.clone();
        tokio::spawn(async move {
            let _ = wait_for_request.await;
            abort.abort();
        });
        let result = download(
            &PackageInfo {
                direct_download_uri: url,
                checksum: "a".repeat(40),
                checksum_type: "sha1".into(),
                checksum_uri: String::new(),
            },
            1,
            &root.path().join("archive"),
            &control,
            &Reporter::new(Arc::new(|_| {})),
        )
        .await;
        assert_eq!(result.unwrap_err(), crate::mod_catalog::DOWNLOAD_ABORTED);
        assert!(!sent.load(std::sync::atomic::Ordering::SeqCst));
        assert!(!root.path().join("archive").exists());
        release_headers.send(()).unwrap();
        server.join().unwrap();
    }
    #[test]
    fn downloads_require_provider_url_and_real_checksum() {
        let mut info = PackageInfo {
            direct_download_uri: "https://cdn.azul.com/zulu/bin/runtime.tar.gz".into(),
            checksum: "a".repeat(64),
            checksum_type: "sha256".into(),
            checksum_uri: String::new(),
        };
        assert!(validate_download(&info, "zulu").is_ok());
        assert!(validate_download(&info, "temurin").is_err());
        info.checksum.clear();
        assert!(validate_download(&info, "zulu").is_err());
        assert!(!safe_path(Path::new("../../outside")));
        assert!(!safe_path(Path::new("/outside")));
    }
    #[cfg(not(target_os = "windows"))]
    #[test]
    fn extraction_streams_files_and_rejects_external_symlinks() {
        let root = tempfile::tempdir().unwrap();
        let archive = root.path().join("java.tar.gz");
        let write = |outside: bool| {
            let mut builder = tar::Builder::new(flate2::write::GzEncoder::new(
                fs::File::create(&archive).unwrap(),
                flate2::Compression::default(),
            ));
            let mut header = tar::Header::new_gnu();
            header.set_size(4);
            header.set_mode(0o755);
            header.set_cksum();
            builder
                .append_data(&mut header, "jdk/bin/java", &b"java"[..])
                .unwrap();
            if outside {
                let mut header = tar::Header::new_gnu();
                header.set_entry_type(tar::EntryType::Symlink);
                header.set_size(0);
                header.set_mode(0o755);
                header.set_cksum();
                builder
                    .append_link(&mut header, "jdk/link", "../../outside")
                    .unwrap();
            }
            builder.into_inner().unwrap().finish().unwrap();
        };
        write(false);
        let good = root.path().join("good");
        fs::create_dir(&good).unwrap();
        extract(&archive, &good).unwrap();
        assert_eq!(fs::read(good.join("jdk/bin/java")).unwrap(), b"java");
        write(true);
        let bad = root.path().join("bad");
        fs::create_dir(&bad).unwrap();
        assert!(extract(&archive, &bad).is_err());
        assert!(!root.path().join("outside").exists());
    }
}
