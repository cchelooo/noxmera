//! Human-readable paths only; keep filesystem and persisted paths unchanged.
use std::path::Path;

pub fn display(path: &Path) -> String {
    let path = path.to_string_lossy();
    if cfg!(windows) {
        windows_path(&path)
    } else {
        path.into_owned()
    }
}

fn windows_path(path: &str) -> String {
    let normalized = path.replace('/', r"\");
    let original = path;
    let path = normalized.as_str();
    if let Some(unc) = path.strip_prefix(r"\\?\UNC\") {
        return format!(r"\\{unc}");
    }
    if let Some(drive) = path.strip_prefix(r"\\?\") {
        let bytes = drive.as_bytes();
        if bytes.len() >= 3 && bytes[0].is_ascii_alphabetic() && &bytes[1..3] == b":\\" {
            return drive.to_owned();
        }
    }
    if path.starts_with(r"\\?\") || path.starts_with(r"\\.\") {
        original.to_owned()
    } else {
        normalized
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn display_cleans_drive_and_unc_but_preserves_device_paths() {
        assert_eq!(
            windows_path(r"\\?\C:\Users\José\java.exe"),
            r"C:\Users\José\java.exe"
        );
        assert_eq!(
            windows_path(r"\\?\UNC\server\share\image.png"),
            r"\\server\share\image.png"
        );
        for path in [
            r"C:\ordinary",
            r"\\server\share",
            r"\\?\Volume{abc}\file",
            r"\\.\device",
        ] {
            assert_eq!(windows_path(path), path);
        }
    }

    #[test]
    fn windows_display_uses_one_separator_for_detected_and_configured_directories() {
        for path in [
            r"C:\Users\José\curseforge/minecraft/Instances",
            "C:/Users/José/curseforge/minecraft/Instances",
            r"\\?\C:\Users\José/curseforge/minecraft/Instances",
        ] {
            assert_eq!(
                windows_path(path),
                r"C:\Users\José\curseforge\minecraft\Instances"
            );
        }
        assert_eq!(
            windows_path(r"\\?\UNC\server/share/pack"),
            r"\\server\share\pack"
        );
        assert_eq!(windows_path("instances/pack/mods"), r"instances\pack\mods");
    }
}
