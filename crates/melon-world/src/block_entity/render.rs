//! Building the block entities' geometry.

use super::anim::pot_duration;
use super::models::{ChestHalf, SkullType};
use super::{
    Anim, BANNER_BASE, BANNER_SPRITES, BELL_BODY, BOOK, BlockEntities, Book, CONDUIT_SHELL,
    END_PORTAL, Kind, POT_BASE, POT_SIDE, Placement, VIEW_DISTANCE, kind_of, models, wrap_radians,
};
use crate::block::direction::Direction;
use crate::block_models::BlockModels;
use crate::culling::Culler;
use crate::entity::skull;
use crate::level::Level;
use crate::mesh::WorldVertex as Vertex;
use crate::model_part::{Sprite, emit};
use crate::terrain::PackBlocks;
use glam::{DVec3, Mat4, Vec2, Vec3};
use melon_core::math::angle::{self, HALF_PI, PI, Rotation, TAU};
use miraculix::cast::Cast;

/// `BuiltInBlockModels`' special models of a block drawn away from its
/// block entity (in a minecart, as a falling block or a display): a chest
/// or shulker box shut, a banner's plain flag, a pot without sherds, at
/// the origin. `false` for a state without one of these.
pub fn at_rest(state: u16, models: &BlockModels, out: &mut Vec<Vertex>) -> bool {
    let Some(kind) = kind_of(state) else {
        return false;
    };
    if !matches!(
        kind,
        Kind::Chest { .. }
            | Kind::Shulker { .. }
            | Kind::Banner { .. }
            | Kind::DecoratedPot { .. }
            | Kind::CopperGolemStatue { .. }
    ) {
        return false;
    }
    BlockEntities::default().build_one([0, 0, 0], kind, models, 0.0, out);
    true
}

/// `vertices`' block id: block state `state`'s in `pack`, 0 without.
fn identify(vertices: &mut [Vertex], pack: Option<&PackBlocks>, state: u16) {
    let id = pack.map_or(0, |p| p.id(state));
    for v in vertices {
        v.block_id = id;
    }
}

/// Whether `culler` lets the block entity with its middle at `center`
/// through: its frustum (a block's reach around it) and its cave mask.
fn lets_through(culler: &Culler, center: DVec3) -> bool {
    culler.sees_box(center - DVec3::ONE, center + DVec3::ONE)
        && culler.reaches(culler.section_of(center))
}

/// The middle of the block at `pos`.
fn block_center(pos: [i32; 3]) -> DVec3 {
    DVec3::from_array(pos.map(f64::from)) + DVec3::splat(0.5)
}

impl BlockEntities {
    /// Builds the block entities at rest into `out` (world positions),
    /// each vertex with its block's id in `pack` (a shader pack's).
    pub fn build_still(
        &self,
        level: &Level,
        models: &BlockModels,
        (center, pack): (DVec3, Option<&PackBlocks>),
        out: &mut Vec<Vertex>,
    ) -> usize {
        let mut built = 0;
        for pos in level.block_entities() {
            let Some(state) = level.block_state(pos[0], pos[1], pos[2]) else {
                continue;
            };
            let Some(kind) = kind_of(state) else {
                continue;
            };
            let middle = block_center(pos);
            if middle.distance_squared(center).nearest_as::<f32>() > VIEW_DISTANCE * VIEW_DISTANCE
                || self.is_moving(pos, kind)
                || drawn_with_skin(level, pos, kind)
            {
                continue;
            }
            built += 1;
            let start = out.len();
            build_lit(level, pos, out, |out| {
                self.build_one(pos, kind, models, 0.0, out);
            });
            identify(&mut out[start..], pack, state);
        }
        built
    }

    /// Builds the moving block entities `culler` lets through into `out`
    /// (see [`Self::build_still`] for `pack`)
    pub fn build_moving(
        &self,
        level: &Level,
        models: &BlockModels,
        culler: &Culler,
        (eye, pack): (DVec3, Option<&PackBlocks>),
        partial: f32,
        out: &mut Vec<Vertex>,
    ) -> usize {
        self.build_moving_where(level, models, (eye, pack), partial, out, |center| {
            lets_through(culler, center)
        })
    }

    /// Builds the moving block entities a shader pack's `shadow` camera
    /// lets through and `camera` doesn't into `out`: what its shadow pass
    /// draws beside the camera's (see [`Self::build_moving`]).
    pub fn build_moving_shadow(
        &self,
        level: &Level,
        models: &BlockModels,
        (shadow, camera): (&Culler, &Culler),
        (eye, pack): (DVec3, Option<&PackBlocks>),
        partial: f32,
        out: &mut Vec<Vertex>,
    ) -> usize {
        self.build_moving_where(level, models, (eye, pack), partial, out, |center| {
            lets_through(shadow, center) && !lets_through(camera, center)
        })
    }

    /// The moving block entities within [`VIEW_DISTANCE`] of `eye` whose
    /// middle `keep` takes, built into `out`; how many.
    fn build_moving_where(
        &self,
        level: &Level,
        models: &BlockModels,
        (eye, pack): (DVec3, Option<&PackBlocks>),
        partial: f32,
        out: &mut Vec<Vertex>,
        keep: impl Fn(DVec3) -> bool,
    ) -> usize {
        let mut drawn = 0;
        for pos in level.block_entities() {
            let Some(state) = level.block_state(pos[0], pos[1], pos[2]) else {
                continue;
            };
            let Some(kind) = kind_of(state) else {
                continue;
            };
            let center = block_center(pos);
            if !self.is_moving(pos, kind)
                || drawn_with_skin(level, pos, kind)
                || center.distance_squared(eye).nearest_as::<f32>() > VIEW_DISTANCE * VIEW_DISTANCE
                || !keep(center)
            {
                continue;
            }
            drawn += 1;
            let start = out.len();
            build_lit(level, pos, out, |out| {
                self.build_one(pos, kind, models, partial, out);
            });
            identify(&mut out[start..], pack, state);
        }
        drawn
    }

    /// Whether the block entity at `pos` looks different from one frame to the next.
    pub(super) fn is_moving(&self, pos: [i32; 3], kind: &Kind) -> bool {
        let runs = |pos| {
            self.anims
                .get(&pos)
                .is_some_and(|anim| anim.is_running(self.ticks))
        };
        match kind {
            Kind::Banner { .. } | Kind::EnchantingTable => true,
            Kind::Chest { half, facing, .. } => {
                runs(pos) || chest_partner(pos, *half, *facing).is_some_and(runs)
            }
            Kind::Conduit | Kind::EndPortal | Kind::EndGateway | Kind::CopperGolemStatue { .. } => {
                false
            }
            Kind::Shulker { .. } | Kind::Skull { .. } | Kind::Bell | Kind::DecoratedPot { .. } => {
                runs(pos)
            }
        }
    }

    /// One block entity at `pos` into `out`.
    fn build_one(
        &self,
        pos: [i32; 3],
        kind: &Kind,
        models: &BlockModels,
        partial: f32,
        out: &mut Vec<Vertex>,
    ) {
        let sprite = |id: &str, size: Vec2| Sprite {
            rect: models.sprite(id).unwrap_or([0.0; 4]),
            size,
        };
        let min = Vec3::new(
            pos[0].nearest_as::<f32>(),
            pos[1].nearest_as::<f32>(),
            pos[2].nearest_as::<f32>(),
        );
        let at = Mat4::from_translation(min);
        match kind {
            Kind::Chest {
                half,
                facing,
                sprite: texture,
                ..
            } => {
                let sprite = sprite(texture, models::CHEST_TEXTURE);
                self.build_chest(pos, (*half, *facing), (at, &sprite), partial, out);
            }
            Kind::Shulker { texture, facing } => {
                let sprite = sprite(texture, models::SHULKER_TEXTURE);
                self.build_shulker(pos, *facing, (at, &sprite), partial, out);
            }
            Kind::Banner { color, placement } => {
                let sprites = [
                    sprite(BANNER_BASE, models::BANNER_TEXTURE),
                    sprite(&BANNER_SPRITES[*color], models::BANNER_TEXTURE),
                ];
                self.build_banner(pos, *placement, (at, &sprites), partial, out);
            }
            Kind::Skull {
                skull, placement, ..
            } => {
                let transform = at * skull_transform(*placement);
                let mut part = models::skull(*skull);
                let animation = match self.anims.get(&pos) {
                    Some(&Anim::Skull { ticks, animating }) => {
                        skull::placed_animation(ticks, animating, partial)
                    }
                    _ => 0.0,
                };
                skull::animate_part(*skull, &mut part, animation);
                emit(
                    &part,
                    transform,
                    &sprite(skull.texture(), skull.texture_size()),
                    [1.0; 3],
                    out,
                );
            }
            Kind::Bell => {
                let sprite = sprite(BELL_BODY, models::BELL_TEXTURE);
                self.build_bell(pos, (at, &sprite), partial, out);
            }
            Kind::EnchantingTable => {
                let book = match self.anims.get(&pos) {
                    Some(Anim::Book(book)) => *book,
                    _ => Book::default(),
                };
                Self::build_book(&book, at, partial, &sprite(BOOK, models::BOOK_TEXTURE), out);
            }
            Kind::DecoratedPot { facing } => {
                let sprites = [
                    sprite(POT_BASE, models::POT_BASE_TEXTURE),
                    sprite(POT_SIDE, models::POT_SIDE_TEXTURE),
                ];
                self.build_pot(pos, *facing, (at, &sprites), partial, out);
            }
            Kind::Conduit => {
                let transform = at * Mat4::from_translation(Vec3::splat(0.5));
                emit(
                    &models::conduit_shell(),
                    transform,
                    &sprite(CONDUIT_SHELL, models::CONDUIT_TEXTURE),
                    [1.0; 3],
                    out,
                );
            }
            Kind::EndPortal | Kind::EndGateway => {
                let rect = models.sprite(END_PORTAL).unwrap_or([0.0; 4]);
                end_cube(min, matches!(kind, Kind::EndGateway), rect, out);
            }
            Kind::CopperGolemStatue {
                pose,
                texture,
                facing,
            } => emit(
                models::copper_golem_statue(*pose),
                at * statue_transform(*facing),
                &sprite(texture, models::COPPER_GOLEM_TEXTURE),
                [1.0; 3],
                out,
            ),
        }
    }

    /// `ChestRenderer.submit`: the lid as open as its or its partner's.
    fn build_chest(
        &self,
        pos: [i32; 3],
        (half, facing): (ChestHalf, Direction),
        (at, sprite): (Mat4, &Sprite),
        partial: f32,
        out: &mut Vec<Vertex>,
    ) {
        let mut open = self.lid(pos, partial);
        if let Some(partner) = chest_partner(pos, half, facing) {
            open = open.max(self.lid(partner, partial));
        }
        let open = 1.0 - (1.0 - open).powi(3);
        let mut model = models::chest(half);
        model.lid.pose.rotation.x = -(open * HALF_PI);
        model.lock.pose.rotation.x = model.lid.pose.rotation.x;
        let transform = at
            * around(
                Vec3::new(0.5, 0.0, 0.5),
                Mat4::rot_y(-facing.y_rot().to_radians()),
            );
        for part in [&model.bottom, &model.lid, &model.lock] {
            emit(part, transform, sprite, [1.0; 3], out);
        }
    }

    /// `ShulkerBoxRenderer.submit`: the lid lifted and turned as it opens.
    fn build_shulker(
        &self,
        pos: [i32; 3],
        facing: Direction,
        (at, sprite): (Mat4, &Sprite),
        partial: f32,
        out: &mut Vec<Vertex>,
    ) {
        let progress = self.lid(pos, partial);
        let mut model = models::shulker_box();
        model.lid.pose.offset.y = 24.0 - progress * 0.5 * 16.0;
        model.lid.pose.rotation.y = 270.0f32.to_radians() * progress;
        let transform = at
            * Mat4::from_translation(Vec3::splat(0.5))
            * Mat4::from_scale(Vec3::splat(0.9995))
            * facing_rotation(facing)
            * Mat4::from_scale(Vec3::new(1.0, -1.0, -1.0))
            * Mat4::from_translation(Vec3::new(0.0, -1.0, 0.0));
        emit(&model.base, transform, sprite, [1.0; 3], out);
        emit(&model.lid, transform, sprite, [1.0; 3], out);
    }

    /// `BannerRenderer.submit`: the frame and the waving flag (`sprites`).
    fn build_banner(
        &self,
        pos: [i32; 3],
        placement: Placement,
        (at, [frame, flag]): (Mat4, &[Sprite; 2]),
        partial: f32,
        out: &mut Vec<Vertex>,
    ) {
        let standing = matches!(placement, Placement::Ground(_));
        let angle = match placement {
            Placement::Ground(segment) => f32::from(segment) * 22.5,
            Placement::Wall(facing) => facing.y_rot(),
        };
        let transform = at
            * Mat4::from_translation(Vec3::new(0.5, 0.0, 0.5))
            * Mat4::rot_y(-angle.to_radians())
            * Mat4::from_scale(Vec3::new(2.0, -2.0, -2.0) / 3.0);
        let mut model = models::banner(standing);
        let clock = (i64::from(pos[0]) * 7
            + i64::from(pos[1]) * 9
            + i64::from(pos[2]) * 13
            + self.ticks.wrapping_as::<i64>())
        .rem_euclid(100)
        .nearest_as::<f32>();
        let phase = (clock + partial) / 100.0;
        model.flag.pose.rotation.x = (-0.0125 + 0.01 * angle::cos(TAU * phase)) * PI;
        emit(&model.frame, transform, frame, [1.0; 3], out);
        emit(&model.flag, transform, flag, [1.0; 3], out);
    }

    /// `BellRenderer.submit`: the body swinging while it shakes.
    fn build_bell(
        &self,
        pos: [i32; 3],
        (at, sprite): (Mat4, &Sprite),
        partial: f32,
        out: &mut Vec<Vertex>,
    ) {
        let mut body = models::bell();
        if let Some(Anim::Bell {
            ticks,
            shaking: true,
            direction,
        }) = self.anims.get(&pos)
        {
            let t = (*ticks).nearest_as::<f32>() + partial;
            let swing = angle::sin(t / PI) / (4.0 + t / 3.0);
            match direction {
                Direction::North => body.pose.rotation.x = -swing,
                Direction::South => body.pose.rotation.x = swing,
                Direction::East => body.pose.rotation.z = -swing,
                Direction::West => body.pose.rotation.z = swing,
                _ => {}
            }
        }
        emit(&body, at, sprite, [1.0; 3], out);
    }

    /// `DecoratedPotRenderer.submit`: the base and sides (`sprites`), wobbling once hit.
    fn build_pot(
        &self,
        pos: [i32; 3],
        facing: Direction,
        (at, [base, side]): (Mat4, &[Sprite; 2]),
        partial: f32,
        out: &mut Vec<Vertex>,
    ) {
        let mut transform = at * around(Vec3::splat(0.5), Mat4::rot_y_deg(180.0 - facing.y_rot()));
        if let Some(Anim::Pot { started, negative }) = self.anims.get(&pos) {
            transform *= self.pot_wobble(*started, *negative, partial);
        }
        for part in models::pot_base() {
            emit(&part, transform, base, [1.0; 3], out);
        }
        for part in models::pot_sides() {
            emit(&part, transform, side, [1.0; 3], out);
        }
    }

    /// `EnchantTableRenderer.submit` with `BookModel.setupAnim`.
    pub(super) fn build_book(
        book: &Book,
        at: Mat4,
        partial: f32,
        sprite: &Sprite,
        out: &mut Vec<Vertex>,
    ) {
        let lerp = |a: f32, b: f32| a + (b - a) * partial;
        let time = book.time.nearest_as::<f32>() + partial;
        let flip = lerp(book.old_flip, book.flip);
        let open = lerp(book.old_open, book.open);
        let y_rot = book.old_rot + wrap_radians(book.rot - book.old_rot) * partial;
        let transform =
            at * Mat4::from_translation(Vec3::new(
                0.5,
                0.75 + 0.1 + angle::sin(time * 0.1) * 0.01,
                0.5,
            )) * Mat4::rot_y(-y_rot)
                * Mat4::rot_z_deg(80.0f32);
        let frac = |v: f32| v - v.floor();
        let flip1 = (frac(flip + 0.25) * 1.6 - 0.3).clamp(0.0, 1.0);
        let flip2 = (frac(flip + 0.75) * 1.6 - 0.3).clamp(0.0, 1.0);
        let openness = (angle::sin(time * 0.02) * 0.1 + 1.25) * open;
        let mut parts = models::book();
        parts[0].pose.rotation.y = PI + openness;
        parts[1].pose.rotation.y = -openness;
        parts[3].pose.rotation.y = openness;
        parts[4].pose.rotation.y = -openness;
        parts[5].pose.rotation.y = openness - openness * 2.0 * flip1;
        parts[6].pose.rotation.y = openness - openness * 2.0 * flip2;
        for part in &mut parts[3..] {
            part.pose.offset.x = angle::sin(openness);
        }
        for part in &parts {
            emit(part, transform, sprite, [1.0; 3], out);
        }
    }

    /// `DecoratedPotRenderer.submit`'s wobble.
    pub(super) fn pot_wobble(&self, started: u64, negative: bool, partial: f32) -> Mat4 {
        let duration = pot_duration(negative).nearest_as::<f32>();
        let progress = ((self.ticks - started).nearest_as::<f32>() + partial) / duration;
        if !(0.0..=1.0).contains(&progress) {
            return Mat4::IDENTITY;
        }
        let pivot = Vec3::new(0.5, 0.0, 0.5);
        if negative {
            let turn = angle::sin(-progress * 3.0 * PI) * 0.125 * (1.0 - progress);
            around(pivot, Mat4::rot_y(turn))
        } else {
            let t = progress * TAU;
            let tilt_x = -1.5 * (angle::cos(t) + 0.5) * angle::sin(t / 2.0);
            around(pivot, Mat4::rot_x(tilt_x * 0.015_625))
                * around(pivot, Mat4::rot_z(angle::sin(t) * 0.015_625))
        }
    }
}

/// The other half of a double chest.
fn build_lit(
    level: &Level,
    pos: [i32; 3],
    out: &mut Vec<Vertex>,
    build: impl FnOnce(&mut Vec<Vertex>),
) {
    let start = out.len();
    build(out);
    let (block, sky) = level.light_at(pos[0], pos[1], pos[2]);
    let emission = level
        .block_state(pos[0], pos[1], pos[2])
        .and_then(pumpkin_data::BlockStateId::new)
        .map_or(0, |state| state.to_state().luminance);
    for vertex in &mut out[start..] {
        *vertex = vertex.with_light(block.max(emission), sky);
    }
}

fn chest_partner(pos: [i32; 3], half: ChestHalf, facing: Direction) -> Option<[i32; 3]> {
    let toward = match half {
        ChestHalf::Single => return None,
        ChestHalf::Left => facing.clockwise(),
        ChestHalf::Right => facing.clockwise().clockwise().clockwise(),
    };
    let [dx, _, dz] = toward.step();
    Some([pos[0] + dx, pos[1], pos[2] + dz])
}

/// `rotationAround`: `rotation` about `pivot` (blocks).
pub(super) fn around(pivot: Vec3, rotation: Mat4) -> Mat4 {
    Mat4::from_translation(pivot) * rotation * Mat4::from_translation(-pivot)
}

/// `Direction.getRotation`: turns `up` to face `direction`.
pub(super) fn facing_rotation(direction: Direction) -> Mat4 {
    let x = Mat4::rot_x;
    let z = Mat4::rot_z;
    match direction {
        Direction::Down => x(PI),
        Direction::Up => Mat4::IDENTITY,
        Direction::North => x(HALF_PI) * z(PI),
        Direction::South => x(HALF_PI),
        Direction::West => x(HALF_PI) * z(HALF_PI),
        Direction::East => x(HALF_PI) * z(-HALF_PI),
    }
}

/// Whether the block entity at `pos` is a player head with a profile, drawn with its skin.
fn drawn_with_skin(level: &Level, pos: [i32; 3], kind: &Kind) -> bool {
    matches!(
        kind,
        Kind::Skull {
            skull: SkullType::Player,
            ..
        }
    ) && level.head_profile(pos).is_some()
}

/// `SkullBlockRenderer.createGroundTransformation` / `...Wall...`.
#[must_use]
pub fn skull_transform(placement: Placement) -> Mat4 {
    let flip = Mat4::from_scale(Vec3::new(-1.0, -1.0, 1.0));
    match placement {
        Placement::Ground(segment) => {
            Mat4::from_translation(Vec3::new(0.5, 0.0, 0.5))
                * Mat4::rot_y(-(f32::from(segment) * 22.5).to_radians())
                * flip
        }
        Placement::Wall(facing) => {
            let [sx, _, sz] = facing.step();
            Mat4::from_translation(Vec3::new(
                0.5 - sx.nearest_as::<f32>() * 0.25,
                0.25,
                0.5 - sz.nearest_as::<f32>() * 0.25,
            )) * Mat4::rot_y(-facing.opposite().y_rot().to_radians())
                * flip
        }
    }
}

/// `CopperGolemStatueBlockRenderer.modelTransformation`: the block's
/// middle, the golem's face toward `facing`.
pub(super) fn statue_transform(facing: Direction) -> Mat4 {
    Mat4::from_translation(Vec3::new(0.5, 0.0, 0.5))
        * Mat4::rot_y(-facing.opposite().y_rot().to_radians())
}

/// `TheEndPortalRenderer`.
pub(super) fn end_cube(min: Vec3, gateway: bool, rect: [f32; 4], out: &mut Vec<Vertex>) {
    let (bottom, top) = if gateway { (0.0, 1.0) } else { (0.375, 0.75) };
    let uv = [
        [rect[0], rect[1]],
        [rect[0], rect[3]],
        [rect[2], rect[3]],
        [rect[2], rect[1]],
    ];
    let color = [0.35, 0.35, 0.45];
    let mut quad = |corners: [Vec3; 4]| {
        let corners = std::array::from_fn(|i| ((min + corners[i]).to_array(), uv[i]));
        crate::geometry::push_quad(out, corners, color, false);
    };
    let v = Vec3::new;
    quad([
        v(0.0, top, 0.0),
        v(0.0, top, 1.0),
        v(1.0, top, 1.0),
        v(1.0, top, 0.0),
    ]);
    quad([
        v(0.0, bottom, 1.0),
        v(0.0, bottom, 0.0),
        v(1.0, bottom, 0.0),
        v(1.0, bottom, 1.0),
    ]);
    if gateway {
        quad([
            v(1.0, 1.0, 0.0),
            v(1.0, 0.0, 0.0),
            v(0.0, 0.0, 0.0),
            v(0.0, 1.0, 0.0),
        ]);
        quad([
            v(0.0, 1.0, 1.0),
            v(0.0, 0.0, 1.0),
            v(1.0, 0.0, 1.0),
            v(1.0, 1.0, 1.0),
        ]);
        quad([
            v(0.0, 1.0, 0.0),
            v(0.0, 0.0, 0.0),
            v(0.0, 0.0, 1.0),
            v(0.0, 1.0, 1.0),
        ]);
        quad([
            v(1.0, 1.0, 1.0),
            v(1.0, 0.0, 1.0),
            v(1.0, 0.0, 0.0),
            v(1.0, 1.0, 0.0),
        ]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chunk::{Chunk, Section};
    use crate::culling::frustum::Frustum;
    use crate::culling::{CullSettings, Culler};

    /// A culler at `eye` looking down -z, seeing `half` blocks each way
    /// across, and no cave mask.
    fn culler(eye: DVec3, half: f32) -> Culler<'static> {
        let projection =
            glam::camera::rh::proj::vulkan::orthographic(-half, half, -half, half, -100.0, 100.0);
        Culler::new(
            Frustum::from_view_projection(projection),
            None,
            eye,
            (-64, 24),
            CullSettings {
                occlusion: false,
                ..CullSettings::default()
            },
        )
    }

    /// The shadow pass builds the moving block entities its camera sees and
    /// the camera culled; what both see is the camera's mesh alone.
    #[test]
    fn the_shadow_pass_builds_the_moving_block_entities_the_camera_culled() {
        let Some((models, _)) = crate::terrain::test_models() else {
            return;
        };
        let mut level = Level::default();
        level.insert(Chunk::new(
            0,
            0,
            (0..24).map(|_| Section::empty()).collect(),
        ));
        level.insert(Chunk::new(
            1,
            0,
            (0..24).map(|_| Section::empty()).collect(),
        ));
        let table = pumpkin_data::Block::ENCHANTING_TABLE
            .default_state
            .id
            .as_u16();
        // One in the camera's view, one beside it.
        level.set_block([1, 64, 0], table, false);
        level.set_block([20, 64, 0], table, false);
        let eye = DVec3::new(0.5, 64.5, 0.5);
        let (camera, shadow) = (culler(eye, 4.0), culler(eye, 50.0));
        let entities = BlockEntities::default();
        let mut seen = Vec::new();
        let built = entities.build_moving(&level, models, &camera, (eye, None), 0.0, &mut seen);
        assert_eq!(built, 1);
        let mut only_shadow = Vec::new();
        let built = entities.build_moving_shadow(
            &level,
            models,
            (&shadow, &camera),
            (eye, None),
            0.0,
            &mut only_shadow,
        );
        assert_eq!(built, 1);
        assert!(!only_shadow.is_empty());
        // The table beside the camera's view, not the one in it.
        assert!(only_shadow.iter().all(|v| v.pos[0] >= 19.0));
        assert!(seen.iter().all(|v| v.pos[0] < 3.0));
    }
}
