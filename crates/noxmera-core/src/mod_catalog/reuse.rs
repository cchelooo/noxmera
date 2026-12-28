//! Reuse exact catalog files, never names or guessed version compatibility.
use super::{DownloadControl, DownloadFile};
use crate::{InstanceStore, content::ContentKind, storage::safe_relative};
use sha1::{Digest, Sha1};
use std::{
    collections::{HashMap, HashSet},
    fs::File,
    io::Read,
    path::{Path, PathBuf},
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

type Key = (String, u64);
pub(super) struct LocalFiles {
    store: InstanceStore,
    kind: ContentKind,
    wanted: HashSet<Key>,
    found: Option<HashMap<Key, PathBuf>>,
}
impl LocalFiles {
    pub fn new(store: InstanceStore, kind: ContentKind, files: &[DownloadFile]) -> Self {
        Self {
            store,
            kind,
            wanted: files.iter().map(key).collect(),
            found: None,
        }
    }
    fn cache_path(&self, file: &DownloadFile) -> Result<PathBuf, String> {
        let hash = file.sha1.to_ascii_lowercase();
        if hash.len() != 40 || !hash.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return Err("SHA-1 de contenido inválido".into());
        }
        safe_relative(
            self.store.paths().root(),
            &format!("cache/content/{}/{hash}", &hash[..2]),
        )
    }
    pub async fn copy(
        &mut self,
        file: &DownloadFile,
        target: &Path,
        control: &DownloadControl,
    ) -> Result<bool, String> {
        self.copy_with_sha512(file, target, control, None).await
    }
    pub async fn copy_with_sha512(
        &mut self,
        file: &DownloadFile,
        target: &Path,
        control: &DownloadControl,
        sha512: Option<&str>,
    ) -> Result<bool, String> {
        control.check()?;
        if let Ok(source) = self.cache_path(file) {
            if copy_verified_with_sha512(&source, target, file, control, sha512).await? {
                crate::cache::touch(&source);
                return Ok(true);
            }
            // Damaged: `remember` leaves alone what is there.
            let _ = tokio::fs::remove_file(&source).await;
        }
        if self.found.is_none() {
            let store = self.store.clone();
            let wanted = self.wanted.clone();
            let kind = self.kind;
            let cancellation = control.clone();
            self.found = Some(
                tokio::task::spawn_blocking(move || {
                    find_local(&store, kind, wanted, &cancellation)
                })
                .await
                .map_err(|_| "Búsqueda de archivos locales interrumpida")??,
            );
        }
        if let Some(source) = self.found.as_ref().and_then(|found| found.get(&key(file)))
            && copy_verified_with_sha512(source, target, file, control, sha512).await?
        {
            return Ok(true);
        }
        Ok(false)
    }
    /// Best-effort cache: publication into an instance never depends on its writability.
    pub async fn remember(
        &self,
        file: &DownloadFile,
        source: &Path,
        control: &DownloadControl,
    ) -> Result<(), String> {
        control.check()?;
        let _ = async {
            let path = self.cache_path(file)?;
            // It came from there, or an earlier step of the same change saved it.
            let saved = tokio::fs::symlink_metadata(&path).await;
            if saved.is_ok_and(|saved| saved.is_file() && saved.len() == file.size) {
                crate::cache::touch(&path);
                return Ok(());
            }
            let parent = path.parent().ok_or("Ruta inválida")?;
            tokio::fs::create_dir_all(parent)
                .await
                .map_err(|e| e.to_string())?;
            let temporary = tempfile::NamedTempFile::new_in(parent).map_err(|e| e.to_string())?;
            if !copy_verified(source, temporary.path(), file, control).await? {
                return Ok(());
            }
            control.check()?;
            temporary.persist(path).map_err(|e| e.to_string())?;
            crate::cache::prune_later(self.store.paths());
            Ok::<_, String>(())
        }
        .await;
        control.check()
    }
}
fn key(file: &DownloadFile) -> Key {
    (file.sha1.to_ascii_lowercase(), file.size)
}

fn find_local(
    store: &InstanceStore,
    kind: ContentKind,
    wanted: HashSet<Key>,
    control: &DownloadControl,
) -> Result<HashMap<Key, PathBuf>, String> {
    scan_local(store, kind, wanted, control, hash_file)
}
fn scan_local(
    store: &InstanceStore,
    kind: ContentKind,
    mut wanted: HashSet<Key>,
    control: &DownloadControl,
    mut hash: impl FnMut(&Path, u64, &DownloadControl) -> Result<Option<String>, String>,
) -> Result<HashMap<Key, PathBuf>, String> {
    let mut found = HashMap::new();
    let mut sizes = HashMap::new();
    for (_, size) in &wanted {
        *sizes.entry(*size).or_insert(0usize) += 1;
    }
    if wanted.is_empty() {
        return Ok(found);
    }
    let mut checked = 0u64;
    let mut entries = 0usize;
    // Bounds are for the optional search only: exceeding one falls back to CDN.
    for name in store.names().unwrap_or_default() {
        control.check()?;
        let Ok(instance) = store.directory(&name) else {
            continue;
        };
        let Ok(folder) = safe_relative(&instance, kind.folder()) else {
            continue;
        };
        let Ok(files) = std::fs::read_dir(&folder) else {
            continue;
        };
        for entry in files.flatten() {
            control.check()?;
            entries += 1;
            if entries > 20_000 || checked >= 1024 * 1024 * 1024 {
                return Ok(found);
            }
            let Ok(name) = entry.file_name().into_string() else {
                continue;
            };
            if !kind.accepts(&name)
                || !entry
                    .file_type()
                    .is_ok_and(|t| t.is_file() && !t.is_symlink())
            {
                continue;
            }
            let Ok(metadata) = entry.metadata() else {
                continue;
            };
            let size = metadata.len();
            if !sizes.contains_key(&size)
                || size > 512 * 1024 * 1024
                || checked.saturating_add(size) > 1024 * 1024 * 1024
            {
                continue;
            }
            let Ok(path) = safe_relative(&folder, &name) else {
                continue;
            };
            checked += size;
            if let Some(hash) = hash(&path, size, control)? {
                let key = (hash, size);
                if wanted.remove(&key) {
                    found.entry(key).or_insert(path);
                    let remaining = sizes.get_mut(&size).unwrap();
                    *remaining -= 1;
                    if *remaining == 0 {
                        sizes.remove(&size);
                    }
                }
            }
            if wanted.is_empty() {
                return Ok(found);
            }
        }
    }
    Ok(found)
}
pub(super) fn hash_file(
    path: &Path,
    expected_size: u64,
    control: &DownloadControl,
) -> Result<Option<String>, String> {
    let Ok(mut file) = File::open(path) else {
        return Ok(None);
    };
    let mut hash = Sha1::new();
    let mut size = 0;
    let mut buffer = [0; 64 * 1024];
    loop {
        control.check()?;
        let Ok(count) = file.read(&mut buffer) else {
            return Ok(None);
        };
        if count == 0 {
            break;
        }
        size += count as u64;
        if size > expected_size {
            return Ok(None);
        }
        hash.update(&buffer[..count]);
    }
    Ok((size == expected_size).then(|| hex::encode(hash.finalize())))
}

pub(super) async fn copy_verified(
    source: &Path,
    target: &Path,
    expected: &DownloadFile,
    control: &DownloadControl,
) -> Result<bool, String> {
    copy_verified_with_sha512(source, target, expected, control, None).await
}
async fn copy_verified_with_sha512(
    source: &Path,
    target: &Path,
    expected: &DownloadFile,
    control: &DownloadControl,
    sha512: Option<&str>,
) -> Result<bool, String> {
    control.check()?;
    let Ok(metadata) = tokio::fs::symlink_metadata(source).await else {
        return Ok(false);
    };
    if !metadata.is_file()
        || metadata.file_type().is_symlink()
        || metadata.len() > 512 * 1024 * 1024
        || (sha512.is_none() && metadata.len() != expected.size)
    {
        return Ok(false);
    }
    let Ok(mut input) = tokio::fs::File::open(source).await else {
        return Ok(false);
    };
    let mut output = tokio::fs::File::create(target)
        .await
        .map_err(|e| e.to_string())?;
    let mut hash = super::transfer_hash::TransferHash::new(sha512);
    let mut size = 0;
    let mut buffer = vec![0; 64 * 1024];
    loop {
        control.check()?;
        let Ok(count) = control.run(input.read(&mut buffer)).await? else {
            return Ok(false);
        };
        if count == 0 {
            break;
        }
        size += count as u64;
        if (sha512.is_none() && size > expected.size) || size > 512 * 1024 * 1024 {
            return Ok(false);
        }
        hash.update(&buffer[..count]);
        output
            .write_all(&buffer[..count])
            .await
            .map_err(|e| e.to_string())?;
    }
    control.check()?;
    if (sha512.is_none() && size != expected.size) || !hash.verify(&expected.sha1)? {
        return Ok(false);
    }
    output.flush().await.map_err(|e| e.to_string())?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use sha2::Sha512;

    #[test]
    fn resolved_sizes_stop_rehashing_copies_without_skipping_another_hash_of_the_same_size() {
        let root = tempfile::tempdir().unwrap();
        let store = InstanceStore::new(crate::LauncherPaths::new(root.path()));
        for index in 0..24 {
            let name = format!("Instance {index:02}");
            store
                .create(&crate::Instance::new(name.clone(), "1.21.1".into()))
                .unwrap();
            let folder = crate::mods::ModStore::new(store.clone(), name)
                .folder(false)
                .unwrap();
            std::fs::write(folder.join("first.jar"), b"content1").unwrap();
            std::fs::write(folder.join("second.jar"), b"content2").unwrap();
        }
        let first = (hex::encode(Sha1::digest(b"content1")), 8);
        let second = (hex::encode(Sha1::digest(b"content2")), 8);
        let missing = (hex::encode(Sha1::digest(b"none")), 4);
        let wanted = HashSet::from([first.clone(), second.clone(), missing.clone()]);
        let mut read_bytes = 0;
        let found = scan_local(
            &store,
            ContentKind::Mod,
            wanted,
            &DownloadControl::default(),
            |path, size, control| {
                read_bytes += size;
                hash_file(path, size, control)
            },
        )
        .unwrap();
        assert!(found.contains_key(&first));
        assert!(found.contains_key(&second));
        assert!(!found.contains_key(&missing));
        assert_eq!(
            read_bytes, 16,
            "Read each requested hash once despite 24 installed copies and one unresolved size"
        );
    }

    #[tokio::test]
    async fn what_is_cached_is_not_written_again_and_a_damaged_file_is_replaced() {
        let root = tempfile::tempdir().unwrap();
        let store = InstanceStore::new(crate::LauncherPaths::new(root.path()));
        let file = DownloadFile {
            name: "mod.jar".into(),
            url: String::new(),
            size: 8,
            sha1: hex::encode(Sha1::digest(b"content1")),
        };
        let mut local = LocalFiles::new(store, ContentKind::Mod, std::slice::from_ref(&file));
        let control = DownloadControl::default();
        let cached = local.cache_path(&file).unwrap();
        let source = root.path().join("source.jar");
        std::fs::write(&source, b"content1").unwrap();
        // Other bytes of the same size tell whether it is written.
        std::fs::create_dir_all(cached.parent().unwrap()).unwrap();
        std::fs::write(&cached, b"content2").unwrap();
        local.remember(&file, &source, &control).await.unwrap();
        assert_eq!(std::fs::read(&cached).unwrap(), b"content2");

        let target = root.path().join("staged.jar");
        assert!(!local.copy(&file, &target, &control).await.unwrap());
        assert!(!cached.exists());
        local.remember(&file, &source, &control).await.unwrap();
        assert_eq!(std::fs::read(&cached).unwrap(), b"content1");
        assert!(local.copy(&file, &target, &control).await.unwrap());
    }

    #[tokio::test]
    async fn local_pack_copy_checks_both_hashes_and_leaves_the_source_untouched() {
        let root = tempfile::tempdir().unwrap();
        let store = InstanceStore::new(crate::LauncherPaths::new(root.path()));
        let body = vec![41; 140_000];
        let file = DownloadFile {
            name: "renamed.jar".into(),
            url: String::new(),
            size: body.len() as u64 - 2,
            sha1: hex::encode(Sha1::digest(&body)),
        };
        let mut local = LocalFiles::new(store, ContentKind::Mod, std::slice::from_ref(&file));
        let source = local.cache_path(&file).unwrap();
        std::fs::create_dir_all(source.parent().unwrap()).unwrap();
        std::fs::write(&source, &body).unwrap();
        let target = root.path().join("staged.jar");
        let control = DownloadControl::default();
        let sha512 = hex::encode(Sha512::digest(&body));
        assert!(
            local
                .copy_with_sha512(&file, &target, &control, Some(&sha512))
                .await
                .unwrap()
        );
        assert_eq!(std::fs::read(&target).unwrap(), body);
        assert!(
            local
                .copy_with_sha512(&file, &target, &control, Some(&"0".repeat(128)))
                .await
                .unwrap_err()
                .contains("SHA-512")
        );
        assert_eq!(std::fs::read(&source).unwrap(), body);
        // A corrupt SHA-1 remains a cache miss, so the existing fallback can repair it.
        std::fs::write(&source, vec![42; body.len()]).unwrap();
        assert!(
            !local
                .copy_with_sha512(&file, &target, &control, Some(&sha512))
                .await
                .unwrap()
        );
    }
}
