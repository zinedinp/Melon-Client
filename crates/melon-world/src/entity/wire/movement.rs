//! How the server moves entities in 26.3.

use anyhow::{Result, bail};

use super::spawn::unpack_degrees;
use melon_protocol::packet::Reader;
use miraculix::cast::Cast;

/// `PositionPath` and `VecDelta`: one move, or several with the ticks each takes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PositionPath<P> {
    Linear(P),
    /// Never without a step.
    Stepped {
        steps: Vec<(P, u32)>,
        /// Drops what is left of the path before.
        start_immediately: bool,
    },
}

impl<P: Copy> PositionPath<P> {
    /// The same path with each point put through `f`, in order.
    pub(crate) fn map<Q>(&self, mut f: impl FnMut(P) -> Q) -> PositionPath<Q> {
        match self {
            Self::Linear(to) => PositionPath::Linear(f(*to)),
            Self::Stepped {
                steps,
                start_immediately,
            } => PositionPath::Stepped {
                steps: steps.iter().map(|&(to, ticks)| (f(to), ticks)).collect(),
                start_immediately: *start_immediately,
            },
        }
    }
}

/// `ClientboundMoveEntityPacket.Pos`, `PosRot` and `Rot`.
#[derive(Clone, Debug, PartialEq)]
pub struct MoveEntity {
    pub id: i32,
    /// `VecDelta`; `None` for a `Rot`.
    pub delta: Option<PositionPath<[i16; 3]>>,
    /// Yaw and pitch, degrees.
    pub rotation: Option<[f32; 2]>,
    pub on_ground: bool,
}

/// An absolute position with its rotation: `ClientboundEntityPositionSyncPacket`
#[derive(Clone, Debug, PartialEq)]
pub struct SetPosition {
    pub id: i32,
    pub pos: PositionPath<[f64; 3]>,
    pub yaw: f32,
    pub pitch: f32,
    /// `Relative` bits of a teleport (0 for a sync).
    pub relative: i32,
    pub on_ground: bool,
    /// The velocity a teleport carries (`PositionMoveRotation.deltaMovement`);
    pub velocity: Option<[f64; 3]>,
    /// The head's yaw a position sync carries since 26.4 (`yHeadRot`),
    /// lerped to like `ClientboundRotateHeadPacket`'s.
    pub head_yaw: Option<f32>,
}

/// `Relative`'s bits, as `ClientboundPlayerPositionPacket` has them too.
pub mod relative {
    pub const X: i32 = 1 << 0;
    pub const Y: i32 = 1 << 1;
    pub const Z: i32 = 1 << 2;
    pub(crate) const Y_ROT: i32 = 1 << 3;
    pub(crate) const X_ROT: i32 = 1 << 4;
    pub const DELTA_X: i32 = 1 << 5;
    pub const DELTA_Y: i32 = 1 << 6;
    pub const DELTA_Z: i32 = 1 << 7;
    /// `Relative.ROTATE_DELTA`: the kept speed turns with the new look.
    pub const ROTATE_DELTA: i32 = 1 << 8;
}

/// The packed var-int in front of a delta: on ground, and how many steps.
fn properties(r: &mut Reader<'_>) -> Result<(bool, usize)> {
    let properties = (r.var_int()?).wrapping_as::<u32>();
    Ok((properties & 1 != 0, (properties >> 1) as usize))
}

/// `VecDelta.read`.
fn vec_delta(r: &mut Reader<'_>, steps: usize) -> Result<PositionPath<[i16; 3]>> {
    let short3 =
        |r: &mut Reader<'_>| Ok::<_, anyhow::Error>([r.i16_be()?, r.i16_be()?, r.i16_be()?]);
    if steps == 0 {
        return Ok(PositionPath::Linear(short3(r)?));
    }
    let start_immediately = r.bool()?;
    if steps > r.remaining().len() / 7 {
        bail!("VecDelta of {steps} steps");
    }
    let steps = (0..steps)
        .map(|_| {
            let ticks = step_ticks(r)?;
            Ok((short3(r)?, ticks))
        })
        .collect::<Result<_>>()?;
    Ok(PositionPath::Stepped {
        steps,
        start_immediately,
    })
}

/// How long a step takes, at least a tick.
fn step_ticks(r: &mut Reader<'_>) -> Result<u32> {
    Ok(r.var_int()?.max(1).unsigned_abs())
}

pub(super) fn read_move_pos(r: &mut Reader<'_>, with_rotation: bool) -> Result<MoveEntity> {
    let id = r.var_int()?;
    let (on_ground, steps) = properties(r)?;
    let delta = vec_delta(r, steps)?;
    let rotation = if with_rotation {
        let yaw = unpack_degrees(r.u8()?);
        Some([yaw, unpack_degrees(r.u8()?)])
    } else {
        None
    };
    Ok(MoveEntity {
        id,
        delta: Some(delta),
        rotation,
        on_ground,
    })
}

pub(super) fn read_move_rot(r: &mut Reader<'_>) -> Result<MoveEntity> {
    let id = r.var_int()?;
    let on_ground = r.bool()?;
    let yaw = unpack_degrees(r.u8()?);
    let pitch = unpack_degrees(r.u8()?);
    Ok(MoveEntity {
        id,
        delta: None,
        rotation: Some([yaw, pitch]),
        on_ground,
    })
}

/// `ClientboundEntityPositionSyncPacket`: a `PositionPath`.
pub(super) fn read_position_sync(r: &mut Reader<'_>) -> Result<SetPosition> {
    let id = r.var_int()?;
    let pos = match r.var_int()? {
        0 => PositionPath::Linear(r.vec3_f64()?),
        1 => {
            let count = r.list_count()?;
            if count == 0 {
                bail!("empty position path");
            }
            let steps = (0..count)
                .map(|_| Ok((r.vec3_f64()?, step_ticks(r)?)))
                .collect::<Result<_>>()?;
            PositionPath::Stepped {
                steps,
                start_immediately: r.bool()?,
            }
        }
        other => bail!("position path type {other}"),
    };
    let yaw = r.f32_be()?;
    let pitch = r.f32_be()?;
    let head_yaw = r.f32_be()?;
    Ok(SetPosition {
        id,
        pos,
        yaw,
        pitch,
        relative: 0,
        on_ground: r.bool()?,
        velocity: None,
        head_yaw: Some(head_yaw),
    })
}

/// `ClientboundTeleportEntityPacket`.
pub(super) fn read_teleport(r: &mut Reader<'_>) -> Result<SetPosition> {
    let id = r.var_int()?;
    let pos = PositionPath::Linear(r.vec3_f64()?);
    let delta = r.vec3_f64()?;
    let yaw = r.f32_be()?;
    let pitch = r.f32_be()?;
    let relative = r.i32_be()?;
    Ok(SetPosition {
        id,
        pos,
        yaw,
        pitch,
        relative,
        on_ground: r.bool()?,
        velocity: Some(delta),
        head_yaw: None,
    })
}

/// `ClientboundRotateHeadPacket`: the head's yaw, degrees.
pub(super) fn read_rotate_head(r: &mut Reader<'_>) -> Result<(i32, f32)> {
    Ok((r.var_int()?, unpack_degrees(r.u8()?)))
}
