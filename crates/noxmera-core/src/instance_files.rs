//! Bounded local editor IO. Recheck content before replacing files changed outside the launcher.
use std::{
    fs,
    io::{Read, Write},
    path::Path,
};
pub(crate) fn read(path: &Path, limit: u64) -> Result<Option<Vec<u8>>, String> {
    let meta = match fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.to_string()),
    };
    if !meta.is_file() || meta.file_type().is_symlink() || meta.len() > limit {
        return Err("A local file exceeds the size limit or is not a regular file".into());
    }
    let mut bytes = Vec::new();
    fs::File::open(path)
        .map_err(|e| e.to_string())?
        .take(limit + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() as u64 > limit {
        return Err("File exceeds the size limit".into());
    }
    Ok(Some(bytes))
}
pub(crate) fn replace(
    path: &Path,
    bytes: &[u8],
    expected: Option<&[u8]>,
    limit: u64,
) -> Result<(), String> {
    if bytes.len() as u64 > limit {
        return Err("File exceeds the size limit".into());
    }
    let mut temporary =
        tempfile::NamedTempFile::new_in(path.parent().ok_or("Missing file directory")?)
            .map_err(|e| e.to_string())?;
    temporary.write_all(bytes).map_err(|e| e.to_string())?;
    temporary.as_file().sync_all().map_err(|e| e.to_string())?;
    if read(path, limit)?.as_deref() != expected {
        return Err("File changed outside the launcher. Refresh and try again.".into());
    }
    temporary.persist(path).map_err(|e| e.to_string())?;
    Ok(())
}
