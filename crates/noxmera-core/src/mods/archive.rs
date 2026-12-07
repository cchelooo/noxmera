//! Bounded classic/ZIP64 index validation. Global hashes/transfers the original file
//! without retaining a ZipArchive entry map or decompressing any game assets.
use super::{JAR_CENTRAL_LIMIT, JAR_ENTRIES_LIMIT, JAR_LIMIT};
use std::{
    fs::File,
    io::{BufReader, Read, Seek, SeekFrom},
    path::Path,
};

const INVALID: &str = "Índice JAR/ZIP inválido o truncado";
const LIMIT: &str = "El índice ZIP supera los límites de lectura";

fn u16_at(bytes: &[u8], offset: usize) -> u64 {
    u16::from_le_bytes(bytes[offset..offset + 2].try_into().unwrap()) as u64
}
fn u32_at(bytes: &[u8], offset: usize) -> u64 {
    u32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap()) as u64
}
fn u64_at(bytes: &[u8], offset: usize) -> u64 {
    u64::from_le_bytes(bytes[offset..offset + 8].try_into().unwrap())
}

pub(super) fn open(path: &Path) -> Result<(BufReader<File>, u64), String> {
    let mut file = BufReader::new(File::open(path).map_err(|e| e.to_string())?);
    let size = file.get_ref().metadata().map_err(|e| e.to_string())?.len();
    if size > JAR_LIMIT {
        return Err("JAR demasiado grande".into());
    }
    let tail_size = size.min(65_557);
    file.seek(SeekFrom::End(-(tail_size as i64)))
        .map_err(|e| e.to_string())?;
    let mut tail = vec![0; tail_size as usize];
    file.read_exact(&mut tail).map_err(|_| INVALID)?;
    let end = tail
        .windows(4)
        .rposition(|bytes| bytes == b"PK\x05\x06")
        .ok_or(INVALID)?;
    if end + 22 > tail.len() || end + 22 + u16_at(&tail, end + 20) as usize != tail.len() {
        return Err(INVALID.into());
    }
    if tail[end + 4..end + 8] != [0; 4] || u16_at(&tail, end + 8) != u16_at(&tail, end + 10) {
        return Err("ZIP dividido en volúmenes no compatible".into());
    }
    let classic_entries = u16_at(&tail, end + 10);
    let classic_central = u32_at(&tail, end + 12);
    let classic_offset = u32_at(&tail, end + 16);
    let mut entries = classic_entries;
    let mut central = classic_central;
    let mut offset = classic_offset;
    let mut directory_end = size - tail_size + end as u64;
    let mut locator = [0; 20];
    if let Some(position) = directory_end.checked_sub(20) {
        file.seek(SeekFrom::Start(position)).map_err(|_| INVALID)?;
        file.read_exact(&mut locator).map_err(|_| INVALID)?;
    }
    if &locator[..4] == b"PK\x06\x07" {
        let locator_offset = directory_end.checked_sub(20).ok_or(INVALID)?;
        if locator[4..8] != [0; 4] || locator[16..20] != [1, 0, 0, 0] {
            return Err("ZIP64 dividido en volúmenes no compatible".into());
        }
        let record_offset = u64_at(&locator, 8);
        if record_offset
            .checked_add(56)
            .is_none_or(|v| v > locator_offset)
        {
            return Err(INVALID.into());
        }
        file.seek(SeekFrom::Start(record_offset))
            .map_err(|_| INVALID)?;
        let mut record = [0; 56];
        file.read_exact(&mut record).map_err(|_| INVALID)?;
        if &record[..4] != b"PK\x06\x06"
            || u64_at(&record, 4) < 44
            || record_offset
                .checked_add(12)
                .and_then(|v| v.checked_add(u64_at(&record, 4)))
                != Some(locator_offset)
            || record[16..24] != [0; 8]
            || u64_at(&record, 24) != u64_at(&record, 32)
        {
            return Err(INVALID.into());
        }
        entries = u64_at(&record, 32);
        central = u64_at(&record, 40);
        offset = u64_at(&record, 48);
        directory_end = record_offset;
        // Non-sentinel classic fields must describe the same directory.
        if (classic_entries != u16::MAX as u64 && classic_entries != entries)
            || (classic_central != u32::MAX as u64 && classic_central != central)
            || (classic_offset != u32::MAX as u64 && classic_offset != offset)
        {
            return Err(INVALID.into());
        }
    } else if entries == u16::MAX as u64 || central == u32::MAX as u64 || offset == u32::MAX as u64
    {
        return Err("Índice ZIP64 ausente".into());
    }
    if entries > JAR_ENTRIES_LIMIT || central > JAR_CENTRAL_LIMIT {
        return Err(LIMIT.into());
    }
    let directory_start = directory_end.checked_sub(central).ok_or(INVALID)?;
    // Like zip, accept a classic archive with a prepended executable. ZIP64
    // offsets are absolute here so that a second index cannot evade the bounds.
    if offset > directory_start || (&locator[..4] == b"PK\x06\x07" && offset != directory_start) {
        return Err(INVALID.into());
    }
    file.seek(SeekFrom::Start(directory_start))
        .map_err(|_| INVALID)?;
    let mut position = directory_start;
    let mut header = [0; 46];
    for _ in 0..entries {
        if position.checked_add(46).is_none_or(|v| v > directory_end) {
            return Err(INVALID.into());
        }
        file.read_exact(&mut header).map_err(|_| INVALID)?;
        if &header[..4] != b"PK\x01\x02" || u16_at(&header, 34) != 0 {
            return Err(INVALID.into());
        }
        position = position
            .checked_add(46 + u16_at(&header, 28) + u16_at(&header, 30) + u16_at(&header, 32))
            .filter(|v| *v <= directory_end)
            .ok_or(INVALID)?;
        // Reading/discarding small fields reuses BufReader's fixed buffer.
        let remaining = position - file.stream_position().map_err(|_| INVALID)?;
        let skipped = std::io::copy(&mut file.by_ref().take(remaining), &mut std::io::sink())
            .map_err(|_| INVALID)?;
        if skipped != remaining {
            return Err(INVALID.into());
        }
    }
    if position != directory_end {
        return Err(INVALID.into());
    }
    file.seek(SeekFrom::Start(0)).map_err(|_| INVALID)?;
    Ok((file, entries))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, io::Write};

    fn small_zip() -> Vec<u8> {
        let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        zip.start_file("fabric.mod.json", zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(br#"{"id":"example","version":"1"}"#).unwrap();
        zip.finish().unwrap().into_inner()
    }

    // Upgrade a normal footer, including non-sentinel classic fields, to ZIP64.
    fn zip64(bytes: &[u8]) -> Vec<u8> {
        let end = bytes.len() - 22;
        let mut result = bytes[..end].to_vec();
        result.extend(b"PK\x06\x06");
        result.extend(44u64.to_le_bytes());
        result.extend([45, 0, 45, 0]);
        result.extend([0; 8]);
        result.extend(u16_at(bytes, end + 8).to_le_bytes());
        result.extend(u16_at(bytes, end + 10).to_le_bytes());
        result.extend(u32_at(bytes, end + 12).to_le_bytes());
        result.extend(u32_at(bytes, end + 16).to_le_bytes());
        result.extend(b"PK\x06\x07");
        result.extend([0; 4]);
        result.extend((end as u64).to_le_bytes());
        result.extend(1u32.to_le_bytes());
        result.extend(&bytes[end..]);
        result
    }

    #[test]
    fn zip64_limits_apply_even_without_classic_sentinels() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("index.jar");
        let bytes = zip64(&small_zip());
        fs::write(&path, &bytes).unwrap();
        assert_eq!(super::super::archive(&path).unwrap().len(), 1);
        let record = bytes.len() - 22 - 20 - 56;
        for (entries, central) in [(JAR_ENTRIES_LIMIT + 1, 0), (1, JAR_CENTRAL_LIMIT + 1)] {
            let mut invalid = bytes.clone();
            invalid[record + 24..record + 32].copy_from_slice(&entries.to_le_bytes());
            invalid[record + 32..record + 40].copy_from_slice(&entries.to_le_bytes());
            invalid[record + 40..record + 48].copy_from_slice(&central.to_le_bytes());
            let end = invalid.len() - 22;
            invalid[end + 8..end + 12].fill(255);
            invalid[end + 12..end + 16].fill(255);
            fs::write(&path, &invalid).unwrap();
            assert!(open(&path).err().unwrap().contains("límites de lectura"));
            // A forged small classic count must not bypass the ZIP64 checks.
            invalid[end + 8..end + 12].copy_from_slice(&[1, 0, 1, 0]);
            fs::write(&path, &invalid).unwrap();
            assert!(open(&path).is_err());
        }
    }

    #[test]
    fn malformed_indexes_do_not_escape_the_declared_directory() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("invalid.jar");
        let original = small_zip();
        let end = original.len() - 22;
        let central = u32_at(&original, end + 16) as usize;
        for (offset, value) in [
            (end + 8, 2u16),          // per-disk count disagrees with the total
            (end + 4, 1),             // split archive
            (central + 28, u16::MAX), // name extends past the directory
            (central + 34, 1),        // split entry
        ] {
            let mut invalid = original.clone();
            invalid[offset..offset + 2].copy_from_slice(&value.to_le_bytes());
            fs::write(&path, invalid).unwrap();
            assert!(open(&path).is_err());
        }
        let mut missing = original.clone();
        missing[end + 8..end + 12].fill(255);
        fs::write(&path, missing).unwrap();
        assert!(open(&path).is_err(), "ZIP64 sentinel needs a real locator");
        let original = zip64(&original);
        let record = original.len() - 22 - 20 - 56;
        for offset in [
            record + 4,
            record + 16,
            record + 24,
            record + 48,
            record + 64,
        ] {
            let mut invalid = original.clone();
            invalid[offset] ^= 1;
            fs::write(&path, invalid).unwrap();
            assert!(open(&path).is_err());
        }
    }
}

#[cfg(test)]
mod probe {
    /// Read-only: a real large JAR opens. `NOXMERA_JAR_PROBE=<path to .jar>`.
    #[test]
    #[ignore = "Reads a real JAR named by NOXMERA_JAR_PROBE"]
    fn real_jar_probe() {
        let path = std::path::PathBuf::from(std::env::var_os("NOXMERA_JAR_PROBE").unwrap());
        let started = std::time::Instant::now();
        let (_, entries) = super::open(&path).unwrap();
        println!("entries={entries} in {} ms", started.elapsed().as_millis());
        let ids = super::super::jar_ids(&path).unwrap();
        println!("ids={ids:?}");
    }
}

#[cfg(all(test, feature = "network"))]
mod global_probe {
    /// Read-only: Global's folder validation accepts the real JAR.
    #[test]
    #[ignore = "Reads a real JAR named by NOXMERA_JAR_PROBE"]
    fn real_jar_global_probe() {
        let path = std::path::PathBuf::from(std::env::var_os("NOXMERA_JAR_PROBE").unwrap());
        let folder = tempfile::tempdir().unwrap();
        std::fs::copy(&path, folder.path().join(path.file_name().unwrap())).unwrap();
        super::super::validate_global_folder(folder.path()).unwrap();
        println!("global validation ok");
    }
}
