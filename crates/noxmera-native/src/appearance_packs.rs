//! Explicit, bounded discovery of local packs. Rendering only reads the snapshot.
use crate::assets::Assets;
use gpui::Global;
use std::{
    collections::BTreeMap,
    fs,
    hash::{DefaultHasher, Hash, Hasher},
    io::{Cursor, Read},
    path::{Path, PathBuf},
};

const CONTROLS: [&str; 12] = [
    "minimize.svg",
    "maximize.svg",
    "restore.svg",
    "close.svg",
    "sign-in.svg",
    "sign-out.svg",
    "settings.svg",
    "package.svg",
    "arrow-left.svg",
    "arrow-right.svg",
    "chevron-up.svg",
    "chevron-down.svg",
];
const VARIANTS: [&str; 4] = ["cat.png", "cat-bday.png", "cat-spooky.png", "cat-xmas.png"];
const ICON_HELP: &str = "Custom icon packs / Paquetes de iconos personalizados\n\nCreate a subfolder per pack, e.g. My Icons/settings.svg.\nCrea una subcarpeta por paquete, p. ej. Mis Iconos/settings.svg.\n\nSupported SVG names / Nombres SVG admitidos:\nminimize.svg, maximize.svg, restore.svg, close.svg, sign-in.svg, sign-out.svg,\nsettings.svg, package.svg, arrow-left.svg, arrow-right.svg, chevron-up.svg, chevron-down.svg\n\nUse self-contained SVGs up to 256 KiB; missing controls use Lucide.\nUsa SVG autocontenidos de hasta 256 KiB; los controles ausentes usan Lucide.\nClick Reload all in Appearance, select the pack, then Apply.\nPulsa Recargar todo en Apariencia, elige el paquete y pulsa Aplicar.\nInstance pictures are managed separately using Change icon.\nLas imagenes de instancia se gestionan por separado con Cambiar icono.\n";
const CAT_HELP: &str = "Custom Cat Packs / Cat Packs personalizados\n\nCreate a subfolder per pack and put a PNG image inside, e.g. My Cat/my picture.png.\nCrea una subcarpeta por paquete y coloca dentro una imagen PNG, p. ej. Mi Gato/mi imagen.png.\nAny filename works: no need to rename the image. cat.png.png also works.\nSirve cualquier nombre: no hace falta renombrar la imagen. cat.png.png tambien funciona.\nUse one main image per folder. If there are several, cat.png takes priority, then alphabetical order.\nUsa una imagen principal por carpeta. Si hay varias, cat.png tiene prioridad y despues se usa el orden alfabetico.\nOptional seasonal images / Variantes de fecha opcionales: cat-bday.png, cat-spooky.png, cat-xmas.png.\nMissing seasonal pictures use the main image. Transparent PNG recommended.\nLas variantes ausentes usan la imagen principal. Se recomienda PNG transparente.\nPNG only / Solo PNG: up to / hasta 4 MiB, 1024 x 1024 pixels.\nUp to 128 entries per pack folder / Hasta 128 entradas por carpeta de paquete.\nClick Reload all in Appearance, select the pack, then Apply.\nPulsa Recargar todo en Apariencia, elige el paquete y pulsa Aplicar.\n";

pub struct CustomPacks {
    pub icons: BTreeMap<String, BTreeMap<String, String>>,
    pub cats: BTreeMap<String, BTreeMap<String, String>>,
    pub warnings: Vec<String>,
    assets: Assets,
    files: BTreeMap<String, Vec<u8>>,
    bytes: usize,
}
impl Global for CustomPacks {}
impl CustomPacks {
    pub fn load(root: &Path, assets: Assets) -> Self {
        let mut result = Self {
            icons: BTreeMap::new(),
            cats: BTreeMap::new(),
            warnings: vec![],
            assets,
            files: BTreeMap::new(),
            bytes: 0,
        };
        for (folder, cat) in [("iconpacks", false), ("catpacks", true)] {
            if let Err(error) = result.scan(&root.join(folder), cat) {
                result.warn(format!("{folder}: {error}"));
            }
        }
        result
    }
    pub fn assets(&self) -> Assets {
        self.assets.clone()
    }
    pub fn install(&mut self) {
        self.assets.replace_custom(std::mem::take(&mut self.files));
    }
    fn warn(&mut self, message: String) {
        if self.warnings.len() < 32 {
            self.warnings.push(message);
        }
    }
    fn scan(&mut self, folder: &Path, cat: bool) -> Result<(), String> {
        match fs::symlink_metadata(folder) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(e.to_string()),
            Ok(meta) if !meta.is_dir() || meta.file_type().is_symlink() => {
                return Err("Expected a local directory".into());
            }
            Ok(_) => {}
        }
        let mut dirs = vec![];
        for entry in fs::read_dir(folder).map_err(|e| e.to_string())?.take(129) {
            let entry = entry.map_err(|e| e.to_string())?;
            if entry
                .file_type()
                .is_ok_and(|kind| kind.is_dir() && !kind.is_symlink())
            {
                dirs.push(entry.path());
            }
        }
        dirs.sort();
        if dirs.len() > 32 {
            self.warn("Only 32 packs per folder".into());
        }
        for dir in dirs.into_iter().take(32) {
            let name = dir.file_name().unwrap().to_string_lossy().into_owned();
            if name.len() > 80 || name.chars().any(char::is_control) {
                continue;
            }
            let mut paths = BTreeMap::new();
            let candidates = if cat {
                match cat_candidates(&dir) {
                    Ok(candidates) => candidates,
                    Err(error) => {
                        self.warn(format!("{name}: {error}"));
                        continue;
                    }
                }
            } else {
                CONTROLS
                    .iter()
                    .map(|filename| ((*filename).to_owned(), dir.join(filename)))
                    .collect()
            };
            for (filename, path) in candidates {
                if paths.contains_key(&filename) {
                    continue;
                }
                match self.read_asset(&path, cat) {
                    Ok(Some(bytes)) => {
                        if self.bytes + bytes.len() > 32 * 1024 * 1024 {
                            self.warn("Custom artwork exceeds 32 MiB".into());
                            return Ok(());
                        }
                        self.bytes += bytes.len();
                        let mut hash = DefaultHasher::new();
                        bytes.hash(&mut hash);
                        let extension = if cat { "png" } else { "svg" };
                        let key = format!("custom-art/{:016x}.{extension}", hash.finish());
                        paths.insert(filename, key.clone());
                        self.files.insert(key, bytes);
                    }
                    Ok(None) => {}
                    Err(error) => self.warn(format!(
                        "{name}/{}: {error}",
                        path.file_name().unwrap().to_string_lossy()
                    )),
                }
            }
            if cat && paths.contains_key("cat.png") {
                self.cats.insert(name, paths);
            } else if !cat && !paths.is_empty() {
                self.icons.insert(name, paths);
            }
        }
        Ok(())
    }
    fn read_asset(&self, path: &Path, cat: bool) -> Result<Option<Vec<u8>>, String> {
        let meta = match fs::symlink_metadata(path) {
            Ok(meta) => meta,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e.to_string()),
        };
        let limit = if cat { 4 * 1024 * 1024 } else { 256 * 1024 };
        if !meta.is_file() || meta.file_type().is_symlink() || meta.len() > limit {
            return Err("Invalid file or size".into());
        }
        let mut bytes = vec![];
        fs::File::open(path)
            .map_err(|e| e.to_string())?
            .take(limit + 1)
            .read_to_end(&mut bytes)
            .map_err(|e| e.to_string())?;
        if bytes.len() as u64 > limit {
            return Err("File too large".into());
        }
        if cat {
            let reader =
                image::ImageReader::with_format(Cursor::new(&bytes), image::ImageFormat::Png);
            let (w, h) = reader.into_dimensions().map_err(|_| "Invalid PNG")?;
            if w == 0 || h == 0 || w > 1024 || h > 1024 {
                return Err("PNG exceeds 1024 x 1024".into());
            }
            image::load_from_memory_with_format(&bytes, image::ImageFormat::Png)
                .map_err(|_| "Invalid PNG")?;
        } else {
            crate::instance_icons::validate_svg(&bytes)?;
            usvg::Tree::from_data(&bytes, &usvg::Options::default()).map_err(|_| "Invalid SVG")?;
        }
        Ok(Some(bytes))
    }
}

// Slot names stay stable for the renderer/preferences; source files keep their names.
// Enumerate paths only, then decode at most the first valid main image and variants.
fn cat_candidates(dir: &Path) -> Result<Vec<(String, PathBuf)>, String> {
    let mut images = vec![];
    for (index, entry) in fs::read_dir(dir)
        .map_err(|e| e.to_string())?
        .take(129)
        .enumerate()
    {
        if index == 128 {
            return Err("Cat Pack exceeds 128 entries".into());
        }
        let path = entry.map_err(|e| e.to_string())?.path();
        if path
            .extension()
            .is_some_and(|extension| extension.eq_ignore_ascii_case("png"))
        {
            images.push(path);
        }
    }
    images.sort_by_cached_key(|path| {
        let name = path.file_name().unwrap().to_string_lossy().to_lowercase();
        let rank = if path.file_name().is_some_and(|file| file == VARIANTS[0]) {
            0
        } else if name == VARIANTS[0] {
            1
        } else if VARIANTS[1..].contains(&name.as_str()) {
            3
        } else {
            2
        };
        (rank, name, path.clone())
    });
    let mut candidates = images
        .iter()
        .map(|path| (VARIANTS[0].to_owned(), path.clone()))
        .collect::<Vec<_>>();
    for variant in &VARIANTS[1..] {
        if let Some(path) = images.iter().find(|path| {
            path.file_name()
                .is_some_and(|name| name.eq_ignore_ascii_case(variant))
        }) {
            candidates.push(((*variant).to_owned(), path.clone()));
        }
    }
    Ok(candidates)
}

pub fn prepare_folder(root: &Path, index: usize) -> Result<PathBuf, String> {
    let (name, help) = match index {
        0 => ("themes", None),
        1 => ("iconpacks", Some(ICON_HELP)),
        _ => ("catpacks", Some(CAT_HELP)),
    };
    let folder = root.join(name);
    if fs::symlink_metadata(&folder).is_ok_and(|meta| meta.file_type().is_symlink()) {
        return Err("Pack folder cannot be a symlink".into());
    }
    fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
    if let Some(help) = help {
        // A new guide never overwrites files placed there by the user.
        match fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(folder.join("README.txt"))
        {
            Ok(mut file) => {
                use std::io::Write;
                file.write_all(help.as_bytes()).map_err(|e| e.to_string())?;
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e.to_string()),
        }
    }
    Ok(folder)
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::AssetSource;
    const SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24"><rect width="20" height="20"/></svg>"#;

    #[test]
    fn folders_have_instructions_and_never_overwrite_user_files() {
        let root = tempfile::tempdir().unwrap();
        for index in [1, 2] {
            let folder = prepare_folder(root.path(), index).unwrap();
            assert!(
                fs::read_to_string(folder.join("README.txt"))
                    .unwrap()
                    .contains("Reload all")
            );
            fs::write(folder.join("README.txt"), "user guide").unwrap();
            assert_eq!(prepare_folder(root.path(), index).unwrap(), folder);
            assert_eq!(
                fs::read_to_string(folder.join("README.txt")).unwrap(),
                "user guide"
            );
        }
        assert!(
            !root.path().join("icons").exists(),
            "instance library stays separate"
        );
    }

    #[test]
    fn reload_changes_content_keys_and_removes_deleted_packs_without_touching_sources() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("iconpacks/My Icons");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("settings.svg"), SVG).unwrap();
        let cats = root.path().join("catpacks/My Cat");
        fs::create_dir_all(&cats).unwrap();
        let png = include_bytes!("../../../static/catpacks/kitteh.png");
        fs::write(cats.join("cat.png"), png).unwrap();
        let assets = Assets::default();
        let mut packs = CustomPacks::load(root.path(), assets.clone());
        assert!(packs.warnings.is_empty());
        assert_eq!(packs.icons.len(), 1);
        assert_eq!(packs.cats.len(), 1);
        let old = packs.icons["My Icons"]["settings.svg"].clone();
        let cat = packs.cats["My Cat"]["cat.png"].clone();
        packs.install();
        assert_eq!(assets.load(&old).unwrap().unwrap().as_ref(), SVG);
        assert_eq!(assets.load(&cat).unwrap().unwrap().as_ref(), png);
        fs::write(
            dir.join("settings.svg"),
            std::str::from_utf8(SVG)
                .unwrap()
                .replace("\"20\"", "\"18\""),
        )
        .unwrap();
        let mut reloaded = CustomPacks::load(root.path(), assets.clone());
        assert_ne!(reloaded.icons["My Icons"]["settings.svg"], old);
        reloaded.install();
        assert!(assets.load(&old).unwrap().is_none());
        fs::remove_file(dir.join("settings.svg")).unwrap();
        let mut reloaded = CustomPacks::load(root.path(), assets.clone());
        assert!(reloaded.icons.is_empty());
        reloaded.install();
        assert_eq!(fs::read(cats.join("cat.png")).unwrap(), png);
    }

    #[test]
    fn cat_images_accept_any_png_name_and_preserve_legacy_and_seasonal_selection() {
        let root = tempfile::tempdir().unwrap();
        let normal = include_bytes!("../../../static/catpacks/kitteh.png");
        let seasonal = include_bytes!("../../../static/catpacks/kitteh-spooky.png");
        for filename in [
            "mi gato.png",
            "cat.png.png",
            "Mi dibujo.PNG",
            "cat-spooky.png",
        ] {
            let folder = root.path().join("catpacks").join(filename);
            fs::create_dir_all(&folder).unwrap();
            fs::write(folder.join(filename), normal).unwrap();
        }
        let mixed = root.path().join("catpacks/Mixed");
        fs::create_dir_all(&mixed).unwrap();
        fs::write(mixed.join("zeta.png"), seasonal).unwrap();
        fs::write(mixed.join("Alfa.PNG"), normal).unwrap();
        fs::write(mixed.join("cat-spooky.png"), seasonal).unwrap();
        let assets = Assets::default();
        let mut packs = CustomPacks::load(root.path(), assets.clone());
        assert!(packs.warnings.is_empty(), "{:?}", packs.warnings);
        assert_eq!(packs.cats.len(), 5);
        packs.install();
        for images in packs.cats.values() {
            assert_eq!(
                assets.load(&images["cat.png"]).unwrap().unwrap().as_ref(),
                normal
            );
        }
        assert_eq!(
            assets
                .load(&packs.cats["Mixed"]["cat-spooky.png"])
                .unwrap()
                .unwrap()
                .as_ref(),
            seasonal
        );
        fs::write(mixed.join("cat.png"), seasonal).unwrap();
        let mut reloaded = CustomPacks::load(root.path(), assets.clone());
        reloaded.install();
        assert_eq!(
            assets
                .load(&reloaded.cats["Mixed"]["cat.png"])
                .unwrap()
                .unwrap()
                .as_ref(),
            seasonal
        );
        assert_eq!(
            fs::read(mixed.join("Alfa.PNG")).unwrap(),
            normal,
            "source never renamed or changed"
        );
    }

    #[test]
    fn arbitrary_cat_names_keep_png_validation_and_directory_limits() {
        let root = tempfile::tempdir().unwrap();
        let folder = root.path().join("catpacks/Personal");
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join("a invalid.png"), b"not a PNG").unwrap();
        let png = include_bytes!("../../../static/catpacks/kitteh.png");
        fs::write(folder.join("b valid.png.png"), png).unwrap();
        // Other formats are not silently interpreted as PNG, even if named .png.
        let mut jpeg = Cursor::new(Vec::new());
        image::DynamicImage::new_rgb8(1, 1)
            .write_to(&mut jpeg, image::ImageFormat::Jpeg)
            .unwrap();
        let invalid = root.path().join("catpacks/JPEG");
        fs::create_dir_all(&invalid).unwrap();
        fs::write(invalid.join("picture.png"), jpeg.into_inner()).unwrap();
        let full = root.path().join("catpacks/Too many");
        fs::create_dir_all(&full).unwrap();
        fs::write(full.join("picture.png"), png).unwrap();
        for index in 0..128 {
            fs::write(full.join(format!("{index}.txt")), b"").unwrap();
        }
        let packs = CustomPacks::load(root.path(), Assets::default());
        assert_eq!(packs.cats.len(), 1);
        assert!(packs.cats.contains_key("Personal"));
        assert!(
            packs
                .warnings
                .iter()
                .any(|warning| warning.contains("a invalid.png"))
        );
        assert!(
            packs
                .warnings
                .iter()
                .any(|warning| warning.contains("JPEG/picture.png"))
        );
        assert!(packs.warnings.iter().any(|warning| warning.contains("128")));
    }

    #[test]
    fn invalid_files_are_reported_without_hiding_valid_packs() {
        let root = tempfile::tempdir().unwrap();
        let icons = root.path().join("iconpacks/Mixed");
        fs::create_dir_all(&icons).unwrap();
        fs::write(icons.join("settings.svg"), SVG).unwrap();
        fs::write(
            icons.join("close.svg"),
            b"<svg><image href='https://example.com/image.png'/></svg>",
        )
        .unwrap();
        fs::write(icons.join("package.svg"), vec![b' '; 256 * 1024 + 1]).unwrap();
        let cats = root.path().join("catpacks/Bad");
        fs::create_dir_all(&cats).unwrap();
        fs::write(cats.join("cat.png"), b"invalid").unwrap();
        let big = root.path().join("catpacks/Big");
        fs::create_dir_all(&big).unwrap();
        image::RgbaImage::new(1025, 1)
            .save(big.join("cat.png"))
            .unwrap();
        let packs = CustomPacks::load(root.path(), Assets::default());
        assert_eq!(packs.icons["Mixed"].len(), 1);
        assert!(packs.cats.is_empty());
        assert_eq!(packs.warnings.len(), 4);
    }
}
