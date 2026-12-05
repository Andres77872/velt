use crate::{Error, Result};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::{Read, Write},
    path::Path,
};

pub(crate) fn prefix(text: &str, bytes: usize) -> &str {
    &text[..text.floor_char_boundary(bytes.min(text.len()))]
}

pub(crate) fn read_bounded(path: &Path, limit: usize) -> Result<Vec<u8>> {
    let metadata = fs::symlink_metadata(path).map_err(|_| Error::message("error.file_read"))?;
    if !metadata.is_file() || metadata.len() > limit as u64 {
        return Err(Error::message("error.file_type_or_size"));
    }
    let mut bytes = Vec::with_capacity(metadata.len() as usize);
    File::open(path)
        .and_then(|file| file.take(limit as u64 + 1).read_to_end(&mut bytes))
        .map_err(|_| Error::message("error.file_read"))?;
    if bytes.len() > limit {
        return Err(Error::message("error.file_too_large"));
    }
    Ok(bytes)
}

pub(crate) fn atomic_write(path: &Path, bytes: &[u8]) -> Result<()> {
    let failed = || Error::message("error.local_write");
    let parent = path.parent().ok_or_else(failed)?;
    fs::create_dir_all(parent).map_err(|_| failed())?;
    let mut staging = tempfile::NamedTempFile::new_in(parent).map_err(|_| failed())?;
    staging.write_all(bytes).map_err(|_| failed())?;
    staging.as_file().sync_all().map_err(|_| failed())?;
    staging.persist(path).map_err(|_| failed())?;
    Ok(())
}

pub(crate) fn sha256_hex(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
