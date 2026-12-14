//! Which programs a pack runs, as the format orders them: `begin`,
//! `shadow`, `shadowcomp`, `prepare`, the opaque gbuffers, `deferred`,
//! the translucent gbuffers, `composite`, `final`; a missing gbuffers
//! program falls back along its chain, and a dimension's folder
//! (`world-1/`, see [`crate::dimension`]) goes before the pack's root.

use rustc_hash::FxHashMap;

use crate::expr::{Env, Value, eval, parse};
use crate::options::{Kind, Options, Values};
use crate::pack::ShaderPack;
use crate::properties::Properties;

/// Each gbuffers program and the one it falls back to.
/// (`gbuffers_entities_glowing` isn't one: glowing entities draw as
/// entities.)
pub(crate) const GBUFFERS: [(&str, Option<&str>); 25] = [
    ("gbuffers_basic", None),
    ("gbuffers_line", Some("gbuffers_basic")),
    ("gbuffers_textured", Some("gbuffers_basic")),
    ("gbuffers_textured_lit", Some("gbuffers_textured")),
    ("gbuffers_skybasic", Some("gbuffers_basic")),
    ("gbuffers_skytextured", Some("gbuffers_textured")),
    ("gbuffers_clouds", Some("gbuffers_textured")),
    ("gbuffers_terrain", Some("gbuffers_textured_lit")),
    ("gbuffers_terrain_solid", Some("gbuffers_terrain")),
    ("gbuffers_terrain_cutout", Some("gbuffers_terrain")),
    ("gbuffers_damagedblock", Some("gbuffers_terrain")),
    ("gbuffers_block", Some("gbuffers_terrain")),
    ("gbuffers_block_translucent", Some("gbuffers_block")),
    ("gbuffers_beaconbeam", Some("gbuffers_textured")),
    ("gbuffers_entities", Some("gbuffers_textured_lit")),
    ("gbuffers_entities_translucent", Some("gbuffers_entities")),
    ("gbuffers_lightning", Some("gbuffers_entities")),
    ("gbuffers_armor_glint", Some("gbuffers_textured")),
    ("gbuffers_spidereyes", Some("gbuffers_textured")),
    ("gbuffers_hand", Some("gbuffers_textured_lit")),
    ("gbuffers_hand_water", Some("gbuffers_hand")),
    ("gbuffers_weather", Some("gbuffers_textured_lit")),
    ("gbuffers_water", Some("gbuffers_terrain")),
    ("gbuffers_particles", Some("gbuffers_textured_lit")),
    ("gbuffers_particles_translucent", Some("gbuffers_particles")),
];

/// The gbuffers drawn after the deferred passes (Melon's translucent
/// phase); the others are drawn before them.
pub const TRANSLUCENT: [&str; 7] = [
    "gbuffers_water",
    "gbuffers_hand_water",
    "gbuffers_entities_translucent",
    "gbuffers_block_translucent",
    "gbuffers_particles_translucent",
    "gbuffers_weather",
    "gbuffers_clouds",
];

/// Whether gbuffers `name` is drawn after the deferred passes, the
/// particles and translucent entities aside ([`DrawOrder`]).
#[must_use]
pub fn translucent(name: &str) -> bool {
    TRANSLUCENT.contains(&name)
}

/// Where the particles draw (`particles.ordering`): all before the
/// deferred passes, the opaque before and the translucent after, or all
/// after.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Particles {
    Before,
    #[default]
    Mixed,
    After,
}

/// Which of the particles and entities a pack draws after its deferred
/// passes (Iris's `ParticleRenderingSettings` and `separateEntityDraws`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct DrawOrder {
    pub particles: Particles,
    /// `separateEntityDraws=true`: the translucent entities after the
    /// deferred passes; otherwise every entity before them.
    pub separate_entities: bool,
}

impl DrawOrder {
    /// As Iris reads shaders.properties, line by line: `particles.ordering`
    /// sets it, `separateEntityDraws` (either value) sets mixed, a legacy
    /// `particles.before.deferred=true` before only if nothing did. Unset:
    /// after with deferred passes and without separate entity draws, else
    /// mixed.
    #[must_use]
    pub fn read(props: Option<&Properties>, has_deferred: bool) -> Self {
        let mut particles = None;
        let mut separate_entities = false;
        for (key, value) in props.into_iter().flat_map(Properties::iter) {
            let value = value.trim();
            if key.starts_with("particles.ordering") {
                particles = match value.to_uppercase().as_str() {
                    "BEFORE" => Some(Particles::Before),
                    "MIXED" => Some(Particles::Mixed),
                    "AFTER" => Some(Particles::After),
                    _ => None,
                };
            } else if key == "separateEntityDraws" {
                separate_entities = value == "true";
                particles = Some(Particles::Mixed);
            } else if key == "particles.before.deferred" && value == "true" && particles.is_none() {
                particles = Some(Particles::Before);
            }
        }
        let particles = particles.unwrap_or(if has_deferred && !separate_entities {
            Particles::After
        } else {
            Particles::Mixed
        });
        Self {
            particles,
            separate_entities,
        }
    }

    /// Whether gbuffers `name` is drawn after the deferred passes.
    #[must_use]
    pub fn after_deferred(self, name: &str) -> bool {
        match name {
            "gbuffers_particles" => self.particles == Particles::After,
            "gbuffers_particles_translucent" => self.particles != Particles::Before,
            "gbuffers_entities_translucent" | "gbuffers_block_translucent" => {
                self.separate_entities
            }
            _ => translucent(name),
        }
    }
}

/// The shadow programs and their fallback.
pub const SHADOW: [(&str, Option<&str>); 6] = [
    ("shadow", None),
    ("shadow_solid", Some("shadow")),
    ("shadow_cutout", Some("shadow")),
    ("shadow_water", Some("shadow")),
    ("shadow_entities", Some("shadow")),
    ("shadow_block", Some("shadow")),
];

/// The full-screen passes' groups, in the order they run.
#[derive(
    Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
pub enum Phase {
    Begin,
    ShadowComp,
    Prepare,
    Deferred,
    Composite,
    Final,
}

impl Phase {
    pub const ALL: [Self; 6] = [
        Self::Begin,
        Self::ShadowComp,
        Self::Prepare,
        Self::Deferred,
        Self::Composite,
        Self::Final,
    ];

    #[must_use]
    pub fn base(self) -> &'static str {
        match self {
            Self::Begin => "begin",
            Self::ShadowComp => "shadowcomp",
            Self::Prepare => "prepare",
            Self::Deferred => "deferred",
            Self::Composite => "composite",
            Self::Final => "final",
        }
    }
}

/// One program's files.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Program {
    /// Its name (`composite3`, `gbuffers_textured`).
    pub name: String,
    pub vertex: Option<String>,
    pub geometry: Option<String>,
    pub fragment: Option<String>,
}

/// What a dimension runs.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct ProgramSet {
    /// The dimension's folder, if the pack has one for it.
    pub folder: Option<String>,
    /// Each gbuffers and shadow name to the program drawing it (after
    /// fallbacks); `None` draws as vanilla does.
    pub geometry: FxHashMap<&'static str, Option<Program>>,
    /// The full-screen passes in order.
    pub passes: Vec<(Phase, Program)>,
}

impl ProgramSet {
    /// The program that draws `name`, if any.
    pub(crate) fn drawing(&self, name: &str) -> Option<&Program> {
        self.geometry.get(name).and_then(Option::as_ref)
    }
}

/// The options as `program.*.enabled` reads them: toggles 1 or 0, values
/// as numbers where they are.
struct OptionEnv<'a> {
    options: &'a Options,
    values: &'a Values,
}

impl Env for OptionEnv<'_> {
    fn var(&mut self, name: &str) -> Option<Value> {
        let option = self.options.get(name)?;
        let value = self.options.value(name, self.values)?;
        Some(Value::Scalar(match option.kind {
            Kind::Toggle => f64::from(value == "true"),
            _ => match value {
                "true" => 1.0,
                "false" => 0.0,
                v => v.parse().unwrap_or(0.0),
            },
        }))
    }
}

impl ProgramSet {
    /// The programs of `folder` (`None`: the root's) under `values`.
    pub(crate) fn resolve(
        pack: &ShaderPack,
        folder: Option<&str>,
        props: Option<&Properties>,
        values: &Values,
    ) -> anyhow::Result<Self> {
        let folder = folder.map(str::to_owned);
        let programs = pack.programs();
        let file = |name: &str, ext: &str| -> Option<String> {
            let in_folder = folder.as_ref().map(|f| format!("shaders/{f}/{name}.{ext}"));
            let root = format!("shaders/{name}.{ext}");
            in_folder
                .filter(|p| programs.contains(&p.as_str()))
                .or_else(|| programs.contains(&root.as_str()).then_some(root))
        };
        let enabled = |name: &str| -> anyhow::Result<bool> {
            let Some(props) = props else {
                return Ok(true);
            };
            let keys = [
                folder
                    .as_ref()
                    .map(|f| format!("program.{f}/{name}.enabled")),
                Some(format!("program.{name}.enabled")),
            ];
            for key in keys.into_iter().flatten() {
                if let Some(text) = props.get(&key) {
                    let mut env = OptionEnv {
                        options: &pack.options,
                        values,
                    };
                    let expr = parse(text)?;
                    return Ok(eval(&expr, &mut env).is_ok_and(|v| v.truthy()));
                }
            }
            Ok(true)
        };
        let program = |name: &str| -> anyhow::Result<Option<Program>> {
            let p = Program {
                name: name.to_owned(),
                vertex: file(name, "vsh"),
                geometry: file(name, "gsh"),
                fragment: file(name, "fsh"),
            };
            Ok((p.vertex.is_some() && p.fragment.is_some() && enabled(name)?).then_some(p))
        };

        let mut geometry = FxHashMap::default();
        for table in [&GBUFFERS[..], &SHADOW[..]] {
            for &(name, _) in table {
                let mut at = Some(name);
                let mut found = None;
                while let Some(current) = at {
                    if let Some(p) = program(current)? {
                        found = Some(p);
                        break;
                    }
                    at = table
                        .iter()
                        .find(|(n, _)| *n == current)
                        .and_then(|(_, next)| *next);
                }
                geometry.insert(name, found);
            }
        }
        let mut passes = Vec::new();
        for phase in Phase::ALL {
            let count = if phase == Phase::Final { 1 } else { 100 };
            for i in 0..count {
                let name = if i == 0 {
                    phase.base().to_owned()
                } else {
                    format!("{}{i}", phase.base())
                };
                if let Some(p) = program(&name)? {
                    passes.push((phase, p));
                }
            }
        }
        Ok(Self {
            folder,
            geometry,
            passes,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::source::tests::{temp_dir, write_zip};

    fn order(text: &str, has_deferred: bool) -> DrawOrder {
        let props = Properties::parse(
            "shaders/shaders.properties",
            text,
            &crate::glsl::preprocess::Defines::default(),
        )
        .expect("properties");
        DrawOrder::read(Some(&props), has_deferred)
    }

    /// Iris's defaults and the directives in file order.
    #[test]
    fn particles_and_entities_order_as_iris_reads_them() {
        let after = order("", true);
        assert_eq!(after.particles, Particles::After);
        assert!(after.after_deferred("gbuffers_particles"));
        assert!(!after.after_deferred("gbuffers_entities_translucent"));
        assert!(!after.after_deferred("gbuffers_block_translucent"));
        assert!(after.after_deferred("gbuffers_water"));
        assert_eq!(order("", false).particles, Particles::Mixed);
        let mixed = order("", false);
        assert!(!mixed.after_deferred("gbuffers_particles"));
        assert!(mixed.after_deferred("gbuffers_particles_translucent"));
        let separate = order("separateEntityDraws=true\n", true);
        assert_eq!(separate.particles, Particles::Mixed);
        assert!(separate.after_deferred("gbuffers_entities_translucent"));
        assert!(!separate.after_deferred("gbuffers_entities"));
        let before = order("particles.ordering=before\n", true);
        assert!(!before.after_deferred("gbuffers_particles_translucent"));
        assert_eq!(
            order("particles.before.deferred=true\n", true).particles,
            Particles::Before
        );
        assert_eq!(
            order(
                "particles.ordering=after\nparticles.before.deferred=true\n",
                false
            )
            .particles,
            Particles::After
        );
        assert_eq!(
            order(
                "particles.ordering=before\nseparateEntityDraws=false\n",
                true
            )
            .particles,
            Particles::Mixed
        );
        assert_eq!(
            order("particles.ordering=sideways\n", true).particles,
            Particles::After
        );
    }

    #[test]
    fn fallbacks_folders_and_switches() {
        let dir = temp_dir("programs");
        let path = dir.join("p.zip");
        write_zip(
            &path,
            &[
                ("shaders/gbuffers_textured.vsh", "#version 120\n"),
                ("shaders/gbuffers_textured.fsh", "#version 120\n"),
                ("shaders/composite.vsh", ""),
                ("shaders/composite.fsh", ""),
                ("shaders/composite2.vsh", ""),
                ("shaders/composite2.fsh", ""),
                ("shaders/composite1.vsh", ""),
                ("shaders/composite1.fsh", ""),
                ("shaders/final.vsh", ""),
                ("shaders/final.fsh", ""),
                ("shaders/world-1/composite.vsh", ""),
                ("shaders/world-1/composite.fsh", ""),
                (
                    "shaders/shaders.settings",
                    "//#define Volumetric\n#ifdef Volumetric\n#endif\n",
                ),
                ("shaders/x.fsh", "#include \"/shaders.settings\"\n"),
                (
                    "shaders/shaders.properties",
                    "program.composite1.enabled=Volumetric\n",
                ),
            ],
        );
        let pack = ShaderPack::open(&path).unwrap();
        let values = Values::default();
        let props = pack
            .properties("shaders/shaders.properties", &values)
            .unwrap();
        let set = ProgramSet::resolve(&pack, None, props.as_ref(), &values).unwrap();
        assert_eq!(set.folder, None);
        assert_eq!(
            set.drawing("gbuffers_terrain").map(|p| p.name.as_str()),
            Some("gbuffers_textured")
        );
        assert_eq!(set.drawing("gbuffers_basic"), None);
        assert_eq!(set.drawing("shadow"), None);
        let names: Vec<_> = set.passes.iter().map(|(_, p)| p.name.as_str()).collect();
        assert_eq!(
            names,
            ["composite", "composite2", "final"],
            "composite1 is off"
        );

        let nether = ProgramSet::resolve(&pack, Some("world-1"), props.as_ref(), &values).unwrap();
        assert_eq!(nether.folder.as_deref(), Some("world-1"));
        let composite = &nether.passes[0].1;
        assert_eq!(
            composite.fragment.as_deref(),
            Some("shaders/world-1/composite.fsh")
        );
        assert_eq!(
            nether.passes[1].1.fragment.as_deref(),
            Some("shaders/composite2.fsh")
        );
    }
}
