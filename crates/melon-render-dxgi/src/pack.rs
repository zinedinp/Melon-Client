//! Pack shaders on Direct3D: the packs' SPIR-V becomes the version's
//! bytecode ([`Code`]) when a pipeline is made, by SPIRV-Cross and DXC or
//! Windows' own compiler. Their DLLs are loaded for the first shader the
//! disk doesn't have yet (`<home>/cache/cache-GL-VK/dxil` and `dxbc`).

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock, PoisonError};

use majestix_core::desc::Constant;
use majestix_core::translate;
use majestix_hlsl::flat::Flat;
use majestix_hlsl::library::Library;
use majestix_hlsl::{Error, Model, Stage, is_container};
use melon_render::platform::PackStage;
use sha1::{Digest as _, Sha1};

/// Bumped whenever the translation's output changes.
const TRANSLATOR_VERSION: u32 = 1;
/// The files kept; what is older goes at the next start.
const KEEP: usize = 4096;

/// The bytecode a version of Direct3D takes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Code {
    /// Direct3D 12's, for a shader model.
    Dxil(Model),
    /// Direct3D 11's with its registers, as [`Flat::seal`] writes both.
    Dxbc,
}

impl Code {
    const fn model(self) -> Model {
        match self {
            Self::Dxil(model) => model,
            Self::Dxbc => Model::FLAT,
        }
    }

    /// The folder it is kept in and its files' extension.
    const fn name(self) -> &'static str {
        match self {
            Self::Dxil(_) => "dxil",
            Self::Dxbc => "dxbc",
        }
    }

    /// Whether `bytes` are a whole file of it.
    fn is_whole(self, bytes: &[u8]) -> bool {
        match self {
            Self::Dxil(_) => is_container(bytes),
            Self::Dxbc => Flat::open(bytes).is_ok(),
        }
    }

    fn translate(self, words: &[u32], stage: Stage) -> Result<Vec<u8>, Error> {
        let library = self.library()?;
        match self {
            Self::Dxil(model) => library.build_for(words, stage, model),
            Self::Dxbc => Ok(library.build_flat(words, stage)?.seal()),
        }
    }

    /// The translators, from beside the client or a Vulkan SDK; the reason
    /// they are missing is kept as well.
    fn library(self) -> Result<Library, Error> {
        type Loaded = OnceLock<Result<Library, Error>>;
        static DXIL: Loaded = OnceLock::new();
        static DXBC: Loaded = OnceLock::new();
        let (kept, load): (_, fn(Option<&Path>) -> _) = match self {
            Self::Dxil(_) => (&DXIL, Library::load),
            Self::Dxbc => (&DXBC, Library::load_flat),
        };
        kept.get_or_init(|| {
            load(None).or_else(|missing| {
                let sdk = std::env::var_os("VULKAN_SDK").ok_or(missing)?;
                load(Some(&Path::new(&sdk).join("Bin")))
            })
            .map_err(|e| match e {
                Error::Missing { what, why } => Error::Missing {
                    what,
                    why: format!(
                        "{} (DirectX needs it for shader packs: put it beside melon.exe or install the Vulkan SDK)",
                        why.trim_end()
                    ),
                },
                e => e,
            })
        })
        .clone()
    }

    /// Beside the packs' SPIR-V, so clearing their cache clears both.
    fn cache_dir(self) -> &'static Path {
        static DXIL: OnceLock<PathBuf> = OnceLock::new();
        static DXBC: OnceLock<PathBuf> = OnceLock::new();
        let kept = match self {
            Self::Dxil(_) => &DXIL,
            Self::Dxbc => &DXBC,
        };
        kept.get_or_init(|| {
            let dir = melon_base::home::dir()
                .join("cache")
                .join("cache-GL-VK")
                .join(self.name());
            trim(&dir, KEEP);
            dir
        })
    }
}

/// A pack shader's stage as SPIR-V.
pub struct SpirvSource {
    words: Vec<u32>,
    stage: Stage,
}

impl SpirvSource {
    /// `None` when `words` aren't SPIR-V of a stage packs have.
    #[must_use]
    pub fn new(words: Vec<u32>) -> Option<Self> {
        let stage = match translate::execution_model(&words)? {
            0 => Stage::Vertex,
            4 => Stage::Fragment,
            5 => Stage::Compute,
            _ => return None,
        };
        Some(Self { words, stage })
    }

    /// The name of the file that holds this build.
    fn name(&self, constants: &[(u32, Constant)], code: Code) -> String {
        let mut hasher = Sha1::new();
        hasher.update(TRANSLATOR_VERSION.to_le_bytes());
        hasher.update(code.model().profile(self.stage).as_bytes());
        for (id, value) in constants {
            hasher.update(id.to_le_bytes());
            hasher.update(value.bits().to_le_bytes());
        }
        // Apart from the constants whatever their count.
        hasher.update(constants.len().to_le_bytes());
        for word in &self.words {
            hasher.update(word.to_le_bytes());
        }
        let hash = hasher.finalize();
        let mut name = hash.iter().fold(String::new(), |mut name, byte| {
            use std::fmt::Write as _;
            let _ = write!(name, "{byte:02x}");
            name
        });
        name.push('.');
        name.push_str(code.name());
        name
    }

    /// The stage as `code` with `constants`, `(constant_id, value)`: from disk,
    /// else translated and kept there.
    ///
    /// # Errors
    ///
    /// What a compiler said, or which library is missing.
    pub fn build(&self, constants: &[(u32, Constant)], code: Code) -> Result<Vec<u8>, Error> {
        let name = self.name(constants, code);
        let path = code.cache_dir().join(&name);
        let _claim = Claim::take(name);
        if let Some(kept) = std::fs::read(&path).ok().filter(|b| code.is_whole(b)) {
            return Ok(kept);
        }
        let words = translate::specialize(&self.words, constants);
        let built = code.translate(&words, self.stage)?;
        if let Err(e) = write(&path, &built) {
            melon_base::warn!("renderer: {} not saved: {e}", path.display());
        }
        Ok(built)
    }
}

/// Writes `data` beside `path` first, so a crash midway leaves the old file.
///
/// # Errors
///
/// When the folder or the file can't be written.
pub fn write(path: &Path, data: &[u8]) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let partial = path.with_extension("part");
    std::fs::write(&partial, data)?;
    std::fs::rename(&partial, path)
}

/// The builds under way, by name.
static CLAIMED: Mutex<Option<HashSet<String>>> = Mutex::new(None);
static RELEASED: Condvar = Condvar::new();

/// One build under way: a second thread that wants the same waits for it,
/// and then finds it on disk.
struct Claim(String);

impl Claim {
    fn take(name: String) -> Self {
        let mut claimed = CLAIMED.lock().unwrap_or_else(PoisonError::into_inner);
        while !claimed.get_or_insert_default().insert(name.clone()) {
            claimed = RELEASED
                .wait(claimed)
                .unwrap_or_else(PoisonError::into_inner);
        }
        Self(name)
    }
}

impl Drop for Claim {
    fn drop(&mut self) {
        let mut claimed = CLAIMED.lock().unwrap_or_else(PoisonError::into_inner);
        claimed.get_or_insert_default().remove(&self.0);
        RELEASED.notify_all();
    }
}

/// Translates `stages` as `code` on threads of their own, all cores but
/// the frame's; the pipelines made meanwhile take what is done and wait for
/// what is under way. Those for a pack given before stop.
pub fn translate_ahead(stages: Vec<PackStage>, code: Code) {
    static PACK: AtomicUsize = AtomicUsize::new(0);
    let pack = PACK.fetch_add(1, Ordering::Relaxed) + 1;
    let threads = std::thread::available_parallelism().map_or(1, usize::from);
    let work = Arc::new((stages, AtomicUsize::new(0)));
    for _ in 0..threads.saturating_sub(1).clamp(1, work.0.len().max(1)) {
        let work = Arc::clone(&work);
        let spawned = std::thread::Builder::new()
            .name("pack-hlsl".to_owned())
            .spawn(move || {
                melon_base::platform::lower_thread_priority();
                let (stages, next) = &*work;
                while let Some(stage) = stages.get(next.fetch_add(1, Ordering::Relaxed)) {
                    if PACK.load(Ordering::Relaxed) != pack {
                        return;
                    }
                    let source = SpirvSource::new(stage.words.clone());
                    // Told where the pipeline is made; without the
                    // translators nothing more comes of it.
                    if let Some(Err(Error::Missing { .. })) =
                        source.map(|s| s.build(&stage.constants, code))
                    {
                        return;
                    }
                }
            });
        if spawned.is_err() {
            return;
        }
    }
}

/// Deletes the oldest files of `dir` past `keep`.
fn trim(dir: &Path, keep: usize) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut files: Vec<_> = entries
        .flatten()
        .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
        .collect();
    if files.len() <= keep {
        return;
    }
    files.sort_unstable();
    for (_, path) in &files[..files.len() - keep] {
        let _ = std::fs::remove_file(path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(model: u32) -> Vec<u32> {
        vec![
            0x0723_0203,
            0x0001_0000,
            0,
            100,
            0,
            (4 << 16) | 15,
            model,
            1,
            0,
        ]
    }

    #[test]
    fn a_build_is_named_after_all_that_decides_it() {
        let source = SpirvSource::new(words(4)).expect("a fragment shader");
        assert_eq!(source.stage, Stage::Fragment);
        let floor = Code::Dxil(Model::FLOOR);
        let plain = source.name(&[], floor);
        assert_eq!(plain, source.name(&[], floor));
        let newer = Code::Dxil(Model::DRAW_PARAMETERS);
        assert_ne!(plain, source.name(&[], newer));
        assert_ne!(plain, source.name(&[], Code::Dxbc));
        let half = source.name(&[(0, Constant::Float(0.5))], floor);
        assert_ne!(plain, half);
        assert_ne!(half, source.name(&[(1, Constant::Float(0.5))], floor));
        assert_ne!(half, source.name(&[(0, Constant::Float(0.1))], floor));
    }

    #[test]
    fn a_build_is_claimed_once_at_a_time() {
        let first = Claim::take("test-claim".to_owned());
        let other = std::thread::spawn(|| drop(Claim::take("test-claim".to_owned())));
        std::thread::sleep(std::time::Duration::from_millis(30));
        assert!(!other.is_finished());
        drop(first);
        other.join().expect("released");
    }

    #[test]
    fn other_words_are_refused() {
        assert!(SpirvSource::new(Vec::new()).is_none());
        // A geometry shader.
        assert!(SpirvSource::new(words(3)).is_none());
    }

    #[test]
    fn the_oldest_files_go() {
        let dir = std::env::temp_dir().join(format!("melon-dxil-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("a folder");
        let old = std::time::SystemTime::UNIX_EPOCH;
        for (i, name) in ["a", "b", "c"].iter().enumerate() {
            let file = std::fs::File::create(dir.join(name)).expect("a file");
            let age = std::time::Duration::from_secs(1000 * (i as u64 + 1));
            file.set_modified(old + age).expect("its time");
        }
        trim(&dir, 2);
        let left = ["a", "b", "c"].map(|n| dir.join(n).exists());
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(left, [false, true, true]);
    }
}
