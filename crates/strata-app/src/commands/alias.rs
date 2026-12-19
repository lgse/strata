// SPDX-License-Identifier: MIT

//! Translates unclaimed structural key aliases (`escape`, `activate`, `focus_next`,
//! `focus_previous`, arrows) into synthetic canonical Rune key events via `Tx::send_key`.

use std::{cell::RefCell, collections::VecDeque};

use rune::{Key as Logical, KeyEvent, Mods, Tx};
use strata_desktop::keys::{self, Context, Key, Modifiers};

use super::press;
use crate::{App, shell};

/// Tracks synthetic canonical events queued by [`key_preview`] within the current frame so
/// re-dispatched keys are never re-translated.
#[derive(Default)]
pub(super) struct SyntheticAliases(RefCell<VecDeque<(u64, KeyEvent)>>);

impl SyntheticAliases {
    fn consume(&self, clock: f64, event: &KeyEvent) -> bool {
        let stamp = clock.to_bits();
        let mut queue = self.0.borrow_mut();
        while queue.front().is_some_and(|(at, _)| *at != stamp) {
            queue.pop_front();
        }
        if queue.front().is_some_and(|(_, queued)| queued == event) {
            queue.pop_front();
            return true;
        }
        false
    }

    fn push(&self, clock: f64, event: KeyEvent) {
        self.0.borrow_mut().push_back((clock.to_bits(), event));
    }
}

/// Converts a structural command's canonical `(Key, Modifiers)` pair into the matching Rune
/// [`KeyEvent`].
fn canonical_event(key: Key, modifiers: Modifiers) -> Option<KeyEvent> {
    let key = match key {
        Key::Up => Logical::Up,
        Key::Down => Logical::Down,
        Key::Left => Logical::Left,
        Key::Right => Logical::Right,
        Key::Return => Logical::Enter,
        Key::Escape => Logical::Escape,
        Key::Tab => Logical::Tab,
        _ => return None,
    };
    let mods = Mods {
        shift: modifiers.contains(Modifiers::SHIFT_MASK),
        ctrl: modifiers.contains(Modifiers::CONTROL_MASK),
        alt: modifiers.contains(Modifiers::ALT_MASK),
        logo: modifiers.contains(Modifiers::SUPER_MASK),
        cmd: false,
    };
    Some(KeyEvent { key, mods })
}

/// Intercepts untyped structural aliases before native widgets and modal handlers read raw Rune
/// key events, replaying the canonical key in the same frame via `Tx::send_key`.
pub(crate) fn key_preview(app: &mut App, event: &KeyEvent, tx: &mut Tx) -> bool {
    let live = shell::live_keys(app);
    if live.synthetic.consume(tx.clock(), event) {
        return false;
    }
    if crate::settings_dialog::is_capturing_shortcut(app, tx) {
        return false;
    }
    let press = keys::rewrite(
        press::read(event, press::Origin::of(tx)),
        Context { typing: true },
    );
    let Some((key, modifiers)) = press.unclaimed_alias() else {
        return false;
    };
    if crate::tenxer::has_armed_chord(app) && key != Key::Escape {
        return false;
    }
    // `Tx::send_key` dispatches synthetic keys as non-repeat; swallow repeats of activation/dismiss
    // aliases so holding an Escape or Enter alias cannot dismiss stacked modals or double-press.
    if tx.key_repeat() && matches!(key, Key::Escape | Key::Return) {
        return true;
    }
    let Some(canonical) = canonical_event(key, modifiers) else {
        return false;
    };
    live.synthetic.push(tx.clock(), canonical.clone());
    tx.send_key(canonical);
    true
}
