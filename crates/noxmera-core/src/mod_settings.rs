//! Bounded local mod settings IO and metadata detection, shared by Sync editors.
use std::{
    cell::RefCell,
    fs::{self, File},
    io::{Read, Write},
    path::{Path, PathBuf},
};
pub(crate) mod compatibility;
mod structure;
pub(crate) const LIMIT: u64 = 256 * 1024;
pub(crate) fn read(path: &Path) -> Result<Option<Vec<u8>>, String> {
    let meta = match fs::symlink_metadata(path) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.to_string()),
    };
    if !meta.is_file() || meta.file_type().is_symlink() || meta.len() > LIMIT {
        return Err("Mod settings must be a local file up to 256 KiB".into());
    }
    let mut bytes = Vec::new();
    File::open(path)
        .map_err(|e| e.to_string())?
        .take(LIMIT + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() as u64 > LIMIT {
        return Err("Mod config exceeds 256 KiB".into());
    }
    Ok(Some(bytes))
}
pub(crate) fn atomic(path: &Path, bytes: &[u8], expected: Option<&[u8]>) -> Result<(), String> {
    if bytes.len() as u64 > LIMIT {
        return Err("Mod config exceeds 256 KiB".into());
    }
    let parent = path.parent().ok_or("Missing mod config directory")?;
    fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    let mut file = tempfile::NamedTempFile::new_in(parent).map_err(|e| e.to_string())?;
    file.write_all(bytes).map_err(|e| e.to_string())?;
    file.as_file().sync_all().map_err(|e| e.to_string())?;
    if read(path)?.as_deref() != expected {
        return Err("Mod settings changed during synchronization".into());
    }
    file.persist(path).map_err(|e| e.to_string())?;
    JOURNAL.with(|journal| {
        if let Some(writes) = journal.borrow_mut().as_mut() {
            writes.push(Recorded {
                path: path.to_path_buf(),
                previous: expected.map(<[u8]>::to_vec),
                written: bytes.to_vec(),
            });
        }
    });
    Ok(())
}

struct Recorded {
    path: PathBuf,
    previous: Option<Vec<u8>>,
    written: Vec<u8>,
}
thread_local! {
    static JOURNAL: RefCell<Option<Vec<Recorded>>> = const { RefCell::new(None) };
}

/// Records the config writes of one Sync application on this thread. If consuming the
/// inheritance marker then fails, those writes are reverted, so a retry can never apply
/// the same fields again over a later in-game edit.
pub(crate) struct Journal {
    outer: Option<Option<Vec<Recorded>>>,
}
impl Journal {
    pub fn start() -> Self {
        Self {
            outer: Some(JOURNAL.with(|j| j.replace(Some(Vec::new())))),
        }
    }
    fn finish(&mut self) -> Vec<Recorded> {
        let Some(outer) = self.outer.take() else {
            return Vec::new();
        };
        let writes = JOURNAL.with(|j| j.replace(outer)).unwrap_or_default();
        // A nested journal still lets the enclosing one undo these writes.
        JOURNAL.with(|j| {
            if let Some(enclosing) = j.borrow_mut().as_mut() {
                enclosing.extend(writes.iter().map(|w| Recorded {
                    path: w.path.clone(),
                    previous: w.previous.clone(),
                    written: w.written.clone(),
                }));
            }
        });
        writes
    }
    /// Run the marker consumption; on failure undo the recorded writes, newest first.
    /// Each undo is guarded by the bytes just written: a later external edit is kept.
    pub fn consume(mut self, consume: impl FnOnce() -> Result<(), String>) -> Result<(), String> {
        let writes = self.finish();
        let Err(error) = consume() else {
            return Ok(());
        };
        let mut failures = Vec::new();
        for write in writes.into_iter().rev() {
            let undone = match &write.previous {
                Some(previous) => atomic(&write.path, previous, Some(&write.written)),
                None => match read(&write.path) {
                    Ok(Some(current)) if current == write.written => {
                        fs::remove_file(&write.path).map_err(|e| e.to_string())
                    }
                    Ok(_) => Err("Mod settings changed during synchronization".into()),
                    Err(e) => Err(e),
                },
            };
            if let Err(e) = undone {
                failures.push(format!("{}: {e}", write.path.display()));
            }
        }
        if failures.is_empty() {
            Err(error)
        } else {
            Err(format!(
                "{error}; could not undo applied settings: {}",
                failures.join("; ")
            ))
        }
    }
}
impl Drop for Journal {
    fn drop(&mut self) {
        self.finish();
    }
}

mod installed;
pub(crate) use installed::{InstalledMod, InstalledMods};

/// Identify the actual active mod from bounded metadata, including renamed JARs.
pub(crate) fn installed_version(directory: &Path, id: &str) -> Result<Option<String>, String> {
    installed_mod(directory, id).map(|found| found.map(|m| m.version))
}
pub(crate) fn installed_mod(directory: &Path, id: &str) -> Result<Option<InstalledMod>, String> {
    InstalledMods::scan(directory, &[id])?
        .get(id)
        .map(|found| found.cloned())
}

/// Sync is optional preparation: a changed/corrupt mod config must not prevent Java from starting.
/// Each adapter (and each Xaero map) runs independently; details go to the instance console.
#[cfg(feature = "network")]
pub(crate) fn prepare_pending(directory: &Path, minecraft: &str) -> Vec<String> {
    use crate::xaero_settings::Component;
    let mut messages = Vec::new();
    match crate::minecraft_settings::apply_pending(directory, minecraft) {
        Ok(false) => messages.push(
            "[Noxmera Sync] Minecraft: inherited settings kept for after options.txt migration."
                .into(),
        ),
        Err(error) => messages.push(format!(
            "[Noxmera Sync] Minecraft: {error}; inheritance kept for retry."
        )),
        Ok(true) => {}
    }
    // Bindings of mods that are not installed wait silently: that is not a problem.
    if let Err(error) = crate::minecraft_settings::mod_keys::apply_pending(directory, minecraft) {
        messages.push(format!(
            "[Noxmera Sync] Minecraft mod keybindings: {error}; kept for retry."
        ));
    }
    for (label, result) in [
        (
            "Sodium",
            crate::sodium_settings::apply_pending_report(directory, minecraft),
        ),
        (
            "Xaero Minimap",
            crate::xaero_settings::apply_pending_component(directory, Component::Minimap),
        ),
        (
            "Xaero World Map",
            crate::xaero_settings::apply_pending_component(directory, Component::WorldMap),
        ),
        (
            "Sodium Extra",
            crate::sodium_extra_settings::apply_pending_report(directory),
        ),
        (
            "Litematica",
            crate::litematica_settings::apply_pending_report(directory),
        ),
    ] {
        match result {
            Ok(selection) if !selection.deferred.is_empty() => messages.push(format!("[Noxmera Sync] {label}: {} applied, {} pending compatibility; existing values kept.",selection.applied.len(),selection.deferred.len())),
            Err(error) => messages.push(format!("[Noxmera Sync] {label}: {error}; inheritance kept for retry.")),
            _ => {}
        }
    }
    for component in crate::recipe_settings::Component::ALL {
        match crate::recipe_settings::apply_pending(directory, component) {
            Ok((applied, pending)) if applied > 0 || pending > 0 => messages.push(format!(
                "[Noxmera Sync] {}: {applied} applied, {pending} pending compatibility.",
                component.name()
            )),
            Err(error) => messages.push(format!(
                "[Noxmera Sync] {}: {error}; inheritance kept for retry.",
                component.name()
            )),
            _ => {}
        }
    }
    messages
}

#[cfg(feature = "network")]
pub(crate) fn prepare_fullscreen(directory: &Path, uuid: &str) -> Option<String> {
    crate::sodium_settings::fullscreen::prepare(directory, uuid)
        .err()
        .map(|e| format!("[Noxmera Sync] Sodium fullscreen: {e}; preference kept for retry."))
}

#[cfg(test)]
mod journal_tests {
    use super::*;
    #[test]
    fn failed_consumption_reverts_writes_but_keeps_later_external_edits() {
        let root = tempfile::tempdir().unwrap();
        let edited = root.path().join("edited.json");
        let created = root.path().join("created.json");
        let kept = root.path().join("kept.json");
        fs::write(&edited, b"old").unwrap();
        fs::write(&kept, b"old").unwrap();
        let journal = Journal::start();
        atomic(&edited, b"new", Some(b"old")).unwrap();
        atomic(&created, b"new", None).unwrap();
        atomic(&kept, b"new", Some(b"old")).unwrap();
        fs::write(&kept, b"external").unwrap();
        let error = journal.consume(|| Err("marker locked".into())).unwrap_err();
        assert!(
            error.starts_with("marker locked; could not undo"),
            "{error}"
        );
        assert_eq!(fs::read(&edited).unwrap(), b"old");
        assert!(!created.exists());
        assert_eq!(fs::read(&kept).unwrap(), b"external");
        // Recording stops with the journal; successful consumption keeps the writes.
        atomic(&edited, b"after", Some(b"old")).unwrap();
        let journal = Journal::start();
        atomic(&edited, b"final", Some(b"after")).unwrap();
        journal.consume(|| Ok(())).unwrap();
        assert_eq!(fs::read(&edited).unwrap(), b"final");
        JOURNAL.with(|j| assert!(j.borrow().is_none()));
    }
}

#[cfg(all(test, feature = "network"))]
mod tests {
    use super::*;
    #[test]
    fn fullscreen_sync_failure_is_reported_without_consuming_marker() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path();
        std::fs::create_dir(dir.join("mods")).unwrap();
        std::fs::create_dir(dir.join("config")).unwrap();
        let mut jar = zip::ZipWriter::new(File::create(dir.join("mods/sodium.jar")).unwrap());
        jar.start_file("fabric.mod.json", zip::write::SimpleFileOptions::default())
            .unwrap();
        jar.write_all(br#"{"id":"sodium","version":"0.9.2"}"#)
            .unwrap();
        jar.finish().unwrap();
        let marker = dir.join(crate::minecraft_settings::FULLSCREEN_PENDING);
        std::fs::write(&marker, b"1\n").unwrap();
        std::fs::write(dir.join("options.txt"), b"exclusiveFullscreen:false\n").unwrap();
        std::fs::write(dir.join("config/sodium-options.json"), b"broken").unwrap();
        let warning = prepare_fullscreen(dir, "00000000000000000000000000000000").unwrap();
        assert!(warning.starts_with("[Noxmera Sync] Sodium fullscreen:"));
        assert_eq!(std::fs::read(&marker).unwrap(), b"1\n");
        assert_eq!(
            std::fs::read(dir.join("config/sodium-options.json")).unwrap(),
            b"broken"
        );
    }
    #[test]
    fn launch_sync_keeps_broken_config_and_still_processes_other_mods_and_maps() {
        use crate::xaero_settings::{Component, Profile};
        let root = tempfile::tempdir().unwrap();
        let dir = root.path();
        std::fs::create_dir(dir.join("mods")).unwrap();
        std::fs::create_dir(dir.join("config")).unwrap();
        for (id, version) in [
            ("sodium", "0.10.0"),
            ("sodium-extra", "0.10.0"),
            ("xaerominimap", "26.6.1"),
            ("xaeroworldmap", "1.48.0"),
        ] {
            let mut jar = zip::ZipWriter::new(
                File::create(dir.join("mods").join(format!("{id}.jar"))).unwrap(),
            );
            jar.start_file("fabric.mod.json", zip::write::SimpleFileOptions::default())
                .unwrap();
            jar.write_all(
                serde_json::json!({"id":id,"version":version})
                    .to_string()
                    .as_bytes(),
            )
            .unwrap();
            jar.finish().unwrap();
        }
        std::fs::write(
            dir.join(crate::sodium_settings::PENDING),
            serde_json::to_vec(&crate::sodium_settings::Profile::default()).unwrap(),
        )
        .unwrap();
        std::fs::write(
            dir.join("config/sodium-options.json"),
            br#"{"performance":{"use_entity_culling":false}}"#,
        )
        .unwrap();
        std::fs::write(
            dir.join(crate::sodium_extra_settings::PENDING),
            serde_json::to_vec(&crate::sodium_extra_settings::Profile::default()).unwrap(),
        )
        .unwrap();
        for component in Component::ALL {
            std::fs::write(
                dir.join(component.pending()),
                serde_json::to_vec(&Profile::default()).unwrap(),
            )
            .unwrap();
        }
        let broken = dir.join("config/xaero/minimap/profiles/default.cfg");
        std::fs::create_dir_all(broken.parent().unwrap()).unwrap();
        std::fs::write(&broken, b"malformed").unwrap();
        let world = dir.join("config/xaeroworldmap.txt");
        std::fs::write(&world, b"lighting:false\nforeign:kept\n").unwrap();
        let messages = prepare_pending(dir, "26.3");
        assert!(messages.iter().any(|m| m.contains("Sodium: 1 applied")));
        assert!(
            messages
                .iter()
                .any(|m| m.contains("Xaero Minimap:") && m.contains("retry"))
        );
        assert!(
            messages
                .iter()
                .any(|m| m.contains("Sodium Extra: 0 applied"))
        );
        assert_eq!(std::fs::read(&broken).unwrap(), b"malformed");
        assert!(
            std::fs::read_to_string(&world)
                .unwrap()
                .contains("lighting:true\n")
        );
        assert!(
            std::fs::read_to_string(&world)
                .unwrap()
                .contains("foreign:kept\n")
        );
        assert!(dir.join(Component::Minimap.pending()).exists());
        assert!(dir.join(crate::sodium_extra_settings::PENDING).exists());
        assert!(!dir.join("config/sodium-extra-options.json").exists());
    }
}
