//! Loads modules and checks what they show: BEI's item list beside an open
//! inventory (from the sibling `bei` checkout), and the test module of
//! `tests/client_fixture` as a component and as a native library. A test
//! whose module is not built is skipped with a note.

use std::path::PathBuf;
use std::sync::Arc;

use super::state::ModuleSpec;
use crate::bindings::events::Event;
use crate::bindings::menu::MenuInfo;
use crate::bindings::types::{Rect, Size};
use crate::shared::{Shared, lock};

/// The `bei` mod's folder, as the packer leaves it.
fn bei_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../bei/bei")
}

fn inventory() -> MenuInfo {
    let rect = |x, y, width, height| Rect {
        x,
        y,
        width,
        height,
    };
    MenuInfo {
        kind: "minecraft:inventory".to_owned(),
        title: "Crafting".to_owned(),
        container: 0,
        slot_count: 46,
        rect: rect(152.0, 77.0, 176.0, 166.0),
        screen: Size {
            width: 480.0,
            height: 320.0,
        },
        gui_scale: 2,
        left: rect(0.0, 0.0, 152.0, 320.0),
        right: rect(328.0, 0.0, 152.0, 320.0),
        typing: false,
    }
}

#[test]
fn bei_shows_its_list_beside_the_inventory() {
    let dir = bei_dir();
    let wasm = dir.join("modules/client/bei.wasm");
    if !wasm.is_file() {
        eprintln!("skipped: {} not built", wasm.display());
        return;
    }
    let scratch = std::env::temp_dir().join("melon-mods-bei-test");
    let spec = ModuleSpec {
        id: "bei".to_owned(),
        name: "bei".to_owned(),
        path: wasm,
        kind: pumpkin_mod::ModuleKind::Wasm,
        permissions: vec!["fs.read.data".to_owned(), "fs.write.data".to_owned()],
        data_dir: scratch.join("config/bei"),
        mod_dir: dir.clone(),
        game_dir: scratch.clone(),
    };
    // As in a world: no menu at `init`, the inventory opens later.
    let shared = Arc::new(Shared::default());
    let extracted: Arc<[PathBuf]> = Arc::from([dir]);
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let engine = super::engine(&scratch.join("cache")).unwrap();
    let linker = super::linker(&engine).unwrap();
    // No epoch ticker: the calls can't time out here.
    runtime.block_on(async {
        let mut loaded = super::load(&engine, &linker, (0, &spec), &shared, &extracted)
            .await
            .unwrap();
        loaded.init().await.unwrap();
        shared.snapshot.write().unwrap().menu = Some(inventory());
        loaded
            .handle(vec![Event::Menu(inventory()), Event::Tick])
            .await
            .unwrap();
    });
    let panels = lock(&shared.panels);
    let layers = panels.0.first().expect("no panels set");
    let beside = layers[0].as_ref().expect("no panel beside the menu");
    assert!(!beside.ops.is_empty(), "the list draws nothing");
    assert!(!beside.regions.is_empty(), "the list takes no clicks");
}

/// The test module of `tests/client_fixture` (`build.sh` builds it), as
/// `kind`; `None`, with a note, when that build is missing.
fn fixture(kind: pumpkin_mod::ModuleKind) -> Option<PathBuf> {
    let target = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/client_fixture/target");
    let path = match kind {
        pumpkin_mod::ModuleKind::Wasm => target.join("wasm32-wasip3/release/hello.wasm"),
        pumpkin_mod::ModuleKind::Native => target.join(format!(
            "release/{}hello{}",
            std::env::consts::DLL_PREFIX,
            std::env::consts::DLL_SUFFIX
        )),
    };
    if path.is_file() {
        Some(path)
    } else {
        eprintln!("skipped: {} not built", path.display());
        None
    }
}

/// Loads the test module as `kind`, ticks it once and checks its panel.
fn fixture_shows_its_panel(kind: pumpkin_mod::ModuleKind) {
    let Some(path) = fixture(kind) else {
        return;
    };
    let scratch = std::env::temp_dir().join(format!("melon-mods-hello-{}", kind.name()));
    let spec = ModuleSpec {
        id: "hello".to_owned(),
        name: "hello".to_owned(),
        path,
        kind,
        permissions: Vec::new(),
        data_dir: scratch.join("config/hello"),
        mod_dir: scratch.clone(),
        game_dir: scratch.clone(),
    };
    let shared = Arc::new(Shared::default());
    let extracted: Arc<[PathBuf]> = Arc::from([]);
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let engine = super::engine(&scratch.join("cache")).unwrap();
    let linker = super::linker(&engine).unwrap();
    runtime.block_on(async {
        let mut loaded = super::load(&engine, &linker, (0, &spec), &shared, &extracted)
            .await
            .unwrap();
        loaded.init().await.unwrap();
        loaded.handle(vec![Event::Tick]).await.unwrap();
    });
    let panels = lock(&shared.panels);
    let layers = panels.0.first().expect("no panels set");
    let beside = layers[0].as_ref().expect("no panel beside the menu");
    assert!(!beside.ops.is_empty(), "the panel draws nothing");
}

#[test]
fn wasm_module_shows_its_panel() {
    fixture_shows_its_panel(pumpkin_mod::ModuleKind::Wasm);
}

#[test]
fn native_module_shows_its_panel() {
    fixture_shows_its_panel(pumpkin_mod::ModuleKind::Native);
}
