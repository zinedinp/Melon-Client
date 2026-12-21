//! Vanilla `Camera` and `CameraType`.

use glam::{DVec3, Mat4, Vec3};

use melon_core::math::euler::{self, Look, Orientation};

use super::InWorld;
use melon_core::math::angle::{self, Rotation};
use melon_world::bed;
use melon_world::culling::frustum::Frustum;
use melon_world::entity::kind::EntityKind;
use melon_world::entity::tracker::ClientEntity;
use melon_world::level::Level;
use melon_world::pick;
use melon_world::player::{MoveInput, PlayerState};
use melon_world::projection::world_projection;
use miraculix::cast::Cast;

/// Matches vanilla's `CameraType`: `F5` cycles through all three.
#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub enum CameraMode {
    #[default]
    FirstPerson,
    /// Normal over-the-shoulder chase camera, behind the player.
    ThirdPersonBack,
    /// The "selfie" view.
    ThirdPersonFront,
}

impl melon_core::cycle::Cycle for CameraMode {
    const ALL: &'static [Self] = &[
        CameraMode::FirstPerson,
        CameraMode::ThirdPersonBack,
        CameraMode::ThirdPersonFront,
    ];
}

/// One frame's camera.
pub struct Camera {
    /// `Camera.position`, in doubles: everything drawn is made relative
    /// to it before it reaches a float, so the view stays exact however
    /// far out the player is.
    pub position: DVec3,
    /// Its rotation and axes, as `Camera.setRotation` works them out.
    pub orientation: Orientation,
    /// `Camera.getViewRotationMatrix`: from world space relative to
    /// [`Self::position`] to camera space. No translation.
    pub view: Mat4,
    /// Vertical field of view, degrees.
    pub fov: f32,
    /// Far plane, blocks.
    pub far: f32,
    /// `GameRenderer.bobView`, between the projection and the view.
    pub bob: Mat4,
}

impl Camera {
    /// A camera at `position` looking `look`'s way.
    #[must_use]
    pub fn new(position: DVec3, look: Look, fov: f32, far: f32) -> Self {
        let orientation = Orientation::new(look);
        Self {
            position,
            orientation,
            view: orientation.view,
            fov,
            far,
            bob: Mat4::IDENTITY,
        }
    }

    /// `Camera.alignWithEntity` of the player: at the eye, or pulled back along (or
    /// against) the look by `getMaxZoom`, as far as the blocks allow. Asleep, along the bed.
    ///
    /// `view` is the window's aspect ratio and the FOV option, for the jitter of the collision
    /// rays (`getMaxZoom`'s `collisionFov`). `mount` is the scale and `CAMERA_DISTANCE` of
    /// the living vehicle the player rides.
    #[must_use]
    pub fn follow(
        player: &PlayerState,
        level: &Level,
        (mode, fov, far): (CameraMode, f32, f32),
        view: (f32, f32),
        mount: Option<(f32, f32)>,
    ) -> Self {
        let scale = player.scale().nearest_as::<f32>();
        let distance = player.attributes().camera_distance().nearest_as::<f32>();
        let subject = Subject {
            eye: player.camera_eye(),
            look: player.view_angles(),
            distance: reach((scale, distance), mount),
            bed: player.bed().map(|bed| bed_y_rot(level, bed)),
        };
        Self::align(&subject, level, (mode, fov, far), view)
    }

    /// `Camera.alignWithEntity` of a tracked camera entity (`setCameraEntity`): its
    /// eye `eye_height` blocks over its feet, its `CAMERA_DISTANCE` and its living vehicle's.
    #[must_use]
    pub fn follow_entity(
        entity: &ClientEntity,
        (eye_height, partial): (f32, f32),
        level: &Level,
        (mode, fov, far): (CameraMode, f32, f32),
        view: (f32, f32),
        mount: Option<(f32, f32)>,
    ) -> Self {
        let subject = Subject {
            eye: entity.pos(partial) + DVec3::Y * f64::from(eye_height),
            look: entity.view_look(partial),
            distance: reach(entity.camera_reach(), mount),
            bed: entity
                .appearance
                .sleeping_pos
                .map(|bed| bed_y_rot(level, bed)),
        };
        Self::align(&subject, level, (mode, fov, far), view)
    }

    /// `Camera.alignWithEntity` past the entity: mirrored and pulled back when
    /// detached, or turned along the bed.
    fn align(
        subject: &Subject,
        level: &Level,
        (mode, fov, far): (CameraMode, f32, f32),
        (aspect, option_fov): (f32, f32),
    ) -> Self {
        let eye = subject.eye;
        let look = match mode {
            CameraMode::ThirdPersonFront => subject.look.mirrored(),
            _ => subject.look,
        };
        let mut camera = Self::new(eye, look, fov, far);
        if mode != CameraMode::FirstPerson {
            let clip =
                |from: DVec3, to: DVec3| pick::clip_blocks(level, from, to).map(|h| h.location);
            let jitter = jitter_scale(fov.max(option_fov), aspect);
            let zoom = max_zoom(eye, camera.forward(), subject.distance, jitter, clip);
            camera.position = eye + camera.offset(-zoom, 0.0, 0.0);
        } else if let Some(y_rot) = subject.bed {
            // Looking toward the foot of the bed, a little above the pillow.
            camera = Self::new(eye, Look::new(y_rot, 0.0), fov, far);
            camera.position += camera.offset(0.0, 0.15, 0.0);
        }
        camera
    }

    /// `Camera.move`'s offset: `forwards`, `up` and `right` along the
    /// camera's own axes.
    #[must_use]
    pub fn offset(&self, forwards: f32, up: f32, right: f32) -> DVec3 {
        euler::transform(self.orientation.rotation, Vec3::new(right, up, -forwards)).as_dvec3()
    }

    /// `point` relative to the camera, in the floats the GPU takes.
    #[inline]
    #[must_use]
    pub fn relative(&self, point: DVec3) -> Vec3 {
        (point - self.position).as_vec3()
    }

    /// Where the camera looks, in world space (`Camera.forwards`).
    #[must_use]
    pub fn forward(&self) -> Vec3 {
        self.orientation.forwards
    }

    /// The camera's up, in world space.
    #[must_use]
    pub fn up(&self) -> Vec3 {
        self.orientation.up
    }

    /// The camera's left, in world space.
    #[must_use]
    pub fn left(&self) -> Vec3 {
        self.orientation.left
    }

    /// `Camera.yRot` and `xRot`, as vanilla's billboards turn to them.
    #[must_use]
    pub fn look(&self) -> Look {
        self.orientation.look
    }

    /// `Camera.getNearPlane`.
    #[must_use]
    pub fn near_plane(&self, aspect: f32) -> [Vec3; 5] {
        let near = melon_world::projection::WORLD_Z_NEAR;
        let half_height = (self.fov.to_radians() / 2.0).tan() * near;
        let half_width = half_height * aspect;
        let forward = self.forward() * near;
        let (up, left) = (self.up() * half_height, self.left() * half_width);
        [
            forward,
            forward + up + left,
            forward + up - left,
            forward - up + left,
            forward - up - left,
        ]
    }

    /// The view volume for a framebuffer of this `aspect`, relative to [`Self::position`]
    /// (`Frustum.prepare`).
    #[must_use]
    pub fn frustum(&self, aspect: f32) -> Frustum {
        self.frustum_with_fov(aspect, self.fov)
    }

    /// [`Self::frustum`] for another field of view.
    #[must_use]
    pub fn frustum_with_fov(&self, aspect: f32, fov: f32) -> Frustum {
        Frustum::from_view_projection(
            world_projection(fov, aspect, self.far) * self.bob * self.view,
        )
    }
}

/// What `Camera.alignWithEntity` follows.
struct Subject {
    eye: DVec3,
    look: Look,
    /// How far back a detached view goes, before the blocks.
    distance: f32,
    /// Asleep: the yaw along the bed (`getBedOrientation`).
    bed: Option<f32>,
}

/// `Minecraft.cameraEntity` when it isn't the player.
#[derive(Clone)]
pub(super) struct Spectated {
    id: i32,
    /// The entity as the level removed it: vanilla's camera keeps looking through it,
    /// frozen, until the server names another.
    removed: Option<Box<ClientEntity>>,
    /// `GameRenderer.spectatedEntityPostEffect`, set with it and cleared by leaving first
    /// person.
    effect: Option<&'static str>,
    /// `GameRenderer.spectatedEntityEffectActive`.
    effect_active: bool,
}

impl Spectated {
    fn new(id: i32, kind: EntityKind) -> Self {
        Self {
            id,
            removed: None,
            effect: post_effect_of(kind),
            effect_active: true,
        }
    }
}

/// `GameRenderer.checkEntityPostEffect`: a creeper's, a spider's or an enderman's view.
const fn post_effect_of(kind: EntityKind) -> Option<&'static str> {
    match kind {
        EntityKind::Creeper => Some("minecraft:creeper"),
        EntityKind::Spider | EntityKind::CaveSpider => Some("minecraft:spider"),
        EntityKind::Enderman => Some("minecraft:invert"),
        _ => None,
    }
}

/// `handleSetCamera`: the camera entity after the packet names `id` of `kind`; `None` is
/// the player (`own`), and an entity the level lacks (`kind` `None`) changes nothing.
fn next_camera(
    current: Option<Spectated>,
    id: i32,
    own: i32,
    kind: Option<EntityKind>,
) -> Option<Spectated> {
    if id == own {
        None
    } else if let Some(kind) = kind {
        Some(Spectated::new(id, kind))
    } else {
        current
    }
}

/// `Camera.alignWithEntity`'s distance for `getMaxZoom`: the scale by `CAMERA_DISTANCE`
/// of the entity, or of its living vehicle if that is farther.
fn reach((scale, distance): (f32, f32), mount: Option<(f32, f32)>) -> f32 {
    let (mount_scale, mount_distance) = mount.unwrap_or((scale, distance));
    (scale * distance).max(mount_scale * mount_distance)
}

/// 26.4 `getMaxZoom`'s `jitterScale`: the length to the near plane's corner at `fov`, at
/// least 0.1, so a wide view can't see past a wall the rays missed.
#[must_use]
pub fn jitter_scale(fov: f32, aspect: f32) -> f32 {
    let near = melon_world::projection::WORLD_Z_NEAR;
    let half_height = (fov.to_radians() / 2.0).tan() * near;
    let half_width = half_height * aspect;
    // `forward + up + left` of unit axes at right angles.
    let corner = (near * near + half_height * half_height + half_width * half_width).sqrt();
    corner.max(0.1)
}

/// `Camera.getMaxZoom`: how far behind `eye` (against `forward`) the
/// camera can go, at most `distance`, before a block is in the way of
/// any corner of a cube `2 * jitter` wide around it. 26.4 measures each hit from its own ray's
/// start.
pub fn max_zoom(
    eye: DVec3,
    forward: Vec3,
    distance: f32,
    jitter: f32,
    clip: impl Fn(DVec3, DVec3) -> Option<DVec3>,
) -> f32 {
    let mut distance = distance;
    for corner in 0..8 {
        let offset = Vec3::new(
            ((corner & 1) * 2 - 1).nearest_as::<f32>(),
            (((corner >> 1) & 1) * 2 - 1).nearest_as::<f32>(),
            (((corner >> 2) & 1) * 2 - 1).nearest_as::<f32>(),
        ) * jitter;
        let from = eye + offset.as_dvec3();
        let to = from + forward.as_dvec3() * f64::from(-distance);
        if let Some(hit) = clip(from, to) {
            let squared = hit.distance_squared(from).nearest_as::<f32>();
            if squared < distance * distance {
                distance = squared.sqrt();
            }
        }
    }
    distance
}

/// `Camera.alignWithEntity`'s turn of a sleeper whose head is at `bed`: toward the foot
/// (`getBedOrientation`), 0 once the bed is gone.
fn bed_y_rot(level: &Level, bed: [i32; 3]) -> f32 {
    bed::orientation(level, bed).map_or(0.0, |bed| bed.y_rot() - 180.0)
}

/// `Camera.MAX_FOV`: the widest view after the effects (26.4.1).
const MAX_FOV: f32 = 135.0;

/// `Camera.fovModifier`'s bounds.
const FOV_MODIFIER_RANGE: (f32, f32) = (0.1, 1.5);

/// `Camera.fovModifier` and `oldFovModifier`: the smoothed share of the
/// field of view that sprinting, flying and aiming a bow take.
///
/// Vanilla's `Camera` lives as long as the game: the modifier starts at 0
/// (Java's default) and carries over from one world into the next, so a
/// sprint's wider view is still there on the next world's first tick. The
/// app keeps it between worlds ([`super::Lasting`]).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FovState {
    modifier: f32,
    old: f32,
}

impl InWorld {
    /// `handleSetCamera`'s `Minecraft.setCameraEntity`: a tracked entity's view, or the
    /// player's again; an id the level lacks is ignored.
    pub(super) fn set_camera_entity(&mut self, id: i32) {
        let own = self.joined.session.info.entity_id;
        let kind = self.entities.get(id).map(|entity| entity.kind);
        self.camera_entity = next_camera(self.camera_entity.take(), id, own, kind);
    }

    /// `Minecraft.getCameraEntity` when it isn't the player, also once removed.
    pub(super) fn camera_entity(&self) -> Option<&ClientEntity> {
        let spectated = self.camera_entity.as_ref()?;
        spectated
            .removed
            .as_deref()
            .or_else(|| self.entities.get(spectated.id))
    }

    /// The camera entity's id; `None` is the player.
    pub(super) fn camera_entity_id(&self) -> Option<i32> {
        self.camera_entity.as_ref().map(|spectated| spectated.id)
    }

    /// `ClientLevel.removeEntity` of the camera entity: the camera holds on to it.
    pub(super) fn keep_removed_camera_entity(&mut self, removed: &[i32]) {
        if let Some(spectated) = &mut self.camera_entity
            && spectated.removed.is_none()
            && removed.contains(&spectated.id)
        {
            spectated.removed = self.entities.get(spectated.id).cloned().map(Box::new);
        }
    }

    /// `Camera.tick`'s eye height, easing toward the camera entity's.
    pub(super) fn tick_camera_eye(&mut self) {
        match self.camera_entity().map(ClientEntity::eye_height) {
            Some(height) => self.player.tick_camera_eye_toward(height),
            None => self.player.tick_camera_eye(),
        }
    }

    /// `Camera.alignWithEntity` of the player, or of the camera entity.
    pub(super) fn follow_camera_entity(
        &self,
        lens: (CameraMode, f32, f32),
        view: (f32, f32),
        partial: f32,
    ) -> Camera {
        let Some(entity) = self.camera_entity() else {
            let mount = self.entities.own_vehicle_camera();
            return Camera::follow(&self.player, &self.level, lens, view, mount);
        };
        let (old, now) = self.player.camera_eye_heights();
        let eye_height = old + (now - old) * partial;
        let mount = entity
            .vehicle
            .and_then(|id| self.entities.get(id))
            .filter(|vehicle| vehicle.is_living())
            .map(ClientEntity::camera_reach);
        Camera::follow_entity(
            entity,
            (eye_height, partial),
            &self.level,
            lens,
            view,
            mount,
        )
    }

    /// The spectated entity's post effect, while on (`GameRenderer.update`).
    pub(super) fn spectated_post_effect(&self) -> Option<&'static str> {
        let spectated = self.camera_entity.as_ref()?;
        spectated.effect.filter(|_| spectated.effect_active)
    }

    /// `GameRenderer.toggleSpectatorPostEffect`.
    pub(super) fn toggle_spectator_post_effect(&mut self) {
        if let Some(spectated) = &mut self.camera_entity {
            spectated.effect_active = !spectated.effect_active;
        }
    }

    /// `keyTogglePerspective`: into first person `checkEntityPostEffect` sets the camera
    /// entity's effect again, out of it clears it.
    pub(super) fn cycle_camera_mode(&mut self) {
        let was_first = self.camera_mode == CameraMode::FirstPerson;
        self.camera_mode = melon_core::cycle::Cycle::next(self.camera_mode);
        let first = self.camera_mode == CameraMode::FirstPerson;
        if was_first == first {
            return;
        }
        let kind = self.camera_entity().map(|entity| entity.kind);
        if let Some(spectated) = &mut self.camera_entity {
            spectated.effect = kind.filter(|_| first).and_then(post_effect_of);
            spectated.effect_active = true;
        }
    }

    /// Whether the player's own body may be drawn: `LevelExtractor` draws the local player
    /// only as the camera entity.
    pub(super) fn own_is_camera(&self) -> bool {
        self.camera_entity.is_none()
    }

    /// `LocalPlayer.applyInput`: the keys move the player only while it is the camera.
    pub(super) fn camera_move_input(&self, input: MoveInput) -> MoveInput {
        if self.own_is_camera() {
            return input;
        }
        MoveInput {
            forward: 0.0,
            strafe: 0.0,
            jump: false,
            ..input
        }
    }

    /// `Camera.tickFov`.
    pub(super) fn tick_fov(&mut self, effect_scale: f32) {
        let target = self.target_fov_modifier(effect_scale);
        self.fov.old = self.fov.modifier;
        self.fov.modifier += (target - self.fov.modifier) * 0.5;
        self.fov.modifier = self
            .fov
            .modifier
            .clamp(FOV_MODIFIER_RANGE.0, FOV_MODIFIER_RANGE.1);
    }

    /// `AbstractClientPlayer.getFieldOfViewModifier`.
    fn target_fov_modifier(&self, effect_scale: f32) -> f32 {
        // `Camera.tickFov`: 1 unless the player is the camera.
        if !self.own_is_camera() {
            return 1.0;
        }
        let mut modifier = self.player.fov_modifier();
        if let Some(using) = self.hands.using {
            if using.item_use.animation == melon_world::player::hands::UseAnimation::Bow {
                let used = (using.item_use.duration - using.remaining).nearest_as::<f32>();
                let scale = (used / 20.0).min(1.0);
                modifier *= 1.0 - scale * scale * 0.15;
            } else if self.camera_mode == CameraMode::FirstPerson
                && self.hand_stack(using.hand).item.registry_key == "spyglass"
            {
                return 0.1;
            }
        }
        1.0 + (modifier - 1.0) * effect_scale
    }

    /// `Camera.calculateFov`'s `min(MAX_FOV, fov * lerp(partialTicks, old, new))`.
    ///
    /// Before the game's first tick both are 0, as in vanilla; the floor
    /// keeps that frame's projection finite (vanilla's would divide by 0).
    pub(super) fn fov_with_effects(&self, fov: f32, partial: f32) -> f32 {
        let modifier = self.fov.old + (self.fov.modifier - self.fov.old) * partial;
        (fov * modifier.max(FOV_MODIFIER_RANGE.0)).min(MAX_FOV)
    }

    /// `Camera.extractRenderState`'s hurt and death of the camera entity, `None` when it
    /// isn't living.
    pub(super) fn camera_wince(&self, partial: f32) -> Option<Wince> {
        let Some(entity) = self.camera_entity() else {
            return Some(Wince {
                dying: (self.status.health <= 0.0)
                    .then(|| self.body.death.nearest_as::<f32>() + partial),
                hurt: self.body.hurt.nearest_as::<f32>() - partial,
                hurt_dir: self.body.hurt_dir,
            });
        };
        if !entity.is_living() {
            return None;
        }
        let (hurt, death, hurt_dir) = entity.hurt_and_death();
        Some(Wince {
            dying: entity
                .appearance
                .dying()
                .then(|| death.nearest_as::<f32>() + partial),
            hurt: hurt.nearest_as::<f32>() - partial,
            hurt_dir,
        })
    }
}

/// `CameraEntityRenderState`'s hurt and death of a living camera entity.
#[derive(Clone, Copy, Debug)]
pub struct Wince {
    /// `deathTime` plus the partial tick while `isDeadOrDying`.
    pub dying: Option<f32>,
    /// `hurtTime` less the partial tick.
    pub hurt: f32,
    /// `hurtDir`.
    pub hurt_dir: f32,
}

impl Wince {
    /// `GameRenderer.bobHurt`.
    #[must_use]
    pub fn bob(self, strength: f32) -> Mat4 {
        let mut bob = Mat4::IDENTITY;
        if let Some(death) = self.dying {
            let duration = death.min(20.0);
            bob *= Mat4::rot_z_deg(40.0 - 8000.0 / (duration + 200.0));
        }
        if self.hurt >= 0.0 {
            let hurt = self.hurt / melon_world::entity::tracker::HURT_DURATION.nearest_as::<f32>();
            let hurt = angle::sin(hurt * hurt * hurt * hurt * angle::PI);
            bob *= Mat4::rot_y_deg(-self.hurt_dir)
                * Mat4::rot_z_deg(-hurt * 14.0 * strength)
                * Mat4::rot_y_deg(self.hurt_dir);
        }
        bob
    }
}

/// `Camera.modifyFovBasedOnDeathOrFluid`: 26.4 scales the death zoom by `effect_scale`
/// (the FOV Effects option).
#[must_use]
pub fn dying_fov(fov: f32, death_time: f32, effect_scale: f32) -> f32 {
    let duration = death_time.min(20.0);
    let death_zoom = (1.0 - 500.0 / (duration + 500.0)) * 2.0 + 1.0;
    fov / (1.0 + (death_zoom - 1.0) * effect_scale)
}

/// `GameRenderer.getDepthFar`.
#[must_use]
pub fn far_plane(render_distance: u8) -> f32 {
    (f32::from(render_distance) * 16.0 * 4.0).max(256.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use melon_core::math::angle::{HALF_PI, Rotation};

    /// A wall at `x = wall`, hit by any segment crossing it.
    fn wall(wall: f64) -> impl Fn(DVec3, DVec3) -> Option<DVec3> {
        move |from, to| {
            let (low, high) = (from.x.min(to.x), from.x.max(to.x));
            (low <= wall && wall <= high).then(|| DVec3::new(wall, from.y, from.z))
        }
    }

    /// A million blocks out a float steps by 1/16: the camera, made from
    /// doubles, still moves by the 1/200 block a slow frame moves it,
    /// and what it culls and draws is relative to it before it is a float.
    #[test]
    fn far_out_the_camera_is_as_exact_as_at_the_origin() {
        use melon_world::culling::{CullSettings, Culler};
        let far = DVec3::new(1_000_000.0, 64.0, -2_000_000.0);
        let mut player = PlayerState::new(far);
        player.teleport(far + DVec3::X * 0.01, DVec3::ZERO, far);
        player.update_render(0.5, 0.0);
        let eye = player.camera_eye();
        assert_eq!(eye.x, 1_000_000.005);
        // f32 can't hold this: the old eye snapped to a 16th of a block.
        assert_eq!(f64::from(eye.x.nearest_as::<f32>()), 1_000_000.0);

        let camera = Camera::new(eye, Look::new(-90.0, 0.0), 70.0, 256.0);
        let ahead = eye + DVec3::new(2.0, 0.0, 0.0);
        assert!((camera.relative(ahead) - Vec3::new(2.0, 0.0, 0.0)).length() < 1e-9);
        let culler = Culler::new(
            camera.frustum(1.0),
            None,
            camera.position,
            (-64, 24),
            CullSettings::default(),
        );
        let block = |at: DVec3| (at - DVec3::splat(0.05), at + DVec3::splat(0.05));
        let (min, max) = block(ahead);
        assert!(culler.sees_box(min, max));
        let (min, max) = block(eye - DVec3::new(2.0, 0.0, 0.0));
        assert!(!culler.sees_box(min, max));
        // A tenth-block box just past the edge of the view stays culled.
        let edge = eye + DVec3::new(2.0, 0.0, 2.0 * (35f64.to_radians().tan() + 0.1));
        let (min, max) = block(edge);
        assert!(!culler.sees_box(min, max));
    }

    #[test]
    fn the_camera_packet_switches_the_view_entity_and_back() {
        let own = 1;
        let id = |camera: Option<Spectated>| camera.map(|spectated| spectated.id);
        let spectated = next_camera(None, 9, own, Some(EntityKind::Creeper));
        assert_eq!(id(spectated.clone()), Some(9));
        assert_eq!(
            spectated.as_ref().and_then(|s| s.effect),
            Some("minecraft:creeper")
        );
        assert_eq!(
            id(next_camera(spectated.clone(), 12, own, None)),
            Some(9),
            "unknown id"
        );
        assert_eq!(
            id(next_camera(spectated, own, own, None)),
            None,
            "the player again"
        );

        let entity = melon_world::entity::tracker::ClientEntity::spawn(
            &melon_world::entity::wire::AddEntity {
                id: 9,
                uuid: uuid::Uuid::nil(),
                kind: i32::from(pumpkin_data::entity::EntityType::CREEPER.id),
                pos: [10.0, 64.0, -3.0],
                velocity: [0.0; 3],
                pitch: 20.0,
                yaw: 90.0,
                head_yaw: 90.0,
                data: 0,
            },
        )
        .unwrap();
        let level = Level::default();
        let lens = (CameraMode::FirstPerson, 70.0, 256.0);
        let height = entity.eye_height();
        let camera = Camera::follow_entity(&entity, (height, 1.0), &level, lens, (1.0, 70.0), None);
        let eye = DVec3::new(10.0, 64.0 + f64::from(height), -3.0);
        assert!(
            camera.position.abs_diff_eq(eye, 1e-6),
            "{}",
            camera.position
        );
        assert!((camera.look().y_rot - 90.0).abs() < 1e-4);
        assert!((camera.look().x_rot - 20.0).abs() < 1e-4);
    }

    #[test]
    fn the_camera_goes_the_whole_way_back_in_open_air() {
        let eye = DVec3::new(0.0, 65.0, 0.0);
        assert_eq!(max_zoom(eye, Vec3::X, 4.0, 0.1, |_, _| None), 4.0);
    }

    #[test]
    fn a_wall_behind_the_player_stops_the_camera_short_of_it() {
        let eye = DVec3::new(0.0, 65.0, 0.0);
        let zoom = max_zoom(eye, Vec3::X, 4.0, 0.1, wall(-2.0));
        assert!(
            (1.89..1.91).contains(&zoom),
            "measured from the ray's start: {zoom}"
        );
        assert_eq!(max_zoom(eye, Vec3::X, 4.0, 0.1, wall(2.0)), 4.0);
    }

    #[test]
    fn a_wide_view_jitters_the_rays_to_the_near_plane_corner() {
        assert_eq!(
            jitter_scale(70.0, 16.0 / 9.0),
            0.1,
            "the old 0.1 at the default FOV"
        );
        let wide = jitter_scale(110.0, 16.0 / 9.0);
        assert!(wide > 0.15 && wide < 0.16, "{wide}");
    }

    #[test]
    fn a_dying_camera_narrows_its_view_for_twenty_ticks() {
        assert_eq!(dying_fov(70.0, 0.0, 1.0), 70.0 / 1.0);
        let narrowed = dying_fov(70.0, 20.0, 1.0);
        assert!(narrowed < 70.0 && narrowed > 60.0, "{narrowed}");
        assert_eq!(dying_fov(70.0, 40.0, 1.0), dying_fov(70.0, 20.0, 1.0));
        assert_eq!(
            dying_fov(70.0, 20.0, 0.0),
            70.0,
            "FOV Effects off: no death zoom"
        );
    }

    #[test]
    fn the_axes_follow_the_view() {
        // Vanilla's yRot -90 looks east.
        let camera = Camera::new(DVec3::ZERO, Look::new(-90.0, 0.0), 70.0, 256.0);
        assert!(camera.view.abs_diff_eq(Mat4::rot_y(HALF_PI), 1e-6));
        assert!((camera.forward() - Vec3::X).length() < 1e-6);
        assert!((camera.up() - Vec3::Y).length() < 1e-6);
        assert!((camera.left() - Vec3::NEG_Z).length() < 1e-6);
        let back = camera.offset(-4.0, 0.0, 0.0);
        assert!(back.abs_diff_eq(DVec3::NEG_X * 4.0, 1e-6), "{back}");
        let plane = camera.near_plane(2.0);
        assert!((plane[0] - Vec3::X * 0.05).length() < 1e-6);
        let mean = plane[1..].iter().copied().sum::<Vec3>() / 4.0;
        assert!((mean - plane[0]).length() < 1e-6);
    }
}
