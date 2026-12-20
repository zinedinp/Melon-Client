//! Resource packs over the vanilla `assets/` tree, like vanilla's `PackRepository`.

pub mod archive;
mod format;
pub mod meta;
pub mod repository;
pub mod server;

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, RwLock};

use archive::ZipPack;
pub use meta::{Compatibility, PackMeta};

/// Where a pack's files are.
enum Source {
    Folder(PathBuf),
    Zip(ZipPack),
}

impl Source {
    /// `name` is `/`-separated and already checked by [`valid_path`].
    fn read(&self, name: &str) -> Option<Vec<u8>> {
        match self {
            Self::Folder(root) => std::fs::read(join(root, name)).ok(),
            Self::Zip(zip) => zip.read(name),
        }
    }

    fn contains(&self, name: &str) -> bool {
        match self {
            Self::Folder(root) => join(root, name).is_file(),
            Self::Zip(zip) => zip.contains(name),
        }
    }

    /// Every file below the folder `prefix` (ending in `/`), as names relative to the pack
    /// (`PathPackResources.listPath` for a folder).
    fn list(&self, prefix: &str, out: &mut BTreeSet<String>) {
        match self {
            Self::Folder(root) => {
                let mut stack = vec![join(root, prefix.trim_end_matches('/'))];
                while let Some(dir) = stack.pop() {
                    let Ok(entries) = std::fs::read_dir(&dir) else {
                        continue;
                    };
                    for entry in entries.flatten() {
                        // `DirEntry::file_type` doesn't follow links, so a link loop can't hang.
                        let Ok(kind) = entry.file_type() else {
                            continue;
                        };
                        let path = entry.path();
                        if kind.is_dir() {
                            stack.push(path);
                        } else if kind.is_file()
                            && let Ok(rel) = path.strip_prefix(root)
                        {
                            let name = rel
                                .components()
                                .map(|c| c.as_os_str().to_str())
                                .collect::<Option<Vec<_>>>()
                                .map(|parts| parts.join("/"));
                            match name {
                                Some(name) if valid_path(&name) => {
                                    out.insert(name);
                                }
                                _ => melon_base::warn!(
                                    "Invalid path in pack {}: {}, ignoring",
                                    root.display(),
                                    rel.display()
                                ),
                            }
                        }
                    }
                }
            }
            Self::Zip(zip) => {
                out.extend(
                    zip.names()
                        .filter(|n| n.starts_with(prefix))
                        .map(str::to_owned),
                );
            }
        }
    }
}

/// `base` with the `/`-separated `name` below it.
fn join(base: &Path, name: &str) -> PathBuf {
    let mut path = base.to_path_buf();
    path.extend(name.split('/').filter(|part| !part.is_empty()));
    path
}

/// Where vanilla's `namespace:path` is for the tree `root`: in it, or a song in the folder all
/// versions share.
fn vanilla_file(root: &Path, namespace: &str, path: &str) -> PathBuf {
    (namespace == "minecraft")
        .then(|| melon_base::prepare::music_file(root, path))
        .flatten()
        .unwrap_or_else(|| join(&root.join(namespace), path))
}

/// Vanilla `PackSource`: where a pack came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PackSource {
    /// `PackSource.DEFAULT`: the `resourcepacks` folder.
    Default,
    /// `PackSource.BUILT_IN`: shipped with the game (`ClientPackSource`).
    BuiltIn,
}

/// One pack ready to read from.
pub struct Pack {
    /// `file/<name>` for a pack from the `resourcepacks` folder, the bare name for a built-in one.
    pub id: String,
    /// The file or folder name, shown as the pack's title (built-in packs: [`repository::title_key`]).
    pub title: String,
    pub meta: PackMeta,
    pub source: PackSource,
    files: Source,
    /// The overlay folders that apply, lowest first.
    overlays: Vec<String>,
}

impl Pack {
    /// Opens a folder or zip pack.
    ///
    /// # Errors
    ///
    /// When the path is neither a folder nor a readable zip.
    pub fn open(id: String, title: String, path: &Path) -> anyhow::Result<Self> {
        let files = if path.is_dir() {
            Source::Folder(path.to_path_buf())
        } else {
            Source::Zip(ZipPack::open(path)?)
        };
        let bytes = files
            .read("pack.mcmeta")
            .ok_or_else(|| anyhow::anyhow!("{title}: pack.mcmeta missing"))?;
        let meta = PackMeta::parse(&bytes).map_err(|e| anyhow::anyhow!("{title}: {e}"))?;
        Ok(Self {
            id,
            title,
            overlays: meta.active_overlays(),
            meta,
            source: PackSource::Default,
            files,
        })
    }

    /// Extracted zip-mod folder: `assets/` at the root, no `pack.mcmeta`.
    #[must_use]
    pub(crate) fn open_mod(id: String, title: String, extracted: &Path) -> Self {
        Self {
            id,
            title,
            overlays: Vec::new(),
            meta: PackMeta::for_mod(),
            source: PackSource::Default,
            files: Source::Folder(extracted.to_path_buf()),
        }
    }

    /// `pack.png`, if there is one.
    #[must_use]
    pub fn icon(&self) -> Option<Vec<u8>> {
        self.files.read("pack.png")
    }

    /// `assets/<namespace>/<path>`, from the newest overlay that has it, else the pack's root.
    fn read(&self, namespace: &str, path: &str) -> Option<Vec<u8>> {
        let name = format!("assets/{namespace}/{path}");
        for overlay in self.overlays.iter().rev() {
            let overlaid = format!("{overlay}/{name}");
            if self.files.contains(&overlaid) {
                return self.files.read(&overlaid);
            }
        }
        self.files.read(&name)
    }

    /// The paths (relative to the namespace) of every file under `dir/`.
    pub fn list(&self, namespace: &str, dir: &str, out: &mut BTreeSet<String>) {
        let base = format!("assets/{namespace}/");
        let mut names = BTreeSet::new();
        for root in
            std::iter::once(String::new()).chain(self.overlays.iter().map(|o| format!("{o}/")))
        {
            names.clear();
            self.files.list(&format!("{root}{base}{dir}/"), &mut names);
            out.extend(
                names
                    .iter()
                    .filter_map(|n| n.strip_prefix(&root)?.strip_prefix(&base))
                    .map(str::to_owned),
            );
        }
    }

    /// How many files the pack has under each `assets/<namespace>/<folder>/`
    #[must_use]
    pub fn inventory(&self) -> std::collections::BTreeMap<(String, String), usize> {
        let mut out = std::collections::BTreeMap::new();
        let mut names = BTreeSet::new();
        for root in
            std::iter::once(String::new()).chain(self.overlays.iter().map(|o| format!("{o}/")))
        {
            names.clear();
            self.files.list(&format!("{root}assets/"), &mut names);
            for name in &names {
                let Some(rest) = name
                    .strip_prefix(&root)
                    .and_then(|n| n.strip_prefix("assets/"))
                else {
                    continue;
                };
                let mut parts = rest.splitn(3, '/');
                if let (Some(ns), Some(folder), Some(_)) =
                    (parts.next(), parts.next(), parts.next())
                {
                    *out.entry((ns.to_owned(), folder.to_owned())).or_insert(0) += 1;
                }
            }
        }
        out
    }

    /// The namespaces under `assets/` (and the overlays' `assets/`).
    fn namespaces(&self, out: &mut BTreeSet<String>) {
        let mut names = BTreeSet::new();
        for root in
            std::iter::once(String::new()).chain(self.overlays.iter().map(|o| format!("{o}/")))
        {
            names.clear();
            self.files.list(&format!("{root}assets/"), &mut names);
            for name in &names {
                if let Some(namespace) = name
                    .strip_prefix(&root)
                    .and_then(|n| n.strip_prefix("assets/"))
                    .and_then(|n| n.split_once('/'))
                    .map(|(ns, _)| ns)
                    .filter(|ns| valid_namespace(ns))
                {
                    out.insert(namespace.to_owned());
                }
            }
        }
    }
}

/// The packs in use, lowest first, with vanilla among them.
#[derive(Default)]
pub struct ResourceStack {
    pub packs: Vec<Arc<Pack>>,
    /// How many of `packs` lie below vanilla: `0` unless the Default pack was moved up.
    pub vanilla_at: usize,
}

/// Which layer a file came from: `0` is vanilla, `n` is `packs[n - 1]`.
pub type Layer = usize;

impl ResourceStack {
    /// Every layer, top first, with vanilla as `None` (`FallbackResourceManager`'s order).
    fn top_down(&self) -> impl Iterator<Item = (Layer, Option<&Pack>)> {
        let below = self.vanilla_at.min(self.packs.len());
        let pack = |i: usize| (i + 1, Some(&*self.packs[i]));
        (below..self.packs.len())
            .rev()
            .map(pack)
            .chain(std::iter::once((0, None)))
            .chain((0..below).rev().map(pack))
    }

    /// The top file at `namespace:path` and its layer. A pack's `filter`
    #[must_use]
    pub fn find(&self, root: &Path, namespace: &str, path: &str) -> Option<(Vec<u8>, Layer)> {
        if !valid_namespace(namespace) || !valid_path(path) {
            return None;
        }
        for (layer, pack) in self.top_down() {
            match pack {
                Some(pack) => {
                    if let Some(bytes) = pack.read(namespace, path) {
                        return Some((bytes, layer));
                    }
                    if pack.meta.filters(namespace, path) {
                        return None;
                    }
                }
                None => {
                    if let Ok(bytes) = std::fs::read(vanilla_file(root, namespace, path)) {
                        return Some((bytes, layer));
                    }
                }
            }
        }
        None
    }

    /// Whether some layer has `namespace:path`, without reading it.
    #[must_use]
    pub fn contains(&self, root: &Path, namespace: &str, path: &str) -> bool {
        if !valid_namespace(namespace) || !valid_path(path) {
            return false;
        }
        let name = format!("assets/{namespace}/{path}");
        for (_, pack) in self.top_down() {
            match pack {
                Some(pack) => {
                    if pack.files.contains(&name)
                        || pack
                            .overlays
                            .iter()
                            .any(|o| pack.files.contains(&format!("{o}/{name}")))
                    {
                        return true;
                    }
                    if pack.meta.filters(namespace, path) {
                        return false;
                    }
                }
                None => {
                    if vanilla_file(root, namespace, path).is_file() {
                        return true;
                    }
                }
            }
        }
        false
    }

    /// `path.mcmeta` for a file from `layer`.
    #[must_use]
    pub fn find_metadata(
        &self,
        root: &Path,
        namespace: &str,
        path: &str,
        layer: Layer,
    ) -> Option<Vec<u8>> {
        let meta = format!("{path}.mcmeta");
        if !valid_namespace(namespace) || !valid_path(&meta) {
            return None;
        }
        for (at, pack) in self.top_down() {
            match pack {
                Some(pack) => {
                    if let Some(bytes) = pack.read(namespace, &meta) {
                        return Some(bytes);
                    }
                    if pack.meta.filters(namespace, &meta) {
                        return None;
                    }
                }
                None => {
                    if let Ok(bytes) = std::fs::read(join(&root.join(namespace), &meta)) {
                        return Some(bytes);
                    }
                }
            }
            if at == layer {
                return None;
            }
        }
        None
    }

    /// Every copy of `namespace:path`, vanilla's first, for files the packs merge.
    pub(crate) fn find_all(&self, root: &Path, namespace: &str, path: &str) -> Vec<Vec<u8>> {
        self.find_all_from(root, namespace, path)
            .into_iter()
            .map(|(bytes, _)| bytes)
            .collect()
    }

    /// [`find_all`](Self::find_all) with the pack each copy came from (`None`: vanilla's tree).
    pub(crate) fn find_all_from(
        &self,
        root: &Path,
        namespace: &str,
        path: &str,
    ) -> Vec<(Vec<u8>, Option<&Pack>)> {
        if !valid_namespace(namespace) || !valid_path(path) {
            return Vec::new();
        }
        let mut found = Vec::new();
        for (_, pack) in self.top_down() {
            match pack {
                Some(pack) => {
                    if let Some(bytes) = pack.read(namespace, path) {
                        found.push((bytes, Some(pack)));
                    }
                    if pack.meta.filters(namespace, path) {
                        break;
                    }
                }
                None => {
                    if let Ok(bytes) = std::fs::read(join(&root.join(namespace), path)) {
                        found.push((bytes, None));
                    }
                }
            }
        }
        found.reverse();
        found
    }

    /// The paths (relative to `namespace`) of every file under `dir/`, all layers merged.
    #[must_use]
    pub fn list(&self, root: &Path, namespace: &str, dir: &str) -> BTreeSet<String> {
        let mut out = BTreeSet::new();
        if !valid_namespace(namespace) || !valid_path(dir) {
            return out;
        }
        let layers: Vec<_> = self.top_down().collect();
        for (_, pack) in layers.into_iter().rev() {
            match pack {
                Some(pack) => {
                    if pack.meta.filters_namespace(namespace) {
                        out.retain(|path| !pack.meta.filters(namespace, path));
                    }
                    pack.list(namespace, dir, &mut out);
                }
                None => Source::Folder(root.join(namespace)).list(&format!("{dir}/"), &mut out),
            }
        }
        out
    }

    /// Every namespace with files in some layer.
    #[must_use]
    pub fn namespaces(&self, root: &Path) -> BTreeSet<String> {
        let mut out: BTreeSet<String> = std::fs::read_dir(root)
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| e.path().is_dir())
            .filter_map(|e| e.file_name().into_string().ok())
            .filter(|ns| valid_namespace(ns))
            .collect();
        for pack in &self.packs {
            pack.namespaces(&mut out);
        }
        out
    }

    /// The pack ids, lowest first: what [`activate`] was last given.
    #[must_use]
    pub fn ids(&self) -> Vec<String> {
        self.packs.iter().map(|p| p.id.clone()).collect()
    }
}

static ACTIVE: RwLock<Option<Arc<ResourceStack>>> = RwLock::new(None);
/// Before any [`activate`]: one stack, so caches keyed by the stack (sprite aliases) keep hitting.
static NONE_ACTIVE: LazyLock<Arc<ResourceStack>> = LazyLock::new(Arc::default);

/// The packs every resource is read through.
pub fn active() -> Arc<ResourceStack> {
    ACTIVE
        .read()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone()
        .unwrap_or_else(|| NONE_ACTIVE.clone())
}

/// Reads through `stack` from now on.
pub fn activate(stack: ResourceStack) {
    *ACTIVE
        .write()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(Arc::new(stack));
}

/// `Identifier.isValidNamespace`.
pub(crate) fn valid_namespace(namespace: &str) -> bool {
    !namespace.is_empty()
        && namespace
            .bytes()
            .all(|b| matches!(b, b'a'..=b'z' | b'0'..=b'9' | b'_' | b'-' | b'.'))
}

/// `Identifier.isValidPath`, plus no `.`/`..` parts so nothing leaves the pack.
pub(crate) fn valid_path(path: &str) -> bool {
    !path.is_empty()
        && path
            .bytes()
            .all(|b| matches!(b, b'a'..=b'z' | b'0'..=b'9' | b'_' | b'-' | b'.' | b'/'))
        && path.split('/').all(|part| part != ".." && part != ".")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder_pack(dir: &Path, id: &str, mcmeta: &str, files: &[(&str, &str)]) -> Arc<Pack> {
        let root = dir.join(id);
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("pack.mcmeta"), mcmeta).unwrap();
        for (name, body) in files {
            let path = join(&root, name);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, body).unwrap();
        }
        Arc::new(Pack::open(format!("file/{id}"), id.to_owned(), &root).unwrap())
    }

    /// A zip in `resourcepacks/` overrides a texture with an HD one, adds a file, and every
    /// reader sees both.
    #[test]
    fn zip_pack_reaches_every_reader() {
        use std::io::Write;
        let game = std::env::temp_dir().join(format!("melon-zip-pack-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&game);
        let vanilla = game.join("assets");
        std::fs::create_dir_all(vanilla.join("minecraft/textures/block")).unwrap();
        std::fs::create_dir_all(vanilla.join("minecraft/lang")).unwrap();
        image::RgbaImage::from_pixel(16, 16, image::Rgba([1, 2, 3, 255]))
            .save(vanilla.join("minecraft/textures/block/stone.png"))
            .unwrap();
        std::fs::write(
            vanilla.join("minecraft/lang/en_us.json"),
            r#"{"a":"vanilla a","b":"vanilla b"}"#,
        )
        .unwrap();
        std::fs::write(
            vanilla.join("minecraft/sounds.json"),
            r#"{"x":{"sounds":["one"]}}"#,
        )
        .unwrap();

        let packs = repository::folder(&game);
        std::fs::create_dir_all(&packs).unwrap();
        let mut hd = Vec::new();
        image::RgbaImage::from_pixel(64, 64, image::Rgba([9, 9, 9, 255]))
            .write_to(&mut std::io::Cursor::new(&mut hd), image::ImageFormat::Png)
            .unwrap();
        let mut zip =
            zip::ZipWriter::new(std::fs::File::create(packs.join("HD Pack.zip")).unwrap());
        let options = zip::write::SimpleFileOptions::default();
        for (name, body) in [
            (
                "pack.mcmeta",
                &br#"{"pack":{"description":"\u00a7cRed","min_format":104,"max_format":106}}"#[..],
            ),
            ("assets/minecraft/textures/block/stone.png", &hd[..]),
            (
                "assets/minecraft/lang/en_us.json",
                &br#"{"b":"pack b"}"#[..],
            ),
            (
                "assets/minecraft/sounds.json",
                &br#"{"x":{"sounds":["two"]},"y":{"replace":true,"sounds":["three"]}}"#[..],
            ),
        ] {
            zip.start_file(name, options).unwrap();
            zip.write_all(body).unwrap();
        }
        zip.finish().unwrap();

        let available = repository::discover(&game);
        assert_eq!(available.len(), 1);
        assert_eq!(available[0].id, "file/HD Pack.zip");
        assert_eq!(available[0].meta.compatibility(), Compatibility::Compatible);
        let stack = repository::stack(
            &available,
            &["vanilla".into(), "file/HD Pack.zip".into()],
            &[],
        );
        assert_eq!(stack.packs.len(), 1);
        let (png, layer) = stack
            .find(&vanilla, "minecraft", "textures/block/stone.png")
            .unwrap();
        assert_eq!(layer, 1);
        assert_eq!(crate::assets::decode_png(&png).unwrap().width(), 64);
        let langs = stack.find_all(&vanilla, "minecraft", "lang/en_us.json");
        assert_eq!(langs.len(), 2);
        let sounds = stack.find_all(&vanilla, "minecraft", "sounds.json");
        assert_eq!(sounds.len(), 2, "both packs' sounds.json");
        assert!(stack.namespaces(&vanilla).contains("minecraft"));
        std::fs::remove_dir_all(&game).ok();
    }

    /// A folder lists its valid names only and doesn't walk into a link back to itself.
    #[test]
    fn folder_listing_skips_bad_names_and_links() {
        let dir = std::env::temp_dir().join(format!("melon-pack-links-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let pack = folder_pack(
            &dir,
            "p",
            r#"{"pack":{"description":"","pack_format":104}}"#,
            &[
                ("assets/minecraft/texts/a.txt", "a"),
                ("assets/minecraft/texts/Upper.txt", "bad"),
            ],
        );
        let texts = dir.join("p/assets/minecraft/texts");
        #[cfg(windows)]
        let linked = std::os::windows::fs::symlink_dir(&texts, texts.join("loop")).is_ok();
        #[cfg(unix)]
        let linked = std::os::unix::fs::symlink(&texts, texts.join("loop")).is_ok();
        let mut out = BTreeSet::new();
        pack.list("minecraft", "texts", &mut out);
        assert_eq!(out.into_iter().collect::<Vec<_>>(), ["texts/a.txt"]);
        if !linked {
            eprintln!("no symlink made (no permission): only the names were checked");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn stacks_filters_and_overlays() {
        let dir = std::env::temp_dir().join(format!("melon-packs-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let vanilla = dir.join("vanilla");
        for (name, body) in [
            ("minecraft/texts/a.txt", "vanilla a"),
            ("minecraft/texts/b.txt", "vanilla b"),
            ("minecraft/texts/c.txt", "vanilla c"),
        ] {
            let path = join(&vanilla, name);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, body).unwrap();
        }
        let low = folder_pack(
            &dir,
            "low",
            r#"{"pack":{"description":"","min_format":104,"max_format":104},
                "overlays":{"entries":[{"directory":"ov","min_format":104,"max_format":104}]}}"#,
            &[
                ("assets/minecraft/texts/a.txt", "low a"),
                ("ov/assets/minecraft/texts/a.txt", "overlay a"),
                ("assets/minecraft/texts/a.txt.mcmeta", "low meta"),
            ],
        );
        let high = folder_pack(
            &dir,
            "high",
            r#"{"pack":{"description":"","pack_format":104},
                "filter":{"block":[{"path":"^texts/b"}]}}"#,
            &[("assets/minecraft/texts/c.txt", "high c")],
        );
        let stack = ResourceStack {
            packs: vec![low, high],
            vanilla_at: 0,
        };
        let read = |p: &str| {
            stack
                .find(&vanilla, "minecraft", p)
                .map(|(b, layer)| (String::from_utf8(b).unwrap(), layer))
        };
        assert_eq!(read("texts/a.txt"), Some(("overlay a".into(), 1)));
        assert_eq!(read("texts/b.txt"), None, "filtered");
        assert_eq!(read("texts/c.txt"), Some(("high c".into(), 2)));
        assert_eq!(read("../vanilla/minecraft/texts/a.txt"), None);
        assert_eq!(
            stack
                .find_metadata(&vanilla, "minecraft", "texts/a.txt", 1)
                .as_deref(),
            Some(&b"low meta"[..])
        );
        assert_eq!(
            stack.find_metadata(&vanilla, "minecraft", "texts/c.txt", 2),
            None
        );
        assert_eq!(
            stack.find_all(&vanilla, "minecraft", "texts/c.txt").len(),
            2
        );
        assert_eq!(
            stack.find_all(&vanilla, "minecraft", "texts/b.txt").len(),
            0
        );
        let listed: Vec<_> = stack
            .list(&vanilla, "minecraft", "texts")
            .into_iter()
            .collect();
        assert_eq!(listed, ["texts/a.txt", "texts/a.txt.mcmeta", "texts/c.txt"]);
        std::fs::remove_dir_all(&dir).ok();
    }

    /// The Default pack moved above a pack hides that pack's copies, not the ones above it.
    #[test]
    fn vanilla_moved_up_sits_between_packs() {
        let dir = std::env::temp_dir().join(format!("melon-packs-mid-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let vanilla = dir.join("vanilla");
        for (name, body) in [
            ("minecraft/texts/a.txt", "vanilla a"),
            ("minecraft/texts/b.txt", "vanilla b"),
        ] {
            let path = join(&vanilla, name);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, body).unwrap();
        }
        let mcmeta = r#"{"pack":{"description":"","pack_format":104}}"#;
        let low = folder_pack(
            &dir,
            "low",
            mcmeta,
            &[
                ("assets/minecraft/texts/a.txt", "low a"),
                ("assets/minecraft/texts/a.txt.mcmeta", "low meta"),
                ("assets/minecraft/texts/d.txt", "low d"),
            ],
        );
        let high = folder_pack(
            &dir,
            "high",
            mcmeta,
            &[("assets/minecraft/texts/b.txt", "high b")],
        );
        let stack = ResourceStack {
            packs: vec![low, high],
            vanilla_at: 1,
        };
        let read = |p: &str| {
            stack
                .find(&vanilla, "minecraft", p)
                .map(|(b, layer)| (String::from_utf8(b).unwrap(), layer))
        };
        assert_eq!(read("texts/a.txt"), Some(("vanilla a".into(), 0)));
        assert_eq!(read("texts/b.txt"), Some(("high b".into(), 2)));
        assert_eq!(read("texts/d.txt"), Some(("low d".into(), 1)));
        assert!(stack.contains(&vanilla, "minecraft", "texts/d.txt"));
        assert_eq!(
            stack.find_metadata(&vanilla, "minecraft", "texts/a.txt", 0),
            None,
            "the pack below vanilla's file has no say"
        );
        assert_eq!(
            stack.find_all(&vanilla, "minecraft", "texts/a.txt"),
            [b"low a".to_vec(), b"vanilla a".to_vec()]
        );
        let listed: Vec<_> = stack
            .list(&vanilla, "minecraft", "texts")
            .into_iter()
            .collect();
        assert_eq!(
            listed,
            [
                "texts/a.txt",
                "texts/a.txt.mcmeta",
                "texts/b.txt",
                "texts/d.txt"
            ]
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    /// Programmer Art and High Contrast come from `minecraft/resourcepacks`, by bare id, beside
    /// the folder's packs; `options.txt`'s order places vanilla.
    #[test]
    fn builtin_packs_are_listed_and_stacked() {
        use std::io::Write;
        let game = std::env::temp_dir().join(format!("melon-builtin-packs-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&game);
        let root = game.join("assets").join("26.3");
        let builtin = root.join("minecraft").join("resourcepacks");
        std::fs::create_dir_all(&builtin).unwrap();
        let mut zip =
            zip::ZipWriter::new(std::fs::File::create(builtin.join("programmer_art.zip")).unwrap());
        let options = zip::write::SimpleFileOptions::default();
        for (name, body) in [
            (
                "pack.mcmeta",
                &br#"{"pack":{"description":"The classic look of Minecraft","min_format":104,"max_format":105}}"#[..],
            ),
            ("pack.png", &b"icon"[..]),
            ("assets/minecraft/texts/a.txt", &b"programmer a"[..]),
        ] {
            zip.start_file(name, options).unwrap();
            zip.write_all(body).unwrap();
        }
        zip.finish().unwrap();
        let contrast = builtin.join("high_contrast");
        std::fs::create_dir_all(&contrast).unwrap();
        std::fs::write(
            contrast.join("pack.mcmeta"),
            r#"{"pack":{"description":"Enhances the UI contrast of Minecraft","min_format":100,"max_format":105}}"#,
        )
        .unwrap();
        std::fs::write(builtin.join("notes.txt"), "not a pack").unwrap();
        folder_pack(
            &repository::folder(&game),
            "Mine",
            r#"{"pack":{"description":"","pack_format":104}}"#,
            &[],
        );

        let available = repository::available(&root, &game);
        let ids: Vec<&str> = available.iter().map(|p| p.id.as_str()).collect();
        assert_eq!(ids, ["file/Mine", "high_contrast", "programmer_art"]);
        let programmer = &available[2];
        assert_eq!(programmer.source, PackSource::BuiltIn);
        assert_eq!(programmer.meta.compatibility(), Compatibility::Compatible);
        assert_eq!(programmer.icon().as_deref(), Some(&b"icon"[..]));
        assert_eq!(available[0].source, PackSource::Default);
        assert_eq!(
            repository::title_key("programmer_art"),
            Some("resourcePack.programmer_art.name")
        );
        assert_eq!(repository::title_key("file/Mine"), None);

        let stack = repository::stack(
            &available,
            &[
                "programmer_art".into(),
                repository::VANILLA_ID.into(),
                "file/Mine".into(),
            ],
            &[],
        );
        assert_eq!(stack.ids(), ["programmer_art", "file/Mine"]);
        assert_eq!(stack.vanilla_at, 1);
        let bottom = repository::stack(&available, &["programmer_art".into()], &[]);
        assert_eq!(bottom.vanilla_at, 0, "vanilla not listed: at the bottom");
        assert_eq!(
            bottom.find(&root, "minecraft", "texts/a.txt"),
            Some((b"programmer a".to_vec(), 1))
        );
        std::fs::remove_dir_all(&game).ok();
    }

    /// `Options.loadSelectedResourcePacks`: gone and unconfirmed incompatible packs leave the
    /// options; a confirmed one stays, and leaves the incompatible list once it fits again.
    #[test]
    fn startup_drops_gone_and_unconfirmed_incompatible_packs() {
        let dir = std::env::temp_dir().join(format!("melon-load-selected-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let new = r#"{"pack":{"description":"","min_format":104,"max_format":104}}"#;
        let old = r#"{"pack":{"description":"","pack_format":34}}"#;
        let available = [
            folder_pack(&dir, "Fits", new, &[]),
            folder_pack(&dir, "Fixed", new, &[]),
            folder_pack(&dir, "Old", old, &[]),
            folder_pack(&dir, "Confirmed", old, &[]),
        ];
        let mut selected: Vec<String> = [
            repository::VANILLA_ID,
            "Fits",
            "file/Fixed",
            "file/Old",
            "file/Confirmed",
            "file/Gone",
            "file/Fits",
        ]
        .map(str::to_owned)
        .to_vec();
        let mut incompatible = vec!["file/Fixed".to_owned(), "file/Confirmed".to_owned()];
        repository::load_selected(&available, &mut selected, &mut incompatible);
        assert_eq!(
            selected,
            [
                repository::VANILLA_ID,
                "file/Fits",
                "file/Fixed",
                "file/Confirmed"
            ]
        );
        assert_eq!(incompatible, ["file/Confirmed"]);
        std::fs::remove_dir_all(&dir).ok();
    }
}
