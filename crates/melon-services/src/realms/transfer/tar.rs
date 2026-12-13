//! The tar format as Realms archives use it (commons-compress's `TarArchiveOutputStream` with
//! `LONGFILE_POSIX`, and `TarArchiveInputStream`).
//!
//! The writer makes ustar headers and a pax `path` record for names of 100 bytes or more; the
//! reader also takes GNU `L` long names and the ustar prefix. Sizes past ustar's 8 GiB octal
//! field go in base-256, which both sides read.

use miraculix::cast::Cast;
use std::io::{self, Read, Write};
use std::path::{Component, Path, PathBuf};

/// A tar block.
pub const BLOCK_SIZE: usize = 512;
/// `TarConstants.DEFAULT_RCDSIZE`: the archive is padded to a multiple of this.
pub const RECORD_SIZE: u64 = 10240;
/// `TarConstants.NAMELEN`.
const NAME_LEN: usize = 100;
/// The largest size the octal field holds.
const MAX_OCTAL_SIZE: u64 = 0o777_7777_7777;
/// The most a long name (pax or GNU) may be.
const MAX_LONG_NAME: u64 = 64 * 1024;

/// Counts what passes through to the inner writer
/// (`TarArchiveOutputStream.getBytesWritten`).
#[derive(Debug)]
struct Counting<W> {
    inner: W,
    count: u64,
}

impl<W: Write> Write for Counting<W> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let written = self.inner.write(buf)?;
        self.count += written.saturating_as::<u64>();
        Ok(written)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.inner.flush()
    }
}

/// `TarArchiveOutputStream`.
#[derive(Debug)]
pub struct TarWriter<W: Write> {
    out: Counting<W>,
}

impl<W: Write> TarWriter<W> {
    /// An archive written to `out`.
    pub fn new(out: W) -> Self {
        Self {
            out: Counting {
                inner: out,
                count: 0,
            },
        }
    }

    /// `getBytesWritten`: the uncompressed bytes so far.
    #[must_use]
    pub fn bytes_written(&self) -> u64 {
        self.out.count
    }

    /// A directory entry; `name` gets a trailing `/` if it lacks one.
    ///
    /// # Errors
    /// A write failure.
    pub fn append_dir(&mut self, name: &str, mtime: u64) -> io::Result<()> {
        let name = if name.ends_with('/') {
            name.to_owned()
        } else {
            format!("{name}/")
        };
        self.write_header(&name, b'5', 0o755, 0, mtime)
    }

    /// A file entry of exactly `size` bytes read from `data`.
    ///
    /// # Errors
    /// A write failure, or `data` ending early.
    pub fn append_file(
        &mut self,
        name: &str,
        size: u64,
        mtime: u64,
        data: &mut dyn Read,
    ) -> io::Result<()> {
        self.write_header(name, b'0', 0o644, size, mtime)?;
        let copied = io::copy(&mut data.take(size), &mut self.out)?;
        if copied != size {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                format!("{name} ended after {copied} of {size} bytes"),
            ));
        }
        self.pad()
    }

    /// Ends the archive (two zero blocks, then padding to a record) and returns the writer.
    ///
    /// # Errors
    /// A write failure.
    pub fn finish(mut self) -> io::Result<W> {
        self.out.write_all(&[0; BLOCK_SIZE * 2])?;
        let rest = self.out.count % RECORD_SIZE;
        if rest != 0 {
            io::copy(&mut io::repeat(0).take(RECORD_SIZE - rest), &mut self.out)?;
        }
        self.out.flush()?;
        Ok(self.out.inner)
    }

    fn pad(&mut self) -> io::Result<()> {
        let rest = (self.out.count % BLOCK_SIZE.saturating_as::<u64>()).saturating_as::<usize>();
        if rest != 0 {
            self.out.write_all(&[0; BLOCK_SIZE][..BLOCK_SIZE - rest])?;
        }
        Ok(())
    }

    fn write_header(
        &mut self,
        name: &str,
        kind: u8,
        mode: u32,
        size: u64,
        mtime: u64,
    ) -> io::Result<()> {
        let bytes = name.as_bytes();
        if bytes.len() >= NAME_LEN {
            // `handleLongName` with `LONGFILE_POSIX`: a pax header carrying the full path.
            let record = pax_record("path", name);
            let mut pax_name = format!("./PaxHeaders.X/{}", seven_bit(name));
            truncate_bytes(&mut pax_name, NAME_LEN - 1);
            let header = header_block(&pax_name, b'x', 0o644, record.len().saturating_as(), mtime);
            self.out.write_all(&header)?;
            self.out.write_all(&record)?;
            self.pad()?;
        }
        let mut short = name.to_owned();
        truncate_bytes(&mut short, NAME_LEN);
        self.out
            .write_all(&header_block(&short, kind, mode, size, mtime))
    }
}

/// One `"%d key=value\n"` pax record, its length counting itself.
fn pax_record(key: &str, value: &str) -> Vec<u8> {
    let body = key.len() + value.len() + 3;
    let mut length = body + body.to_string().len();
    if (length).to_string().len() + body != length {
        length = body + length.to_string().len();
    }
    format!("{length} {key}={value}\n").into_bytes()
}

/// `stripTo7Bits`.
fn seven_bit(name: &str) -> String {
    name.chars()
        .map(|c| if c.is_ascii() { c } else { '_' })
        .collect()
}

/// Cuts `text` to at most `max` bytes on a character boundary.
fn truncate_bytes(text: &mut String, max: usize) {
    if text.len() > max {
        let mut end = max;
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        text.truncate(end);
    }
}

fn write_octal(field: &mut [u8], value: u64) {
    let digits = field.len() - 1;
    let text = format!("{value:0digits$o}");
    field[..digits].copy_from_slice(&text.as_bytes()[text.len() - digits..]);
    field[digits] = 0;
}

fn header_block(name: &str, kind: u8, mode: u32, size: u64, mtime: u64) -> [u8; BLOCK_SIZE] {
    let mut block = [0u8; BLOCK_SIZE];
    let name = name.as_bytes();
    let len = name.len().min(NAME_LEN);
    block[..len].copy_from_slice(&name[..len]);
    write_octal(&mut block[100..108], u64::from(mode));
    write_octal(&mut block[108..116], 0);
    write_octal(&mut block[116..124], 0);
    if size > MAX_OCTAL_SIZE {
        // Base-256: the top bit set, the big-endian value in the rest.
        let field = &mut block[124..136];
        field.fill(0);
        field[4..].copy_from_slice(&size.to_be_bytes());
        field[0] = 0x80;
    } else {
        write_octal(&mut block[124..136], size);
    }
    write_octal(&mut block[136..148], mtime.min(MAX_OCTAL_SIZE));
    block[156] = kind;
    block[257..263].copy_from_slice(b"ustar\0");
    block[263..265].copy_from_slice(b"00");
    block[148..156].fill(b' ');
    let sum: u32 = block.iter().map(|&b| u32::from(b)).sum();
    let text = format!("{sum:06o}\0 ");
    block[148..156].copy_from_slice(text.as_bytes());
    block
}

/// What an entry is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EntryKind {
    /// A regular file.
    File,
    /// A directory.
    Directory,
    /// Anything else (links, devices, …): extraction skips them.
    Other,
}

/// `TarArchiveEntry`: a header, its data next in the reader.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TarEntry {
    /// `getName`: the path in the archive.
    pub name: String,
    /// The entry's type.
    pub kind: EntryKind,
    /// `getSize`.
    pub size: u64,
}

fn invalid(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message.into())
}

fn parse_number(field: &[u8]) -> io::Result<u64> {
    if field.first().is_some_and(|b| b & 0x80 != 0) {
        if field[0] & 0x40 != 0 {
            return Err(invalid("negative tar number"));
        }
        let mut value = u64::from(field[0] & 0x3f);
        for &byte in &field[1..] {
            if value >> 56 != 0 {
                return Err(invalid("tar number too large"));
            }
            value = (value << 8) | u64::from(byte);
        }
        return Ok(value);
    }
    let text: Vec<u8> = field
        .iter()
        .copied()
        .skip_while(|&b| b == b' ' || b == 0)
        .take_while(|&b| b != b' ' && b != 0)
        .collect();
    if text.is_empty() {
        return Ok(0);
    }
    let text = std::str::from_utf8(&text).map_err(|_| invalid("bad tar number"))?;
    u64::from_str_radix(text, 8).map_err(|_| invalid(format!("bad tar number {text:?}")))
}

fn c_string(field: &[u8]) -> String {
    let end = field.iter().position(|&b| b == 0).unwrap_or(field.len());
    String::from_utf8_lossy(&field[..end]).into_owned()
}

/// `TarArchiveInputStream`.
#[derive(Debug)]
pub struct TarReader<R: Read> {
    inner: R,
    /// Data left in the current entry.
    remaining: u64,
    /// Padding after it.
    padding: u64,
    done: bool,
}

impl<R: Read> TarReader<R> {
    /// An archive read from `inner`.
    pub fn new(inner: R) -> Self {
        Self {
            inner,
            remaining: 0,
            padding: 0,
            done: false,
        }
    }

    /// `getNextTarEntry`: skips what's left of the current entry, then reads the next header
    /// (`None` at the end).
    ///
    /// # Errors
    /// A read failure or a malformed header.
    pub fn next_entry(&mut self) -> io::Result<Option<TarEntry>> {
        let mut long_name: Option<String> = None;
        loop {
            self.skip_rest()?;
            if self.done {
                return Ok(None);
            }
            let mut block = [0u8; BLOCK_SIZE];
            if !read_block(&mut self.inner, &mut block)? || block.iter().all(|&b| b == 0) {
                self.done = true;
                return Ok(None);
            }
            verify_checksum(&block)?;
            let size = parse_number(&block[124..136])?;
            self.remaining = size;
            self.padding = (BLOCK_SIZE.saturating_as::<u64>()
                - size % BLOCK_SIZE.saturating_as::<u64>())
                % BLOCK_SIZE.saturating_as::<u64>();
            let kind = block[156];
            match kind {
                b'L' => {
                    let data = self.read_meta(size)?;
                    long_name = Some(c_string(&data));
                    continue;
                }
                b'x' => {
                    let data = self.read_meta(size)?;
                    if let Some(path) = pax_path(&data)? {
                        long_name = Some(path);
                    }
                    continue;
                }
                b'g' | b'K' => continue,
                _ => {}
            }
            let name = long_name.take().unwrap_or_else(|| {
                let name = c_string(&block[..100]);
                let prefix = if &block[257..262] == b"ustar" {
                    c_string(&block[345..500])
                } else {
                    String::new()
                };
                if prefix.is_empty() {
                    name
                } else {
                    format!("{prefix}/{name}")
                }
            });
            let kind = match kind {
                b'5' => EntryKind::Directory,
                b'0' | 0 | b'7' if name.ends_with('/') => EntryKind::Directory,
                b'0' | 0 | b'7' => EntryKind::File,
                _ => EntryKind::Other,
            };
            return Ok(Some(TarEntry { name, kind, size }));
        }
    }

    fn read_meta(&mut self, size: u64) -> io::Result<Vec<u8>> {
        if size > MAX_LONG_NAME {
            return Err(invalid("tar meta entry too large"));
        }
        let mut data = Vec::with_capacity(size.saturating_as());
        self.data().read_to_end(&mut data)?;
        if data.len().saturating_as::<u64>() != size {
            return Err(invalid("truncated tar meta entry"));
        }
        Ok(data)
    }

    /// The current entry's data.
    pub fn data(&mut self) -> EntryData<'_, R> {
        EntryData { reader: self }
    }

    fn skip_rest(&mut self) -> io::Result<()> {
        let skip = self.remaining + self.padding;
        if skip > 0 {
            let skipped = io::copy(&mut (&mut self.inner).take(skip), &mut io::sink())?;
            if skipped != skip {
                return Err(invalid("truncated tar archive"));
            }
            self.remaining = 0;
            self.padding = 0;
        }
        Ok(())
    }
}

/// Reads the current entry's data and no further.
#[derive(Debug)]
pub struct EntryData<'a, R: Read> {
    reader: &'a mut TarReader<R>,
}

impl<R: Read> Read for EntryData<'_, R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.reader.remaining == 0 || buf.is_empty() {
            return Ok(0);
        }
        let max = buf
            .len()
            .min(self.reader.remaining.saturating_as::<usize>());
        let read = self.reader.inner.read(&mut buf[..max])?;
        if read == 0 {
            return Err(invalid("truncated tar entry"));
        }
        self.reader.remaining -= read.saturating_as::<u64>();
        Ok(read)
    }
}

/// Fills `block`; `false` on a clean end before any byte.
fn read_block(reader: &mut impl Read, block: &mut [u8; BLOCK_SIZE]) -> io::Result<bool> {
    let mut filled = 0;
    while filled < BLOCK_SIZE {
        match reader.read(&mut block[filled..]) {
            Ok(0) if filled == 0 => return Ok(false),
            Ok(0) => return Err(invalid("truncated tar header")),
            Ok(read) => filled += read,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => return Err(error),
        }
    }
    Ok(true)
}

fn verify_checksum(block: &[u8; BLOCK_SIZE]) -> io::Result<()> {
    let stored = parse_number(&block[148..156])?;
    let mut unsigned = 0u64;
    let mut signed = 0i64;
    for (index, &byte) in block.iter().enumerate() {
        let byte = if (148..156).contains(&index) {
            b' '
        } else {
            byte
        };
        unsigned += u64::from(byte);
        signed += i64::from(byte.cast_signed());
    }
    if stored == unsigned || i64::try_from(stored).is_ok_and(|stored| stored == signed) {
        Ok(())
    } else {
        Err(invalid("tar header checksum mismatch"))
    }
}

/// The `path` of a pax extended header.
fn pax_path(data: &[u8]) -> io::Result<Option<String>> {
    let mut path = None;
    let mut rest = data;
    while !rest.is_empty() {
        let space = rest
            .iter()
            .position(|&b| b == b' ')
            .ok_or_else(|| invalid("bad pax record"))?;
        let length: usize = std::str::from_utf8(&rest[..space])
            .ok()
            .and_then(|text| text.parse().ok())
            .ok_or_else(|| invalid("bad pax record length"))?;
        if length <= space + 1 || length > rest.len() {
            return Err(invalid("bad pax record length"));
        }
        let record = &rest[space + 1..length];
        let record = record.strip_suffix(b"\n").unwrap_or(record);
        if let Some(value) = record.strip_prefix(b"path=") {
            path = Some(String::from_utf8_lossy(value).into_owned());
        }
        rest = &rest[length..];
    }
    Ok(path)
}

/// Where an archive entry goes under the world folder: `name` must start with the `world`
/// directory (`Path.of("world").relativize`), and what follows may hold no `..`, root or
/// drive. `Some(empty)` is the world folder itself; `None` skips the entry.
///
/// Vanilla normalizes and skips only paths that end up outside the folder; this skips any
/// `..` at all.
#[must_use]
pub fn world_relative_path(name: &str) -> Option<PathBuf> {
    let mut parts = name
        .split('/')
        .filter(|part| !part.is_empty() && *part != ".");
    if parts.next() != Some("world") {
        return None;
    }
    let mut path = PathBuf::new();
    for part in parts {
        let mut components = Path::new(part).components();
        match (components.next(), components.next()) {
            (Some(Component::Normal(normal)), None) if normal == part => path.push(part),
            _ => return None,
        }
    }
    Some(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn archive(entries: &[(&str, Option<&[u8]>)]) -> Vec<u8> {
        let mut writer = TarWriter::new(Vec::new());
        for (name, data) in entries {
            match data {
                Some(data) => writer
                    .append_file(
                        name,
                        data.len().saturating_as(),
                        1_700_000_000,
                        &mut &data[..],
                    )
                    .unwrap(),
                None => writer.append_dir(name, 1_700_000_000).unwrap(),
            }
        }
        writer.finish().unwrap()
    }

    fn read_all(bytes: &[u8]) -> Vec<(TarEntry, Vec<u8>)> {
        let mut reader = TarReader::new(bytes);
        let mut entries = Vec::new();
        while let Some(entry) = reader.next_entry().unwrap() {
            let mut data = Vec::new();
            reader.data().read_to_end(&mut data).unwrap();
            entries.push((entry, data));
        }
        entries
    }

    #[test]
    fn round_trip_with_long_names() {
        let long = format!("world/{}/{}.mca", "d".repeat(80), "é".repeat(40));
        let big = vec![7u8; 1500];
        let bytes = archive(&[
            ("world", None),
            ("world/level.dat", Some(b"level")),
            (&long, Some(&big)),
            ("world/empty", Some(b"")),
        ]);
        assert_eq!(bytes.len().saturating_as::<u64>() % RECORD_SIZE, 0);
        let entries = read_all(&bytes);
        assert_eq!(entries.len(), 4);
        assert_eq!(entries[0].0.name, "world/");
        assert_eq!(entries[0].0.kind, EntryKind::Directory);
        assert_eq!(entries[1].0.name, "world/level.dat");
        assert_eq!(entries[1].1, b"level");
        assert_eq!(entries[2].0.name, long);
        assert_eq!(entries[2].0.kind, EntryKind::File);
        assert_eq!(entries[2].1, big);
        assert_eq!(entries[3].1, b"");
    }

    #[test]
    fn reads_gnu_long_names_prefixes_and_base256() {
        let long = format!("world/{}", "n".repeat(150));
        let mut bytes = Vec::new();
        let mut gnu = header_block(
            "././@LongLink",
            b'L',
            0o644,
            long.len().saturating_as::<u64>() + 1,
            0,
        );
        bytes.extend_from_slice(&gnu);
        let mut data = long.clone().into_bytes();
        data.push(0);
        data.resize(BLOCK_SIZE, 0);
        bytes.extend_from_slice(&data);
        bytes.extend_from_slice(&header_block("truncated", b'0', 0o644, 2, 0));
        bytes.extend_from_slice(b"hi");
        bytes.extend_from_slice(&[0; BLOCK_SIZE - 2]);
        // A ustar prefix, re-checksummed.
        gnu = header_block("file", b'0', 0o644, 0, 0);
        gnu[345..350].copy_from_slice(b"world");
        gnu[148..156].fill(b' ');
        let sum: u32 = gnu.iter().map(|&b| u32::from(b)).sum();
        gnu[148..156].copy_from_slice(format!("{sum:06o}\0 ").as_bytes());
        bytes.extend_from_slice(&gnu);
        bytes.extend_from_slice(&[0; BLOCK_SIZE * 2]);
        let entries = read_all(&bytes);
        assert_eq!(entries[0].0.name, long);
        assert_eq!(entries[0].1, b"hi");
        assert_eq!(entries[1].0.name, "world/file");

        let huge = header_block("big", b'0', 0o644, MAX_OCTAL_SIZE + 2, 0);
        assert_eq!(parse_number(&huge[124..136]).unwrap(), MAX_OCTAL_SIZE + 2);
    }

    #[test]
    fn rejects_corrupt_headers() {
        let mut bytes = archive(&[("world/a", Some(b"a"))]);
        bytes[0] = b'x';
        assert!(TarReader::new(&bytes[..]).next_entry().is_err());
        let bytes = archive(&[("world/a", Some(b"abc"))]);
        let mut reader = TarReader::new(&bytes[..=BLOCK_SIZE]);
        reader.next_entry().unwrap();
        assert!(reader.data().read_to_end(&mut Vec::new()).is_err());
    }

    #[test]
    fn pax_record_lengths_count_themselves() {
        for value_len in [1usize, 90, 93, 94, 95, 990, 993, 994] {
            let record = pax_record("path", &"a".repeat(value_len));
            let text = String::from_utf8(record.clone()).unwrap();
            let length: usize = text.split(' ').next().unwrap().parse().unwrap();
            assert_eq!(length, record.len(), "{value_len}");
        }
    }

    #[test]
    fn world_paths() {
        assert_eq!(world_relative_path("world"), Some(PathBuf::new()));
        assert_eq!(world_relative_path("world/"), Some(PathBuf::new()));
        assert_eq!(
            world_relative_path("world/region/r.0.0.mca"),
            Some(PathBuf::from("region/r.0.0.mca"))
        );
        assert_eq!(world_relative_path("./world/a"), Some(PathBuf::from("a")));
        assert_eq!(world_relative_path("world/../escape"), None);
        assert_eq!(world_relative_path("world/a/../../escape"), None);
        assert_eq!(world_relative_path("/etc/passwd"), None);
        assert_eq!(world_relative_path("other/file"), None);
        assert_eq!(world_relative_path("../world/a"), None);
    }
}
