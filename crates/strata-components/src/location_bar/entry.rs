// SPDX-License-Identifier: MIT

use rune::{El, Key, KeyEvent, PointerButton, Tx, row};
use rune_kit::TextInput;
use strata_kit::icons::IconName;

use super::build::{Ctx, field_key, route};
use super::state::Polled;
use crate::controls::text_field::without_text_drag;
use crate::header;
use crate::suggestions::{Command, SuggestionList, option_key, pressed_inside};

pub(super) fn view<S: 'static>(cx: &Ctx<'_, S>) -> El {
    let look = cx.look;
    let k = &look.kit;
    let state = cx.state;
    let access = cx.access;
    let open = state.suggestions_open();
    let active = state
        .highlighted()
        .filter(|_| open)
        .map(|i| option_key(cx.key, i));
    let (change_emit, key_emit, outside_emit) = (cx.emit.clone(), cx.emit.clone(), cx.emit.clone());
    let complete = cx.complete.to_vec();
    let field = TextInput::new(&state.edit)
        .width(None)
        .height(cx.row())
        .label(cx.labels.entry.clone())
        .placeholder(cx.labels.placeholder.clone())
        .active_descendant(active)
        .on_edit(move |s: &mut S| &mut access(s).edit)
        // `LocationBarState::tick` decides whether focus loss closes editing after `hold(...)`.
        .on_focus_change(|_: &mut S, focused, tx: &mut Tx| {
            tx.live_only();
            if !focused {
                tx.wake_after(std::time::Duration::ZERO);
            }
        })
        .on_change(move |s: &mut S, tx: &mut Tx| {
            let polled = access(s).edited();
            route(&change_emit, s, polled, tx);
        })
        .on_key(move |s: &mut S, ev: &KeyEvent, tx: &mut Tx| {
            let (polled, taken) = key(access(s), ev, tx, &complete);
            route(&key_emit, s, polled, tx);
            taken
        })
        .build(k);
    let field = without_text_drag(field);
    row()
        .key(format!("{}-entry", cx.key))
        .role("combobox")
        .label(cx.labels.entry.clone())
        .expanded(open)
        .w_full()
        .h(cx.row())
        .items_center()
        .gap(look.space.xxs)
        .child(
            row()
                .key(field_key(cx.key))
                .grow(1.0)
                .min_w(0.0)
                .child(field),
        )
        .child(entry_button(cx, IconName::Check, "navigate", false))
        .child(entry_button(cx, IconName::Close, "cancel", true))
        .on_any_press(move |s: &mut S, button, p, tx: &mut Tx| {
            if button != PointerButton::Primary {
                return;
            }
            let polled = access(s).outside_press(pressed_inside(&p));
            route(&outside_emit, s, polled, tx);
        })
}

/// The suggestions under the entry's text box, `width` wide.
pub(super) fn suggestions<S: 'static>(cx: &Ctx<'_, S>, width: f32, layer: &mut Vec<El>) {
    let access = cx.access;
    let emit = cx.emit.clone();
    let anchor = field_key(cx.key);
    SuggestionList::new(
        cx.key,
        &anchor,
        cx.state.completion(),
        move |s: &mut S, i, tx: &mut Tx| {
            let polled = access(s).choose(i);
            tx.blur();
            route(&emit, s, polled, tx);
        },
    )
    .label(cx.labels.suggestions.clone())
    .width(width)
    .on_any_press(move |s: &mut S, inside| access(s).set_popup_press(inside))
    .build(cx.look, layer);
}

fn entry_button<S: 'static>(cx: &Ctx<'_, S>, icon: IconName, suffix: &str, cancel: bool) -> El {
    let access = cx.access;
    let emit = cx.emit.clone();
    let label = if cancel {
        &cx.labels.cancel
    } else {
        &cx.labels.navigate
    };
    // The header's action look; its tooltip names it.
    header::action(cx.look, icon, label)
        .on_press(move |s: &mut S, tx: &mut Tx| {
            let st = access(s);
            let polled = if cancel {
                st.cancel()
            } else {
                let text = st.edit.text.clone();
                st.submit(text)
            };
            tx.blur();
            route(&emit, s, polled, tx);
        })
        .build(&cx.look.accent_icon_kit())
        .key(format!("{}-{suffix}", cx.key))
        .focusable(false)
        .preserve_focus_on_press(true)
}

/// A key in the entry, before the editor sees it. True takes it.
fn key(
    st: &mut super::LocationBarState,
    ev: &KeyEvent,
    tx: &mut Tx,
    complete: &[rune::Chord],
) -> (Polled, bool) {
    if st.edit.is_composing() {
        return (Polled::default(), false);
    }
    let m = ev.mods;
    let plain = !(m.ctrl || m.alt || m.cmd || m.logo);
    if ev.key == Key::Escape {
        if tx.key_repeat() {
            return (Polled::default(), true);
        }
        tx.blur();
        return (st.cancel(), true);
    }
    if complete.iter().any(|c| c.matches_tx(ev, tx)) {
        return (st.command(Command::Complete).0, true);
    }
    // Shift doesn't change these, as Strata's bindings ignore it.
    let command = match ev.key {
        Key::Enter if plain => Command::Activate,
        Key::Down if plain => Command::Down,
        Key::Up if plain => Command::Step(-1),
        Key::PageDown if plain => Command::Step(5),
        Key::PageUp if plain => Command::Step(-5),
        _ => return (Polled::default(), false),
    };
    if command == Command::Activate && tx.key_repeat() {
        return (Polled::default(), true);
    }
    let (mut polled, proceeds) = st.command(command);
    if !proceeds {
        return (polled, true);
    }
    match command {
        Command::Activate => {
            let text = st.edit.text.clone();
            let submitted = st.submit(text);
            tx.blur();
            polled.changed |= submitted.changed;
            polled.intents.extend(submitted.intents);
            (polled, true)
        }
        // Up and the paging keys with no list showing are the editor's.
        _ => (polled, false),
    }
}
