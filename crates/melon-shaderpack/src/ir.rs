//! A compiled pack as the renderer takes it: its programs in SPIR-V, what
//! each reads and writes, the pack-wide uniform layout and settings, and
//! which program draws what in each dimension. In Melon's terms, cached
//! whole (`cache.rs`).

use serde::{Deserialize, Serialize};

use crate::blocks::Ids;
use crate::dimension::DimensionMap;
use crate::optifine::directives::Settings;
use crate::optifine::flip::{self, Plan};
use crate::optifine::programs::Phase;
use crate::optifine::translate::Interface;

/// How a program's vertices come.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Kind {
    /// The world's geometry (gbuffers, shadow): Melon's vertex data.
    Geometry,
    /// One full-screen quad (begin, prepare, deferred, composite, final).
    Fullscreen,
}

/// One compiled program.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Program {
    /// The pack's name for it (`composite2`, `gbuffers_textured`).
    pub name: String,
    /// The files it came from.
    pub vertex_file: String,
    pub fragment_file: String,
    pub kind: Kind,
    /// The colortex (or shadowcolor) buffer each fragment output writes.
    pub targets: Vec<u32>,
    /// `(binding, name, GLSL type)` of each sampler it reads.
    pub samplers: Vec<(u32, String, String)>,
    /// Whether it reads the pack's uniform block.
    pub uniforms: bool,
    /// The buffers mipmapped before it runs.
    pub mipmaps: Vec<u32>,
    /// A full-screen program's vertex stage.
    #[serde(skip)]
    pub vertex: Vec<u32>,
    /// A gbuffers or shadow program's, per kind of draw
    /// ([`crate::load::Geometry`]).
    pub kinds: Vec<KindVertex>,
    /// A gbuffers program drawn after the deferred passes too: its
    /// fragment stage for that pass's attachments (`fragment` is for the
    /// pass before them).
    #[serde(skip)]
    pub fragment_translucent: Vec<u32>,
    #[serde(skip)]
    pub fragment: Vec<u32>,
}

/// A geometry program's vertex stage for one kind of draw.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct KindVertex {
    pub kind: String,
    #[serde(skip)]
    pub spirv: Vec<u32>,
}

impl Program {
    /// The vertex stage for draws of `kind`.
    pub fn vertex_for(&self, kind: &str) -> Option<&[u32]> {
        self.kinds
            .iter()
            .find(|k| k.kind == kind)
            .map(|k| k.spirv.as_slice())
    }
}

/// What the dimensions of one folder run.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Dimension {
    /// The pack folder its programs come from first; `None`: the root's.
    pub folder: Option<String>,
    /// Each gbuffers and shadow name to the index of its program; names
    /// missing draw as vanilla.
    pub geometry: Vec<(String, usize)>,
    /// The full-screen passes, in order.
    pub passes: Vec<(Phase, usize)>,
}

impl Dimension {
    /// The program drawing gbuffers or shadow name `name`.
    pub fn drawing(&self, name: &str) -> Option<usize> {
        self.geometry
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, p)| *p)
    }
}

/// A `uniform.<type>.<name>=` or `variable.<type>.<name>=` line.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CustomUniform {
    pub ty: String,
    pub name: String,
    pub expression: String,
    /// A variable is evaluated for the others but not uploaded.
    pub variable: bool,
}

/// A texture the pack brings (`texture.noise=`, `texture.<stage>.<sampler>=`):
/// read by its sampler in its stage's programs in place of what the name
/// reads otherwise.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CustomTexture {
    /// `gbuffers`, `shadow`, `begin`, `prepare`, `deferred`, `composite`
    /// (with `final`) or `shadowcomp`; `None`: `noisetex` everywhere.
    pub stage: Option<String>,
    /// The sampler it stands for (`colortex6`, `noisetex`).
    pub sampler: String,
    /// Its file in the pack, below `shaders/`.
    pub path: String,
    /// The file (a PNG); empty when it isn't in the pack.
    #[serde(skip)]
    pub bytes: Vec<u8>,
}

impl CustomTexture {
    /// The stages `texture.<stage>.` names.
    pub const STAGES: [&str; 7] = [
        "gbuffers",
        "shadow",
        "begin",
        "prepare",
        "deferred",
        "composite",
        "shadowcomp",
    ];

    /// Whether it is read in a full-screen pass of `phase`.
    pub fn in_phase(&self, phase: Phase) -> bool {
        match self.stage.as_deref() {
            None => true,
            Some("composite") => matches!(phase, Phase::Composite | Phase::Final),
            Some(stage) => stage == phase.base(),
        }
    }

    /// Whether it is read by the gbuffers programs (`shadow`: the shadow
    /// programs).
    pub fn in_geometry(&self, shadow: bool) -> bool {
        match self.stage.as_deref() {
            None => true,
            Some(stage) => stage == if shadow { "shadow" } else { "gbuffers" },
        }
    }
}

/// shaders.properties' `clouds=`: vanilla's clouds as the pack wants them,
/// over the player's setting.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Clouds {
    Off,
    Fast,
    Fancy,
}

/// A compiled pack.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CompiledPack {
    pub interface: Interface,
    pub settings: Settings,
    pub ids: Ids,
    pub custom_uniforms: Vec<CustomUniform>,
    /// shaders.properties' other entries the renderer reads (`clouds`,
    /// `blend.*`, `alphaTest.*`, `sun`, ...).
    pub properties: Vec<(String, String)>,
    pub programs: Vec<Program>,
    /// The root's first, then each folder's.
    pub dimensions: Vec<Dimension>,
    /// Which of them a dimension runs.
    pub dimension_map: DimensionMap,
    /// The buffers the gbuffers programs write, in the order of their
    /// pass's attachments: those drawn before the deferred passes, and
    /// those after.
    pub opaque_targets: Vec<u32>,
    pub translucent_targets: Vec<u32>,
    /// The `shadowcolor` buffers the shadow programs write, in the order
    /// of the shadow pass's attachments.
    pub shadow_targets: Vec<u32>,
    pub textures: Vec<CustomTexture>,
}

impl CompiledPack {
    /// Which of [`Self::dimensions`] dimension `id` runs: its folder's,
    /// else the root's.
    pub fn dimension_index(&self, id: &str) -> usize {
        let folder = self.dimension_map.folder(id);
        self.dimensions
            .iter()
            .position(|d| d.folder.as_deref() == folder)
            .unwrap_or(0)
    }

    /// What dimension `id` runs.
    pub fn dimension(&self, id: &str) -> Option<&Dimension> {
        self.dimensions.get(self.dimension_index(id))
    }

    /// shaders.properties' entry `key`, the last one when it repeats.
    pub fn property(&self, key: &str) -> Option<&str> {
        self.properties
            .iter()
            .rev()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.trim())
    }

    /// `clouds=`; `None`: the player's setting.
    pub fn clouds(&self) -> Option<Clouds> {
        match self.property("clouds")? {
            "off" => Some(Clouds::Off),
            "fast" => Some(Clouds::Fast),
            "fancy" => Some(Clouds::Fancy),
            _ => None,
        }
    }

    /// Whether a program samples `watershadow` (which moves `shadow`).
    pub fn watershadow(&self) -> bool {
        self.interface
            .samplers
            .iter()
            .any(|(n, _)| n == "watershadow")
    }

    /// The flips of `dimension`'s full-screen passes: `shadowcomp` writes
    /// the shadow colour buffers, `final` the screen.
    pub fn flip_plan(&self, dimension: &Dimension) -> Plan {
        Plan::new(dimension.passes.iter().map(|&(phase, at)| {
            let shadow = match phase {
                Phase::Final => return 0,
                Phase::ShadowComp => true,
                _ => false,
            };
            self.programs[at]
                .targets
                .iter()
                .fold(0, |mask, &t| mask | 1 << flip::key(shadow, t))
        }))
    }
}
