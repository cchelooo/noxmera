//! Recent chat commands (arrow up in the chat) shared by every instance, when the player
//! turns it on next to live Sync. Minecraft keeps `command_history.txt` per instance and
//! trims it to 50 lines; Noxmera keeps one personal copy with the same bound. It is written
//! into an instance right before Java starts and merged back when the game closes, never
//! while it runs. Commands that carry passwords or codes are never kept.
use crate::{
    LauncherPaths,
    mod_settings::{atomic, read},
    storage::safe_relative,
};
use serde::{Deserialize, Serialize};
use std::path::Path;

pub const MAX_LINES: usize = 50;
const MAX_LINE: usize = 512;
const PERSONAL: &str = "command-history.json";
const GAME: &str = "command_history.txt";
/// What Noxmera last wrote into the instance, to tell new commands from copied ones.
pub(crate) const WRITTEN: &str = ".noxmera-command-history.json";
/// First words of commands that carry a password, a code or an account secret (login
/// plugins such as AuthMe, nLogin, LibreLogin, two-factor plugins).
const SECRET: &[&str] = &[
    "login",
    "l",
    "log",
    "register",
    "reg",
    "changepassword",
    "changepass",
    "changepw",
    "cp",
    "password",
    "passwd",
    "pass",
    "setpassword",
    "unregister",
    "premium",
    "2fa",
    "totp",
    "otp",
    "email",
];

#[derive(Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Lines {
    lines: Vec<String>,
}

/// Commands that must never be stored outside the game.
pub fn secret(line: &str) -> bool {
    let first = line
        .trim_start()
        .trim_start_matches('/')
        .split_whitespace()
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    // `/auth`, `/authme`, `/authenticate`… and namespaced forms (`/authme:login`).
    let name = first.rsplit(':').next().unwrap_or_default();
    SECRET.contains(&name) || name.starts_with("auth")
}
fn keep(line: &str) -> bool {
    !line.trim().is_empty()
        && line.len() <= MAX_LINE
        && !line.chars().any(char::is_control)
        && !secret(line)
}
/// Bounded, without consecutive duplicates or secrets, newest last.
fn normalize(lines: impl IntoIterator<Item = String>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for line in lines {
        if keep(&line) && out.last() != Some(&line) {
            out.push(line);
        }
    }
    let excess = out.len().saturating_sub(MAX_LINES);
    out.drain(..excess);
    out
}
/// The game's file as lines; an unreadable or oversized file counts as empty.
fn game_lines(directory: &Path) -> Vec<String> {
    let Ok(path) = safe_relative(directory, GAME) else {
        return Vec::new();
    };
    match read(&path) {
        Ok(Some(bytes)) => String::from_utf8_lossy(&bytes)
            .lines()
            .map(str::to_owned)
            .collect(),
        _ => Vec::new(),
    }
}
fn load(path: &Path) -> Result<(Option<Vec<u8>>, Vec<String>), String> {
    let bytes = read(path)?;
    let lines = match &bytes {
        Some(b) => serde_json::from_slice::<Lines>(b)
            .map(|l| l.lines)
            .unwrap_or_default(),
        None => Vec::new(),
    };
    Ok((bytes, lines))
}
fn save(path: &Path, previous: Option<&[u8]>, lines: Vec<String>) -> Result<(), String> {
    let bytes = serde_json::to_vec_pretty(&Lines { lines }).map_err(|e| e.to_string())?;
    if previous != Some(bytes.as_slice()) {
        atomic(path, &bytes, previous)?;
    }
    Ok(())
}
/// Commands in `current` after what Noxmera wrote (`written`). Minecraft appends and drops
/// the oldest lines, so `current` starts with some suffix of `written`.
fn added(written: &[String], current: &[String]) -> Vec<String> {
    for start in 0..=written.len() {
        let tail = &written[start..];
        if current.starts_with(tail) {
            return current[tail.len()..].to_vec();
        }
    }
    current.to_vec()
}
/// Adds the instance's new commands to the personal history.
fn absorb(paths: &LauncherPaths, directory: &Path) -> Result<usize, String> {
    let marker = safe_relative(directory, WRITTEN)?;
    let (_, written) = load(&marker)?;
    let current = game_lines(directory);
    let new = added(&written, &current);
    if new.is_empty() {
        return Ok(0);
    }
    let personal = paths.root().join(PERSONAL);
    let (previous, lines) = load(&personal)?;
    let count = new.iter().filter(|l| keep(l)).count();
    save(
        &personal,
        previous.as_deref(),
        normalize(lines.into_iter().chain(new)),
    )?;
    Ok(count)
}

/// Before Java starts: commands typed in this instance since Noxmera last wrote it join the
/// personal history, which then replaces the instance's file.
pub(crate) fn before_launch(paths: &LauncherPaths, directory: &Path) -> Result<(), String> {
    absorb(paths, directory)?;
    let (_, lines) = load(&paths.root().join(PERSONAL))?;
    let lines = normalize(lines);
    let game = safe_relative(directory, GAME)?;
    let previous = read(&game).ok().flatten();
    let mut text = lines.join("\n");
    if !text.is_empty() {
        text.push('\n');
    }
    if previous.as_deref() != Some(text.as_bytes()) {
        // An unreadable (oversized) file is replaced only through its exact bytes.
        atomic(&game, text.as_bytes(), previous.as_deref())?;
    }
    let marker = safe_relative(directory, WRITTEN)?;
    let (old, _) = load(&marker)?;
    save(&marker, old.as_deref(), lines)
}
/// After the game closes: its new commands join the personal history.
pub(crate) fn after_close(paths: &LauncherPaths, directory: &Path) -> Result<usize, String> {
    let count = absorb(paths, directory)?;
    let marker = safe_relative(directory, WRITTEN)?;
    let (old, _) = load(&marker)?;
    save(&marker, old.as_deref(), game_lines(directory))?;
    Ok(count)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    fn lines(range: std::ops::Range<usize>) -> Vec<String> {
        range.map(|i| format!("/tp @s {i} 64 0")).collect()
    }
    #[test]
    fn secrets_and_bounds() {
        for line in [
            "/login hunter2",
            "/l hunter2",
            "/register a a",
            "/reg a a",
            "/changepassword a b",
            "/2fa 123456",
            "/auth 123",
            "/authme:login x",
            "/AUTHENTICATE code",
            "/email add a@b.c a@b.c",
        ] {
            assert!(secret(line), "{line}");
        }
        for line in [
            "/gamemode creative",
            "/tp @s 0 64 0",
            "/list",
            "/locate structure",
        ] {
            assert!(!secret(line), "{line}");
        }
        let kept = normalize(
            [
                "/a".into(),
                "/a".into(),
                "/b".into(),
                "/a".into(),
                "x".repeat(MAX_LINE + 1),
                "/login secret".into(),
                " ".into(),
            ]
            .into_iter()
            .chain(lines(0..60)),
        );
        assert_eq!(kept.len(), MAX_LINES);
        assert_eq!(kept.last().unwrap(), "/tp @s 59 64 0");
        assert_eq!(
            normalize(["/a".into(), "/a".into(), "/b".into(), "/a".into()]),
            ["/a", "/b", "/a"]
        );
    }
    #[test]
    fn new_commands_follow_what_noxmera_wrote() {
        let written = lines(0..50);
        let mut current = lines(3..50);
        current.extend(["/new 1".into(), "/new 2".into(), "/new 3".into()]);
        assert_eq!(added(&written, &current), ["/new 1", "/new 2", "/new 3"]);
        assert_eq!(added(&[], &current), current);
        assert!(added(&written, &written).is_empty());
    }
    #[test]
    fn history_travels_between_instances_without_secrets_or_growth() {
        let root = tempfile::tempdir().unwrap();
        let paths = LauncherPaths::new(root.path().join("data"));
        fs::create_dir_all(paths.root()).unwrap();
        let a = root.path().join("a");
        let b = root.path().join("b");
        fs::create_dir_all(&a).unwrap();
        fs::create_dir_all(&b).unwrap();
        // A already had commands before the feature was turned on: they are kept.
        fs::write(a.join(GAME), "/home\n/login hunter2\n/spawn\n").unwrap();
        before_launch(&paths, &a).unwrap();
        assert_eq!(fs::read_to_string(a.join(GAME)).unwrap(), "/home\n/spawn\n");
        // Played: two new commands, one with a password.
        fs::write(
            a.join(GAME),
            "/home\n/spawn\n/register x x\n/sethome base\n",
        )
        .unwrap();
        assert_eq!(after_close(&paths, &a).unwrap(), 1);
        before_launch(&paths, &b).unwrap();
        assert_eq!(
            fs::read_to_string(b.join(GAME)).unwrap(),
            "/home\n/spawn\n/sethome base\n"
        );
        // Many sessions never grow the files beyond 50 lines.
        for round in 0..3 {
            let mut text = fs::read_to_string(b.join(GAME)).unwrap();
            for i in 0..40 {
                text.push_str(&format!("/r{round} {i}\n"));
            }
            fs::write(b.join(GAME), text).unwrap();
            after_close(&paths, &b).unwrap();
            before_launch(&paths, &b).unwrap();
        }
        let (_, personal) = load(&paths.root().join(PERSONAL)).unwrap();
        assert_eq!(personal.len(), MAX_LINES);
        assert_eq!(personal.last().unwrap(), "/r2 39");
        assert_eq!(
            fs::read_to_string(b.join(GAME)).unwrap().lines().count(),
            MAX_LINES
        );
        assert!(
            !fs::read_to_string(paths.root().join(PERSONAL))
                .unwrap()
                .contains("hunter2")
        );
        // A corrupt or huge game file is not read as commands, and A gets the merged list.
        fs::write(a.join(GAME), vec![b'x'; 300 * 1024]).unwrap();
        assert_eq!(after_close(&paths, &a).unwrap(), 0);
        before_launch(&paths, &a).unwrap_err();
    }
}
