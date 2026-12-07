//! Per-UUID completed-session totals, independent of account logout and instances.
use super::*;
use std::collections::BTreeMap;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Times {
    schema: u32,
    seconds: BTreeMap<String, u64>,
    #[serde(default)]
    legacy_owner: Option<String>,
}

#[cfg(test)]
#[path = "time_tests.rs"]
mod tests;
impl AccountStore {
    fn read_times(&self) -> Result<Times, String> {
        let path = self.paths.root().join("account-playtime.json");
        reject_symlink(&path)?;
        let file = match File::open(path) {
            Ok(file) => file,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Ok(Times {
                    schema: 2,
                    seconds: BTreeMap::new(),
                    legacy_owner: None,
                });
            }
            Err(_) => return Err("No se pudo leer el tiempo de las cuentas".into()),
        };
        let mut bytes = Vec::new();
        file.take(256 * 1024 + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| "No se pudo leer el tiempo de las cuentas")?;
        if bytes.len() > 256 * 1024 {
            return Err("El historial de cuentas es demasiado grande".into());
        }
        let times: Times =
            serde_json::from_slice(&bytes).map_err(|_| "Historial de cuentas no compatible")?;
        if !matches!(times.schema, 1 | 2)
            || (times.schema == 1 && times.legacy_owner.is_some())
            || times.seconds.len() > 1024
            || times
                .seconds
                .keys()
                .any(|id| !valid_key(id) || key(id) != *id)
            || times
                .legacy_owner
                .as_ref()
                .is_some_and(|id| !valid_key(id) || key(id) != *id)
        {
            return Err("Historial de cuentas no compatible".into());
        }
        Ok(times)
    }
    pub fn played_times(&self) -> Result<BTreeMap<String, u64>, String> {
        let _lock = self.lock()?;
        Ok(self.read_times()?.seconds)
    }
    pub fn played_time(&self, uuid: &str) -> Result<Option<u64>, String> {
        Ok(self.played_times()?.get(&key(uuid)).copied())
    }
    pub fn record_play_time(&self, uuid: &str, seconds: u64) -> Result<(), String> {
        let _lock = self.lock()?;
        self.add_time(uuid, seconds)
    }
    fn add_time(&self, uuid: &str, seconds: u64) -> Result<(), String> {
        if !valid_key(uuid) {
            return Err("UUID no válido".into());
        }
        let mut times = self.read_times()?;
        let total = times.seconds.entry(key(uuid)).or_default();
        *total = total.saturating_add(seconds);
        self.write_times(&mut times)
    }
    /// Serializes the two totals with history recovery, including concurrent exits.
    /// Account totals still advance if the instance was removed or its history broke.
    pub fn record_instance_session(&self, name: &str, uuid: &str, seconds: u64) -> Vec<String> {
        let store = crate::InstanceStore::new(self.paths.clone());
        let lock = self.lock();
        let mut errors = Vec::new();
        if let Err(error) = store.record_play_time(name, seconds) {
            errors.push(error);
        }
        match lock {
            Ok(_lock) => {
                if let Err(error) = self.add_time(uuid, seconds) {
                    errors.push(error);
                }
            }
            Err(error) => errors.push(error),
        }
        errors
    }
    /// Claims the available, previously unattributed instance history once for
    /// the active profile. Already counted per-account seconds are not added twice.
    pub fn restore_instance_history(&self) -> Result<(), String> {
        let mut lock = self.lock()?;
        let mut times = self.read_times()?;
        if times.legacy_owner.is_some() {
            return Ok(());
        }
        let Some(profile) = self.load_locked(&mut lock)?.profile else {
            return Ok(());
        };
        let store = crate::InstanceStore::new(self.paths.clone());
        let _instances_lock = store.lock_mutations().map_err(|e| e.to_string())?;
        let mut available = 0u64;
        for name in store.names().map_err(|e| e.to_string())? {
            available = available.saturating_add(store.play_time(&name)?.total_seconds);
        }
        let counted = times
            .seconds
            .values()
            .fold(0u64, |sum, n| sum.saturating_add(*n));
        let unclaimed = available.saturating_sub(counted);
        let id = key(&profile.uuid);
        if unclaimed > 0 {
            let total = times.seconds.entry(id.clone()).or_default();
            *total = total.saturating_add(unclaimed);
        }
        times.legacy_owner = Some(id);
        self.write_times(&mut times)
    }
    fn write_times(&self, times: &mut Times) -> Result<(), String> {
        if times.seconds.len() > 1024 {
            return Err("Se alcanzó el límite del historial de cuentas".into());
        }
        times.schema = 2;
        let mut temporary = tempfile::NamedTempFile::new_in(self.paths.root())
            .map_err(|_| "No se pudo preparar el historial de cuentas")?;
        temporary
            .write_all(
                &serde_json::to_vec(&times)
                    .map_err(|_| "No se pudo guardar el historial de cuentas")?,
            )
            .map_err(|_| "No se pudo guardar el historial de cuentas")?;
        temporary
            .as_file()
            .sync_all()
            .map_err(|_| "No se pudo sincronizar el historial de cuentas")?;
        temporary
            .persist(self.paths.root().join("account-playtime.json"))
            .map_err(|_| "No se pudo guardar el historial de cuentas")?;
        Ok(())
    }
}
