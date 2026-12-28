//! The way back, all of it or a part, and taking it back.
use super::{compare::files_changed, *};
use crate::mods::{Incoming, Leaving};

const UNDO: &str = "undo.json";
const UNDO_FILES: &str = "undo-files.zip";
const UNDO_PACK: &str = "undo-pack.json";

/// What returns to how it was.
#[derive(Clone, Debug)]
pub enum Choice {
    Everything,
    Mods(Vec<ModDifference>),
    Settings,
    Files,
}
/// What returned, and the change of the mods list that can be undone.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Restored {
    pub mods: usize,
    pub files: usize,
    pub settings: bool,
    pub change: Option<u32>,
}
#[derive(Serialize, Deserialize)]
struct Undo {
    schema: u32,
    change: Option<u32>,
    /// The instance before, when its settings changed.
    instance: Option<Instance>,
    /// The modpack went back to its previous version.
    #[serde(default)]
    pack: bool,
    /// Settings files that were not there.
    absent: Vec<String>,
}

/// The mods that came with the new version of the modpack. Disabled, the next update would
/// leave them that way: they are set aside with what was replaced.
fn came_with_pack(place: &Place, good: &Session) -> BTreeSet<String> {
    let files = |path: Option<PathBuf>| -> BTreeSet<String> {
        let bytes = path.and_then(|path| crate::instance_files::read(&path, LIMIT).ok()?);
        let list = bytes.and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok());
        let files = list.as_ref().and_then(|list| list["files"].as_object());
        files.map_or_else(BTreeSet::new, |files| files.keys().cloned().collect())
    };
    let old = files(good.pack.as_ref().and_then(|list| place.available(list)));
    let new = files(Some(place.instance.join(INVENTORY)));
    let mods = new
        .difference(&old)
        .filter_map(|path| path.strip_prefix("mods/"));
    mods.map(str::to_owned).collect()
}

/// Leaves `choice` as in the last session that ended well. Mods that came later are
/// disabled, or set aside if a new version of the modpack brought them; none is deleted. All or nothing, and [`undo`] takes it back. The caller keeps
/// the instance reserved.
pub fn restore(store: &InstanceStore, name: &str, choice: &Choice) -> Result<Restored, String> {
    let place = Place::new(store, name)?;
    let good = place
        .read(GOOD)
        .ok_or("No hay una partida anterior a la que volver")?;
    let document = store.load(name).map_err(|e| e.to_string())?;
    let everything = matches!(choice, Choice::Everything);
    let found = if everything {
        compare(store, name)?.unwrap_or_default()
    } else {
        Comparison::default()
    };
    if found.moved.is_some() {
        return Err("La instancia cambió de Minecraft o de loader; no se puede volver".into());
    }
    let chosen: &[ModDifference] = match choice {
        Choice::Mods(chosen) => chosen,
        _ => &found.mods,
    };
    let returning: Vec<_> = chosen.iter().filter(|item| item.can_return()).collect();
    let mut restored = Restored::default();
    let pack = found.pack.as_ref().is_some_and(|pack| pack.can_return);
    let brought = if pack {
        came_with_pack(&place, &good)
    } else {
        BTreeSet::new()
    };
    if !returning.is_empty() {
        let mods = ModStore::new(store.clone(), name.to_owned());
        let folder = place.mods()?;
        let mut leaving = Leaving::default();
        let mut sources = vec![];
        for item in &returning {
            if let Some(old) = &item.old {
                sources.push(place.available(old).ok_or("El archivo ya no existe")?);
            }
            if let Some(file) = &item.file {
                let kept = folder.join(format!("{file}.disabled")).exists();
                if item.old.is_none() && !kept && !brought.contains(file) {
                    leaving.disabled.push(file.clone());
                } else {
                    leaving.replaced.push(file.clone());
                }
            }
        }
        mods.apply_change(Incoming {
            sources: &sources,
            revision: document.revision(),
            existing: &[],
            snapshot: None,
            leaving: &leaving,
            needs: true,
            brought: &[],
            // Together they already loaded; a part has to fit with what stays.
            known: everything && returning.len() == chosen.len(),
        })?;
        restored.mods = returning.len();
        restored.change = mods.last_change()?.map(|change| change.id);
    }

    let files = if everything || matches!(choice, Choice::Files) {
        files_changed(&place, &good)?
    } else {
        BTreeMap::new()
    };
    let settings = matches!(choice, Choice::Settings) || !found.settings.is_empty() || pack;
    let mut before = BTreeMap::new();
    let mut absent = vec![];
    for path in files.keys() {
        let now = safe_relative(&place.instance, path)
            .and_then(|target| crate::instance_files::read(&target, FILES_LIMIT as u64));
        match now {
            Ok(Some(bytes)) => drop(before.insert(path.clone(), bytes)),
            Ok(None) => absent.push(path.clone()),
            Err(error) => return Err(undone(store, name, &restored, error)),
        }
    }
    let written = (|| {
        place.replace(UNDO_FILES, &zip_files(&before)?)?;
        if pack {
            let now = fs::read(place.instance.join(INVENTORY));
            place.replace(UNDO_PACK, &now.map_err(|e| e.to_string())?)?;
        }
        place.write(
            UNDO,
            &Undo {
                schema: SCHEMA,
                change: restored.change,
                instance: settings.then(|| document.instance.clone()),
                pack,
                absent,
            },
        )
    })();
    if let Err(error) = written {
        return Err(undone(store, name, &restored, error));
    }
    let done = (|| {
        for (path, bytes) in &files {
            write_file(&place.instance, path, bytes)?;
        }
        if pack {
            let list = good.pack.as_ref().and_then(|list| place.available(list));
            let bytes = fs::read(list.ok_or("El archivo ya no existe")?);
            write_file(
                &place.instance,
                INVENTORY,
                &bytes.map_err(|e| e.to_string())?,
            )?;
        }
        if settings {
            store
                .return_to(name, &good.instance, pack)
                .map_err(|e| e.to_string())?;
        }
        Ok::<_, String>(())
    })();
    if let Err(error) = done {
        return Err(match undo(store, name) {
            Ok(()) => error,
            Err(rollback) => format!("No se pudo revertir el cambio: {rollback}"),
        });
    }
    restored.files = files.len();
    restored.settings = settings;
    Ok(restored)
}
/// Takes the mods back after a failure that came later.
fn undone(store: &InstanceStore, name: &str, restored: &Restored, error: String) -> String {
    let mods = ModStore::new(store.clone(), name.to_owned());
    match restored.change.map(|id| mods.undo_change(id)) {
        Some(Err(rollback)) => format!("No se pudo revertir el cambio: {rollback}"),
        _ => error,
    }
}
fn write_file(instance: &Path, path: &str, bytes: &[u8]) -> Result<(), String> {
    let target = safe_relative(instance, path)?;
    let parent = target.parent().ok_or("Missing file directory")?;
    fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    let mut file = tempfile::NamedTempFile::new_in(parent).map_err(|e| e.to_string())?;
    file.write_all(bytes).map_err(|e| e.to_string())?;
    file.persist(target).map_err(|e| e.to_string())?;
    Ok(())
}

/// Takes back the last [`restore`]. The mods list may have undone its part already.
pub fn undo(store: &InstanceStore, name: &str) -> Result<(), String> {
    let place = Place::new(store, name)?;
    let bytes = crate::instance_files::read(&place.file(UNDO)?, LIMIT)?;
    let record: Undo = bytes
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .filter(|record: &Undo| record.schema == SCHEMA)
        .ok_or("No se puede leer el cambio anterior de los mods")?;
    let mods = ModStore::new(store.clone(), name.to_owned());
    if let Some(id) = record.change
        && mods.last_change()?.is_some_and(|change| change.id == id)
    {
        mods.undo_change(id)?;
    }
    for (path, bytes) in read_zip(&place.file(UNDO_FILES)?)? {
        write_file(&place.instance, &path, &bytes)?;
    }
    for path in &record.absent {
        let _ = fs::remove_file(safe_relative(&place.instance, path)?);
    }
    if let Some(before) = &record.instance {
        store
            .return_to(name, before, record.pack)
            .map_err(|e| e.to_string())?;
    }
    if record.pack
        && let Ok(bytes) = fs::read(place.file(UNDO_PACK)?)
    {
        write_file(&place.instance, INVENTORY, &bytes)?;
    }
    place.forget(UNDO);
    place.forget(UNDO_FILES);
    place.forget(UNDO_PACK);
    Ok(())
}
