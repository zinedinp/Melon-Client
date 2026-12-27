//! A world scene's constants for the whole frame, in a uniform buffer the world shaders read.

use glam::Mat4;
use majestix_core::backend::{Backend, Device, Frames, Mapped, Resource, Slot};
use majestix_core::desc::{BindingKind, BufferUsage, LayoutEntry};

use crate::frame::WorldDraw;
use melon_world::fog::FogData;
use melon_world::lightmap::{self, LightmapParams};
use numerobis::elem::Pod;

/// `Globals` in `globals.glsl`, std140: ten `vec4`s, the lightmap and full
/// HDR's block light gain.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Globals {
    /// The fog's colour; alpha 0 without fog.
    pub fog_color: [f32; 4],
    /// Environmental start and end, render distance start and end.
    pub fog_env: [f32; 4],
    /// The sky's end, the clouds' end, the aspect ratio.
    pub fog_sky: [f32; 4],
    pub cardinal_a: [f32; 4],
    pub cardinal_b: [f32; 4],
    /// The world's up in view space.
    pub view_up: [f32; 4],
    /// x: `Util.getMillis() * glintSpeed * 8`, y: `GlintAlpha`.
    pub glint: [f32; 4],
    /// xy: the size of the frame in pixels (vanilla `ScreenSize`); z: which
    /// of the frame's own targets the terrain reads
    /// (`pass::inputs::shader_bits`); w: the frame's pixels a side for each
    /// one shown, less one (0 unless the scene is supersampled).
    pub screen: [f32; 4],
    /// Full HDR's light groups on the encoded colour ([`LightGains`]).
    pub light_gain: [f32; 4],
    /// xy: the world projection's `[2][2]` and `[3][2]`, which turn a
    /// fragment's depth back into its distance (vanilla `ProjMat` in
    /// `oit_common.glsl`'s `deviceToLinearDepth`, [`depth_terms`]).
    pub depth: [f32; 4],
    /// [`lightmap_table`].
    pub lightmap: [[u32; 4]; 64],
    /// [`block_gain_table`].
    pub block_gain: [[u32; 4]; 32],
}

const _: () = assert!(std::mem::size_of::<Globals>() == 10 * 16 + 1024 + 512);

/// Full HDR's light groups, each a factor on its SDR light (1: as SDR).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LightGains {
    /// The sky's colour and the sunrise glow.
    pub sky: f32,
    /// The sun, the moon and the stars.
    pub celestial: f32,
    /// Block light: lit surfaces near light sources, and the sources.
    pub block: f32,
    /// Lightning and additive glowing parts (eyes).
    pub glow: f32,
    pub particles: f32,
}

impl Default for LightGains {
    fn default() -> Self {
        Self {
            sky: 1.0,
            celestial: 1.0,
            block: 1.0,
            glow: 1.0,
            particles: 1.0,
        }
    }
}

/// A light factor as one on the encoded colour the shaders write.
fn encoded(gain: f32) -> f32 {
    gain.max(0.0).powf(1.0 / 2.2)
}

/// Every [`block_gain_table`] entry 1.
const NO_BLOCK_GAIN: [[u32; 4]; 32] = [[0x3C00_3C00; 4]; 32];
// SAFETY: `repr(C)`, every field `Pod`, and the size above is the fields' sum: no padding.
unsafe impl Pod for Globals {}

impl Globals {
    /// No fog and the overworld's light: the title screen, menus.
    pub(crate) fn plain() -> Self {
        Self::of(
            &FogData::NONE,
            &LightmapParams::overworld([1.0; 3], 0.0),
            [1.0; 6],
            1.0,
            Mat4::IDENTITY,
        )
    }

    /// The globals of a world frame.
    pub(crate) fn for_world(world: &WorldDraw, aspect: f32) -> Self {
        let mut globals = Self::of(
            &world.fog,
            &world.lightmap,
            world.cardinal,
            aspect,
            world.view,
        );
        let [a, b] = world_depth_terms(world, aspect);
        globals.depth = [a, b, 0.0, 0.0];
        globals
    }

    fn of(
        fog: &FogData,
        light: &LightmapParams,
        cardinal: [f32; 6],
        aspect: f32,
        view: Mat4,
    ) -> Self {
        let on = fog.color[3];
        let up = view.y_axis.truncate();
        let [down, top, north, south, west, east] = cardinal;
        Self {
            fog_color: [fog.color[0], fog.color[1], fog.color[2], on],
            fog_env: [
                fog.environmental_start,
                fog.environmental_end,
                fog.render_distance_start,
                fog.render_distance_end,
            ],
            fog_sky: [fog.sky_end, fog.cloud_end, aspect, 0.0],
            cardinal_a: [down, top, north, south],
            cardinal_b: [west, east, 1.0, 1.0],
            view_up: [up.x, up.y, up.z, 0.0],
            glint: [
                melon_world::glint::millis(),
                melon_world::glint::strength(),
                0.0,
                0.0,
            ],
            screen: [1.0, 1.0, 0.0, 0.0],
            light_gain: [1.0; 4],
            depth: [0.0, 1.0, 0.0, 0.0],
            lightmap: lightmap_table(light),
            block_gain: NO_BLOCK_GAIN,
        }
    }

    /// Full HDR's light groups on top of `light` (whose `block_gain` is
    /// the block group's).
    pub(crate) fn with_gains(&mut self, gains: &LightGains, light: &LightmapParams) {
        self.light_gain = [
            encoded(gains.sky),
            encoded(gains.celestial),
            encoded(gains.glow),
            encoded(gains.particles),
        ];
        self.block_gain = block_gain_table(light);
    }
}

/// Full HDR's block light: a factor per lightmap entry (as
/// [`lightmap_table`] lays them out), half floats, eight to an element.
pub(crate) fn block_gain_table(light: &LightmapParams) -> [[u32; 4]; 32] {
    if light.block_gain.partial_cmp(&1.0) == Some(std::cmp::Ordering::Equal) {
        return NO_BLOCK_GAIN;
    }
    let mut table = [[0; 4]; 32];
    for sky in 0..16u8 {
        for block in 0..16u8 {
            let factor = lightmap::block_gain(block, sky, light);
            let half = u32::from(keinbonus::half::from_f64(f64::from(factor)));
            let at = usize::from(sky) * 16 + usize::from(block);
            table[at / 8][(at / 2) % 4] |= half << (16 * (at % 2));
        }
    }
    table
}

/// Vanilla's lightmap texture (`lightmap.fsh` into an RGBA8 target): the
/// colour of each block and sky level, at `block + 16 * sky`, four to an
/// element.
pub(crate) fn lightmap_table(light: &LightmapParams) -> [[u32; 4]; 64] {
    let mut table = [[0; 4]; 64];
    for sky in 0..16u8 {
        for block in 0..16u8 {
            let [r, g, b] = lightmap::sample(block, sky, light).map(melon_world::mesh::unorm8);
            let at = usize::from(sky) * 16 + usize::from(block);
            table[at / 4][at % 4] = u32::from_le_bytes([r, g, b, u8::MAX]);
        }
    }
    table
}

/// [`depth_terms`] of `world`'s projection at `aspect` (the field of view
/// leaves them as they are).
pub(crate) fn world_depth_terms(world: &WorldDraw, aspect: f32) -> [f32; 2] {
    depth_terms(&melon_world::projection::world_projection(
        70.0, aspect, world.far,
    ))
}

/// `projection`'s `[2][2]` and `[3][2]`: a fragment `depth` lies
/// `terms[1] / (depth + terms[0])` from the camera (vanilla
/// `deviceToLinearDepth`, zero to one).
pub(crate) fn depth_terms(projection: &Mat4) -> [f32; 2] {
    [projection.z_axis.z, projection.w_axis.z]
}

/// The projection's `1 / m00` and `1 / m11`, which `world.vert` uses for its view rays.
pub(crate) fn inverse_scale(projection: &Mat4) -> [f32; 2] {
    [1.0 / projection.x_axis.x, 1.0 / projection.y_axis.y]
}

/// World up in view space, for tests.
#[cfg(test)]
pub(crate) fn up_in_view(view: &Mat4) -> glam::Vec3 {
    view.y_axis.truncate()
}

/// The globals' set: one uniform buffer at binding 0.
pub(crate) const LAYOUT: [LayoutEntry; 1] = [LayoutEntry {
    binding: 0,
    kind: BindingKind::Uniform,
}];

/// A range per frame slot and the set binding it.
pub(crate) struct GlobalBuffers<B: Backend> {
    /// Given up in [`Self::destroy`], before the device goes.
    own: Option<Own<B>>,
}

struct Own<B: Backend> {
    ring: B::Mapped<Globals>,
    /// Each slot's set, naming its range; they go with the ring.
    sets: Vec<B::BindSet>,
}

impl<B: Backend> GlobalBuffers<B> {
    pub(crate) fn new(device: &B::Device, frames: &B::Frames) -> anyhow::Result<Self> {
        let ring = device.create_mapped::<Globals>(frames, 1, BufferUsage::UNIFORM)?;
        let count = frames.count();
        let sets = (0..count)
            .map(|index| {
                let offset = ring.offset(Slot { index, count });
                device.create_bind_set(
                    &LAYOUT,
                    &[(
                        0,
                        Resource::Uniform {
                            buffer: ring.buffer(),
                            offset,
                            size: size_of::<Globals>() as u64,
                        },
                    )],
                )
            })
            .collect::<Result<Vec<_>, _>>()?;
        Ok(Self {
            own: Some(Own { ring, sets }),
        })
    }

    /// Writes the frame's globals.
    pub(crate) fn write(&mut self, frame: &B::Frame<'_>, globals: &Globals) {
        let own = self.own.as_mut().expect("globals written after destroy");
        own.ring.write(frame)[0] = *globals;
    }

    /// Frame slot `slot`'s set.
    pub(crate) fn set(&self, slot: usize) -> B::BindSet {
        self.own().sets[slot].clone()
    }

    /// Retires the ring, and the sets with it.
    pub(crate) fn destroy(&mut self) {
        self.own = None;
    }

    fn own(&self) -> &Own<B> {
        self.own.as_ref().expect("globals used after destroy")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use melon_core::math::angle::Rotation;
    use miraculix::cast::Cast;

    #[test]
    fn the_blocks_size_is_ten_vec4s_the_lightmap_and_the_block_gain() {
        assert_eq!(std::mem::size_of::<Globals>(), 10 * 16 + 64 * 16 + 32 * 16);
    }

    #[test]
    fn block_gain_lifts_torch_light_at_night_not_daylight() {
        let light = LightmapParams {
            block_gain: 4.0,
            ..LightmapParams::overworld([1.0; 3], 0.5)
        };
        let table = block_gain_table(&light);
        let entry = |block: usize, sky: usize| {
            let at = sky * 16 + block;
            let word = table[at / 8][(at / 2) % 4] >> (16 * (at % 2));
            keinbonus::half::to_f64(word.wrapping_as::<u16>())
        };
        assert!(entry(15, 0) > 1.5, "a torch at night: {}", entry(15, 0));
        assert!(
            (entry(15, 15) - 1.0).abs() < 0.01,
            "daylight: {}",
            entry(15, 15)
        );
        assert!((entry(0, 0) - 1.0).abs() < 1e-3, "darkness");
        assert!((entry(15, 0) - f64::from(lightmap::block_gain(15, 0, &light))).abs() < 1e-2);
        let plain = LightmapParams::overworld([1.0; 3], 0.5);
        assert_eq!(block_gain_table(&plain), NO_BLOCK_GAIN);
    }

    #[test]
    fn the_lightmap_runs_block_across_and_sky_down() {
        let light = LightmapParams::overworld([1.0; 3], 0.5);
        let table = lightmap_table(&light);
        let entry = |block: u8, sky: u8| {
            let at = usize::from(sky) * 16 + usize::from(block);
            table[at / 4][at % 4].to_le_bytes()
        };
        for (block, sky) in [(0, 0), (15, 0), (0, 15), (7, 3), (15, 15)] {
            let want = lightmap::sample(block, sky, &light).map(melon_world::mesh::unorm8);
            assert_eq!(
                entry(block, sky),
                [want[0], want[1], want[2], 255],
                "{block} {sky}"
            );
        }
        assert_eq!(entry(15, 15), [255; 4], "daylight is white");
    }

    #[test]
    fn no_fog_clears_the_fog_alpha() {
        assert_eq!(Globals::plain().fog_color[3], 0.0);
        let mut fog = FogData::NONE;
        fog.color = [0.2, 0.3, 0.4, 1.0];
        let light = LightmapParams::overworld([1.0; 3], 0.0);
        let globals = Globals::of(&fog, &light, [1.0; 6], 1.0, Mat4::IDENTITY);
        assert_eq!(globals.fog_color, [0.2, 0.3, 0.4, 1.0]);
    }

    #[test]
    fn up_is_a_unit_vector_and_the_scales_undo_the_projection() {
        let view = Mat4::rot_x(-0.7) * Mat4::rot_y(2.0);
        assert!((up_in_view(&view).length() - 1.0).abs() < 1e-6);
        let projection = melon_world::projection::world_projection(90.0, 2.0, 100.0);
        let [x, y] = inverse_scale(&projection);
        assert!((x - 2.0).abs() < 1e-5, "{x}");
        assert!((y.abs() - 1.0).abs() < 1e-5, "{y}");
    }

    /// The terms give back a fragment's distance from its reversed depth:
    /// the near plane at 1, the far one at 0.
    #[test]
    fn the_depth_terms_turn_depth_back_into_distance() {
        let projection = melon_world::projection::world_projection(70.0, 1.5, 256.0);
        let [a, b] = depth_terms(&projection);
        for distance in [0.05_f32, 1.0, 10.0, 100.0, 256.0] {
            let clip = projection * glam::Vec4::new(0.0, 0.0, -distance, 1.0);
            let depth = clip.z / clip.w;
            let back = b / (depth + a);
            assert!(
                (back - distance).abs() < distance * 1e-3,
                "{distance}: {back}"
            );
        }
    }
}
