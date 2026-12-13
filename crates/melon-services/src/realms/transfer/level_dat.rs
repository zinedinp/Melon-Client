//! `LevelStorageAccess.renameAndDropPlayer` on a downloaded world's `level.dat`: sets
//! `Data.LevelName` and removes `Data.singleplayer_uuid`, leaving every other tag's bytes as
//! they were (no datafixing, as `modifyLevelDataWithoutDatafix`).

use flate2::Compression;
use flate2::read::GzDecoder;
use flate2::write::GzEncoder;
use miraculix::cast::Cast;
use std::fs;
use std::io::{self, BufWriter, Read, Write};
use std::path::Path;

/// `LevelResource.LEVEL_DATA_FILE`.
pub const LEVEL_DATA_FILE: &str = "level.dat";
/// `LevelResource.OLD_LEVEL_DATA_FILE`.
pub const OLD_LEVEL_DATA_FILE: &str = "level.dat_old";
/// `NbtUtils`' depth limit.
const MAX_DEPTH: usize = 512;
/// `NbtAccounter.DEFAULT_NBT_QUOTA`.
const MAX_SIZE: u64 = 100 * 1024 * 1024;

const TAG_END: u8 = 0;
const TAG_STRING: u8 = 8;
const TAG_LIST: u8 = 9;
const TAG_COMPOUND: u8 = 10;

fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message.to_owned())
}

/// Reads `N` bytes at `pos`.
fn take<'a>(data: &'a [u8], pos: &mut usize, len: usize) -> io::Result<&'a [u8]> {
    let end = pos
        .checked_add(len)
        .filter(|&end| end <= data.len())
        .ok_or_else(|| invalid("truncated NBT"))?;
    let slice = &data[*pos..end];
    *pos = end;
    Ok(slice)
}

fn read_u16(data: &[u8], pos: &mut usize) -> io::Result<usize> {
    let bytes = take(data, pos, 2)?;
    Ok(usize::from(u16::from_be_bytes([bytes[0], bytes[1]])))
}

fn read_len(data: &[u8], pos: &mut usize) -> io::Result<usize> {
    let bytes = take(data, pos, 4)?;
    let len = i32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
    usize::try_from(len).map_err(|_| invalid("negative NBT length"))
}

/// Moves `pos` past a payload of type `tag`.
fn skip_payload(data: &[u8], pos: &mut usize, tag: u8, depth: usize) -> io::Result<()> {
    if depth > MAX_DEPTH {
        return Err(invalid("NBT nested too deep"));
    }
    match tag {
        1 => take(data, pos, 1).map(drop),
        2 => take(data, pos, 2).map(drop),
        3 | 5 => take(data, pos, 4).map(drop),
        4 | 6 => take(data, pos, 8).map(drop),
        7 => {
            let len = read_len(data, pos)?;
            take(data, pos, len).map(drop)
        }
        TAG_STRING => {
            let len = read_u16(data, pos)?;
            take(data, pos, len).map(drop)
        }
        TAG_LIST => {
            let element = take(data, pos, 1)?[0];
            let len = read_len(data, pos)?;
            if element == TAG_END && len > 0 {
                return Err(invalid("NBT list of end tags"));
            }
            for _ in 0..len {
                skip_payload(data, pos, element, depth + 1)?;
            }
            Ok(())
        }
        TAG_COMPOUND => {
            while next_entry(data, pos, depth + 1)?.is_some() {}
            Ok(())
        }
        11 => {
            let len = read_len(data, pos)?;
            take(
                data,
                pos,
                len.checked_mul(4)
                    .ok_or_else(|| invalid("NBT array too long"))?,
            )
            .map(drop)
        }
        12 => {
            let len = read_len(data, pos)?;
            take(
                data,
                pos,
                len.checked_mul(8)
                    .ok_or_else(|| invalid("NBT array too long"))?,
            )
            .map(drop)
        }
        _ => Err(invalid("unknown NBT tag type")),
    }
}

/// A compound's entry: its type, its name's bytes, and its whole encoding.
struct Entry<'a> {
    tag: u8,
    name: &'a [u8],
    /// Type byte, name and payload.
    whole: &'a [u8],
    /// The payload alone.
    payload: &'a [u8],
}

/// The compound entry at `pos`, `None` at its end tag.
fn next_entry<'a>(data: &'a [u8], pos: &mut usize, depth: usize) -> io::Result<Option<Entry<'a>>> {
    let start = *pos;
    let tag = take(data, pos, 1)?[0];
    if tag == TAG_END {
        return Ok(None);
    }
    let name_len = read_u16(data, pos)?;
    let name = take(data, pos, name_len)?;
    let payload_start = *pos;
    skip_payload(data, pos, tag, depth)?;
    Ok(Some(Entry {
        tag,
        name,
        whole: &data[start..*pos],
        payload: &data[payload_start..*pos],
    }))
}

/// `DataOutput.writeUTF`'s modified UTF-8.
fn modified_utf8(text: &str) -> io::Result<Vec<u8>> {
    let mut out = Vec::with_capacity(text.len());
    for unit in text.encode_utf16() {
        match unit {
            0x0001..=0x007F => out.push(unit.saturating_as::<u8>()),
            0x0000 | 0x0080..=0x07FF => {
                out.push(0xC0 | (unit >> 6).saturating_as::<u8>());
                out.push(0x80 | (unit & 0x3F).saturating_as::<u8>());
            }
            _ => {
                out.push(0xE0 | (unit >> 12).saturating_as::<u8>());
                out.push(0x80 | ((unit >> 6) & 0x3F).saturating_as::<u8>());
                out.push(0x80 | (unit & 0x3F).saturating_as::<u8>());
            }
        }
    }
    if out.len() > usize::from(u16::MAX) {
        return Err(invalid("level name too long"));
    }
    Ok(out)
}

fn push_name(out: &mut Vec<u8>, tag: u8, name: &[u8]) {
    out.push(tag);
    out.extend_from_slice(&name.len().saturating_as::<u16>().to_be_bytes());
    out.extend_from_slice(name);
}

/// The `Data` compound's payload with `LevelName` set and `singleplayer_uuid` gone.
fn edit_data(payload: &[u8], new_name: &str) -> io::Result<Vec<u8>> {
    let mut out = Vec::with_capacity(payload.len() + new_name.len() + 16);
    let mut pos = 0;
    while let Some(entry) = next_entry(payload, &mut pos, 2)? {
        if entry.name != b"LevelName" && entry.name != b"singleplayer_uuid" {
            out.extend_from_slice(entry.whole);
        }
    }
    let name = modified_utf8(new_name)?;
    push_name(&mut out, TAG_STRING, b"LevelName");
    out.extend_from_slice(&name.len().saturating_as::<u16>().to_be_bytes());
    out.extend_from_slice(&name);
    out.push(TAG_END);
    Ok(out)
}

/// The edited uncompressed `level.dat`. With no `Data` compound nothing changes
/// (`getCompoundOrEmpty` hands vanilla a detached one).
fn edit(data: &[u8], new_name: &str) -> io::Result<Vec<u8>> {
    let mut pos = 0;
    if take(data, &mut pos, 1)?[0] != TAG_COMPOUND {
        return Err(invalid("level.dat root is not a compound"));
    }
    let root_name_len = read_u16(data, &mut pos)?;
    take(data, &mut pos, root_name_len)?;
    let mut out = data[..pos].to_vec();
    let mut changed = false;
    while let Some(entry) = next_entry(data, &mut pos, 1)? {
        if entry.tag == TAG_COMPOUND && entry.name == b"Data" && !changed {
            push_name(&mut out, TAG_COMPOUND, entry.name);
            out.extend_from_slice(&edit_data(entry.payload, new_name)?);
            changed = true;
        } else {
            out.extend_from_slice(entry.whole);
        }
    }
    out.push(TAG_END);
    Ok(out)
}

/// `renameAndDropPlayer(newName)`: `Data.LevelName = newName.trim()`, no
/// `Data.singleplayer_uuid`; saved as `saveLevelData` does (a temporary file, the old
/// `level.dat` kept as `level.dat_old`).
///
/// # Errors
/// No readable `level.dat`, malformed NBT, or a failed write.
pub fn rename_and_drop_player(level_dir: &Path, new_name: &str) -> io::Result<()> {
    let data_file = level_dir.join(LEVEL_DATA_FILE);
    let mut raw = Vec::new();
    GzDecoder::new(fs::File::open(&data_file)?)
        .take(MAX_SIZE + 1)
        .read_to_end(&mut raw)?;
    if raw.len().saturating_as::<u64>() > MAX_SIZE {
        return Err(invalid("level.dat too large"));
    }
    let edited = edit(&raw, new_name.trim())?;

    let temp = level_dir.join(format!("level{}.dat", std::process::id()));
    let written = (|| {
        let file = fs::File::create(&temp)?;
        let mut encoder = GzEncoder::new(BufWriter::new(file), Compression::default());
        encoder.write_all(&edited)?;
        encoder
            .finish()?
            .into_inner()
            .map_err(io::IntoInnerError::into_error)?
            .sync_all()
    })();
    if let Err(error) = written {
        let _ = fs::remove_file(&temp);
        return Err(error);
    }
    // `Util.safeReplaceFile(dataFile, temp, oldDataFile)`.
    let old = level_dir.join(OLD_LEVEL_DATA_FILE);
    let _ = fs::remove_file(&old);
    fs::rename(&data_file, &old)?;
    if let Err(error) = fs::rename(&temp, &data_file) {
        let _ = fs::rename(&old, &data_file);
        let _ = fs::remove_file(&temp);
        return Err(error);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::realms::testing::TempDir;

    fn compound(entries: &[Vec<u8>]) -> Vec<u8> {
        let mut out = entries.concat();
        out.push(TAG_END);
        out
    }

    fn named(tag: u8, name: &str, payload: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        push_name(&mut out, tag, name.as_bytes());
        out.extend_from_slice(payload);
        out
    }

    fn string(text: &str) -> Vec<u8> {
        let bytes = modified_utf8(text).unwrap();
        let mut out = (bytes.len().saturating_as::<u16>()).to_be_bytes().to_vec();
        out.extend_from_slice(&bytes);
        out
    }

    /// Reads a compound payload into (name, tag, payload) triples.
    fn entries(payload: &[u8]) -> Vec<(String, u8, Vec<u8>)> {
        let mut pos = 0;
        let mut out = Vec::new();
        while let Some(entry) = next_entry(payload, &mut pos, 0).unwrap() {
            out.push((
                String::from_utf8(entry.name.to_vec()).unwrap(),
                entry.tag,
                entry.payload.to_vec(),
            ));
        }
        out
    }

    #[test]
    fn renames_and_drops_the_player() {
        let list = [
            &[3u8][..],
            &2i32.to_be_bytes(),
            &1i32.to_be_bytes(),
            &2i32.to_be_bytes(),
        ]
        .concat();
        let data = compound(&[
            named(TAG_STRING, "LevelName", &string("Old")),
            named(
                11,
                "singleplayer_uuid",
                &[&4i32.to_be_bytes()[..], &[0; 16]].concat(),
            ),
            named(TAG_LIST, "list", &list),
            named(TAG_COMPOUND, "Player", &compound(&[named(1, "x", &[5])])),
        ]);
        let root = [
            &[TAG_COMPOUND, 0, 0][..],
            &named(3, "other", &7i32.to_be_bytes()),
            &named(TAG_COMPOUND, "Data", &data),
            &[TAG_END],
        ]
        .concat();

        let dir = TempDir::new("level-dat");
        let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
        encoder.write_all(&root).unwrap();
        fs::write(dir.0.join(LEVEL_DATA_FILE), encoder.finish().unwrap()).unwrap();

        rename_and_drop_player(&dir.0, "  Mÿ Wörld 😀 ").unwrap();
        assert!(dir.0.join(OLD_LEVEL_DATA_FILE).is_file());
        let mut raw = Vec::new();
        GzDecoder::new(fs::File::open(dir.0.join(LEVEL_DATA_FILE)).unwrap())
            .read_to_end(&mut raw)
            .unwrap();
        let root = entries(&raw[3..]);
        assert_eq!(root[0].0, "other");
        assert_eq!(root[1].0, "Data");
        let data = entries(&root[1].2);
        let names: Vec<&str> = data.iter().map(|(name, ..)| name.as_str()).collect();
        assert_eq!(names, ["list", "Player", "LevelName"]);
        assert_eq!(data[0].2, list);
        assert_eq!(data[2].2, string("Mÿ Wörld 😀"));
    }

    #[test]
    fn modified_utf8_encodes_nul_and_surrogates() {
        assert_eq!(modified_utf8("a\0").unwrap(), [b'a', 0xC0, 0x80]);
        assert_eq!(modified_utf8("😀").unwrap().len(), 6);
    }

    #[test]
    fn rejects_bad_nbt() {
        assert!(edit(&[TAG_COMPOUND, 0, 0, 99, 0, 0], "x").is_err());
        assert!(edit(&[TAG_STRING, 0, 0], "x").is_err());
        let mut deep = vec![TAG_COMPOUND, 0, 0];
        for _ in 0..600 {
            deep.extend_from_slice(&[TAG_COMPOUND, 0, 0]);
        }
        assert!(edit(&deep, "x").is_err());
    }
}
