//! Vanilla's `client/tutorial`: the hints for a new player, one step at a
//! time, shown as [`TutorialToast`]s.
//!
//! Deviation: `hasPunchedTreesPreviously` and `hasCraftedPlanksPreviously` read
//! the player's stats, which Melon doesn't keep; they count as never.

use pumpkin_data::item_stack::ItemStack;
use pumpkin_data::tag::{self, Tag, Taggable};

use melon_assets::i18n::Lang;
use melon_protocol::component::{Component, Style};
use melon_settings::input::{Action, KeyBinds};
use melon_settings::options::TutorialStep;
use melon_world::item_model::{KeyedStack, StackKey};
use miraculix::cast::Cast;

use crate::text::StyledText;
use crate::toast::{ToastId, ToastManager, TutorialIcon, TutorialToast};

/// `MovementTutorialStepInstance.MINIMUM_TIME_MOVED` and `MINIMUM_TIME_LOOKED`.
const MINIMUM_TIME: i32 = 40;
/// `MovementTutorialStepInstance.MOVE_HINT_DELAY`.
const MOVE_HINT_DELAY: i32 = 100;
/// `MovementTutorialStepInstance.LOOK_HINT_DELAY`.
const LOOK_HINT_DELAY: i32 = 20;
/// `FindTreeTutorialStepInstance.HINT_DELAY`.
const FIND_TREE_DELAY: i32 = 6000;
/// `PunchTreeTutorialStepInstance.HINT_DELAY` and `OpenInventoryTutorialStep.HINT_DELAY`.
const PUNCH_TREE_DELAY: i32 = 600;
/// `CraftPlanksTutorialStep.HINT_DELAY`.
const CRAFT_PLANKS_DELAY: i32 = 1200;

/// What the steps read of the world and the client.
pub struct TutorialWorld<'a> {
    /// `Options.tutorialStep` as saved.
    pub saved_step: TutorialStep,
    /// `Tutorial.isSurvival`.
    pub survival: bool,
    pub lang: &'a Lang,
    pub binds: &'a KeyBinds,
    /// The player's slots, for `Inventory.contains`.
    pub inventory: &'a [KeyedStack],
}

/// `Tutorial.key`: the bound key's name, bold.
fn key(lang: &Lang, binds: &KeyBinds, action: Action) -> Component {
    let label = binds.get(action).label(lang).into_owned();
    Component::text(label).with_style(Style {
        bold: Some(true),
        ..Style::default()
    })
}

/// `Gui.addSocialInteractionsToast`: the Other Players hint of the first
/// multiplayer world, for 8 seconds times `display_time`
/// (`getNotificationDisplayTimeMultiplier`).
#[must_use]
pub fn other_players_toast(lang: &Lang, binds: &KeyBinds, display_time: f64) -> TutorialToast {
    let text =
        |key: &str, args| StyledText::from_component(&Component::translatable(key, args), lang);
    let title = text("tutorial.other_players.title", Vec::new());
    let message = text(
        "tutorial.other_players.description",
        vec![key(lang, binds, Action::OtherPlayers)],
    );
    let time = (8000.0 * display_time).saturating_as::<u32>();
    TutorialToast::new(TutorialIcon::SocialInteractions, title, Some(message), true).timed(time)
}

/// `Gui.handleKeybinds`: the Other Players hint goes once the screen opens.
pub fn hide_other_players_toast(toasts: &mut ToastManager) {
    let hint =
        toasts.find_mut(|toast: &TutorialToast| toast.icon() == TutorialIcon::SocialInteractions);
    if let Some(hint) = hint {
        hint.hide();
    }
}

impl TutorialWorld<'_> {
    fn key(&self, action: Action) -> Component {
        key(self.lang, self.binds, action)
    }

    fn text(&self, key: &str, args: Vec<Component>) -> StyledText {
        StyledText::from_component(&Component::translatable(key, args), self.lang)
    }

    fn holds(&self, tag: &'static Tag) -> bool {
        self.inventory
            .iter()
            .any(|slot| has_item_tag(slot.stack(), tag))
    }

    fn toast(
        &self,
        icon: TutorialIcon,
        (title, message): (&str, StyledText),
        progressable: bool,
    ) -> TutorialToast {
        TutorialToast::new(
            icon,
            self.text(title, Vec::new()),
            Some(message),
            progressable,
        )
    }
}

fn has_item_tag(stack: &ItemStack, tag: &'static Tag) -> bool {
    !stack.is_empty() && stack.item.has_tag(tag)
}

/// `MovementTutorialStepInstance`.
#[derive(Default)]
struct Movement {
    move_toast: Option<ToastId>,
    look_toast: Option<ToastId>,
    time_waiting: i32,
    time_moved: i32,
    time_looked: i32,
    moved: bool,
    turned: bool,
    move_completed: Option<i32>,
    look_completed: Option<i32>,
}

/// A step with one hint after a delay (`FindTree`, `PunchTree`, `OpenInventory`, `CraftPlanks`).
#[derive(Default)]
struct Hint {
    toast: Option<ToastId>,
    time_waiting: i32,
    /// `PunchTreeTutorialStepInstance.resetCount`.
    reset_count: i32,
}

/// `TutorialStepInstance`.
enum Instance {
    Movement(Movement),
    FindTree(Hint),
    PunchTree(Hint),
    OpenInventory(Hint),
    CraftPlanks(Hint),
    /// `CompletedTutorialStepInstance`.
    Completed,
}

fn hide(toasts: &mut ToastManager, toast: &mut Option<ToastId>) {
    if let Some(id) = toast.take()
        && let Some(toast) = toasts.get_mut::<TutorialToast>(id)
    {
        toast.hide();
    }
}

fn progress(toasts: &mut ToastManager, toast: Option<ToastId>, value: f32) {
    if let Some(toast) = toast.and_then(|id| toasts.get_mut::<TutorialToast>(id)) {
        toast.update_progress(value);
    }
}

impl Instance {
    /// `TutorialSteps.create`.
    fn new(step: TutorialStep) -> Self {
        match step {
            TutorialStep::Movement => Self::Movement(Movement::default()),
            TutorialStep::FindTree => Self::FindTree(Hint::default()),
            TutorialStep::PunchTree => Self::PunchTree(Hint::default()),
            TutorialStep::OpenInventory => Self::OpenInventory(Hint::default()),
            TutorialStep::CraftPlanks => Self::CraftPlanks(Hint::default()),
            TutorialStep::None => Self::Completed,
        }
    }

    /// `clear`: the hint showing goes.
    fn clear(&mut self, toasts: &mut ToastManager) {
        match self {
            Self::Movement(m) => {
                hide(toasts, &mut m.move_toast);
                hide(toasts, &mut m.look_toast);
            }
            Self::FindTree(h)
            | Self::PunchTree(h)
            | Self::OpenInventory(h)
            | Self::CraftPlanks(h) => {
                hide(toasts, &mut h.toast);
            }
            Self::Completed => {}
        }
    }

    /// `tick`; the step to go to, if any.
    fn tick(&mut self, world: &TutorialWorld, toasts: &mut ToastManager) -> Option<TutorialStep> {
        match self {
            Self::Movement(m) => m.tick(world, toasts),
            Self::FindTree(h) => {
                h.time_waiting += 1;
                if !world.survival {
                    return Some(TutorialStep::None);
                }
                // `hasCollectedTreeItems`.
                if h.time_waiting == 1
                    && world.holds(&tag::Item::MINECRAFT_COMPLETES_FIND_TREE_TUTORIAL)
                {
                    return Some(TutorialStep::CraftPlanks);
                }
                if h.time_waiting >= FIND_TREE_DELAY && h.toast.is_none() {
                    let message = world.text("tutorial.find_tree.description", Vec::new());
                    let toast = world.toast(
                        TutorialIcon::Tree,
                        ("tutorial.find_tree.title", message),
                        false,
                    );
                    h.toast = Some(toasts.add(toast));
                }
                None
            }
            Self::PunchTree(h) => {
                h.time_waiting += 1;
                if !world.survival {
                    return Some(TutorialStep::None);
                }
                if h.time_waiting == 1 && world.holds(&tag::Item::MINECRAFT_LOGS) {
                    return Some(TutorialStep::CraftPlanks);
                }
                if (h.time_waiting >= PUNCH_TREE_DELAY || h.reset_count > 3) && h.toast.is_none() {
                    let attack = world.key(Action::Attack);
                    let message = world.text("tutorial.punch_tree.description", vec![attack]);
                    let toast = world.toast(
                        TutorialIcon::Tree,
                        ("tutorial.punch_tree.title", message),
                        true,
                    );
                    h.toast = Some(toasts.add(toast));
                }
                None
            }
            Self::OpenInventory(h) => {
                h.time_waiting += 1;
                if !world.survival {
                    return Some(TutorialStep::None);
                }
                if h.time_waiting >= PUNCH_TREE_DELAY && h.toast.is_none() {
                    let inventory = world.key(Action::Inventory);
                    let message =
                        world.text("tutorial.open_inventory.description", vec![inventory]);
                    let title = "tutorial.open_inventory.title";
                    let toast = world.toast(TutorialIcon::RecipeBook, (title, message), false);
                    h.toast = Some(toasts.add(toast));
                }
                None
            }
            Self::CraftPlanks(h) => {
                h.time_waiting += 1;
                if !world.survival {
                    return Some(TutorialStep::None);
                }
                if h.time_waiting == 1 && world.holds(&tag::Item::MINECRAFT_PLANKS) {
                    return Some(TutorialStep::None);
                }
                if h.time_waiting >= CRAFT_PLANKS_DELAY && h.toast.is_none() {
                    let message = world.text("tutorial.craft_planks.description", Vec::new());
                    let title = "tutorial.craft_planks.title";
                    let toast = world.toast(TutorialIcon::WoodenPlanks, (title, message), false);
                    h.toast = Some(toasts.add(toast));
                }
                None
            }
            Self::Completed => None,
        }
    }
}

impl Movement {
    fn tick(&mut self, world: &TutorialWorld, toasts: &mut ToastManager) -> Option<TutorialStep> {
        self.time_waiting += 1;
        if std::mem::take(&mut self.moved) {
            self.time_moved += 1;
        }
        if std::mem::take(&mut self.turned) {
            self.time_looked += 1;
        }
        if self.move_completed.is_none() && self.time_moved > MINIMUM_TIME {
            hide(toasts, &mut self.move_toast);
            self.move_completed = Some(self.time_waiting);
        }
        if self.look_completed.is_none() && self.time_looked > MINIMUM_TIME {
            hide(toasts, &mut self.look_toast);
            self.look_completed = Some(self.time_waiting);
        }
        if self.move_completed.is_some() && self.look_completed.is_some() {
            return Some(if world.survival {
                TutorialStep::FindTree
            } else {
                TutorialStep::None
            });
        }
        let minimum = MINIMUM_TIME.nearest_as::<f32>();
        progress(
            toasts,
            self.move_toast,
            self.time_moved.nearest_as::<f32>() / minimum,
        );
        progress(
            toasts,
            self.look_toast,
            self.time_looked.nearest_as::<f32>() / minimum,
        );
        if self.time_waiting < MOVE_HINT_DELAY {
            return None;
        }
        match self.move_completed {
            None if self.move_toast.is_none() => {
                let keys = [Action::Forward, Action::Left, Action::Back, Action::Right];
                let title = world.text("tutorial.move.title", keys.map(|k| world.key(k)).into());
                let message =
                    world.text("tutorial.move.description", vec![world.key(Action::Jump)]);
                let toast =
                    TutorialToast::new(TutorialIcon::MovementKeys, title, Some(message), true);
                self.move_toast = Some(toasts.add(toast));
            }
            Some(at)
                if self.time_waiting - at >= LOOK_HINT_DELAY
                    && self.look_completed.is_none()
                    && self.look_toast.is_none() =>
            {
                let message = world.text("tutorial.look.description", Vec::new());
                let toast =
                    world.toast(TutorialIcon::Mouse, ("tutorial.look.title", message), true);
                self.look_toast = Some(toasts.add(toast));
            }
            _ => {}
        }
        None
    }
}

/// `Tutorial`: the step running, started from `Options.tutorialStep`.
#[derive(Default)]
pub struct Tutorial {
    instance: Option<Instance>,
    /// The step as last set; `None` until started from the saved one.
    step: Option<TutorialStep>,
    /// A step set since the options were last saved.
    unsaved: Option<TutorialStep>,
}

impl Tutorial {
    /// `Tutorial.tick`, every client tick in a world: starts, then ticks the step.
    pub fn tick(&mut self, world: &TutorialWorld, toasts: &mut ToastManager) {
        let Some(instance) = &mut self.instance else {
            let step = *self.step.get_or_insert(world.saved_step);
            self.instance = Some(Instance::new(step));
            return;
        };
        if let Some(next) = instance.tick(world, toasts) {
            self.set_step(next, toasts);
        }
    }

    /// `setStep`; the options save it ([`Self::take_unsaved`]).
    fn set_step(&mut self, step: TutorialStep, toasts: &mut ToastManager) {
        self.step = Some(step);
        self.unsaved = Some(step);
        if let Some(instance) = &mut self.instance {
            instance.clear(toasts);
            *instance = Instance::new(step);
        }
    }

    /// The step to write to `options.txt`, once.
    pub fn take_unsaved(&mut self) -> Option<TutorialStep> {
        self.unsaved.take()
    }

    /// `stop`: the hints go (leaving the world).
    pub fn stop(&mut self, toasts: &mut ToastManager) {
        if let Some(mut instance) = self.instance.take() {
            instance.clear(toasts);
        }
    }

    /// `onInput`: whether a movement key or jump is held this tick.
    pub fn on_input(&mut self, moving: bool) {
        if let Some(Instance::Movement(m)) = &mut self.instance
            && moving
        {
            m.moved = true;
        }
    }

    /// `onMouse`: the turn, before `Player.turn`'s `0.15`.
    pub fn on_mouse(&mut self, xd: f64, yd: f64) {
        if let Some(Instance::Movement(m)) = &mut self.instance
            && (xd.abs() > 0.01 || yd.abs() > 0.01)
        {
            m.turned = true;
        }
    }

    /// `onLookAt` for a block hit: `completes` is `#completes_find_tree_tutorial`.
    pub fn on_look_at_block(&mut self, completes: bool, toasts: &mut ToastManager) {
        if completes && matches!(self.instance, Some(Instance::FindTree(_))) {
            self.set_step(TutorialStep::PunchTree, toasts);
        }
    }

    /// `onDestroyBlock`: `log` is `#logs`, `percent` the progress (`-1` aborted).
    pub fn on_destroy_block(&mut self, log: bool, percent: f32, toasts: &mut ToastManager) {
        let Some(Instance::PunchTree(h)) = &mut self.instance else {
            return;
        };
        if log && percent > 0.0 {
            progress(toasts, h.toast, percent);
            if percent >= 1.0 {
                self.set_step(TutorialStep::OpenInventory, toasts);
            }
        } else if h.toast.is_some() {
            progress(toasts, h.toast, 0.0);
        } else if log {
            h.reset_count += 1;
        }
    }

    /// `onOpenInventory`.
    pub fn on_open_inventory(&mut self, toasts: &mut ToastManager) {
        if matches!(self.instance, Some(Instance::OpenInventory(_))) {
            self.set_step(TutorialStep::CraftPlanks, toasts);
        }
    }

    /// `onGetItem`: a stack the server put into a slot.
    pub fn on_get_item(&mut self, stack: &ItemStack, toasts: &mut ToastManager) {
        let next = match self.instance {
            Some(Instance::FindTree(_))
                if has_item_tag(stack, &tag::Item::MINECRAFT_COMPLETES_FIND_TREE_TUTORIAL) =>
            {
                TutorialStep::CraftPlanks
            }
            Some(Instance::PunchTree(_)) if has_item_tag(stack, &tag::Item::MINECRAFT_LOGS) => {
                TutorialStep::CraftPlanks
            }
            Some(Instance::CraftPlanks(_)) if has_item_tag(stack, &tag::Item::MINECRAFT_PLANKS) => {
                TutorialStep::None
            }
            _ => return,
        };
        self.set_step(next, toasts);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use melon_settings::options::ToastSetting;
    use pumpkin_data::item::Item;

    struct Fixture {
        lang: Lang,
        binds: KeyBinds,
        inventory: Vec<KeyedStack>,
        toasts: ToastManager,
    }

    impl Fixture {
        fn new() -> Self {
            let mut toasts = ToastManager::new();
            toasts.set_setting(ToastSetting::All);
            Self {
                lang: Lang::empty(),
                binds: KeyBinds::default(),
                inventory: Vec::new(),
                toasts,
            }
        }

        fn tick(&mut self, tutorial: &mut Tutorial, saved: TutorialStep, survival: bool) {
            let world = TutorialWorld {
                saved_step: saved,
                survival,
                lang: &self.lang,
                binds: &self.binds,
                inventory: &self.inventory,
            };
            tutorial.tick(&world, &mut self.toasts);
        }
    }

    fn step(tutorial: &Tutorial) -> Option<TutorialStep> {
        tutorial.step
    }

    #[test]
    fn moving_and_looking_lead_to_find_tree_in_survival() {
        let mut f = Fixture::new();
        let mut tutorial = Tutorial::default();
        f.tick(&mut tutorial, TutorialStep::Movement, true);
        assert_eq!(step(&tutorial), Some(TutorialStep::Movement));
        for _ in 0..=MINIMUM_TIME {
            tutorial.on_input(true);
            tutorial.on_mouse(1.0, 0.0);
            f.tick(&mut tutorial, TutorialStep::Movement, true);
        }
        assert_eq!(step(&tutorial), Some(TutorialStep::FindTree));
        assert_eq!(tutorial.take_unsaved(), Some(TutorialStep::FindTree));
        assert_eq!(tutorial.take_unsaved(), None);
    }

    #[test]
    fn movement_hints_after_five_seconds_and_creative_ends_the_tutorial() {
        let mut f = Fixture::new();
        let mut tutorial = Tutorial::default();
        for _ in 0..=MOVE_HINT_DELAY {
            f.tick(&mut tutorial, TutorialStep::Movement, false);
        }
        let Some(Instance::Movement(m)) = &tutorial.instance else {
            panic!("still moving");
        };
        let hint = m.move_toast.expect("the move hint shows");
        assert!(f.toasts.get_mut::<TutorialToast>(hint).is_some());
        for _ in 0..=MINIMUM_TIME {
            tutorial.on_input(true);
            tutorial.on_mouse(0.0, 0.5);
            f.tick(&mut tutorial, TutorialStep::Movement, false);
        }
        assert_eq!(step(&tutorial), Some(TutorialStep::None));
    }

    #[test]
    fn tree_steps_follow_looking_breaking_and_the_inventory() {
        let mut f = Fixture::new();
        let mut tutorial = Tutorial::default();
        f.tick(&mut tutorial, TutorialStep::FindTree, true);
        tutorial.on_look_at_block(false, &mut f.toasts);
        assert_eq!(step(&tutorial), Some(TutorialStep::FindTree));
        tutorial.on_look_at_block(true, &mut f.toasts);
        assert_eq!(step(&tutorial), Some(TutorialStep::PunchTree));
        // Three aborted logs, then a fourth: the hint shows early.
        for _ in 0..4 {
            tutorial.on_destroy_block(true, 0.0, &mut f.toasts);
        }
        f.tick(&mut tutorial, TutorialStep::FindTree, true);
        f.tick(&mut tutorial, TutorialStep::FindTree, true);
        let Some(Instance::PunchTree(h)) = &tutorial.instance else {
            panic!("punching");
        };
        assert!(h.toast.is_some());
        tutorial.on_destroy_block(true, 1.0, &mut f.toasts);
        assert_eq!(step(&tutorial), Some(TutorialStep::OpenInventory));
        tutorial.on_open_inventory(&mut f.toasts);
        assert_eq!(step(&tutorial), Some(TutorialStep::CraftPlanks));
        tutorial.on_get_item(&ItemStack::new(1, &Item::OAK_PLANKS), &mut f.toasts);
        assert_eq!(step(&tutorial), Some(TutorialStep::None));
    }

    #[test]
    fn logs_in_the_inventory_skip_to_planks() {
        let mut f = Fixture::new();
        f.inventory
            .push(KeyedStack::from(ItemStack::new(3, &Item::BIRCH_LOG)));
        let mut tutorial = Tutorial::default();
        f.tick(&mut tutorial, TutorialStep::PunchTree, true);
        f.tick(&mut tutorial, TutorialStep::PunchTree, true);
        assert_eq!(step(&tutorial), Some(TutorialStep::CraftPlanks));
        let mut tutorial = Tutorial::default();
        f.tick(&mut tutorial, TutorialStep::FindTree, true);
        tutorial.on_get_item(&ItemStack::new(1, &Item::OAK_LOG), &mut f.toasts);
        assert_eq!(step(&tutorial), Some(TutorialStep::CraftPlanks));
    }
}
