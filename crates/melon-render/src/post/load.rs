//! Reading the chains a game uses from the resource packs.

use std::collections::HashMap;
use std::path::Path;

use super::config::{Config, ENTITY_OUTLINE, Input, MAIN, Pass};
use super::gpu::ChainSource;
use super::shader::{self, Build, Compiled};
use majestix_core::backend::Backend;

/// The chains, and the outline blit's shaders.
pub type Loaded<B> = (Vec<ChainSource<B>>, Option<Compiled<B>>);

/// The chain `GameRenderer` asks for every frame with a player.
pub const END_OF_FRAME: &str = "minecraft:end_of_frame";

/// Every chain the packs have (`post_effect/*.json` in any namespace) that can be used, and
/// the outline blit's shaders. Servers name the ones to run (`ClientboundPostEffectsPacket`),
/// so none is left out.
pub fn load<B: Backend>(assets_root: &Path, build: Build<B>) -> Loaded<B> {
    let stack = melon_assets::assets::packs::active();
    let mut chains = Vec::new();
    for namespace in stack.namespaces(assets_root) {
        for path in stack.list(assets_root, &namespace, "post_effect") {
            let Some(name) = path
                .strip_prefix("post_effect/")
                .and_then(|p| p.strip_suffix(".json"))
            else {
                continue;
            };
            let id = format!("{namespace}:{name}");
            match load_one(assets_root, &id, build) {
                Ok(Some(chain)) => chains.push(chain),
                Ok(None) => {}
                Err(e) => melon_base::warn!("Post effect {id}: {e:#}"),
            }
        }
    }
    (chains, blit(assets_root, build))
}

fn load_one<B: Backend>(
    assets_root: &Path,
    id: &str,
    build: Build<B>,
) -> anyhow::Result<Option<ChainSource<B>>> {
    let (namespace, name) = id.split_once(':').unwrap_or(("minecraft", id));
    let file = format!("post_effect/{name}.json");
    let Some((bytes, layer)) =
        melon_assets::assets::packs::active().find(assets_root, namespace, &file)
    else {
        return Ok(None);
    };
    let json: serde_json::Value =
        serde_json::from_slice(melon_assets::assets::packs::meta::strip_bom(&bytes))?;
    let config = Config::parse(&json).map_err(|e| anyhow::anyhow!("{e}"))?;
    let allowed: &[&str] = if id == ENTITY_OUTLINE_CHAIN {
        &[MAIN, ENTITY_OUTLINE]
    } else {
        &[MAIN]
    };
    config
        .validate(allowed)
        .map_err(|e| anyhow::anyhow!("{e}"))?;
    let mut shaders = Vec::new();
    let mut textures = HashMap::new();
    for pass in &config.passes {
        shaders.push(shader::compile(assets_root, pass, build)?);
        for input in &pass.inputs {
            if let Input::Texture { location, .. } = input
                && !textures.contains_key(location)
            {
                let path = location.replacen(':', ":effect/", 1);
                if let Some(image) = melon_assets::assets::texture_image(assets_root, &path) {
                    textures.insert(location.clone(), image);
                } else {
                    melon_base::warn!("Post effect {id}: texture {location} missing");
                }
            }
        }
    }
    let from_pack = layer > 0 || shaders_from_pack(assets_root, &config.passes);
    Ok(Some(ChainSource {
        id: id.to_owned(),
        config,
        shaders,
        textures,
        from_pack,
    }))
}

/// Whether a resource pack, not vanilla, has a shader one of `passes` names.
fn shaders_from_pack(assets_root: &Path, passes: &[Pass]) -> bool {
    use melon_assets::assets::shaders::{Stage, source};
    passes.iter().any(|pass| {
        [
            (&pass.vertex_shader, Stage::Vertex),
            (&pass.fragment_shader, Stage::Fragment),
        ]
        .into_iter()
        .any(|(id, stage)| source(assets_root, id, stage).is_some_and(|(_, pack)| pack))
    })
}

const ENTITY_OUTLINE_CHAIN: &str = "minecraft:entity_outline";

/// `ENTITY_OUTLINE_BLIT`'s vertex shader: 26.4 replaced `core/screenquad`
/// with `core/screentriangle`; 26.3's assets (the launcher's fallback) have
/// only the former.
fn blit_vertex_shader(assets_root: &Path) -> &'static str {
    if assets_root
        .join("minecraft/shaders/core/screentriangle.vsh")
        .is_file()
    {
        "minecraft:core/screentriangle"
    } else {
        "minecraft:core/screenquad"
    }
}

/// `ENTITY_OUTLINE_BLIT`'s shaders: `core/screentriangle` and `core/blit_screen`.
fn blit<B: Backend>(assets_root: &Path, build: Build<B>) -> Option<Compiled<B>> {
    let pass = Pass {
        vertex_shader: blit_vertex_shader(assets_root).to_owned(),
        fragment_shader: "minecraft:core/blit_screen".to_owned(),
        inputs: vec![Input::Target {
            sampler: "In".to_owned(),
            target: ENTITY_OUTLINE.to_owned(),
            depth: false,
            bilinear: false,
        }],
        output: MAIN.to_owned(),
        uniforms: Vec::new(),
    };
    match shader::compile(assets_root, &pass, build) {
        Ok(compiled) => Some(compiled),
        Err(e) => {
            melon_base::warn!("Outline blit: {e:#}");
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::post::shader::vulkan_build;
    use melon_assets::assets::packs::{self, Pack, ResourceStack};

    /// A pack folder holding vanilla's own copy of each of `files` (paths under
    /// `assets/minecraft`), activated over vanilla.
    fn activate_pack_with(root: &Path, folder: &Path, files: &[&str]) {
        std::fs::create_dir_all(folder).expect("the pack's folder");
        let meta = r#"{"pack": {"pack_format": 34, "description": "check"}}"#;
        std::fs::write(folder.join("pack.mcmeta"), meta).expect("pack.mcmeta");
        for file in files {
            let to = folder.join("assets/minecraft").join(file);
            std::fs::create_dir_all(to.parent().expect("a file in a folder")).expect("folders");
            std::fs::copy(root.join("minecraft").join(file), to).expect("vanilla's file");
        }
        let pack = Pack::open("check".into(), "check".into(), folder).expect("the pack opens");
        packs::activate(ResourceStack {
            packs: vec![std::sync::Arc::new(pack)],
            vanilla_at: 0,
        });
    }

    #[test]
    fn a_chain_is_from_a_pack_when_one_has_its_json_or_a_shader_of_it() {
        let Some(root) = melon_assets::assets::test_root() else {
            eprintln!("no assets (MELON_ASSETS), test skipped");
            return;
        };
        let _serial = melon_base::gfx::vulkan::check::serial();
        let from_pack = |id: &str| {
            load_one(&root, id, vulkan_build)
                .expect("the chain loads")
                .unwrap_or_else(|| panic!("{id} is there"))
                .from_pack
        };
        let folder = std::env::temp_dir().join(format!("melon-chain-pack-{}", std::process::id()));

        packs::activate(ResourceStack::default());
        let vanilla = from_pack("minecraft:blur");

        activate_pack_with(&root, &folder.join("json"), &["post_effect/blur.json"]);
        let json = (from_pack("minecraft:blur"), from_pack("minecraft:invert"));

        activate_pack_with(
            &root,
            &folder.join("shader"),
            &["shaders/post/box_blur.fsh"],
        );
        let shader = from_pack("minecraft:blur");

        packs::activate(ResourceStack::default());
        std::fs::remove_dir_all(&folder).expect("the pack's folder removed");
        assert!(!vanilla, "vanilla's own blur is no pack's");
        assert_eq!(json, (true, false), "only the chain the pack has");
        assert!(shader, "a pack's shader makes the chain the pack's");
    }
}
