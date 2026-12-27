//! A controller in the menus: the widgets a screen draws say where they are
//! ([`crate::widgets::Ui::target`]), and the d-pad or stick goes to the nearest one
//! that way ([`step`], as the arrows do in an inventory). The pointer goes along, so
//! hovering, tooltips and clicks work on the target exactly as under the mouse.
//!
//! - A list scrolls when the next row that way is cut off or not drawn, and is left
//!   once it scrolls no further;
//! - a slider is gone past like a button; the confirm button takes hold of it, and
//!   left and right then move its handle until confirm or back lets go.

use super::{Direction, step};
use crate::widgets::Rect;

/// How often one arrow scrolls a list on to reach a whole row.
const MAX_SCROLLS: u8 = 8;

/// A slider's handle, for left and right to drag.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Slide {
    /// The middle of the handle.
    pub handle: f32,
    /// How far the handle goes for one step of the value, a pixel at least.
    pub step: f32,
    /// Whether the value can go down, and up.
    pub less: bool,
    pub more: bool,
}

/// Something the pointer can go to, as drawn this frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Target {
    /// What is seen of it.
    pub rect: Rect,
    /// All of it, the part a list cuts off included.
    pub full: Rect,
    /// The clip it was drawn in (a list's viewport).
    pub area: Option<Rect>,
    pub slide: Option<Slide>,
    /// Whether it shows the pointer on it itself (a button's highlight); one that
    /// doesn't gets an outline while the controller leads.
    pub shows_hover: bool,
    /// A tab of a tab bar, and whether it is the one selected: the bumpers go
    /// through them.
    pub tab: Option<bool>,
    /// A text field: the confirm button on it brings up the controller's keyboard.
    pub text: bool,
}

impl Target {
    /// Where the pointer rests on it: a slider's handle, else the middle of what is
    /// seen.
    #[must_use]
    pub fn at(&self) -> (f32, f32) {
        let y = self.rect.y + self.rect.h / 2.0;
        match self.slide {
            Some(slide) => (
                slide
                    .handle
                    .clamp(self.rect.x, (self.rect.right() - 1.0).max(self.rect.x)),
                y,
            ),
            None => (self.rect.x + self.rect.w / 2.0, y),
        }
    }

    /// Whether nothing of it is cut off.
    fn whole(&self) -> bool {
        self.rect == self.full
    }
}

/// What an arrow, or a frame after one, asks for.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum MenuStep {
    /// The pointer goes to `at`.
    Move { at: (f32, f32) },
    /// The wheel at the pointer, by `lines` (positive is up).
    Scroll { lines: f32 },
    /// A drag of the left button from `from` to `to`.
    Slide { from: (f32, f32), to: (f32, f32) },
    /// Nothing that way.
    None,
}

/// An arrow that scrolled a list and goes on once the list is drawn again.
#[derive(Clone, Debug, PartialEq)]
struct Retry {
    dir: Direction,
    /// The targets before the scroll: drawn the same again, the list is at its end.
    before: Vec<Target>,
    /// The target the arrow came from.
    focus: Target,
    scrolls: u8,
}

/// The top screen's targets and the arrow under way.
#[derive(Debug, Default)]
pub struct MenuNav {
    targets: Vec<Target>,
    retry: Option<Retry>,
    /// The slider under the pointer is held: left and right drag its handle.
    holding: bool,
}

impl MenuNav {
    /// The list to draw the next frame's targets into, emptied.
    pub fn begin(&mut self) -> &mut Vec<Target> {
        self.targets.clear();
        &mut self.targets
    }

    /// After the draw: a target with others inside (a row with buttons) gives way to
    /// them.
    pub fn finish(&mut self) {
        let mut index = 0;
        while index < self.targets.len() {
            let outer = self.targets[index].rect;
            let holds_another = self.targets.iter().enumerate().any(|(other, target)| {
                other != index && target.rect != outer && contains(outer, target.rect)
            });
            if holds_another {
                self.targets.remove(index);
            } else {
                index += 1;
            }
        }
    }

    /// No screen, or another: nothing to go to until one is drawn.
    pub fn clear(&mut self) {
        self.targets.clear();
        self.retry = None;
        self.holding = false;
    }

    /// Whether the slider under `pointer` is held, for left and right to drag.
    #[must_use]
    pub fn holds(&self, pointer: (f32, f32)) -> bool {
        self.holding
            && self
                .focused(pointer)
                .is_some_and(|target| target.slide.is_some())
    }

    /// The confirm button on a slider under `pointer` takes hold of it, or lets go
    /// again; `false` when there is no slider there.
    pub fn hold(&mut self, pointer: (f32, f32)) -> bool {
        let on_slider = self
            .focused(pointer)
            .is_some_and(|target| target.slide.is_some());
        self.holding = on_slider && !self.holding;
        on_slider
    }

    /// Lets go of a held slider; whether one was held.
    pub fn release(&mut self) -> bool {
        std::mem::take(&mut self.holding)
    }

    #[must_use]
    pub fn targets(&self) -> &[Target] {
        &self.targets
    }

    /// The target under `pointer`, the one drawn last on top.
    #[must_use]
    pub fn focused(&self, pointer: (f32, f32)) -> Option<&Target> {
        self.focused_index(pointer)
            .map(|index| &self.targets[index])
    }

    fn focused_index(&self, (x, y): (f32, f32)) -> Option<usize> {
        self.targets
            .iter()
            .rposition(|target| target.rect.contains(x, y))
    }

    /// A bumper: where to click for the tab after the selected one (`next`) or
    /// before it, around at the ends. `None` without tabs.
    #[must_use]
    pub fn tab(&self, next: bool) -> Option<(f32, f32)> {
        let tabs = || self.targets.iter().filter(|target| target.tab.is_some());
        let count = tabs().count();
        let selected = tabs().position(|target| target.tab == Some(true))?;
        let index = if next {
            (selected + 1) % count
        } else {
            (selected + count - 1) % count
        };
        (index != selected)
            .then(|| tabs().nth(index).map(Target::at))
            .flatten()
    }

    /// Whether the screen has tabs to go through.
    #[must_use]
    pub fn has_tabs(&self) -> bool {
        self.tab(true).is_some()
    }

    /// Where the pointer starts on a screen just opened: its top left target, tabs
    /// (the bumpers') aside.
    #[must_use]
    pub fn first(&self) -> Option<(f32, f32)> {
        self.targets
            .iter()
            .filter(|target| target.whole() && target.tab.is_none())
            .min_by(|a, b| {
                (a.rect.y, a.rect.x)
                    .partial_cmp(&(b.rect.y, b.rect.x))
                    .unwrap_or(std::cmp::Ordering::Equal)
            })
            .map(Target::at)
    }

    /// The target nearest to `pointer`, whole ones first.
    fn nearest(&self, (x, y): (f32, f32)) -> Option<&Target> {
        let distance = |target: &&Target| {
            let (tx, ty) = target.at();
            (tx - x).powi(2) + (ty - y).powi(2)
        };
        let by_distance = |a: &&Target, b: &&Target| distance(a).total_cmp(&distance(b));
        self.targets
            .iter()
            .filter(|target| target.whole())
            .min_by(by_distance)
            .or_else(|| self.targets.iter().min_by(by_distance))
    }

    /// An arrow with the pointer at `pointer`. Off every target, the nearest one.
    pub fn arrow(&mut self, pointer: (f32, f32), dir: Direction) -> MenuStep {
        self.retry = None;
        let Some(index) = self.focused_index(pointer) else {
            return self
                .nearest(pointer)
                .map_or(MenuStep::None, |target| MenuStep::Move { at: target.at() });
        };
        let current = self.targets[index];
        let held = std::mem::take(&mut self.holding);
        if let Some(slide) = current.slide.filter(|_| held) {
            let by = match dir {
                Direction::Left => slide.less.then_some(-slide.step),
                Direction::Right => slide.more.then_some(slide.step),
                // Up and down let go and move on.
                Direction::Up | Direction::Down => None,
            };
            if matches!(dir, Direction::Left | Direction::Right) {
                self.holding = true;
                let (_, y) = current.at();
                return by.map_or(MenuStep::None, |by| MenuStep::Slide {
                    from: (slide.handle, y),
                    to: (slide.handle + by, y),
                });
            }
        }
        let vertical = matches!(dir, Direction::Up | Direction::Down);
        if vertical && current.area.is_some() {
            return match self.in_area(current, dir) {
                Some(at) => MenuStep::Move { at },
                None => self.scroll(current, dir, 0),
            };
        }
        self.across(index, dir)
    }

    /// Once a frame while the controller leads, the pointer at `pointer`: an arrow
    /// that scrolled goes on, and the pointer stays on a target as the screen
    /// changes under it.
    pub fn settle(&mut self, pointer: (f32, f32)) -> MenuStep {
        if let Some(retry) = self.retry.take() {
            return self.resume(&retry, pointer);
        }
        let at = match self.focused(pointer) {
            Some(target) => target.at(),
            None => match self.nearest(pointer) {
                Some(target) => target.at(),
                None => return MenuStep::None,
            },
        };
        if at == pointer {
            MenuStep::None
        } else {
            MenuStep::Move { at }
        }
    }

    /// The whole target of `from`'s list nearest in `dir`.
    fn in_area(&self, from: Target, dir: Direction) -> Option<(f32, f32)> {
        let rows = self
            .targets
            .iter()
            .enumerate()
            .filter(|(_, target)| target.area == from.area && target.whole() && **target != from)
            .map(|(index, target)| (index, target.rect));
        step::best(from.full, dir, rows).map(|index| self.targets[index].at())
    }

    /// The target nearest in `dir` anywhere, whole ones first.
    fn across(&self, from: usize, dir: Direction) -> MenuStep {
        let rect = self.targets[from].rect;
        let others = |whole: bool| {
            self.targets
                .iter()
                .enumerate()
                .filter(move |&(index, target)| index != from && (!whole || target.whole()))
                .map(|(index, target)| (index, target.rect))
        };
        step::best(rect, dir, others(true))
            .or_else(|| step::best(rect, dir, others(false)))
            .map_or(MenuStep::None, |index| MenuStep::Move {
                at: self.targets[index].at(),
            })
    }

    /// Scrolls `focus`' list one notch towards `dir`, to go on next frame.
    fn scroll(&mut self, focus: Target, dir: Direction, scrolls: u8) -> MenuStep {
        self.retry = Some(Retry {
            dir,
            before: self.targets.clone(),
            focus,
            scrolls,
        });
        MenuStep::Scroll {
            lines: if dir == Direction::Up { 1.0 } else { -1.0 },
        }
    }

    /// The frame after a scroll.
    fn resume(&mut self, retry: &Retry, pointer: (f32, f32)) -> MenuStep {
        if self.targets == retry.before {
            // The list is at its end: out of it.
            return match self.focused_index(pointer) {
                Some(index) => self.leave(index, retry.dir),
                None => MenuStep::None,
            };
        }
        // The rows went the other way: the nearest one of the focus' shape is it.
        let down = retry.dir == Direction::Down;
        let old = retry.focus.full;
        let moved = self
            .targets
            .iter()
            .filter(|target| {
                let full = target.full;
                target.area == retry.focus.area
                    && (full.x, full.w, full.h) == (old.x, old.w, old.h)
                    && if down { full.y < old.y } else { full.y > old.y }
            })
            .min_by(|a, b| {
                (a.full.y - old.y)
                    .abs()
                    .total_cmp(&(b.full.y - old.y).abs())
            })
            .copied();
        let Some(focus) = moved else {
            return self
                .nearest(pointer)
                .map_or(MenuStep::None, |target| MenuStep::Move { at: target.at() });
        };
        match self.in_area(focus, retry.dir) {
            Some(at) => MenuStep::Move { at },
            None if retry.scrolls < MAX_SCROLLS => self.scroll(focus, retry.dir, retry.scrolls + 1),
            None => MenuStep::Move { at: focus.at() },
        }
    }

    /// From the target at `from` to the nearest in `dir` outside its list.
    fn leave(&self, from: usize, dir: Direction) -> MenuStep {
        let current = self.targets[from];
        let outside = self
            .targets
            .iter()
            .enumerate()
            .filter(|(_, target)| target.area != current.area)
            .map(|(index, target)| (index, target.rect));
        step::best(current.rect, dir, outside).map_or(MenuStep::None, |index| MenuStep::Move {
            at: self.targets[index].at(),
        })
    }
}

/// Whether `inner` lies in `outer`.
fn contains(outer: Rect, inner: Rect) -> bool {
    inner.x >= outer.x
        && inner.y >= outer.y
        && inner.right() <= outer.right()
        && inner.bottom() <= outer.bottom()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn target(x: f32, y: f32, w: f32, h: f32) -> Target {
        let rect = Rect::new(x, y, w, h);
        Target {
            rect,
            full: rect,
            area: None,
            slide: None,
            shows_hover: true,
            tab: None,
            text: false,
        }
    }

    fn nav(targets: &[Target]) -> MenuNav {
        let mut nav = MenuNav::default();
        nav.begin().extend_from_slice(targets);
        nav.finish();
        nav
    }

    /// The title screen's bottom: the friends and language icons left of Options,
    /// Quit right of it, Singleplayer above.
    fn title() -> MenuNav {
        nav(&[
            target(100.0, 60.0, 200.0, 20.0),
            target(52.0, 132.0, 20.0, 20.0),
            target(76.0, 132.0, 20.0, 20.0),
            target(100.0, 132.0, 98.0, 20.0),
            target(202.0, 132.0, 98.0, 20.0),
        ])
    }

    fn moved(step: MenuStep) -> (f32, f32) {
        match step {
            MenuStep::Move { at } => at,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn arrows_go_to_what_lies_that_way() {
        let mut nav = title();
        let friends = (62.0, 142.0);
        assert_eq!(
            moved(nav.arrow(friends, Direction::Right)),
            (86.0, 142.0),
            "the language icon is right of friends"
        );
        assert_eq!(
            moved(nav.arrow((86.0, 142.0), Direction::Right)),
            (149.0, 142.0)
        );
        assert_eq!(
            moved(nav.arrow((149.0, 142.0), Direction::Right)),
            (251.0, 142.0)
        );
        assert_eq!(nav.arrow((251.0, 142.0), Direction::Right), MenuStep::None);
        assert_eq!(
            moved(nav.arrow((149.0, 142.0), Direction::Up)),
            (200.0, 70.0)
        );
        assert_eq!(
            moved(nav.arrow((200.0, 70.0), Direction::Down)),
            (149.0, 142.0),
            "down goes to the button below, not the next in order"
        );
    }

    #[test]
    fn off_every_target_the_pointer_goes_to_the_nearest() {
        let mut nav = title();
        assert_eq!(moved(nav.arrow((0.0, 150.0), Direction::Up)), (62.0, 142.0));
        assert_eq!(moved(nav.settle((300.0, 0.0))), (200.0, 70.0));
        assert_eq!(nav.settle((200.0, 70.0)), MenuStep::None);
        assert_eq!(MenuNav::default().settle((1.0, 1.0)), MenuStep::None);
        assert_eq!(nav.first(), Some((200.0, 70.0)), "a new screen's top left");
        assert_eq!(MenuNav::default().first(), None);
    }

    #[test]
    fn a_row_with_buttons_inside_gives_way_to_them() {
        let nav = nav(&[
            target(0.0, 0.0, 200.0, 20.0),
            target(150.0, 2.0, 40.0, 16.0),
            target(0.0, 30.0, 200.0, 20.0),
        ]);
        assert_eq!(nav.targets().len(), 2);
        assert_eq!(nav.focused((10.0, 10.0)), None);
    }

    fn row(y: f32, top: f32, bottom: f32) -> Option<Target> {
        let area = Rect::new(0.0, top, 300.0, bottom - top);
        let full = Rect::new(50.0, y, 200.0, 20.0);
        let (from, to) = (y.max(top), (y + 20.0).min(bottom));
        (to > from).then(|| Target {
            rect: Rect::new(50.0, from, 200.0, to - from),
            full,
            area: Some(area),
            slide: None,
            shows_hover: false,
            tab: None,
            text: false,
        })
    }

    /// Six rows 25 apart in a list from 30 to 95, scrolled by `scroll`, and Done
    /// under it.
    fn list(scroll: f32) -> Vec<Target> {
        let mut targets: Vec<Target> = (0..6_u8)
            .filter_map(|i| row(30.0 + f32::from(i) * 25.0 - scroll, 30.0, 95.0))
            .collect();
        targets.push(target(100.0, 110.0, 100.0, 20.0));
        targets
    }

    #[test]
    fn a_list_scrolls_on_to_its_next_row_and_is_left_at_its_end() {
        let mut nav = nav(&list(0.0));
        // Rows at 30 and 55 are whole, the one at 80 is cut off at 95.
        assert_eq!(
            moved(nav.arrow((150.0, 40.0), Direction::Down)),
            (150.0, 65.0)
        );
        assert_eq!(
            nav.arrow((150.0, 65.0), Direction::Down),
            MenuStep::Scroll { lines: -1.0 }
        );
        nav.begin().extend(list(10.0));
        nav.finish();
        // The focus is at 45 now, the next row whole at 70.
        assert_eq!(moved(nav.settle((150.0, 65.0))), (150.0, 80.0));
        // On the last row the wheel changes nothing: on to Done.
        nav.begin().extend(list(80.0));
        nav.finish();
        assert_eq!(
            nav.arrow((150.0, 85.0), Direction::Down),
            MenuStep::Scroll { lines: -1.0 }
        );
        assert_eq!(moved(nav.settle((150.0, 85.0))), (150.0, 120.0));
        // And back up into the list, to its last whole row.
        assert_eq!(
            moved(nav.arrow((150.0, 120.0), Direction::Up)),
            (150.0, 85.0)
        );
    }

    #[test]
    fn the_bumpers_go_around_the_tabs() {
        let tab = |x: f32, selected: bool| Target {
            tab: Some(selected),
            ..target(x, 0.0, 50.0, 24.0)
        };
        let nav = nav(&[
            tab(0.0, false),
            tab(50.0, false),
            tab(100.0, true),
            target(0.0, 40.0, 100.0, 20.0),
        ]);
        assert!(nav.has_tabs());
        assert_eq!(nav.tab(true), Some((25.0, 12.0)), "around to the first");
        assert_eq!(nav.tab(false), Some((75.0, 12.0)));
        assert_eq!(title().tab(true), None);
    }

    #[test]
    fn a_slider_is_dragged_only_while_held() {
        let mut slider = target(100.0, 10.0, 150.0, 20.0);
        slider.slide = Some(Slide {
            handle: 104.0,
            step: 2.0,
            less: false,
            more: true,
        });
        let button = target(10.0, 10.0, 80.0, 20.0);
        let mut nav = nav(&[button, slider, target(100.0, 40.0, 150.0, 20.0)]);
        let at = slider.at();
        assert_eq!(at, (104.0, 20.0));
        // Not held, left goes on to the button beside it.
        assert_eq!(moved(nav.arrow(at, Direction::Left)), (50.0, 20.0));
        assert!(!nav.hold(button.at()), "a button is no slider");
        assert!(nav.hold(at));
        assert!(nav.holds(at));
        assert_eq!(
            nav.arrow(at, Direction::Right),
            MenuStep::Slide {
                from: (104.0, 20.0),
                to: (106.0, 20.0)
            }
        );
        assert_eq!(
            nav.arrow(at, Direction::Left),
            MenuStep::None,
            "at its end it stays held"
        );
        assert!(nav.holds(at));
        assert_eq!(moved(nav.arrow(at, Direction::Down)), (175.0, 50.0));
        assert!(!nav.holds(at), "down let go");
        assert!(nav.hold(at));
        assert!(nav.hold(at), "confirm again lets go");
        assert!(!nav.holds(at));
        assert!(!nav.release());
    }
}
