//! A tracked entity's client tick.

use super::{
    Aabb, ClientEntity, Component, DEATH_DURATION, DVec3, EntityKind, MAX_SWELL, Magic, Swim,
    SwimTurn, armadillo, breeze, camel, copper_golem, creaking, fox, golem, mobs, rot_lerp,
    sniffer, tick_head_turn, warden, wrap_degrees,
};
use crate::entity::appearance::AppearanceFlag;
use crate::entity::cape;
use crate::entity::tracker::EntityMark;
use miraculix::cast::Cast;

impl ClientEntity {
    /// `AbstractClientPlayer.updateBob` (`resetBob` riding; a mannequin's never bobs) and
    /// `elytraAnimationState.tick`.
    fn tick_back(&mut self) {
        let a = &self.appearance;
        let back = &mut self.gear.back;
        if self.kind == EntityKind::Player {
            if self.vehicle.is_some() {
                back.cloak.reset_bob();
            } else {
                let target =
                    cape::bob_target(self.on_ground, a.dying(), a.swimming(), self.velocity);
                back.cloak.update_bob(target);
            }
        }
        back.elytra
            .tick(a.fall_flying(), a.crouching_pose(), self.velocity);
    }

    /// The client-side tick; the server's moves play `speed` times as fast.
    pub(super) fn tick(&mut self, speed: f32) {
        self.prev_pos = self.pos;
        self.prev_yaw = self.yaw;
        self.prev_pitch = self.pitch;
        self.prev_head = self.head;
        self.prev_body = self.body;
        self.gear.flight.start_tick(self.velocity);
        if self.kind.is_avatar() {
            self.gear.back.cloak.tick(self.pos);
        }
        self.age = self.age.wrapping_add(1);
        self.arrow_shake = (self.arrow_shake - 1).max(0);
        if let Some(life) = &mut self.fangs_life {
            *life -= 1;
        }
        if matches!(self.kind, EntityKind::SulfurCube | EntityKind::Minecart) && self.fuse_ticks > 0
        {
            self.fuse_ticks -= 1;
        }
        if let Some(display) = &mut self.display {
            display.tick(self.age.wrapping_as::<i32>());
        }
        self.tick_kind_motion();
        self.tick_kind_animations();
        self.using_ticks = if self.appearance.using_hand().is_some() {
            self.using_ticks + 1
        } else {
            0
        };

        self.tick_lerp(speed);
        if self.kind == EntityKind::Player {
            self.gear.flight.step_motion(&mut self.velocity);
        }
        self.gear.flight.count_glide(self.appearance.fall_flying());
        self.tick_back();

        let moved = self.pos - self.prev_pos;
        let side = moved.x * moved.x + moved.z * moved.z;
        self.moving = side > 1.0e-7;
        if self.kind.is_mob() {
            self.body_rotation.tick(
                side > 2.500_000_3e-7,
                self.yaw,
                &mut self.body,
                &mut self.head,
            );
        } else if self.kind.is_avatar() {
            self.body = tick_head_turn(self.body, self.walk_direction(moved), self.head, 50.0);
        } else {
            self.body = self.yaw;
        }

        let dying = self.appearance.dying();
        if dying && self.wince.death_time < DEATH_DURATION {
            self.wince.death_time += 1;
        }
        // `calculateEntityAnimation`: no walk while riding or dead.
        if dying || self.vehicle.is_some() {
            self.walk.stop();
        } else if !self.marks.on(EntityMark::Driven) {
            let distance = if self.omnidirectional_air_mover() {
                moved.length()
            } else {
                side.sqrt()
            };
            self.update_walk_animation(distance.nearest_as::<f32>());
        }
        self.tick_parts(moved);
    }

    /// The kinds whose state steps each tick: cats to camels, vehicles,
    /// iron golems and horses (a camel before the horses it is one of).
    fn tick_kind_motion(&mut self) {
        match self.kind {
            EntityKind::Cat => {
                self.feline.0 = self.feline.1;
                self.feline.1.step(
                    self.appearance.flags.on(AppearanceFlag::Lying),
                    self.appearance.flags.on(AppearanceFlag::Relaxed),
                );
            }
            EntityKind::Wolf | EntityKind::Fox => {
                self.interest.0 = self.interest.1;
                let target = if self.appearance.flags.on(AppearanceFlag::Interested) {
                    1.0
                } else {
                    0.0
                };
                self.interest.1 += (target - self.interest.1) * 0.4;
                if self.kind == EntityKind::Fox {
                    self.fox_crouch.0 = self.fox_crouch.1;
                    if self.appearance.fox_flags & fox::FLAG_CROUCHING != 0 {
                        self.fox_crouch.1 = (self.fox_crouch.1 + 0.2).min(5.0);
                    } else {
                        self.fox_crouch.1 = 0.0;
                    }
                }
            }
            EntityKind::PolarBear => {
                self.polar_stand.0 = self.polar_stand.1;
                let step = if self.appearance.flags.on(AppearanceFlag::PolarStanding) {
                    1.0
                } else {
                    -1.0
                };
                self.polar_stand.1 = (self.polar_stand.1 + step).clamp(0.0, 6.0);
            }
            EntityKind::Armadillo => {
                let state = self.appearance.armadillo_state;
                if state == self.armadillo_seen {
                    self.armadillo_ticks = self.armadillo_ticks.saturating_add(1);
                } else {
                    self.armadillo_seen = state;
                    self.armadillo_ticks = 0;
                }
                armadillo::tick_anim(
                    &mut self.anim,
                    self.age.wrapping_as::<i32>(),
                    state,
                    self.armadillo_ticks,
                );
            }
            EntityKind::Camel | EntityKind::CamelHusk => {
                let sitting = self.appearance.camel_pose_tick < 0;
                if self.appearance.camel_pose_tick == self.camel_seen_tick {
                    self.camel_pose_age = self.camel_pose_age.saturating_add(1);
                } else {
                    self.camel_seen_tick = self.appearance.camel_pose_tick;
                    self.camel_pose_age = 0;
                }
                let age = self.camel_pose_age;
                let seat = match (sitting, age) {
                    (true, ..40) => mobs::camel::Seat::SittingDown,
                    (true, _) => mobs::camel::Seat::Sitting,
                    (false, ..52) if self.appearance.camel_pose_tick != 0 => {
                        mobs::camel::Seat::StandingUp
                    }
                    (false, _) => mobs::camel::Seat::Standing,
                };
                self.camel.tick(
                    &mut self.anim,
                    self.age.wrapping_as::<i32>(),
                    seat,
                    self.appearance.flags.on(AppearanceFlag::Dashing),
                );
            }
            EntityKind::Boat | EntityKind::Minecart => {
                let a = &mut self.appearance;
                a.vehicle_hurt = (a.vehicle_hurt - 1).max(0);
                a.vehicle_damage = (a.vehicle_damage - 1.0).max(0.0);
                // A steered boat's clocks run after its move (`drive`).
                if self.kind == EntityKind::Boat && !self.marks.on(EntityMark::Driven) {
                    self.paddles.tick(a.paddles);
                }
            }
            EntityKind::IronGolem => {
                self.golem.0 = (self.golem.0 - 1).max(0);
                self.golem.1 = (self.golem.1 - 1).max(0);
            }
            k if k.is_equine() => {
                self.equine.0 = self.equine.1;
                let a = &self.appearance;
                let (eating, rearing, mouth) =
                    (a.horse_eating(), a.horse_rearing(), a.horse_mouth_open());
                self.equine.1.step(eating, rearing, mouth);
            }
            _ => {}
        }
    }

    /// The kinds whose keyframe animations step each tick.
    fn tick_kind_animations(&mut self) {
        match self.kind {
            EntityKind::Sniffer => {
                sniffer::tick_anim(
                    &mut self.anim,
                    self.age.wrapping_as::<i32>(),
                    self.appearance.sniffer_state,
                );
            }
            EntityKind::Warden => {
                warden::tick_anim(
                    &mut self.anim,
                    self.age.wrapping_as::<i32>(),
                    self.appearance.pose,
                );
                let beat = self
                    .warden
                    .tick(self.age.wrapping_as::<i32>(), self.appearance.warden_anger);
                if beat && !self.appearance.flags.on(AppearanceFlag::Silent) {
                    // `getVoicePitch`; a warden is never a baby.
                    let random = &mut self.random;
                    let pitch = (random.next_float() - random.next_float()) * 0.2 + 1.0;
                    self.sounds.push(("entity.warden.heartbeat", pitch));
                }
            }
            EntityKind::Breeze => {
                breeze::tick_anim(
                    &mut self.anim,
                    self.age.wrapping_as::<i32>(),
                    self.appearance.pose,
                );
            }
            EntityKind::Creaking => {
                creaking::tick_anim(
                    &mut self.anim,
                    self.age.wrapping_as::<i32>(),
                    false,
                    false,
                    false,
                );
            }
            EntityKind::Frog => {
                let tick = self.age.wrapping_as::<i32>();
                let pose = self.appearance.pose;
                self.anim[mobs::frog::JUMP]
                    .animate_when(pose == mobs::frog::POSE_LONG_JUMPING, tick);
                self.anim[mobs::frog::CROAK].animate_when(pose == mobs::frog::POSE_CROAKING, tick);
                self.anim[mobs::frog::TONGUE]
                    .animate_when(pose == mobs::frog::POSE_USING_TONGUE, tick);
                let idle_water = self.in_water && !self.moving;
                self.anim[mobs::frog::IDLE_WATER].animate_when(idle_water, tick);
            }
            EntityKind::Rabbit => {
                self.rabbit.tick(
                    &mut self.anim,
                    self.age.wrapping_as::<i32>(),
                    self.leash_holder.is_some(),
                );
            }
            EntityKind::Bat => {
                let tick = self.age.wrapping_as::<i32>();
                let resting = self.appearance.flags.on(AppearanceFlag::Resting);
                self.anim[mobs::bat::REST].animate_when(resting, tick);
                self.anim[mobs::bat::FLY].animate_when(!resting, tick);
            }
            EntityKind::CopperGolem => self.tick_copper_golem(),
            _ => {}
        }
    }

    /// The copper golem's chest animations, by its state.
    fn tick_copper_golem(&mut self) {
        use copper_golem::{
            CHEST_ITEM_DROP, CHEST_ITEM_NODROP, CHEST_NOITEM_GET, CHEST_NOITEM_NOGET, IDLE,
            STATE_DROPPING_ITEM, STATE_DROPPING_NO_ITEM, STATE_GETTING_ITEM, STATE_GETTING_NO_ITEM,
        };
        let tick = self.age.wrapping_as::<i32>();
        let state = self.appearance.copper_state;
        match state {
            STATE_GETTING_ITEM => {
                self.anim[CHEST_NOITEM_GET].start_if_stopped(tick);
            }
            STATE_GETTING_NO_ITEM => {
                self.anim[CHEST_NOITEM_NOGET].start_if_stopped(tick);
            }
            STATE_DROPPING_ITEM => {
                self.anim[CHEST_ITEM_DROP].start_if_stopped(tick);
            }
            STATE_DROPPING_NO_ITEM => {
                self.anim[CHEST_ITEM_NODROP].start_if_stopped(tick);
            }
            _ => {
                self.anim[IDLE].stop();
                self.anim[CHEST_NOITEM_GET].stop();
                self.anim[CHEST_NOITEM_NOGET].stop();
                self.anim[CHEST_ITEM_DROP].stop();
                self.anim[CHEST_ITEM_NODROP].stop();
            }
        }
    }

    /// A step of the server's position and head interpolation.
    fn tick_lerp(&mut self, speed: f32) {
        // A bobber glides in its own tick (`tick_hook`).
        if self.gear.hook.is_none()
            && let Some(at) = self.lerp.advance(speed)
        {
            self.pos = at.pos;
            self.yaw = at.yaw;
            self.pitch = at.pitch;
        }
        if let Some((target, steps)) = &mut self.head_lerp {
            self.head = rot_lerp(1.0 / (*steps).nearest_as::<f32>(), self.head, *target);
            *steps -= 1;
            if *steps == 0 {
                self.head_lerp = None;
            }
        }
    }

    /// Hurt time, custom moves, the swing and the parts kinds tick on their own;
    /// `moved` is this tick's motion.
    fn tick_parts(&mut self, moved: DVec3) {
        if self.wince.hurt_time > 0 {
            self.wince.hurt_time -= 1;
        }
        if let Some((_, age)) = &mut self.custom_move {
            *age += 1;
            if *age >= super::CUSTOM_MOVE_TICKS {
                self.custom_move = None;
            }
        }
        self.swing.tick();
        if self.kind == EntityKind::Creeper {
            self.tick_swell();
        }
        if self.kind == EntityKind::Chicken {
            self.tick_flap();
        }
        if self.kind.is_cube() {
            self.tick_squish();
        }
        if self.kind == EntityKind::Shulker {
            self.tick_peek();
        }
        match self.kind {
            EntityKind::Guardian | EntityKind::ElderGuardian => {
                self.guardian.tick(
                    self.in_water,
                    self.appearance.flags.on(AppearanceFlag::GuardianMoving),
                );
            }
            EntityKind::Axolotl => self.tick_axolotl(),
            _ => {}
        }
        // `EnderDragon.aiStep`: a living dragon records its height and turn.
        if self.kind == EntityKind::EnderDragon && !self.appearance.dying() {
            self.dragon_flight
                .get_or_insert_default()
                .record(self.pos.y, wrap_degrees(self.yaw));
        }
        if self.kind.is_squid() {
            self.squid.tick(self.in_water, moved);
            self.body = self.squid.y_body;
        }
        self.prev_swim_amount = self.swim_amount;
        self.swim_amount = Swim::step(self.swim_amount, self.appearance.visually_swimming());
    }

    /// The swimming box, which `isInWater` tests.
    pub(super) fn water_box(&self) -> Aabb {
        let (w, h) = self.size();
        let h = if self.kind.is_avatar() && self.appearance.visually_swimming() {
            h.min(0.6)
        } else {
            h
        };
        Aabb::at_feet(self.pos, f64::from(w), f64::from(h)).deflate(0.001)
    }

    /// How a swimmer's body is laid down, if this kind swims.
    pub(super) fn swim(&self, partial: f32) -> Swim {
        let turn = match self.kind {
            EntityKind::Player | EntityKind::Mannequin => SwimTurn::Avatar {
                in_water: self.in_water,
                visually_swimming: self.appearance.visually_swimming(),
            },
            EntityKind::Drowned => SwimTurn::Drowned {
                height: self.size().1,
            },
            _ => SwimTurn::None,
        };
        Swim {
            amount: self.prev_swim_amount + (self.swim_amount - self.prev_swim_amount) * partial,
            turn,
        }
    }

    /// `LivingEntity.tick`'s `yBodyRotT`.
    pub(super) fn walk_direction(&self, moved: DVec3) -> f32 {
        if self.swing.current().is_some() {
            return self.yaw;
        }
        if moved.x * moved.x + moved.z * moved.z <= 0.002_500_000_2 {
            return self.body;
        }
        let walk = (moved.z.atan2(moved.x).nearest_as::<f32>()).to_degrees() - 90.0;
        let off = (wrap_degrees(self.yaw) - walk).abs();
        if 95.0 < off && off < 265.0 {
            walk - 180.0
        } else {
            walk
        }
    }

    /// `Creeper.tick`'s fuse.
    pub(super) fn tick_swell(&mut self) {
        self.prev_swell = self.swell;
        let dir = if self.appearance.flags.on(AppearanceFlag::Ignited) {
            1
        } else {
            self.appearance.swell_dir
        };
        self.swell = (self.swell + dir).clamp(0, MAX_SWELL);
    }

    /// `Axolotl.tickAdultAnimations` and `tickBabyAnimations`.
    pub(super) fn tick_axolotl(&mut self) {
        use mobs::axolotl as ax;
        let (dead, wet, ground) = (
            self.appearance.flags.on(AppearanceFlag::PlayingDead),
            self.in_water,
            self.on_ground,
        );
        let moving = self.walk.speed(1.0) > 1.0e-5
            || !crate::same(self.pitch, self.prev_pitch)
            || !crate::same(self.yaw, self.prev_yaw);
        self.axolotl.moving.tick(moving);
        if self.appearance.flags.on(AppearanceFlag::Baby) {
            let tick = self.age.wrapping_as::<i32>();
            let target = if dead {
                ax::PLAY_DEAD
            } else if moving {
                if wet && !ground { ax::SWIM } else { ax::WALK }
            } else if wet && !ground {
                ax::IDLE_UNDERWATER
            } else if wet {
                ax::IDLE_UNDERWATER_FLOOR
            } else {
                ax::IDLE_FLOOR
            };
            for (slot, anim) in self.anim.iter_mut().enumerate().take(ax::BABY_SLOTS) {
                if slot == target {
                    anim.start_if_stopped(tick);
                } else {
                    anim.stop();
                }
            }
        } else {
            self.axolotl.playing_dead.tick(dead);
            self.axolotl.in_water.tick(!dead && wet);
            self.axolotl.on_ground.tick(!dead && !wet && ground);
        }
    }

    /// `GuardianRenderState`'s spikes and tail.
    pub(crate) fn guardian_pose(&self, partial: f32) -> mobs::guardian::GuardianPose {
        self.guardian.pose(partial)
    }

    /// The factors an adult axolotl is posed by.
    pub(crate) fn axolotl_factors(&self, partial: f32) -> mobs::axolotl::Factors {
        self.axolotl.factors(partial)
    }

    /// `AbstractCubeMob.tick`'s squish.
    pub(super) fn tick_squish(&mut self) {
        self.prev_squish = self.squish;
        self.squish += (self.target_squish - self.squish) * 0.5;
        if self.on_ground && !self.marks.on(EntityMark::WasOnGround) {
            self.target_squish = -0.5;
        } else if !self.on_ground && self.marks.on(EntityMark::WasOnGround) {
            self.target_squish = 1.0;
        }
        self.marks.set(EntityMark::WasOnGround, self.on_ground);
        self.target_squish *= 0.6;
    }

    /// What `IronGolemRenderer.extractRenderState` reads.
    pub fn golem_pose(&self, partial: f32) -> golem::GolemPose {
        golem::GolemPose {
            attack: if self.golem.0 > 0 {
                self.golem.0.nearest_as::<f32>() - partial
            } else {
                0.0
            },
            offer_flower: self.golem.1,
        }
    }

    /// Works out what the custom name makes renderers do, with the text `text_of` gives.
    pub(crate) fn resolve_name(&mut self, text_of: &impl Fn(&Component) -> String) {
        if !self.marks.take(EntityMark::NamePending) {
            return;
        }
        self.appearance.magic = self
            .custom_name
            .as_deref()
            .map_or(Magic::None, |name| Magic::of(&text_of(name)));
    }

    /// `TntRenderState.fuseRemainingInTicks`: `getFuse - partial + 1`.
    pub fn fuse_remaining(&self, partial: f32) -> f32 {
        self.appearance.fuse.nearest_as::<f32>() - partial + 1.0
    }

    /// `ageInTicks`: the entity's ticks with the partial one.
    pub fn age_in_ticks(&self, partial: f32) -> f32 {
        self.age.nearest_as::<f32>() + partial
    }

    /// `Entity.tickCount`: the client ticks since it was added.
    #[must_use]
    pub fn tick_count(&self) -> i32 {
        self.age.wrapping_as::<i32>()
    }

    /// `LivingEntityRenderer.isEntityUpsideDown`: a `Dinnerbone`.
    pub fn upside_down(&self) -> bool {
        !self.kind.is_avatar() && self.appearance.magic == Magic::UpsideDown
    }

    /// `omnidirectionalAirMover`: whose walk counts the climb too.
    fn omnidirectional_air_mover(&self) -> bool {
        match self.kind {
            EntityKind::Bee | EntityKind::Parrot => true,
            EntityKind::SulfurCube => !self
                .equipment
                .get(crate::entity::wire::EquipmentSlot::Body)
                .is_empty(),
            _ => false,
        }
    }

    /// `updateWalkAnimation`, with the overrides of the mobs that walk
    /// their own way.
    pub(super) fn update_walk_animation(&mut self, distance: f32) {
        let scale = if self.appearance.flags.on(AppearanceFlag::Baby) {
            3.0
        } else {
            1.0
        };
        match self.kind {
            // `Creaking`: quick to swing, no baby.
            EntityKind::Creaking => self.walk.update((distance * 25.0).min(3.0), 0.4, 1.0),
            // `Camel`: only standing and not dashing, and slow to ease.
            EntityKind::Camel | EntityKind::CamelHusk => {
                let standing = self.appearance.pose == 0 && !self.anim[camel::DASH].is_started();
                let target = if standing {
                    (distance * 6.0).min(1.0)
                } else {
                    0.0
                };
                self.walk.update(target, 0.2, scale);
            }
            // `Frog`: not while it leaps.
            EntityKind::Frog => {
                let target = if self.anim[mobs::frog::JUMP].is_started() {
                    0.0
                } else {
                    (distance * 25.0).min(1.0)
                };
                self.walk.update(target, 0.4, scale);
            }
            _ => self
                .walk
                .tick(distance, self.appearance.flags.on(AppearanceFlag::Baby)),
        }
    }

    /// `SquidRenderState`: the tentacle angle, and how the body lies.
    /// `EnderDragonRenderState.getHistoricalPos` for delays 0 to 23; a
    /// dying dragon's at partial 0 (`state.partialTicks`).
    pub fn dragon_history(&self, partial: f32) -> [mobs::dragon::Sample; mobs::dragon::SAMPLES] {
        let partial = if self.appearance.dying() {
            0.0
        } else {
            partial
        };
        self.dragon_flight
            .as_ref()
            .map_or_else(Default::default, |history| history.samples(partial))
    }

    pub(crate) fn squid_pose(&self, partial: f32) -> (f32, mobs::squid::Tilt) {
        (
            self.squid.tentacle_angle(partial),
            self.squid
                .tilt(partial, self.appearance.flags.on(AppearanceFlag::Baby)),
        )
    }

    /// `Shulker.updatePeekAmount`: 0.05 a tick toward the synced peek.
    pub(super) fn tick_peek(&mut self) {
        self.prev_peek = self.peek;
        let target = mobs::shulker::peek_from_data(self.appearance.shulker_peek);
        self.peek = if self.peek > target {
            (self.peek - 0.05).clamp(target, 1.0)
        } else {
            (self.peek + 0.05).clamp(0.0, target)
        };
    }

    /// `Shulker.getClientPeekAmount`.
    pub fn peek(&self, partial: f32) -> f32 {
        self.prev_peek + (self.peek - self.prev_peek) * partial
    }

    /// `SlimeRenderState.squish`.
    pub(crate) fn squish(&self, partial: f32) -> f32 {
        self.prev_squish + (self.squish - self.prev_squish) * partial
    }

    /// `Chicken.aiStep`'s wing flapping.
    pub(super) fn tick_flap(&mut self) {
        self.prev_flap = self.flap;
        self.prev_flap_speed = self.flap_speed;
        let up = if self.on_ground { -1.0 } else { 4.0 };
        self.flap_speed = (self.flap_speed + up * 0.3).clamp(0.0, 1.0);
        if !self.on_ground && self.flapping < 1.0 {
            self.flapping = 1.0;
        }
        self.flapping *= 0.9;
        self.flap += self.flapping * 2.0;
    }
}
