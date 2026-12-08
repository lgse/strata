// SPDX-License-Identifier: MIT

use rune::{Chord, ChordKey, ChordMod};
use strata_components::footer::reference::{
    self as reference, Context, ReferenceKeys, ReferenceLabels, ShortcutData,
};
use strata_core::i18n::{count, tr};
use strata_desktop::keys::{
    self, Binding, Command, Key, Keys, Modifiers, Shown,
    bindings::{
        DOWN, ESCAPE, FOCUS_NEXT, REFERENCE, REFERENCE_CATEGORIES, REFERENCE_LIST,
        REFERENCE_SEARCH, UP,
    },
    shown,
};

use super::contents::{self, ChooserScope, Mention, Mode, Shortcut};
use crate::tenxer::PromptKind;

/// What the reference shows: the sections of `mode`, labelled through the keymap in force.
pub(super) fn rows(
    mode: Mode,
    tenxer: bool,
    chooser: Option<ChooserScope>,
    revision: u64,
) -> ShortcutData {
    let sections = contents::sections(mode, tenxer, chooser)
        .into_iter()
        .map(|section| reference::Section {
            title: tr(section.title),
            rows: section.rows.iter().map(row).collect(),
        })
        .collect();
    ShortcutData { sections, revision }
}

fn row(shortcut: &Shortcut) -> reference::Shortcut {
    let keys = caps(&shortcut.keys);
    let mut row = reference::Shortcut::new(action_in(shortcut, &rust_i18n::locale()), keys);
    if let Some(template) = shortcut.context {
        let (before, after) = around_keys(template);
        row.context = Some(Context { before, after });
    }
    row.search(
        [keys::search_text(&shortcut.keys), action_in(shortcut, "en")]
            .into_iter()
            .filter(|term| !term.is_empty()),
    )
}

/// `Shortcut::action_in`.
fn action_in(shortcut: &Shortcut, locale: &str) -> String {
    match shortcut.mention {
        Some(mention) => rust_i18n::t!(
            shortcut.action,
            locale = locale,
            keys = mentioned(mention, locale)
        )
        .into_owned(),
        None => match shortcut.number {
            Some(number) => {
                rust_i18n::t!(shortcut.action, locale = locale, number = number).into_owned()
            }
            None => rust_i18n::t!(shortcut.action, locale = locale).into_owned(),
        },
    }
}

/// `Mention::label_in`.
fn mentioned(mention: Mention, locale: &str) -> String {
    match mention {
        Mention::Keys(keys) => keys::label_in(locale, &keys),
        Mention::Held(modifiers) => keys::modifiers_label_in(locale, modifiers),
    }
}

fn around_keys(template: &str) -> (String, String) {
    const MARK: &str = "\u{1}";
    let filled = rust_i18n::t!(
        template,
        keys = MARK,
        go = PromptKind::Go.label(),
        move_to = PromptKind::MoveTo.label(),
        copy_to = PromptKind::CopyTo.label(),
        jump = PromptKind::Jump.label(),
        recent = PromptKind::Recent.label()
    )
    .into_owned();
    match filled.split_once(MARK) {
        Some((before, after)) => (before.to_owned(), after.to_owned()),
        None => (String::new(), filled),
    }
}

fn caps(keys: &Keys) -> reference::Keys {
    let alternatives = match keys {
        Keys::Mixed(each) => each.iter().flat_map(|keys| caps(keys).0).collect(),
        Keys::Chord(_) => split(&keys::label(keys), " / ")
            .map(|alternative| alternative.split(' ').map(str::to_owned).collect())
            .collect(),
        _ => split(&keys::label(keys), " / ")
            .map(|alternative| vec![alternative.to_owned()])
            .collect(),
    };
    reference::Keys(alternatives)
}

fn split<'a>(label: &'a str, separator: &'a str) -> impl Iterator<Item = &'a str> {
    label.split(separator).filter(|part| !part.is_empty())
}

pub(super) fn labels() -> ReferenceLabels {
    ReferenceLabels {
        title: tr("Keyboard shortcuts"),
        search: tr("Search actions or keys…"),
        categories: tr("Categories"),
        all: tr("All"),
        results: tr("Shortcuts"),
        no_match: tr("No matching shortcuts"),
        count: std::rc::Rc::new(|n| count("shortcuts", n)),
        matches: std::rc::Rc::new(|n| count("matching_shortcuts", n)),
        note: note(),
        heading: std::rc::Rc::new(strata_core::i18n::uppercase),
    }
}

/// `reference_note`, hint by hint; unbound commands are omitted.
fn note() -> Vec<String> {
    let hint = |keys, template| {
        let keys = keys::label(&keys);
        (!keys.is_empty()).then(|| rust_i18n::t!(template, keys = keys).into_owned())
    };
    [
        hint(
            Keys::One(REFERENCE_CATEGORIES.shown()),
            "%{keys} categories",
        ),
        hint(Keys::One(REFERENCE_SEARCH.shown()), "%{keys} search"),
        hint(Keys::One(REFERENCE_LIST.shown()), "%{keys} list"),
        hint(
            Keys::Any(shown![
                DOWN.alternate(1),
                UP.alternate(1),
                UP.alternate(0),
                DOWN.alternate(0)
            ]),
            "%{keys} move",
        ),
        hint(Keys::One(FOCUS_NEXT.shown()), "%{keys} cycle"),
        hint(Keys::One(ESCAPE.shown()), "%{keys} close"),
    ]
    .into_iter()
    .flatten()
    .collect()
}

pub(super) fn panel_keys(tenxer: bool) -> ReferenceKeys {
    let map = if tenxer {
        keys::Map::Tenxer
    } else {
        keys::Map::Default
    };
    let mut toggle = chords(REFERENCE, map);
    // Keep the US Shift+` chord only while `~` is still bound so non-Latin layouts close from
    // categories/results without reintroducing `~` after the user unbinds it.
    if toggle.contains(&Chord::new(ChordKey::Char('~'))) {
        let us_tilde = reference::tilde();
        if !toggle.contains(&us_tilde) {
            toggle.push(us_tilde);
        }
    }
    ReferenceKeys {
        toggle,
        categories: chords(REFERENCE_CATEGORIES, map),
        search: chords(REFERENCE_SEARCH, map),
        list: chords(REFERENCE_LIST, map),
    }
}

fn chords(command: Command, map: keys::Map) -> Vec<Chord> {
    Shown::Command(command)
        .bindings(map)
        .into_iter()
        .filter_map(chord)
        .collect()
}

pub(crate) fn chord(binding: Binding) -> Option<Chord> {
    let key = binding.key();
    let named = [
        (Key::Return, ChordKey::Enter),
        (Key::Tab, ChordKey::Tab),
        (Key::ISO_Left_Tab, ChordKey::Tab),
        (Key::Escape, ChordKey::Escape),
        (Key::BackSpace, ChordKey::Backspace),
        (Key::Delete, ChordKey::Delete),
        (Key::Insert, ChordKey::Insert),
        (Key::Home, ChordKey::Home),
        (Key::End, ChordKey::End),
        (Key::Page_Up, ChordKey::PageUp),
        (Key::Page_Down, ChordKey::PageDown),
        (Key::Left, ChordKey::Left),
        (Key::Right, ChordKey::Right),
        (Key::Up, ChordKey::Up),
        (Key::Down, ChordKey::Down),
        (Key::Menu, ChordKey::ContextMenu),
        (Key::Print, ChordKey::PrintScreen),
        (Key::Scroll_Lock, ChordKey::ScrollLock),
        (Key::Pause, ChordKey::Pause),
    ];
    let function = key
        .keysym()
        .checked_sub(Key::F1.keysym())
        .filter(|n| *n < 24);
    let chord_key = if let Some(n) = function {
        ChordKey::Function(u8::try_from(n + 1).ok()?)
    } else if let Some((_, named)) = named.iter().find(|(named, _)| *named == key) {
        *named
    } else {
        ChordKey::Char(key.to_unicode()?)
    };
    let modifiers = binding.modifiers();
    let held = [
        (Modifiers::CONTROL_MASK, ChordMod::Ctrl),
        (Modifiers::ALT_MASK, ChordMod::Alt),
        (Modifiers::SHIFT_MASK, ChordMod::Shift),
        (Modifiers::SUPER_MASK, ChordMod::Super),
    ];
    Some(
        held.into_iter()
            .filter(|(mask, _)| modifiers.contains(*mask))
            .fold(Chord::new(chord_key), |chord, (_, held)| chord.with(held)),
    )
}

#[cfg(test)]
mod tests;
