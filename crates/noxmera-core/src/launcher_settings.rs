//! Launcher-wide preferences. Folder changes take effect on the next startup.
use serde::{Deserialize, Serialize};
use std::{
    io::{Read, Write},
    path::{Component, Path, PathBuf},
};
const MAX_SETTINGS_BYTES: usize = 32 * 1024;
#[path = "cat_settings.rs"]
mod cat;
pub use cat::{CatPack, CatScale, CatSettings};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Folders {
    pub instances: PathBuf,
    pub mods: PathBuf,
    pub icons: PathBuf,
    pub java: PathBuf,
    pub skins: PathBuf,
    pub downloads: PathBuf,
}
impl Default for Folders {
    fn default() -> Self {
        Self {
            instances: "instances".into(),
            mods: "mods".into(),
            icons: "icons".into(),
            // Preserve already installed runtimes when upgrading an existing launcher.
            java: "runtimes".into(),
            skins: "skins".into(),
            downloads: dirs::download_dir().unwrap_or_else(|| "downloads".into()),
        }
    }
}
impl Folders {
    pub fn values(&self) -> [&Path; 6] {
        [
            &self.instances,
            &self.mods,
            &self.icons,
            &self.java,
            &self.skins,
            &self.downloads,
        ]
    }
    pub fn set(&mut self, index: usize, path: PathBuf) {
        match index {
            0 => self.instances = path,
            1 => self.mods = path,
            2 => self.icons = path,
            3 => self.java = path,
            4 => self.skins = path,
            5 => self.downloads = path,
            _ => {}
        }
    }
    pub fn resolve(root: &Path, path: &Path) -> PathBuf {
        if path.is_absolute() {
            path.to_owned()
        } else {
            root.join(path)
        }
    }
    fn validate(&self) -> Result<(), String> {
        for path in self.values() {
            if path.as_os_str().is_empty()
                || path.to_string_lossy().chars().any(char::is_control)
                || (!path.is_absolute()
                    && path
                        .components()
                        .any(|part| !matches!(part, Component::Normal(_))))
            {
                return Err("Las carpetas deben tener una ruta absoluta o relativa válida".into());
            }
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ConsoleSettings {
    pub history_limit: usize,
    pub stop_on_overflow: bool,
    pub font_family: String,
    pub font_size: u16,
}
impl Default for ConsoleSettings {
    fn default() -> Self {
        Self {
            history_limit: 100_000,
            stop_on_overflow: true,
            font_family: if cfg!(target_os = "windows") {
                "Consolas"
            } else if cfg!(target_os = "macos") {
                "Menlo"
            } else {
                "monospace"
            }
            .into(),
            font_size: 12,
        }
    }
}
/// Who draws the launcher's windows (read once, when it starts).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Renderer {
    /// The graphics card, or the processor when it is an integrated one.
    #[default]
    Auto,
    Gpu,
    /// Direct3D WARP: about 44 MiB less memory, more CPU while things move.
    Cpu,
}
impl Renderer {
    /// Value of `NOXMERA_RENDERER` for the patched renderer.
    pub fn key(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Gpu => "gpu",
            Self::Cpu => "cpu",
        }
    }
}
/// Whether the interface moves (highlights that fade, menus and pages that slide in).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Animations {
    /// Off when the system turns its own off, or when the processor draws the windows.
    #[default]
    Auto,
    On,
    Off,
}
impl Animations {
    pub fn key(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::On => "on",
            Self::Off => "off",
        }
    }
}
/// Frame caps offered in Settings → Advanced (0 = the screen's rate).
pub const FRAME_CAPS: [u16; 8] = [15, 30, 45, 60, 90, 120, 144, 0];
/// Installed fonts chosen for the launcher's own windows; `None` is the bundled one.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct InterfaceFonts {
    pub text: Option<String>,
    /// Titles, card names and the name "Noxmera".
    pub titles: Option<String>,
    /// Percent of the normal size, within `SIZES`.
    pub text_size: u16,
    pub titles_size: u16,
}
impl InterfaceFonts {
    pub const SIZES: std::ops::RangeInclusive<u16> = 80..=140;
}
impl Default for InterfaceFonts {
    fn default() -> Self {
        Self {
            text: None,
            titles: None,
            text_size: 100,
            titles_size: 100,
        }
    }
}
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct MinecraftSettings {
    pub window: crate::instance_options::GameWindow,
    pub console: crate::instance_options::ConsoleWindow,
    pub time: crate::instance_options::GameTime,
    pub show_total_time: bool,
    pub always_hours: bool,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct JavaSettings {
    pub executable: Option<String>,
    pub minimum_memory: u32,
    pub maximum_memory: u32,
    pub arguments: String,
    /// The default memory was already fitted to this computer's RAM (once).
    pub memory_fitted: bool,
}
impl Default for JavaSettings {
    fn default() -> Self {
        Self {
            executable: None,
            minimum_memory: 512,
            maximum_memory: 2048,
            arguments: String::new(),
            memory_fitted: false,
        }
    }
}
impl LauncherSettings {
    /// Once per data folder: the old fixed default (512/2048 MiB) becomes half of this
    /// computer's RAM, at most 7 GiB. A value the user changed is kept. Returns whether
    /// the settings changed and should be saved.
    pub fn fit_memory_default(&mut self, total_mib: Option<u64>) -> bool {
        let Some(total) = total_mib.filter(|_| !self.java.memory_fitted) else {
            return false;
        };
        if self.java.minimum_memory == 512 && self.java.maximum_memory == 2048 {
            self.java.maximum_memory = crate::memory::default_maximum(total);
        }
        self.java.memory_fitted = true;
        true
    }
}
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ImportLocations {
    pub prism: Option<PathBuf>,
    pub curseforge: Option<PathBuf>,
    pub modrinth: Option<PathBuf>,
    pub multimc: Option<PathBuf>,
}
impl ImportLocations {
    pub fn get(&self, source: crate::instance_import::Source) -> Option<&Path> {
        match source {
            crate::instance_import::Source::Prism => self.prism.as_deref(),
            crate::instance_import::Source::CurseForge => self.curseforge.as_deref(),
            crate::instance_import::Source::ModrinthApp => self.modrinth.as_deref(),
            crate::instance_import::Source::MultiMC => self.multimc.as_deref(),
        }
    }
    pub fn set(&mut self, source: crate::instance_import::Source, path: Option<PathBuf>) {
        match source {
            crate::instance_import::Source::Prism => self.prism = path,
            crate::instance_import::Source::CurseForge => self.curseforge = path,
            crate::instance_import::Source::ModrinthApp => self.modrinth = path,
            crate::instance_import::Source::MultiMC => self.multimc = path,
        }
    }
}
/// Size of the instance cards in the main window.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CardSize {
    Small,
    #[default]
    Medium,
    Large,
}
/// Horizontal: one row per group that scrolls sideways. Vertical: cards wrap
/// into rows and the list scrolls down (like Prism).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LibraryLayout {
    #[default]
    Horizontal,
    Vertical,
}
/// Order of the cards inside each group.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LibrarySort {
    /// Most recently played or created first.
    #[default]
    Recent,
    Name,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct LibraryView {
    pub card_size: CardSize,
    pub layout: LibraryLayout,
    /// Show the Minecraft version and loader under the name.
    pub details: bool,
    pub sort: LibrarySort,
}
impl Default for LibraryView {
    fn default() -> Self {
        Self {
            card_size: CardSize::default(),
            layout: LibraryLayout::default(),
            details: true,
            sort: LibrarySort::default(),
        }
    }
}
/// Column of the editor's file lists (mods, resource packs, shader packs and
/// data packs) whose title was clicked last.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ContentColumn {
    #[default]
    Name,
    Status,
    Version,
    Date,
    Author,
}
/// Order of the editor's file lists, shared by every tab and instance.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ContentOrder {
    pub column: ContentColumn,
    pub descending: bool,
}
impl ContentOrder {
    /// A click on a column title: the same column reverses; another one starts
    /// A→Z, enabled first, or newest first for the date.
    pub fn clicked(self, column: ContentColumn) -> Self {
        if column == self.column {
            Self {
                column,
                descending: !self.descending,
            }
        } else {
            Self {
                column,
                descending: column == ContentColumn::Date,
            }
        }
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct LauncherSettings {
    pub check_updates: bool,
    pub warn_live_file_changes: bool,
    /// Before importing from another launcher, explain how to keep Microsoft
    /// Defender from scanning every copied file (Windows only).
    pub warn_defender_import: bool,
    /// Before opening an instance with little free memory (Windows only).
    pub warn_low_memory: bool,
    pub cat: CatSettings,
    pub folders: Folders,
    pub console: ConsoleSettings,
    pub fonts: InterfaceFonts,
    pub renderer: Renderer,
    /// Most frames per second the windows draw; 0 is the screen's rate.
    pub max_fps: u16,
    pub animations: Animations,
    pub minecraft: MinecraftSettings,
    pub java: JavaSettings,
    pub imports: ImportLocations,
    /// Download cache limit in MiB (one of `cache::LIMITS_MB`; 0 = unlimited).
    pub cache_limit_mb: u64,
    /// How the main window shows the instance cards.
    pub library: LibraryView,
    /// Catalog icons that are animated (GIF or WebP) keep their frames (more memory and data);
    /// off, they show their first frame.
    pub animated_icons: bool,
    /// Order of Edit → Mods, Resource packs, Shader packs and Data packs.
    pub content_order: ContentOrder,
}
impl Default for LauncherSettings {
    fn default() -> Self {
        Self {
            check_updates: true,
            warn_live_file_changes: true,
            warn_defender_import: true,
            warn_low_memory: true,
            cat: CatSettings::default(),
            folders: Folders::default(),
            console: ConsoleSettings::default(),
            fonts: InterfaceFonts::default(),
            renderer: Renderer::default(),
            max_fps: 0,
            animations: Animations::default(),
            minecraft: MinecraftSettings::default(),
            java: JavaSettings::default(),
            imports: ImportLocations::default(),
            cache_limit_mb: crate::cache::DEFAULT_LIMIT_MB,
            library: LibraryView::default(),
            animated_icons: false,
            content_order: ContentOrder::default(),
        }
    }
}
impl LauncherSettings {
    /// Resolve a launch snapshot without writing inherited values into instance files.
    pub fn resolve_launch(
        &self,
        overrides: &crate::instance_options::LaunchSettings,
    ) -> crate::instance_options::LaunchSettings {
        let mut resolved = overrides.clone();
        resolved
            .game_window
            .get_or_insert_with(|| self.minecraft.window.clone());
        resolved
            .console
            .get_or_insert_with(|| self.minecraft.console.clone());
        resolved
            .game_time
            .get_or_insert_with(|| self.minecraft.time.clone());
        // Nonempty arguments saved before global defaults existed remain overrides.
        if !overrides.override_java_arguments && overrides.java_arguments.is_empty() {
            resolved.java_arguments = self.java.arguments.clone();
        }
        resolved
    }
    pub fn resolve_instance(&self, instance: &crate::Instance) -> Result<crate::Instance, String> {
        let mut instance = instance.clone();
        instance.launch_settings = self.resolve_launch(&instance.launch_settings);
        instance.java_bin = instance.java_bin.or_else(|| self.java.executable.clone());
        instance.min_memory.get_or_insert(self.java.minimum_memory);
        instance.max_memory.get_or_insert(self.java.maximum_memory);
        crate::memory::arguments(instance.min_memory, instance.max_memory)?;
        instance.launch_settings.validate()?;
        Ok(instance)
    }
    pub fn validate(&self) -> Result<(), String> {
        self.folders.validate()?;
        if !crate::cache::LIMITS_MB.contains(&self.cache_limit_mb) {
            return Err("Invalid cache limit".into());
        }
        if self.cat.opacity > 100 {
            return Err("La opacidad del gato debe estar entre 0 y 100".into());
        }
        for path in [
            &self.imports.prism,
            &self.imports.curseforge,
            &self.imports.multimc,
        ]
        .into_iter()
        .flatten()
        {
            if !path.is_absolute()
                || path.to_string_lossy().len() > 4096
                || path.to_string_lossy().chars().any(char::is_control)
            {
                return Err("Las rutas de importación deben ser carpetas absolutas válidas".into());
            }
        }
        self.resolve_launch(&Default::default()).validate()?;
        crate::memory::arguments(
            Some(self.java.minimum_memory),
            Some(self.java.maximum_memory),
        )?;
        if let Some(path) = &self.java.executable
            && (path.trim().is_empty() || path.len() > 4096 || path.chars().any(char::is_control))
        {
            return Err("El ejecutable Java debe tener una ruta válida".into());
        }
        if !(1..=1_000_000).contains(&self.console.history_limit) {
            return Err("El historial debe contener entre 1 y 1000000 líneas".into());
        }
        let valid_font = |name: &String| {
            !name.trim().is_empty() && name.len() <= 128 && !name.chars().any(char::is_control)
        };
        if ![&self.fonts.text, &self.fonts.titles]
            .into_iter()
            .flatten()
            .all(valid_font)
            || !InterfaceFonts::SIZES.contains(&self.fonts.text_size)
            || !InterfaceFonts::SIZES.contains(&self.fonts.titles_size)
        {
            return Err("La fuente de la interfaz no es válida".into());
        }
        if !FRAME_CAPS.contains(&self.max_fps) {
            return Err("Límite de fotogramas no válido".into());
        }
        if !(6..=48).contains(&self.console.font_size) || !valid_font(&self.console.font_family) {
            return Err(
                "La fuente de consola debe ser válida y su tamaño estar entre 6 y 48".into(),
            );
        }
        Ok(())
    }
    pub fn load(root: &Path) -> Result<Self, String> {
        let path = root.join("launcher-settings.json");
        reject_link(&path)?;
        let file = match std::fs::File::open(path) {
            Ok(file) => file,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Ok(Self::default());
            }
            Err(error) => return Err(error.to_string()),
        };
        let mut bytes = vec![];
        file.take(MAX_SETTINGS_BYTES as u64 + 1)
            .read_to_end(&mut bytes)
            .map_err(|e| e.to_string())?;
        if bytes.len() > MAX_SETTINGS_BYTES {
            return Err("El archivo de ajustes supera 32 KiB".into());
        }
        let settings: Self =
            serde_json::from_slice(&bytes).map_err(|_| "El archivo de ajustes no es válido")?;
        settings.validate()?;
        Ok(settings)
    }
    pub fn save(&self, root: &Path) -> Result<(), String> {
        self.validate()?;
        let bytes = serde_json::to_vec_pretty(self).map_err(|e| e.to_string())?;
        if bytes.len() > MAX_SETTINGS_BYTES {
            return Err("El archivo de ajustes supera 32 KiB".into());
        }
        let path = root.join("launcher-settings.json");
        reject_link(&path)?;
        std::fs::create_dir_all(root).map_err(|e| e.to_string())?;
        let mut file = tempfile::NamedTempFile::new_in(root).map_err(|e| e.to_string())?;
        file.write_all(&bytes).map_err(|e| e.to_string())?;
        file.as_file().sync_all().map_err(|e| e.to_string())?;
        file.persist(path).map_err(|e| e.to_string())?;
        Ok(())
    }
}
fn reject_link(path: &Path) -> Result<(), String> {
    if std::fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_symlink()) {
        return Err("El archivo de ajustes no puede ser un enlace simbólico".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn defaults_preserve_folders_and_saved_preferences_round_trip() {
        let root = tempfile::tempdir().unwrap();
        let mut settings = LauncherSettings::load(root.path()).unwrap();
        assert_eq!(settings.folders.java, Path::new("runtimes"));
        settings.check_updates = false;
        settings.folders.instances = root.path().join("Custom instances ñ");
        settings.folders.skins = "custom/skins".into();
        settings.console.history_limit = 73;
        settings.console.stop_on_overflow = false;
        settings.console.font_size = 18;
        settings.renderer = Renderer::Cpu;
        settings.max_fps = 30;
        settings.cat.enabled = true;
        settings.cat.pack = CatPack::Teawie;
        settings.cat.opacity = 73;
        settings.cat.scale = CatScale::Fill;
        settings.save(root.path()).unwrap();
        assert_eq!(LauncherSettings::load(root.path()).unwrap(), settings);
        assert!(!settings.folders.instances.exists()); // Saving never migrates user data.
        std::fs::write(root.path().join("launcher-settings.json"), b"{}").unwrap();
        assert_eq!(
            LauncherSettings::load(root.path()).unwrap(),
            LauncherSettings::default()
        );
    }
    #[test]
    fn cat_settings_are_opt_in_and_invalid_opacity_preserves_saved_preferences() {
        let root = tempfile::tempdir().unwrap();
        std::fs::write(
            root.path().join("launcher-settings.json"),
            b"{\"check_updates\":false}",
        )
        .unwrap();
        let mut settings = LauncherSettings::load(root.path()).unwrap();
        assert!(!settings.cat.enabled);
        assert_eq!(settings.cat, CatSettings::default());
        settings.cat.enabled = true;
        settings.save(root.path()).unwrap();
        let before = std::fs::read(root.path().join("launcher-settings.json")).unwrap();
        settings.cat.opacity = 101;
        assert!(settings.save(root.path()).is_err());
        assert_eq!(
            std::fs::read(root.path().join("launcher-settings.json")).unwrap(),
            before
        );
    }
    #[test]
    fn global_defaults_are_inherited_without_rewriting_instance_and_overrides_win() {
        use crate::instance_options::*;
        let root = tempfile::tempdir().unwrap();
        let store = crate::InstanceStore::new(crate::LauncherPaths::new(root.path()));
        let instance = crate::Instance::new("Inherited".into(), "1.21.1".into());
        store.create(&instance).unwrap();
        let original = store.load("Inherited").unwrap();
        let mut settings = LauncherSettings::default();
        settings.minecraft.window.width = 1280;
        settings.minecraft.console.show_on_launch = false;
        settings.minecraft.time.record = false;
        settings.java.minimum_memory = 768;
        settings.java.maximum_memory = 4096;
        settings.java.executable = Some("/some java/bin/java".into());
        settings.java.arguments = "-XX:+UseG1GC".into();
        settings.save(root.path()).unwrap();
        let mut settings = LauncherSettings::load(root.path()).unwrap();
        let effective = settings.resolve_instance(&original.instance).unwrap();
        assert_eq!(effective.min_memory, Some(768));
        assert_eq!(effective.max_memory, Some(4096));
        assert_eq!(effective.java_bin, settings.java.executable);
        assert_eq!(effective.launch_settings.window().width, 1280);
        assert!(!effective.launch_settings.console().show_on_launch);
        assert!(!effective.launch_settings.time().record);
        assert_eq!(effective.launch_settings.java_arguments, "-XX:+UseG1GC");
        assert_eq!(
            store.load("Inherited").unwrap().revision(),
            original.revision()
        );
        let mut custom = original.instance.clone();
        custom.min_memory = Some(1024);
        custom.max_memory = Some(8192);
        custom.java_bin = Some("/custom/java".into());
        custom.launch_settings.game_window = Some(GameWindow::default());
        custom.launch_settings.console = Some(ConsoleWindow::default());
        custom.launch_settings.game_time = Some(GameTime::default());
        custom.launch_settings.java_arguments = "-Dold=saved".into();
        let resolved = settings.resolve_instance(&custom).unwrap();
        assert_eq!(resolved.min_memory, Some(1024));
        assert_eq!(resolved.max_memory, Some(8192));
        assert_eq!(resolved.java_bin, custom.java_bin);
        assert_eq!(resolved.launch_settings.window().width, 854);
        assert!(resolved.launch_settings.console().show_on_launch);
        assert!(resolved.launch_settings.time().record);
        assert_eq!(resolved.launch_settings.java_arguments, "-Dold=saved");
        custom.launch_settings.java_arguments.clear();
        custom.launch_settings.override_java_arguments = true;
        assert!(
            settings
                .resolve_instance(&custom)
                .unwrap()
                .launch_settings
                .java_arguments
                .is_empty()
        );
        settings.java.minimum_memory = 9000;
        assert!(settings.validate().is_err());
        settings.java.minimum_memory = 64;
        settings.java.arguments = "-Xmx4G".into();
        assert!(settings.validate().is_err());
    }
    #[test]
    fn rejects_invalid_and_oversized_settings_without_replacing_previous_file() {
        let root = tempfile::tempdir().unwrap();
        let mut settings = LauncherSettings::default();
        settings.save(root.path()).unwrap();
        let previous = std::fs::read(root.path().join("launcher-settings.json")).unwrap();
        settings.folders.skins = "../outside".into();
        assert!(settings.save(root.path()).is_err());
        assert_eq!(
            std::fs::read(root.path().join("launcher-settings.json")).unwrap(),
            previous
        );
        settings = LauncherSettings::default();
        settings.console.history_limit = 0;
        assert!(settings.validate().is_err());
        settings.console.history_limit = 100;
        settings.console.font_size = 49;
        assert!(settings.validate().is_err());
        std::fs::write(
            root.path().join("launcher-settings.json"),
            vec![b' '; 32769],
        )
        .unwrap();
        assert!(LauncherSettings::load(root.path()).is_err());
    }
}
