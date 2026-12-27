//! Spawners and trial spawners: their client tickers' spin and fire, and
//! the mob turning inside the cage (`SpawnerRenderer`,
//! `TrialSpawnerRenderer`).

use std::collections::HashMap;

use glam::{DVec3, IVec3, Mat4, Vec3};

use super::InWorld;
use super::entities::{EntityFrame, Placed};
use super::heads::sees_block_entity;
use super::invisibility::BodyLook;
use super::world_resources::WorldResources;
use crate::render::ActiveRenderer;
use melon_core::math::angle::Rotation;
use melon_render::{EntityDraw, PackId, RenderLayer};
use melon_world::culling::Culler;
use melon_world::entity::kind::EntityKind;
use melon_world::entity::tracker::ClientEntity;
use melon_world::level::Level;
use melon_world::lightmap;
use melon_world::particle::{Kind, Spawn};
use melon_world::spawner::{SpawnerBlock, display_scale, trial_spin_speed};

/// The mobs spawners show, by entity type id (`None`: a type the client
/// can't make). At most one per entity type.
#[derive(Default)]
pub(super) struct SpawnerMobs(HashMap<u16, Option<ClientEntity>>);

impl SpawnerMobs {
    /// The mobs made so far.
    pub(super) fn iter(&self) -> impl Iterator<Item = &ClientEntity> + '_ {
        self.0.values().flatten()
    }
}

/// Whether the spawner of `state` shows its mob: a mob spawner always, a
/// trial spawner while waiting for players or active.
fn shows_mob(state: u16) -> bool {
    match SpawnerBlock::of(state) {
        Some(SpawnerBlock::Mob) => true,
        Some(SpawnerBlock::Trial) => trial_spin_speed(state).is_some(),
        None => false,
    }
}

/// The spawners with a mob `culler` lets through, near its eye.
pub(super) fn visible_spawners(level: &Level, culler: &Culler) -> Vec<[i32; 3]> {
    level
        .tickers()
        .filter(|ticker| ticker.spawner.mob().is_some())
        .map(|ticker| ticker.pos)
        .filter(|&pos| sees_block_entity(culler, pos))
        .collect()
}

/// `SpawnerRenderer.submitEntityInSpawner`: where a mob drawn at its
/// block's corner goes, turned by `spin` degrees, tipped forward and
/// scaled into the cage.
fn cage_transform(spin: f32, scale: f32) -> Mat4 {
    Mat4::from_translation(Vec3::new(0.5, 0.4, 0.5))
        * Mat4::rot_y_deg(spin)
        * Mat4::from_translation(Vec3::new(0.0, -0.2, 0.0))
        * Mat4::rot_x_deg(-30.0)
        * Mat4::from_scale(Vec3::splat(scale))
}

impl InWorld {
    /// `SpawnerBlockEntity.clientTick` and the spin of
    /// `TrialSpawner.tickClient`: with a player in range a mob spawner's
    /// mob turns and the cage burns, a trial spawner's turns by its state.
    pub(super) fn tick_spawners(&mut self) {
        let now = self.clocks.game_time();
        let own = (!self.game_mode.current.is_spectator() && self.status.health > 0.0)
            .then(|| self.player.feet());
        let (entities, players) = (&self.entities, &self.players);
        // `EntityGetter.hasNearbyAlivePlayer`: no spectators, nobody dying.
        let others = || {
            entities
                .iter()
                .filter(|e| e.kind == EntityKind::Player && !e.appearance.dying())
                .filter(|e| {
                    players
                        .get(&e.uuid)
                        .is_none_or(|p| !p.game_mode.is_spectator())
                })
                .map(ClientEntity::tick_pos)
        };
        let random = &mut self.randoms.level;
        let mobs = &mut self.spawner_mobs.0;
        let mut particles = Vec::new();
        self.level.tick_tickers(|state, ticker| {
            let Some(block) = SpawnerBlock::of(state) else {
                return;
            };
            let spawner = &mut ticker.spawner;
            if let Some(ty) = spawner.mob() {
                // Below every id a server gives, one per type.
                mobs.entry(ty.id)
                    .or_insert_with(|| ClientEntity::fresh(ty, -1 - i32::from(ty.id)));
            }
            match block {
                SpawnerBlock::Mob => {
                    let center = IVec3::from(ticker.pos).as_dvec3() + DVec3::splat(0.5);
                    let range = spawner.player_range();
                    let near = own
                        .into_iter()
                        .chain(others())
                        .any(|feet| range < 0.0 || feet.distance_squared(center) < range * range);
                    if spawner.tick(near) {
                        let corner = IVec3::from(ticker.pos).as_dvec3();
                        let at = corner
                            + DVec3::new(
                                random.next_double(),
                                random.next_double(),
                                random.next_double(),
                            );
                        particles.push(Spawn::simple(Kind::Smoke, at, DVec3::ZERO));
                        particles.push(Spawn::simple(Kind::Flame, at, DVec3::ZERO));
                    }
                }
                SpawnerBlock::Trial => {
                    if let Some(speed) = trial_spin_speed(state) {
                        spawner.tick_trial(speed, now);
                    }
                }
            }
        });
        self.particles.engine.request_all(particles);
    }

    /// The draws of the mobs in the spawners in `visible` (from
    /// [`visible_spawners`]), at their blocks' light.
    pub(super) fn spawner_draws(
        &mut self,
        renderer: &mut ActiveRenderer,
        assets: &WorldResources,
        visible: &[[i32; 3]],
        frame: EntityFrame<'_>,
        out: &mut Vec<EntityDraw>,
    ) {
        for &pos in visible {
            let Some(state) = self.level.block_state(pos[0], pos[1], pos[2]) else {
                continue;
            };
            let Some(ticker) = self.level.ticker(pos).filter(|_| shows_mob(state)) else {
                continue;
            };
            let mob = ticker.spawner.mob().map(|ty| ty.id);
            let Some(entity) = mob.and_then(|id| self.spawner_mobs.0.get(&id)?.as_ref()) else {
                continue;
            };
            // TODO(parity): a spawner whose `SpawnData` names a sprite (an
            // arrow, an orb) shows it too; those are placed by the camera.
            if entity.kind.is_sprite() {
                continue;
            }
            let cage = cage_transform(
                ticker.spawner.spin(frame.partial),
                display_scale(entity.size()),
            );
            let origin = IVec3::from(pos);
            let levels = self.levels_at_eye(origin.as_vec3() + Vec3::splat(0.5), 0);
            let placed = Placed {
                origin: IVec3::ZERO,
                layer: RenderLayer::Entities,
                light: lightmap::sample_lit(levels[0], levels[1], frame.lightmap),
            };
            let first = out.len();
            Self::submit_other(
                (&mut self.entity_meshes, &self.level),
                renderer,
                assets,
                (entity, None, BodyLook::Shown),
                (placed, frame),
                out,
            );
            for draw in &mut out[first..] {
                draw.model = cage * draw.model;
                draw.origin = origin;
                // Iris draws what a block entity renderer submits as its block.
                draw.pack = PackId::Block {
                    state,
                    light: levels,
                };
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pumpkin_data::Block;

    #[test]
    fn the_mob_stands_low_in_the_cage_and_turns_around_its_middle() {
        let scale = 0.5;
        let feet = cage_transform(0.0, scale).transform_point3(Vec3::ZERO);
        assert!((feet - Vec3::new(0.5, 0.2, 0.5)).length() < 1e-6);
        // A point a block over the feet tips 30 degrees toward -z.
        let (sin, cos) = 30.0_f32.to_radians().sin_cos();
        let top = cage_transform(0.0, scale).transform_point3(Vec3::Y);
        let tipped = feet + Vec3::new(0.0, cos, -sin) * scale;
        assert!((top - tipped).length() < 1e-6, "{top}");
        // A quarter turn about the vertical through the block's middle.
        let turned = cage_transform(90.0, scale).transform_point3(Vec3::Y);
        let quarter = feet + Vec3::new(-sin, cos, 0.0) * scale;
        assert!((turned - quarter).length() < 1e-6, "{turned}");
    }

    #[test]
    fn a_trial_spawner_shows_its_mob_only_while_it_can_spawn() {
        let trial = |name: &str| {
            Block::TRIAL_SPAWNER
                .states
                .iter()
                .map(|s| s.id.as_u16())
                .find(|&s| {
                    melon_world::particle::client::prop(s, "trial_spawner_state").as_deref()
                        == Some(name)
                })
                .unwrap()
        };
        assert!(shows_mob(Block::SPAWNER.default_state.id.as_u16()));
        assert!(shows_mob(trial("active")));
        assert!(shows_mob(trial("waiting_for_players")));
        assert!(!shows_mob(trial("inactive")));
        assert!(!shows_mob(trial("ejecting_reward")));
        assert!(!shows_mob(Block::STONE.default_state.id.as_u16()));
    }
}
