//! `FireworkRocketEntity.tick` on the client: a rocket on its own climbs,
//! one attached rides its glider, and each leaves a trail.

use super::{ClientEntity, DVec3, Entities, EntityKind, EntityMark, Level};
use crate::entity::appearance::ThingFlag;
use crate::entity::movement::camel::view_vector;
use crate::entity::player::Arm;
use crate::particle::{Kind, Spawn};
use crate::player::hands::Hand;
use pumpkin_data::item::Item;
use pumpkin_data::item_stack::ItemStack;

/// The living entity a rocket is attached to, as the rocket's tick reads it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RocketHolder {
    pub pos: DVec3,
    /// `getDeltaMovement`, after this tick's boosts.
    pub velocity: DVec3,
    /// The rocket's offset from its feet: [`hand_holding_rocket`] while it glides, else none.
    pub hand: DVec3,
}

/// `Entity.getHandHoldingItemAngle(Items.FIREWORK_ROCKET)` of a player:
/// half a block out to the side of the hand with the rocket.
#[must_use]
pub fn hand_holding_rocket(y_rot: f32, main_arm: Arm, [main, off]: [&ItemStack; 2]) -> DVec3 {
    let rocket = |stack: &ItemStack| stack.item.id == Item::FIREWORK_ROCKET.id;
    let arm = if rocket(off) && !rocket(main) {
        main_arm.opposite()
    } else {
        main_arm
    };
    let turn = if arm == Arm::Right { 80.0 } else { -80.0 };
    view_vector(0.0, y_rot + turn) * 0.5
}

impl ClientEntity {
    /// `FireworkRocketEntity.tick` of a rocket on its own: up and faster
    /// unless shot at an angle, its movement kept through any collision.
    pub(super) fn fly_rocket(&mut self, level: &Level) {
        if self.appearance.thing.attached_to.is_some() {
            return;
        }
        if !self.appearance.thing.flags.on(ThingFlag::ShotAtAngle) {
            let speed_up = if self.marks.on(EntityMark::HorizontalCollision) {
                1.0
            } else {
                1.15
            };
            self.velocity = self.velocity * DVec3::new(speed_up, 1.0, speed_up) + DVec3::Y * 0.04;
        }
        let movement = self.velocity;
        let (_, sideways) = self.move_by_velocity(level);
        self.marks.set(EntityMark::HorizontalCollision, sideways);
        self.velocity = movement;
        self.update_rotation();
    }

    /// What a rocket attached to this entity follows; none unless it lives.
    fn as_rocket_holder(&self) -> Option<RocketHolder> {
        if !self.is_living() {
            return None;
        }
        let hand = if self.appearance.fall_flying() && self.kind == EntityKind::Player {
            let hands = [Hand::Main, Hand::Off].map(|hand| self.equipment.hand(hand));
            hand_holding_rocket(self.yaw, self.appearance.main_arm(self.kind), hands)
        } else {
            DVec3::ZERO
        };
        Some(RocketHolder {
            pos: self.pos,
            velocity: self.velocity,
            hand,
        })
    }

    /// `FireworkRocketEntity.tick`'s attached half: at its holder's side,
    /// moving as it does.
    fn follow_holder(&mut self, holder: Option<RocketHolder>) {
        if let Some(holder) = holder {
            self.pos = holder.pos + holder.hand;
            self.velocity = holder.velocity;
        }
        self.update_rotation();
    }
}

impl Entities {
    /// The rest of `FireworkRocketEntity.tick` once the entities moved: the
    /// attached rockets follow their holders (`own` is the local player),
    /// and every rocket leaves a `FIREWORK` particle where it now is.
    pub fn tick_rockets(&mut self, own: RocketHolder) {
        let own_id = self.own_id;
        let attached: Vec<(i32, Option<RocketHolder>)> = self
            .by_id
            .values()
            .filter(|e| e.kind == EntityKind::FireworkRocket && !self.frozen.contains(&e.id))
            .filter_map(|rocket| {
                let holder = rocket.appearance.thing.attached_to?;
                let found = if holder == own_id {
                    Some(own)
                } else {
                    self.by_id
                        .get(&holder)
                        .and_then(ClientEntity::as_rocket_holder)
                };
                Some((rocket.id, found))
            })
            .collect();
        for (id, holder) in attached {
            if let Some(rocket) = self.by_id.get_mut(&id) {
                rocket.follow_holder(holder);
            }
        }
        let (frozen, particles) = (&self.frozen, &mut self.own_particles);
        for rocket in self.by_id.values_mut() {
            if rocket.kind != EntityKind::FireworkRocket || frozen.contains(&rocket.id) {
                continue;
            }
            let random = &mut rocket.random;
            let aux = DVec3::new(
                random.next_gaussian() * 0.05,
                -rocket.velocity.y * 0.5,
                random.next_gaussian() * 0.05,
            );
            particles.push(Spawn::simple(Kind::Firework, rocket.pos, aux));
        }
    }
}
