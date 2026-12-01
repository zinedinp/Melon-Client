//! A pack's files: a folder or a zip, with `shaders/` at its root or one
//! folder down (a zip of the pack's folder).

use std::path::{Path, PathBuf};

use melon_assets::assets::packs::archive::ZipPack;

/// Where the files are.
enum Files {
    Folder(PathBuf),
    Zip(ZipPack),
}

/// One pack's files, named relative to the folder that holds `shaders/`.
pub struct PackSource {
    files: Files,
    /// The folder `shaders/` is in, `""` or ending in `/`.
    root: String,
}

impl PackSource {
    /// Opens the folder or zip at `path`; fails without a `shaders/` folder.
    ///
    /// # Errors
    ///
    /// When the zip can't be read or there is no `shaders/` folder.
    pub fn open(path: &Path) -> anyhow::Result<Self> {
        let files = if path.is_dir() {
            Files::Folder(path.to_path_buf())
        } else {
            Files::Zip(ZipPack::open(path)?)
        };
        let root = find_root(&files)
            .ok_or_else(|| anyhow::anyhow!("{}: no shaders/ folder", path.display()))?;
        Ok(Self { files, root })
    }

    /// The file `name` (`/`-separated, below the root), if it is there.
    #[must_use]
    pub fn read(&self, name: &str) -> Option<Vec<u8>> {
        let name = clean(name)?;
        let full = format!("{}{name}", self.root);
        match &self.files {
            Files::Folder(dir) => std::fs::read(join(dir, &full)).ok(),
            Files::Zip(zip) => zip.read(&full),
        }
    }

    /// The file `name` as text (Latin-1 bytes kept as their code points
    /// when it isn't UTF-8), carriage returns dropped.
    #[must_use]
    pub fn read_text(&self, name: &str) -> Option<String> {
        let bytes = self.read(name)?;
        let text = match String::from_utf8(bytes) {
            Ok(text) => text,
            Err(e) => e.into_bytes().iter().map(|&b| char::from(b)).collect(),
        };
        Some(text.replace("\r\n", "\n").replace('\r', "\n"))
    }

    #[must_use]
    pub fn contains(&self, name: &str) -> bool {
        let Some(name) = clean(name) else {
            return false;
        };
        let full = format!("{}{name}", self.root);
        match &self.files {
            Files::Folder(dir) => join(dir, &full).is_file(),
            Files::Zip(zip) => zip.contains(&full),
        }
    }

    /// Every file below the root, sorted.
    pub fn names(&self) -> Vec<String> {
        let mut names: Vec<String> = match &self.files {
            Files::Folder(dir) => walk(dir)
                .into_iter()
                .filter_map(|name| name.strip_prefix(&self.root).map(str::to_owned))
                .collect(),
            Files::Zip(zip) => zip
                .names()
                .filter_map(|name| name.strip_prefix(&self.root))
                .map(str::to_owned)
                .collect(),
        };
        names.sort();
        names
    }
}

/// `name` without `.` parts and leading slashes; `None` if it climbs out.
fn clean(name: &str) -> Option<String> {
    let mut parts = Vec::new();
    for part in name.split(['/', '\\']) {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            part => parts.push(part),
        }
    }
    Some(parts.join("/"))
}

fn join(base: &Path, name: &str) -> PathBuf {
    let mut path = base.to_path_buf();
    path.extend(name.split('/').filter(|part| !part.is_empty()));
    path
}

/// Every file below `dir` as `/`-separated names; links aren't followed.
fn walk(dir: &Path) -> Vec<String> {
    let mut out = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(at) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&at) else {
            continue;
        };
        for entry in entries.flatten() {
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            let path = entry.path();
            if kind.is_dir() {
                stack.push(path);
            } else if kind.is_file()
                && let Ok(rel) = path.strip_prefix(dir)
                && let Some(parts) = rel
                    .components()
                    .map(|c| c.as_os_str().to_str())
                    .collect::<Option<Vec<_>>>()
            {
                out.push(parts.join("/"));
            }
        }
    }
    out
}

/// The folder holding `shaders/`: the root, or the one folder a zip of
/// the pack's folder puts around it.
fn find_root(files: &Files) -> Option<String> {
    let names: Vec<String> = match files {
        Files::Folder(dir) => {
            if dir.join("shaders").is_dir() {
                return Some(String::new());
            }
            walk(dir)
        }
        Files::Zip(zip) => zip.names().map(str::to_owned).collect(),
    };
    let mut best: Option<String> = None;
    for name in &names {
        if let Some(at) = name.find("shaders/") {
            let root = &name[..at];
            let depth = root.matches('/').count();
            if (root.is_empty() || root.ends_with('/'))
                && depth <= 1
                && best.as_ref().is_none_or(|b| root.len() < b.len())
            {
                best = Some(root.to_owned());
            }
        }
    }
    best
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::io::Write as _;

    /// A zip at `path` holding `files`.
    pub(crate) fn write_zip(path: &Path, files: &[(&str, &str)]) {
        let file = std::fs::File::create(path).unwrap();
        let mut zip = zip::ZipWriter::new(file);
        for (name, text) in files {
            zip.start_file(*name, zip::write::SimpleFileOptions::default())
                .unwrap();
            zip.write_all(text.as_bytes()).unwrap();
        }
        zip.finish().unwrap();
    }

    pub(crate) fn temp_dir(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("melon-shaderpack-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn a_zip_of_the_packs_folder_reads_below_it() {
        let dir = temp_dir("nested");
        let path = dir.join("Pack.zip");
        write_zip(
            &path,
            &[
                ("Pack v1/shaders/final.fsh", "void main() {}\r\n"),
                ("Pack v1/shaders/lib/common.glsl", "x"),
            ],
        );
        let pack = PackSource::open(&path).unwrap();
        assert_eq!(
            pack.read_text("shaders/final.fsh").unwrap(),
            "void main() {}\n"
        );
        assert!(pack.contains("shaders/lib/../final.fsh"));
        assert!(pack.read("../outside").is_none());
        assert_eq!(
            pack.names(),
            ["shaders/final.fsh", "shaders/lib/common.glsl"]
        );
    }

    #[test]
    fn a_folder_without_shaders_is_no_pack() {
        let dir = temp_dir("empty");
        assert!(PackSource::open(&dir).is_err());
        std::fs::create_dir_all(dir.join("shaders")).unwrap();
        std::fs::write(dir.join("shaders/final.fsh"), "").unwrap();
        let pack = PackSource::open(&dir).unwrap();
        assert!(pack.contains("shaders/final.fsh"));
    }
}
