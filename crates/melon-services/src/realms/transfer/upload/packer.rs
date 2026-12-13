//! `RealmsUploadWorldPacker`: the world folder as a `.tar.gz` of `world/…`, at most 5 GiB.

use super::error::RealmsUploadError;
use crate::realms::cancel::Cancellation;
use crate::realms::transfer::tar::TarWriter;
use crate::realms::transfer::temp_file;
use flate2::Compression;
use flate2::write::GzEncoder;
use std::fs;
use std::io::{self, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

/// `SIZE_LIMIT`: 5 GiB, of the tar as it is written and of the compressed file.
pub const SIZE_LIMIT: u64 = 5_368_709_120;
/// `WORLD_FOLDER_NAME`.
pub const WORLD_FOLDER_NAME: &str = "world";

/// `pack(directoryToPack, isCanceled)`: a new temporary `realms-upload-file*.tar.gz`,
/// deleted again on failure.
///
/// # Errors
/// [`RealmsUploadError::TooLarge`], [`RealmsUploadError::Canceled`], or a failed read or write
/// as [`RealmsUploadError::Failed`].
pub fn pack(directory: &Path, cancel: &Cancellation) -> Result<PathBuf, RealmsUploadError> {
    pack_with_limit(directory, cancel, SIZE_LIMIT)
}

pub(crate) fn pack_with_limit(
    directory: &Path,
    cancel: &Cancellation,
    limit: u64,
) -> Result<PathBuf, RealmsUploadError> {
    let file = temp_file("realms-upload-file", ".tar.gz").map_err(io_failure)?;
    let result = (|| {
        let out = BufWriter::new(fs::File::create(&file).map_err(io_failure)?);
        let mut tar = TarWriter::new(GzEncoder::new(out, Compression::default()));
        add(&mut tar, directory, WORLD_FOLDER_NAME, cancel, limit)?;
        if cancel.is_cancelled() {
            return Err(RealmsUploadError::Canceled);
        }
        tar.finish()
            .and_then(GzEncoder::finish)
            .and_then(|mut out| out.flush())
            .map_err(io_failure)?;
        verify_below_size_limit(fs::metadata(&file).map_err(io_failure)?.len(), limit)
    })();
    match result {
        Ok(()) => Ok(file),
        Err(error) => {
            let _ = fs::remove_file(&file);
            Err(error)
        }
    }
}

#[allow(clippy::needless_pass_by_value)] // Used as `map_err(io_failure)`.
fn io_failure(error: io::Error) -> RealmsUploadError {
    RealmsUploadError::failed(error.to_string())
}

/// `verifyBelowSizeLimit`.
fn verify_below_size_limit(size: u64, limit: u64) -> Result<(), RealmsUploadError> {
    if size > limit {
        return Err(RealmsUploadError::TooLarge { size_limit: limit });
    }
    Ok(())
}

/// `addFileToTarGz`: the entry, then a directory's children. A symbolic link to a directory
/// is stored as an empty directory rather than followed (vanilla follows it).
fn add<W: Write>(
    tar: &mut TarWriter<W>,
    path: &Path,
    entry_name: &str,
    cancel: &Cancellation,
    limit: u64,
) -> Result<(), RealmsUploadError> {
    if cancel.is_cancelled() {
        return Err(RealmsUploadError::Canceled);
    }
    verify_below_size_limit(tar.bytes_written(), limit)?;
    let metadata = fs::metadata(path).map_err(io_failure)?;
    let mtime = metadata
        .modified()
        .ok()
        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |since| since.as_secs());
    if metadata.is_file() {
        let mut file = fs::File::open(path).map_err(io_failure)?;
        return tar
            .append_file(entry_name, metadata.len(), mtime, &mut file)
            .map_err(io_failure);
    }
    tar.append_dir(entry_name, mtime).map_err(io_failure)?;
    let is_link = fs::symlink_metadata(path).is_ok_and(|meta| meta.file_type().is_symlink());
    if !metadata.is_dir() || is_link {
        return Ok(());
    }
    let mut children: Vec<PathBuf> = match fs::read_dir(path) {
        Ok(entries) => entries
            .filter_map(|entry| entry.ok().map(|e| e.path()))
            .collect(),
        // `listFiles` gives null and the directory is left empty.
        Err(_) => return Ok(()),
    };
    children.sort();
    for child in children {
        let Some(name) = child
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
        else {
            continue;
        };
        add(tar, &child, &format!("{entry_name}/{name}"), cancel, limit)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::realms::testing::TempDir;
    use crate::realms::transfer::tar::{EntryKind, TarReader};
    use flate2::read::GzDecoder;
    use std::io::Read;

    #[test]
    fn packs_a_world() {
        let dir = TempDir::new("pack");
        let world = dir.0.join("My World");
        fs::create_dir_all(world.join("region")).unwrap();
        fs::write(world.join("level.dat"), b"level").unwrap();
        fs::write(world.join("region/r.0.0.mca"), vec![9; 5000]).unwrap();
        let long = "x".repeat(120);
        fs::write(world.join(&long), b"long").unwrap();

        let archive = pack(&world, &Cancellation::new()).unwrap();
        let mut tar = TarReader::new(GzDecoder::new(fs::File::open(&archive).unwrap()));
        let mut entries = Vec::new();
        while let Some(entry) = tar.next_entry().unwrap() {
            let mut data = Vec::new();
            tar.data().read_to_end(&mut data).unwrap();
            entries.push((entry.name, entry.kind, data.len()));
        }
        fs::remove_file(&archive).unwrap();
        assert_eq!(
            entries,
            [
                ("world/".to_owned(), EntryKind::Directory, 0),
                ("world/level.dat".to_owned(), EntryKind::File, 5),
                ("world/region/".to_owned(), EntryKind::Directory, 0),
                ("world/region/r.0.0.mca".to_owned(), EntryKind::File, 5000),
                (format!("world/{long}"), EntryKind::File, 4),
            ]
        );
    }

    #[test]
    fn limits_and_cancels() {
        let dir = TempDir::new("pack-limit");
        let world = dir.0.join("w");
        fs::create_dir_all(&world).unwrap();
        fs::write(world.join("a"), vec![1; 3000]).unwrap();
        fs::write(world.join("b"), vec![1; 10]).unwrap();
        // The tar has passed the limit by the second file.
        assert_eq!(
            pack_with_limit(&world, &Cancellation::new(), 2048),
            Err(RealmsUploadError::TooLarge { size_limit: 2048 })
        );
        let cancel = Cancellation::new();
        cancel.cancel();
        assert_eq!(pack(&world, &cancel), Err(RealmsUploadError::Canceled));
        assert!(matches!(
            pack(&dir.0.join("missing"), &Cancellation::new()),
            Err(RealmsUploadError::Failed(_))
        ));
    }
}
