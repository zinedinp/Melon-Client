//! The asset index: every file the client jar lacks or has only as a
//! placeholder (sounds, `sounds.json`, the languages besides English, the
//! title panoramas), each by SHA-1. Launchers keep the files in an object
//! store, `objects/<first two hex digits>/<sha1>`.

use super::extract::contained;
use super::meta::Artifact;
use super::{Progress, download, sha1_file};
use crate::util::crypto::hash::is_sha1_hex;
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

/// Whole copies of an index's objects, by SHA-1.
pub(super) type Located = HashMap<String, PathBuf>;

/// What the client streams or plays rarely and long: 290 of the index's 490 MB.
const SKIPPED: [&str; 2] = ["sounds/music/", "sounds/records/"];

/// A file of the index, as Melon's tree wants it.
#[derive(Clone, Debug)]
pub(super) struct Object {
    /// Where it goes under `assets/minecraft/`.
    pub rel: PathBuf,
    pub hash: String,
    pub size: u64,
}

/// The namespace of the files a tree takes.
const MINECRAFT: &str = "minecraft/";

fn read_json(path: &Path) -> Result<serde_json::Value, String> {
    let text = fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))
}

/// The index's entry `name`; `None` for a foreign namespace or a broken entry.
fn object(name: &str, meta: &serde_json::Value) -> Option<Object> {
    let rel = name.strip_prefix(MINECRAFT)?;
    // A SHA-1 names the object's file: nothing else may pick a path.
    let hash = meta.get("hash")?.as_str()?.to_ascii_lowercase();
    is_sha1_hex(&hash).then_some(())?;
    Some(Object {
        rel: contained(rel)?.to_path_buf(),
        hash,
        size: meta.get("size").and_then(serde_json::Value::as_u64)?,
    })
}

/// The index's objects in the `minecraft` namespace, music and records left out.
#[derive(Debug, Default)]
pub(super) struct Index {
    pub objects: Vec<Object>,
}

impl Index {
    pub(super) fn read(path: &Path) -> Result<Self, String> {
        Ok(Self::parse(&read_json(path)?))
    }

    /// The file `rel` of the index at `path`, also one a prepare leaves out.
    pub(super) fn find(path: &Path, rel: &str) -> Result<Option<Object>, String> {
        let name = format!("{MINECRAFT}{rel}");
        Ok(read_json(path)?["objects"]
            .get(&name)
            .and_then(|meta| object(&name, meta)))
    }

    fn parse(value: &serde_json::Value) -> Self {
        let Some(map) = value.get("objects").and_then(|v| v.as_object()) else {
            return Self::default();
        };
        let objects = map
            .iter()
            .filter(|(name, _)| {
                name.strip_prefix(MINECRAFT)
                    .is_some_and(|rel| !SKIPPED.iter().any(|s| rel.starts_with(s)))
            })
            .filter_map(|(name, meta)| object(name, meta))
            .collect();
        Self { objects }
    }
}

/// The `assets/` folders that may hold an index and objects: the jar's
/// launcher's, the other launchers', and Melon's own cache, which is first,
/// as downloads go there.
#[derive(Debug)]
pub(super) struct Stores {
    dirs: Vec<PathBuf>,
}

impl Stores {
    pub(super) fn new(cache: PathBuf, others: impl IntoIterator<Item = PathBuf>) -> Self {
        let mut dirs = vec![cache];
        for dir in others {
            if !dirs.contains(&dir) && dir.is_dir() {
                dirs.push(dir);
            }
        }
        Self { dirs }
    }

    fn cache(&self) -> &Path {
        &self.dirs[0]
    }

    fn object_in(dir: &Path, hash: &str) -> PathBuf {
        dir.join("objects").join(&hash[..2]).join(hash)
    }

    /// A copy of `object` that is whole: its size and SHA-1 match.
    fn find(&self, object: &Object) -> Option<PathBuf> {
        self.dirs
            .iter()
            .map(|dir| Self::object_in(dir, &object.hash))
            .find(|path| {
                fs::metadata(path).is_ok_and(|m| m.len() == object.size)
                    && sha1_file(path).is_some_and(|sha| sha == object.hash)
            })
    }

    /// The index `artifact` names, whole, from a store, else fetched into the cache.
    pub(super) fn index(&self, artifact: &Artifact, log: &dyn Fn(String)) -> Option<PathBuf> {
        let name = format!("{}.json", artifact.id);
        let have = self
            .dirs
            .iter()
            .map(|dir| dir.join("indexes").join(&name))
            .find(|path| {
                sha1_file(path).is_some_and(|sha| sha.eq_ignore_ascii_case(&artifact.sha1))
            });
        if have.is_some() {
            return have;
        }
        let path = self.cache().join("indexes").join(&name);
        log(format!("Downloading asset index {}…", artifact.id));
        match download::fetch_file(&artifact.url, &artifact.sha1, &path, 64 << 20, &|_, _| {}) {
            Ok(_) => Some(path),
            Err(e) => {
                log(format!("Asset index not downloaded ({e})."));
                None
            }
        }
    }

    /// A whole copy of `object`: a store's, else Mojang's, fetched into the cache.
    pub(super) fn obtain(&self, object: &Object) -> Result<PathBuf, String> {
        if let Some(path) = self.find(object) {
            return Ok(path);
        }
        let path = Self::object_in(self.cache(), &object.hash);
        download::fetch_object(&object.hash, &path)?;
        Ok(path)
    }

    /// The whole copies of `index`'s objects the stores hold.
    pub(super) fn locate(&self, index: &Index) -> Located {
        let mut located = Located::new();
        for object in &index.objects {
            if !located.contains_key(&object.hash)
                && let Some(path) = self.find(object)
            {
                located.insert(object.hash.clone(), path);
            }
        }
        located
    }

    /// Fetches the objects of `index` that are not `located` into the cache,
    /// and adds them.
    pub(super) fn complete(&self, index: &Index, located: &mut Located, log: &dyn Fn(Progress)) {
        let say = |message: String| {
            log(Progress {
                done: 2,
                total: 3,
                message,
            });
        };
        let mut seen = std::collections::HashSet::new();
        let jobs: Vec<download::Job> = index
            .objects
            .iter()
            .filter(|object| {
                !located.contains_key(&object.hash) && seen.insert(object.hash.as_str())
            })
            .map(|object| download::Job {
                name: object.rel.to_string_lossy().into_owned(),
                hash: object.hash.clone(),
                path: Self::object_in(self.cache(), &object.hash),
            })
            .collect();
        if jobs.is_empty() {
            say("Every asset of the index is on this computer.".into());
            return;
        }
        say(format!(
            "{} assets are not on this computer: downloading them from Mojang.",
            jobs.len()
        ));
        let fetched = download::fetch_objects(&jobs, &say);
        // A failed job may have left a broken copy from before.
        for job in jobs {
            if sha1_file(&job.path).is_some_and(|sha| sha == job.hash) {
                located.insert(job.hash, job.path);
            }
        }
        if let Some((first, left)) = fetched.failed {
            say(format!(
                "Downloaded {} assets; {left} are still missing ({first}). Prepare again to fetch them.",
                fetched.done
            ));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn music_foreign_namespaces_and_bad_entries_are_left_out() {
        let index = Index::parse(&serde_json::json!({"objects": {
            "minecraft/sounds.json": {"hash": "a".repeat(40), "size": 1},
            "minecraft/sounds/music/menu1.ogg": {"hash": "b".repeat(40), "size": 1},
            "minecraft/sounds/records/cat.ogg": {"hash": "c".repeat(40), "size": 1},
            "minecraft/lang/de_de.json": {"hash": "D".repeat(40), "size": 1},
            "realms/x.png": {"hash": "e".repeat(40), "size": 1},
            "minecraft/bad": {"hash": "zz", "size": 1},
            "minecraft/../escape": {"hash": "f".repeat(40), "size": 1},
            "minecraft/nosize": {"hash": "f".repeat(40)},
        }}));
        let mut names: Vec<_> = index.objects.iter().map(|o| o.rel.clone()).collect();
        names.sort();
        assert_eq!(
            names,
            [Path::new("lang/de_de.json"), Path::new("sounds.json")]
        );
        assert!(
            index
                .objects
                .iter()
                .all(|o| o.hash.bytes().all(|b| !b.is_ascii_uppercase()))
        );
    }

    #[test]
    fn a_broken_copy_in_a_store_is_not_found() {
        let dir = std::env::temp_dir().join(format!("melon-stores-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let (cache, other) = (dir.join("cache"), dir.join("other"));
        fs::create_dir_all(&cache).unwrap();
        let hash = crate::util::crypto::hash::sha1_hex(b"ogg");
        let object = Object {
            rel: "sounds/a.ogg".into(),
            hash: hash.clone(),
            size: 3,
        };
        let stores = Stores::new(cache.clone(), [other.clone()]);
        assert_eq!(stores.find(&object), None);
        let put = |dir: &Path, bytes: &[u8]| {
            let path = Stores::object_in(dir, &hash);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, bytes).unwrap();
            path
        };
        put(&cache, b"OGG");
        fs::create_dir_all(&other).unwrap();
        let stores = Stores::new(cache.clone(), [other.clone()]);
        assert_eq!(stores.find(&object), None, "same size, other bytes");
        let good = put(&other, b"ogg");
        assert_eq!(stores.find(&object), Some(good));
        let _ = fs::remove_dir_all(dir);
    }
}
