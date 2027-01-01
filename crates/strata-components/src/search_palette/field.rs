// SPDX-License-Identifier: MIT

use rune::{Chord, ChordMod, El, Key, KeyEvent, PointerPress, Tx, text_input};
use strata_kit::look::Look;

use super::intent::PaletteIntent;
use super::mode::PaletteMode;
use super::state::{PaletteState, Polled};
use super::view::{Ctx, route};
use crate::contract::Point;

/// The chords the field reads besides typing, from the host's keymap.
#[derive(Clone, Debug)]
pub(super) struct FieldKeys {
    pub new_tab: Vec<Chord>,
    pub reveal: Vec<Chord>,
    pub next_source: Vec<Chord>,
    pub previous_source: Vec<Chord>,
}

impl Default for FieldKeys {
    fn default() -> Self {
        let chord = |text: &str| vec![Chord::parse(text).expect("a chord")];
        Self {
            new_tab: chord("mod+enter"),
            reveal: chord("alt+enter"),
            next_source: chord("tab"),
            previous_source: chord("shift+tab"),
        }
    }
}

pub(super) fn field<S: 'static>(
    cx: &Ctx<S>,
    look: &Look,
    state: &PaletteState,
    mode: &PaletteMode,
    editable: bool,
) -> El {
    let k = &look.kit;
    let access = cx.access;
    let active = state
        .highlighted_item()
        .filter(|_| editable)
        .map_or_else(String::new, |item| super::option_key(&cx.key, &item.id));
    let mut field = text_input(&state.edit, k.ty.ui)
        .single_line()
        .key(super::field_key(&cx.key))
        .label(mode.field_label.clone())
        .placeholder(mode.placeholder.clone(), k.c.text_weak)
        .color(k.c.text_base)
        .caret(k.c.text_base, k.selection())
        // A query or a path isn't prose.
        .spellcheck(false)
        .grow(1.0)
        .shrink()
        .min_w(0.0)
        .read_only(!editable)
        .active_descendant(active);
    if let Some(d) = &mode.description {
        field = field.description(d.clone());
    }
    if !editable {
        return field;
    }
    let (change, keys) = (cx.emit.clone(), cx.emit.clone());
    let field_keys = cx.keys.clone();
    let results = super::results_key(&cx.key);
    let key = cx.key.clone();
    let mut field = field
        .on_edit(move |s: &mut S| &mut access(s).edit)
        .on_input_change(move |s: &mut S, tx: &mut Tx| {
            let polled = access(s).edited();
            route(&change, s, polled, tx);
        })
        .on_input_key(move |s: &mut S, ev: &KeyEvent, tx: &mut Tx| {
            let (polled, taken) = on_key(access(s), ev, tx, &field_keys, &key, &results);
            route(&keys, s, polled, tx);
            taken
        });
    if cx.field_menu {
        let menu = cx.emit.clone();
        field = field.on_secondary_press(move |s: &mut S, p: PointerPress, tx: &mut Tx| {
            let polled = Polled {
                changed: true,
                intents: vec![PaletteIntent::FieldMenu {
                    at: Point::new(p.x, p.y),
                }],
            };
            route(&menu, s, polled, tx);
        });
    }
    field
}

/// Whether `ev` is `chord`, or `chord` with `extra` held too.
fn matches_with(chord: &Chord, extra: ChordMod, ev: &KeyEvent, tx: &Tx) -> bool {
    chord.matches_tx(ev, tx) || (!chord.has(extra) && chord.with(extra).matches_tx(ev, tx))
}

/// Which way `ev` steps through the search sources, if it is one of their keys.
fn source_step(keys: &FieldKeys, ev: &KeyEvent, tx: &Tx) -> Option<isize> {
    let pressed = |chords: &[Chord]| chords.iter().any(|c| c.matches_tx(ev, tx));
    if pressed(&keys.next_source) {
        Some(1)
    } else if pressed(&keys.previous_source) {
        Some(-1)
    } else {
        None
    }
}

pub(super) fn on_key(
    st: &mut PaletteState,
    ev: &KeyEvent,
    tx: &mut Tx,
    keys: &FieldKeys,
    key: &str,
    results: &str,
) -> (Polled, bool) {
    if st.edit.is_composing() {
        return (Polled::default(), false);
    }
    let m = ev.mods;
    // Strata's ESCAPE_ANY ignores the modifiers, so Shift+Escape closes too.
    if ev.key == Key::Escape {
        if tx.key_repeat() {
            return (Polled::default(), true);
        }
        return (st.escape(), true);
    }
    // Strata matches Alt+Enter with Hyper or Meta held too; Rune reports those as Super.
    if keys
        .reveal
        .iter()
        .any(|c| matches_with(c, ChordMod::Super, ev, tx))
    {
        return (st.reveal_highlighted(tx), true);
    }
    // Strata's open_in_new_tab ignores Shift.
    if keys
        .new_tab
        .iter()
        .any(|c| matches_with(c, ChordMod::Shift, ev, tx))
    {
        if tx.key_repeat() {
            return (Polled::default(), true);
        }
        return (st.open_highlighted(true, tx), true);
    }
    if let Some(step) = source_step(keys, ev, tx).filter(|_| st.has_provider_choices()) {
        return (st.cycle_provider(step), true);
    }
    let plain = !(m.ctrl || m.alt || m.cmd || m.logo);
    match ev.key {
        // Enter and Shift+Enter (Strata's ENTER_ANY_SHIFT).
        Key::Enter if plain => {
            if tx.key_repeat() {
                return (Polled::default(), true);
            }
            (st.open_highlighted(false, tx), true)
        }
        Key::Up | Key::Down if plain && !m.shift => {
            let delta = if ev.key == Key::Up { -1 } else { 1 };
            let mut polled = Polled::default();
            if st.step(delta) {
                polled.changed = true;
                if let Some(item) = st.highlighted_item() {
                    st.mark_own_scroll();
                    tx.scroll_into_view_in(results, super::option_key(key, &item.id));
                }
            }
            (polled, true)
        }
        _ => (Polled::default(), false),
    }
}
