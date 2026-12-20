//! The waypoints the locator bar shows (`ClientWaypointManager`, `TrackedWaypoint`).

use std::collections::HashMap;

use anyhow::{Result, bail};
use glam::{DVec3, IVec3};
use melon_assets::assets::atlas_sources::canonical;
use melon_core::math::{RAD_TO_DEG, set_brightness, wrap_degrees};
use melon_core::util::random::java_string_hash;
use melon_protocol::packet::Reader;
use miraculix::cast::Cast;
use uuid::Uuid;

/// `LocatorBar`'s brightness of a colour made from an identifier.
const ID_BRIGHTNESS: f32 = 0.9;
/// `Vec3iWaypoint.position`: an entity this many blocks away still stands for its waypoint.
const ENTITY_REACH: i32 = 3;

/// `TrackedWaypoint.identifier`.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum WaypointId {
    Entity(Uuid),
    Named(String),
}

impl WaypointId {
    /// The colour `LocatorBar` gives a waypoint whose icon has none: the identifier's Java
    /// `hashCode` at brightness 0.9.
    #[must_use]
    pub fn color(&self) -> u32 {
        let hash = match self {
            Self::Entity(uuid) => uuid_hash(*uuid),
            Self::Named(name) => java_string_hash(name),
        };
        set_brightness(0xFF00_0000 | hash.wrapping_as::<u32>(), ID_BRIGHTNESS)
    }
}

/// Java's `UUID.hashCode`.
fn uuid_hash(uuid: Uuid) -> i32 {
    let (most, least) = uuid.as_u64_pair();
    let halves = most ^ least;
    ((halves >> 32) ^ halves).wrapping_as::<i32>()
}

/// Where a waypoint is, as exactly as the server says (`TrackedWaypoint.Type`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Target {
    Empty,
    Block(IVec3),
    Chunk {
        x: i32,
        z: i32,
    },
    /// A direction only, in radians.
    Azimuth(f32),
}

/// `TrackedWaypoint`.
#[derive(Clone, Debug, PartialEq)]
pub struct Waypoint {
    pub id: WaypointId,
    /// `Waypoint.Icon.style`.
    pub style: String,
    /// `Waypoint.Icon.color`, `0xAARRGGBB`.
    pub color: Option<u32>,
    pub target: Target,
}

impl Waypoint {
    /// `TrackedWaypoint.STREAM_CODEC`.
    fn read(r: &mut Reader<'_>) -> Result<Self> {
        let id = if r.bool()? {
            WaypointId::Entity(r.uuid()?)
        } else {
            WaypointId::Named(r.string()?)
        };
        let style = canonical(&r.string()?);
        let color = if r.bool()? {
            Some(u32::from_be_bytes([0xFF, r.u8()?, r.u8()?, r.u8()?]))
        } else {
            None
        };
        let target = match r.var_int()? {
            0 => Target::Empty,
            1 => Target::Block(IVec3::new(r.var_int()?, r.var_int()?, r.var_int()?)),
            2 => Target::Chunk {
                x: r.var_int()?,
                z: r.var_int()?,
            },
            3 => Target::Azimuth(r.f32_be()?),
            other => bail!("unknown waypoint type {other}"),
        };
        Ok(Self {
            id,
            style,
            color,
            target,
        })
    }

    /// Its colour on the locator bar, `0xAARRGGBB`.
    #[must_use]
    pub fn shown_color(&self) -> u32 {
        self.color.unwrap_or_else(|| self.id.color())
    }

    /// `distanceSquared` from an entity at `from`; infinite without a place.
    #[must_use]
    pub fn distance_squared(&self, from: DVec3) -> f64 {
        match self.target {
            Target::Empty | Target::Azimuth(_) => f64::INFINITY,
            Target::Block(block) => from.distance_squared(center(block)),
            Target::Chunk { x, z } => from.distance_squared(chunk_center(x, z, from.y)),
        }
    }

    /// `yawAngleToCamera`: degrees right of where a camera at `camera` with `yaw` looks.
    /// `entity` is the eye of the entity the waypoint stands for, when
    /// [`Waypoints::stands_for`] it. NaN for an empty one.
    #[must_use]
    pub fn yaw_to_camera(&self, camera: DVec3, yaw: f32, entity: Option<DVec3>) -> f32 {
        let toward = |point: DVec3| {
            let direction = camera - point;
            // `rotateClockwise90`, then `atan2(z, x)`.
            direction.x.atan2(-direction.z).nearest_as::<f32>() * RAD_TO_DEG
        };
        let angle = match self.target {
            Target::Empty => return f32::NAN,
            Target::Azimuth(angle) => angle * RAD_TO_DEG,
            Target::Chunk { x, z } => toward(chunk_center(x, z, camera.y)),
            Target::Block(block) => toward(entity.unwrap_or_else(|| center(block))),
        };
        wrap_degrees(angle - yaw)
    }
}

/// `Vec3.atCenterOf`.
#[must_use]
pub fn center(block: IVec3) -> DVec3 {
    block.as_dvec3() + 0.5
}

/// The centre of `ChunkPos.getMiddleBlockPosition` at the block height of `y`.
fn chunk_center(x: i32, z: i32, y: f64) -> DVec3 {
    let middle = |chunk: i32| f64::from(chunk) * 16.0 + 8.5;
    DVec3::new(middle(x), y.floor() + 0.5, middle(z))
}

/// `ClientboundTrackedWaypointPacket`.
#[derive(Clone, Debug, PartialEq)]
pub enum WaypointUpdate {
    Track(Waypoint),
    Untrack(WaypointId),
    Update(Waypoint),
}

impl WaypointUpdate {
    /// The packet's body.
    ///
    /// # Errors
    ///
    /// When it is cut short or its waypoint's type is unknown.
    pub fn read(r: &mut Reader<'_>) -> Result<Self> {
        // `ByIdMap.OutOfBoundsStrategy.WRAP`.
        let operation = r.var_int()?.rem_euclid(3);
        let waypoint = Waypoint::read(r)?;
        Ok(match operation {
            0 => Self::Track(waypoint),
            1 => Self::Untrack(waypoint.id),
            _ => Self::Update(waypoint),
        })
    }
}

/// `ClientWaypointManager`.
#[derive(Debug, Default)]
pub struct Waypoints(HashMap<WaypointId, Waypoint>);

impl Waypoints {
    pub fn apply(&mut self, update: WaypointUpdate) {
        match update {
            WaypointUpdate::Track(waypoint) => {
                self.0.insert(waypoint.id.clone(), waypoint);
            }
            WaypointUpdate::Untrack(id) => {
                self.0.remove(&id);
            }
            WaypointUpdate::Update(new) => self.update(&new),
        }
    }

    /// `TrackedWaypoint.update`: moves one of the same type; its icon stays.
    fn update(&mut self, new: &Waypoint) {
        let Some(old) = self.0.get_mut(&new.id) else {
            return;
        };
        if std::mem::discriminant(&old.target) == std::mem::discriminant(&new.target) {
            old.target = new.target;
        } else {
            melon_base::warn!("Waypoint update of another type: {:?}", new.target);
        }
    }

    /// `hasWaypoints`.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Whether the entity `uuid` in `block` stands for its waypoint, which is then where the
    /// entity is drawn instead of the block the server last sent.
    #[must_use]
    pub fn stands_for(&self, uuid: Uuid, block: IVec3) -> bool {
        self.0
            .get(&WaypointId::Entity(uuid))
            .is_some_and(|waypoint| match waypoint.target {
                Target::Block(at) => (block - at).abs().element_sum() <= ENTITY_REACH,
                _ => false,
            })
    }

    /// `forEachWaypoint`: each with its squared distance from `from`, the farthest first.
    #[must_use]
    pub fn farthest_first(&self, from: DVec3) -> Vec<(&Waypoint, f64)> {
        let mut sorted: Vec<_> = self
            .0
            .values()
            .map(|waypoint| (waypoint, waypoint.distance_squared(from)))
            .collect();
        sorted.sort_by(|a, b| b.1.total_cmp(&a.1));
        sorted
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entity(uuid: &str) -> WaypointId {
        WaypointId::Entity(uuid.parse().unwrap())
    }

    fn at(target: Target) -> Waypoint {
        Waypoint {
            id: WaypointId::Named("base".into()),
            style: "minecraft:default".into(),
            color: None,
            target,
        }
    }

    /// What the 26.4.1 jar's `ARGB.setBrightness(ARGB.color(255, id.hashCode()), 0.9F)` returns.
    #[test]
    fn colours_of_identifiers_are_vanillas() {
        for (uuid, color) in [
            ("069a79f4-44e9-4726-a5be-fca90e38aaf5", 0xFFE6_6185),
            ("853c80ef-3c37-49fd-aa49-938b674adae6", 0xFF0E_E6E4),
            ("61699b2e-d327-4a01-9f1e-0ea8c3f06bc6", 0xFFCC_E653),
            ("00000000-0000-0000-0000-000000000000", 0xFFE6_E6E6),
            ("ffffffff-0000-0000-0000-000000123456", 0xFFE6_C5A4),
        ] {
            assert_eq!(entity(uuid).color(), color, "{uuid}");
        }
        for (name, color) in [
            ("base", 0xFF33_07E6),
            ("spawn", 0xFF80_E674),
            ("Ä€", 0xFF00_7CE6),
        ] {
            assert_eq!(WaypointId::Named(name.into()).color(), color, "{name}");
        }
    }

    #[test]
    fn a_waypoint_is_tracked_moved_and_dropped() {
        let mut head = vec![1];
        head.extend([7; 16]);
        head.push(17);
        head.extend(b"minecraft:default");
        head.extend([1, 0x12, 0x34, 0x56]);
        let packet = |operation: u8, target: &[u8]| {
            let body = [&[operation], head.as_slice(), target].concat();
            WaypointUpdate::read(&mut Reader::new(&body)).unwrap()
        };
        let mut waypoints = Waypoints::default();
        waypoints.apply(packet(2, &[1, 1, 2, 3]));
        assert!(waypoints.is_empty(), "nothing to update yet");
        waypoints.apply(packet(0, &[1, 1, 2, 3]));
        waypoints.apply(packet(2, &[1, 4, 5, 6]));
        waypoints.apply(packet(2, &[2, 9, 9]));
        let shown = waypoints.farthest_first(DVec3::ZERO);
        assert_eq!(shown[0].0.target, Target::Block(IVec3::new(4, 5, 6)));
        assert_eq!(shown[0].0.shown_color(), 0xFF12_3456);
        let uuid = Uuid::from_bytes([7; 16]);
        assert!(waypoints.stands_for(uuid, IVec3::new(4, 7, 7)));
        assert!(!waypoints.stands_for(uuid, IVec3::new(4, 7, 8)));
        waypoints.apply(packet(1, &[0]));
        assert!(waypoints.is_empty());
    }

    #[test]
    fn angles_are_measured_from_the_cameras_yaw() {
        let camera = DVec3::new(0.5, 64.0, 0.5);
        let angle = |target, yaw| at(target).yaw_to_camera(camera, yaw, None);
        let south = Target::Block(IVec3::new(0, 64, 10));
        assert_eq!(angle(south, 0.0), 0.0);
        assert_eq!(angle(south, 90.0), -90.0);
        assert_eq!(angle(Target::Block(IVec3::new(-10, 64, 0)), 0.0), 90.0);
        assert_eq!(angle(Target::Azimuth(std::f32::consts::PI), -180.0), 0.0);
        assert!(angle(Target::Empty, 0.0).is_nan());
        let moved = at(south).yaw_to_camera(camera, 0.0, Some(DVec3::new(-9.5, 0.0, 0.5)));
        assert_eq!(moved, 90.0);
    }
}
