//! The packs in an instance's `shaderpacks/` folder.

use std::path::{Path, PathBuf};

use crate::source::PackSource;

pub use melon_base::shaderpack::Format;

/// One pack found on disk.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    /// The file or folder name, as packs are known by (`Pack v2.zip`).
    pub name: String,
    pub path: PathBuf,
    pub format: Format,
}

/// The format of the pack in `source`, `None` if it has neither kind.
#[must_use]
pub fn format_of(source: &PackSource) -> Option<Format> {
    melon_base::shaderpack::format_of_names(&source.names())
}

/// Every pack in `folder` (zips and folders), by name.
#[must_use]
pub fn discover(folder: &Path) -> Vec<Found> {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return Vec::new();
    };
    let mut found: Vec<Found> = entries
        .flatten()
        .filter_map(|entry| {
            let path = entry.path();
            let name = entry.file_name().to_str()?.to_owned();
            let is_zip = path
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("zip"));
            if !(path.is_dir() || is_zip) {
                return None;
            }
            let format = format_of(&PackSource::open(&path).ok()?)?;
            Some(Found { name, path, format })
        })
        .collect();
    found.sort_by_key(|f| f.name.to_lowercase());
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::source::tests::{temp_dir, write_zip};

    #[test]
    fn packs_are_found_by_their_programs_or_their_pack_script() {
        let dir = temp_dir("discover");
        write_zip(
            &dir.join("b optifine.zip"),
            &[("shaders/composite.fsh", ""), ("shaders/composite.vsh", "")],
        );
        write_zip(&dir.join("a aperture.zip"), &[("shaders/pack.js", "")]);
        write_zip(&dir.join("not a pack.zip"), &[("assets/x.png", "")]);
        std::fs::write(dir.join("readme.txt"), "").unwrap();
        let found = discover(&dir);
        let names: Vec<_> = found.iter().map(|f| (f.name.as_str(), f.format)).collect();
        assert_eq!(
            names,
            [
                ("a aperture.zip", Format::Aperture),
                ("b optifine.zip", Format::OptiFine)
            ]
        );
    }
}
