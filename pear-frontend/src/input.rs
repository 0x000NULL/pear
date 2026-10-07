//! Keyboard (minifb) and gamepad (gilrs) -> the DS's button mask; the gamepads themselves are
//! `basket_app::pads` (one port, `Ports::Assigned`). The stylus is the mouse (`layout`).
//!
//! [`DS_BUTTONS`] describes the twelve buttons to the generic input code, in the Fruit Basket
//! mask's bit order (`Nds::set_buttons`: A B SELECT START RIGHT LEFT UP DOWN R L X Y). The live
//! layouts are `ui::input::KeyMap` and `ui::input::PadMap`; the tables here are their defaults.

use crate::ui::input::{ButtonSet, KeyMap, MenuRoles, PadMap};
#[cfg(test)]
use basket_app::pads::stick_to_dpad;
use gilrs::Button;
use minifb::Key;

pub const A: u16 = 1 << 0;
pub const B: u16 = 1 << 1;
pub const SELECT: u16 = 1 << 2;
pub const START: u16 = 1 << 3;
pub const RIGHT: u16 = 1 << 4;
pub const LEFT: u16 = 1 << 5;
pub const UP: u16 = 1 << 6;
pub const DOWN: u16 = 1 << 7;
pub const R: u16 = 1 << 8;
pub const L: u16 = 1 << 9;
pub const X: u16 = 1 << 10;
pub const Y: u16 = 1 << 11;

/// Every button bit.
pub const ALL: u16 = 0xFFF;

pub const NAMES: [&str; 12] = ["A", "B", "SELECT", "START", "RIGHT", "LEFT", "UP", "DOWN", "R", "L", "X", "Y"];

/// The console's buttons, ordered as the mask's bits, and the ones the menus use: A confirms,
/// B backs out, L and R turn pages, START starts.
pub const DS_BUTTONS: ButtonSet = ButtonSet {
    names: &NAMES,
    bits: &[A, B, SELECT, START, RIGHT, LEFT, UP, DOWN, R, L, X, Y],
    roles: MenuRoles { up: UP, down: DOWN, left: LEFT, right: RIGHT, confirm: A, back: B, prev_page: L, next_page: R, start: START },
};

/// The button bit of a button name, as the generic code wants it.
pub fn bit(name: &str) -> u16 {
    NAMES.iter().position(|n| n.eq_ignore_ascii_case(name)).map(|i| DS_BUTTONS.bits[i]).unwrap_or(0)
}

pub fn default_keymap() -> KeyMap {
    KeyMap::new(DS_BUTTONS, KEYBOARD_MAP)
}

pub fn default_padmap() -> PadMap {
    PadMap::new(DS_BUTTONS, GAMEPAD_MAP)
}

/// Default keyboard layout, by the console's face positions: X = A (right), Z = B (bottom),
/// S = X (top), A = Y (left); Q / W = L / R; Right Shift = Select, Enter = Start; arrows.
pub const KEYBOARD_MAP: &[(Key, u16)] = &[
    (Key::X, A),
    (Key::Z, B),
    (Key::RightShift, SELECT),
    (Key::Enter, START),
    (Key::Right, RIGHT),
    (Key::Left, LEFT),
    (Key::Up, UP),
    (Key::Down, DOWN),
    (Key::W, R),
    (Key::Q, L),
    (Key::S, X),
    (Key::A, Y),
];

/// Default gamepad layout by face position (the console's A is on the right, B at the bottom,
/// X at the top, Y on the left), shoulders on the bumpers.
pub const GAMEPAD_MAP: &[(Button, u16)] = &[
    (Button::East, A),
    (Button::South, B),
    (Button::Select, SELECT),
    (Button::Start, START),
    (Button::DPadRight, RIGHT),
    (Button::DPadLeft, LEFT),
    (Button::DPadUp, UP),
    (Button::DPadDown, DOWN),
    (Button::RightTrigger, R),
    (Button::LeftTrigger, L),
    (Button::North, X),
    (Button::West, Y),
];

/// How long SELECT+START must be held to open the pause menu from a pad.
pub const PAD_PAUSE_HOLD: std::time::Duration = std::time::Duration::from_secs(1);

/// The controller route to the pause menu (the Fruit Basket couch convention): the Guide button,
/// or SELECT+START held for [`PAD_PAUSE_HOLD`]. The hold fires once; both buttons must be
/// released before it can fire again. The game still sees them.
#[derive(Debug, Default)]
pub struct PadPause {
    held_since: Option<std::time::Instant>,
    fired: bool,
}

impl PadPause {
    /// `pad_pressed`: pad buttons that went down this frame; `mask`: the buttons held now. True
    /// when the pause menu should toggle.
    pub fn update(&mut self, pad_pressed: &[Button], mask: u16, now: std::time::Instant) -> bool {
        let combo = SELECT | START;
        let mut toggle = pad_pressed.contains(&Button::Mode);
        if mask & combo == combo {
            let since = *self.held_since.get_or_insert(now);
            if !self.fired && now.duration_since(since) >= PAD_PAUSE_HOLD {
                self.fired = true;
                toggle = true;
            }
        } else {
            self.held_since = None;
            self.fired = false;
        }
        toggle
    }
}

/// Drop simultaneous opposite directions (possible when keyboard and pad disagree); the
/// console's pad cannot report them and some games misbehave.
pub fn sanitize(mask: u16) -> u16 {
    let mut m = mask & ALL;
    if m & (LEFT | RIGHT) == (LEFT | RIGHT) {
        m &= !(LEFT | RIGHT);
    }
    if m & (UP | DOWN) == (UP | DOWN) {
        m &= !(UP | DOWN);
    }
    m
}

#[cfg(test)]
mod tests {
    use super::*;

    const ROLES: &MenuRoles = &DS_BUTTONS.roles;

    #[test]
    fn pad_pause_is_guide_or_a_one_second_select_start_hold() {
        use std::time::{Duration, Instant};
        let t0 = Instant::now();
        let at = |ms: u64| t0 + Duration::from_millis(ms);
        let combo = SELECT | START;
        let mut p = PadPause::default();
        assert!(p.update(&[Button::Mode], 0, at(0)), "Guide toggles at once");
        assert!(!p.update(&[], 0, at(16)));
        assert!(!p.update(&[], combo, at(100)));
        assert!(!p.update(&[], combo | A, at(1099)));
        assert!(p.update(&[], combo, at(1100)), "a 1 s hold fires");
        assert!(!p.update(&[], combo, at(3000)), "once per hold");
        assert!(!p.update(&[], START, at(3016)));
        assert!(!p.update(&[], combo, at(3600)));
        assert!(p.update(&[], combo, at(4600)), "release, then hold again");
    }

    #[test]
    fn the_set_is_the_fruit_basket_mask() {
        assert_eq!(DS_BUTTONS.names.len(), DS_BUTTONS.bits.len());
        for (n, b) in DS_BUTTONS.names.iter().zip(DS_BUTTONS.bits) {
            assert_eq!(bit(n), *b, "{n}");
        }
        assert!(DS_BUTTONS.bits.iter().enumerate().all(|(i, b)| *b == 1 << i), "the mask's bit order");
        assert_eq!(DS_BUTTONS.bits.iter().fold(0, |m, b| m | b), ALL);
        assert_eq!(bit("nonsense"), 0);
    }

    #[test]
    fn default_maps_match_the_tables_and_never_take_a_hotkey() {
        let m = default_keymap();
        for (k, b) in [(Key::X, A), (Key::Z, B), (Key::S, X), (Key::A, Y), (Key::Q, L), (Key::W, R), (Key::RightShift, SELECT), (Key::Enter, START)] {
            assert_eq!(m.key_for(b), k);
        }
        assert_eq!(m.mask(|k| matches!(k, Key::X | Key::Left)), A | LEFT);
        for k in &m.keys {
            assert!(!crate::debug_ui::HOTKEYS.iter().any(|(h, _)| h == k), "{k:?} is a hotkey");
        }
        let p = default_padmap();
        assert_eq!((p.button_for(A), p.button_for(B), p.button_for(X), p.button_for(Y)), (Button::East, Button::South, Button::North, Button::West));
        assert_eq!(p.mask(|b| matches!(b, Button::East | Button::DPadLeft)), A | LEFT);
        // the menus: A confirms, B backs out, L/R page, START starts
        let acts = crate::ui::input::actions(&m, &[Key::X, Key::Z, Key::Q, Key::W, Key::Enter], &[Key::Up], 0, 0);
        use crate::ui::input::Action::*;
        assert_eq!(acts, vec![Up, Confirm, Back, PrevPage, NextPage, Start]);
    }

    #[test]
    fn stick_mapping() {
        assert_eq!(stick_to_dpad(0.0, 0.0, 0.5, ROLES), 0);
        assert_eq!(stick_to_dpad(1.0, 0.0, 0.5, ROLES), RIGHT);
        assert_eq!(stick_to_dpad(-0.6, 0.9, 0.5, ROLES), LEFT | UP);
        assert_eq!(stick_to_dpad(0.0, -1.0, 0.5, ROLES), DOWN);
    }

    #[test]
    fn sanitize_opposites() {
        assert_eq!(sanitize(LEFT | RIGHT | A), A);
        assert_eq!(sanitize(UP | DOWN | LEFT), LEFT);
        assert_eq!(sanitize(0xFFFF), ALL & !(LEFT | RIGHT | UP | DOWN));
    }
}
