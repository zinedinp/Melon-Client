//! Which of a pack's program folders a dimension draws with. With a
//! `dimension.properties`, the folders it names (`dimension.<folder> =
//! <id> ...`, `*` for every dimension no folder names); without one,
//! `OptiFine`'s `world0`, `world-1` and `world1` for the vanilla three. A
//! dimension no folder takes draws with the pack's root programs, as a
//! program missing from a folder does.
//!
//! A pack is compiled once per folder (and once for the root), so any
//! dimension, a datapack's too, finds its programs at run time.

use serde::{Deserialize, Serialize};

use crate::options::Values;
use crate::pack::ShaderPack;

/// `OptiFine`'s folders for the vanilla dimensions.
const OPTIFINE: [(&str, &str); 3] = [
    ("world0", "minecraft:overworld"),
    ("world-1", "minecraft:the_nether"),
    ("world1", "minecraft:the_end"),
];

/// `id` with its namespace (`the_nether` is `minecraft:the_nether`).
fn namespaced(id: &str) -> String {
    if id.contains(':') {
        id.to_owned()
    } else {
        format!("minecraft:{id}")
    }
}

/// A pack's dimensions to its folders.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DimensionMap {
    /// Each folder with the dimensions named for it, in the file's order.
    named: Vec<(String, Vec<String>)>,
    /// The folder of every other dimension (`*`).
    rest: Option<String>,
}

impl DimensionMap {
    /// The map `pack` gives under `values`.
    ///
    /// # Errors
    ///
    /// A `dimension.properties` that can't be read.
    pub fn read(pack: &ShaderPack, values: &Values) -> anyhow::Result<Self> {
        let has_folder = |folder: &str| {
            let prefix = format!("shaders/{folder}/");
            pack.programs().iter().any(|p| p.starts_with(&prefix))
        };
        let mut map = Self::default();
        match pack.properties("shaders/dimension.properties", values)? {
            Some(props) => {
                for (folder, list) in props.with_prefix("dimension.") {
                    let mut ids = Vec::new();
                    for id in list.split_whitespace() {
                        if id == "*" {
                            map.rest.get_or_insert_with(|| folder.to_owned());
                        } else {
                            ids.push(namespaced(id));
                        }
                    }
                    if !ids.is_empty() {
                        map.named.push((folder.to_owned(), ids));
                    }
                }
            }
            None => {
                for (folder, id) in OPTIFINE {
                    if has_folder(folder) {
                        map.named.push((folder.to_owned(), vec![id.to_owned()]));
                    }
                }
            }
        }
        map.named.retain(|(folder, _)| has_folder(folder));
        if map.rest.as_deref().is_some_and(|f| !has_folder(f)) {
            map.rest = None;
        }
        Ok(map)
    }

    /// The folder dimension `id` draws with; `None`: the root's programs.
    #[must_use]
    pub fn folder(&self, id: &str) -> Option<&str> {
        let id = namespaced(id);
        self.named
            .iter()
            .find(|(_, ids)| ids.contains(&id))
            .map(|(folder, _)| folder.as_str())
            .or(self.rest.as_deref())
    }

    /// The programs a pack is compiled with: the root's first, then each
    /// folder's.
    #[must_use]
    pub fn variants(&self) -> Vec<Option<String>> {
        let mut out = vec![None];
        for folder in self
            .named
            .iter()
            .map(|(f, _)| f.clone())
            .chain(self.rest.clone())
        {
            if !out.contains(&Some(folder.clone())) {
                out.push(Some(folder));
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::source::tests::{temp_dir, write_zip};

    fn pack(name: &str, files: &[(&str, &str)]) -> ShaderPack {
        let dir = temp_dir(name);
        let path = dir.join("p.zip");
        write_zip(&path, files);
        ShaderPack::open(&path).unwrap()
    }

    #[test]
    fn optifine_folders_without_a_file() {
        let pack = pack(
            "dimension-optifine",
            &[
                ("shaders/final.fsh", ""),
                ("shaders/world-1/final.fsh", ""),
                ("shaders/world1/final.fsh", ""),
            ],
        );
        let map = DimensionMap::read(&pack, &Values::default()).unwrap();
        assert_eq!(map.folder("minecraft:the_nether"), Some("world-1"));
        assert_eq!(map.folder("the_end"), Some("world1"));
        assert_eq!(
            map.folder("minecraft:overworld"),
            None,
            "no world0: the root"
        );
        assert_eq!(map.folder("mod:moon"), None);
        assert_eq!(
            map.variants(),
            [None, Some("world-1".to_owned()), Some("world1".to_owned())]
        );
    }

    #[test]
    fn the_file_names_folders_and_the_rest() {
        let pack = pack(
            "dimension-file",
            &[
                ("shaders/final.fsh", ""),
                ("shaders/nether/final.fsh", ""),
                ("shaders/other/final.fsh", ""),
                ("shaders/world-1/final.fsh", ""),
                (
                    "shaders/dimension.properties",
                    "dimension.other=*\ndimension.nether=minecraft:the_nether mod:hell\ndimension.gone=minecraft:the_end\n",
                ),
            ],
        );
        let map = DimensionMap::read(&pack, &Values::default()).unwrap();
        assert_eq!(
            map.folder("minecraft:the_nether"),
            Some("nether"),
            "named before *"
        );
        assert_eq!(map.folder("mod:hell"), Some("nether"));
        assert_eq!(
            map.folder("minecraft:the_end"),
            Some("other"),
            "its folder is missing"
        );
        assert_eq!(map.folder("minecraft:overworld"), Some("other"));
        assert_eq!(
            map.variants(),
            [None, Some("nether".to_owned()), Some("other".to_owned())],
            "world-1 isn't named"
        );
    }
}
