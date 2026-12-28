//! Legacy-compatible account persistence. Tokens never appear in Debug output.
use crate::LauncherPaths;
mod protect;
mod time;
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File, OpenOptions},
    io::{Read, Seek, SeekFrom, Write},
    path::PathBuf,
};

const MAX_ACCOUNT_BYTES: u64 = 512 * 1024;
/// Encrypted accounts are stored in base64, a third larger.
const MAX_FILE_BYTES: u64 = 2 * MAX_ACCOUNT_BYTES;
/// Schema 3: tokens issued to Noxmera Launcher's own Microsoft client ID (1.1.0).
/// Schema 2 and the single-profile legacy file hold tokens of the client ID used
/// before, which Microsoft will not refresh for this one: they read as signed out.
const SCHEMA: u32 = 3;

#[derive(Serialize, Deserialize, Clone)]
pub struct MinecraftProfile {
    pub name: String,
    pub uuid: String,
    pub skin_url: String,
    pub access_token: String,
    #[serde(default)]
    pub refresh_token: Option<String>,
}

impl std::fmt::Debug for MinecraftProfile {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("MinecraftProfile")
            .field("name", &self.name)
            .field("uuid", &self.uuid)
            .finish_non_exhaustive()
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct AccountRevision {
    bytes: Option<Vec<u8>>,
    generation: u64,
}

pub struct AccountSnapshot {
    pub profile: Option<MinecraftProfile>,
    pub accounts: Vec<MinecraftProfile>,
    pub revision: AccountRevision,
}

#[derive(Clone)]
pub struct AccountStore {
    paths: LauncherPaths,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Vault {
    schema: u32,
    active: Option<String>,
    accounts: Vec<MinecraftProfile>,
}
fn key(uuid: &str) -> String {
    uuid.replace('-', "").to_ascii_lowercase()
}
fn valid_key(uuid: &str) -> bool {
    !key(uuid).is_empty()
        && uuid.len() <= 128
        && uuid
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'-')
}
impl Vault {
    fn from_snapshot(snapshot: AccountSnapshot) -> Self {
        Self {
            schema: SCHEMA,
            active: snapshot.profile.as_ref().map(|p| key(&p.uuid)),
            accounts: snapshot.accounts,
        }
    }
    fn validate(&self) -> Result<(), String> {
        let mut ids = std::collections::HashSet::new();
        if self.schema != SCHEMA
            || self.accounts.len() > 32
            || self.accounts.iter().any(|p| {
                !valid_key(&p.uuid)
                    || !ids.insert(key(&p.uuid))
                    || p.name.len() > 256
                    || p.skin_url.len() > 4096
            })
            || self.active.as_ref().is_some_and(|id| !ids.contains(id))
        {
            return Err("El archivo de cuentas guardadas no tiene un formato compatible".into());
        }
        Ok(())
    }
}
impl AccountStore {
    pub fn new(paths: LauncherPaths) -> Self {
        Self { paths }
    }
    fn path(&self) -> PathBuf {
        self.paths.root().join("accounts.json")
    }
    pub fn load(&self) -> Result<AccountSnapshot, String> {
        let mut lock = self.lock()?;
        self.load_locked(&mut lock)
    }
    fn load_locked(&self, lock: &mut File) -> Result<AccountSnapshot, String> {
        let generation = generation(lock)?;
        let path = self.path();
        reject_symlink(&path)?;
        let file = match File::open(&path) {
            Ok(file) => file,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Ok(AccountSnapshot {
                    profile: None,
                    accounts: vec![],
                    revision: AccountRevision {
                        bytes: None,
                        generation,
                    },
                });
            }
            Err(_) => return Err("No se pudieron leer las cuentas guardadas".into()),
        };
        let mut bytes = Vec::new();
        file.take(MAX_FILE_BYTES + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| "No se pudieron leer las cuentas guardadas")?;
        if bytes.len() as u64 > MAX_FILE_BYTES {
            return Err("Las cuentas guardadas superan el límite de 512 KiB".into());
        }
        let parse = |bytes: &[u8]| {
            serde_json::from_slice::<serde_json::Value>(bytes)
                .map_err(|_| "El archivo de cuenta guardada no tiene un formato válido")
        };
        let mut value = parse(&bytes)?;
        let stored = protect::open(&value);
        let encrypted = !matches!(stored, protect::Stored::Plain);
        match stored {
            protect::Stored::Plain => {}
            protect::Stored::Opened(plain) => value = parse(&plain)?,
            // Signed out rather than an error, so the user can sign in again. The file is
            // left as it is until then: it still opens where it was saved.
            protect::Stored::Unreadable => {
                static LOGGED: std::sync::Once = std::sync::Once::new();
                LOGGED.call_once(|| {
                    log::warn!(
                        "Saved accounts were encrypted by another user or computer; sign in again"
                    );
                });
                return Ok(AccountSnapshot {
                    profile: None,
                    accounts: vec![],
                    revision: AccountRevision {
                        bytes: Some(bytes),
                        generation,
                    },
                });
            }
        }
        // Accounts saved before 1.1.0 (schema 2, or the legacy single profile) were
        // signed in with another app's client ID: sign in again. The file is left as
        // it is until the next sign-in replaces it.
        let previous_app = value
            .get("schema")
            .is_none_or(|schema| schema.as_u64() == Some(2));
        if previous_app {
            static LOGGED: std::sync::Once = std::sync::Once::new();
            LOGGED.call_once(|| {
                log::info!("Saved accounts predate Noxmera's own Microsoft app; sign in again");
            });
            return Ok(AccountSnapshot {
                profile: None,
                accounts: vec![],
                revision: AccountRevision {
                    bytes: Some(bytes),
                    generation,
                },
            });
        }
        let vault = serde_json::from_value::<Vault>(value)
            .map_err(|_| "Formato de cuentas no compatible")?;
        vault.validate()?;
        // Accounts saved before sessions were encrypted: encrypt them now, without signing
        // anyone out. The accounts are the same, so the generation does not change.
        if cfg!(windows) && !encrypted {
            match self.stage(&vault).and_then(|(file, sealed)| {
                file.persist(&path)
                    .map_err(|_| "No se pudieron reemplazar las cuentas")?;
                Ok(sealed)
            }) {
                Ok(sealed) => {
                    bytes = sealed;
                    log::info!("Saved accounts are now encrypted");
                }
                Err(error) => log::warn!("Saved accounts could not be encrypted: {error}"),
            }
        }
        let profile = vault
            .active
            .as_ref()
            .and_then(|id| vault.accounts.iter().find(|p| key(&p.uuid) == *id))
            .cloned();
        Ok(AccountSnapshot {
            profile,
            accounts: vault.accounts,
            revision: AccountRevision {
                bytes: Some(bytes),
                generation,
            },
        })
    }
    /// Login adds or replaces this UUID and makes it active. Refreshes use the same CAS.
    pub fn save(
        &self,
        profile: &MinecraftProfile,
        expected: &AccountRevision,
    ) -> Result<(), String> {
        self.save_revision(profile, expected).map(|_| ())
    }
    pub fn save_revision(
        &self,
        profile: &MinecraftProfile,
        expected: &AccountRevision,
    ) -> Result<AccountRevision, String> {
        let mut lock = self.lock()?;
        let mut vault = Vault::from_snapshot(self.check_revision(expected, &mut lock)?);
        if let Some(old) = vault
            .accounts
            .iter_mut()
            .find(|p| key(&p.uuid) == key(&profile.uuid))
        {
            *old = profile.clone();
        } else {
            vault.accounts.push(profile.clone());
        }
        vault.active = Some(key(&profile.uuid));
        self.persist(&vault, &mut lock)
    }
    /// Validating an inactive session must never activate it or re-add a removed UUID.
    pub fn update_profile(
        &self,
        profile: &MinecraftProfile,
        expected: &AccountRevision,
    ) -> Result<(), String> {
        let mut lock = self.lock()?;
        let mut vault = Vault::from_snapshot(self.check_revision(expected, &mut lock)?);
        let account = vault
            .accounts
            .iter_mut()
            .find(|p| key(&p.uuid) == key(&profile.uuid))
            .ok_or("La cuenta ya no está guardada")?;
        *account = profile.clone();
        self.persist(&vault, &mut lock).map(|_| ())
    }
    pub fn set_active(&self, uuid: &str, expected: &AccountRevision) -> Result<(), String> {
        let mut lock = self.lock()?;
        let mut vault = Vault::from_snapshot(self.check_revision(expected, &mut lock)?);
        if !vault.accounts.iter().any(|p| key(&p.uuid) == key(uuid)) {
            return Err("La cuenta ya no está guardada".into());
        }
        vault.active = Some(key(uuid));
        self.persist(&vault, &mut lock).map(|_| ())
    }
    pub fn logout_account(&self, uuid: &str, expected: &AccountRevision) -> Result<(), String> {
        let mut lock = self.lock()?;
        let mut vault = Vault::from_snapshot(self.check_revision(expected, &mut lock)?);
        if !vault.accounts.iter().any(|p| key(&p.uuid) == key(uuid)) {
            return Err("La cuenta ya no está guardada".into());
        }
        vault.accounts.retain(|p| key(&p.uuid) != key(uuid));
        if vault.active.as_deref() == Some(key(uuid).as_str()) {
            vault.active = None;
        }
        self.persist(&vault, &mut lock).map(|_| ())
    }
    /// Sidebar logout removes only the active account; other saved sessions stay inactive.
    pub fn logout(&self, expected: &AccountRevision) -> Result<(), String> {
        let snapshot = self.load()?;
        if let Some(profile) = snapshot.profile {
            self.logout_account(&profile.uuid, expected)
        } else {
            self.cancel_login(expected)
        }
    }
    pub fn cancel_login(&self, expected: &AccountRevision) -> Result<(), String> {
        let mut lock = self.lock()?;
        self.check_revision(expected, &mut lock)?;
        bump_generation(&mut lock)
    }
    fn persist(&self, vault: &Vault, lock: &mut File) -> Result<AccountRevision, String> {
        vault.validate()?;
        reject_symlink(&self.path())?;
        if vault.accounts.is_empty() {
            bump_generation(lock)?;
            match fs::remove_file(self.path()) {
                Ok(()) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(_) => return Err("No se pudo retirar la cuenta guardada".into()),
            }
            return Ok(AccountRevision {
                bytes: None,
                generation: generation(lock)?,
            });
        }
        let (temporary, bytes) = self.stage(vault)?;
        bump_generation(lock)?;
        temporary
            .persist(self.path())
            .map_err(|_| "No se pudieron reemplazar las cuentas")?;
        Ok(AccountRevision {
            bytes: Some(bytes),
            generation: generation(lock)?,
        })
    }
    /// The accounts file, encrypted and synced, ready to replace the saved one; and its bytes.
    fn stage(&self, vault: &Vault) -> Result<(tempfile::NamedTempFile, Vec<u8>), String> {
        let plain = serde_json::to_vec_pretty(vault)
            .map_err(|_| "No se pudieron serializar las cuentas")?;
        if plain.len() as u64 > MAX_ACCOUNT_BYTES {
            return Err("Las cuentas superan el límite de 512 KiB".into());
        }
        let bytes = protect::seal(plain)?;
        let mut temporary = tempfile::NamedTempFile::new_in(self.paths.root())
            .map_err(|_| "No se pudo preparar el archivo de cuentas")?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            temporary
                .as_file()
                .set_permissions(fs::Permissions::from_mode(0o600))
                .map_err(|_| "No se pudieron proteger los permisos de las cuentas")?;
        }
        temporary
            .write_all(&bytes)
            .map_err(|_| "No se pudieron guardar las cuentas")?;
        temporary
            .as_file()
            .sync_all()
            .map_err(|_| "No se pudieron sincronizar las cuentas")?;
        Ok((temporary, bytes))
    }
    fn check_revision(
        &self,
        expected: &AccountRevision,
        lock: &mut File,
    ) -> Result<AccountSnapshot, String> {
        let snapshot = self.load_locked(lock)?;
        if &snapshot.revision != expected {
            return Err("La cuenta cambió en otra ventana. Actualiza antes de continuar".into());
        }
        Ok(snapshot)
    }
    fn lock(&self) -> Result<File, String> {
        fs::create_dir_all(self.paths.root())
            .map_err(|_| "No se pudo crear la carpeta de cuentas")?;
        let path = self.paths.root().join(".noxmera-accounts.lock");
        reject_symlink(&path)?;
        let file = OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(path)
            .map_err(|_| "No se pudo abrir el bloqueo de cuentas")?;
        file.lock().map_err(|_| "No se pudo bloquear la cuenta")?;
        Ok(file)
    }
}
fn generation(file: &mut File) -> Result<u64, String> {
    file.seek(SeekFrom::Start(0))
        .map_err(|_| "No se pudo leer la revisión de cuenta")?;
    if file
        .metadata()
        .map_err(|_| "No se pudo leer la revisión de cuenta")?
        .len()
        == 0
    {
        return Ok(0);
    }
    let mut bytes = [0; 8];
    file.read_exact(&mut bytes)
        .map_err(|_| "La revisión de cuenta no es válida")?;
    Ok(u64::from_le_bytes(bytes))
}

fn bump_generation(file: &mut File) -> Result<(), String> {
    let next = generation(file)?
        .checked_add(1)
        .ok_or("Se agotó la revisión de cuenta")?;
    file.seek(SeekFrom::Start(0))
        .map_err(|_| "No se pudo actualizar la revisión de cuenta")?;
    file.write_all(&next.to_le_bytes())
        .map_err(|_| "No se pudo actualizar la revisión de cuenta")?;
    file.set_len(8)
        .map_err(|_| "No se pudo actualizar la revisión de cuenta")?;
    file.sync_all()
        .map_err(|_| "No se pudo sincronizar la revisión de cuenta".to_string())
}

fn reject_symlink(path: &std::path::Path) -> Result<(), String> {
    if fs::symlink_metadata(path).is_ok_and(|meta| meta.file_type().is_symlink()) {
        return Err("El archivo de cuenta no puede ser un enlace simbólico".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn profile() -> MinecraftProfile {
        MinecraftProfile {
            name: "Test".into(),
            uuid: "uuid".into(),
            skin_url: "skin".into(),
            access_token: "FAKE-SECRET".into(),
            refresh_token: Some("FAKE-REFRESH".into()),
        }
    }
    #[test]
    fn stores_atomically_and_does_not_resurrect_logout() {
        let root = tempfile::tempdir().unwrap();
        let store = AccountStore::new(LauncherPaths::new(root.path()));
        let missing = store.load().unwrap();
        let revision = store.save_revision(&profile(), &missing.revision).unwrap();
        let saved = store.load().unwrap();
        assert!(revision == saved.revision);
        assert_eq!(saved.profile.as_ref().unwrap().name, "Test");
        assert!(!format!("{:?}", saved.profile).contains("FAKE-"));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::metadata(store.path()).unwrap().permissions().mode() & 0o777,
                0o600
            );
        }
        store.logout(&saved.revision).unwrap();
        assert!(store.save(&profile(), &saved.revision).is_err());
        assert!(store.load().unwrap().profile.is_none());
        assert!(store.save(&profile(), &missing.revision).is_err());
        // Even an absent -> saved -> absent cycle invalidates an older login.
        let now = store.load().unwrap();
        store.save(&profile(), &now.revision).unwrap();
    }
    #[test]
    fn cancelled_login_cannot_save_and_keeps_existing_account() {
        let root = tempfile::tempdir().unwrap();
        let store = AccountStore::new(LauncherPaths::new(root.path()));
        let missing = store.load().unwrap();
        store.save(&profile(), &missing.revision).unwrap();
        let before = store.load().unwrap();
        store.cancel_login(&before.revision).unwrap();
        assert!(store.save(&profile(), &before.revision).is_err());
        assert_eq!(store.load().unwrap().profile.unwrap().name, "Test");
    }

    #[test]
    fn invalid_or_large_accounts_are_reported_without_token_contents() {
        let root = tempfile::tempdir().unwrap();
        let store = AccountStore::new(LauncherPaths::new(root.path()));
        fs::write(store.path(), b"FAKE-SECRET").unwrap();
        assert!(!store.load().err().unwrap().contains("FAKE-SECRET"));
        fs::write(store.path(), vec![b'x'; MAX_FILE_BYTES as usize + 1]).unwrap();
        assert!(store.load().is_err());
    }
    #[cfg(unix)]
    #[test]
    fn refuses_account_symlinks() {
        let root = tempfile::tempdir().unwrap();
        let outside = tempfile::NamedTempFile::new().unwrap();
        let store = AccountStore::new(LauncherPaths::new(root.path()));
        std::os::unix::fs::symlink(outside.path(), store.path()).unwrap();
        assert!(store.load().is_err());
    }
}

#[cfg(test)]
#[path = "accounts/tests.rs"]
mod multi_account_tests;
