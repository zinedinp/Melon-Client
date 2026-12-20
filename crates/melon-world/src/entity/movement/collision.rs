//! `AbstractBoat.canVehicleCollide`: the entities a vehicle bumps into.

use glam::DVec3;
use pumpkin_data::tag::{self, Taggable};
use pumpkin_data::{Block, BlockStateId};

use crate::entity::kind::EntityKind;
use crate::entity::mobs::warden::{POSE_DIGGING, POSE_EMERGING};
use crate::level::Level;
use crate::particle::client::prop;
use crate::physics;
use melon_core::bits::Bits;
use miraculix::cast::Cast;

melon_core::bits! {
    /// [`Other`]'s on/off fields.
    pub(crate) enum OtherFlag {
        /// `isAlive`.
        Alive,
        /// A living entity (`instanceof LivingEntity`).
        Living,
        /// A player in spectator mode (`isSpectator`).
        Spectator,
        /// `LivingEntity.onClimbable`.
        Climbing,
        /// Something rides it (`isVehicle`).
        Carrying,
        /// `HappyGhast.isOnStillTimeout` (`STAYS_STILL`).
        StaysStill,
        /// `Creaking.CAN_MOVE` is off.
        Frozen,
    }
}

/// What `canVehicleCollide` reads of the other entity.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Other {
    pub kind: EntityKind,
    /// `Pose`'s id, for a warden digging or emerging.
    pub pose: i32,
    /// The [`OtherFlag`]s that are on.
    pub flags: Bits<OtherFlag>,
}

impl Other {
    /// `canBeCollidedWith(vehicle) || isPushable()`; spectators never
    /// (`EntitySelector.NO_SPECTATORS`).
    pub(crate) fn stops_vehicle(self) -> bool {
        !self.flags.on(OtherFlag::Spectator) && (self.collidable() || self.pushable())
    }

    /// `canBeCollidedWith` for a vehicle that is no player.
    fn collidable(self) -> bool {
        match self.kind {
            EntityKind::Boat => true,
            EntityKind::Shulker => self.flags.on(OtherFlag::Alive),
            EntityKind::HappyGhast => {
                self.flags.on(OtherFlag::Alive) && self.flags.on(OtherFlag::StaysStill)
            }
            _ => false,
        }
    }

    /// `isPushable`.
    fn pushable(self) -> bool {
        let living = self.flags.on(OtherFlag::Alive) && !self.flags.on(OtherFlag::Climbing);
        match self.kind {
            EntityKind::Boat | EntityKind::Minecart | EntityKind::Parrot => true,
            EntityKind::Bat | EntityKind::ArmorStand => false,
            EntityKind::Warden => living && self.pose != POSE_DIGGING && self.pose != POSE_EMERGING,
            // `AbstractHorse.isPushable`, camels and llamas being ones too.
            k if k.is_equine()
                || matches!(
                    k,
                    EntityKind::Camel
                        | EntityKind::CamelHusk
                        | EntityKind::Llama
                        | EntityKind::TraderLlama
                ) =>
            {
                !self.flags.on(OtherFlag::Carrying)
            }
            EntityKind::Creaking => living && !self.flags.on(OtherFlag::Frozen),
            _ => self.flags.on(OtherFlag::Living) && living,
        }
    }
}

/// `LivingEntity.onClimbable` at `feet`: a climbable block, or an open
/// trapdoor over a ladder facing its way.
pub(crate) fn on_climbable(level: &Level, feet: DVec3) -> bool {
    let (x, y, z) = (
        feet.x.floor().saturating_as::<i32>(),
        feet.y.floor().saturating_as::<i32>(),
        feet.z.floor().saturating_as::<i32>(),
    );
    let state = physics::block_at(level, x, y, z);
    let block = Block::from_state_id(BlockStateId::new_or_air(state));
    if block.has_tag(&tag::Block::MINECRAFT_CLIMBABLE) {
        return true;
    }
    if !block.has_tag(&tag::Block::MINECRAFT_TRAPDOORS)
        || prop(state, "open").as_deref() != Some("true")
    {
        return false;
    }
    let below = physics::block_at(level, x, y - 1, z);
    Block::from_state_id(BlockStateId::new_or_air(below)) == &Block::LADDER
        && prop(below, "facing") == prop(state, "facing")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn other(kind: EntityKind, flags: &[OtherFlag]) -> Other {
        Other {
            kind,
            pose: 0,
            flags: Bits::of(flags),
        }
    }

    #[test]
    fn a_boat_bumps_into_mobs_carts_and_boats_but_not_the_dead_or_spectators() {
        use OtherFlag::{Alive, Living, Spectator};
        assert!(other(EntityKind::Player, &[Alive, Living]).stops_vehicle());
        assert!(other(EntityKind::Minecart, &[Alive]).stops_vehicle());
        assert!(other(EntityKind::Boat, &[Alive]).stops_vehicle());
        assert!(other(EntityKind::Shulker, &[Alive, Living, OtherFlag::Climbing]).stops_vehicle());
        assert!(!other(EntityKind::Player, &[Living]).stops_vehicle());
        assert!(!other(EntityKind::Player, &[Alive, Living, Spectator]).stops_vehicle());
        assert!(!other(EntityKind::ArmorStand, &[Alive, Living]).stops_vehicle());
        assert!(!other(EntityKind::Item, &[Alive]).stops_vehicle());
    }
}
