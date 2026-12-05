//! A post pass's shaders, compiled for the bindings its pipeline has.

use std::path::Path;

use super::config::Pass;
use majestix_core::backend::Backend;
use melon_assets::assets::shaders::{self, Interface, Stage};
use miraculix::cast::Cast;

/// Where the pipeline's three descriptor sets are.
pub const SAMPLER_SET: u32 = 0;
pub(crate) const GUI_SET: u32 = 1;
pub(crate) const BLOCK_SET: u32 = 2;
/// `SamplerInfo` is the first block of its set.
pub(crate) const SAMPLER_INFO_BINDING: u32 = 0;

/// A pass's two shaders.
pub struct Compiled<B: Backend> {
    pub vertex: Box<B::ShaderCode>,
    pub fragment: Box<B::ShaderCode>,
}

/// A resource pack's shader (vanilla's GLSL) and what its pipeline offers it.
pub struct PackSource<'a> {
    pub assets_root: &'a Path,
    pub name: &'a str,
    pub stage: Stage,
    pub source: &'a str,
    pub defines: &'a [&'a str],
    pub interface: &'a Interface<'a>,
}

/// A pack shader built for `B`, with the vertex attribute locations it reads.
pub struct PackShader<B: Backend> {
    pub code: Box<B::ShaderCode>,
    pub inputs: Vec<u32>,
}

/// How a platform builds pack shaders: [`crate::Platform::pack_source`].
pub type Build<B> = fn(&PackSource<'_>) -> anyhow::Result<PackShader<B>>;

/// Vulkan's build, for the tests here: shaderc's SPIR-V.
#[cfg(test)]
pub(crate) fn vulkan_build(
    src: &PackSource<'_>,
) -> anyhow::Result<PackShader<majestix_vk::Vulkan>> {
    let words = shaders::compile(
        src.assets_root,
        src.name,
        src.stage,
        src.source,
        src.defines,
        src.interface,
    )?;
    let inputs = shaders::input_locations(&words);
    // SAFETY: shaderc's output for Vulkan 1.0, its bindings and locations
    // renumbered by `shaders::rebind` and nothing else changed.
    let code = Box::new(unsafe { majestix_vk::Spirv::from_vec(words) });
    Ok(PackShader { code, inputs })
}

/// The names and places a pass offers.
#[must_use]
pub fn resources(pass: &Pass) -> Vec<(String, u32, u32)> {
    let mut out = Vec::new();
    for (i, input) in pass.inputs.iter().enumerate() {
        out.push((
            format!("{}Sampler", input.sampler()),
            SAMPLER_SET,
            i.wrapping_as::<u32>(),
        ));
    }
    for (name, binding) in [("DynamicTransforms", 0), ("Projection", 1), ("Globals", 2)] {
        out.push((name.to_owned(), GUI_SET, binding));
    }
    out.push(("SamplerInfo".to_owned(), BLOCK_SET, SAMPLER_INFO_BINDING));
    for (i, (name, _)) in pass.uniforms.iter().enumerate() {
        out.push((
            name.clone(),
            BLOCK_SET,
            SAMPLER_INFO_BINDING + 1 + i.wrapping_as::<u32>(),
        ));
    }
    out
}

/// Both of `pass`'s shaders.
///
/// # Errors
///
/// When a shader is missing or doesn't compile.
pub fn compile<B: Backend>(
    assets_root: &Path,
    pass: &Pass,
    build: Build<B>,
) -> anyhow::Result<Compiled<B>> {
    let resources = resources(pass);
    let resources: Vec<(&str, u32, u32)> = resources
        .iter()
        .map(|(name, set, binding)| (name.as_str(), *set, *binding))
        .collect();
    let interface = Interface {
        inputs: &[],
        resources: &resources,
    };
    let one = |id: &str, stage: Stage| -> anyhow::Result<Box<B::ShaderCode>> {
        let (text, _) = shaders::source(assets_root, id, stage)
            .ok_or_else(|| anyhow::anyhow!("shader {id} not found"))?;
        let src = PackSource {
            assets_root,
            name: id,
            stage,
            source: &text,
            defines: &[],
            interface: &interface,
        };
        Ok(build(&src)?.code)
    };
    Ok(Compiled {
        vertex: one(&pass.vertex_shader, Stage::Vertex)?,
        fragment: one(&pass.fragment_shader, Stage::Fragment)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::post::config::{Config, ENTITY_OUTLINE, MAIN};

    #[test]
    fn a_pass_offers_its_samplers_then_its_blocks() {
        let config = Config::parse(&serde_json::json!({"passes": [{
            "vertex_shader": "core/screenquad", "fragment_shader": "post/x",
            "inputs": [{"sampler_name": "Data", "target": "minecraft:main"},
                       {"sampler_name": "MainDepth", "target": "minecraft:main",
                        "use_depth_buffer": true}],
            "uniforms": {"BlurConfig": [{"type": "float", "value": 1}]},
            "output": "minecraft:main"}]}))
        .unwrap();
        let offered = resources(&config.passes[0]);
        let find = |name: &str| offered.iter().find(|r| r.0 == name).map(|r| (r.1, r.2));
        assert_eq!(find("DataSampler"), Some((SAMPLER_SET, 0)));
        assert_eq!(find("MainDepthSampler"), Some((SAMPLER_SET, 1)));
        assert_eq!(find("Globals"), Some((GUI_SET, 2)));
        assert_eq!(find("SamplerInfo"), Some((BLOCK_SET, 0)));
        assert_eq!(find("BlurConfig"), Some((BLOCK_SET, 1)));
    }

    /// Every pass of the chain in `MELON_PACK_JSON` compiles.
    #[test]
    fn real_chains_shaders_compile() {
        use melon_assets::assets::packs::{self, Pack, ResourceStack};
        let Some(root) = melon_assets::assets::test_root() else {
            eprintln!("no assets (MELON_ASSETS), test skipped");
            return;
        };
        let pack = std::env::var_os("MELON_PACK").map(|path| {
            let pack = Pack::open("test".into(), "test".into(), Path::new(&path)).expect("opens");
            packs::activate(ResourceStack {
                packs: vec![std::sync::Arc::new(pack)],
                vanilla_at: 0,
            });
        });
        let chains = melon_assets::assets::test_post_chains(Some(&root));
        assert!(!chains.is_empty(), "no post_effect/*.json under the assets");
        for (name, json) in chains {
            let config = Config::parse(&json).unwrap_or_else(|e| panic!("{name}: {e:#}"));
            config.validate(&[MAIN, ENTITY_OUTLINE]).unwrap();
            for pass in &config.passes {
                compile(&root, pass, vulkan_build)
                    .unwrap_or_else(|e| panic!("{name}, {}: {e:#}", pass.fragment_shader));
            }
        }
        if pack.is_some() {
            packs::activate(ResourceStack::default());
        }
    }
}
