//! What vanilla asks `Minecraft.hasShiftDown()` and `MouseHandler` for in screens.

use std::cell::Cell;

use crate::widgets::Rect;
use melon_settings::input::pad::PadAction;

thread_local! {
    static SHIFT: Cell<bool> = const { Cell::new(false) };
    static CONTROL: Cell<bool> = const { Cell::new(false) };
    static ALT: Cell<bool> = const { Cell::new(false) };
    static LEFT_HELD: Cell<bool> = const { Cell::new(false) };
    static PAD_LEADS: Cell<bool> = const { Cell::new(false) };
    static KEYBOARD_AREA: Cell<Option<Rect>> = const { Cell::new(None) };
    static PAD_CAPTURE: Cell<Option<PadAction>> = const { Cell::new(None) };
}

/// Where a controller's keyboard covers the screen, while it shows.
pub(crate) fn keyboard_area() -> Option<Rect> {
    KEYBOARD_AREA.with(Cell::get)
}

pub fn set_keyboard_area(area: Option<Rect>) {
    KEYBOARD_AREA.with(|s| s.set(area));
}

/// The action the controller's button assignments wait for a button for: the game
/// gives it the next one pressed.
#[must_use]
pub fn pad_capture() -> Option<PadAction> {
    PAD_CAPTURE.with(Cell::get)
}

pub fn set_pad_capture(action: Option<PadAction>) {
    PAD_CAPTURE.with(|s| s.set(action));
}

pub fn set_shift(down: bool) {
    SHIFT.with(|s| s.set(down));
}

/// `Minecraft.hasShiftDown`.
#[must_use]
pub fn shift_down() -> bool {
    SHIFT.with(Cell::get)
}

pub fn set_control(down: bool) {
    CONTROL.with(|c| c.set(down));
}

/// `Minecraft.hasControlDown` (Command on macOS).
#[must_use]
pub fn control_down() -> bool {
    CONTROL.with(Cell::get)
}

pub fn set_alt(down: bool) {
    ALT.with(|a| a.set(down));
}

/// `Minecraft.hasAltDown`.
#[must_use]
pub fn alt_down() -> bool {
    ALT.with(Cell::get)
}

pub fn set_left_held(held: bool) {
    LEFT_HELD.with(|s| s.set(held));
}

/// The left button is down: a mouse move is a drag.
pub(crate) fn left_held() -> bool {
    LEFT_HELD.with(Cell::get)
}

pub fn set_pad_leads(leads: bool) {
    PAD_LEADS.with(|s| s.set(leads));
}

/// A controller has the pointer: what it is on shows it as the old console
/// editions did.
pub(crate) fn pad_leads() -> bool {
    PAD_LEADS.with(Cell::get)
}
