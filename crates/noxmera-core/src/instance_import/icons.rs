//! Read-only source artwork references. Images are decoded lazily by the native UI.
use super::*;

const LIMIT: u64 = 8 * 1024 * 1024;
pub(super) const EXTENSIONS: &[&str] = &["png", "svg", "jpg", "jpeg", "webp", "gif", "bmp", "ico"];

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SourceIcon {
    File(PathBuf),
    Builtin(String),
    Archive { path: PathBuf, entry: String },
}

pub(super) fn builtin(key: &str) -> Option<SourceIcon> {
    let id = match key.to_ascii_lowercase().as_str() {
        "default" | "minecraft" | "grass" => "minecraft",
        "fabric" => "fabric",
        "forge" => "forge",
        "neoforge" => "neoforge",
        "quilt" => "quilt",
        _ => return None,
    };
    Some(SourceIcon::Builtin(format!("builtin:{id}")))
}

pub(super) fn local(root: &Path, relative: &Path) -> Option<SourceIcon> {
    if relative.is_absolute() || relative.components().count() > 3 {
        return None;
    }
    let mut path = root.to_owned();
    regular_dir(&path).ok()?;
    for part in relative.components() {
        let std::path::Component::Normal(part) = part else {
            return None;
        };
        validate_portable_name(part.to_str()?).ok()?;
        path.push(part);
        let meta = fs::symlink_metadata(&path).ok()?;
        if is_link(&meta) {
            return None;
        }
    }
    let meta = fs::symlink_metadata(&path).ok()?;
    (meta.is_file() && meta.len() <= LIMIT).then_some(SourceIcon::File(path))
}

fn library_icon(root: &Path, key: &str) -> Option<SourceIcon> {
    for ext in EXTENSIONS {
        if let Some(icon) = local(root, Path::new(&format!("{key}.{ext}"))) {
            return Some(icon);
        }
    }
    // Prism also supports one level of icon folders. Avoid a recursive drive scan.
    let mut remaining = 1000usize;
    let mut folders = vec![root.to_owned()];
    if regular_dir(root).is_err() {
        return None;
    }
    for entry in fs::read_dir(root).ok()?.take(1000).flatten() {
        if regular_dir(&entry.path()).is_ok() {
            folders.push(entry.path());
        }
    }
    for folder in folders {
        for entry in fs::read_dir(&folder).ok()?.take(remaining).flatten() {
            remaining = remaining.saturating_sub(1);
            let path = entry.path();
            if path.file_stem().and_then(|s| s.to_str()) == Some(key)
                && path
                    .extension()
                    .and_then(|s| s.to_str())
                    .is_some_and(|s| EXTENSIONS.contains(&s.to_ascii_lowercase().as_str()))
                && let Some(icon) = local(&folder, Path::new(&entry.file_name()))
            {
                return Some(icon);
            }
        }
    }
    None
}

pub(super) fn detect(candidate: &DetectedInstance, selected: &Path) -> Option<SourceIcon> {
    let directory = &candidate.directory;
    if candidate.source == Source::CurseForge {
        // Only local profile art; never follow a manifest URL or arbitrary absolute path.
        if let Ok(bytes) = read_bounded(&directory.join("minecraftinstance.json"), 8 * 1024 * 1024)
            && let Ok(json) = serde_json::from_slice::<Value>(&bytes)
        {
            for field in ["profileImagePath", "iconPath", "icon"] {
                if let Some(path) = json[field].as_str() {
                    let path = Path::new(path);
                    let relative = if path.is_absolute() {
                        fs::canonicalize(path)
                            .ok()
                            .and_then(|path| path.strip_prefix(directory).ok().map(Path::to_owned))
                    } else {
                        Some(path.to_owned())
                    };
                    if let Some(icon) = relative.as_deref().and_then(|path| local(directory, path))
                    {
                        return Some(icon);
                    }
                }
            }
        }
    } else if let Ok(config) = read_ini(&directory.join("instance.cfg"))
        && let Some(key) = config.get("iconKey")
        && validate_portable_name(key).is_ok()
        && key.len() <= 180
    {
        let mut roots = vec![selected.to_owned()];
        roots.extend(directory.ancestors().skip(1).take(2).map(Path::to_owned));
        roots.dedup();
        for root in roots {
            let mut icon_root = root.join("icons");
            let names: &[&str] = if candidate.source == Source::Prism {
                &["prismlauncher.cfg"]
            } else {
                &["multimc.cfg", "MultiMC.cfg"]
            };
            for name in names {
                if let Ok(config) = read_ini(&root.join(name))
                    && let Some(folder) = config.get("IconsDir").filter(|s| !s.is_empty())
                {
                    icon_root = root.join(folder);
                    break;
                }
            }
            if let Some(icon) = library_icon(&icon_root, key) {
                return Some(icon);
            }
        }
        // A portable instance/ZIP may carry its own icon rather than a shared library.
        for ext in EXTENSIONS {
            for name in [format!("{key}.{ext}"), format!("icon.{ext}")] {
                if let Some(icon) = local(directory, Path::new(&name)) {
                    return Some(icon);
                }
            }
        }
        if let Some(icon) = builtin(key) {
            return Some(icon);
        }
    }
    for ext in EXTENSIONS {
        for name in [format!("icon.{ext}"), format!("profileImage.{ext}")] {
            if let Some(icon) = local(directory, Path::new(&name)) {
                return Some(icon);
            }
        }
    }
    None
}

/// Bounded image bytes, without extracting a ZIP or touching the source.
pub fn source_icon_bytes(icon: &SourceIcon) -> Result<(Vec<u8>, String), String> {
    let (bytes, path) = match icon {
        SourceIcon::File(path) => (read_bounded(path, LIMIT)?, path.as_path()),
        SourceIcon::Builtin(_) => return Err("Built-in icon has no source file".into()),
        SourceIcon::Archive { path, entry } => {
            #[cfg(feature = "mods")]
            {
                archive::validate_path(entry)?;
                let mut zip = archive::bounded_archive(path)?;
                let file = zip.by_name(entry).map_err(|e| e.to_string())?;
                if file.size() > LIMIT
                    || file.is_dir()
                    || is_link(&fs::symlink_metadata(path).map_err(|e| e.to_string())?)
                {
                    return Err("Invalid archive icon".into());
                }
                let mut bytes = Vec::new();
                file.take(LIMIT + 1)
                    .read_to_end(&mut bytes)
                    .map_err(|e| e.to_string())?;
                (bytes, Path::new(entry))
            }
            #[cfg(not(feature = "mods"))]
            {
                let _ = (path, entry);
                return Err("ZIP icons are unavailable in this build".into());
            }
        }
    };
    if bytes.len() as u64 > LIMIT {
        return Err("Icon is too large".into());
    }
    let extension = path
        .extension()
        .and_then(|v| v.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if !EXTENSIONS.contains(&extension.as_str()) {
        return Err("Unsupported source icon".into());
    }
    Ok((bytes, extension))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn launcher_icon_libraries_custom_folders_and_local_profile_art_are_read_only() {
        let root = tempfile::tempdir().unwrap();
        let profile = root.path().join("profiles/Fixture");
        fs::create_dir_all(&profile).unwrap();
        fs::create_dir_all(root.path().join("art")).unwrap();
        fs::write(
            root.path().join("prismlauncher.cfg"),
            "InstanceDir=profiles\nIconsDir=art\n",
        )
        .unwrap();
        fs::write(
            root.path().join("multimc.cfg"),
            "InstanceDir=profiles\nIconsDir=art\n",
        )
        .unwrap();
        fs::write(
            profile.join("mmc-pack.json"),
            br#"{"formatVersion":1,"components":[{"uid":"net.minecraft","version":"1.21.4"}]}"#,
        )
        .unwrap();
        let picture = root.path().join("art/Portrait.png");
        fs::write(&picture, b"image fixture").unwrap();
        fs::create_dir_all(root.path().join("art/Folder")).unwrap();
        fs::write(root.path().join("art/Folder/Nested.PNG"), b"nested picture").unwrap();
        for source in [Source::Prism, Source::MultiMC] {
            fs::write(
                profile.join("instance.cfg"),
                "InstanceType=OneSix\nname=Fixture\niconKey=Portrait\n",
            )
            .unwrap();
            let candidate = scan(source, root.path()).unwrap().instances.remove(0);
            assert_eq!(
                candidate.icon,
                Some(SourceIcon::File(fs::canonicalize(&picture).unwrap()))
            );
            assert_eq!(
                source_icon_bytes(candidate.icon.as_ref().unwrap())
                    .unwrap()
                    .0,
                b"image fixture"
            );
            fs::write(
                profile.join("instance.cfg"),
                "InstanceType=OneSix\nname=Fixture\niconKey=Nested\n",
            )
            .unwrap();
            assert_eq!(
                scan(source, root.path()).unwrap().instances[0].icon,
                Some(SourceIcon::File(
                    fs::canonicalize(root.path().join("art/Folder/Nested.PNG")).unwrap()
                ))
            );
            fs::write(
                profile.join("instance.cfg"),
                "InstanceType=OneSix\nname=Fixture\niconKey=forge\n",
            )
            .unwrap();
            assert_eq!(
                scan(source, root.path()).unwrap().instances[0].icon,
                builtin("forge")
            );
            fs::write(
                profile.join("instance.cfg"),
                "InstanceType=OneSix\nname=Fixture\niconKey=../../outside\n",
            )
            .unwrap();
            assert!(
                scan(source, root.path()).unwrap().instances[0]
                    .icon
                    .is_none()
            );
        }
        let curse = root.path().join("Curse");
        fs::create_dir_all(curse.join("assets")).unwrap();
        fs::write(curse.join("assets/icon.png"), b"profile picture").unwrap();
        fs::write(curse.join("minecraftinstance.json"), br#"{"name":"Curse","gameVersion":"1.21.4","baseModLoader":null,"profileImagePath":"assets/icon.png"}"#).unwrap();
        assert_eq!(
            scan(Source::CurseForge, &curse).unwrap().instances[0].icon,
            Some(SourceIcon::File(
                fs::canonicalize(curse.join("assets/icon.png")).unwrap()
            ))
        );
        fs::write(curse.join("minecraftinstance.json"), serde_json::to_vec(&serde_json::json!({"name":"Curse","gameVersion":"1.21.4","baseModLoader":null,"profileImagePath":curse.join("assets/icon.png")})).unwrap()).unwrap();
        assert!(matches!(
            scan(Source::CurseForge, &curse).unwrap().instances[0].icon,
            Some(SourceIcon::File(_))
        ));
        fs::write(curse.join("minecraftinstance.json"), br#"{"name":"Curse","gameVersion":"1.21.4","baseModLoader":null,"profileImagePath":"../art/Portrait.png"}"#).unwrap();
        assert!(
            scan(Source::CurseForge, &curse).unwrap().instances[0]
                .icon
                .is_none()
        );
        assert_eq!(fs::read(picture).unwrap(), b"image fixture");
    }
}
