//! What is different now.
use super::*;
use crate::{content::ContentKind, loaders::Loader, mod_catalog::modpack, mods::ModEntry};
use std::cmp::Ordering;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Kind {
    Updated,
    /// An older version than the one it had.
    Downgraded,
    Added,
    /// It came later, and the mod was already there in another file.
    Repeated,
    Enabled,
    Removed,
    Disabled,
}
/// A mod as it was, or as it is.
#[derive(Clone, Debug)]
pub struct Side {
    pub entry: ModEntry,
    path: PathBuf,
}
impl Side {
    fn new(path: PathBuf, file: &str) -> Option<Self> {
        let entry = mods::entry_at(&path, file, ContentKind::Mod).ok()?;
        Some(Self { entry, path })
    }
    pub fn icon(&self) -> Option<Vec<u8>> {
        mods::icon_at(&self.path, &self.entry).ok().flatten()
    }
}
#[derive(Clone, Debug)]
pub struct ModDifference {
    pub kind: Kind,
    pub(super) old: Option<Jar>,
    /// Its file now; for a disabled mod, the disabled one.
    pub(super) file: Option<String>,
    pub before: Option<Side>,
    pub after: Option<Side>,
}
impl ModDifference {
    /// The mod to show: the one that is there, or the one that left.
    pub fn side(&self) -> Option<&Side> {
        self.after.as_ref().or(self.before.as_ref())
    }
    /// Its file in the mods folder now.
    pub fn file(&self) -> Option<&str> {
        self.file.as_deref()
    }
    pub fn name(&self) -> &str {
        let file = self
            .file()
            .or(self.old.as_ref().map(|old| old.file.as_str()));
        let name = self.side().map(|side| side.entry.name.as_str());
        name.or(file).unwrap_or_default()
    }
    /// The mod IDs it had and has. Reads its files.
    pub fn ids(&self) -> Vec<String> {
        let sides = self.before.iter().chain(&self.after);
        sides
            .filter_map(|side| mods::jar_ids(&side.path).ok())
            .flatten()
            .collect()
    }
    /// The old JAR is still there, or it is not needed.
    pub fn can_return(&self) -> bool {
        self.old.is_none() || self.before.is_some()
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SettingDifference {
    LoaderVersion {
        before: String,
        after: String,
    },
    /// `None` is the one that the launcher chooses.
    Java {
        before: Option<String>,
        after: Option<String>,
    },
    /// Maximum memory in MB; `None` is the shared one.
    Memory {
        before: Option<u32>,
        after: Option<u32>,
    },
    JavaArguments,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PackDifference {
    pub before: String,
    pub after: String,
    /// The list of files it had was kept: without it, the modpack could not be updated.
    pub can_return: bool,
}
#[derive(Clone, Debug, Default)]
pub struct Comparison {
    /// When the good session ended (or started, if nobody saw it end), in seconds since
    /// 1970.
    pub when: u64,
    pub mods: Vec<ModDifference>,
    pub settings: Vec<SettingDifference>,
    /// The version its modpack had, and the one it has. It returns with everything.
    pub pack: Option<PackDifference>,
    /// Settings files that changed or are gone, by path from the instance.
    pub files: Vec<String>,
    /// Another Minecraft or another loader: what it was, and what it is. There is no way
    /// back from here.
    pub moved: Option<(String, String)>,
}
impl Comparison {
    pub fn is_empty(&self) -> bool {
        self.count() == 0 && self.moved.is_none()
    }
    /// Rows to show, without counting `moved`.
    pub fn count(&self) -> usize {
        self.mods.len() + self.settings.len() + self.files.len() + usize::from(self.pack.is_some())
    }
}

/// What changed since the last session that ended well; `None` when there is none.
/// Read-only.
pub fn compare(store: &InstanceStore, name: &str) -> Result<Option<Comparison>, String> {
    let place = Place::new(store, name)?;
    let Some(good) = place.read(GOOD) else {
        return Ok(None);
    };
    let now = store.load(name).map_err(|e| e.to_string())?.instance;
    Ok(Some(Comparison {
        when: if good.closed == 0 {
            good.started
        } else {
            good.closed
        },
        mods: mods_changed(&place, &good)?,
        settings: settings_changed(&good.instance, &now),
        pack: pack_changed(&place, &good, &now),
        files: files_changed(&place, &good)?.into_keys().collect(),
        moved: moved(&good.instance, &now),
    }))
}

fn moved(before: &Instance, now: &Instance) -> Option<(String, String)> {
    let told = |instance: &Instance| {
        let loader = Loader::ALL
            .into_iter()
            .find(|loader| loader.key().is_some() && loader.key() == instance.loader.as_deref())
            .map(Loader::label);
        [Some(instance.version.as_str()), loader]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join(" ")
    };
    let (before, now) = (told(before), told(now));
    (before != now).then_some((before, now))
}

fn pack_changed(place: &Place, good: &Session, now: &Instance) -> Option<PackDifference> {
    let before = &good.instance;
    if before.modpack_id != now.modpack_id || before.modpack_version == now.modpack_version {
        return None;
    }
    let name = |instance| modpack::version_name(instance).unwrap_or("—").to_owned();
    let list = good.pack.as_ref().and_then(|list| place.available(list));
    Some(PackDifference {
        before: name(before),
        after: name(now),
        can_return: list.is_some(),
    })
}

fn settings_changed(before: &Instance, now: &Instance) -> Vec<SettingDifference> {
    let mut found = vec![];
    if before.loader == now.loader
        && let (Some(old), Some(new)) = (&before.loader_version, &now.loader_version)
        && old != new
    {
        found.push(SettingDifference::LoaderVersion {
            before: old.clone(),
            after: new.clone(),
        });
    }
    if before.java_bin != now.java_bin {
        found.push(SettingDifference::Java {
            before: before.java_bin.clone(),
            after: now.java_bin.clone(),
        });
    }
    if before.max_memory != now.max_memory {
        found.push(SettingDifference::Memory {
            before: before.max_memory,
            after: now.max_memory,
        });
    }
    let arguments = |instance: &Instance| {
        let settings = &instance.launch_settings;
        (
            settings.override_java_arguments,
            settings.java_arguments.clone(),
        )
    };
    if arguments(before) != arguments(now) {
        found.push(SettingDifference::JavaArguments);
    }
    found
}

fn mods_changed(place: &Place, good: &Session) -> Result<Vec<ModDifference>, String> {
    let folder = place.mods()?;
    let (now, off) = mods_in(&folder);
    let same_content = |old: &Jar, path: &Path| {
        let kept = place.available(old);
        kept.is_some_and(|kept| mods::same_bytes(&kept, path).unwrap_or(false))
    };
    let same = |old: &Jar, path: &Path| {
        let Ok(metadata) = fs::metadata(path) else {
            return false;
        };
        // A copy of the same file has another date.
        old.is(&metadata) || metadata.len() == old.size && same_content(old, path)
    };
    let mut new: Vec<_> = now.iter().collect();
    let mut old: Vec<_> = good.mods.iter().collect();
    old.retain(|jar| {
        let mut names = new.iter();
        let same_name = names.position(|now| now.file == jar.file);
        let found = same_name
            .filter(|index| same(jar, &folder.join(&new[*index].file)))
            // It may have another name. Two mods can share size and date.
            .or_else(|| {
                new.iter().position(|now| {
                    now.size == jar.size && same_content(jar, &folder.join(&now.file))
                })
            });
        found.map(|index| new.remove(index)).is_none()
    });
    let mut differences = vec![];
    old.retain(|jar| {
        let disabled = format!("{}.disabled", jar.file);
        if !off.contains(&disabled) || !same(jar, &folder.join(&disabled)) {
            return true;
        }
        differences.push(ModDifference {
            kind: Kind::Disabled,
            before: place
                .available(jar)
                .and_then(|path| Side::new(path, &jar.file)),
            after: Side::new(folder.join(&disabled), &disabled),
            old: Some((*jar).clone()),
            file: Some(disabled),
        });
        false
    });
    let mut left: Vec<_> = old
        .into_iter()
        .map(|jar| {
            let path = place.available(jar);
            let ids = path.as_ref().and_then(|path| mods::jar_ids(path).ok());
            (jar, path, ids.unwrap_or_default())
        })
        .collect();
    for jar in new {
        let path = folder.join(&jar.file);
        let ids = mods::jar_ids(&path).unwrap_or_default();
        let after = Side::new(path, &jar.file);
        let replaced = left
            .iter()
            .position(|(old, _, old_ids)| {
                old.file == jar.file || old_ids.iter().any(|id| ids.contains(id))
            })
            .map(|index| left.remove(index));
        let Some((old, path, _)) = replaced else {
            let was_off = good.disabled.contains(&format!("{}.disabled", jar.file));
            differences.push(ModDifference {
                kind: if was_off { Kind::Enabled } else { Kind::Added },
                old: None,
                file: Some(jar.file.clone()),
                before: None,
                after,
            });
            continue;
        };
        let before = path.and_then(|path| Side::new(path, &old.file));
        let older = before.as_ref().zip(after.as_ref()).is_some_and(|(b, a)| {
            mods::review::compare_versions(&a.entry.version, &b.entry.version)
                == Some(Ordering::Less)
        });
        differences.push(ModDifference {
            kind: if older {
                Kind::Downgraded
            } else {
                Kind::Updated
            },
            old: Some(old.clone()),
            file: Some(jar.file.clone()),
            before,
            after,
        });
    }
    for (jar, path, _) in left {
        differences.push(ModDifference {
            kind: Kind::Removed,
            old: Some(jar.clone()),
            file: None,
            before: path.and_then(|path| Side::new(path, &jar.file)),
            after: None,
        });
    }
    let later = |item: &ModDifference| matches!(item.kind, Kind::Added | Kind::Enabled);
    if differences.iter().any(later) {
        let all = mods::enabled_mod_ids(&folder);
        for item in differences.iter_mut().filter(|item| later(item)) {
            let mut own = all.iter();
            let own = own.find(|(file, _)| Some(file) == item.file.as_ref());
            let twice = own.is_some_and(|(own, ids)| {
                let mut others = all.iter().filter(|(file, _)| file != own);
                others.any(|(_, others)| others.iter().any(|id| ids.contains(id)))
            });
            if twice {
                item.kind = Kind::Repeated;
            }
        }
    }
    differences.sort_by_cached_key(|item| (item.kind, item.name().to_lowercase()));
    Ok(differences)
}

/// The settings files that are not as they were, with what they had.
pub(super) fn files_changed(
    place: &Place,
    good: &Session,
) -> Result<BTreeMap<String, Vec<u8>>, String> {
    if !good.files {
        return Ok(BTreeMap::new());
    }
    let mut files = read_zip(&place.file(GOOD_FILES)?)?;
    files.retain(|path, before| {
        let now = safe_relative(&place.instance, path)
            .and_then(|path| crate::instance_files::read(&path, FILE_LIMIT));
        !matches!(now, Ok(Some(now)) if same_settings(path, before, &now))
    });
    Ok(files)
}
/// Dates, comments and the order of a JSON file are not changes: Minecraft writes them
/// again each time.
fn same_settings(path: &str, before: &[u8], now: &[u8]) -> bool {
    let json = |bytes: &[u8]| serde_json::from_slice::<serde_json::Value>(bytes).ok();
    let plain = |bytes: &[u8]| crate::global::normalized_text(path, bytes);
    before == now
        || plain(before).is_some_and(|before| plain(now) == Some(before))
        || path.ends_with(".json") && json(before).is_some_and(|before| json(now) == Some(before))
}
