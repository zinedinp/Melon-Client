//! What the local player's hands are doing, tick by tick.

use melon_core::util::random::JavaRandom;
use pumpkin_data::data_component_impl::{
    BlocksAttacksImpl, BreakSoundImpl, ConsumableImpl, ConsumeAnimation, FoodImpl, IdOr,
    KineticWeaponImpl, SoundEvent, SwingAnimationImpl, SwingAnimationType, UseEffectsImpl,
};
use pumpkin_data::item_stack::ItemStack;

use crate::entity::humanoid::ArmPose;
use crate::entity::player::Arm;
use crate::player::attack::AttackStrength;
use miraculix::cast::Cast;

/// `InteractionHand`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hand {
    Main,
    Off,
}

impl Hand {
    /// `InteractionHand.values()`: the order right-click tries them in.
    pub const ALL: [Self; 2] = [Self::Main, Self::Off];

    /// `asArm`: which arm holds it.
    #[must_use]
    pub fn arm(self, main_arm: Arm) -> Arm {
        match self {
            Self::Main => main_arm,
            Self::Off => main_arm.opposite(),
        }
    }

    /// The id the packets send.
    #[must_use]
    pub fn id(self) -> i32 {
        match self {
            Self::Main => 0,
            Self::Off => 1,
        }
    }
}

/// `SwingAnimation`: how an item swings and for how many ticks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Swing {
    /// `WHACK` sweeps the arm, `STAB` thrusts it (spears), `NONE` keeps it still.
    pub animation: SwingAnimationType,
    pub duration: i32,
}

impl Swing {
    /// `SwingAnimation.DEFAULT`.
    pub const DEFAULT: Self = Self {
        animation: SwingAnimationType::Whack,
        duration: 6,
    };

    /// The arm sweeps (`WHACK`).
    #[must_use]
    pub fn whack(self) -> bool {
        self.animation == SwingAnimationType::Whack
    }

    /// `ItemStack.getAttackAnimation`/`getInteractAnimation`.
    #[must_use]
    pub fn of(stack: &ItemStack) -> Self {
        stack
            .get_data_component::<SwingAnimationImpl>()
            .map_or(Self::DEFAULT, |swing| Self {
                animation: swing.animation_type,
                duration: swing.duration,
            })
    }
}

/// `LivingEntity.SwingState`.
#[derive(Clone, Copy, Debug, Default)]
pub struct SwingState {
    current: Option<(Hand, Swing)>,
    ticks: i32,
    old_animation: f32,
    animation: f32,
}

impl SwingState {
    /// `startIfAble`: a new swing, unless one is in its first half.
    pub fn start_if_able(&mut self, hand: Hand, swing: Swing) -> bool {
        if let Some((_, current)) = self.current
            && self.ticks <= current.duration / 2
            && self.ticks > 0
        {
            return false;
        }
        if self.current != Some((hand, swing)) {
            self.old_animation = 0.0;
            self.animation = 0.0;
        }
        self.current = Some((hand, swing));
        self.ticks = 0;
        true
    }

    pub fn tick(&mut self) {
        self.old_animation = self.animation;
        let Some((_, swing)) = self.current else {
            self.animation = 0.0;
            return;
        };
        if swing.duration > 0 {
            self.animation =
                (self.ticks.nearest_as::<f32>() / swing.duration.nearest_as::<f32>()).min(1.0);
        }
        let ticks = self.ticks;
        self.ticks += 1;
        if ticks > swing.duration {
            self.current = None;
            self.animation = 0.0;
        }
    }

    /// `getAnimation`.
    #[must_use]
    pub fn animation(&self, partial: f32) -> f32 {
        let end = if self.animation >= self.old_animation {
            self.animation
        } else {
            self.animation + 1.0
        };
        self.old_animation + (end - self.old_animation) * partial
    }

    /// The hand swinging and how, if one is.
    #[must_use]
    pub fn current(&self) -> Option<(Hand, Swing)> {
        self.current
    }
}

/// `ItemUseAnimation`, the ones Melon draws.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UseAnimation {
    None,
    Eat,
    Drink,
    Block,
    Bow,
    Trident,
    /// `SPEAR`: a kinetic weapon held out.
    Spear,
}

impl UseAnimation {
    /// `AvatarRenderer.getArmPose` for an arm using an item that way.
    #[must_use]
    pub fn arm_pose(self) -> ArmPose {
        match self {
            Self::Block => ArmPose::Block,
            Self::Bow => ArmPose::BowAndArrow,
            Self::Trident => ArmPose::ThrowTrident,
            Self::Spear => ArmPose::Spear,
            Self::None | Self::Eat | Self::Drink => ArmPose::Item,
        }
    }
}

/// What holding use with an item does.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ItemUse {
    pub animation: UseAnimation,
    pub duration: i32,
    pub can_sprint: bool,
    pub speed: f32,
}

impl ItemUse {
    /// `Consumable.shouldEmitParticlesAndSounds`.
    pub(crate) fn consume_effect_due(&self, remaining: i32) -> bool {
        if !matches!(self.animation, UseAnimation::Eat | UseAnimation::Drink) {
            return false;
        }
        let used = self.duration - remaining;
        let wait = (self.duration.nearest_as::<f32>() * 0.21875).saturating_as::<i32>();
        used > wait && remaining % 4 == 0
    }

    /// How `stack` is used when held down, if it is.
    #[must_use]
    pub fn of(stack: &ItemStack) -> Option<Self> {
        let (animation, duration) =
            if let Some(consumable) = stack.get_data_component::<ConsumableImpl>() {
                let animation = match consumable.animation {
                    ConsumeAnimation::Eat => UseAnimation::Eat,
                    ConsumeAnimation::Drink => UseAnimation::Drink,
                    ConsumeAnimation::Block => UseAnimation::Block,
                    ConsumeAnimation::Bow => UseAnimation::Bow,
                    ConsumeAnimation::Spear => UseAnimation::Spear,
                    _ => UseAnimation::None,
                };
                (
                    animation,
                    (consumable.consume_seconds * 20.0).saturating_as::<i32>(),
                )
            } else if stack.get_data_component::<BlocksAttacksImpl>().is_some() {
                (UseAnimation::Block, 72_000)
            } else if stack.get_data_component::<KineticWeaponImpl>().is_some() {
                (UseAnimation::Spear, 72_000)
            } else {
                let (animation, duration) = match stack.item.registry_key {
                    "bow" => (UseAnimation::Bow, 72_000),
                    "trident" => (UseAnimation::Trident, 72_000),
                    "crossbow" => (UseAnimation::None, 72_000),
                    "spyglass" => (UseAnimation::None, 1_200),
                    "goat_horn" => (UseAnimation::None, 140),
                    "brush" => (UseAnimation::None, 200),
                    _ => return None,
                };
                (animation, duration)
            };
        let effects = stack
            .get_data_component::<UseEffectsImpl>()
            .copied()
            .unwrap_or_default();
        Some(Self {
            animation,
            duration,
            can_sprint: effects.can_sprint,
            speed: effects.speed_multiplier,
        })
    }

    /// `Consumable.canConsume`.
    #[must_use]
    pub fn can_start(stack: &ItemStack, food: i32) -> bool {
        match stack.get_data_component::<FoodImpl>() {
            Some(edible) => edible.can_always_eat || food < 20,
            None => true,
        }
    }
}

/// The item being used.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct UsingItem {
    pub hand: Hand,
    pub item_use: ItemUse,
    pub remaining: i32,
    /// Ticks since `remaining` ran out with the server still saying the item is in use.
    pub overrun: u8,
}

/// Ticks the server gets, past the time being up, to say the item is done.
pub const OVERRUN_TICKS: u8 = 3;

/// A sound event's name without its namespace.
pub(crate) fn sound_name(sound: &IdOr<SoundEvent>) -> String {
    let name = match sound {
        IdOr::Id(sound) => sound.to_name().to_owned(),
        IdOr::Value(event) => event.sound_name.clone(),
    };
    name.strip_prefix("minecraft:").unwrap_or(&name).to_owned()
}

/// `KineticWeapon.makeSound` (`hit` false) or `makeLocalHitSound` (`hit` true) of `stack`.
#[must_use]
pub fn kinetic_sound(stack: &ItemStack, hit: bool) -> Option<String> {
    let kinetic = stack.get_data_component::<KineticWeaponImpl>()?;
    let sound = if hit {
        kinetic.hit_sound.as_ref()
    } else {
        kinetic.sound.as_ref()
    };
    sound.map(sound_name)
}

/// `Consumable.emitParticlesAndSounds`' sound.
pub fn consume_sound(stack: &ItemStack, random: &mut JavaRandom) -> Option<(String, f32, f32)> {
    let consumable = stack.get_data_component::<ConsumableImpl>()?;
    // `Consumable.sound` is optional; none means a silent use.
    let name = sound_name(consumable.sound_event.as_ref()?);
    let (volume, pitch) = if consumable.animation == ConsumeAnimation::Drink {
        // `Mth.randomBetween(random, 0.9F, 1.0F)`.
        (0.5, random.next_float() * 0.1 + 0.9)
    } else {
        // `random.nextBoolean() ? 0.5F : 1.0F`, `random.triangle(1.0F, 0.2F)`.
        let volume = if random.next_boolean() { 0.5 } else { 1.0 };
        (
            volume,
            1.0 + 0.2 * (random.next_float() - random.next_float()),
        )
    };
    Some((name, volume, pitch))
}

/// `FoodProperties.onConsume`'s sounds of eating `stack` up: its
/// consumable sound at `random.triangle(1, 0.4)`, then the burp at 0.5
/// and `Mth.randomBetween(random, 0.9, 1)`. None for what isn't food.
pub fn food_sounds(stack: &ItemStack, random: &mut JavaRandom) -> Vec<(String, f32, f32)> {
    if stack.get_data_component::<FoodImpl>().is_none() {
        return Vec::new();
    }
    let mut sounds = Vec::with_capacity(2);
    if let Some(sound) = stack
        .get_data_component::<ConsumableImpl>()
        .and_then(|consumable| consumable.sound_event.as_ref())
    {
        let pitch = 1.0 + 0.4 * (random.next_float() - random.next_float());
        sounds.push((sound_name(sound), 1.0, pitch));
    }
    let pitch = random.next_float() * 0.1 + 0.9;
    sounds.push(("entity.player.burp".to_owned(), 0.5, pitch));
    sounds
}

/// `DataComponents.BREAK_SOUND` of `stack`: what it sounds like breaking.
#[must_use]
pub fn break_sound(stack: &ItemStack) -> Option<String> {
    let sound = stack.get_data_component::<BreakSoundImpl>()?;
    Some(sound_name(&sound.sound))
}

/// The same item, so a change to it (fewer, damaged) doesn't restart the use.
fn same_item(a: &ItemStack, b: &ItemStack) -> bool {
    a.is_empty() && b.is_empty() || a.item.registry_key == b.item.registry_key
}

/// Everything the hands do between ticks.
#[derive(Clone)]
pub struct Hands {
    pub swing: SwingState,
    /// `Player`'s attack strength and item swap tickers.
    pub strength: AttackStrength,
    /// `LocalPlayer.handsBusy`: paddling a boat, so no attack or use starts
    /// and both hands go down.
    pub busy: bool,
    pub using: Option<UsingItem>,
    /// Set by a tick that is due the bites' sounds (`Consumable.onUseTick`).
    pub consuming: Option<Hand>,
    /// The items each first-person hand shows.
    shown: [ItemStack; 2],
    /// `mainHandHeight`/`offHandHeight` now and a tick ago.
    height: [f32; 2],
    old_height: [f32; 2],
}

impl Default for Hands {
    fn default() -> Self {
        Self {
            swing: SwingState::default(),
            strength: AttackStrength::default(),
            busy: false,
            using: None,
            consuming: None,
            shown: [ItemStack::EMPTY.clone(), ItemStack::EMPTY.clone()],
            height: [0.0; 2],
            old_height: [0.0; 2],
        }
    }
}

impl Hands {
    /// One tick with `main` and `off` held; `delay` is
    /// `getCurrentItemAttackStrengthDelay`. The hands follow the swap
    /// ticker as it stood (`ItemInHandRenderer.tick` runs before
    /// `Player.tick`), then the tickers count on.
    pub fn tick(&mut self, main: &ItemStack, off: &ItemStack, delay: f32) {
        self.tick_shown(main, off, delay);
        self.strength.tick(main);
        if let Some(using) = &mut self.using {
            let held = match using.hand {
                Hand::Main => main,
                Hand::Off => off,
            };
            if held.is_empty() || ItemUse::of(held) != Some(using.item_use) {
                self.using = None;
            } else if using.remaining > 0 {
                if using.item_use.consume_effect_due(using.remaining) {
                    self.consuming = Some(using.hand);
                }
                using.remaining -= 1;
            } else {
                using.overrun = using.overrun.saturating_add(1);
            }
        }

        self.swing.tick();
    }

    /// `ItemInHandRenderer.tick`: each hand lowers for a new item and rises
    /// with `getItemSwapScale(1)`.
    fn tick_shown(&mut self, main: &ItemStack, off: &ItemStack, delay: f32) {
        let swap = self.strength.swap_scale(delay, 1.0);
        for (index, next) in [main, off].into_iter().enumerate() {
            self.old_height[index] = self.height[index];
            if same_item(&self.shown[index], next) {
                self.shown[index] = next.clone();
            }
            let target = if !same_item(&self.shown[index], next) {
                0.0
            } else if index == 0 {
                swap * swap * swap
            } else {
                1.0
            };
            if self.busy {
                self.height[index] = (self.height[index] - 0.4).clamp(0.0, 1.0);
            } else {
                self.height[index] += (target - self.height[index]).clamp(-0.4, 0.4);
            }
            if self.height[index] < 0.1 {
                self.shown[index] = next.clone();
            }
        }
    }

    /// `itemUsed`.
    pub fn item_used(&mut self, hand: Hand) {
        self.height[hand_index(hand)] = 0.0;
    }

    /// `swing`.
    pub fn swing(&mut self, hand: Hand, stack: &ItemStack) -> bool {
        self.swing.start_if_able(hand, Swing::of(stack))
    }

    /// The item `hand` shows in first person.
    #[must_use]
    pub fn shown(&self, hand: Hand) -> &ItemStack {
        &self.shown[hand_index(hand)]
    }

    /// `1 - height`, between the last tick and this one.
    #[must_use]
    pub fn lowered(&self, hand: Hand, partial: f32) -> f32 {
        let i = hand_index(hand);
        1.0 - (self.old_height[i] + (self.height[i] - self.old_height[i]) * partial)
    }

    /// Whether `hand` is using its item right now, and how.
    #[must_use]
    pub fn using_in(&self, hand: Hand) -> Option<&UsingItem> {
        self.using.as_ref().filter(|using| using.hand == hand)
    }
}

fn hand_index(hand: Hand) -> usize {
    match hand {
        Hand::Main => 0,
        Hand::Off => 1,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pumpkin_data::item::Item;

    /// `getCurrentItemAttackStrengthDelay` at the default attack speed, and a diamond sword's.
    const FIST: f32 = 5.0;
    const SWORD: f32 = 12.5;

    fn stack(item: &'static Item) -> ItemStack {
        ItemStack::new(1, item)
    }

    #[test]
    fn a_swing_runs_six_ticks_and_restarts_only_in_its_second_half() {
        let mut swing = SwingState::default();
        assert!(swing.start_if_able(Hand::Main, Swing::DEFAULT));
        swing.tick();
        swing.tick();
        assert!(!swing.start_if_able(Hand::Main, Swing::DEFAULT));
        for _ in 0..2 {
            swing.tick();
        }
        assert!((swing.animation(1.0) - 3.0 / 6.0).abs() < 1e-6);
        assert!(swing.start_if_able(Hand::Main, Swing::DEFAULT));
        for _ in 0..8 {
            swing.tick();
        }
        assert!(swing.current().is_none());
        swing.tick();
        assert_eq!(swing.animation(1.0), 0.0);
    }

    #[test]
    fn a_new_item_lowers_the_hand_then_raises_it() {
        let mut hands = Hands::default();
        let empty = ItemStack::EMPTY.clone();
        for _ in 0..20 {
            hands.tick(&empty, &empty, FIST);
        }
        assert_eq!(hands.lowered(Hand::Main, 1.0), 0.0);
        let pickaxe = stack(&Item::DIAMOND_PICKAXE);
        hands.tick(&pickaxe, &empty, FIST);
        assert!(hands.shown(Hand::Main).is_empty());
        assert!(hands.lowered(Hand::Main, 1.0) > 0.3);
        for _ in 0..3 {
            hands.tick(&pickaxe, &empty, FIST);
        }
        assert_eq!(hands.shown(Hand::Main).item.registry_key, "diamond_pickaxe");
        for _ in 0..30 {
            hands.tick(&pickaxe, &empty, FIST);
        }
        assert!(hands.lowered(Hand::Main, 1.0) < 1e-4);
    }

    #[test]
    fn the_same_item_or_an_empty_hand_again_has_no_cooldown() {
        let mut hands = Hands::default();
        let empty = ItemStack::EMPTY.clone();
        let many = ItemStack::new(64, &Item::DIRT);
        let few = ItemStack::new(3, &Item::DIRT);
        for _ in 0..20 {
            hands.tick(&many, &empty, FIST);
        }
        assert_eq!(hands.strength.scale(FIST, 0.0), 1.0);
        hands.tick(&few, &empty, FIST);
        assert_eq!(hands.lowered(Hand::Main, 1.0), 0.0);
        assert_eq!(hands.strength.scale(FIST, 0.0), 1.0);
        let mut hands = Hands::default();
        for _ in 0..20 {
            hands.tick(&empty, &empty, FIST);
        }
        hands.tick(&ItemStack::EMPTY.clone(), &empty, FIST);
        assert_eq!(hands.lowered(Hand::Main, 1.0), 0.0);
        assert_eq!(hands.strength.scale(FIST, 0.0), 1.0);
        let sword = ItemStack::new(1, &Item::DIAMOND_SWORD);
        hands.tick(&sword, &empty, FIST);
        assert!(hands.strength.scale(SWORD, 0.0) < 0.2);
    }

    #[test]
    fn using_up_a_block_does_not_lower_the_hand_but_placing_does() {
        let mut hands = Hands::default();
        let off = ItemStack::EMPTY.clone();
        let mut dirt = ItemStack::new(5, &Item::DIRT);
        for _ in 0..20 {
            hands.tick(&dirt, &off, FIST);
        }
        dirt.item_count = 4;
        hands.tick(&dirt, &off, FIST);
        assert_eq!(hands.lowered(Hand::Main, 1.0), 0.0);
        hands.item_used(Hand::Main);
        assert_eq!(hands.lowered(Hand::Main, 1.0), 1.0);
    }

    #[test]
    fn a_shield_blocks_and_food_is_eaten() {
        let shield = ItemUse::of(&stack(&Item::SHIELD)).unwrap();
        assert_eq!(shield.animation, UseAnimation::Block);
        let bread = ItemUse::of(&stack(&Item::BREAD)).unwrap();
        assert_eq!(bread.animation, UseAnimation::Eat);
        assert_eq!(bread.duration, 32);
        assert!(!ItemUse::can_start(&stack(&Item::BREAD), 20));
        assert!(ItemUse::can_start(&stack(&Item::BREAD), 19));
        assert!(ItemUse::of(&stack(&Item::DIAMOND_PICKAXE)).is_none());
    }

    #[test]
    fn a_spear_is_held_out_like_a_shield_but_lets_its_holder_sprint() {
        let spear = stack(&Item::IRON_SPEAR);
        let held = ItemUse::of(&spear).unwrap();
        assert_eq!(
            (held.animation, held.duration),
            (UseAnimation::Spear, 72_000)
        );
        assert!(held.can_sprint);
        assert!((held.speed - 1.0).abs() < f32::EPSILON);
        assert_eq!(
            kinetic_sound(&spear, false).as_deref(),
            Some("item.spear.use")
        );
    }
}
