//! The shader pack in use: loaded on a worker thread (from the
//! `cache-GL-VK` folder, or translated and compiled into it) while the
//! loading screen shows its progress, then handed to the renderer, which
//! builds its pipelines over the next frames ([`ShaderPacks::built`]
//! with how far it is).

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError, channel};

use melon_render::PackBuild;
use melon_shaderpack::cache;
use melon_shaderpack::discover::{Format, format_of};
use melon_shaderpack::ir::CompiledPack;
use melon_shaderpack::load::{Progress, compile};
use melon_shaderpack::options::read_values;
use melon_shaderpack::pack::ShaderPack;

/// The packs' cache: `<home>/cache/cache-GL-VK`.
pub(super) fn cache_root() -> PathBuf {
    melon_base::home::dir().join("cache").join("cache-GL-VK")
}

/// A load on its way.
struct Loading {
    name: String,
    progress: Arc<Progress>,
    done: Receiver<anyhow::Result<CompiledPack>>,
}

/// The pack running, and the one loading.
#[derive(Default)]
pub(super) struct ShaderPacks {
    /// Its name and compiled form.
    active: Option<(String, Arc<CompiledPack>)>,
    loading: Option<Loading>,
    building: Option<Building>,
}

/// A load the worker finished, its pipelines being built.
struct Building {
    name: String,
    pack: Arc<CompiledPack>,
    progress: Arc<Progress>,
    /// The compile's steps, before the pipelines'.
    compiled: usize,
}

impl ShaderPacks {
    /// The running pack's name.
    pub(super) fn active_name(&self) -> Option<&str> {
        self.active.as_ref().map(|(name, _)| name.as_str())
    }

    /// Whether a pack is compiling or its pipelines are being built.
    pub(super) fn is_loading(&self) -> bool {
        self.loading.is_some() || self.building.is_some()
    }

    /// Whether the renderer is building a pack's pipelines.
    pub(super) fn is_building(&self) -> bool {
        self.building.is_some()
    }

    /// Starts loading `name` from `folder` (`shaderpacks/`); its progress,
    /// for the loading screen. A load already running is dropped.
    pub(super) fn start(
        &mut self,
        name: &str,
        folder: &Path,
        aperture: bool,
        cache: PathBuf,
    ) -> Arc<Progress> {
        let progress = Arc::new(Progress::default());
        let (send, done) = channel();
        let path = folder.join(name);
        let values_file = folder.join(format!("{name}.txt"));
        let worker = Arc::clone(&progress);
        let spawned = std::thread::Builder::new()
            .name("shaderpack".into())
            .spawn(move || {
                let _ = send.send(load(&path, &values_file, (aperture, &cache), &worker));
            });
        if let Err(e) = spawned {
            progress.finish(Err(format!("no worker thread: {e}")));
        }
        self.building = None;
        self.loading = Some(Loading {
            name: name.to_owned(),
            progress: Arc::clone(&progress),
            done,
        });
        progress
    }

    /// Takes a load the worker finished: the pack it brought, for the
    /// renderer to build ([`Self::built`]); `None` while it runs or when
    /// it failed (the loading screen reads why from the progress).
    pub(super) fn poll(&mut self) -> Option<Arc<CompiledPack>> {
        let loading = self.loading.as_ref()?;
        let result = match loading.done.try_recv() {
            Ok(result) => result,
            Err(TryRecvError::Empty) => return None,
            Err(TryRecvError::Disconnected) => Err(anyhow::anyhow!("the loader stopped")),
        };
        let loading = self.loading.take()?;
        match result {
            Ok(pack) => {
                let pack = Arc::new(pack);
                loading.progress.set("Building the pipelines");
                self.building = Some(Building {
                    name: loading.name,
                    pack: Arc::clone(&pack),
                    compiled: loading.progress.counts().1,
                    progress: loading.progress,
                });
                Some(pack)
            }
            Err(e) => {
                melon_base::warn!("Shader pack {} not loaded: {e:#}", loading.name);
                loading.progress.finish(Err(format!("{e:#}")));
                None
            }
        }
    }

    /// How far the renderer built the pack's pipelines: on the bar, and
    /// with all of them the pack runs; an error ends the load.
    pub(super) fn built(&mut self, result: anyhow::Result<PackBuild>) {
        let Some(building) = self.building.as_ref() else {
            return;
        };
        let done = match result {
            Ok(b) => {
                let base = building.compiled;
                building.progress.set_counts(base + b.built, base + b.total);
                if !b.done() {
                    return;
                }
                Ok(())
            }
            Err(e) => Err(e),
        };
        let Some(building) = self.building.take() else {
            return;
        };
        match done {
            Ok(()) => {
                melon_base::info!(
                    "Shader pack {}: {} programs",
                    building.name,
                    building.pack.programs.len()
                );
                self.active = Some((building.name, building.pack));
                building.progress.finish(Ok(()));
            }
            Err(e) => {
                melon_base::warn!("Shader pack {} not built: {e:#}", building.name);
                self.active = None;
                building.progress.finish(Err(format!("{e:#}")));
            }
        }
    }

    /// No pack any more.
    pub(super) fn clear(&mut self) {
        self.active = None;
        self.loading = None;
        self.building = None;
    }
}

/// Reads, translates and compiles the pack at `path` under the values in
/// `values_file`, or takes it from the cache.
fn load(
    path: &Path,
    values_file: &Path,
    (aperture, root): (bool, &Path),
    progress: &Progress,
) -> anyhow::Result<CompiledPack> {
    progress.set("Reading the pack");
    let pack = ShaderPack::open(path)?;
    match format_of(&pack.source) {
        Some(Format::OptiFine) => {}
        Some(Format::Aperture) if !aperture => {
            anyhow::bail!("an Aperture pack: turn on Aperture (experimental) first")
        }
        Some(Format::Aperture) => anyhow::bail!("Aperture packs can't be loaded yet"),
        None => anyhow::bail!("no shader programs found"),
    }
    let values = std::fs::read_to_string(values_file)
        .map(|t| read_values(&t))
        .unwrap_or_default();
    let geometry = melon_render::pack_geometry();
    let (hash, key) = (
        cache::pack_hash(&pack.source),
        cache::variant_key(&values, &geometry),
    );
    if let Some(cached) = cache::load(root, &hash, &key) {
        progress.set("From the cache");
        return Ok(cached);
    }
    let compiled = compile(&pack, &values, &geometry, progress)?;
    if let Err(e) = cache::store(root, &hash, &key, &compiled) {
        melon_base::warn!("Shader pack not cached: {e:#}");
    }
    Ok(compiled)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Polls until the load ends, and takes the pack as built.
    fn wait(packs: &mut ShaderPacks) -> Option<Arc<CompiledPack>> {
        for _ in 0..500 {
            if !packs.is_loading() {
                return None;
            }
            if let Some(pack) = packs.poll() {
                assert!(packs.is_building());
                packs.built(Ok(PackBuild { built: 1, total: 1 }));
                assert!(!packs.is_loading());
                return Some(pack);
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        panic!("the load didn't end");
    }

    #[test]
    fn a_pack_loads_then_comes_from_the_cache_and_a_broken_one_fails() {
        let dir = std::env::temp_dir().join(format!("melon-app-shaderpack-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let pack = dir.join("shaderpacks").join("Good");
        std::fs::create_dir_all(pack.join("shaders")).unwrap();
        std::fs::write(
            pack.join("shaders/final.vsh"),
            "#version 120\nvarying vec2 uv;\nvoid main() { gl_Position = ftransform(); uv = gl_MultiTexCoord0.xy; }\n",
        )
        .unwrap();
        std::fs::write(
            pack.join("shaders/final.fsh"),
            "#version 120\nuniform sampler2D colortex0;\nvarying vec2 uv;\nvoid main() { gl_FragColor = texture2D(colortex0, uv); }\n",
        )
        .unwrap();
        let broken = dir.join("shaderpacks").join("Broken");
        std::fs::create_dir_all(broken.join("shaders")).unwrap();
        std::fs::write(
            broken.join("shaders/final.vsh"),
            "#version 120\nvoid main() { nope(); }\n",
        )
        .unwrap();
        std::fs::write(
            broken.join("shaders/final.fsh"),
            "#version 120\nvoid main() {}\n",
        )
        .unwrap();
        let folder = dir.join("shaderpacks");
        let cache = dir.join("cache-GL-VK");

        let mut packs = ShaderPacks::default();
        let progress = packs.start("Good", &folder, false, cache.clone());
        assert!(wait(&mut packs).is_some());
        assert_eq!(progress.outcome(), Some(Ok(())));
        assert!(cache.exists());
        let again = packs.start("Good", &folder, false, cache.clone());
        assert!(wait(&mut packs).is_some());
        assert_eq!(again.counts(), (1, 1), "from the cache: nothing compiled");

        let failed = packs.start("Broken", &folder, false, cache);
        assert!(wait(&mut packs).is_none());
        assert!(matches!(failed.outcome(), Some(Err(e)) if e.contains("nope")));
        packs.clear();
        assert!(!packs.is_loading());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
