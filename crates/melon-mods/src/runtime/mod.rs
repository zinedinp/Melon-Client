//! The modules' engine and stores, run on one thread of their own.

pub(crate) mod state;
#[cfg(test)]
mod tests;
mod worker;

use std::path::Path;
use std::sync::Arc;

use wasmtime::component::{Component, HasSelf, Linker};
use wasmtime::error::Context as _;
use wasmtime::{AsContextMut, Cache, CacheConfig, Engine, Store, StoreLimitsBuilder};
use wasmtime_wasi::{FsPerms, WasiCtxBuilder};

use crate::bindings::{Module, ModulePre, native};
use crate::shared::Shared;
use state::{HostState, ModuleSpec};

pub(crate) use worker::{Job, Worker};

/// The most memory one module may grow to.
const MEMORY_LIMIT: usize = 256 << 20;
/// The epoch ticks every this many milliseconds: the deadlines' grain. They
/// are seconds long, so a coarse tick keeps the thread asleep most of the time.
const EPOCH_MILLIS: u64 = 50;
/// Ticks `init` may run before the module counts as hung: 10 s.
const INIT_TICKS: u64 = 10_000 / EPOCH_MILLIS;
/// Ticks one `handle` may run: 2 s.
const HANDLE_TICKS: u64 = 2_000 / EPOCH_MILLIS;

/// Pumpkin's engine setup (`new_engine`), with epoch interruption so a hung
/// module can be stopped. Compiled code is cached under `cache_dir`.
fn engine(cache_dir: &Path) -> wasmtime::Result<Engine> {
    let mut config = wasmtime::Config::new();
    config.wasm_component_model(true);
    config.wasm_component_model_async(true);
    config.concurrency_support(true);
    config.epoch_interruption(true);
    let mut cache = CacheConfig::new();
    cache.with_directory(cache_dir);
    config.cache(Some(Cache::new(cache)?));
    config.gc_support(true);
    config.wasm_gc(true);
    config.wasm_exceptions(true);
    config.wasm_function_references(true);
    Engine::new(&config)
}

fn linker(engine: &Engine) -> wasmtime::Result<Linker<HostState>> {
    let mut linker = Linker::<HostState>::new(engine);
    wasmtime_wasi::p2::add_to_linker_async(&mut linker)?;
    wasmtime_wasi::p3::add_to_linker(&mut linker)?;
    Module::add_to_linker::<_, HasSelf<_>>(&mut linker, |state: &mut HostState| state)?;
    Ok(linker)
}

/// A module's exports.
enum Exports {
    Wasm(Module),
    /// A native library, called on the store like a component. Native code
    /// has no epoch deadline: it can't be stopped once it hangs.
    Native(native::Module),
}

/// One running module.
pub(crate) struct Loaded {
    pub spec: ModuleSpec,
    pub store: Store<HostState>,
    exports: Exports,
}

/// Compiles and instantiates `spec`, or loads its native library; `init` is
/// the caller's.
async fn load(
    engine: &Engine,
    linker: &Linker<HostState>,
    (index, spec): (usize, &ModuleSpec),
    shared: &Arc<Shared>,
    extracted: &Arc<[std::path::PathBuf]>,
) -> wasmtime::Result<Loaded> {
    let mut wasi = WasiCtxBuilder::new();
    wasi.inherit_stdout().inherit_stderr();
    let may = |p: &str| spec.permissions.iter().any(|q| q == p);
    let (read, write) = (may("fs.read.data"), may("fs.write.data"));
    if read || write {
        std::fs::create_dir_all(&spec.data_dir)
            .with_context(|| format!("creating {}", spec.data_dir.display()))?;
        let perms = if write {
            FsPerms::ReadWrite
        } else {
            FsPerms::ReadOnly
        };
        wasi.preopened_dir(&spec.data_dir, "data", perms)?;
    }
    let state = HostState {
        module: index,
        id: spec.id.clone(),
        permissions: spec.permissions.clone(),
        mod_dir: spec.mod_dir.clone(),
        game_dir: spec.game_dir.clone(),
        shared: shared.clone(),
        extracted: extracted.clone(),
        wasi: wasi.build(),
        table: wasmtime::component::ResourceTable::new(),
        limits: StoreLimitsBuilder::new().memory_size(MEMORY_LIMIT).build(),
    };
    let mut store = Store::new(engine, state);
    let exports = match spec.kind {
        pumpkin_mod::ModuleKind::Wasm => {
            let component = Component::from_file(engine, &spec.path)
                .with_context(|| format!("compiling {}", spec.path.display()))?;
            let pre = ModulePre::new(linker.instantiate_pre(&component)?)?;
            store.limiter(|state| &mut state.limits);
            store.epoch_deadline_trap();
            store.set_epoch_deadline(INIT_TICKS);
            Exports::Wasm(pre.instantiate_async(&mut store).await?)
        }
        // SAFETY: the library is a module of a mod the player enabled; it
        // is checked against the world's WIT before any of its code runs.
        pumpkin_mod::ModuleKind::Native => Exports::Native(
            unsafe { native::Module::new(&spec.path) }
                .with_context(|| format!("loading {}", spec.path.display()))?,
        ),
    };
    Ok(Loaded {
        spec: spec.clone(),
        store,
        exports,
    })
}

impl Loaded {
    /// `lifecycle.init`.
    async fn init(&mut self) -> wasmtime::Result<()> {
        let module = match &self.exports {
            Exports::Wasm(module) => module,
            Exports::Native(library) => {
                return library
                    .call_init(self.store.as_context_mut())?
                    .map_err(wasmtime::Error::msg);
            }
        };
        self.store.set_epoch_deadline(INIT_TICKS);
        self.store
            .run_concurrent(async |accessor| {
                module
                    .mod_client_module_lifecycle()
                    .call_init(accessor)
                    .await
            })
            .await??
            .map_err(wasmtime::Error::msg)
    }

    /// `lifecycle.handle`.
    async fn handle(
        &mut self,
        events: Vec<crate::bindings::events::Event>,
    ) -> wasmtime::Result<()> {
        let module = match &self.exports {
            Exports::Wasm(module) => module,
            Exports::Native(library) => {
                return library.call_handle(self.store.as_context_mut(), &events);
            }
        };
        self.store.set_epoch_deadline(HANDLE_TICKS);
        self.store
            .run_concurrent(async |accessor| {
                module
                    .mod_client_module_lifecycle()
                    .call_handle(accessor, events)
                    .await
            })
            .await?
    }
}
