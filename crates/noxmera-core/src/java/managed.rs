//! The Java installations found on this computer, and those the launcher downloaded, which are
//! the only ones it may delete.
use super::*;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::io::Write;
#[derive(Clone, Debug)]
pub struct InstalledJava {
    pub executable: PathBuf,
    pub version: String,
    pub major: u32,
    pub architecture: String,
    pub vendor: String,
    pub managed_directory: Option<PathBuf>,
}
#[derive(Serialize, Deserialize)]
struct Marker {
    provider: String,
    id: String,
    executable: PathBuf,
}
const MARKER: &str = ".noxmera-runtime.json";
pub(super) fn inspect_home(home: &Path) -> Option<InstalledJava> {
    let mut text = String::new();
    fs::File::open(home.join("release"))
        .ok()?
        .take(32769)
        .read_to_string(&mut text)
        .ok()?;
    if text.len() > 32768 {
        return None;
    }
    let version = property(&text, "JAVA_VERSION")?;
    let major = major_version(version)?;
    let executable = home.join("bin").join(java_name());
    let detected;
    let arch = if let Some(arch) = property(&text, "OS_ARCH") {
        normalize_arch(arch)
    } else {
        detected = binary_architecture(&executable)?;
        detected
    };
    if version.len() > 128
        || !(1..=256).contains(&major)
        || !matches!(arch, "x86_64" | "aarch64" | "x86")
    {
        return None;
    }
    if !executable.is_file() {
        return None;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if fs::metadata(&executable).ok()?.permissions().mode() & 0o111 == 0 {
            return None;
        }
    }
    Some(InstalledJava {
        executable: fs::canonicalize(executable).ok()?,
        version: version.to_owned(),
        major,
        architecture: arch.into(),
        vendor: property(&text, "IMPLEMENTOR")
            .unwrap_or("Java")
            .chars()
            .take(128)
            .collect(),
        managed_directory: None,
    })
}
/// Mojang strips OS_ARCH from release. Identify the executable header without running it.
fn binary_architecture(path: &Path) -> Option<&'static str> {
    use std::io::{Seek, SeekFrom};
    let mut file = fs::File::open(path).ok()?;
    let mut header = [0u8; 64];
    file.read_exact(&mut header).ok()?;
    if header[..4] == [0x7f, b'E', b'L', b'F'] {
        let machine = match header[5] {
            1 => u16::from_le_bytes([header[18], header[19]]),
            2 => u16::from_be_bytes([header[18], header[19]]),
            _ => return None,
        };
        return match machine {
            62 => Some("x86_64"),
            183 => Some("aarch64"),
            3 => Some("x86"),
            _ => None,
        };
    }
    let magic = &header[..4];
    let cpu = if magic == [0xcf, 0xfa, 0xed, 0xfe] || magic == [0xce, 0xfa, 0xed, 0xfe] {
        u32::from_le_bytes(header[4..8].try_into().ok()?)
    } else if magic == [0xfe, 0xed, 0xfa, 0xcf] || magic == [0xfe, 0xed, 0xfa, 0xce] {
        u32::from_be_bytes(header[4..8].try_into().ok()?)
    } else if header[..2] == *b"MZ" {
        let offset = u32::from_le_bytes(header[60..64].try_into().ok()?) as u64;
        if offset > 1024 * 1024 {
            return None;
        }
        file.seek(SeekFrom::Start(offset)).ok()?;
        let mut pe = [0u8; 6];
        file.read_exact(&mut pe).ok()?;
        if pe[..4] != [b'P', b'E', 0, 0] {
            return None;
        }
        return match u16::from_le_bytes([pe[4], pe[5]]) {
            0x8664 => Some("x86_64"),
            0xaa64 => Some("aarch64"),
            0x14c => Some("x86"),
            _ => None,
        };
    } else {
        return None;
    };
    match cpu {
        0x0100000c => Some("aarch64"),
        0x01000007 => Some("x86_64"),
        7 => Some("x86"),
        _ => None,
    }
}
pub fn list_installations(paths: &LauncherPaths) -> Result<Vec<InstalledJava>, String> {
    let mut budget = 2048;
    let mut homes = Vec::new();
    let mut seen = HashSet::new();
    for root in discovery_roots(paths) {
        scan(&root, 3, &mut budget, &mut homes, &mut seen);
    }
    for java in &mut homes {
        java.managed_directory = managed_parent(paths, &java.executable);
        if java.vendor == "Java"
            && java.managed_directory.as_ref().is_some_and(|p| {
                p.file_name()
                    .is_some_and(|n| n.to_string_lossy().contains("-mojang-"))
            })
        {
            java.vendor = "Mojang".into();
        }
    }
    homes.sort_by(|a, b| {
        b.major
            .cmp(&a.major)
            .then(a.architecture.cmp(&b.architecture))
            .then(a.version.cmp(&b.version))
            .then(a.executable.cmp(&b.executable))
    });
    Ok(homes)
}
fn scan(
    root: &Path,
    depth: usize,
    budget: &mut usize,
    homes: &mut Vec<InstalledJava>,
    seen: &mut HashSet<PathBuf>,
) {
    if *budget == 0 {
        return;
    }
    *budget -= 1;
    for home in [root.to_path_buf(), root.join("Contents/Home")] {
        if let Some(java) = inspect_home(&home)
            && seen.insert(java.executable.clone())
        {
            homes.push(java);
        }
    }
    if depth == 0 {
        return;
    }
    if let Ok(entries) = fs::read_dir(root) {
        for entry in entries.take(128).flatten() {
            if entry.file_name().to_string_lossy().starts_with('.') {
                continue;
            }
            if entry.file_type().is_ok_and(|f| f.is_dir()) {
                scan(&entry.path(), depth - 1, budget, homes, seen);
            }
        }
    }
}
fn managed_parent(paths: &LauncherPaths, executable: &Path) -> Option<PathBuf> {
    let root = fs::canonicalize(paths.java()).ok()?;
    let relative = executable.strip_prefix(&root).ok()?;
    let child = root.join(relative.components().next()?.as_os_str());
    if !fs::symlink_metadata(&child).ok()?.is_dir() {
        return None;
    }
    // Older Noxmera installers used this exact directory contract without a marker.
    // Do not adopt arbitrary folders or bypass an invalid marker on a new runtime.
    if matches!(fs::symlink_metadata(child.join(MARKER)), Err(error) if error.kind() == std::io::ErrorKind::NotFound)
    {
        let home = executable.parent()?.parent()?;
        let java = inspect_home(home)?;
        let name = child.file_name()?.to_str()?;
        return PROVIDERS
            .iter()
            .take(3)
            .any(|(provider, _)| {
                name == format!("java-{}-{}-{}", java.major, java.architecture, provider)
            })
            .then_some(child);
    }
    let marker_path = crate::storage::safe_relative(&child, MARKER).ok()?;
    let mut bytes = Vec::new();
    fs::File::open(marker_path)
        .ok()?
        .take(8193)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.len() > 8192 {
        return None;
    }
    let marker: Marker = serde_json::from_slice(&bytes).ok()?;
    if !safe_path(&marker.executable)
        || fs::canonicalize(child.join(marker.executable))
            .ok()?
            .as_path()
            != executable
    {
        return None;
    }
    Some(child)
}
pub(super) async fn staging(paths: &LauncherPaths) -> Result<tempfile::TempDir, String> {
    let runtimes = paths.java();
    tokio::task::spawn_blocking(move || {
        fs::create_dir_all(&runtimes).map_err(|e| e.to_string())?;
        tempfile::Builder::new()
            .prefix(".noxmera-java-")
            .tempdir_in(runtimes)
            .map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}
fn install_lock(paths: &LauncherPaths, control: &DownloadControl) -> Result<fs::File, String> {
    let path = crate::storage::safe_relative(&paths.java(), ".install.lock")?;
    let lock = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(path)
        .map_err(|e| e.to_string())?;
    loop {
        control.check()?;
        match lock.try_lock() {
            Ok(()) => return Ok(lock),
            Err(std::fs::TryLockError::WouldBlock) => std::thread::sleep(Duration::from_millis(20)),
            Err(e) => return Err(e.to_string()),
        }
    }
}
pub(super) fn publish(
    paths: &LauncherPaths,
    extracted: &Path,
    requirement: &RuntimeRequirement,
    provider: &str,
    id: &str,
    control: &DownloadControl,
    reporter: &Reporter,
) -> Result<JavaInstallation, String> {
    control.check()?;
    let java = find_in(extracted, requirement, 3, &mut 1024)
        .ok_or("El paquete no contiene un Java compatible")?;
    let relative = java
        .executable
        .strip_prefix(fs::canonicalize(extracted).map_err(|e| e.to_string())?)
        .map_err(|_| "Ejecutable fuera del runtime")?
        .to_path_buf();
    let filename = format!(
        "java-{}-{}-{}-{}",
        requirement.major,
        normalize_arch(&requirement.architecture),
        provider,
        id
    );
    crate::storage::validate_portable_name(&filename)?;
    let destination = crate::storage::safe_relative(&paths.java(), &filename)?;
    let _lock = install_lock(paths, control)?;
    if destination.exists() {
        control.check()?;
        return find_in(&destination, requirement, 3, &mut 1024)
            .ok_or_else(|| "Existe un runtime inválido; revisa instalaciones Java".into());
    }
    let marker = Marker {
        provider: provider.into(),
        id: id.into(),
        executable: relative.clone(),
    };
    let marker_path = crate::storage::safe_relative(extracted, MARKER)?;
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(marker_path)
        .map_err(|e| e.to_string())?;
    file.write_all(&serde_json::to_vec(&marker).map_err(|e| e.to_string())?)
        .map_err(|e| e.to_string())?;
    file.sync_all().map_err(|e| e.to_string())?;
    // Windows cannot rename the runtime directory while its marker is open.
    drop(file);
    control.begin_commit()?;
    reporter.phase(JavaPhase::Installing, provider, 0);
    fs::rename(extracted, &destination).map_err(|e| e.to_string())?;
    Ok(JavaInstallation {
        executable: fs::canonicalize(destination.join(relative)).map_err(|e| e.to_string())?,
    })
}
/// Only launcher-owned runtimes may be removed. The launcher default and open
/// drafts stay protected; instances that selected it go back to automatic Java
/// (another compatible one, or the download offer at launch). Returns their names.
pub fn remove_installation(
    paths: &LauncherPaths,
    executable: &Path,
) -> Result<Vec<String>, String> {
    let executable = fs::canonicalize(executable).map_err(|e| e.to_string())?;
    let directory = managed_parent(paths, &executable)
        .ok_or("Solo se pueden eliminar runtimes descargados por Noxmera")?;
    let control = DownloadControl::default();
    let _lock = install_lock(paths, &control)?;
    let references = |path: &str| {
        fs::canonicalize(path).is_ok_and(|p| p.starts_with(&directory))
            || Path::new(path).starts_with(&directory)
    };
    if crate::launcher_settings::LauncherSettings::load(paths.root())?
        .java
        .executable
        .as_deref()
        .is_some_and(references)
    {
        return Err("Este Java está seleccionado en los ajustes del launcher".into());
    }
    let store = crate::InstanceStore::new(paths.clone());
    let mut selected_by = Vec::new();
    for name in store.names().map_err(|e| e.to_string())? {
        let document = store.load(&name).map_err(|e| e.to_string())?;
        if document
            .instance
            .java_bin
            .as_deref()
            .is_some_and(references)
        {
            selected_by.push(name);
        }
    }
    // Move it out of discovery before removal; no external/system directories are accepted.
    let trash = tempfile::Builder::new()
        .prefix(".noxmera-java-remove-")
        .tempdir_in(paths.java())
        .map_err(|e| e.to_string())?;
    let drafts = super::drafts::guard_removal(&directory)?;
    // Windows refuses to move a runtime whose files are open: nothing changes then.
    // Keep its folder name, which is what the Recycle Bin shows.
    let moved = trash
        .path()
        .join(directory.file_name().unwrap_or("runtime".as_ref()));
    fs::rename(&directory, &moved).map_err(|_| {
        "No se pudo eliminar este Java: puede estar en uso. Cierra Minecraft e inténtalo de nuevo"
    })?;
    drop(drafts); // Keep the short rename atomic with draft updates, not recursive cleanup.
    // The runtime is gone: a stale path would only fail at launch. Without it the
    // instance discovers another compatible Java or offers the download.
    for name in &selected_by {
        let document = store.load(name).map_err(|e| e.to_string())?;
        if !document
            .instance
            .java_bin
            .as_deref()
            .is_some_and(references)
        {
            continue;
        }
        let mut settings = crate::InstanceSettings::from(&document.instance);
        settings.java_bin = None;
        store
            .save_settings(name, &settings, Some(document.revision()))
            .map_err(|e| e.to_string())?;
    }
    // Like every Delete, to the Recycle Bin; only if that fails is it removed here.
    if crate::trash::move_one_to_trash(&moved).is_err() {
        trash.close().map_err(|e| e.to_string())?;
    }
    Ok(selected_by)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn home(path: &Path, major: u32) {
        fs::create_dir_all(path.join("bin")).unwrap();
        fs::write(
            path.join("bin").join(java_name()),
            b"fixture, never executed",
        )
        .unwrap();
        fs::write(
            path.join("release"),
            format!(
                "JAVA_VERSION=\"{major}.0.1\"\nOS_ARCH=\"{}\"\nIMPLEMENTOR=\"Fixture\"\n",
                std::env::consts::ARCH
            ),
        )
        .unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(path.join("bin/java"), fs::Permissions::from_mode(0o755)).unwrap();
        }
    }
    #[test]
    fn custom_java_checks_known_architecture_without_executing_wrappers() {
        let root = tempfile::tempdir().unwrap();
        let java_home = root.path().join("jdk");
        home(&java_home, 21);
        let executable = java_home.join("bin").join(java_name());
        let architecture = std::env::consts::ARCH;
        let other = if architecture == "aarch64" {
            "x86_64"
        } else {
            "aarch64"
        };
        assert!(super::super::check_architecture(&executable, architecture).is_ok());
        assert!(super::super::check_architecture(&executable, other).is_err());
        let wrapper = java_home.join("bin/custom-wrapper");
        fs::write(&wrapper, b"never executed").unwrap();
        assert!(super::super::check_architecture(&wrapper, other).is_ok());
    }
    #[test]
    fn inventory_and_removal_preserve_system_and_referenced_runtimes() {
        let root = tempfile::tempdir().unwrap();
        let paths = LauncherPaths::new(root.path());
        fs::create_dir_all(paths.java()).unwrap();
        let staging = tempfile::tempdir_in(paths.java()).unwrap();
        let extracted = staging.path().join("runtime");
        home(&extracted.join("jdk/Contents/Home"), 21);
        let requirement = RuntimeRequirement {
            major: 21,
            architecture: std::env::consts::ARCH.into(),
        };
        let reporter = Reporter::new(std::sync::Arc::new(|_| {}));
        let java = publish(
            &paths,
            &extracted,
            &requirement,
            "fixture",
            "id",
            &DownloadControl::default(),
            &reporter,
        )
        .unwrap();
        let original = fs::read(&java.executable).unwrap();
        let again = staging.path().join("another");
        home(&again, 21);
        assert_eq!(
            publish(
                &paths,
                &again,
                &requirement,
                "fixture",
                "id",
                &DownloadControl::default(),
                &reporter
            )
            .unwrap()
            .executable,
            java.executable
        );
        let inventory = list_installations(&paths).unwrap();
        let installed = inventory
            .iter()
            .find(|j| j.executable == java.executable)
            .unwrap();
        assert_eq!(installed.version, "21.0.1");
        assert!(installed.managed_directory.is_some());
        let mut global = crate::launcher_settings::LauncherSettings::default();
        global.java.executable = Some(java.executable.display().to_string());
        global.save(root.path()).unwrap();
        assert!(
            remove_installation(&paths, &java.executable)
                .unwrap_err()
                .contains("launcher")
        );
        global.java.executable = None;
        global.save(root.path()).unwrap();
        let store = crate::InstanceStore::new(paths.clone());
        let mut instance = crate::Instance::new("Uses Java".into(), "1.21.1".into());
        instance.java_bin = Some(java.executable.display().to_string());
        store.create(&instance).unwrap();
        let draft = super::super::DraftProtection::default();
        draft.set(&java.executable.to_string_lossy());
        assert!(
            remove_installation(&paths, &java.executable)
                .unwrap_err()
                .contains("borrador")
        );
        assert_eq!(fs::read(&java.executable).unwrap(), original);
        assert!(store.load("Uses Java").unwrap().instance.java_bin.is_some());
        draft.set("");
        // Selected by an instance: removed, and the instance goes back to automatic Java.
        assert_eq!(
            remove_installation(&paths, &java.executable).unwrap(),
            vec!["Uses Java".to_owned()]
        );
        assert!(!java.executable.exists());
        assert!(store.load("Uses Java").unwrap().instance.java_bin.is_none());
        let external = root.path().join("unmanaged");
        home(&external, 17);
        assert!(remove_installation(&paths, &external.join("bin").join(java_name())).is_err());
        assert!(external.exists());
    }
    #[test]
    fn legacy_launcher_runtimes_are_removable_but_unrecognized_folders_are_not() {
        let root = tempfile::tempdir().unwrap();
        let paths = LauncherPaths::new(root.path());
        let directory = paths
            .java()
            .join(format!("java-17-{}-temurin", std::env::consts::ARCH));
        let java_home = directory.join("jdk-17-jre/Contents/Home");
        home(&java_home, 17);
        let executable = fs::canonicalize(java_home.join("bin").join(java_name())).unwrap();
        assert_eq!(
            managed_parent(&paths, &executable),
            Some(fs::canonicalize(&directory).unwrap())
        );
        let mut instance = crate::Instance::new("Legacy user".into(), "1.18".into());
        instance.java_bin = Some(executable.display().to_string());
        let store = crate::InstanceStore::new(paths.clone());
        store.create(&instance).unwrap();
        // An invalid new marker must not fall back to the legacy naming convention.
        fs::write(directory.join(MARKER), b"invalid").unwrap();
        assert!(remove_installation(&paths, &executable).is_err());
        assert!(executable.exists());
        assert!(
            store
                .load("Legacy user")
                .unwrap()
                .instance
                .java_bin
                .is_some()
        );
        fs::remove_file(directory.join(MARKER)).unwrap();
        assert_eq!(
            remove_installation(&paths, &executable).unwrap(),
            vec!["Legacy user".to_owned()]
        );
        assert!(!directory.exists());
        assert!(
            store
                .load("Legacy user")
                .unwrap()
                .instance
                .java_bin
                .is_none()
        );
        let arbitrary = paths.java().join("my-java");
        home(&arbitrary, 17);
        assert!(remove_installation(&paths, &arbitrary.join("bin").join(java_name())).is_err());
        let mismatched = paths
            .java()
            .join(format!("java-21-{}-zulu", std::env::consts::ARCH));
        home(&mismatched, 17);
        assert!(remove_installation(&paths, &mismatched.join("bin").join(java_name())).is_err());
        #[cfg(unix)]
        {
            let link = paths
                .java()
                .join(format!("java-17-{}-zulu", std::env::consts::ARCH));
            std::os::unix::fs::symlink(&arbitrary, &link).unwrap();
            assert!(remove_installation(&paths, &link.join("bin/java")).is_err());
        }
        assert!(arbitrary.exists());
        assert!(mismatched.exists());
    }
    #[test]
    fn cancelled_publication_never_exposes_a_new_runtime() {
        let root = tempfile::tempdir().unwrap();
        let paths = LauncherPaths::new(root.path());
        fs::create_dir_all(paths.java()).unwrap();
        let staging = tempfile::tempdir_in(paths.java()).unwrap();
        home(staging.path(), 21);
        let control = DownloadControl::default();
        control.abort();
        assert!(
            publish(
                &paths,
                staging.path(),
                &RuntimeRequirement {
                    major: 21,
                    architecture: std::env::consts::ARCH.into()
                },
                "fixture",
                "aborted",
                &control,
                &Reporter::new(std::sync::Arc::new(|_| {}))
            )
            .is_err()
        );
        assert!(
            !paths
                .java()
                .join(format!(
                    "java-21-{}-fixture-aborted",
                    std::env::consts::ARCH
                ))
                .exists()
        );
    }
}

#[cfg(test)]
mod header_tests {
    use super::*;
    #[test]
    fn stripped_release_uses_macho_elf_or_pe_without_execution() {
        let root = tempfile::tempdir().unwrap();
        let home = root.path();
        fs::create_dir(home.join("bin")).unwrap();
        let executable = home.join("bin").join(java_name());
        fs::write(home.join("release"), "JAVA_VERSION=\"25.0.1\"\n").unwrap();
        let write = |bytes: &[u8]| {
            fs::write(&executable, bytes).unwrap();
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                fs::set_permissions(&executable, fs::Permissions::from_mode(0o755)).unwrap();
            }
        };
        let mut header = [0u8; 64];
        header[..4].copy_from_slice(&[0xcf, 0xfa, 0xed, 0xfe]);
        header[4..8].copy_from_slice(&0x0100000cu32.to_le_bytes());
        write(&header);
        assert_eq!(inspect_home(home).unwrap().architecture, "aarch64");
        header = [0u8; 64];
        header[..4].copy_from_slice(&[0x7f, b'E', b'L', b'F']);
        header[5] = 1;
        header[18..20].copy_from_slice(&62u16.to_le_bytes());
        write(&header);
        assert_eq!(inspect_home(home).unwrap().architecture, "x86_64");
        let mut pe = vec![0u8; 128];
        pe[..2].copy_from_slice(b"MZ");
        pe[60..64].copy_from_slice(&64u32.to_le_bytes());
        pe[64..68].copy_from_slice(b"PE\0\0");
        pe[68..70].copy_from_slice(&0xaa64u16.to_le_bytes());
        write(&pe);
        assert_eq!(inspect_home(home).unwrap().architecture, "aarch64");
        pe[60..64].copy_from_slice(&(2 * 1024 * 1024u32).to_le_bytes());
        write(&pe);
        assert!(inspect_home(home).is_none());
        write(b"plain text, never run as Java");
        assert!(inspect_home(home).is_none());
    }
}
