//! Changes the game makes on its own, which are not edits to share:
//! - Java `.properties` files (Iris, Packet Fixer, REI's pinyin…) are rewritten on
//!   every start with the current date as a comment (`#Sat Nov 21 01:03:19 CLST 2026`).
//! - Mods add explanations to their configs (Respackopts: comments only).
//!
//! A file that differs from its published version only by those lines (date
//! comments; comment and blank lines in config formats) counts as unchanged and
//! the published bytes stay in the manifest. A changed value is still a change.
//! - Runtime folders such as FancyMenu's world screenshots belong to the player's
//!   worlds: never offered, and a published copy is kept as it is.
use super::ModFile;
use sha2::{Digest, Sha256};
use std::{collections::HashMap, path::Path};

/// Text files larger than this are never normalized (configs are far smaller).
pub(super) const MAX_TEXT: u64 = 1024 * 1024;
/// Root-relative folders written by mods while playing (lowercase, with "/").
const RUNTIME: &[&str] = &["fancymenu_data/seamless_world_loading/"];

pub(super) fn runtime(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    RUNTIME.iter().any(|folder| lower.starts_with(folder))
}

const DAYS: [&str; 7] = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];
const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

/// `#EEE MMM dd HH:mm:ss zzz yyyy`, the comment `Properties.store` writes.
fn date_comment(line: &[u8]) -> bool {
    let Ok(text) = std::str::from_utf8(line) else {
        return false;
    };
    let Some(rest) = text.trim_end_matches(['\r', '\n']).strip_prefix('#') else {
        return false;
    };
    let parts: Vec<&str> = rest.split(' ').collect();
    let digits =
        |part: &str, len: usize| part.len() == len && part.bytes().all(|b| b.is_ascii_digit());
    let time = |part: &str| {
        let pieces: Vec<&str> = part.split(':').collect();
        pieces.len() == 3 && pieces.iter().all(|piece| digits(piece, 2))
    };
    parts.len() == 6
        && DAYS.contains(&parts[0])
        && MONTHS.contains(&parts[1])
        && digits(parts[2], 2)
        && time(parts[3])
        && !parts[4].is_empty()
        && parts[4].len() <= 32
        && parts[4]
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b':' | b'/' | b'_'))
        && digits(parts[5], 4)
}

/// Full-line comment markers of config formats where a comment or blank line
/// never changes a value (mods add explanations to their configs on start).
fn comment_markers(name: &str) -> &'static [&'static str] {
    let lower = name.to_ascii_lowercase();
    let extension = lower.rsplit_once('.').map_or("", |(_, ext)| ext);
    match extension {
        "properties" => &["#", "!"],
        "toml" | "cfg" | "yml" | "yaml" => &["#"],
        "ini" => &["#", ";"],
        "json5" => &["//"],
        "conf" => &["#", "//"],
        _ => &[],
    }
}

/// SHA-256 of the file without what the game rewrites on its own:
/// - config formats above: always, without comment lines, blank lines and
///   line-ending differences (Windows/Linux rewrites);
/// - any other small text file: only when it has Java date comments, without them.
///
/// `None` means its own hash is the comparable one.
pub(super) fn normalized(name: &str, bytes: &[u8]) -> Option<String> {
    if bytes.len() as u64 > MAX_TEXT {
        return None;
    }
    let markers = comment_markers(name);
    let mut hasher = Sha256::new();
    let mut skipped = false;
    for line in bytes.split_inclusive(|b| *b == b'\n') {
        if markers.is_empty() {
            if date_comment(line) {
                skipped = true;
            } else {
                hasher.update(line);
            }
            continue;
        }
        let trimmed = line.trim_ascii();
        let comment = trimmed.is_empty()
            || markers
                .iter()
                .any(|marker| trimmed.starts_with(marker.as_bytes()));
        if !comment {
            // Only the line ending: trailing spaces can belong to a value.
            let content = line.strip_suffix(b"\n").unwrap_or(line);
            hasher.update(content.strip_suffix(b"\r").unwrap_or(content));
            hasher.update(b"\n");
        }
    }
    (skipped || !markers.is_empty()).then(|| hex::encode(hasher.finalize()))
}

/// Reads a small shared file to normalize it; larger or unreadable files: `None`.
pub(super) fn normalized_file(name: &str, path: &Path, size: u64) -> Option<String> {
    if size > MAX_TEXT {
        return None;
    }
    let bytes = std::fs::read(path).ok()?;
    (bytes.len() as u64 == size)
        .then(|| normalized(name, &bytes))
        .flatten()
}

/// Comparable hash: the normalized one when known, else its own (a published
/// file never seen here is assumed to have nothing to leave out, so it can
/// never look equal to a normalized local file by mistake).
pub(super) fn comparable<'a>(
    file: &'a ModFile,
    equivalents: &'a HashMap<String, String>,
) -> &'a str {
    equivalents
        .get(&file.sha256)
        .map_or(file.sha256.as_str(), String::as_str)
}

/// The modpack files to compare: runtime files leave the list (a published copy
/// stays as published) and a file the game only rewrote (dates, comments, blank
/// lines) becomes its published version again. `equivalents` maps a SHA-256 to
/// its normalized SHA-256.
pub(super) fn settle(
    local: Vec<ModFile>,
    published: &[ModFile],
    equivalents: &HashMap<String, String>,
) -> Vec<ModFile> {
    let published_by_name: HashMap<&str, &ModFile> = published
        .iter()
        .map(|file| (file.name.as_str(), file))
        .collect();
    let mut files: Vec<ModFile> = local
        .into_iter()
        .filter(|file| !runtime(&file.name))
        .map(|file| match published_by_name.get(file.name.as_str()) {
            Some(old)
                if **old != file
                    && comparable(&file, equivalents) == comparable(old, equivalents) =>
            {
                (*old).clone()
            }
            _ => file,
        })
        .collect();
    files.extend(published.iter().filter(|file| runtime(&file.name)).cloned());
    files.sort_by(|a, b| a.name.cmp(&b.name));
    files.dedup_by(|a, b| a.name == b.name);
    files
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(name: &str, sha256: &str) -> ModFile {
        ModFile {
            name: name.into(),
            size: 1,
            sha1: "0".repeat(40),
            sha256: sha256.into(),
            chunks: vec![],
        }
    }

    #[test]
    fn dates_comments_and_blank_lines_are_not_changes_but_values_are() {
        let iris = "config/iris.properties";
        let a = b"#Iris\n#Sat Nov 21 01:03:19 CLST 2026\nshaderPack=x\n";
        let b = b"#Iris\n#Fri Nov 13 18:30:02 CLST 2026\nshaderPack=x\n";
        let c = b"#Iris\n#Fri Nov 13 18:30:02 CLST 2026\nshaderPack=y\n";
        assert!(normalized(iris, a).is_some());
        assert_eq!(normalized(iris, a), normalized(iris, b));
        assert_ne!(normalized(iris, a), normalized(iris, c));
        // Trailing spaces belong to a .properties value.
        assert_ne!(
            normalized(iris, b"shaderPack=x\n"),
            normalized(iris, b"shaderPack=x \n")
        );
        // Respackopts adds explanations on start (published without them).
        let conf = "config/respackopts/_respackopts.conf";
        let published = b"{\n    debugLogs: false,\n    ioLogs: false\n}";
        let rewritten = b"{\n    // Logs some information\n    debugLogs: false,\n\n    // WARNING\n    ioLogs: false\n}\r\n";
        assert_eq!(normalized(conf, published), normalized(conf, rewritten));
        assert_ne!(
            normalized(conf, published),
            normalized(conf, b"{\n    debugLogs: true,\n    ioLogs: false\n}")
        );
        // JSON has no comments: only date lines would be left out.
        let json = "config/mod.json";
        assert_eq!(normalized(json, b"{\"a\": 1}\n"), None);
        let d = b"#x\r\n#Mon Jan 05 09:00:00 GMT-03:00 2026\r\nk=v\r\n";
        let e = b"#x\r\n#Tue Feb 10 10:11:12 UTC 2027\r\nk=v\r\n";
        assert!(normalized("config/x.txt", d).is_some());
        assert_eq!(normalized("config/x.txt", d), normalized("config/x.txt", e));
        assert_eq!(
            normalized("config/x.txt", b"#Sat Nov 1 01:03:19 CLST 2026\n"),
            None
        );
        assert_eq!(normalized("config/x.txt", b"# Sat is a day\n"), None);
    }

    #[test]
    fn redated_files_keep_their_published_version_and_runtime_files_stay_out() {
        let equivalents = HashMap::from([
            ("local".to_owned(), "same".to_owned()),
            ("old".to_owned(), "same".to_owned()),
            ("edited".to_owned(), "other".to_owned()),
        ]);
        let published = vec![
            file("config/iris.properties", "old"),
            file("config/edited.properties", "old"),
            file("fancymenu_data/seamless_world_loading/world_a.png", "png"),
        ];
        let local = vec![
            file("config/edited.properties", "edited"),
            file("config/iris.properties", "local"),
            file("config/new.toml", "new"),
            file("fancymenu_data/seamless_world_loading/world_a.png", "png2"),
            file("fancymenu_data/Seamless_World_Loading/world_b.png", "png3"),
        ];
        let settled = settle(local, &published, &equivalents);
        let names: Vec<(&str, &str)> = settled
            .iter()
            .map(|f| (f.name.as_str(), f.sha256.as_str()))
            .collect();
        assert_eq!(
            names,
            [
                ("config/edited.properties", "edited"),
                ("config/iris.properties", "old"),
                ("config/new.toml", "new"),
                ("fancymenu_data/seamless_world_loading/world_a.png", "png"),
            ]
        );
        // First publication: runtime files are never offered.
        let first = settle(
            vec![file("fancymenu_data/seamless_world_loading/w.png", "x")],
            &[],
            &equivalents,
        );
        assert!(first.is_empty());
    }
}
