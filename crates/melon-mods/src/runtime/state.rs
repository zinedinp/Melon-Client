//! What one module's store holds: its mod, its rights, WASI and the shared state.

use std::path::PathBuf;
use std::sync::Arc;

use wasmtime::StoreLimits;
use wasmtime::component::ResourceTable;
use wasmtime_wasi::{WasiCtx, WasiCtxView, WasiView};

use crate::shared::Shared;

/// A client module to load, as the main thread found it.
#[derive(Clone, Debug)]
pub(crate) struct ModuleSpec {
    /// The mod's id.
    pub id: String,
    /// The module's name in `[provides.modules] client`.
    pub name: String,
    /// Its component (`.wasm`) or native library.
    pub path: PathBuf,
    pub kind: pumpkin_mod::ModuleKind,
    pub permissions: Vec<String>,
    /// `config/<id>/`, the module's `data` directory.
    pub data_dir: PathBuf,
    /// The extracted mod's folder, with its `config.toml`.
    pub mod_dir: PathBuf,
    /// The game folder, whose `config/<id>.toml` holds the mod's values.
    pub game_dir: PathBuf,
}

impl ModuleSpec {
    /// Whether the module may run on a server that is not the player's own:
    /// its mod asks for `server.remote`.
    pub(crate) fn allowed_remote(&self) -> bool {
        self.permissions.iter().any(|p| p == "server.remote")
    }
}

pub(crate) struct HostState {
    /// The module's index, which owns its panels and fields.
    pub module: usize,
    pub id: String,
    pub permissions: Vec<String>,
    pub mod_dir: PathBuf,
    pub game_dir: PathBuf,
    pub shared: Arc<Shared>,
    /// The extracted mods, for `mods.data`.
    pub extracted: Arc<[PathBuf]>,
    pub wasi: WasiCtx,
    pub table: ResourceTable,
    pub limits: StoreLimits,
}

impl HostState {
    /// Whether the manifest grants `permission`.
    pub(crate) fn may(&self, permission: &str) -> bool {
        self.permissions.iter().any(|p| p == permission)
    }

    /// `Err` naming the missing permission, unless granted.
    pub(crate) fn require(&self, permission: &str) -> Result<(), String> {
        if self.may(permission) {
            Ok(())
        } else {
            Err(format!(
                "mod '{}' lacks the `{permission}` permission in melon-mod.toml",
                self.id
            ))
        }
    }
}

#[cfg(test)]
impl HostState {
    /// The state of module 0 of mod `id`, granted `permissions`, outside a store.
    pub(crate) fn for_test(id: &str, permissions: &[&str], shared: Arc<Shared>) -> Self {
        let scratch = std::env::temp_dir().join(format!("melon-mods-state-{id}"));
        Self {
            module: 0,
            id: id.to_owned(),
            permissions: permissions.iter().map(|p| (*p).to_owned()).collect(),
            mod_dir: scratch.clone(),
            game_dir: scratch,
            shared,
            extracted: Arc::from([]),
            wasi: wasmtime_wasi::WasiCtxBuilder::new().build(),
            table: ResourceTable::new(),
            limits: wasmtime::StoreLimitsBuilder::new().build(),
        }
    }
}

impl WasiView for HostState {
    fn ctx(&mut self) -> WasiCtxView<'_> {
        WasiCtxView {
            ctx: &mut self.wasi,
            table: &mut self.table,
        }
    }
}
