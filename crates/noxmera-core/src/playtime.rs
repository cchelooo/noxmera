//! Process play time kept separately from settings to preserve editor revisions.
use crate::{InstanceStore, storage::safe_relative};
use serde::{Deserialize, Serialize};
use std::io::{Read, Write};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub struct PlayTime {
    pub total_seconds: u64,
    pub last_seconds: u64,
    pub sessions: u64,
}
impl InstanceStore {
    pub fn play_time(&self, name: &str) -> Result<PlayTime, String> {
        let path = safe_relative(
            &self.directory(name).map_err(|e| e.to_string())?,
            "noxmera-playtime.json",
        )?;
        let file = match std::fs::File::open(&path) {
            Ok(file) => file,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Ok(PlayTime::default());
            }
            Err(error) => return Err(error.to_string()),
        };
        let mut bytes = Vec::new();
        file.take(4097)
            .read_to_end(&mut bytes)
            .map_err(|e| e.to_string())?;
        if bytes.len() > 4096 {
            return Err("Archivo de tiempo jugado demasiado grande".into());
        }
        serde_json::from_slice(&bytes).map_err(|_| "Archivo de tiempo jugado inválido".into())
    }
    pub fn record_play_time(&self, name: &str, seconds: u64) -> Result<(), String> {
        let _lock = self.lock_mutations().map_err(|e| e.to_string())?;
        let mut time = self.play_time(name)?;
        time.total_seconds = time.total_seconds.saturating_add(seconds);
        time.last_seconds = seconds;
        time.sessions = time.sessions.saturating_add(1);
        let directory = self.directory(name).map_err(|e| e.to_string())?;
        let path = safe_relative(&directory, "noxmera-playtime.json")?;
        let mut temporary =
            tempfile::NamedTempFile::new_in(directory).map_err(|e| e.to_string())?;
        temporary
            .write_all(&serde_json::to_vec(&time).map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?;
        temporary.as_file().sync_all().map_err(|e| e.to_string())?;
        temporary.persist(path).map_err(|e| e.to_string())?;
        Ok(())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn play_time_keeps_settings_revision_and_rejects_corruption() {
        let root = tempfile::tempdir().unwrap();
        let store = InstanceStore::new(crate::LauncherPaths::new(root.path()));
        store
            .create(&crate::Instance::new("Fixture".into(), "1.21.1".into()))
            .unwrap();
        let document = store.load("Fixture").unwrap();
        store.record_play_time("Fixture", 90).unwrap();
        store.record_play_time("Fixture", 15).unwrap();
        assert_eq!(
            store.play_time("Fixture").unwrap(),
            PlayTime {
                total_seconds: 105,
                last_seconds: 15,
                sessions: 2
            }
        );
        assert_eq!(
            store.load("Fixture").unwrap().revision(),
            document.revision()
        );
        let path = store
            .directory("Fixture")
            .unwrap()
            .join("noxmera-playtime.json");
        std::fs::write(&path, b"broken").unwrap();
        assert!(store.record_play_time("Fixture", 1).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), b"broken");
    }
}
