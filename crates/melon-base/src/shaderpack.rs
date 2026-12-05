//! What kind of shader pack a folder or zip holds, read from its file names
//! only, for the game's pack list and the launcher's.

use std::path::Path;

/// Which loader reads a pack.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    /// `shaders/` with `gbuffers_*`, `composite*` and `shaders.properties`.
    OptiFine,
    /// Iris's Aperture (`shaders/pack.js` or `pack.ts`, Slang shaders);
    /// experimental.
    Aperture,
}

/// The format of a pack from its file names below the root, `None` if it
/// has neither kind.
#[must_use]
pub fn format_of_names<S: AsRef<str>>(names: &[S]) -> Option<Format> {
    let program = names.iter().any(|name| {
        name.as_ref().strip_prefix("shaders/").is_some_and(|rest| {
            rest == "shaders.properties"
                || [".fsh", ".vsh", ".csh", ".gsh"]
                    .iter()
                    .any(|ext| rest.ends_with(ext))
        })
    });
    if program {
        return Some(Format::OptiFine);
    }
    let aperture = names.iter().any(|name| {
        let name = name.as_ref();
        name == "shaders/pack.js" || name == "shaders/pack.ts"
    });
    aperture.then_some(Format::Aperture)
}

/// The folder `shaders/` is in, `""` or one folder down ending in `/`.
#[must_use]
pub fn root_of<S: AsRef<str>>(names: &[S]) -> Option<String> {
    let mut best: Option<&str> = None;
    for name in names {
        let name = name.as_ref();
        if let Some(at) = name.find("shaders/") {
            let root = &name[..at];
            let depth = root.matches('/').count();
            if (root.is_empty() || root.ends_with('/'))
                && depth <= 1
                && best.is_none_or(|b| root.len() < b.len())
            {
                best = Some(root);
            }
        }
    }
    best.map(str::to_owned)
}

/// Every file below `dir` as `/`-separated names; links aren't followed.
#[must_use]
pub fn walk(dir: &Path) -> Vec<String> {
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

/// The format of the pack folder or zip at `path`, `None` if it is none.
#[must_use]
pub fn format_at(path: &Path) -> Option<Format> {
    let names: Vec<String> = if path.is_dir() {
        walk(path)
    } else {
        let file = std::fs::File::open(path).ok()?;
        let zip = zip::ZipArchive::new(file).ok()?;
        zip.file_names()
            .filter_map(Result::ok)
            .map(std::borrow::Cow::into_owned)
            .collect()
    };
    let root = root_of(&names)?;
    let below: Vec<&str> = names
        .iter()
        .filter_map(|name| name.strip_prefix(root.as_str()))
        .collect();
    format_of_names(&below)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn programs_make_optifine_and_a_pack_script_aperture() {
        assert_eq!(
            format_of_names(&["shaders/composite.fsh"]),
            Some(Format::OptiFine)
        );
        assert_eq!(
            format_of_names(&["shaders/pack.ts"]),
            Some(Format::Aperture)
        );
        assert_eq!(format_of_names(&["assets/x.png"]), None);
    }

    #[test]
    fn the_root_is_at_most_one_folder_down() {
        assert_eq!(
            root_of(&["Pack/shaders/final.fsh", "Pack/readme.txt"]).as_deref(),
            Some("Pack/")
        );
        assert_eq!(root_of(&["shaders/final.fsh"]).as_deref(), Some(""));
        assert_eq!(root_of(&["a/b/shaders/final.fsh"]), None);
    }

    #[test]
    fn a_folder_pack_is_read_from_disk() {
        let dir = std::env::temp_dir().join(format!("melon-base-pack-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("BSL/shaders")).unwrap();
        std::fs::write(dir.join("BSL/shaders/final.fsh"), "").unwrap();
        assert_eq!(format_at(&dir.join("BSL")), Some(Format::OptiFine));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
