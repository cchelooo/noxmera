//! Minecraft's local server list. Preserve unknown NBT fields and hidden history entries.
use crate::{
    InstanceStore,
    instance_files::{read, replace},
    storage::safe_relative,
};
use fastnbt::Value;
use std::{
    collections::HashMap,
    io::{Read, Write},
    path::PathBuf,
};
const LIMIT: u64 = 4 * 1024 * 1024;
const MAX_SERVERS: usize = 2048;
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ServerEntry {
    pub index: usize,
    pub name: String,
    pub address: String,
}
#[derive(Clone)]
pub struct ServerDocument {
    original: Option<Vec<u8>>,
    root: HashMap<String, Value>,
    gzip: bool,
}
impl ServerDocument {
    #[cfg(feature = "network")]
    pub(crate) fn empty() -> Self {
        Self {
            original: None,
            root: HashMap::from([("servers".into(), Value::List(vec![]))]),
            gzip: false,
        }
    }
    #[cfg(feature = "network")]
    /// `default`: a shared server that is new to this list goes first, so the
    /// pack's default server tops Multiplayer; existing entries keep their place.
    pub(crate) fn merge_global(
        &self,
        old: &[crate::global::SharedServer],
        next: &[crate::global::SharedServer],
        default: Option<&str>,
    ) -> Result<Vec<u8>, String> {
        let mut root = self.root.clone();
        let Some(Value::List(list)) = root.get_mut("servers") else {
            return Err("Invalid server list; file kept".into());
        };
        let key = |value: &Value| -> Option<String> {
            let Value::Compound(fields) = value else {
                return None;
            };
            if matches!(fields.get("hidden"),Some(Value::Byte(v)) if *v!=0) {
                return None;
            }
            match fields.get("ip") {
                Some(Value::String(s)) => Some(s.to_lowercase()),
                _ => None,
            }
        };
        let server = |value: &Value| -> Option<crate::global::SharedServer> {
            let Value::Compound(fields) = value else {
                return None;
            };
            match (fields.get("name"), fields.get("ip")) {
                (Some(Value::String(name)), Some(Value::String(address))) => {
                    Some(crate::global::SharedServer {
                        name: name.clone(),
                        address: address.clone(),
                    })
                }
                _ => None,
            }
        };
        for previous in old {
            let indices = list
                .iter()
                .enumerate()
                .filter_map(|(i, v)| {
                    (key(v).as_deref() == Some(&previous.address.to_lowercase())).then_some(i)
                })
                .collect::<Vec<_>>();
            if indices.len() > 1 {
                return Err("Duplicate local server conflicts with Global".into());
            }
            if let Some(&index) = indices.first() {
                let current = server(&list[index]);
                let desired = next
                    .iter()
                    .find(|s| s.address.eq_ignore_ascii_case(&previous.address));
                if current.as_ref() != Some(previous) && current.as_ref() != desired {
                    return Err(format!(
                        "Local server changed; file kept: {}",
                        previous.address
                    ));
                }
                if let Some(desired) = desired {
                    let Value::Compound(fields) = &mut list[index] else {
                        unreachable!()
                    };
                    fields.insert("name".into(), Value::String(desired.name.clone()));
                    fields.insert("ip".into(), Value::String(desired.address.clone()));
                } else {
                    list.remove(index);
                }
            }
        }
        for desired in next {
            let matches = list
                .iter()
                .filter(|v| key(v).as_deref() == Some(&desired.address.to_lowercase()))
                .collect::<Vec<_>>();
            if !matches.is_empty() {
                if matches.len() != 1 || server(matches[0]).as_ref() != Some(desired) {
                    return Err(format!(
                        "A local server conflicts with Global: {}",
                        desired.address
                    ));
                }
                continue;
            }
            if list.len() >= MAX_SERVERS {
                return Err("Server list limit reached".into());
            }
            let entry = Value::Compound(HashMap::from([
                ("name".into(), Value::String(desired.name.clone())),
                ("ip".into(), Value::String(desired.address.clone())),
            ]));
            if default.is_some_and(|address| address.eq_ignore_ascii_case(&desired.address)) {
                list.insert(0, entry);
            } else {
                list.push(entry);
            }
        }
        let bytes = fastnbt::to_bytes(&root).map_err(|e| e.to_string())?;
        if bytes.len() as u64 > LIMIT {
            return Err("Server list exceeds limits".into());
        }
        if self.gzip {
            let mut output =
                flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
            output.write_all(&bytes).map_err(|e| e.to_string())?;
            output.finish().map_err(|e| e.to_string())
        } else {
            Ok(bytes)
        }
    }
    pub fn entries(&self) -> Vec<ServerEntry> {
        self.list()
            .iter()
            .enumerate()
            .filter_map(|(index, value)| {
                let Value::Compound(fields) = value else {
                    return None;
                };
                if matches!(fields.get("hidden"), Some(Value::Byte(v)) if *v != 0) {
                    return None;
                }
                let string = |key| match fields.get(key) {
                    Some(Value::String(v)) => v.clone(),
                    _ => String::new(),
                };
                Some(ServerEntry {
                    index,
                    name: string("name"),
                    address: string("ip"),
                })
            })
            .collect()
    }
    fn list(&self) -> &[Value] {
        match self.root.get("servers") {
            Some(Value::List(list)) => list,
            _ => &[],
        }
    }
}
pub enum Change {
    Add {
        name: String,
        address: String,
    },
    Edit {
        index: usize,
        name: String,
        address: String,
    },
    Remove(usize),
    RemoveMany(Vec<usize>),
    Move {
        index: usize,
        target: usize,
    },
}
#[derive(Clone)]
pub struct ServerStore {
    instances: InstanceStore,
    instance: String,
}
impl ServerStore {
    pub fn new(instances: InstanceStore, instance: String) -> Self {
        Self {
            instances,
            instance,
        }
    }
    pub fn folder(&self) -> Result<PathBuf, String> {
        self.instances
            .load(&self.instance)
            .map_err(|e| e.to_string())?;
        self.instances
            .directory(&self.instance)
            .map_err(|e| e.to_string())
    }
    pub fn load(&self) -> Result<ServerDocument, String> {
        let original = read(&safe_relative(&self.folder()?, "servers.dat")?, LIMIT)?;
        let gzip = original
            .as_ref()
            .is_some_and(|b| b.starts_with(&[0x1f, 0x8b]));
        let mut root = if let Some(bytes) = &original {
            let decoded;
            let bytes = if gzip {
                let mut buffer = Vec::new();
                flate2::read::GzDecoder::new(bytes.as_slice())
                    .take(LIMIT + 1)
                    .read_to_end(&mut buffer)
                    .map_err(|e| e.to_string())?;
                if buffer.len() as u64 > LIMIT {
                    return Err("servers.dat exceeds 4 MiB decompressed".into());
                }
                decoded = buffer;
                decoded.as_slice()
            } else {
                bytes.as_slice()
            };
            fastnbt::from_bytes_with_opts::<HashMap<String, Value>>(
                bytes,
                fastnbt::DeOpts::new().max_seq_len(65536),
            )
            .map_err(|_| "Invalid servers.dat; file kept".to_owned())?
        } else {
            HashMap::new()
        };
        root.entry("servers".into())
            .or_insert_with(|| Value::List(Vec::new()));
        let Some(Value::List(list)) = root.get("servers") else {
            return Err("Invalid server list; file kept".into());
        };
        if list.len() > MAX_SERVERS || list.iter().any(|v| !matches!(v, Value::Compound(_))) {
            return Err("Unsupported server list; file kept".into());
        }
        Ok(ServerDocument {
            original,
            root,
            gzip,
        })
    }
    /// Caller holds the instance modification reservation. A stale UI cannot overwrite Minecraft edits.
    pub fn apply(
        &self,
        document: &ServerDocument,
        change: Change,
    ) -> Result<ServerDocument, String> {
        let folder = self.folder()?;
        let path = safe_relative(&folder, "servers.dat")?;
        if read(&path, LIMIT)? != document.original {
            return Err("File changed outside the launcher. Refresh and try again.".into());
        }
        let mut root = document.root.clone();
        let Some(Value::List(list)) = root.get_mut("servers") else {
            return Err("Invalid server list".into());
        };
        let visible = |list: &[Value], index: usize| {
            list.get(index).is_some_and(|v| matches!(v, Value::Compound(fields) if !matches!(fields.get("hidden"), Some(Value::Byte(v)) if *v != 0)))
        };
        match change {
            Change::Add { name, address } => {
                validate(&name, &address)?;
                if list.len() >= MAX_SERVERS {
                    return Err("Server list limit reached".into());
                }
                list.push(Value::Compound(HashMap::from([
                    ("name".into(), Value::String(name.trim().into())),
                    ("ip".into(), Value::String(address.trim().into())),
                ])));
            }
            Change::Edit {
                index,
                name,
                address,
            } => {
                validate(&name, &address)?;
                if !visible(list, index) {
                    return Err("Server selection changed. Refresh the list.".into());
                }
                let Value::Compound(fields) = &mut list[index] else {
                    unreachable!()
                };
                if fields.get("ip") != Some(&Value::String(address.trim().into())) {
                    fields.remove("icon");
                    fields.remove("acceptedCodeOfConduct");
                }
                fields.insert("name".into(), Value::String(name.trim().into()));
                fields.insert("ip".into(), Value::String(address.trim().into()));
            }
            Change::Remove(index) => {
                if !visible(list, index) {
                    return Err("Server selection changed. Refresh the list.".into());
                }
                list.remove(index);
            }
            Change::RemoveMany(indices) => {
                if indices.is_empty() || indices.len() > MAX_SERVERS {
                    return Err("Invalid server selection".into());
                }
                let indices: std::collections::BTreeSet<_> = indices.into_iter().collect();
                if indices.iter().any(|index| !visible(list, *index)) {
                    return Err("Server selection changed. Refresh the list.".into());
                }
                for index in indices.into_iter().rev() {
                    list.remove(index);
                }
            }
            Change::Move { index, target } => {
                if !visible(list, index) || !visible(list, target) {
                    return Err("Server selection changed. Refresh the list.".into());
                }
                list.swap(index, target);
            }
        }
        let output = fastnbt::to_bytes(&root).map_err(|e| e.to_string())?;
        if output.len() as u64 > LIMIT {
            return Err("servers.dat exceeds 4 MiB".into());
        }
        let output = if document.gzip {
            let mut encoder =
                flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
            encoder.write_all(&output).map_err(|e| e.to_string())?;
            encoder.finish().map_err(|e| e.to_string())?
        } else {
            output
        };
        if let Some(original) = &document.original {
            let backup = safe_relative(&folder, "servers.dat_old")?;
            let old_backup = read(&backup, LIMIT)?;
            replace(&backup, original, old_backup.as_deref(), LIMIT)?;
        }
        replace(&path, &output, document.original.as_deref(), LIMIT)?;
        self.load()
    }
}
pub fn validate(name: &str, address: &str) -> Result<(), String> {
    if name.trim().is_empty() || name.chars().count() > 128 || name.chars().any(char::is_control) {
        return Err("Enter a server name of up to 128 characters".into());
    }
    crate::instance_options::server_address(address.trim())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fixture(root: &std::path::Path) -> ServerStore {
        let instances = InstanceStore::new(crate::LauncherPaths::new(root));
        instances
            .create(&crate::Instance::new("test".into(), "26.3".into()))
            .unwrap();
        ServerStore::new(instances, "test".into())
    }
    fn original(store: &ServerStore) -> Vec<u8> {
        let root: HashMap<String, Value> = HashMap::from([
            ("customRoot".into(), Value::Long(42)),
            (
                "servers".into(),
                Value::List(vec![
                    fastnbt::nbt!({"name":"First", "ip":"localhost:25565", "icon":"cached", "acceptTextures":1_i8,"acceptedCodeOfConduct":123,"custom":"keep"}),
                    fastnbt::nbt!({"name":"Recent", "ip":"hidden.invalid", "hidden":1_i8}),
                    fastnbt::nbt!({"name":"Second", "ip":"other.invalid"}),
                ]),
            ),
        ]);
        let bytes = fastnbt::to_bytes(&root).unwrap();
        std::fs::write(store.folder().unwrap().join("servers.dat"), &bytes).unwrap();
        bytes
    }
    #[cfg(feature = "network")]
    #[test]
    fn global_server_merge_preserves_hidden_history_unknown_fields_and_conflicting_local_edits() {
        use crate::global::SharedServer;
        let root = tempfile::tempdir().unwrap();
        let store = fixture(root.path());
        original(&store);
        let doc = store.load().unwrap();
        let before = SharedServer {
            name: "First".into(),
            address: "localhost:25565".into(),
        };
        let next = SharedServer {
            name: "Friends".into(),
            address: before.address.clone(),
        };
        let bytes = doc
            .merge_global(
                std::slice::from_ref(&before),
                std::slice::from_ref(&next),
                None,
            )
            .unwrap();
        let merged: HashMap<String, Value> = fastnbt::from_bytes(&bytes).unwrap();
        assert_eq!(merged["customRoot"], Value::Long(42));
        let Value::List(list) = &merged["servers"] else {
            panic!()
        };
        let Value::Compound(first) = &list[0] else {
            panic!()
        };
        assert_eq!(first["name"], Value::String("Friends".into()));
        assert_eq!(first["custom"], Value::String("keep".into()));
        assert_eq!(first["icon"], Value::String("cached".into()));
        assert_eq!(list.len(), 3);
        let edited = store
            .apply(
                &doc,
                Change::Edit {
                    index: 0,
                    name: "My local edit".into(),
                    address: before.address.clone(),
                },
            )
            .unwrap();
        assert!(
            edited
                .merge_global(&[before], &[next], None)
                .unwrap_err()
                .contains("Local server changed")
        );
        assert_eq!(store.load().unwrap().entries()[0].name, "My local edit");
    }
    #[test]
    fn server_edits_preserve_unknown_fields_hidden_entries_and_backups() {
        let root = tempfile::tempdir().unwrap();
        let store = fixture(root.path());
        let bytes = original(&store);
        let doc = store.load().unwrap();
        assert_eq!(doc.entries().len(), 2);
        let doc = store
            .apply(
                &doc,
                Change::Edit {
                    index: 0,
                    name: "Renamed".into(),
                    address: "localhost:25565".into(),
                },
            )
            .unwrap();
        assert_eq!(
            std::fs::read(store.folder().unwrap().join("servers.dat_old")).unwrap(),
            bytes
        );
        let Value::Compound(fields) = &doc.list()[0] else {
            panic!()
        };
        assert_eq!(fields["icon"], Value::String("cached".into()));
        assert_eq!(fields["acceptTextures"], Value::Byte(1));
        assert_eq!(doc.root["customRoot"], Value::Long(42));
        let doc = store
            .apply(
                &doc,
                Change::Move {
                    index: 0,
                    target: 2,
                },
            )
            .unwrap();
        assert_eq!(doc.entries()[0].name, "Second");
        assert!(matches!(&doc.list()[1],Value::Compound(f) if f["hidden"]==Value::Byte(1)));
        let doc = store
            .apply(
                &doc,
                Change::Edit {
                    index: 2,
                    name: "Renamed".into(),
                    address: "[::1]:25566".into(),
                },
            )
            .unwrap();
        let Value::Compound(fields) = &doc.list()[2] else {
            panic!()
        };
        assert!(!fields.contains_key("icon") && !fields.contains_key("acceptedCodeOfConduct"));
        assert_eq!(fields["custom"], Value::String("keep".into()));
        let doc = store
            .apply(
                &doc,
                Change::Add {
                    name: "Third".into(),
                    address: "example.invalid".into(),
                },
            )
            .unwrap();
        assert_eq!(doc.entries().len(), 3);
        let doc = store.apply(&doc, Change::Remove(0)).unwrap();
        assert_eq!(doc.entries().len(), 2);
        assert!(
            store.apply(&doc, Change::Remove(0)).is_err(),
            "must not remove hidden history entries"
        );
    }
    #[test]
    fn bulk_remove_preserves_hidden_entries_and_preflights_the_snapshot() {
        let root = tempfile::tempdir().unwrap();
        let store = fixture(root.path());
        let bytes = original(&store);
        let doc = store.load().unwrap();
        for indices in [vec![], vec![0, 1], vec![0, 99]] {
            assert!(store.apply(&doc, Change::RemoveMany(indices)).is_err());
            assert_eq!(
                std::fs::read(store.folder().unwrap().join("servers.dat")).unwrap(),
                bytes
            );
        }
        let after = store
            .apply(&doc, Change::RemoveMany(vec![2, 0, 2]))
            .unwrap();
        assert!(after.entries().is_empty());
        assert_eq!(after.list().len(), 1);
        assert_eq!(after.list()[0], doc.list()[1]);
        assert_eq!(after.root["customRoot"], Value::Long(42));
        assert_eq!(
            std::fs::read(store.folder().unwrap().join("servers.dat_old")).unwrap(),
            bytes
        );
        assert!(store.apply(&doc, Change::RemoveMany(vec![0])).is_err());
    }
    #[test]
    fn concurrent_or_invalid_server_files_are_not_overwritten() {
        let root = tempfile::tempdir().unwrap();
        let store = fixture(root.path());
        original(&store);
        let doc = store.load().unwrap();
        let path = store.folder().unwrap().join("servers.dat");
        std::fs::write(&path, b"external change").unwrap();
        assert!(store.apply(&doc, Change::Remove(0)).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), b"external change");
        assert!(!path.with_file_name("servers.dat_old").exists());
        assert!(store.load().is_err());
        for (name, address) in [
            ("", "example.invalid"),
            ("Name", "https://example.invalid"),
            ("Name", "host:0"),
        ] {
            assert!(validate(name, address).is_err());
        }
    }
    #[test]
    fn missing_and_gzip_lists_roundtrip_without_changing_the_format() {
        let root = tempfile::tempdir().unwrap();
        let store = fixture(root.path());
        let empty = store.load().unwrap();
        assert!(empty.entries().is_empty());
        let doc = store
            .apply(
                &empty,
                Change::Add {
                    name: "Name".into(),
                    address: "localhost".into(),
                },
            )
            .unwrap();
        let bytes = doc.original.unwrap();
        let path = store.folder().unwrap().join("servers.dat");
        let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        encoder.write_all(&bytes).unwrap();
        std::fs::write(&path, encoder.finish().unwrap()).unwrap();
        let doc = store.load().unwrap();
        assert!(doc.gzip);
        store
            .apply(
                &doc,
                Change::Edit {
                    index: 0,
                    name: "Edited".into(),
                    address: "localhost".into(),
                },
            )
            .unwrap();
        assert!(std::fs::read(path).unwrap().starts_with(&[0x1f, 0x8b]));
        assert_eq!(store.load().unwrap().entries()[0].name, "Edited");
    }
    /// The pack's default server is added first; other new servers go last and a
    /// default that is already listed keeps the player's order.
    #[cfg(feature = "network")]
    #[test]
    fn a_new_default_server_goes_first_and_existing_ones_keep_their_place() {
        use crate::global::SharedServer;
        let root = tempfile::tempdir().unwrap();
        let store = fixture(root.path());
        original(&store);
        let doc = store.load().unwrap();
        let server = |name: &str, address: &str| SharedServer {
            name: name.into(),
            address: address.into(),
        };
        let next = [
            server("Extra", "extra.example.test"),
            server("Friends", "play.example.test"),
        ];
        let names = |bytes: &[u8]| -> Vec<String> {
            let merged: HashMap<String, Value> = fastnbt::from_bytes(bytes).unwrap();
            let Value::List(list) = &merged["servers"] else {
                panic!()
            };
            list.iter()
                .map(|value| match value {
                    Value::Compound(fields) => match &fields["name"] {
                        Value::String(name) => name.clone(),
                        _ => panic!(),
                    },
                    _ => panic!(),
                })
                .collect()
        };
        let bytes = doc
            .merge_global(&[], &next, Some("PLAY.example.test"))
            .unwrap();
        assert_eq!(
            names(&bytes),
            ["Friends", "First", "Recent", "Second", "Extra"]
        );
        let existing = doc
            .merge_global(
                &[],
                &[server("First", "localhost:25565")],
                Some("localhost:25565"),
            )
            .unwrap();
        assert_eq!(names(&existing), ["First", "Recent", "Second"]);
    }
}
