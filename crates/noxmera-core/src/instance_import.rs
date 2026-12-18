//! Installed launcher profiles, not modpack ZIPs. Source data is never changed.
#[cfg(feature = "mods")]
pub(crate) mod archive;
mod copy;
mod icons;
#[cfg(feature = "mods")]
mod modrinth;
mod origin;
mod telemetry;
#[cfg(feature = "mods")]
pub use archive::{export_zip, inspect_zip};
pub use icons::{SourceIcon, source_icon_bytes};
pub use origin::{ImportStatus, imported_statuses};

use crate::{Instance, storage::validate_portable_name};
use serde_json::Value;
use std::{
    collections::BTreeMap,
    fs,
    io::Read,
    path::{Path, PathBuf},
};

pub use copy::{ImportPhase, ImportProgress, duplicate_instance, import_instance};

const MAX_CANDIDATES: usize = 1_000;
const MAX_WARNINGS: usize = 20;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    Prism,
    CurseForge,
    ModrinthApp,
    MultiMC,
}
impl Source {
    /// Launchers in the order Import and Settings show them.
    pub const ALL: [Self; 4] = [
        Self::Prism,
        Self::CurseForge,
        Self::ModrinthApp,
        Self::MultiMC,
    ];
    pub fn label(self) -> &'static str {
        match self {
            Self::Prism => "Prism Launcher",
            Self::CurseForge => "CurseForge",
            Self::ModrinthApp => "Modrinth App",
            Self::MultiMC => "MultiMC",
        }
    }
    /// Short name for buttons.
    pub fn short_label(self) -> &'static str {
        match self {
            Self::Prism => "Prism",
            Self::ModrinthApp => "Modrinth",
            other => other.label(),
        }
    }
    fn marker(self) -> &'static str {
        if self == Self::CurseForge {
            "minecraftinstance.json"
        } else {
            "mmc-pack.json"
        }
    }
}

#[derive(Clone, Debug)]
pub struct DetectedInstance {
    pub source: Source,
    pub directory: PathBuf,
    pub game_dir: PathBuf,
    pub instance: Instance,
    /// ZIP profiles use their archive path as their stable source identity.
    pub archive: Option<PathBuf>,
    pub icon: Option<SourceIcon>,
}

#[derive(Default, Debug)]
pub struct ScanReport {
    pub instances: Vec<DetectedInstance>,
    pub warnings: Vec<String>,
}
impl ScanReport {
    pub fn merge(&mut self, report: Self) {
        for instance in report.instances {
            if self.instances.len() < MAX_CANDIDATES
                && !self
                    .instances
                    .iter()
                    .any(|old| old.directory == instance.directory)
            {
                self.instances.push(instance);
            }
        }
        for warning in report.warnings {
            self.warn(warning);
        }
        self.instances
            .sort_by(|a, b| a.instance.name.cmp(&b.instance.name));
    }
    fn warn(&mut self, warning: String) {
        if self.warnings.len() < MAX_WARNINGS {
            self.warnings.push(warning);
        }
    }
}

/// A short list of known data locations; never recursively searches a user's drive.
pub fn default_roots() -> Vec<(Source, PathBuf)> {
    let mut roots = Vec::new();
    let home =
        std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(PathBuf::from);
    if let Some(appdata) = std::env::var_os("APPDATA") {
        roots.push((Source::Prism, PathBuf::from(appdata).join("PrismLauncher")));
    }
    if let Some(home) = home {
        if cfg!(target_os = "macos") {
            roots.push((
                Source::Prism,
                home.join("Library/Application Support/PrismLauncher"),
            ));
        } else if cfg!(target_os = "linux") {
            let data = std::env::var_os("XDG_DATA_HOME")
                .map(PathBuf::from)
                .unwrap_or_else(|| home.join(".local/share"));
            roots.push((Source::Prism, data.join("PrismLauncher")));
            roots.push((
                Source::Prism,
                home.join(".var/app/org.prismlauncher.PrismLauncher/data/PrismLauncher"),
            ));
        }
        for relative in [
            "curseforge/minecraft/Instances",
            "Documents/curseforge/minecraft/Instances",
            "Documents/Curse/Minecraft/Instances",
        ] {
            roots.push((Source::CurseForge, home.join(relative)));
        }
    }
    if let Some(documents) = dirs::document_dir() {
        for relative in [
            "curseforge/minecraft/Instances",
            "Curse/Minecraft/Instances",
        ] {
            roots.push((Source::CurseForge, documents.join(relative)));
        }
    }
    #[cfg(feature = "mods")]
    roots.extend(modrinth::default_root().map(|root| (Source::ModrinthApp, root)));
    roots
}

pub fn detect_default() -> ScanReport {
    detect_sources(&[Source::Prism, Source::CurseForge])
}

/// Discover only requested launchers; selecting one never parses the other's profiles.
pub fn detect_sources(sources: &[Source]) -> ScanReport {
    let mut result = ScanReport::default();
    let mut seen = std::collections::HashSet::new();
    for (source, path) in default_roots() {
        if sources.contains(&source)
            && path.is_dir()
            && seen.insert(fs::canonicalize(&path).unwrap_or_else(|_| path.clone()))
        {
            match scan(source, &path) {
                Ok(report) => result.merge(report),
                Err(error) => result.warn(error),
            }
        }
    }
    result
}

/// Accept a launcher installation/data root, its Instances folder or one profile.
pub fn scan(source: Source, selected: &Path) -> Result<ScanReport, String> {
    let selected =
        fs::canonicalize(selected).map_err(|e| format!("{}: {e}", selected.display()))?;
    regular_dir(&selected)?;
    if source == Source::ModrinthApp {
        #[cfg(feature = "mods")]
        return modrinth::scan(&selected);
        #[cfg(not(feature = "mods"))]
        return Err("Este build no admite Modrinth App".into());
    }
    let mut report = ScanReport::default();
    if has_metadata(source, &selected) {
        let mut candidate = read_instance(source, &selected)?;
        candidate.icon = icons::detect(&candidate, &selected);
        report.instances.push(candidate);
        return Ok(report);
    }
    let mut root = selected.clone();
    if source != Source::CurseForge {
        let configs: &[&str] = if source == Source::Prism {
            &["prismlauncher.cfg"]
        } else {
            &["multimc.cfg", "MultiMC.cfg"]
        };
        for config in configs {
            let path = selected.join(config);
            if path.is_file() {
                let config = read_ini(&path)?;
                if let Some(instances) = config.get("InstanceDir").filter(|s| !s.is_empty()) {
                    root = selected.join(instances);
                } else {
                    root = selected.join("instances");
                }
                break;
            }
        }
        if root == selected && selected.join("instances").is_dir() {
            root = selected.join("instances");
        }
    } else {
        for relative in ["minecraft/Instances", "Instances"] {
            if selected.join(relative).is_dir() {
                root = selected.join(relative);
                break;
            }
        }
    }
    regular_dir(&root)?;
    let mut count = 0;
    for entry in fs::read_dir(&root).map_err(|e| e.to_string())? {
        let entry = entry.map_err(|e| e.to_string())?;
        count += 1;
        if count > MAX_CANDIDATES {
            report.warn(
                "Se alcanzó el límite de 1000 carpetas; selecciona una carpeta más específica"
                    .into(),
            );
            break;
        }
        let path = entry.path();
        if !has_metadata(source, &path) {
            continue;
        }
        match read_instance(source, &path) {
            Ok(mut instance) => {
                instance.icon = icons::detect(&instance, &selected);
                report.instances.push(instance);
            }
            Err(error) => report.warn(format!("{}: {error}", path.display())),
        }
    }
    report
        .instances
        .sort_by(|a, b| a.instance.name.cmp(&b.instance.name));
    Ok(report)
}

fn has_metadata(source: Source, directory: &Path) -> bool {
    match source {
        // Its metadata lives in the app database, not in the profile folder.
        Source::ModrinthApp => false,
        Source::CurseForge => directory.join(source.marker()).is_file(),
        Source::Prism | Source::MultiMC => {
            directory.join(source.marker()).is_file() || directory.join("instance.cfg").is_file()
        }
    }
}

fn read_instance(source: Source, directory: &Path) -> Result<DetectedInstance, String> {
    if source == Source::ModrinthApp {
        #[cfg(feature = "mods")]
        return modrinth::read(directory);
        #[cfg(not(feature = "mods"))]
        return Err("Este build no admite Modrinth App".into());
    }
    regular_dir(directory)?;
    let directory = fs::canonicalize(directory).map_err(|e| e.to_string())?;
    let fallback = directory
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("Imported");
    let (instance, game_dir) = if source == Source::CurseForge {
        let json: Value = serde_json::from_slice(&read_bounded(
            &directory.join(source.marker()),
            8 * 1024 * 1024,
        )?)
        .map_err(|e| e.to_string())?;
        let version = required(&json, "gameVersion")?;
        let mut instance = Instance::new(
            portable_name(json["name"].as_str().unwrap_or(fallback)),
            version.into(),
        );
        validate_version(version)?;
        if let Some(loader) = json.get("baseModLoader").filter(|v| !v.is_null()) {
            let name = loader["name"].as_str().unwrap_or_default();
            let maven = loader["mavenVersionString"].as_str().unwrap_or_default();
            let (kind, mut loader_version) = [
                ("fabric", "net.fabricmc:fabric-loader:"),
                ("forge", "net.minecraftforge:forge:"),
                ("neoforge", "net.neoforged:neoforge:"),
                ("neoforge", "net.neoforged:forge:"),
                ("quilt", "org.quiltmc:quilt-loader:"),
            ]
            .into_iter()
            .find_map(|(kind, prefix)| maven.strip_prefix(prefix).map(|v| (kind, v)))
            .or_else(|| {
                ["fabric", "forge", "neoforge", "quilt"]
                    .into_iter()
                    .find_map(|kind| name.strip_prefix(&format!("{kind}-")).map(|v| (kind, v)))
            })
            .ok_or_else(|| format!("Loader no compatible: {name}"))?;
            loader_version = loader_version
                .strip_prefix(&format!("{version}-"))
                .unwrap_or(loader_version);
            loader_version = loader_version
                .strip_suffix(&format!("-{version}"))
                .unwrap_or(loader_version);
            set_loader(&mut instance, kind, loader_version)?;
        }
        (instance, directory.clone())
    } else {
        let config = read_ini(&directory.join("instance.cfg"))?;
        if config
            .get("InstanceType")
            .is_some_and(|kind| kind != "OneSix")
        {
            return Err(
                "Solo se admiten instancias OneSix; esta instancia usa un formato legacy".into(),
            );
        }
        for folder in ["patches", "jarmods"] {
            let path = directory.join(folder);
            if path.exists()
                && fs::read_dir(path)
                    .map_err(|e| e.to_string())?
                    .next()
                    .is_some()
            {
                return Err("La instancia contiene patches/jarmods personalizados que aún no se pueden importar".into());
            }
        }
        let pack: Value = serde_json::from_slice(&read_bounded(
            &directory.join(source.marker()),
            1024 * 1024,
        )?)
        .map_err(|e| e.to_string())?;
        if pack["formatVersion"].as_u64() != Some(1) {
            return Err("Formato mmc-pack.json no compatible".into());
        }
        let components = pack["components"]
            .as_array()
            .filter(|v| v.len() <= 64)
            .ok_or("components inválidos")?;
        let minecraft = components
            .iter()
            .find(|c| c["uid"] == "net.minecraft")
            .ok_or("Falta net.minecraft")?;
        let version = required(minecraft, "version")?;
        validate_version(version)?;
        let mut instance = Instance::new(
            portable_name(config.get("name").map(String::as_str).unwrap_or(fallback)),
            version.into(),
        );
        for component in components {
            let uid = required(component, "uid")?;
            let kind = match uid {
                "net.minecraft" | "org.lwjgl" | "org.lwjgl3" | "net.fabricmc.intermediary" => {
                    continue;
                }
                "net.fabricmc.fabric-loader" => "fabric",
                "net.minecraftforge" => "forge",
                "net.neoforged" => "neoforge",
                "org.quiltmc.quilt-loader" => "quilt",
                _ => return Err(format!("Componente no compatible: {uid}")),
            };
            if instance.loader.is_some() {
                return Err("La instancia contiene varios loaders".into());
            }
            set_loader(&mut instance, kind, required(component, "version")?)?;
        }
        if config
            .get("OverrideMemory")
            .is_some_and(|s| s.eq_ignore_ascii_case("true"))
        {
            let min = config.get("MinMemAlloc").and_then(|s| s.parse().ok());
            let max = config.get("MaxMemAlloc").and_then(|s| s.parse().ok());
            if min.is_some() && max.is_some() && crate::memory::arguments(min, max).is_ok() {
                instance.min_memory = min;
                instance.max_memory = max;
            }
        }
        let game_dir = if directory.join("minecraft").is_dir() {
            directory.join("minecraft")
        } else {
            directory.join(".minecraft")
        };
        (instance, game_dir)
    };
    match fs::symlink_metadata(&game_dir) {
        // A profile never launched yet legitimately has no Minecraft folder.
        Err(error)
            if source != Source::CurseForge && error.kind() == std::io::ErrorKind::NotFound => {}
        _ => regular_dir(&game_dir)?,
    }
    Ok(DetectedInstance {
        source,
        directory,
        game_dir,
        instance,
        archive: None,
        icon: None,
    })
}

fn set_loader(instance: &mut Instance, kind: &str, version: &str) -> Result<(), String> {
    let version = if matches!(kind, "forge" | "neoforge") {
        version
            .strip_prefix(&format!("{}-", instance.version))
            .unwrap_or(version)
    } else {
        version
    };
    validate_version(version)?;
    instance.loader = Some(kind.into());
    instance.loader_version = Some(version.into());
    Ok(())
}
fn validate_version(version: &str) -> Result<(), String> {
    validate_portable_name(version)?;
    if version.len() > 96
        || !version
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b".-_+".contains(&c))
    {
        return Err(format!("Versión no compatible: {version}"));
    }
    Ok(())
}
fn required<'a>(json: &'a Value, key: &str) -> Result<&'a str, String> {
    json[key]
        .as_str()
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| format!("Falta {key}"))
}
fn portable_name(name: &str) -> String {
    let mut name: String = name
        .chars()
        .map(|c| {
            if c.is_control() || "<>:\"/\\|?*".contains(c) {
                '_'
            } else {
                c
            }
        })
        .collect();
    while name.len() > 180 {
        name.pop();
    }
    name = name.trim().trim_matches('.').trim().to_owned();
    if name.is_empty() {
        name = "Imported".into();
    }
    if validate_portable_name(&name).is_err() {
        name.insert_str(0, "Imported ");
    }
    name
}
fn read_ini(path: &Path) -> Result<BTreeMap<String, String>, String> {
    let bytes = read_bounded(path, 128 * 1024)?;
    let text = String::from_utf8(bytes).map_err(|e| e.to_string())?;
    Ok(text
        .trim_start_matches('\u{feff}')
        .lines()
        .filter_map(|line| {
            let line = line.trim();
            if line.starts_with(['#', ';', '[']) {
                return None;
            }
            let (key, value) = line.split_once('=')?;
            Some((key.trim().into(), value.trim().trim_matches('"').into()))
        })
        .collect())
}
fn read_bounded(path: &Path, limit: u64) -> Result<Vec<u8>, String> {
    let meta = fs::symlink_metadata(path).map_err(|e| format!("{}: {e}", path.display()))?;
    if !meta.is_file() || is_link(&meta) {
        return Err(format!("Archivo no regular: {}", path.display()));
    }
    let mut bytes = Vec::new();
    fs::File::open(path)
        .and_then(|f| f.take(limit + 1).read_to_end(&mut bytes))
        .map_err(|e| e.to_string())?;
    if bytes.len() as u64 > limit {
        return Err(format!("Metadatos demasiado grandes: {}", path.display()));
    }
    Ok(bytes)
}
fn regular_dir(path: &Path) -> Result<(), String> {
    let meta = fs::symlink_metadata(path).map_err(|e| format!("{}: {e}", path.display()))?;
    if !meta.is_dir() || is_link(&meta) {
        return Err(format!("Carpeta no regular: {}", path.display()));
    }
    Ok(())
}
fn is_link(meta: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if meta.file_attributes() & 0x400 != 0 {
            return true;
        }
    }
    meta.file_type().is_symlink()
}

#[cfg(test)]
mod tests;
