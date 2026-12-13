//! The `animateTick`s that only play a sound, and the ambient sound players
//! the others share (26.4 `AmbientIceBlockSoundsPlayer`,
//! `AmbientDesertBlockSoundsPlayer`, `AmbientLeavesBlockSoundPlayer`, ...).

use glam::{DVec3, IVec3};
use pumpkin_data::tag::{self, Tag, Taggable};
use pumpkin_data::{Block, BlockStateId};

use super::super::World;
use super::{Animation, SoundChannel, block_name, lit, prop};
use melon_core::util::random::JavaRandom;

/// `Direction.Plane.HORIZONTAL`: north, east, south, west.
const HORIZONTAL: [IVec3; 4] = [IVec3::NEG_Z, IVec3::X, IVec3::Z, IVec3::NEG_X];

/// `Direction.values()`: down, up, north, south, west, east.
const ALL: [IVec3; 6] = [
    IVec3::NEG_Y,
    IVec3::Y,
    IVec3::NEG_Z,
    IVec3::Z,
    IVec3::NEG_X,
    IVec3::X,
];

/// The block's `animateTick`, for the blocks whose animation is only sound.
pub fn animate(
    world: &World,
    state: u16,
    pos: IVec3,
    rng: &mut JavaRandom,
    out: &mut Animation<'_>,
) {
    match block_name(state) {
        "ice" | "frosted_ice" | "brittle_ice" => ice(world, pos, rng, out),
        "ice_crystal" => ice_crystal(world, pos, rng, out),
        "sand" | "red_sand" => sand(world, pos, rng, out),
        "dead_bush" => dead_bush(world, pos, rng, out),
        "short_dry_grass" | "tall_dry_grass" => dry_grass(world, pos, rng, out),
        "open_eyeblossom" => eyeblossom(world, pos, rng, out),
        "pale_hanging_moss" => hanging_moss(world, pos, rng, out),
        "creaking_heart" => creaking_heart(world, state, pos, rng, out),
        // `CampfireBlock` with `spawnParticles` off: only the crackle.
        "soul_campfire" if lit(state) => campfire_crackle(pos, rng, out),
        _ => {}
    }
}

/// The state at `pos`, air where nothing is loaded.
fn state_at(world: &World, pos: IVec3) -> u16 {
    world.level.block_state(pos.x, pos.y, pos.z).unwrap_or(0)
}

/// `BlockState.is(tag)`.
pub(super) fn tagged(state: u16, tag: &'static Tag) -> bool {
    BlockStateId::new(state).is_some_and(|id| Block::from_state_id(id).has_tag(tag))
}

/// `BlockState.is(block)`.
fn is(state: u16, block: &Block) -> bool {
    BlockStateId::new(state).is_some_and(|id| Block::from_state_id(id).id == block.id)
}

/// `BlockState.isAir`.
pub(super) fn air(state: u16) -> bool {
    BlockStateId::new(state).is_none_or(BlockStateId::is_air)
}

/// `playLocalSound(pos.getX(), pos.getY(), pos.getZ(), ...)`: the corner.
fn corner(pos: IVec3) -> DVec3 {
    pos.as_dvec3()
}

/// `playLocalSound(BlockPos, ...)`: the middle.
pub(super) fn middle(pos: IVec3) -> DVec3 {
    pos.as_dvec3() + DVec3::splat(0.5)
}

/// `BlockPos.horizontalRays(pos, 1, 8)` or `horizontalAtDistance(pos, 8)`.
fn rays(pos: IVec3, from: i32, to: i32) -> impl Iterator<Item = IVec3> {
    HORIZONTAL
        .into_iter()
        .flat_map(move |dir| (from..=to).map(move |d| pos + dir * d))
}

/// `AmbientIceBlockSoundsPlayer.playAmbientIceSounds`: still water under,
/// air over, and ice as far as eight blocks around.
fn ice(world: &World, pos: IVec3, rng: &mut JavaRandom, out: &mut Animation<'_>) {
    if rng.next_int(10_000) != 0 {
        return;
    }
    let plays = is(state_at(world, pos - IVec3::Y), &Block::WATER)
        && air(state_at(world, pos + IVec3::Y))
        && rays(pos, 1, 8).all(|p| {
            tagged(
                state_at(world, p),
                &tag::Block::MINECRAFT_TRIGGERS_AMBIENT_ICE_BLOCK_SOUNDS,
            )
        });
    if plays {
        out.sound(
            "block.ice.ambient",
            SoundChannel::Ambient,
            corner(pos),
            1.0,
            1.0,
        );
    }
}

/// `AmbientIceCrystalBlockSoundsPlayer.playAmbientIceCrystalSounds`.
fn ice_crystal(world: &World, pos: IVec3, rng: &mut JavaRandom, out: &mut Animation<'_>) {
    if rng.next_int(250) == 0
        && tagged(
            state_at(world, pos - IVec3::Y),
            &tag::Block::MINECRAFT_TRIGGERS_AMBIENT_ICE_CRYSTAL_SOUNDS,
        )
    {
        out.sound(
            "block.ice_crystal.ambient",
            SoundChannel::Ambient,
            corner(pos),
            1.0,
            1.0,
        );
    }
}

/// `AmbientDesertBlockSoundsPlayer.playAmbientSandSounds`.
fn sand(world: &World, pos: IVec3, rng: &mut JavaRandom, out: &mut Animation<'_>) {
    if !is(state_at(world, pos + IVec3::Y), &Block::AIR) {
        return;
    }
    if rng.next_int(2100) == 0 && rays(pos, 8, 8).filter(|&p| desert_column(world, p)).count() >= 3
    {
        out.sound(
            "block.sand.idle",
            SoundChannel::Ambient,
            corner(pos),
            1.0,
            1.0,
        );
    }
}

/// `AmbientDesertBlockSoundsPlayer.columnContainsTriggeringBlock`.
fn desert_column(world: &World, pos: IVec3) -> bool {
    let sand = |state: u16| {
        tagged(
            state,
            &tag::Block::MINECRAFT_TRIGGERS_AMBIENT_DESERT_SAND_BLOCK_SOUNDS,
        )
    };
    let surface = world.level.world_surface_height(pos.x, pos.z) - 1;
    if (surface - pos.y).abs() > 5 {
        let mut at = pos + IVec3::Y * 6;
        let mut above = state_at(world, at);
        at.y -= 1;
        for _ in 0..10 {
            let current = state_at(world, at);
            if air(above) && sand(current) {
                return true;
            }
            above = current;
            at.y -= 1;
        }
        false
    } else {
        air(state_at(world, IVec3::new(pos.x, surface + 1, pos.z)))
            && sand(state_at(world, IVec3::new(pos.x, surface, pos.z)))
    }
}

/// `AmbientDesertBlockSoundsPlayer.shouldPlayDesertDryVegetationBlockSounds`.
fn on_desert_ground(world: &World, below: IVec3) -> bool {
    let ground = |p: IVec3| {
        tagged(
            state_at(world, p),
            &tag::Block::MINECRAFT_TRIGGERS_AMBIENT_DESERT_DRY_VEGETATION_BLOCK_SOUNDS,
        )
    };
    ground(below) && ground(below - IVec3::Y)
}

/// `AmbientDesertBlockSoundsPlayer.playAmbientDryGrassSounds`: on the player.
fn dry_grass(world: &World, pos: IVec3, rng: &mut JavaRandom, out: &mut Animation<'_>) {
    if rng.next_int(200) == 0 && on_desert_ground(world, pos - IVec3::Y) {
        out.player_sound("block.dry_grass.ambient", SoundChannel::Ambient, 1.0, 1.0);
    }
}

/// `AmbientDesertBlockSoundsPlayer.playAmbientDeadBushSounds`: rarer on
/// badlands ground.
fn dead_bush(world: &World, pos: IVec3, rng: &mut JavaRandom, out: &mut Animation<'_>) {
    if rng.next_int(130) != 0 {
        return;
    }
    let below = state_at(world, pos - IVec3::Y);
    if (is(below, &Block::RED_SAND) || tagged(below, &tag::Block::MINECRAFT_TERRACOTTA))
        && rng.next_int(3) != 0
    {
        return;
    }
    if on_desert_ground(world, pos - IVec3::Y) {
        out.sound(
            "block.deadbush.idle",
            SoundChannel::Ambient,
            corner(pos),
            1.0,
            1.0,
        );
    }
}

/// `EyeblossomBlock.animateTick`: an open one on pale moss.
fn eyeblossom(world: &World, pos: IVec3, rng: &mut JavaRandom, out: &mut Animation<'_>) {
    if rng.next_int(700) == 0 && is(state_at(world, pos - IVec3::Y), &Block::PALE_MOSS_BLOCK) {
        out.sound(
            "block.eyeblossom.idle",
            SoundChannel::Ambient,
            corner(pos),
            1.0,
            1.0,
        );
    }
}

/// `HangingMossBlock.animateTick`: hung from a pale oak.
fn hanging_moss(world: &World, pos: IVec3, rng: &mut JavaRandom, out: &mut Animation<'_>) {
    if rng.next_int(500) != 0 {
        return;
    }
    let above = state_at(world, pos + IVec3::Y);
    if tagged(above, &tag::Block::MINECRAFT_PALE_OAK_LOGS) || is(above, &Block::PALE_OAK_LEAVES) {
        out.sound(
            "block.pale_hanging_moss.idle",
            SoundChannel::Ambient,
            corner(pos),
            1.0,
            1.0,
        );
    }
}

/// `CreakingHeartBlock.animateTick`: by night, rooted, in pale oak logs all
/// around.
fn creaking_heart(
    world: &World,
    state: u16,
    pos: IVec3,
    rng: &mut JavaRandom,
    out: &mut Animation<'_>,
) {
    if !world.creaking_active || prop(state, "creaking_heart_state").as_deref() == Some("uprooted")
    {
        return;
    }
    let surrounded = || {
        ALL.iter().all(|&dir| {
            tagged(
                state_at(world, pos + dir),
                &tag::Block::MINECRAFT_PALE_OAK_LOGS,
            )
        })
    };
    if rng.next_int(16) == 0 && surrounded() {
        out.sound(
            "block.creaking_heart.idle",
            SoundChannel::Blocks,
            corner(pos),
            1.0,
            1.0,
        );
    }
}

/// `CampfireBlock.animateTick`'s crackle.
pub(super) fn campfire_crackle(pos: IVec3, rng: &mut JavaRandom, out: &mut Animation<'_>) {
    if rng.next_int(10) == 0 {
        let volume = 0.5 + rng.next_float();
        let pitch = rng.next_float() * 0.7 + 0.6;
        out.sound(
            "block.campfire.crackle",
            SoundChannel::Blocks,
            middle(pos),
            volume,
            pitch,
        );
    }
}

/// `AmbientLeavesBlockSoundPlayer.playAmbientLeavesSounds` of the poplar
/// leaves: enough of the same leaves and a log beside, counted as vanilla
/// does, stopping at the first side where both counts are exactly met.
pub(super) fn poplar_leaves(
    world: &World,
    state: u16,
    pos: IVec3,
    rng: &mut JavaRandom,
    out: &mut Animation<'_>,
) {
    if rng.next_int(300) != 0 {
        return;
    }
    let own = BlockStateId::new(state).map(|id| Block::from_state_id(id).id);
    let (mut logs, mut leaves) = (0, 0);
    for dir in HORIZONTAL {
        let next = state_at(world, pos + dir);
        if tagged(
            next,
            &tag::Block::MINECRAFT_REQUIRED_FOR_POPLAR_LEAF_AMBIENCE,
        ) {
            logs += 1;
        }
        if BlockStateId::new(next).map(|id| Block::from_state_id(id).id) == own {
            leaves += 1;
        }
        if logs == 1 && leaves == 3 {
            out.sound(
                "block.poplar_leaves.ambient",
                SoundChannel::Ambient,
                corner(pos),
                1.0,
                1.0,
            );
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chunk::{Chunk, Section};
    use crate::level::Level;

    /// Empty chunks around the origin.
    fn empty_level() -> Level {
        let mut level = Level::default();
        for cx in -1..=1 {
            for cz in -1..=1 {
                let sections = (0..24).map(|_| Section::empty()).collect();
                level.insert(Chunk::new(cx, cz, sections));
            }
        }
        level
    }

    fn id(block: &Block) -> u16 {
        block.default_state.id.as_u16()
    }

    /// Runs one block's whole `animateTick` (`animate_block`'s order) `ticks`
    /// times and keeps the events it played.
    fn heard(level: &Level, pos: IVec3, ticks: u32) -> Vec<&'static str> {
        let lookup = |_| None;
        let world = World::plain(level, &lookup);
        let state = level.block_state(pos.x, pos.y, pos.z).unwrap_or(0);
        let mut rng = JavaRandom::new(1);
        let mut level_random = JavaRandom::new(2);
        let mut out = Animation::new(&mut level_random);
        for _ in 0..ticks {
            super::super::blocks::animate(&world, state, pos, &mut rng, &mut out);
            super::super::glimmer::animate(&world, state, pos, &mut rng, &mut out);
            animate(&world, state, pos, &mut rng, &mut out);
            super::super::fluids::animate(&world, state, pos, &mut rng, &mut out);
        }
        out.sounds.iter().map(|s| s.event).collect()
    }

    #[test]
    fn a_wide_frozen_lake_creaks() {
        let mut level = empty_level();
        let pos = IVec3::new(0, 64, 0);
        level.set_block([0, 63, 0], id(&Block::WATER), false);
        for p in std::iter::once(pos).chain(rays(pos, 1, 8)) {
            level.set_block(p.to_array(), id(&Block::ICE), false);
        }
        assert!(heard(&level, pos, 60_000).contains(&"block.ice.ambient"));
        // A gap in the ice around keeps it quiet.
        level.set_block([0, 64, 5], 0, false);
        assert_eq!(heard(&level, pos, 60_000), Vec::<&str>::new());
    }

    #[test]
    fn open_lava_pops_and_rumbles() {
        let mut level = empty_level();
        level.set_block([0, 64, 0], id(&Block::LAVA), false);
        let events = heard(&level, IVec3::new(0, 64, 0), 5_000);
        assert!(events.contains(&"block.lava.pop"));
        assert!(events.contains(&"block.lava.ambient"));
        level.set_block([0, 65, 0], id(&Block::STONE), false);
        assert_eq!(
            heard(&level, IVec3::new(0, 64, 0), 5_000),
            Vec::<&str>::new()
        );
    }

    #[test]
    fn fire_and_soul_fire_crackle() {
        let mut level = empty_level();
        level.set_block([0, 63, 0], id(&Block::NETHERRACK), false);
        level.set_block([0, 64, 0], id(&Block::FIRE), false);
        level.set_block([2, 63, 0], id(&Block::SOUL_SAND), false);
        level.set_block([2, 64, 0], id(&Block::SOUL_FIRE), false);
        for pos in [IVec3::new(0, 64, 0), IVec3::new(2, 64, 0)] {
            let events = heard(&level, pos, 500);
            assert!(!events.is_empty() && events.iter().all(|e| *e == "block.fire.ambient"));
        }
    }

    #[test]
    fn the_rays_go_round_like_vanilla() {
        let near: Vec<IVec3> = rays(IVec3::ZERO, 1, 8).collect();
        assert_eq!(near.len(), 32);
        assert_eq!(near[0], IVec3::new(0, 0, -1));
        assert_eq!(near[8], IVec3::new(1, 0, 0));
        let far: Vec<IVec3> = rays(IVec3::ZERO, 8, 8).collect();
        assert_eq!(
            far,
            [
                IVec3::new(0, 0, -8),
                IVec3::new(8, 0, 0),
                IVec3::new(0, 0, 8),
                IVec3::new(-8, 0, 0)
            ]
        );
    }

    #[test]
    fn the_vanilla_tags_name_their_blocks() {
        let id = |b: &Block| b.default_state.id.as_u16();
        assert!(tagged(
            id(&Block::ICE),
            &tag::Block::MINECRAFT_TRIGGERS_AMBIENT_ICE_BLOCK_SOUNDS
        ));
        assert!(tagged(
            id(&Block::PACKED_ICE),
            &tag::Block::MINECRAFT_TRIGGERS_AMBIENT_ICE_CRYSTAL_SOUNDS
        ));
        assert!(tagged(
            id(&Block::TERRACOTTA),
            &tag::Block::MINECRAFT_TRIGGERS_AMBIENT_DESERT_DRY_VEGETATION_BLOCK_SOUNDS
        ));
        assert!(!tagged(
            id(&Block::STONE),
            &tag::Block::MINECRAFT_TRIGGERS_AMBIENT_DESERT_SAND_BLOCK_SOUNDS
        ));
    }
}
