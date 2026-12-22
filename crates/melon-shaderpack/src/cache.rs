//! Compiled packs on disk (`<home>/cache/cache-GL-VK/`), so a pack loaded
//! again under the same options skips the translation:
//!
//! `<pack>/<key>/manifest.json` (the [`CompiledPack`] with each program's
//! SPIR-V lengths and hashes) and `<index>.vert.spv` / `<index>.frag.spv`.
//! `<pack>` hashes the pack's files, `<key>` the option values, Melon's
//! translation and the format constants. A variant is written to a
//! temporary folder and renamed into place; one whose files don't match
//! their manifest is compiled again.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha1::{Digest as _, Sha1};

use crate::ir::CompiledPack;
use crate::options::Values;
use crate::source::PackSource;

/// Bumped whenever the translation's output changes.
pub(crate) const TRANSLATOR_VERSION: u32 = 6;

/// The cached variants kept per pack.
pub(crate) const KEEP: usize = 8;

fn hex(bytes: &[u8]) -> String {
    bytes.iter().take(8).fold(String::new(), |mut out, b| {
        let _ = write!(out, "{b:02x}");
        out
    })
}

/// A hash of every file of the pack, names and bytes.
#[must_use]
pub fn pack_hash(source: &PackSource) -> String {
    let mut hasher = Sha1::new();
    for name in source.names() {
        hasher.update(name.as_bytes());
        hasher.update([0]);
        if let Some(bytes) = source.read(&name) {
            hasher.update((bytes.len() as u64).to_le_bytes());
            hasher.update(&bytes);
        }
    }
    hex(&hasher.finalize())
}

/// A hash of what else decides the output: `values`, the translator.
#[must_use]
pub fn variant_key(values: &Values, geometry: &crate::load::Geometry<'_>) -> String {
    let mut hasher = Sha1::new();
    hasher.update(geometry.fingerprint());
    hasher.update(TRANSLATOR_VERSION.to_le_bytes());
    hasher.update(crate::MC_VERSION.to_le_bytes());
    hasher.update(crate::optifine::prelude::generic_vertex().as_bytes());
    hasher.update(crate::optifine::prelude::generic_fragment().as_bytes());
    hasher.update(crate::optifine::prelude::fullscreen_vertex(true).as_bytes());
    hasher.update(crate::optifine::prelude::fullscreen_fragment(true).as_bytes());
    let mut sorted: Vec<_> = values.iter().collect();
    sorted.sort();
    for (name, value) in sorted {
        hasher.update(name.as_bytes());
        hasher.update(b"=");
        hasher.update(value.as_bytes());
        hasher.update([0]);
    }
    hex(&hasher.finalize())
}

/// One file's length (words of SPIR-V, bytes of a texture) and hash.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Blob {
    len: usize,
    hash: String,
}

impl Blob {
    fn of(words: &[u32]) -> Self {
        let bytes: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
        Self {
            len: words.len(),
            hash: hex(&Sha1::digest(&bytes)),
        }
    }

    fn of_bytes(bytes: &[u8]) -> Self {
        Self {
            len: bytes.len(),
            hash: hex(&Sha1::digest(bytes)),
        }
    }
}

fn read_bytes(path: &Path, blob: &Blob) -> Option<Vec<u8>> {
    let bytes = std::fs::read(path).ok()?;
    (Blob::of_bytes(&bytes) == *blob).then_some(bytes)
}

#[derive(Serialize, Deserialize)]
struct Manifest {
    pack: CompiledPack,
    /// Vertex then fragment, per program.
    blobs: Vec<(Blob, Blob)>,
    /// Per program, its vertex stage per kind of draw.
    kinds: Vec<Vec<Blob>>,
    /// Per program, its fragment stage for the translucent gbuffers.
    translucent: Vec<Blob>,
    /// Per custom texture, its file.
    textures: Vec<Blob>,
}

fn variant_dir(root: &Path, pack: &str, key: &str) -> PathBuf {
    root.join(pack).join(key)
}

fn read_spirv(path: &Path, blob: &Blob) -> Option<Vec<u32>> {
    let bytes = std::fs::read(path).ok()?;
    if bytes.len() != blob.len * 4 {
        return None;
    }
    let words: Vec<u32> = bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|c| u32::from_le_bytes(*c))
        .collect();
    (Blob::of(&words) == *blob).then_some(words)
}

/// The cached variant, if it is there whole.
#[must_use]
pub fn load(root: &Path, pack: &str, key: &str) -> Option<CompiledPack> {
    let dir = variant_dir(root, pack, key);
    let manifest: Manifest =
        serde_json::from_slice(&std::fs::read(dir.join("manifest.json")).ok()?).ok()?;
    let mut compiled = manifest.pack;
    let count = compiled.programs.len();
    if count != manifest.blobs.len()
        || count != manifest.kinds.len()
        || count != manifest.translucent.len()
        || compiled.textures.len() != manifest.textures.len()
    {
        return None;
    }
    for (i, (texture, blob)) in compiled
        .textures
        .iter_mut()
        .zip(&manifest.textures)
        .enumerate()
    {
        texture.bytes = read_bytes(&dir.join(format!("{i}.texture")), blob)?;
    }
    for (i, (((program, (vertex, fragment)), kinds), translucent)) in compiled
        .programs
        .iter_mut()
        .zip(&manifest.blobs)
        .zip(&manifest.kinds)
        .zip(&manifest.translucent)
        .enumerate()
    {
        program.fragment_translucent =
            read_spirv(&dir.join(format!("{i}.t.frag.spv")), translucent)?;
        program.vertex = read_spirv(&dir.join(format!("{i}.vert.spv")), vertex)?;
        program.fragment = read_spirv(&dir.join(format!("{i}.frag.spv")), fragment)?;
        if program.kinds.len() != kinds.len() {
            return None;
        }
        for (k, (kind, blob)) in program.kinds.iter_mut().zip(kinds).enumerate() {
            kind.spirv = read_spirv(&dir.join(format!("{i}.{k}.vert.spv")), blob)?;
        }
    }
    // Touched, so eviction keeps what is used.
    let _ = std::fs::File::options()
        .append(true)
        .open(dir.join("manifest.json"))
        .and_then(|f| f.set_modified(std::time::SystemTime::now()));
    Some(compiled)
}

/// Writes a variant; another writer of the same one may win the rename.
///
/// # Errors
///
/// When a file can't be written.
pub fn store(root: &Path, pack: &str, key: &str, compiled: &CompiledPack) -> anyhow::Result<()> {
    let dir = variant_dir(root, pack, key);
    let parent = dir
        .parent()
        .ok_or_else(|| anyhow::anyhow!("bad cache path"))?;
    std::fs::create_dir_all(parent)?;
    let part = parent.join(format!("{key}.part-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&part);
    std::fs::create_dir_all(&part)?;
    let write = |name: String, words: &[u32]| {
        let bytes: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
        std::fs::write(part.join(name), bytes)
    };
    let mut blobs = Vec::new();
    let mut kinds = Vec::new();
    let mut translucent = Vec::new();
    for (i, program) in compiled.programs.iter().enumerate() {
        write(format!("{i}.vert.spv"), &program.vertex)?;
        write(format!("{i}.frag.spv"), &program.fragment)?;
        blobs.push((Blob::of(&program.vertex), Blob::of(&program.fragment)));
        write(format!("{i}.t.frag.spv"), &program.fragment_translucent)?;
        translucent.push(Blob::of(&program.fragment_translucent));
        let mut own = Vec::new();
        for (k, kind) in program.kinds.iter().enumerate() {
            write(format!("{i}.{k}.vert.spv"), &kind.spirv)?;
            own.push(Blob::of(&kind.spirv));
        }
        kinds.push(own);
    }
    let mut textures = Vec::new();
    for (i, texture) in compiled.textures.iter().enumerate() {
        std::fs::write(part.join(format!("{i}.texture")), &texture.bytes)?;
        textures.push(Blob::of_bytes(&texture.bytes));
    }
    let manifest = Manifest {
        pack: compiled.clone(),
        blobs,
        kinds,
        translucent,
        textures,
    };
    std::fs::write(part.join("manifest.json"), serde_json::to_vec(&manifest)?)?;
    let _ = std::fs::remove_dir_all(&dir);
    if std::fs::rename(&part, &dir).is_err() {
        let _ = std::fs::remove_dir_all(&part);
    }
    evict(parent, KEEP);
    Ok(())
}

/// Keeps the `keep` variants used last in a pack's folder.
fn evict(pack_dir: &Path, keep: usize) {
    let Ok(entries) = std::fs::read_dir(pack_dir) else {
        return;
    };
    let mut variants: Vec<(std::time::SystemTime, PathBuf)> = entries
        .flatten()
        .filter(|e| !e.file_name().to_string_lossy().contains(".part-"))
        .filter_map(|e| {
            let manifest = e.path().join("manifest.json");
            Some((
                std::fs::metadata(&manifest).ok()?.modified().ok()?,
                e.path(),
            ))
        })
        .collect();
    variants.sort_by_key(|v| std::cmp::Reverse(v.0));
    for (_, path) in variants.into_iter().skip(keep) {
        let _ = std::fs::remove_dir_all(path);
    }
}

/// Removes every cached pack.
///
/// # Errors
///
/// When the cache folder can't be removed.
pub fn clear(root: &Path) -> std::io::Result<()> {
    match std::fs::remove_dir_all(root) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::source::tests::{temp_dir, write_zip};

    fn pack(dir: &Path) -> crate::pack::ShaderPack {
        let path = dir.join("p.zip");
        write_zip(
            &path,
            &[
                (
                    "shaders/final.vsh",
                    "#version 120\nvarying vec2 uv;\nvoid main() { gl_Position = ftransform(); uv = gl_MultiTexCoord0.xy; }\n",
                ),
                (
                    "shaders/final.fsh",
                    "#version 120\nuniform sampler2D colortex0;\nuniform float viewWidth;\nvarying vec2 uv;\nvoid main() { gl_FragColor = texture2D(colortex0, uv) * viewWidth; }\n",
                ),
                (
                    "shaders/gbuffers_textured.vsh",
                    "#version 120\nvarying vec4 c;\nvoid main() { gl_Position = ftransform(); c = gl_Color; }\n",
                ),
                (
                    "shaders/gbuffers_textured.fsh",
                    "#version 120\nvarying vec4 c;\n/* DRAWBUFFERS:0 */\nvoid main() { gl_FragData[0] = c; }\n",
                ),
            ],
        );
        crate::pack::ShaderPack::open(&path).unwrap()
    }

    #[test]
    fn a_compiled_pack_round_trips_and_a_broken_one_is_refused() {
        let dir = temp_dir("cache");
        let mut pack = pack(&dir);
        let values = Values::default();
        let compiled = crate::load::compile(
            &mut pack,
            &values,
            &crate::load::tests::generic(),
            &crate::load::Progress::default(),
        )
        .unwrap();
        // Its two and Melon's for the lines.
        assert_eq!(compiled.programs.len(), 3);
        let overworld = compiled.dimension("minecraft:overworld").unwrap();
        assert!(overworld.drawing("gbuffers_terrain").is_some());
        assert_eq!(overworld.passes.len(), 1);

        let root = dir.join("cache-GL-VK");
        let (hash, key) = (
            pack_hash(&pack.source),
            variant_key(&values, &crate::load::tests::generic()),
        );
        assert_eq!(hash, pack_hash(&pack.source));
        store(&root, &hash, &key, &compiled).unwrap();
        let loaded = load(&root, &hash, &key).unwrap();
        assert_eq!(loaded, compiled);

        let mut other = Values::default();
        other.insert("X".into(), "1".into());
        assert_ne!(variant_key(&other, &crate::load::tests::generic()), key);

        std::fs::write(
            variant_dir(&root, &hash, &key).join("0.frag.spv"),
            [1, 2, 3, 4],
        )
        .unwrap();
        assert!(
            load(&root, &hash, &key).is_none(),
            "a damaged file is no hit"
        );
        clear(&root).unwrap();
        assert!(!root.exists());
    }
}
