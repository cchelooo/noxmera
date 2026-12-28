//! Read-only, bounded fingerprints for catalog highlighting. Never retains archive bytes.
use super::*;
use sha1::{Digest, Sha1};
use std::collections::HashMap;
use std::io::{Seek, SeekFrom};
use std::sync::{
    LazyLock, Mutex,
    atomic::{AtomicBool, Ordering},
};

// Large modpacks commonly exceed 1 GiB. This bounds work, not allocation:
// files are still streamed through one 32 KiB buffer and checked for cancellation.
const SCAN_LIMIT: u64 = 8 * 1024 * 1024 * 1024;

fn account_file(total: &mut u64, size: u64) -> Result<(), String> {
    if size > JAR_LIMIT {
        return Err("Un archivo instalado supera 512 MiB".into());
    }
    let next = total
        .checked_add(size)
        .filter(|&n| n <= SCAN_LIMIT)
        .ok_or("La identificación de archivos instalados supera 8 GiB")?;
    *total = next;
    Ok(())
}

/// Hashes of files already read, by path, size and date: choosing mods asks for them
/// every time, and an instance can hold hundreds of megabytes. Memory only.
type Hashed = (u64, std::time::SystemTime, String, Option<u32>);
static HASHED: LazyLock<Mutex<HashMap<PathBuf, Hashed>>> = LazyLock::new(Default::default);
const HASHED_LIMIT: usize = 20_000;

pub(crate) struct FileFingerprint {
    pub name: String,
    pub sha1: String,
    pub size: u64,
    pub curseforge: u32,
}
impl ModStore {
    pub(crate) fn catalog_fingerprints(
        &self,
        curseforge: bool,
        active_only: bool,
        skip: &[String],
        cancelled: &AtomicBool,
    ) -> Result<Vec<FileFingerprint>, String> {
        // Resolve under the existing path checks, then hash without holding a mutation lock.
        let folder = {
            let _lock = self.instances.lock_mutations().map_err(|e| e.to_string())?;
            self.directory()?
        };
        if !folder.exists() {
            return Ok(vec![]);
        }
        let mut result = Vec::new();
        let mut total = 0u64;
        for entry in fs::read_dir(folder).map_err(|e| e.to_string())? {
            check_cancel(cancelled)?;
            let entry = entry.map_err(|e| e.to_string())?;
            let name = entry.file_name().to_string_lossy().into_owned();
            if !self.kind.accepts(&name)
                || skip.contains(&name)
                || (active_only && !is_enabled(&name))
                || !entry.file_type().map_err(|e| e.to_string())?.is_file()
            {
                continue;
            }
            if result.len() >= 10_000 {
                return Err("La instancia supera 10.000 archivos".into());
            }
            let path = self.file(&entry.file_name().to_string_lossy())?;
            let mut file = File::open(&path).map_err(|e| e.to_string())?;
            let before = file.metadata().map_err(|e| e.to_string())?;
            let known = HASHED.lock().ok().and_then(|hashed| {
                let (size, modified, sha1, murmur) = hashed.get(&path)?.clone();
                (size == before.len()
                    && before.modified().is_ok_and(|now| now == modified)
                    && (!curseforge || murmur.is_some()))
                .then(|| FileFingerprint {
                    name: name.clone(),
                    sha1,
                    size,
                    curseforge: murmur.unwrap_or(0),
                })
            });
            if let Some(known) = known {
                result.push(known);
                continue;
            }
            account_file(&mut total, before.len())?;
            let mut sha1 = Sha1::new();
            let mut length = 0u64;
            let mut normalized = 0u32;
            let mut buffer = [0u8; 32 * 1024];
            loop {
                check_cancel(cancelled)?;
                let n = file.read(&mut buffer).map_err(|e| e.to_string())?;
                if n == 0 {
                    break;
                }
                length += n as u64;
                if length > before.len() {
                    return Err("Un archivo cambió durante la identificación".into());
                }
                sha1.update(&buffer[..n]);
                if curseforge {
                    normalized += buffer[..n].iter().filter(|&&b| !whitespace(b)).count() as u32;
                }
            }
            let fingerprint = if curseforge {
                file.seek(SeekFrom::Start(0)).map_err(|e| e.to_string())?;
                murmur(&mut file, normalized, cancelled)?
            } else {
                0
            };
            let after = file.metadata().map_err(|e| e.to_string())?;
            if length != before.len()
                || before.len() != after.len()
                || before.modified().ok() != after.modified().ok()
            {
                return Err("Un archivo cambió durante la identificación".into());
            }
            let sha1 = hex::encode(sha1.finalize());
            if let Ok(modified) = after.modified()
                && let Ok(mut hashed) = HASHED.lock()
            {
                if hashed.len() >= HASHED_LIMIT {
                    hashed.clear();
                }
                let murmur = curseforge.then_some(fingerprint);
                hashed.insert(path, (length, modified, sha1.clone(), murmur));
            }
            result.push(FileFingerprint {
                name,
                sha1,
                size: length,
                curseforge: fingerprint,
            });
        }
        Ok(result)
    }
}
fn check_cancel(cancelled: &AtomicBool) -> Result<(), String> {
    if cancelled.load(Ordering::Relaxed) {
        Err("Identificación cancelada".into())
    } else {
        Ok(())
    }
}
fn whitespace(b: u8) -> bool {
    matches!(b, 9 | 10 | 13 | 32)
}
/// CurseForge fingerprint of one file (shared instances identify mods with it).
#[cfg(feature = "network")]
pub(crate) fn curseforge_fingerprint(
    path: &std::path::Path,
    cancelled: &AtomicBool,
) -> Result<u32, String> {
    let mut file = File::open(path).map_err(|e| e.to_string())?;
    let mut buffer = [0u8; 32 * 1024];
    let mut normalized = 0u32;
    loop {
        check_cancel(cancelled)?;
        let n = file.read(&mut buffer).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        normalized += buffer[..n].iter().filter(|&&b| !whitespace(b)).count() as u32;
    }
    file.seek(SeekFrom::Start(0)).map_err(|e| e.to_string())?;
    murmur(&mut file, normalized, cancelled)
}
// CurseForge uses MurmurHash2, seed 1, after removing these four whitespace bytes.
fn murmur(input: &mut impl Read, length: u32, cancelled: &AtomicBool) -> Result<u32, String> {
    const M: u32 = 0x5bd1e995;
    let mut hash = 1 ^ length;
    let mut word = 0u32;
    let mut bytes = 0;
    let mut seen = 0u32;
    let mut buffer = [0u8; 32 * 1024];
    loop {
        check_cancel(cancelled)?;
        let n = input.read(&mut buffer).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        for &b in &buffer[..n] {
            if whitespace(b) {
                continue;
            }
            seen += 1;
            if seen > length {
                return Err("Un archivo cambió durante la identificación".into());
            }
            word |= (b as u32) << (8 * bytes);
            bytes += 1;
            if bytes == 4 {
                let mut k = word.wrapping_mul(M);
                k ^= k >> 24;
                hash = hash.wrapping_mul(M) ^ k.wrapping_mul(M);
                word = 0;
                bytes = 0;
            }
        }
    }
    if seen != length {
        return Err("Un archivo cambió durante la identificación".into());
    }
    if bytes > 0 {
        hash = (hash ^ word).wrapping_mul(M);
    }
    hash ^= hash >> 13;
    hash = hash.wrapping_mul(M);
    Ok(hash ^ (hash >> 15))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn large_modpack_fingerprint_budget_keeps_file_and_total_work_bounds() {
        let mut total = 0;
        for _ in 0..3 {
            account_file(&mut total, 400 * 1024 * 1024).unwrap();
        }
        assert!(
            total > 1024 * 1024 * 1024,
            "Large packs must remain identifiable"
        );
        let previous = total;
        assert!(account_file(&mut total, JAR_LIMIT + 1).is_err());
        assert_eq!(
            total, previous,
            "Rejected files must not consume scan budget"
        );
        total = SCAN_LIMIT - JAR_LIMIT;
        account_file(&mut total, JAR_LIMIT).unwrap();
        assert!(account_file(&mut total, 1).is_err());
        assert_eq!(total, SCAN_LIMIT);
        total = u64::MAX;
        assert!(account_file(&mut total, 1).is_err());
    }
    #[test]
    fn curseforge_fingerprint_ignores_only_the_specified_whitespace_and_is_cancellable() {
        let cancel = AtomicBool::new(false);
        for bytes in [b"hello".as_slice(), b"h e\tl\r\nlo".as_slice()] {
            assert_eq!(
                murmur(&mut std::io::Cursor::new(bytes), 5, &cancel).unwrap(),
                2_788_266_382
            );
        }
        assert!(murmur(&mut std::io::Cursor::new(b"hello"), 4, &cancel).is_err());
        cancel.store(true, Ordering::Relaxed);
        assert!(murmur(&mut std::io::Cursor::new(b"hello"), 5, &cancel).is_err());
    }
}
