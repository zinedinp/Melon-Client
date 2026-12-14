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
    #[must_use]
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
    /// What of the particles and entities draws after the deferred passes.
    #[serde(default)]
    pub order: crate::optifine::programs::DrawOrder,
}

impl Dimension {
    /// Whether gbuffers `name` draws after the deferred passes.
    #[must_use]
    pub fn after_deferred(&self, name: &str) -> bool {
        self.order.after_deferred(name)
    }

    /// The program drawing gbuffers or shadow name `name`.
    #[must_use]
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
    #[must_use]
    pub fn in_phase(&self, phase: Phase) -> bool {
        match self.stage.as_deref() {
            None => true,
            Some("composite") => matches!(phase, Phase::Composite | Phase::Final),
            Some(stage) => stage == phase.base(),
        }
    }

    /// Whether it is read by the gbuffers programs (`shadow`: the shadow
    /// programs).
    #[must_use]
    pub fn in_geometry(&self, shadow: bool) -> bool {
        match self.stage.as_deref() {
            None => true,
            Some(stage) => stage == if shadow { "shadow" } else { "gbuffers" },
        }
    }
}

/// A shaders.properties switch.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Switch {
    /// The sky's sun, moon and stars.
    Sun,
    Moon,
    Stars,
    /// Vanilla's vignette and underwater overlay on the screen.
    Vignette,
    UnderwaterOverlay,
    /// Rain and snow write depth.
    RainDepth,
    /// What the shadow pass draws; `ShadowPlayer`: players even without
    /// the entities.
    ShadowTerrain,
    ShadowTranslucent,
    ShadowEntities,
    ShadowBlockEntities,
    ShadowPlayer,
    /// `shadow.culling`: the shadow camera's frustum culls; off, only the
    /// distance does (Iris's `DISTANCE`).
    ShadowCulling,
    /// `frustum.culling`: the camera's frustum culls the terrain and the
    /// entities; off, everything in the render distance draws.
    FrustumCulling,
}

impl Switch {
    pub const ALL: [Self; 13] = [
        Self::Sun,
        Self::Moon,
        Self::Stars,
        Self::Vignette,
        Self::UnderwaterOverlay,
        Self::RainDepth,
        Self::ShadowTerrain,
        Self::ShadowTranslucent,
        Self::ShadowEntities,
        Self::ShadowBlockEntities,
        Self::ShadowPlayer,
        Self::ShadowCulling,
        Self::FrustumCulling,
    ];

    /// Its key in shaders.properties.
    #[must_use]
    pub const fn key(self) -> &'static str {
        match self {
            Self::Sun => "sun",
            Self::Moon => "moon",
            Self::Stars => "stars",
            Self::Vignette => "vignette",
            Self::UnderwaterOverlay => "underwaterOverlay",
            Self::RainDepth => "rain.depth",
            Self::ShadowTerrain => "shadowTerrain",
            Self::ShadowTranslucent => "shadowTranslucent",
            Self::ShadowEntities => "shadowEntities",
            Self::ShadowBlockEntities => "shadowBlockEntities",
            Self::ShadowPlayer => "shadowPlayer",
            Self::ShadowCulling => "shadow.culling",
            Self::FrustumCulling => "frustum.culling",
        }
    }

    /// On unless the pack turns it off; `rain.depth` and `shadowPlayer`
    /// off unless it turns them on.
    const fn default_on(self) -> bool {
        !matches!(self, Self::RainDepth | Self::ShadowPlayer)
    }

    const fn bit(self) -> u16 {
        1 << self as u16
    }
}

/// shaders.properties' switches ([`CompiledPack::switches`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Switches(u16);

impl Switches {
    /// Read from shaders.properties' entries.
    #[must_use]
    pub fn of(properties: &[(String, String)]) -> Self {
        let mut bits = 0;
        for switch in Switch::ALL {
            let on = match property(properties, switch.key()) {
                Some("true") => true,
                Some("false") => false,
                _ => switch.default_on(),
            };
            if on {
                bits |= switch.bit();
            }
        }
        Self(bits)
    }

    #[must_use]
    pub const fn on(self, switch: Switch) -> bool {
        self.0 & switch.bit() != 0
    }
}

/// The last entry `key` of shaders.properties' `properties`.
fn property<'a>(properties: &'a [(String, String)], key: &str) -> Option<&'a str> {
    properties
        .iter()
        .rev()
        .find(|(k, _)| k == key)
        .map(|(_, v)| v.trim())
}

/// An alpha test: a fragment whose alpha fails `alpha <func> reference`
/// is dropped.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AlphaTest {
    /// GL's order: [`AlphaTest::FUNCTIONS`]' place.
    pub func: u32,
    pub reference: f32,
}

impl AlphaTest {
    /// Iris's `AlphaTestFunction`, in GL's order (`GL_NEVER` + n).
    pub const FUNCTIONS: [&str; 8] = [
        "NEVER", "LESS", "EQUAL", "LEQUAL", "GREATER", "NOTEQUAL", "GEQUAL", "ALWAYS",
    ];
    pub const GREATER: u32 = 4;
    pub const ALWAYS: u32 = 7;
    /// None: every fragment stays.
    pub const OFF: Self = Self {
        func: Self::ALWAYS,
        reference: 0.0,
    };

    /// `alpha > reference`.
    #[must_use]
    pub const fn greater(reference: f32) -> Self {
        Self {
            func: Self::GREATER,
            reference,
        }
    }
}

/// An `alphaTest.*` value as Iris reads it: `false`/`off`, or a function
/// (by its name, as written) and the reference.
fn alpha_test(value: &str) -> Option<AlphaTest> {
    if matches!(value, "false" | "off") {
        return Some(AlphaTest::OFF);
    }
    let mut parts = value.split_whitespace();
    let (func, reference) = (parts.next()?, parts.next()?);
    let func = if func == "GL_ALWAYS" { "ALWAYS" } else { func };
    let func = AlphaTest::FUNCTIONS.iter().position(|f| *f == func)?;
    Some(AlphaTest {
        func: u32::try_from(func).ok()?,
        reference: reference.parse().ok()?,
    })
}

/// A `size.buffer.*` value as Iris's `TextureScaleOverride` reads it: two
/// numbers, each a share of the screen (with a `.`, truncated) or pixels;
/// at least a pixel.
fn buffer_size(value: &str, (width, height): (u32, u32)) -> Option<(u32, u32)> {
    let parts: Vec<&str> = value.split_whitespace().collect();
    let [x, y] = parts.as_slice() else {
        return None;
    };
    let axis = |text: &str, screen: u32| -> Option<u32> {
        let size = if text.contains('.') {
            let share: f64 = text.parse().ok()?;
            miraculix::cast::Cast::saturating_as::<u32>((f64::from(screen) * share).trunc())
        } else {
            text.parse().ok()?
        };
        Some(size.max(1))
    };
    Some((axis(x, width)?, axis(y, height)?))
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
    #[must_use]
    pub fn dimension_index(&self, id: &str) -> usize {
        let folder = self.dimension_map.folder(id);
        self.dimensions
            .iter()
            .position(|d| d.folder.as_deref() == folder)
            .unwrap_or(0)
    }

    /// What dimension `id` runs.
    #[must_use]
    pub fn dimension(&self, id: &str) -> Option<&Dimension> {
        self.dimensions.get(self.dimension_index(id))
    }

    /// shaders.properties' entry `key`, the last one when it repeats.
    #[must_use]
    pub fn property(&self, key: &str) -> Option<&str> {
        property(&self.properties, key)
    }

    /// `clouds=`; `None`: the player's setting.
    #[must_use]
    pub fn clouds(&self) -> Option<Clouds> {
        match self.property("clouds")? {
            "off" => Some(Clouds::Off),
            "fast" => Some(Clouds::Fast),
            "fancy" => Some(Clouds::Fancy),
            _ => None,
        }
    }

    /// The switches Melon follows besides `clouds`, `blend.*` and
    /// `alphaTest.*`.
    #[must_use]
    pub fn switches(&self) -> Switches {
        Switches::of(&self.properties)
    }

    /// `alphaTest.<program>`; `None`: unset, or not a test.
    #[must_use]
    pub fn alpha_test(&self, program: &str) -> Option<AlphaTest> {
        alpha_test(self.property(&format!("alphaTest.{program}"))?)
    }

    /// Whether a program samples `watershadow` (which moves `shadow`).
    #[must_use]
    pub fn watershadow(&self) -> bool {
        self.interface
            .samplers
            .iter()
            .any(|(n, _)| n == "watershadow")
    }

    /// The flips of `dimension`'s full-screen passes: `shadowcomp` writes
    /// the shadow colour buffers, `final` the screen. `flip.<pass>.<buffer>`
    /// as Iris takes it: `false` keeps a written buffer unflipped, `true`
    /// flips one more time (a written one twice, so not at all), and
    /// `flip.<stage>_pre.<buffer>=true` before the stage's first pass.
    #[must_use]
    pub fn flip_plan(&self, dimension: &Dimension) -> Plan {
        let writes = dimension.passes.iter().map(|&(phase, at)| {
            let shadow = match phase {
                Phase::Final => return 0,
                Phase::ShadowComp => true,
                _ => false,
            };
            let written = self.programs[at]
                .targets
                .iter()
                .fold(0, |mask, &t| mask | 1 << flip::key(shadow, t));
            let (on, off) = self.explicit_flips(&self.programs[at].name, shadow);
            (written & !off) ^ on
        });
        let pre = dimension.passes.iter().enumerate().map(|(i, &(phase, _))| {
            let first = i == 0 || dimension.passes[i - 1].0 != phase;
            if !first || phase == Phase::Final {
                return 0;
            }
            let shadow = phase == Phase::ShadowComp;
            self.explicit_flips(&format!("{}_pre", phase.base()), shadow)
                .0
        });
        Plan::new(writes.collect::<Vec<_>>()).with_pre(pre.collect::<Vec<_>>())
    }

    /// Colour buffer `index`'s size for a screen of `screen` pixels
    /// (`size.buffer.<name>=<w> <h>`, the legacy name first): per axis, a
    /// number with a `.` is a share of the screen, one without pixels.
    #[must_use]
    pub fn buffer_size(&self, index: u32, screen: (u32, u32)) -> (u32, u32) {
        let legacy = usize::try_from(index)
            .ok()
            .and_then(|i| crate::optifine::directives::ALIASES.get(i));
        let value = legacy
            .and_then(|name| self.property(&format!("size.buffer.{name}")))
            .or_else(|| self.property(&format!("size.buffer.colortex{index}")));
        value.and_then(|v| buffer_size(v, screen)).unwrap_or(screen)
    }

    /// `flip.<pass>.<buffer>`'s buffers set `true` and set `false`
    /// ([`flip::key`] bits; the last line of a buffer wins).
    fn explicit_flips(&self, pass: &str, shadow: bool) -> (u32, u32) {
        let prefix = format!("flip.{pass}.");
        let (mut on, mut off) = (0u32, 0u32);
        for (key, value) in &self.properties {
            let Some(buffer) = key.strip_prefix(&prefix) else {
                continue;
            };
            let index = if shadow {
                buffer
                    .strip_prefix("shadowcolor")
                    .and_then(|n| n.parse::<u32>().ok())
                    .filter(|&n| n < 8)
            } else {
                crate::optifine::directives::ALIASES
                    .iter()
                    .position(|a| *a == buffer)
                    .and_then(|n| u32::try_from(n).ok())
                    .or_else(|| buffer.strip_prefix("colortex")?.parse::<u32>().ok())
                    .filter(|&n| n < 16)
            };
            let Some(bit) = index.map(|n| 1u32 << flip::key(shadow, n)) else {
                continue;
            };
            match value.trim() {
                "true" => (on, off) = (on | bit, off & !bit),
                "false" => (on, off) = (on & !bit, off | bit),
                _ => {}
            }
        }
        (on, off)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entries(list: &[(&str, &str)]) -> Vec<(String, String)> {
        list.iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect()
    }

    #[test]
    fn switches_stay_on_unless_turned_off() {
        let all = Switches::of(&[]);
        assert!(all.on(Switch::Sun) && all.on(Switch::Vignette) && all.on(Switch::ShadowEntities));
        assert!(!all.on(Switch::RainDepth) && !all.on(Switch::ShadowPlayer));
        let set = Switches::of(&entries(&[
            ("vignette", "false"),
            ("sun", "false"),
            ("sun", "true"),
            ("shadowEntities", "false"),
            ("shadowPlayer", "true"),
            ("rain.depth", "true"),
        ]));
        assert!(
            !set.on(Switch::Vignette) && set.on(Switch::Sun),
            "the last entry counts"
        );
        assert!(
            !set.on(Switch::ShadowEntities)
                && set.on(Switch::ShadowPlayer)
                && set.on(Switch::RainDepth)
        );
    }

    /// `shadow.culling` is on unless `false`; Iris's other values
    /// (`reversed`) keep the frustum.
    #[test]
    fn shadow_culling_goes_off_only_when_false() {
        assert!(Switches::of(&[]).on(Switch::ShadowCulling));
        let off = Switches::of(&entries(&[("shadow.culling", "false")]));
        assert!(!off.on(Switch::ShadowCulling));
        let reversed = Switches::of(&entries(&[("shadow.culling", "reversed")]));
        assert!(reversed.on(Switch::ShadowCulling));
        assert!(Switches::of(&[]).on(Switch::FrustumCulling));
        let off = Switches::of(&entries(&[("frustum.culling", "false")]));
        assert!(!off.on(Switch::FrustumCulling));
    }

    /// `size.buffer.*`: shares with a `.`, pixels without.
    #[test]
    fn buffer_sizes_read_shares_and_pixels() {
        assert_eq!(buffer_size("0.5 0.5", (1920, 1080)), Some((960, 540)));
        assert_eq!(buffer_size("512 256", (1920, 1080)), Some((512, 256)));
        assert_eq!(buffer_size("1.0 1", (1920, 1080)), Some((1920, 1)));
        assert_eq!(buffer_size("0.333 0.5", (1001, 3)), Some((333, 1)));
        assert_eq!(buffer_size("0.5", (1920, 1080)), None);
        assert_eq!(buffer_size("a b", (1920, 1080)), None);
    }

    /// Every GL function by its name, as Iris's `valueOf` (case kept).
    #[test]
    fn alpha_tests_take_every_function() {
        assert_eq!(alpha_test("GREATER 0.1"), Some(AlphaTest::greater(0.1)));
        assert_eq!(alpha_test("false"), Some(AlphaTest::OFF));
        assert_eq!(alpha_test("off"), Some(AlphaTest::OFF));
        let less = AlphaTest {
            func: 1,
            reference: 0.5,
        };
        assert_eq!(alpha_test("LESS 0.5"), Some(less));
        assert_eq!(alpha_test("GEQUAL 0.5").map(|t| t.func), Some(6));
        assert_eq!(alpha_test("NOTEQUAL 1.0").map(|t| t.func), Some(5));
        assert_eq!(alpha_test("GL_ALWAYS 0").map(|t| t.func), Some(7));
        assert_eq!(alpha_test("greater 0.1"), None);
        assert_eq!(alpha_test("GREATER x"), None);
        assert_eq!(alpha_test("GREATER"), None);
    }
}
