//! What the world hands the renderer: the vertex and quad formats its meshes
//! are built in, and the index lists that draw them.

use miraculix::cast::Cast;
use numerobis::elem::Pod;

/// `0, 1, 2, 0, 2, 3` per quad: both triangles counter-clockwise.
pub const QUAD_INDICES: [u16; 6] = [0, 1, 2, 0, 2, 3];

/// Whether a sorted mesh of `vertices` takes `u32` indices, not `u16`s.
#[must_use]
pub fn wide_indices(vertices: u32) -> bool {
    vertices > 1 << 16
}

/// `MeshData.SortState.buildSortedIndexBuffer`: the index list that draws
/// `quads` (by index, in order) of a mesh of `vertices`, [`QUAD_INDICES`]
/// each. `u16`s two to a word while they reach every vertex
/// (`IndexType.least`), else `u32`s.
pub fn quad_index_list(
    quads: impl ExactSizeIterator<Item = u32>,
    vertices: u32,
    out: &mut Vec<u32>,
) {
    out.clear();
    let corners = |quad: u32| QUAD_INDICES.map(|i| quad * 4 + u32::from(i));
    if wide_indices(vertices) {
        out.reserve(quads.len() * 6);
        out.extend(quads.flat_map(corners));
    } else {
        out.reserve(quads.len() * 3);
        out.extend(quads.flat_map(|quad| {
            let ids = corners(quad);
            [
                ids[0] | ids[1] << 16,
                ids[2] | ids[3] << 16,
                ids[4] | ids[5] << 16,
            ]
        }));
    }
}

/// The quads [`quad_index_list`] put in `list`, in its order.
#[cfg(any(test, feature = "test-support"))]
#[must_use]
pub fn quads_of_index_list(list: &[u32], vertices: u32) -> Vec<u32> {
    let (step, mask) = if wide_indices(vertices) {
        (6, u32::MAX)
    } else {
        (3, 0xFFFF)
    };
    list.iter()
        .step_by(step)
        .map(|&word| (word & mask) / 4)
        .collect()
}

/// Light and ambient occlusion at one corner of a [`TerrainQuad`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct CornerLight {
    pub block: u8,
    pub sky: u8,
    pub ao: u8,
}

impl CornerLight {
    /// Quarter levels in a whole level.
    pub(crate) const STEPS_PER_LEVEL: u8 = 4;
    /// AO's unit: `ao / 60`.
    pub(crate) const AO_ONE: u8 = 60;

    /// Whole light levels `0..=15`, no occlusion: flat lighting.
    #[must_use]
    pub fn flat(block: u8, sky: u8) -> Self {
        Self {
            block: block.min(15) * Self::STEPS_PER_LEVEL,
            sky: sky.min(15) * Self::STEPS_PER_LEVEL,
            ao: Self::AO_ONE,
        }
    }
}

/// The most block ids a shader pack's terrain carries: its
/// `block.properties` ids made dense, `1..=MAX_BLOCK_ID` (0 is none), a
/// byte each in the meshes. A compact translucent quad's mark takes the
/// rest of the byte ([`crate::translucent_quad`]).
pub const MAX_BLOCK_ID: u8 = 239;

/// One block face of a terrain mesh.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct TerrainQuad(pub [u32; 5]);

impl TerrainQuad {
    /// Quads the 21-bit index reaches.
    pub(crate) const MAX_QUADS: u32 = 1 << 21;
    /// Block heights the 12-bit y reaches.
    pub(crate) const MAX_HEIGHT: u32 = 1 << 12;

    /// `index` into the quad table; `pos` chunk-local x, z (`0..16`) and y.
    #[inline]
    #[must_use]
    pub fn new(index: u32, [x, y, z]: [u32; 3], corners: [CornerLight; 4], offset: u16) -> Self {
        debug_assert!(index < Self::MAX_QUADS && x < 16 && z < 16 && y < Self::MAX_HEIGHT);
        let light = |c: CornerLight| u32::from(c.block.min(60)) | u32::from(c.sky.min(60)) << 6;
        let ao = corners
            .iter()
            .enumerate()
            .fold(0u32, |ao, (i, c)| ao | u32::from(c.ao.min(60)) << (6 * i));
        let offset = u32::from(offset);
        Self([
            index | (offset >> 12) << 21 | (ao & 0xFF) << 24,
            x | z << 4 | y << 8 | (offset & 0xFFF) << 20,
            light(corners[0]) | light(corners[1]) << 12 | (ao >> 8 & 0xFF) << 24,
            light(corners[2]) | light(corners[3]) << 12 | (ao >> 16) << 24,
            u32::from_le_bytes([255, 255, 255, 0]),
        ])
    }

    /// With its block's id for a shader pack (see [`MAX_BLOCK_ID`]) in the
    /// tint's spare byte.
    pub(crate) fn with_block_id(mut self, id: u8) -> Self {
        self.0[4] = self.0[4] & 0x00FF_FFFF | u32::from(id) << 24;
        self
    }

    /// [`Self::with_block_id`]'s id, 0 without one.
    #[must_use]
    pub fn block_id(self) -> u8 {
        (self.0[4] >> 24) as u8
    }

    /// [`Self::new`] with a biome colour the shader multiplies onto the shade.
    #[must_use]
    pub fn tinted(
        index: u32,
        pos: [u32; 3],
        corners: [CornerLight; 4],
        offset: u16,
        tint: [u8; 3],
    ) -> Self {
        let mut quad = Self::new(index, pos, corners, offset);
        quad.0[4] = u32::from_le_bytes([tint[0], tint[1], tint[2], 0]);
        quad
    }

    /// RGB the shader multiplies onto the baked shade.
    #[must_use]
    pub fn tint(self) -> [u8; 3] {
        let [r, g, b, _] = self.0[4].to_le_bytes();
        [r, g, b]
    }

    #[must_use]
    pub fn index(self) -> u32 {
        self.0[0] & (Self::MAX_QUADS - 1)
    }

    /// Light and occlusion at corner `i` (`0..4`).
    #[must_use]
    pub fn corner(self, i: usize) -> CornerLight {
        let light = self.0[2 + i / 2] >> (12 * (i % 2)) & 0xFFF;
        let ao = (self.0[0] >> 24 | (self.0[2] >> 24) << 8 | (self.0[3] >> 24) << 16) >> (6 * i);
        CornerLight {
            block: (light & 63) as u8,
            sky: (light >> 6 & 63) as u8,
            ao: (ao & 63) as u8,
        }
    }

    /// Chunk-local x, y above the base, z.
    #[must_use]
    pub fn block(self) -> [u32; 3] {
        let w = self.0[1];
        [w & 15, w >> 8 & 0xFFF, w >> 4 & 15]
    }

    /// What [`Self::new`] got as `offset`.
    #[must_use]
    pub fn offset(self) -> u16 {
        ((self.0[0] >> 21 & 7) << 12 | self.0[1] >> 20).wrapping_as::<u16>()
    }
}

const _: () = assert!(std::mem::size_of::<TerrainQuad>() == 20);
// SAFETY: `repr(C)`, every field `Pod`, and the size above is the fields' sum: no padding.
unsafe impl Pod for TerrainQuad {}

/// One vertex of a terrain or entity mesh.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WorldVertex {
    pub pos: [f32; 3],
    /// Atlas or wrapping weather UV.
    pub uv: [f32; 2],
    /// RGB as unsigned normalized bytes; alpha is 255 for terrain.
    pub color: [u8; 4],
    /// Block then sky in vanilla's light-coordinate units (`UV2`).
    pub light: [u8; 2],
    /// The direction (`Direction` ordinal, `0..6`) a baked block quad's shade was taken for.
    pub face: u8,
    /// A block's id for a shader pack ([`MAX_BLOCK_ID`]), 0 without one.
    pub block_id: u8,
}

impl WorldVertex {
    /// Above any light coordinate (240): the shader takes `pc.ambient`.
    pub const SENTINEL_LIGHT: [u8; 2] = [255, 255];

    #[must_use]
    pub fn new(pos: [f32; 3], uv: [f32; 2], color: [f32; 3]) -> Self {
        Self {
            pos,
            uv,
            color: [unorm8(color[0]), unorm8(color[1]), unorm8(color[2]), 255],
            light: Self::SENTINEL_LIGHT,
            face: 0,
            block_id: 0,
        }
    }

    /// [`Self::new`] with an alpha other than opaque.
    #[must_use]
    pub fn rgba(pos: [f32; 3], uv: [f32; 2], color: [f32; 4]) -> Self {
        let mut v = Self::new(pos, uv, [color[0], color[1], color[2]]);
        v.color[3] = unorm8(color[3]);
        v
    }

    /// [`Self::rgba`] with the colour already as bytes (a GUI [`Vertex`](melon_base::gfx::quad::Vertex)'s).
    #[must_use]
    pub fn rgba8(pos: [f32; 3], uv: [f32; 2], color: [u8; 4]) -> Self {
        Self {
            color,
            ..Self::new(pos, uv, [1.0; 3])
        }
    }

    /// The direction its shade was taken for.
    pub(crate) fn with_face(mut self, face: u8) -> Self {
        self.face = face;
        self
    }

    /// Block and sky light levels `0..=15`.
    #[must_use]
    pub fn with_light(mut self, block: u8, sky: u8) -> Self {
        self.light = [block.min(15) << 4, sky.min(15) << 4];
        self
    }
}

/// One line or point of `shaders/lines.vert` (vanilla
/// `RenderPipelines.LINES` and `core/debug_point.vsh`), drawn as one quad
/// per instance: the shader puts two corners at each end, moved sideways on
/// screen by half the width.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LineSegment {
    /// Where the line starts, or the point.
    pub a: [f32; 3],
    pub color: [u8; 4],
    /// Where the line ends; a point's `a` again.
    pub b: [f32; 3],
    /// The width (a point's size) in sixteenths of a pixel.
    pub width: u16,
    /// 1 for a point.
    pub point: u8,
    _pad: u8,
}

const _: () = assert!(std::mem::size_of::<LineSegment>() == 32);
// SAFETY: `repr(C)`, every field `Pod`, and the size above is the fields' sum: no padding.
unsafe impl Pod for LineSegment {}

impl LineSegment {
    /// A line's colour and width as it carries them: what [`Self::line`]
    /// takes, worked out once for lines that share them.
    #[inline]
    pub fn style(color: [f32; 4], width: f32) -> Self {
        Self {
            a: [0.0; 3],
            color: color.map(unorm8),
            b: [0.0; 3],
            width: round_up_from_half(width.max(0.0) * 16.0)
                .min(u32::from(u16::MAX))
                .wrapping_as::<u16>(),
            point: 0,
            _pad: 0,
        }
    }

    /// The line from `a` to `b` in `style` ([`Self::style`]); `None` for a
    /// line of no length.
    #[inline]
    #[must_use]
    pub fn line(a: glam::Vec3, b: glam::Vec3, style: Self) -> Option<Self> {
        // Where `try_normalize` would give `None`, without its square root.
        let length2 = (b - a).length_squared();
        (length2 > 0.0 && length2 < f32::INFINITY).then_some(Self {
            a: a.to_array(),
            b: b.to_array(),
            ..style
        })
    }

    /// A square `size` pixels wide on screen around `at`.
    #[inline]
    #[must_use]
    pub fn point(at: glam::Vec3, color: [f32; 4], size: f32) -> Self {
        Self {
            a: at.to_array(),
            b: at.to_array(),
            point: 1,
            ..Self::style(color, size)
        }
    }
}

/// `(v.clamp(0.0, 1.0) * 255.0).round() as u8`.
#[inline]
#[must_use]
pub fn unorm8(v: f32) -> u8 {
    round_up_from_half(v.clamp(0.0, 1.0) * 255.0).wrapping_as::<u8>()
}

/// `x.round() as u32` for `x >= 0`, NaN to 0: below 2^23 the fraction is
/// exact, so comparing it to a half rounds the same, and above there is
/// none. `round` itself is a libm call on a plain x86-64 target, the bulk
/// of building a debug line.
#[inline]
fn round_up_from_half(x: f32) -> u32 {
    let whole = x.saturating_as::<u32>();
    whole.saturating_add(u32::from(x - whole.nearest_as::<f32>() >= 0.5))
}

const _: () = assert!(std::mem::size_of::<WorldVertex>() == 28);
// SAFETY: `repr(C)`, every field `Pod`, and the size above is the fields' sum: no padding.
unsafe impl Pod for WorldVertex {}

#[cfg(test)]
mod tests {
    use numerobis::elem::as_bytes;

    use super::*;

    #[test]
    fn rounding_by_hand_matches_round() {
        let mut x = 0.0f32;
        while x <= 1.0 {
            assert_eq!(unorm8(x), (x * 255.0).round().saturating_as::<u8>(), "{x}");
            x = f32::from_bits(x.to_bits() + 97);
        }
        for v in [
            -1.0,
            1.5,
            f32::NAN,
            0.5 / 255.0,
            127.5 / 255.0,
            f32::MIN_POSITIVE,
        ] {
            assert_eq!(
                unorm8(v),
                (v.clamp(0.0, 1.0) * 255.0).round().saturating_as::<u8>(),
                "{v}"
            );
        }
        for w in [0.0, 0.03125, 2.5, 2.53125, 4095.97, 1e9, f32::INFINITY] {
            let sixteenths = (w * 16.0f32)
                .round()
                .min(f32::from(u16::MAX))
                .saturating_as::<u16>();
            assert_eq!(
                round_up_from_half(w * 16.0)
                    .min(u32::from(u16::MAX))
                    .wrapping_as::<u16>(),
                sixteenths,
                "{w}"
            );
        }
    }

    #[test]
    fn a_line_keeps_its_ends_colour_and_width() {
        let (a, b) = (glam::Vec3::ZERO, glam::Vec3::new(0.0, 2.0, 0.0));
        let style = LineSegment::style([1.0, 0.0, 0.0, 0.4], 2.5);
        let line = LineSegment::line(a, b, style).unwrap();
        assert_eq!((line.a, line.b), (a.to_array(), b.to_array()));
        assert_eq!(
            (line.width, line.color, line.point),
            (40, [255, 0, 0, 102], 0)
        );
        assert!(LineSegment::line(a, a, style).is_none());
        let point = LineSegment::point(b, [1.0; 4], 2.0);
        assert_eq!(
            (point.a, point.b, point.point),
            (b.to_array(), b.to_array(), 1)
        );
    }

    #[test]
    fn terrain_quads_keep_every_field() {
        let corners = [
            CornerLight {
                block: 60,
                sky: 0,
                ao: 12,
            },
            CornerLight {
                block: 3,
                sky: 57,
                ao: 60,
            },
            CornerLight {
                block: 0,
                sky: 60,
                ao: 0,
            },
            CornerLight {
                block: 41,
                sky: 22,
                ao: 37,
            },
        ];
        let offset = 3 << 12 | 0xABC;
        let quad = TerrainQuad::new(TerrainQuad::MAX_QUADS - 1, [15, 4095, 9], corners, offset);
        assert_eq!(quad.index(), TerrainQuad::MAX_QUADS - 1);
        assert_eq!(quad.block(), [15, 4095, 9]);
        assert_eq!(quad.offset(), offset);
        for (i, corner) in corners.into_iter().enumerate() {
            assert_eq!(quad.corner(i), corner, "corner {i}");
        }
    }

    #[test]
    fn flat_light_is_whole_levels_without_occlusion() {
        let quad = TerrainQuad::new(7, [1, 2, 3], [CornerLight::flat(5, 15); 4], 0);
        for i in 0..4 {
            assert_eq!(
                quad.corner(i),
                CornerLight {
                    block: 20,
                    sky: 60,
                    ao: 60
                }
            );
        }
        assert_eq!(quad.offset(), 0);
    }

    /// The `u16`s read back as the shared quad indices would draw those
    /// quads; past 65536 vertices the list holds `u32`s.
    #[test]
    fn index_lists_draw_quads_in_the_order_given() {
        let mut list = Vec::new();
        quad_index_list([2, 0].into_iter(), 12, &mut list);
        let narrow: Vec<u16> = as_bytes(&list)
            .chunks(2)
            .map(|b| u16::from_le_bytes([b[0], b[1]]))
            .collect();
        assert_eq!(narrow, [8, 9, 10, 8, 10, 11, 0, 1, 2, 0, 2, 3]);
        assert_eq!(quads_of_index_list(&list, 12), [2, 0]);
        let far = (1 << 16) / 4;
        quad_index_list([far].into_iter(), (1 << 16) + 4, &mut list);
        let corner = far * 4;
        assert_eq!(
            list,
            [
                corner,
                corner + 1,
                corner + 2,
                corner,
                corner + 2,
                corner + 3
            ]
        );
        assert_eq!(quads_of_index_list(&list, (1 << 16) + 4), [far]);
    }
}
