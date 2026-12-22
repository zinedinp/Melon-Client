//! The sounds that follow the game while they play (`SoundManager.tick`
//! for the `TickableSoundInstance`s): the elytra's wind, the minecarts',
//! the bees', the rides' and the End's flashes.

use super::InWorld;
use glam::DVec3;
use melon_assets::i18n::Lang;
use melon_audio::source::SoundSource;
use melon_audio::tickable::{
    Attenuation, SoundRandom, TickableSound, TickableSoundInstance, TickingSounds,
};
use melon_gui::text::StyledText;
use melon_net::play::game::EntityPacket;
use melon_net::play::game::sound::LevelEvent;
use melon_world::entity::appearance::AppearanceFlag;
use melon_world::entity::kind::EntityKind;
use melon_world::entity::tracker::ClientEntity;
use miraculix::cast::Cast;
use pumpkin_data::jukebox_song::JukeboxSong;

/// A playing tickable sound, ticked against the world.
pub(super) type Queued = Box<dyn TickableSoundInstance<Context = InWorld>>;
/// The playing tickable sounds.
pub(super) type Ticking = TickingSounds<Queued>;

/// `SoundEvents.ELYTRA_FLYING`.
const ELYTRA_FLYING: &str = "item.elytra.flying";
/// `ElytraOnPlayerSoundInstance.DELAY`: ticks it is silent and keeps on without a glide.
const ELYTRA_DELAY: u32 = 20;

impl InWorld {
    /// `SoundEngine.tickInGameSound` for the tickable sounds, after the
    /// entities as `Minecraft.tick` has it; a glide begun since starts the
    /// elytra's wind first.
    pub(super) fn tick_tickable_sounds(&mut self) {
        if self.player.take_glide_sound() {
            let sound = ElytraOnPlayerSound::new(self.audio.life);
            self.audio.ticking.play(Box::new(sound));
        }
        self.end_flash_sound();
        let mut ticking = std::mem::take(&mut self.audio.ticking);
        ticking.tick(self);
        self.audio.ticking = ticking;
        for sound in self.ambient.queued.get_mut().drain(..) {
            self.audio.ticking.queue(sound);
        }
    }

    /// `SoundEngine.play` of a tickable sound: not at all if it can't play.
    pub(super) fn play_tickable(&mut self, sound: Queued) {
        if sound.can_play_sound(self) {
            self.audio.ticking.play(sound);
        }
    }

    /// `ClientLevel.tick`'s End flash: its thunder from where it lit up,
    /// 30 ticks later. Melon has no `WinScreen` to keep it quiet.
    fn end_flash_sound(&mut self) {
        let (Some((now, angles)), Some((before, _))) = (self.end_flash(1.0), self.end_flash(0.0))
        else {
            return;
        };
        if now > 0.0 && before <= 0.0 {
            let sound = DirectionalSound::new("weather.end_flash", SoundSource::Weather, angles);
            self.audio.ticking.play_delayed(Box::new(sound), 30);
        }
    }

    /// `ClientPacketListener.postAddEntitySoundInstance`: a minecart's
    /// rattle, a bee's buzz.
    pub(super) fn post_add_entity_sounds(&mut self, id: Option<i32>) {
        let Some(entity) = id.and_then(|id| self.entities.get(id)) else {
            return;
        };
        match entity.kind {
            EntityKind::Minecart => {
                let sound = MinecartSound::new(entity);
                self.play_tickable(Box::new(sound));
            }
            EntityKind::Bee => {
                let angry = is_angry(entity, self.clocks.game_time());
                let sound = BeeSound::new(entity, angry);
                self.audio.ticking.queue(Box::new(sound));
            }
            _ => {}
        }
    }

    /// `LocalPlayer.startRiding`'s sounds: a new `ridingSoundId`, and the
    /// ride's loop for a minecart, a happy ghast or a nautilus.
    pub(super) fn start_riding_sounds(&mut self) {
        self.ambient.riding_sound_id = self.ambient.riding_sound_id.wrapping_add(1);
        let Some(vehicle) = self
            .entities
            .own_vehicle()
            .and_then(|id| self.entities.get(id))
        else {
            return;
        };
        let bound = (self.audio.life, self.ambient.riding_sound_id);
        let source = entity_source(vehicle);
        let sounds = match vehicle.kind {
            EntityKind::Minecart => vec![
                RidingSound::new(
                    vehicle,
                    bound,
                    Ride::minecart("entity.minecart.inside.underwater", true),
                ),
                RidingSound::new(
                    vehicle,
                    bound,
                    Ride::minecart("entity.minecart.inside", false),
                ),
            ],
            EntityKind::HappyGhast => {
                let ride = Ride::mount("entity.happy_ghast.riding", source, false);
                vec![RidingSound::new(vehicle, bound, ride)]
            }
            EntityKind::Nautilus => {
                let ride = Ride::mount("entity.nautilus.riding", source, true);
                vec![RidingSound::new(vehicle, bound, ride)]
            }
            EntityKind::ZombieNautilus => {
                let ride = Ride::mount("entity.zombie_nautilus.riding", source, true);
                vec![RidingSound::new(vehicle, bound, ride)]
            }
            _ => Vec::new(),
        };
        for sound in sounds {
            self.play_tickable(Box::new(sound));
        }
    }
}

/// The entity an `EntityPacket::Add` adds, for
/// [`InWorld::post_add_entity_sounds`] once it is in.
pub(super) fn added_entity(packet: &EntityPacket) -> Option<i32> {
    match packet {
        EntityPacket::Add(add) => Some(add.id),
        _ => None,
    }
}

/// `Entity.getSoundSource`.
pub(super) fn entity_source(entity: &ClientEntity) -> SoundSource {
    SoundSource::from_name(entity.sound_source().to_name()).unwrap_or(SoundSource::Neutral)
}

/// An entity a sound holds on to: gone (`isRemoved`) once its id is
/// another's or no one's.
#[derive(Clone, Copy)]
pub(super) struct Held {
    id: i32,
    uuid: uuid::Uuid,
}

impl Held {
    pub(super) fn of(entity: &ClientEntity) -> Self {
        Self {
            id: entity.id,
            uuid: entity.uuid,
        }
    }

    /// The entity, unless it is removed.
    pub(super) fn get(self, world: &InWorld) -> Option<&ClientEntity> {
        world
            .entities
            .get(self.id)
            .filter(|entity| entity.uuid == self.uuid)
    }

    /// `canPlaySound`: whether it isn't silent; a removed one keeps its last say.
    pub(super) fn audible(self, world: &InWorld) -> bool {
        self.get(world)
            .is_none_or(|entity| !entity.appearance.flags.on(AppearanceFlag::Silent))
    }
}

/// `(double) (float) entity.getX()` and so on, as the entity sounds place
/// themselves.
pub(super) fn float_position(at: DVec3) -> [f64; 3] {
    at.to_array().map(|v| f64::from(v.nearest_as::<f32>()))
}

/// `Vec3.horizontalDistance` of `velocity`, as a float.
fn horizontal_speed(velocity: DVec3) -> f32 {
    (velocity.x * velocity.x + velocity.z * velocity.z)
        .sqrt()
        .nearest_as::<f32>()
}

/// `LevelEvent.SOUND_PLAY_JUKEBOX_SONG`.
const JUKEBOX_PLAY: i32 = 1010;
/// `LevelEvent.SOUND_STOP_JUKEBOX_SONG`.
const JUKEBOX_STOP: i32 = 1011;

impl InWorld {
    /// `ClientboundLevelEventPacket`: its particles, a jukebox's song, its sounds.
    pub(super) fn level_event(&mut self, event: LevelEvent, lang: &Lang) {
        self.level_event_particles(&event);
        self.jukebox_event(&event, lang);
        self.on_level_event(event);
    }

    /// `LevelEventHandler.levelEvent`'s jukebox events: `playJukeboxSong`
    /// (with `Gui.setNowPlaying`) and `stopJukeboxSong`.
    fn jukebox_event(&mut self, event: &LevelEvent, lang: &Lang) {
        match event.event {
            JUKEBOX_PLAY => {
                let Some(song) = u32::try_from(event.data)
                    .ok()
                    .and_then(JukeboxSong::from_id)
                else {
                    return;
                };
                let audio = &mut self.audio;
                audio.jukebox_serial = audio.jukebox_serial.wrapping_add(1);
                audio.jukeboxes.insert(event.pos, audio.jukebox_serial);
                let sound = JukeboxSongSound::new(song, event.pos, audio.jukebox_serial);
                audio.ticking.play(Box::new(sound));
                let key = format!("jukebox_song.minecraft.{}", song.to_name());
                let text = lang.format("record.nowPlaying", &[lang.get_dynamic(&key)]);
                self.hud.set_now_playing(StyledText::plain(&text));
            }
            JUKEBOX_STOP => {
                self.audio.jukeboxes.remove(&event.pos);
            }
            _ => {}
        }
    }
}

/// `SimpleSoundInstance.forJukeboxSong`, played until its jukebox stops.
struct JukeboxSongSound {
    sound: TickableSound,
    pos: [i32; 3],
    serial: u32,
}

impl JukeboxSongSound {
    fn new(song: JukeboxSong, pos: [i32; 3], serial: u32) -> Self {
        let event = format!("music_disc.{}", song.to_name());
        let mut sound = TickableSound::new(event, SoundSource::Records);
        sound.volume = 4.0;
        sound.position = super::sounds::block_center(pos);
        Self { sound, pos, serial }
    }
}

impl TickableSoundInstance for JukeboxSongSound {
    type Context = InWorld;

    fn sound(&self) -> &TickableSound {
        &self.sound
    }

    fn tick(&mut self, world: &InWorld) {
        if world.audio.jukeboxes.get(&self.pos) != Some(&self.serial) {
            self.sound.stop();
        }
    }
}

/// `ElytraOnPlayerSoundInstance`: the wind of a glide, louder the faster it goes.
struct ElytraOnPlayerSound {
    sound: TickableSound,
    /// The `LocalPlayer` it is bound to ([`super::sounds::SoundState::life`]).
    life: u32,
    time: u32,
}

impl ElytraOnPlayerSound {
    fn new(life: u32) -> Self {
        let mut sound = TickableSound::new(ELYTRA_FLYING, SoundSource::Players);
        sound.looping = true;
        sound.delay = 0;
        sound.volume = 0.1;
        Self {
            sound,
            life,
            time: 0,
        }
    }

    /// `ElytraOnPlayerSoundInstance.tick`, the player looked at.
    fn tick_with(&mut self, removed: bool, gliding: bool, position: [f64; 3], speed: f32) {
        self.time = self.time.saturating_add(1);
        if removed || (self.time > ELYTRA_DELAY && !gliding) {
            self.sound.stop();
            return;
        }
        self.sound.position = position.map(|v| f64::from(v.nearest_as::<f32>()));
        (self.sound.volume, self.sound.pitch) = volume_and_pitch(self.time, speed);
    }
}

/// The volume and pitch at tick `time` of a glide whose squared speed is
/// `speed`: silent for a second, then fading in over the next.
fn volume_and_pitch(time: u32, speed: f32) -> (f32, f32) {
    let mut volume = if f64::from(speed) >= 1.0e-7 {
        (speed / 4.0).clamp(0.0, 1.0)
    } else {
        0.0
    };
    if time < ELYTRA_DELAY {
        volume = 0.0;
    } else if time < 2 * ELYTRA_DELAY {
        volume *= (time - ELYTRA_DELAY).nearest_as::<f32>() / 20.0;
    }
    let pitch = if volume > 0.8 {
        1.0 + (volume - 0.8)
    } else {
        1.0
    };
    (volume, pitch)
}

impl TickableSoundInstance for ElytraOnPlayerSound {
    type Context = InWorld;

    fn sound(&self) -> &TickableSound {
        &self.sound
    }

    fn tick(&mut self, world: &InWorld) {
        let player = &world.player;
        self.tick_with(
            world.audio.life != self.life,
            player.gliding(),
            player.feet().to_array(),
            player.velocity().length_squared().nearest_as::<f32>(),
        );
    }
}

/// `EntityBoundSoundInstance` on the local player: it follows the feet
/// until that `LocalPlayer` is gone.
pub(super) struct PlayerBoundSound {
    sound: TickableSound,
    life: u32,
}

impl PlayerBoundSound {
    pub(super) fn new(sound: TickableSound, life: u32) -> Self {
        Self { sound, life }
    }
}

impl TickableSoundInstance for PlayerBoundSound {
    type Context = InWorld;

    fn sound(&self) -> &TickableSound {
        &self.sound
    }

    fn tick(&mut self, world: &InWorld) {
        if world.audio.life == self.life {
            self.sound.position = world.player.feet().to_array();
        } else {
            self.sound.stop();
        }
    }
}

/// `NeutralMob.isAngry`: its anger ends after `game_time`.
fn is_angry(entity: &ClientEntity, game_time: i64) -> bool {
    let end = entity.appearance.anger_end;
    end > 0 && end.saturating_sub(game_time) > 0
}

/// `Mth.lerp`.
fn lerp(delta: f32, start: f32, end: f32) -> f32 {
    start + delta * (end - start)
}

/// `Mth.clampedLerp`.
fn clamped_lerp(factor: f32, start: f32, end: f32) -> f32 {
    if factor < 0.0 {
        start
    } else if factor > 1.0 {
        end
    } else {
        lerp(factor, start, end)
    }
}

/// `MinecartSoundInstance`: a minecart's rattle, louder the faster it
/// rolls. `isOnRails` only counts with the experimental
/// `NewMinecartBehavior`, which Melon lacks; and the instance's own `pitch`
/// field shadows the sound's, which stays at 1.
struct MinecartSound {
    sound: TickableSound,
    cart: Held,
}

impl MinecartSound {
    fn new(cart: &ClientEntity) -> Self {
        let mut sound = TickableSound::new("entity.minecart.riding", SoundSource::Neutral);
        sound.looping = true;
        sound.delay = 0;
        sound.volume = 0.0;
        sound.position = float_position(cart.tick_pos());
        Self {
            sound,
            cart: Held::of(cart),
        }
    }
}

impl TickableSoundInstance for MinecartSound {
    type Context = InWorld;

    fn sound(&self) -> &TickableSound {
        &self.sound
    }

    fn tick(&mut self, world: &InWorld) {
        let Some(cart) = self.cart.get(world) else {
            self.sound.stop();
            return;
        };
        self.sound.position = float_position(cart.tick_pos());
        let speed = horizontal_speed(cart.velocity());
        self.sound.volume = if speed >= 0.01 && world.level_settings.runs_normally() {
            lerp(speed.clamp(0.0, 0.5), 0.0, 0.7)
        } else {
            0.0
        };
    }

    fn can_play_sound(&self, world: &InWorld) -> bool {
        self.cart.audible(world)
    }

    fn can_start_silent(&self) -> bool {
        true
    }
}

/// `BeeFlyingSoundInstance` and `BeeAggressiveSoundInstance`: a bee's
/// buzz, handing over to the other once its anger turns.
struct BeeSound {
    sound: TickableSound,
    bee: Held,
    aggressive: bool,
    /// `BeeSoundInstance.hasSwitched`.
    switched: bool,
}

impl BeeSound {
    fn new(bee: &ClientEntity, aggressive: bool) -> Self {
        let event = if aggressive {
            "entity.bee.loop_aggressive"
        } else {
            "entity.bee.loop"
        };
        let mut sound = TickableSound::new(event, SoundSource::Neutral);
        sound.position = float_position(bee.tick_pos());
        sound.looping = true;
        sound.delay = 0;
        sound.volume = 0.0;
        Self {
            sound,
            bee: Held::of(bee),
            aggressive,
            switched: false,
        }
    }
}

/// `BeeSoundInstance.tick`'s volume and pitch at a horizontal `speed`.
fn bee_volume_and_pitch(speed: f32, baby: bool) -> (f32, f32) {
    if speed < 0.01 {
        return (0.0, 0.0);
    }
    let (min, max) = if baby { (1.1, 1.5) } else { (0.7, 1.1) };
    let volume = lerp(speed.clamp(0.0, 0.5), 0.0, 1.2);
    (volume, lerp(speed.clamp(min, max), min, max))
}

impl TickableSoundInstance for BeeSound {
    type Context = InWorld;

    fn sound(&self) -> &TickableSound {
        &self.sound
    }

    fn tick(&mut self, world: &InWorld) {
        let bee = self.bee.get(world);
        if let Some(bee) = bee
            && is_angry(bee, world.clocks.game_time()) != self.aggressive
            && !self.sound.is_stopped()
        {
            let other = BeeSound::new(bee, !self.aggressive);
            world.ambient.queued.borrow_mut().push(Box::new(other));
            self.switched = true;
        }
        let Some(bee) = bee.filter(|_| !self.switched) else {
            self.sound.stop();
            return;
        };
        self.sound.position = float_position(bee.tick_pos());
        let baby = bee.appearance.flags.on(AppearanceFlag::Baby);
        (self.sound.volume, self.sound.pitch) =
            bee_volume_and_pitch(horizontal_speed(bee.velocity()), baby);
    }

    fn can_play_sound(&self, world: &InWorld) -> bool {
        self.bee.audible(world)
    }

    fn can_start_silent(&self) -> bool {
        true
    }
}

/// What a `RidingEntitySoundInstance` is made with.
struct Ride {
    event: &'static str,
    source: SoundSource,
    /// `underwaterSound`: heard only under water, or only out of it.
    underwater: bool,
    volume_min: f32,
    volume_max: f32,
    amplifier: f32,
    /// `RidingMinecartSoundInstance`: the player's water and the
    /// horizontal speed count.
    minecart: bool,
}

impl Ride {
    /// `LocalPlayer.startRiding`'s minecart sounds.
    fn minecart(event: &'static str, underwater: bool) -> Self {
        Self {
            event,
            source: SoundSource::Neutral,
            underwater,
            volume_min: 0.0,
            volume_max: 0.75,
            amplifier: 1.0,
            minecart: true,
        }
    }

    /// `LocalPlayer.startRiding`'s happy ghast and nautilus sounds.
    fn mount(event: &'static str, source: SoundSource, underwater: bool) -> Self {
        Self {
            event,
            source,
            underwater,
            volume_min: 0.0,
            volume_max: 1.0,
            amplifier: 5.0,
            minecart: false,
        }
    }

    /// `RidingEntitySoundInstance.tick`'s volume at `speed`.
    fn volume(&self, speed: f32) -> f32 {
        if speed >= 0.01 {
            self.amplifier * clamped_lerp(speed, self.volume_min, self.volume_max)
        } else {
            self.volume_min
        }
    }
}

/// `RidingEntitySoundInstance` and `RidingMinecartSoundInstance`: the
/// local player's ride, heard while it lasts.
struct RidingSound {
    sound: TickableSound,
    vehicle: Held,
    /// The `LocalPlayer` ([`super::sounds::SoundState::life`]) and its
    /// `ridingSoundId` then.
    bound: (u32, u32),
    ride: Ride,
}

impl RidingSound {
    fn new(vehicle: &ClientEntity, bound: (u32, u32), ride: Ride) -> Self {
        let mut sound = TickableSound::new(ride.event, ride.source);
        sound.position = vehicle.tick_pos().to_array();
        sound.attenuation = Attenuation::None;
        sound.looping = true;
        sound.delay = 0;
        sound.volume = ride.volume_min;
        Self {
            sound,
            vehicle: Held::of(vehicle),
            bound,
            ride,
        }
    }
}

impl TickableSoundInstance for RidingSound {
    type Context = InWorld;

    fn sound(&self) -> &TickableSound {
        &self.sound
    }

    fn tick(&mut self, world: &InWorld) {
        let riding = (world.audio.life, world.ambient.riding_sound_id) == self.bound
            && world.entities.own_vehicle() == Some(self.vehicle.id);
        let Some(vehicle) = self.vehicle.get(world).filter(|_| riding) else {
            self.sound.stop();
            return;
        };
        let under = if self.ride.minecart {
            world.ambient.under_water()
        } else {
            let eye = DVec3::new(0.0, f64::from(vehicle.eye_height()), 0.0);
            melon_world::physics::eye_in_water(&world.level, vehicle.tick_pos() + eye)
        };
        if under != self.ride.underwater {
            self.sound.volume = self.ride.volume_min;
            return;
        }
        let velocity = vehicle.velocity();
        let speed = if self.ride.minecart {
            horizontal_speed(velocity)
        } else {
            velocity.length().nearest_as::<f32>()
        };
        self.sound.volume = self.ride.volume(speed);
        self.sound.position = vehicle.tick_pos().to_array();
    }

    fn can_play_sound(&self, world: &InWorld) -> bool {
        self.vehicle.audible(world)
    }

    fn can_start_silent(&self) -> bool {
        true
    }
}

/// `DirectionalSoundInstance`: heard ten blocks from the camera toward
/// `xAngle` and `yAngle`, unattenuated.
struct DirectionalSound {
    sound: TickableSound,
    offset: DVec3,
}

impl DirectionalSound {
    /// Handed `ClientLevel.random`: its variant is drawn from the level's
    /// random when `playDelayed` starts it.
    fn new(event: &'static str, source: SoundSource, (x_angle, y_angle): (f32, f32)) -> Self {
        let mut sound = TickableSound::new(event, source);
        sound.attenuation = Attenuation::None;
        sound.random = SoundRandom::Level;
        Self {
            sound,
            offset: direction_from_rotation(x_angle, y_angle) * 10.0,
        }
    }
}

/// `Vec3.directionFromRotation`, with `Mth`'s sine table.
fn direction_from_rotation(x_angle: f32, y_angle: f32) -> DVec3 {
    use melon_core::math::angle::{cos, sin};
    const DEGREES: f32 = 0.017_453_292;
    let yaw = -y_angle * DEGREES - std::f32::consts::PI;
    let pitch = -x_angle * DEGREES;
    let horizontal = -cos(pitch);
    DVec3::new(
        f64::from(sin(yaw) * horizontal),
        f64::from(sin(pitch)),
        f64::from(cos(yaw) * horizontal),
    )
}

impl TickableSoundInstance for DirectionalSound {
    type Context = InWorld;

    fn sound(&self) -> &TickableSound {
        &self.sound
    }

    /// `setPosition` from the last rendered camera.
    fn tick(&mut self, world: &InWorld) {
        let camera = world.audio.ears.map_or_else(
            || world.player.tick_eye(),
            |ears| DVec3::from_array(ears.position),
        );
        self.sound.position = (camera + self.offset).to_array();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bee_buzzes_louder_and_higher_the_faster_it_flies() {
        assert_eq!(bee_volume_and_pitch(0.005, false), (0.0, 0.0));
        let (volume, pitch) = bee_volume_and_pitch(0.25, false);
        // The speed is clamped to the pitch range before the lerp.
        assert!((volume - 0.3).abs() < 1e-6 && (pitch - 0.98).abs() < 1e-6);
        let (volume, pitch) = bee_volume_and_pitch(2.0, true);
        assert!((volume - 0.6).abs() < 1e-6 && (pitch - 1.1 - 1.5 * 0.4).abs() < 1e-6);
    }

    #[test]
    fn a_ride_is_louder_with_speed_up_to_its_cap() {
        let mount = Ride::mount("entity.happy_ghast.riding", SoundSource::Neutral, false);
        assert_eq!(mount.volume(0.005), 0.0);
        assert!((mount.volume(0.1) - 0.5).abs() < 1e-6);
        assert_eq!(mount.volume(3.0), 5.0);
        let cart = Ride::minecart("entity.minecart.inside", false);
        assert!((cart.volume(0.5) - 0.375).abs() < 1e-6);
    }

    #[test]
    fn the_end_flash_is_heard_toward_its_angles() {
        let ahead = direction_from_rotation(0.0, 0.0);
        assert!((ahead - DVec3::Z).length() < 1e-3, "{ahead}");
        let up = direction_from_rotation(-90.0, 0.0);
        assert!((up - DVec3::Y).length() < 1e-3, "{up}");
    }

    #[test]
    fn the_wind_is_silent_for_a_second_then_fades_in_and_rises_in_pitch_when_fast() {
        assert_eq!(volume_and_pitch(19, 4.0), (0.0, 1.0));
        assert_eq!(volume_and_pitch(30, 2.0), (0.25, 1.0));
        assert_eq!(volume_and_pitch(40, 1.0e-8), (0.0, 1.0));
        let (volume, pitch) = volume_and_pitch(40, 3.6);
        assert!((volume - 0.9).abs() < 1e-6 && (pitch - 1.1).abs() < 1e-6);
        let (volume, pitch) = volume_and_pitch(100, 9.0);
        assert_eq!(volume, 1.0);
        assert!((pitch - 1.2).abs() < 1e-6);
    }

    #[test]
    fn the_wind_outlasts_a_short_glide_by_its_delay_and_stops_with_the_player() {
        let mut elytra = ElytraOnPlayerSound::new(0);
        assert!(elytra.sound.looping);
        assert_eq!(elytra.sound.volume, 0.1);
        for _ in 0..ELYTRA_DELAY {
            elytra.tick_with(false, false, [1.0, 2.0, 3.0], 1.0);
        }
        assert!(!elytra.sound.is_stopped());
        assert_eq!(elytra.sound.position, [1.0, 2.0, 3.0]);
        elytra.tick_with(false, false, [1.0, 2.0, 3.0], 1.0);
        assert!(elytra.sound.is_stopped() && !elytra.sound.looping);
        let mut removed = ElytraOnPlayerSound::new(0);
        removed.tick_with(true, true, [0.0; 3], 1.0);
        assert!(removed.sound.is_stopped());
    }
}
