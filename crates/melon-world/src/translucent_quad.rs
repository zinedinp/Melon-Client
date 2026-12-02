//! The translucent terrain's quads in 32 bytes each, which
//! `shaders/translucent.vert` turns into the very vertices the vertex path
//! meshes (112 bytes a quad, and 24 more of index list): a block face as
//! its [`TerrainQuad`] and the model's offset, a water face as its block,
//! side, corner heights and flow.
//!
//! Word 4's top byte tells them apart: a block face's is
//! [`BLOCK_BASE`] plus its block's id for a shader pack, a water face's
//! header keeps it below (its id is word 5's top byte). Both kinds stay
//! in the order they were meshed, so ties sort as vanilla's do.
//!
//! [`TranslucentQuad::vertices`] is the shader's arithmetic on the CPU,
//! operation for operation (no fused multiply-add), the reference
//! `vk_check` holds the shader to.

use numerobis::elem::Pod;

use crate::block_models::BlockModels;
use crate::fluid::{FluidSprites, OFFSET};
use crate::geometry::{QUAD_CORNERS, QUAD_CORNERS_FLIPPED, atlas_uv};
use crate::mesh::{MAX_BLOCK_ID, TerrainQuad, WorldVertex as Vertex};
use miraculix::cast::Cast;

/// One translucent face, 8 words.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub struct TranslucentQuad(pub [u32; 8]);

const _: () = assert!(std::mem::size_of::<TranslucentQuad>() == 32);
// SAFETY: `repr(C)` over `[u32; 8]`: no padding, every bit pattern valid.
unsafe impl Pod for TranslucentQuad {}

/// Which face of a water block, as the shader numbers them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum FluidSide {
    Up = 0,
    Down = 1,
    North = 2,
    South = 3,
    West = 4,
    East = 5,
}

impl FluidSide {
    /// Its `Direction` ordinal (down, up, north, south, west, east), as
    /// [`Vertex::face`] holds it.
    #[must_use]
    pub fn direction(self) -> u8 {
        match self {
            Self::Up => 1,
            Self::Down => 0,
            other => other as u8,
        }
    }

    const ALL: [Self; 6] = [
        Self::Up,
        Self::Down,
        Self::North,
        Self::South,
        Self::West,
        Self::East,
    ];
}

/// The sprite a water face shows, as the shader numbers them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum FluidSprite {
    Still = 0,
    Flow = 1,
    Overlay = 2,
}

/// What `FluidRenderer` decided for one water face.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FluidFace {
    /// The block, section-local `0..16`.
    pub pos: [u32; 3],
    pub side: FluidSide,
    /// Its back, the corners wound the other way.
    pub flipped: bool,
    pub sprite: FluidSprite,
    /// The bottom lifted by [`OFFSET`] (the underside drawn).
    pub bottom: bool,
    /// The top's corner heights (north-west, south-west, south-east,
    /// north-east); a side's two upper ones first.
    pub heights: [f32; 4],
    /// A flowing top's `sin` and `cos` of its angle, a quarter each.
    pub flow: Option<(f32, f32)>,
    /// `WorldVertex::color`'s RGB.
    pub color: [u8; 3],
    /// Block and sky light, `0..=15`.
    pub light: [u8; 2],
    /// Its block's id for a shader pack ([`MAX_BLOCK_ID`]), 0 without one.
    pub block_id: u8,
}

/// Word 4's top byte of a block face without an id; with one, the id is
/// added. A water face's header stays below.
pub const BLOCK_BASE: u32 = 0x10;
const _: () = assert!(BLOCK_BASE + MAX_BLOCK_ID as u32 <= 0xFF);

impl TranslucentQuad {
    /// A block face: `quad` and the offset the vertex path adds to it.
    pub fn block(quad: TerrainQuad, offset: [f32; 3]) -> Self {
        let id = u32::from(quad.block_id().min(MAX_BLOCK_ID));
        let mut words = [0; 8];
        words[..5].copy_from_slice(&quad.0);
        words[4] = words[4] & 0x00FF_FFFF | (BLOCK_BASE + id) << 24;
        words[5..].copy_from_slice(&offset.map(f32::to_bits));
        Self(words)
    }

    /// A water face.
    pub fn fluid(face: &FluidFace) -> Self {
        let [x, y, z] = face.pos;
        debug_assert!(x < 16 && y < 16 && z < 16);
        let [block, sky] = face.light.map(|l| u32::from(l.min(15)));
        let header = x
            | z << 4
            | y << 8
            | (face.side as u32) << 12
            | u32::from(face.flipped) << 15
            | (face.sprite as u32) << 16
            | u32::from(face.bottom) << 18
            | u32::from(face.flow.is_some()) << 19
            | block << 20
            | sky << 24;
        let [h0, h1, h2, h3] = face.heights.map(f32::to_bits);
        let (sin, cos) = face.flow.unwrap_or_default();
        let [red, green, blue] = face.color;
        Self([
            h0,
            h1,
            h2,
            h3,
            header,
            u32::from_le_bytes([red, green, blue, face.block_id]),
            sin.to_bits(),
            cos.to_bits(),
        ])
    }

    #[must_use]
    pub fn is_fluid(self) -> bool {
        self.0[4] >> 24 < BLOCK_BASE
    }

    /// Its block's id for a shader pack, 0 without one.
    #[must_use]
    pub fn block_id(self) -> u8 {
        if self.is_fluid() {
            (self.0[5] >> 24) as u8
        } else {
            ((self.0[4] >> 24) - BLOCK_BASE).wrapping_as::<u8>()
        }
    }

    /// The four vertices it draws, as the vertex path meshes them: a block
    /// face of section-local `y` through `models`, a water face through
    /// `sprites`.
    pub fn vertices(
        self,
        models: &BlockModels,
        sprites: &FluidSprites,
        cardinal: &[f32; 6],
    ) -> [Vertex; 4] {
        if self.is_fluid() {
            return self.fluid_vertices(sprites);
        }
        let quad = TerrainQuad([self.0[0], self.0[1], self.0[2], self.0[3], self.0[4]]);
        let [ox, oy, oz] = [self.0[5], self.0[6], self.0[7]].map(f32::from_bits);
        let [x, y, z] = quad.block();
        let at = [
            x.nearest_as::<f32>() + ox,
            (y & 15).nearest_as::<f32>() + oy,
            z.nearest_as::<f32>() + oz,
        ];
        let id = self.block_id();
        models
            .corner_vertices(quad, at, cardinal)
            .map(|v| Vertex { block_id: id, ..v })
    }

    fn fluid_vertices(self, sprites: &FluidSprites) -> [Vertex; 4] {
        let header = self.0[4];
        let x = (header & 15).nearest_as::<f32>();
        let z = (header >> 4 & 15).nearest_as::<f32>();
        let y = (header >> 8 & 15).nearest_as::<f32>();
        let side = FluidSide::ALL[(header >> 12 & 7) as usize];
        let flipped = header >> 15 & 1 != 0;
        let sprite = match header >> 16 & 3 {
            0 => sprites.water_still,
            1 => sprites.water_flow,
            _ => sprites.water_overlay,
        };
        let bottom = if header >> 18 & 1 != 0 { OFFSET } else { 0.0 };
        let flowing = header >> 19 & 1 != 0;
        let light = [(header >> 20 & 15) as u8, (header >> 24 & 15) as u8];
        let heights = [self.0[0], self.0[1], self.0[2], self.0[3]].map(f32::from_bits);
        let (sin, cos) = (f32::from_bits(self.0[6]), f32::from_bits(self.0[7]));
        let corners: [([f32; 3], [f32; 2]); 4] = match side {
            FluidSide::Up => {
                let uvs = if flowing {
                    [
                        atlas_uv(sprite, 0.5 + (-cos - sin), 0.5 + (-cos + sin)),
                        atlas_uv(sprite, 0.5 + (-cos + sin), 0.5 + (cos + sin)),
                        atlas_uv(sprite, 0.5 + (cos + sin), 0.5 + (cos - sin)),
                        atlas_uv(sprite, 0.5 + (cos - sin), 0.5 + (-cos - sin)),
                    ]
                } else {
                    [
                        atlas_uv(sprite, 0.0, 0.0),
                        atlas_uv(sprite, 0.0, 1.0),
                        atlas_uv(sprite, 1.0, 1.0),
                        atlas_uv(sprite, 1.0, 0.0),
                    ]
                };
                [
                    ([x, y + heights[0], z], uvs[0]),
                    ([x, y + heights[1], z + 1.0], uvs[1]),
                    ([x + 1.0, y + heights[2], z + 1.0], uvs[2]),
                    ([x + 1.0, y + heights[3], z], uvs[3]),
                ]
            }
            FluidSide::Down => [
                ([x, y + bottom, z], atlas_uv(sprite, 0.0, 0.0)),
                ([x + 1.0, y + bottom, z], atlas_uv(sprite, 1.0, 0.0)),
                ([x + 1.0, y + bottom, z + 1.0], atlas_uv(sprite, 1.0, 1.0)),
                ([x, y + bottom, z + 1.0], atlas_uv(sprite, 0.0, 1.0)),
            ],
            side => {
                let ([x0, z0], [x1, z1]) = match side {
                    FluidSide::North => ([x, z + OFFSET], [x + 1.0, z + OFFSET]),
                    FluidSide::South => ([x + 1.0, z + 1.0 - OFFSET], [x, z + 1.0 - OFFSET]),
                    FluidSide::West => ([x + OFFSET, z + 1.0], [x + OFFSET, z]),
                    _ => ([x + 1.0 - OFFSET, z], [x + 1.0 - OFFSET, z + 1.0]),
                };
                [
                    (
                        [x0, y + heights[0], z0],
                        atlas_uv(sprite, 0.0, (1.0 - heights[0]) * 0.5),
                    ),
                    (
                        [x1, y + heights[1], z1],
                        atlas_uv(sprite, 0.5, (1.0 - heights[1]) * 0.5),
                    ),
                    ([x1, y + bottom, z1], atlas_uv(sprite, 0.5, 0.5)),
                    ([x0, y + bottom, z0], atlas_uv(sprite, 0.0, 0.5)),
                ]
            }
        };
        let [red, green, blue, id] = self.0[5].to_le_bytes();
        let order = if flipped {
            QUAD_CORNERS_FLIPPED
        } else {
            QUAD_CORNERS
        };
        order.map(|i| {
            let (pos, uv) = corners[i];
            let mut vertex = Vertex::new(pos, uv, [0.0; 3]).with_light(light[0], light[1]);
            vertex.color = [red, green, blue, 255];
            vertex.block_id = id;
            vertex.face = side.direction();
            vertex
        })
    }
}
