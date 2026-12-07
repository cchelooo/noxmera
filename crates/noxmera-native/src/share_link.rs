//! `noxmera://share/<token>` arrives as a command-line argument when Windows
//! opens the link. The process that receives it may not be the launcher in
//! charge of the data folder (that one may already be running), so the link is
//! left in a small file in the data folder and the launcher picks it up when it
//! starts or when it is asked to show itself.
use noxmera_core::global::ShareLink;
use std::path::{Path, PathBuf};

const FILE: &str = "pending-share.txt";

fn file(root: &Path) -> PathBuf {
    root.join(FILE)
}

/// The first `noxmera://` argument that is a valid share link.
pub fn from_args() -> Option<String> {
    std::env::args().skip(1).find(|argument| {
        argument.to_ascii_lowercase().starts_with("noxmera://")
            && ShareLink::parse(argument).is_some()
    })
}

/// Leave the link for the launcher of this data folder.
pub fn hand_over(root: &Path, link: &str) {
    let result = std::fs::create_dir_all(root).and_then(|()| {
        let temporary = root.join(format!("{FILE}.{}", std::process::id()));
        std::fs::write(&temporary, link.trim())?;
        std::fs::rename(&temporary, file(root))
    });
    if let Err(error) = result {
        log::warn!("Could not hand over the share link: {error}");
    }
}

/// The link left by `hand_over`, read once.
pub fn take_pending(root: &Path) -> Option<String> {
    let path = file(root);
    let text = std::fs::read(&path).ok()?;
    let _ = std::fs::remove_file(&path);
    let text = String::from_utf8(text)
        .ok()
        .filter(|text| text.len() <= 512)?;
    ShareLink::parse(&text).map(|_| text.trim().to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_handed_over_link_is_read_once_and_junk_is_ignored() {
        let root = tempfile::tempdir().unwrap();
        let link = "noxmera://share/0123456789abcdef0123456789abcdef";
        hand_over(root.path(), link);
        assert_eq!(take_pending(root.path()).as_deref(), Some(link));
        assert_eq!(take_pending(root.path()), None);
        std::fs::write(file(root.path()), "noxmera://share/../../x").unwrap();
        assert_eq!(take_pending(root.path()), None);
        assert!(!file(root.path()).exists());
    }
}
