//! The data exchanged with Global, and the limits it is checked against on arrival.
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

pub const SCHEMA: u32 = 1;
pub const MAX_MODS: usize = 2048;
pub const MAX_MOD_BYTES: u64 = 512 * 1024 * 1024;
pub const MAX_PACK_BYTES: u64 = 8 * 1024 * 1024 * 1024;
pub const CHUNK_BYTES: u64 = 4 * 1024 * 1024;
/// Serialized manifest bound shared with the Worker (`MANIFEST_LIMIT`).
pub const MAX_MANIFEST_BYTES: usize = 8 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProgressUpdate {
    pub message: String,
    /// Completed payload bytes, including verified local reuse; not a promise
    /// that the revision has been committed yet. None marks an unknown stage.
    pub bytes: Option<(u64, u64)>,
}
impl From<String> for ProgressUpdate {
    fn from(message: String) -> Self {
        Self {
            message,
            bytes: None,
        }
    }
}
impl From<&str> for ProgressUpdate {
    fn from(message: &str) -> Self {
        message.to_owned().into()
    }
}

pub fn uuid(value: &str) -> Result<String, String> {
    let value = value.trim();
    if value.len() != 32 && value.len() != 36 {
        return Err("Invalid Minecraft UUID".into());
    }
    if value.len() == 36
        && ![8, 13, 18, 23]
            .into_iter()
            .all(|index| value.as_bytes()[index] == b'-')
    {
        return Err("Invalid Minecraft UUID".into());
    }
    let normalized = value.replace('-', "").to_ascii_lowercase();
    validate_hex(&normalized, 32)?;
    Ok(normalized)
}
pub fn validate_hex(value: &str, len: usize) -> Result<(), String> {
    if value.len() != len
        || !value
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
    {
        return Err("Invalid content identifier".into());
    }
    Ok(())
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Identity {
    pub uuid: String,
    pub name: String,
}
#[derive(Clone, Default, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Capabilities {
    pub can_publish: bool,
    pub is_admin: bool,
    #[serde(skip)]
    pub legacy: bool,
}
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Publisher {
    pub uuid: String,
    pub name: String,
    pub enabled: bool,
}
impl Publisher {
    pub fn identity(&self) -> Identity {
        Identity {
            uuid: self.uuid.clone(),
            name: self.name.clone(),
        }
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Artwork {
    pub reference: Option<String>,
    pub sha256: Option<String>,
    pub size: Option<u64>,
    pub url: Option<String>,
}
impl Artwork {
    pub fn validate(&self) -> Result<(), String> {
        if let Some(reference) = &self.reference {
            if !crate::icons::valid_reference(reference) {
                return Err("Invalid Global icon".into());
            }
            if let Some(hash) = crate::icons::custom_id(reference) {
                if self.sha256.as_deref() != Some(hash)
                    || !self.size.is_some_and(|size| size > 0 && size <= 256 * 1024)
                    || self.url.is_none()
                {
                    return Err("Invalid Global icon payload".into());
                }
                return Ok(());
            }
        }
        if self.sha256.is_some() || self.size.is_some() || self.url.is_some() {
            return Err("Unexpected Global icon payload".into());
        }
        Ok(())
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LocalArtwork {
    pub reference: Option<String>,
    pub png: Option<Vec<u8>>,
}
impl Identity {
    pub fn validate(&self) -> Result<(), String> {
        if uuid(&self.uuid)? != self.uuid
            || self.name.is_empty()
            || self.name.len() > 16
            || !self
                .name
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
        {
            return Err("Invalid Minecraft identity".into());
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    Owner,
    Editor,
    Follower,
    Blocked,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Access {
    pub schema: u32,
    pub instance_id: String,
    pub revision: u64,
    pub owner: Identity,
    #[serde(default)]
    pub editors: BTreeMap<String, String>,
    #[serde(default)]
    pub blocked: BTreeSet<String>,
}
impl Access {
    pub fn validate(&self) -> Result<(), String> {
        validate_hex(&self.instance_id, 32)?;
        self.owner.validate()?;
        if self.schema != SCHEMA
            || self.revision == 0
            || self.editors.len() > 128
            || self.blocked.len() > 2048
        {
            return Err("Invalid Global permissions".into());
        }
        if self.editors.contains_key(&self.owner.uuid) || self.blocked.contains(&self.owner.uuid) {
            return Err("The owner cannot be removed or blocked".into());
        }
        for (id, name) in &self.editors {
            Identity {
                uuid: id.clone(),
                name: name.clone(),
            }
            .validate()?;
        }
        for id in &self.blocked {
            if uuid(id)? != *id {
                return Err("Invalid blocked UUID".into());
            }
        }
        Ok(())
    }
    pub fn role(&self, account: &str) -> Result<Role, String> {
        self.validate()?;
        let account = uuid(account)?;
        Ok(if account == self.owner.uuid {
            Role::Owner
        } else if self.blocked.contains(&account) {
            Role::Blocked
        } else if self.editors.contains_key(&account) {
            Role::Editor
        } else {
            Role::Follower
        })
    }
    pub fn can_update(&self, instance_id: &str, account: &str) -> Result<(), String> {
        if self.instance_id != instance_id {
            return Err("Permissions belong to another Global instance".into());
        }
        if self.role(account)? == Role::Blocked {
            return Err("Updates are blocked for this Global instance".into());
        }
        Ok(())
    }
    pub fn can_publish(&self, instance_id: &str, account: &str) -> Result<(), String> {
        self.can_update(instance_id, account)?;
        if !matches!(self.role(account)?, Role::Owner | Role::Editor) {
            return Err("Only the owner or an editor can publish updates".into());
        }
        Ok(())
    }
    pub fn can_manage(&self, account: &str) -> Result<(), String> {
        if self.role(account)? != Role::Owner {
            return Err("Only the owner can manage Global permissions".into());
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModFile {
    pub name: String,
    pub size: u64,
    pub sha1: String,
    pub sha256: String,
    pub chunks: Vec<Chunk>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Chunk {
    pub sha256: String,
    pub size: u64,
}
impl ModFile {
    pub fn validate(&self) -> Result<(), String> {
        self.validate_file(false)
    }
    pub(super) fn validate_file(&self, resource_pack: bool) -> Result<(), String> {
        crate::storage::validate_portable_name(&self.name)?;
        if resource_pack && !self.name.ends_with(".zip") {
            return Err("Shared resource packs must be ZIP files".into());
        }
        if !resource_pack && !self.name.ends_with(".jar") && !self.name.ends_with(".jar.disabled") {
            return Err("Global instances only synchronize JAR mods".into());
        }
        self.validate_chunks(false)
    }
    pub(super) fn validate_chunks(&self, allow_empty: bool) -> Result<(), String> {
        if (!allow_empty && self.size == 0) || self.size > MAX_MOD_BYTES {
            return Err("Invalid Global mod size".into());
        }
        validate_hex(&self.sha1, 40)?;
        validate_hex(&self.sha256, 64)?;
        if (self.chunks.is_empty() != (allow_empty && self.size == 0)) || self.chunks.len() > 128 {
            return Err("Invalid Global mod chunks".into());
        }
        let mut size = 0;
        for (index, chunk) in self.chunks.iter().enumerate() {
            validate_hex(&chunk.sha256, 64)?;
            if chunk.size == 0
                || chunk.size > CHUNK_BYTES
                || (index + 1 < self.chunks.len() && chunk.size != CHUNK_BYTES)
            {
                return Err("Invalid Global chunk size".into());
            }
            size += chunk.size;
        }
        if size != self.size {
            return Err("Global chunk sizes do not match the mod".into());
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    pub schema: u32,
    pub instance_id: String,
    pub revision: u64,
    pub name: String,
    pub minecraft: String,
    pub loader: Option<String>,
    pub loader_version: Option<String>,
    pub mods: Vec<ModFile>,
    #[serde(default, skip_serializing_if = "super::SharedContent::is_empty")]
    pub content: super::SharedContent,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Summary {
    pub instance_id: String,
    pub revision: u64,
    pub name: String,
    pub minecraft: String,
    pub loader: Option<String>,
    pub loader_version: Option<String>,
    pub owner: Identity,
    pub mod_count: usize,
    /// Icon identity listed with the catalog so cards need no request per row.
    /// No download location: content still requires an authorized chunk lookup.
    #[serde(default)]
    pub artwork: Option<CatalogArtwork>,
}
impl Summary {
    pub fn validate(&self) -> Result<(), String> {
        validate_hex(&self.instance_id, 32)?;
        self.owner.validate()?;
        crate::storage::validate_portable_name(&self.name)?;
        if let Some(artwork) = &self.artwork {
            artwork.validate()?;
        }
        Ok(())
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CatalogArtwork {
    pub reference: Option<String>,
    pub sha256: Option<String>,
    pub size: Option<u64>,
}
impl CatalogArtwork {
    pub fn validate(&self) -> Result<(), String> {
        Artwork {
            reference: self.reference.clone(),
            sha256: self.sha256.clone(),
            size: self.size,
            // Only presence is checked for custom icons; the catalog never lists it.
            url: self.sha256.as_ref().map(|_| String::new()),
        }
        .validate()
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Details {
    pub manifest: Manifest,
    pub access: Access,
}
impl Details {
    pub fn validate(&self) -> Result<(), String> {
        self.manifest.validate()?;
        self.access.validate()?;
        if self.manifest.instance_id != self.access.instance_id {
            return Err("Global instance and permissions do not match".into());
        }
        Ok(())
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Member {
    pub uuid: String,
    pub name: String,
    pub installed_revision: u64,
    pub role: Role,
}
impl Manifest {
    pub fn validate(&self) -> Result<(), String> {
        validate_hex(&self.instance_id, 32)?;
        crate::storage::validate_portable_name(&self.name)?;
        crate::storage::validate_portable_name(&self.minecraft)?;
        if self.schema != SCHEMA || self.revision == 0 || self.mods.len() > MAX_MODS {
            return Err("Invalid Global manifest".into());
        }
        match (self.loader.as_deref(), self.loader_version.as_deref()) {
            (None | Some("vanilla"), None) => {}
            (Some("fabric" | "quilt" | "forge" | "neoforge"), Some(version)) => {
                crate::storage::validate_portable_name(version)?
            }
            _ => return Err("Invalid Global modloader".into()),
        }
        let mut names = BTreeSet::new();
        let mut total = 0u64;
        for file in &self.mods {
            file.validate()?;
            if !names.insert(file.name.to_lowercase()) {
                return Err("Duplicate Global mod filename".into());
            }
            total = total
                .checked_add(file.size)
                .ok_or("Invalid Global mod sizes")?;
        }
        if total > MAX_PACK_BYTES {
            return Err("Global instance exceeds 8 GiB".into());
        }
        self.content.validate(total)?;
        // Stored as an R2 object, not a D1 row; bounded for the Worker's memory.
        if serde_json::to_vec(self)
            .map_err(|_| "Invalid Global manifest")?
            .len()
            > MAX_MANIFEST_BYTES
        {
            return Err("Global manifest exceeds 8 MiB".into());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const OWNER: &str = "11111111111111111111111111111111";
    const USER: &str = "22222222222222222222222222222222";
    fn access(instance: &str) -> Access {
        Access {
            schema: SCHEMA,
            instance_id: instance.into(),
            revision: 1,
            owner: Identity {
                uuid: OWNER.into(),
                name: "Owner".into(),
            },
            editors: BTreeMap::new(),
            blocked: BTreeSet::new(),
        }
    }
    #[test]
    fn blacklist_only_revokes_updates_for_its_instance_and_even_overrides_editor_role() {
        let mut first = access("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa");
        let second = access("bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb");
        first.editors.insert(USER.into(), "Friend".into());
        first.can_publish(&first.instance_id, USER).unwrap();
        first.blocked.insert(USER.into());
        assert_eq!(first.role(USER).unwrap(), Role::Blocked);
        assert!(first.can_update(&first.instance_id, USER).is_err());
        second.can_update(&second.instance_id, USER).unwrap();
        assert!(first.can_update(&second.instance_id, USER).is_err());
        first.can_publish(&first.instance_id, OWNER).unwrap();
        assert!(first.can_manage(USER).is_err());
    }
    #[test]
    fn owner_cannot_be_blacklisted_and_uuid_input_is_normalized() {
        assert_eq!(
            uuid("AAAAAAAA-AAAA-AAAA-AAAA-AAAAAAAAAAAA").unwrap(),
            "a".repeat(32)
        );
        assert!(uuid("AAAAAAAAAAAA-AAAAAAAAAAAAAAAAAAAA").is_err());
        let mut rules = access("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa");
        rules.blocked.insert(OWNER.into());
        assert!(rules.validate().is_err());
    }
    #[test]
    fn manifests_cannot_carry_options_configs_launch_arguments_or_paths() {
        let mut value = serde_json::json!({"schema":1, "instance_id":"a".repeat(32), "revision":1,
            "name":"Summer", "minecraft":"1.21.1", "loader":"fabric", "loader_version":"0.16.10", "mods":[]});
        serde_json::from_value::<Manifest>(value.clone())
            .unwrap()
            .validate()
            .unwrap();
        value["options"] = serde_json::json!({"key_forward":"key.keyboard.x"});
        assert!(serde_json::from_value::<Manifest>(value).is_err());
        let file = ModFile {
            name: "../options.txt".into(),
            size: 8,
            sha1: "0".repeat(40),
            sha256: "0".repeat(64),
            chunks: vec![],
        };
        assert!(file.validate().is_err());
    }
}
