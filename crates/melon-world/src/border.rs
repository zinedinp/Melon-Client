//! The world border (`WorldBorder`, as the client keeps it).

use glam::DVec3;

use crate::mesh::WorldVertex;
use crate::physics::Aabb;
use miraculix::cast::Cast;

/// `WorldBorder.MAX_SIZE`: a border this wide is no border.
const DEFAULT_SIZE: f64 = 5.999_996_8E7;
/// `WorldBorder.MAX_CENTER_COORDINATE`'s neighbour.
const DEFAULT_ABSOLUTE_MAX: i32 = 29_999_984;
/// How far the collision slabs reach out past the border.
const SLAB: f64 = 1.0e8;

/// What the server tells about the border, one packet each.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum BorderUpdate {
    Initialize {
        center: (f64, f64),
        from: f64,
        to: f64,
        ticks: i64,
        absolute_max: i32,
        warning_blocks: i32,
        warning_time: i32,
    },
    Center(f64, f64),
    Lerp {
        from: f64,
        to: f64,
        ticks: i64,
    },
    Size(f64),
    WarningTime(i32),
    WarningBlocks(i32),
}

/// `BorderStatus`: which way the border moves, by the colour of its wall.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Growing,
    Shrinking,
    Stationary,
}

impl Status {
    /// `BorderStatus.getColor`.
    #[must_use]
    pub fn color(self) -> [u8; 3] {
        match self {
            Self::Growing => [0x40, 0xFF, 0x80],
            Self::Shrinking => [0xFF, 0x30, 0x30],
            Self::Stationary => [0x20, 0xA0, 0xFF],
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct WorldBorder {
    center: (f64, f64),
    from: f64,
    to: f64,
    /// The length of the lerp, and the ticks of it still to go.
    total: i64,
    left: i64,
    absolute_max: i32,
    warning_blocks: i32,
    warning_time: i32,
}

impl Default for WorldBorder {
    fn default() -> Self {
        Self {
            center: (0.0, 0.0),
            from: DEFAULT_SIZE,
            to: DEFAULT_SIZE,
            total: 0,
            left: 0,
            absolute_max: DEFAULT_ABSOLUTE_MAX,
            warning_blocks: 5,
            warning_time: 15,
        }
    }
}

impl WorldBorder {
    pub fn apply(&mut self, update: BorderUpdate) {
        match update {
            BorderUpdate::Initialize {
                center,
                from,
                to,
                ticks,
                absolute_max,
                warning_blocks,
                warning_time,
            } => {
                self.center = center;
                self.absolute_max = absolute_max;
                self.warning_blocks = warning_blocks;
                self.warning_time = warning_time;
                self.lerp(from, to, ticks);
            }
            BorderUpdate::Center(x, z) => self.center = (x, z),
            BorderUpdate::Lerp { from, to, ticks } => self.lerp(from, to, ticks),
            BorderUpdate::Size(size) => self.lerp(size, size, 0),
            BorderUpdate::WarningTime(time) => self.warning_time = time,
            BorderUpdate::WarningBlocks(blocks) => self.warning_blocks = blocks,
        }
    }

    /// `setLerp`: from `from` to `to` over `ticks`; none at all sets it.
    fn lerp(&mut self, from: f64, to: f64, ticks: i64) {
        self.from = from;
        self.to = to;
        self.total = ticks.max(0);
        self.left = self.total;
    }

    /// `WorldBorder.tick`: one tick of the lerp.
    pub fn tick(&mut self) {
        self.left = (self.left - 1).max(0);
    }

    fn moving(&self) -> bool {
        self.total > 0 && self.left > 0
    }

    /// The width now (`getSize`).
    #[must_use]
    pub fn size(&self) -> f64 {
        if !self.moving() {
            return self.to;
        }
        let done = (self.total - self.left).nearest_as::<f64>() / self.total.nearest_as::<f64>();
        self.from + (self.to - self.from) * done
    }

    #[must_use]
    pub fn status(&self) -> Status {
        if !self.moving() || crate::same(self.from, self.to) {
            Status::Stationary
        } else if self.from < self.to {
            Status::Growing
        } else {
            Status::Shrinking
        }
    }

    /// `(min_x, min_z, max_x, max_z)`, kept within the world's edge.
    #[must_use]
    pub fn bounds(&self) -> (f64, f64, f64, f64) {
        let half = self.size() / 2.0;
        let edge = f64::from(self.absolute_max);
        (
            (self.center.0 - half).max(-edge),
            (self.center.1 - half).max(-edge),
            (self.center.0 + half).min(edge),
            (self.center.1 + half).min(edge),
        )
    }

    /// `getDistanceToBorder`: to the nearest side, negative outside.
    pub(crate) fn distance_to(&self, x: f64, z: f64) -> f64 {
        let (min_x, min_z, max_x, max_z) = self.bounds();
        (x - min_x).min(max_x - x).min((z - min_z).min(max_z - z))
    }

    /// `isWithinBounds`.
    #[must_use]
    pub fn contains(&self, x: f64, z: f64) -> bool {
        let (min_x, min_z, max_x, max_z) = self.bounds();
        x >= min_x && x < max_x && z >= min_z && z < max_z
    }

    /// How red the vignette is at `(x, z)`, `0..=1` (`Gui.updateVignette`).
    #[must_use]
    pub fn warning(&self, x: f64, z: f64) -> f32 {
        let speed = if self.moving() {
            (self.to - self.from).abs() / (self.total.nearest_as::<f64>() * 50.0)
        } else {
            0.0
        };
        let reach =
            (speed * f64::from(self.warning_time) * 1000.0).min((self.to - self.size()).abs());
        let reach = reach.max(f64::from(self.warning_blocks));
        let distance = self.distance_to(x, z);
        if distance < reach {
            (1.0 - distance / reach).nearest_as::<f32>()
        } else {
            0.0
        }
    }

    /// What stops a body inside the border from leaving it.
    #[must_use]
    pub fn collision_boxes(&self, mover: &Aabb) -> Vec<Aabb> {
        let (min_x, min_z, max_x, max_z) = self.bounds();
        let inside = mover.min.x >= min_x - 1.0e-7
            && mover.max.x <= max_x + 1.0e-7
            && mover.min.z >= min_z - 1.0e-7
            && mover.max.z <= max_z + 1.0e-7;
        if !inside {
            return Vec::new();
        }
        let slab = |min: DVec3, max: DVec3| Aabb { min, max };
        vec![
            slab(
                DVec3::new(-SLAB, -SLAB, -SLAB),
                DVec3::new(min_x, SLAB, SLAB),
            ),
            slab(
                DVec3::new(max_x, -SLAB, -SLAB),
                DVec3::new(SLAB, SLAB, SLAB),
            ),
            slab(
                DVec3::new(-SLAB, -SLAB, -SLAB),
                DVec3::new(SLAB, SLAB, min_z),
            ),
            slab(
                DVec3::new(-SLAB, -SLAB, max_z),
                DVec3::new(SLAB, SLAB, SLAB),
            ),
        ]
    }

    /// `WorldBorderRenderer.extract`'s alpha: one for every side, from the
    /// nearest; zero when the camera is deep inside or far outside.
    #[must_use]
    pub fn wall_alpha(&self, camera: DVec3, range: f64) -> f64 {
        let (min_x, min_z, max_x, max_z) = self.bounds();
        let deep_inside = camera.x < max_x - range
            && camera.x > min_x + range
            && camera.z < max_z - range
            && camera.z > min_z + range;
        let far_outside = camera.x < min_x - range
            || camera.x > max_x + range
            || camera.z < min_z - range
            || camera.z > max_z + range;
        if deep_inside || far_outside {
            return 0.0;
        }
        (1.0 - self.distance_to(camera.x, camera.z) / range)
            .powi(4)
            .clamp(0.0, 1.0)
    }

    /// `WorldBorderRenderState.closestBorder` and `WorldBorderRenderer.draw`:
    /// which sides of [`Self::wall`] are nearer than `range` (outside, all).
    #[must_use]
    pub fn wall_sides(&self, camera: DVec3, range: f64) -> [bool; 4] {
        let (min_x, min_z, max_x, max_z) = self.bounds();
        [
            max_z - camera.z,
            camera.x - min_x,
            camera.z - min_z,
            max_x - camera.x,
        ]
        .map(|distance| distance < range)
    }

    /// `WorldBorderRenderer.rebuildWorldBorderBuffer`: the four sides in
    /// `Direction.get2DDataValue` order (south, west, north, east), each
    /// from world height `-half_height` to `half_height`, `range` round
    /// the camera, relative to `origin`, uncoloured (`ColorModulator` tints
    /// them). Each wall runs its own way round, two blocks a texture and
    /// `v` growing downward, so the stripes wind round the corners.
    #[must_use]
    pub fn wall(
        &self,
        camera: DVec3,
        origin: glam::IVec3,
        range: f64,
        half_height: f64,
    ) -> [[WorldVertex; 4]; 4] {
        const OFFSET: f64 = 0.01;
        let (min_x, min_z, max_x, max_z) = self.bounds();
        let at = origin.as_dvec3();
        let (border_min_x, border_max_x) = (min_x + OFFSET, max_x - OFFSET);
        let (border_min_z, border_max_z) = (min_z + OFFSET, max_z - OFFSET);
        let lo_z = (camera.z - range).floor().max(border_min_z);
        let hi_z = (camera.z + range).ceil().min(border_max_z);
        let lo_x = (camera.x - range).floor().max(border_min_x);
        let hi_x = (camera.x + range).ceil().min(border_max_x);
        let start = |lo: f64| {
            if lo.floor().rem_euclid(2.0) == 0.0 {
                0.0
            } else {
                0.5
            }
        };
        let (u0x, u1x) = (start(lo_x), start(lo_x) + (hi_x - lo_x) * 0.5);
        let (u0z, u1z) = (start(lo_z), start(lo_z) + (hi_z - lo_z) * 0.5);
        // Vanilla's phase follows the camera when the buffer was last built;
        // a fixed one here.
        let v0 = -(half_height * 0.5).rem_euclid(1.0);
        let v1 = v0 + half_height;
        let vertex = |x: f64, y: f64, z: f64, u: f64, v: f64| WorldVertex {
            pos: (DVec3::new(x, y, z) - at).as_vec3().to_array(),
            uv: [u.nearest_as::<f32>(), v.nearest_as::<f32>()],
            color: [255; 4],
            light: WorldVertex::SENTINEL_LIGHT,
            face: 0,
            block_id: 0,
        };
        let (bottom, top) = (-half_height, half_height);
        [
            [
                vertex(lo_x, bottom, border_max_z, u0x, v1),
                vertex(hi_x, bottom, border_max_z, u1x, v1),
                vertex(hi_x, top, border_max_z, u1x, v0),
                vertex(lo_x, top, border_max_z, u0x, v0),
            ],
            [
                vertex(lo_x, bottom, lo_z, u0z, v1),
                vertex(lo_x, bottom, hi_z, u1z, v1),
                vertex(lo_x, top, hi_z, u1z, v0),
                vertex(lo_x, top, lo_z, u0z, v0),
            ],
            [
                vertex(hi_x, bottom, lo_z, u0x, v1),
                vertex(lo_x, bottom, lo_z, u1x, v1),
                vertex(lo_x, top, lo_z, u1x, v0),
                vertex(hi_x, top, lo_z, u0x, v0),
            ],
            [
                vertex(border_max_x, bottom, hi_z, u0z, v1),
                vertex(border_max_x, bottom, lo_z, u1z, v1),
                vertex(border_max_x, top, lo_z, u1z, v0),
                vertex(border_max_x, top, hi_z, u0z, v0),
            ],
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(size: f64) -> WorldBorder {
        let mut border = WorldBorder::default();
        border.apply(BorderUpdate::Size(size));
        border
    }

    #[test]
    fn the_border_grows_over_its_ticks_and_stops() {
        let mut border = WorldBorder::default();
        border.apply(BorderUpdate::Lerp {
            from: 100.0,
            to: 200.0,
            ticks: 100,
        });
        assert_eq!(border.size(), 100.0);
        assert_eq!(border.status(), Status::Growing);
        for _ in 0..50 {
            border.tick();
        }
        assert_eq!(border.size(), 150.0);
        for _ in 0..60 {
            border.tick();
        }
        assert_eq!(border.size(), 200.0);
        assert_eq!(border.status(), Status::Stationary);
    }

    #[test]
    fn distance_and_bounds_follow_centre_and_size() {
        let mut border = at(100.0);
        border.apply(BorderUpdate::Center(10.0, 0.0));
        assert_eq!(border.bounds(), (-40.0, -50.0, 60.0, 50.0));
        assert_eq!(border.distance_to(10.0, 0.0), 50.0);
        assert_eq!(border.distance_to(55.0, 0.0), 5.0);
        assert!(border.distance_to(70.0, 0.0) < 0.0);
        assert!(border.contains(0.0, 0.0) && !border.contains(60.0, 0.0));
    }

    #[test]
    fn the_vignette_reddens_inside_the_warning_distance() {
        let border = at(100.0);
        assert_eq!(border.warning(0.0, 0.0), 0.0);
        assert!((border.warning(50.0, 0.0) - 1.0).abs() < 1e-6);
        assert!((border.warning(47.5, 0.0) - 0.5).abs() < 1e-6);
    }

    #[test]
    fn a_body_inside_is_held_in_and_one_outside_is_left_alone() {
        let border = at(100.0);
        let inside = Aabb::at_feet(DVec3::new(49.0, 64.0, 0.0), 0.6, 1.8);
        let boxes = border.collision_boxes(&inside);
        assert_eq!(boxes.len(), 4);
        let outside = Aabb::at_feet(DVec3::new(80.0, 64.0, 0.0), 0.6, 1.8);
        assert_eq!(
            border.collision_boxes(&outside),
            [] as [crate::physics::Aabb; 0]
        );
    }

    #[test]
    fn the_wall_shows_only_sides_in_range_and_fades_in() {
        let border = at(100.0);
        let middle = DVec3::new(0.0, 64.0, 0.0);
        assert_eq!(border.wall_alpha(middle, 32.0), 0.0);
        let near = DVec3::new(48.0, 64.0, 0.0);
        assert!(border.wall_alpha(near, 32.0) > 0.0);
        assert_eq!(border.wall_sides(near, 32.0), [false, false, false, true]);
    }

    /// Two blocks a texture along each wall, `v` growing downward, and the
    /// north wall running from east to west.
    #[test]
    fn the_texture_runs_round_the_walls_two_blocks_a_tile() {
        let border = at(20.0);
        let wall = border.wall(DVec3::new(0.0, 64.0, 0.0), glam::IVec3::ZERO, 32.0, 128.0);
        for quad in &wall {
            let length =
                (quad[1].pos[0] - quad[0].pos[0]).abs() + (quad[1].pos[2] - quad[0].pos[2]).abs();
            assert!(((quad[1].uv[0] - quad[0].uv[0]) - length * 0.5).abs() < 1e-3);
            assert!(quad[0].uv[1] > quad[3].uv[1] && quad[0].pos[1] < quad[3].pos[1]);
        }
        let north = &wall[2];
        assert!(north[0].pos[0] > north[1].pos[0]);
    }
}
