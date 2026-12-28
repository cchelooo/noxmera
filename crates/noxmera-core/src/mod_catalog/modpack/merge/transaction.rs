//! Applies a reviewed merge. The replaced files wait in a staging folder and a journal says how
//! far it got, so an interrupted merge is undone the next time.
use super::*;
use serde::{Deserialize, Serialize};
use std::io::Write;

pub(super) const JOURNAL: &str = ".noxmera-pack-merge.json";
#[derive(Serialize, Deserialize)]
struct Journal {
    schema: u32,
    target: String,
    staging: String,
    committed: bool,
    files: Vec<FileChange>,
}
#[derive(Serialize, Deserialize)]
struct FileChange {
    path: String,
    previous: bool,
    replace: bool,
}

fn write_journal(store: &InstanceStore, journal: &Journal) -> Result<(), String> {
    let path = store.paths().root().join(JOURNAL);
    if fs::symlink_metadata(&path).is_ok_and(|m| !m.is_file() || m.file_type().is_symlink()) {
        return Err("Diario de combinación no regular".into());
    }
    let mut temp = tempfile::NamedTempFile::new_in(store.paths().root()).map_err(err)?;
    serde_json::to_writer(&mut temp, journal).map_err(|e| e.to_string())?;
    temp.flush().map_err(err)?;
    temp.as_file().sync_all().map_err(err)?;
    temp.persist(path).map_err(|e| e.to_string())?;
    Ok(())
}
pub(super) fn apply(
    plan: &Plan,
    store: &InstanceStore,
    root: &Path,
    control: &DownloadControl,
) -> Result<(), String> {
    let changes = plan.changes.clone();
    if changes.len() > MAX_FILES {
        return Err("Demasiados cambios en la combinación".into());
    }
    let mut final_bytes = 0u64;
    for path in plan
        .existing
        .keys()
        .chain(changes.keys())
        .collect::<BTreeSet<_>>()
    {
        let source = match changes.get(path) {
            Some(Some(source)) => plan.source.join(source),
            Some(None) => continue,
            None => root.join(path),
        };
        final_bytes = final_bytes
            .checked_add(fs::metadata(source).map_err(err)?.len())
            .ok_or("Tamaño final inválido")?;
    }
    if final_bytes > MAX_BYTES {
        return Err("El resultado combinado supera 16 GiB".into());
    }
    let staging = tempfile::Builder::new()
        .prefix(".noxmera-pack-commit-")
        .tempdir_in(store.paths().instances())
        .map_err(err)?;
    let mut files = vec![];
    let mut total = 0u64;
    for (path, source) in &changes {
        control.check()?;
        let destination = safe_relative(root, path)?;
        if let Some(source) = source {
            let source = safe_relative(&plan.source, source)?;
            let dest = safe_relative(staging.path(), &format!("new/{path}"))?;
            fs::create_dir_all(dest.parent().unwrap()).map_err(err)?;
            total = total
                .checked_add(fs::metadata(&source).map_err(err)?.len())
                .ok_or("Tamaño inválido")?;
            if total > MAX_BYTES {
                return Err("La combinación supera 16 GiB".into());
            }
            copy_synced(&source, &dest, control)?;
            if hash(&dest, control)? != plan.imported[path] {
                return Err(
                    "El archivo del pack cambió durante la copia. Repite la revisión".into(),
                );
            }
        }
        if destination.exists() && !fs::symlink_metadata(&destination).map_err(err)?.is_file() {
            return Err(format!("El destino no es un archivo: {path}"));
        }
        files.push(FileChange {
            path: path.clone(),
            previous: destination.exists(),
            replace: source.is_some(),
        });
    }
    let config = staging.path().join("new/instance.json");
    fs::create_dir_all(config.parent().unwrap()).map_err(err)?;
    let bytes = serde_json::to_vec_pretty(&plan.instance).map_err(|e| e.to_string())?;
    if bytes.len() > 256 * 1024 {
        return Err("Configuración de instancia demasiado grande".into());
    }
    let mut file = fs::File::create(&config).map_err(err)?;
    file.write_all(&bytes).map_err(err)?;
    file.sync_all().map_err(err)?;
    files.push(FileChange {
        path: "instance.json".into(),
        previous: true,
        replace: true,
    });
    control.check()?;
    if store
        .load(&plan.target)
        .map_err(|e| e.to_string())?
        .revision()
        != plan.revision
        || plan.snapshot(root, control)? != plan.existing
    {
        return Err(
            "La instancia cambió mientras se preparaban los archivos. Repite la revisión".into(),
        );
    }
    let journal = Journal {
        schema: 1,
        target: plan.target.clone(),
        staging: staging.path().file_name().unwrap().to_string_lossy().into(),
        committed: false,
        files,
    };
    control.begin_commit()?;
    write_journal(store, &journal)?;
    let _durable = staging.keep();
    let result = (|| {
        let stage = store.paths().instances().join(&journal.staging);
        for change in &journal.files {
            let dest = safe_relative(root, &change.path)?;
            if change.previous {
                let backup = safe_relative(&stage, &format!("old/{}", change.path))?;
                fs::create_dir_all(backup.parent().unwrap()).map_err(err)?;
                fs::rename(&dest, &backup).map_err(err)?;
            }
            if change.replace {
                fs::create_dir_all(dest.parent().unwrap()).map_err(err)?;
                fs::rename(
                    safe_relative(&stage, &format!("new/{}", change.path))?,
                    dest,
                )
                .map_err(err)?;
            }
        }
        let committed = Journal {
            committed: true,
            ..journal
        };
        write_journal(store, &committed)
    })();
    // On error, restore the original files. If recovery fails, keep journal/backups for
    // the next launcher mutation/launch rather than deleting the only good copy.
    recover(store)?;
    result
}
fn copy_synced(source: &Path, dest: &Path, control: &DownloadControl) -> Result<(), String> {
    let mut input = fs::File::open(source).map_err(err)?;
    let mut output = fs::File::create(dest).map_err(err)?;
    let mut buffer = [0; 32 * 1024];
    loop {
        control.check()?;
        let n = input.read(&mut buffer).map_err(err)?;
        if n == 0 {
            break;
        }
        output.write_all(&buffer[..n]).map_err(err)?;
    }
    output.sync_all().map_err(err)
}

pub(super) fn recover(store: &InstanceStore) -> Result<(), String> {
    let path = store.paths().root().join(JOURNAL);
    let meta = match fs::symlink_metadata(&path) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(err(e)),
    };
    if !meta.is_file() || meta.file_type().is_symlink() || meta.len() > 8 * 1024 * 1024 {
        return Err("Diario de combinación inválido".into());
    }
    let mut bytes = vec![];
    fs::File::open(&path)
        .map_err(err)?
        .take(8 * 1024 * 1024 + 1)
        .read_to_end(&mut bytes)
        .map_err(err)?;
    let journal: Journal = serde_json::from_slice(&bytes)
        .map_err(|_| "No se puede recuperar el diario de combinación")?;
    if journal.schema != 1
        || !journal.staging.starts_with(".noxmera-pack-commit-")
        || journal.files.len() > MAX_FILES + 1
    {
        return Err("Diario de combinación incompatible".into());
    }
    crate::storage::validate_portable_name(&journal.staging)?;
    let root = store
        .directory(&journal.target)
        .map_err(|e| e.to_string())?;
    let stage = safe_relative(&store.paths().instances(), &journal.staging)?;
    if !stage.is_dir() {
        return Err(
            "Falta el respaldo de la combinación. Recupera los archivos antes de continuar".into(),
        );
    }
    // Validate every path before performing any recovery mutation.
    for change in &journal.files {
        if change.path != "instance.json"
            && change.path != update::INVENTORY
            && !is_jar(&change.path)
            && !shareable(&change.path)
        {
            return Err("Ruta ajena a la combinación en el diario".into());
        }
        safe_relative(&root, &change.path)?;
        safe_relative(&stage, &format!("new/{}", change.path))?;
        safe_relative(&stage, &format!("old/{}", change.path))?;
    }
    if !journal.committed {
        for change in journal.files.iter().rev() {
            let dest = safe_relative(&root, &change.path)?;
            let backup = safe_relative(&stage, &format!("old/{}", change.path))?;
            let new = safe_relative(&stage, &format!("new/{}", change.path))?;
            if backup.exists() {
                if dest.exists() {
                    fs::remove_file(&dest).map_err(err)?;
                }
                fs::create_dir_all(dest.parent().unwrap()).map_err(err)?;
                fs::rename(backup, dest).map_err(err)?;
            } else if !change.previous && change.replace && !new.exists() && dest.exists() {
                fs::remove_file(dest).map_err(err)?;
            }
        }
    }
    // Remove journal first. Leftover private staging after a cleanup failure is harmless;
    // a missing stage referenced by a live journal would prevent future mutations.
    fs::remove_file(path).map_err(err)?;
    if let Err(e) = fs::remove_dir_all(stage) {
        log::warn!("Could not remove completed pack staging: {e}");
    }
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn recovery_restores_every_interrupted_commit_and_is_idempotent() {
        for cut in 0..=4 {
            let temporary = tempfile::tempdir().unwrap();
            let store = InstanceStore::new(crate::LauncherPaths::new(temporary.path()));
            store
                .create(&Instance::new("Base".into(), "1.21.1".into()))
                .unwrap();
            let root = store.directory("Base").unwrap();
            fs::create_dir_all(root.join("config")).unwrap();
            fs::write(root.join("config/a.txt"), "old").unwrap();
            let stage = store.paths().instances().join(".noxmera-pack-commit-test");
            fs::create_dir_all(stage.join("new/config")).unwrap();
            fs::create_dir_all(stage.join("old/config")).unwrap();
            fs::write(stage.join("new/config/a.txt"), "new").unwrap();
            fs::write(stage.join("new/config/b.txt"), "added").unwrap();
            let journal = Journal {
                schema: 1,
                target: "Base".into(),
                staging: ".noxmera-pack-commit-test".into(),
                committed: false,
                files: vec![
                    FileChange {
                        path: "config/a.txt".into(),
                        previous: true,
                        replace: true,
                    },
                    FileChange {
                        path: "config/b.txt".into(),
                        previous: false,
                        replace: true,
                    },
                ],
            };
            write_journal(&store, &journal).unwrap();
            if cut >= 1 {
                fs::rename(root.join("config/a.txt"), stage.join("old/config/a.txt")).unwrap();
            }
            if cut >= 2 {
                fs::rename(stage.join("new/config/a.txt"), root.join("config/a.txt")).unwrap();
            }
            if cut >= 3 {
                fs::rename(stage.join("new/config/b.txt"), root.join("config/b.txt")).unwrap();
            }
            if cut == 4 {
                write_journal(
                    &store,
                    &Journal {
                        committed: true,
                        ..journal
                    },
                )
                .unwrap();
            }
            let lock = store.lock_mutations().unwrap();
            drop(lock);
            assert_eq!(
                fs::read_to_string(root.join("config/a.txt")).unwrap(),
                if cut == 4 { "new" } else { "old" }
            );
            assert_eq!(root.join("config/b.txt").exists(), cut == 4);
            recover(&store).unwrap();
            assert!(!stage.exists());
        }
    }
}
