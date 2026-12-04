// SPDX-License-Identifier: MIT

use rune::{El, KeyEvent, Tx};
use strata_desktop::keys::{
    KeyPress,
    bindings::{DOWN, END_KEY, HOME_KEY, LEFT, RIGHT, UP},
};

use crate::{
    App,
    commands::{self, Situation},
};

pub(crate) trait KeyContext: 'static {
    fn read_key(&self, ev: &KeyEvent, tx: &Tx) -> KeyPress;
}

impl KeyContext for App {
    fn read_key(&self, ev: &KeyEvent, tx: &Tx) -> KeyPress {
        let at = Situation::of(self, tx);
        commands::read(self, ev, &at, tx).untyped()
    }
}

pub(crate) fn on_return(key: impl Into<String>, button: El) -> El {
    taking_return(key, button).press_on_return()
}

pub(crate) fn taking_return(key: impl Into<String>, button: El) -> El {
    let key = key.into();
    #[cfg(test)]
    tests::taking_return(&key);
    button.key(key)
}

/// Opens a closed menu or popover trigger on `DOWN`, consuming key repeats.
pub(crate) fn open_on_down<S: KeyContext>(
    button: El,
    is_open: impl Fn(&S) -> bool + 'static,
    open: impl Fn(&mut S, &mut Tx) + 'static,
) -> El {
    button.on_key(move |state: &mut S, ev: &KeyEvent, tx: &mut Tx| {
        if !state.read_key(ev, tx).is(DOWN) || is_open(state) {
            return false;
        }
        if !tx.key_repeat() {
            open(state, tx);
        }
        true
    })
}

/// Moves focus across `keys` on `LEFT`/`RIGHT`/`HOME_KEY`/`END_KEY` without changing Tab order.
pub(crate) fn horizontal_arrows<S: KeyContext>(container: El, keys: Vec<String>) -> El {
    arrow_strip::<S>(container, keys, false, None)
}

/// Moves focus across `keys` on `UP`/`DOWN`/`HOME_KEY`/`END_KEY` without changing Tab order,
/// revealing the newly focused item inside `scroll_key`.
pub(crate) fn vertical_arrows<S: KeyContext>(
    container: El,
    keys: Vec<String>,
    scroll_key: &'static str,
) -> El {
    arrow_strip::<S>(container, keys, true, Some(scroll_key))
}

fn arrow_strip<S: KeyContext>(
    container: El,
    keys: Vec<String>,
    vertical: bool,
    scroll_key: Option<&'static str>,
) -> El {
    if keys.len() < 2 {
        return container;
    }
    container.on_key(move |state: &mut S, ev: &KeyEvent, tx: &mut Tx| {
        let Some(index) = tx
            .focused()
            .and_then(|focused| keys.iter().position(|k| k == focused))
        else {
            return false;
        };
        let press = state.read_key(ev, tx);
        let Some(next) = arrow_target(&press, index, keys.len() - 1, vertical) else {
            return false;
        };
        if next != index {
            let key = keys[next].clone();
            tx.focus(key.clone(), true);
            if let Some(scroll) = scroll_key {
                tx.scroll_into_view_in(scroll, key);
            }
        }
        true
    })
}

fn arrow_target(press: &KeyPress, index: usize, last: usize, vertical: bool) -> Option<usize> {
    let (back, ahead) = if vertical { (UP, DOWN) } else { (LEFT, RIGHT) };
    if press.is(HOME_KEY) {
        Some(0)
    } else if press.is(END_KEY) {
        Some(last)
    } else if press.is(back) {
        index.checked_sub(1)
    } else if press.is(ahead) {
        (index < last).then_some(index + 1)
    } else {
        None
    }
}

#[cfg(test)]
mod tests;
