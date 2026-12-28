//! Checks on names and paths that come from outside, before they touch the launcher's data.
use std::path::{Path, PathBuf};

pub fn validate_name(name: &str) -> Result<(), String> {
    if name.trim().is_empty()
        || name == "."
        || name == ".."
        || name
            .chars()
            .any(|c| c.is_control() || matches!(c, '/' | '\\' | ':'))
    {
        return Err("Nombre inválido: debe ser un nombre local, sin separadores de ruta".into());
    }
    Ok(())
}

/// New instance names must work unchanged on macOS, Windows and Linux.
pub fn validate_portable_name(name: &str) -> Result<(), String> {
    validate_name(name)?;
    let stem = name.split('.').next().unwrap_or("").to_ascii_uppercase();
    let reserved = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (stem.len() == 4
            && (stem.starts_with("COM") || stem.starts_with("LPT"))
            && matches!(stem.as_bytes()[3], b'1'..=b'9'));
    if reserved
        || name.ends_with(['.', ' '])
        || name.len() > 255
        || name
            .chars()
            .any(|character| matches!(character, '<' | '>' | '"' | '|' | '?' | '*'))
    {
        return Err("El nombre contiene caracteres o palabras reservados en Windows".into());
    }
    Ok(())
}

pub fn safe_relative(base: &Path, relative: &str) -> Result<PathBuf, String> {
    if relative.is_empty() || relative.contains('\\') || relative.contains(':') {
        return Err(format!("Ruta no permitida: {}", relative));
    }
    let mut path = base.to_path_buf();
    for component in relative.split('/') {
        validate_name(component)?;
        path.push(component);
        if std::fs::symlink_metadata(&path).is_ok_and(|meta| meta.file_type().is_symlink()) {
            return Err(format!(
                "La ruta contiene un enlace simbólico: {}",
                relative
            ));
        }
    }
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn new_names_are_portable_without_restricting_legacy_reads() {
        for name in [
            "CON", "nul.txt", "COM1", "LPT9", "Nombre.", "Nombre ", "a*b",
        ] {
            assert!(validate_portable_name(name).is_err(), "{name}");
        }
        assert!(validate_portable_name("Mi instancia ñ").is_ok());
        assert!(validate_name("con").is_ok());
    }
    #[test]
    fn external_paths_cannot_escape_instance_directory() {
        let root = tempfile::tempdir().unwrap();
        for path in [
            "../outside",
            "/absolute",
            "mods/../../outside",
            "C:/test",
            "mods\\test",
            "mods//test",
        ] {
            assert!(safe_relative(root.path(), path).is_err(), "{}", path);
        }
        assert_eq!(
            safe_relative(root.path(), "mods/example.jar").unwrap(),
            root.path().join("mods/example.jar")
        );
        assert!(validate_name("Mi instancia 1").is_ok());
    }

    #[cfg(unix)]
    #[test]
    fn external_paths_cannot_follow_symlinks() {
        let root = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        std::os::unix::fs::symlink(outside.path(), root.path().join("mods")).unwrap();
        assert!(safe_relative(root.path(), "mods/example.jar").is_err());
    }
}
