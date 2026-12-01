// SPDX-License-Identifier: MIT

use rune::{El, Key, KeyEvent, Mods, Tx};

pub(crate) fn on_return(key: impl Into<String>, button: El) -> El {
    taking_return(key, button).press_on_return()
}

pub(crate) fn taking_return(key: impl Into<String>, button: El) -> El {
    let key = key.into();
    #[cfg(test)]
    tests::taking_return(&key);
    button.key(key)
}

/// Opens a closed menu or popover trigger on unmodified `Down`, consuming key repeats.
pub(crate) fn open_on_down<S: 'static>(
    button: El,
    is_open: impl Fn(&S) -> bool + 'static,
    open: impl Fn(&mut S, &mut Tx) + 'static,
) -> El {
    button.on_key(move |state: &mut S, ev: &KeyEvent, tx: &mut Tx| {
        if ev.key != Key::Down || ev.mods != Mods::default() || is_open(state) {
            return false;
        }
        if !tx.key_repeat() {
            open(state, tx);
        }
        true
    })
}

/// Moves focus across `keys` on unmodified `Left`/`Right`/`Home`/`End` without changing Tab order.
pub(crate) fn horizontal_arrows<S: 'static>(container: El, keys: Vec<String>) -> El {
    arrow_strip::<S>(container, keys, false, None)
}

/// Moves focus across `keys` on unmodified `Up`/`Down`/`Home`/`End` without changing Tab order,
/// revealing the newly focused item inside `scroll_key`.
pub(crate) fn vertical_arrows<S: 'static>(
    container: El,
    keys: Vec<String>,
    scroll_key: &'static str,
) -> El {
    arrow_strip::<S>(container, keys, true, Some(scroll_key))
}

fn arrow_strip<S: 'static>(
    container: El,
    keys: Vec<String>,
    vertical: bool,
    scroll_key: Option<&'static str>,
) -> El {
    if keys.len() < 2 {
        return container;
    }
    container.on_key(move |_: &mut S, ev: &KeyEvent, tx: &mut Tx| {
        if ev.mods != Mods::default() {
            return false;
        }
        let Some(index) = tx
            .focused()
            .and_then(|focused| keys.iter().position(|k| k == focused))
        else {
            return false;
        };
        let last = keys.len() - 1;
        let (back, ahead) = if vertical {
            (Key::Up, Key::Down)
        } else {
            (Key::Left, Key::Right)
        };
        let target = match &ev.key {
            Key::Home => Some(0),
            Key::End => Some(last),
            key if *key == back => index.checked_sub(1),
            key if *key == ahead => (index < last).then_some(index + 1),
            _ => return false,
        };
        let Some(next) = target else {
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

#[cfg(test)]
mod tests;
