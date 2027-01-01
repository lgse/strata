// SPDX-License-Identifier: MIT

use std::fmt;

use strata_components::location_bar::LocationLabels;
use strata_core::i18n::tr;
use strata_desktop::keys::{
    self, Keys,
    bindings::{ENTER, ESCAPE, LOCATION},
};

pub(super) fn current() -> LocationLabels {
    LocationLabels {
        bar: String::new(),
        crumbs: String::new(),
        new_tab: tr("Open in New Tab"),
        new_window: tr("Open in New Window"),
        entry: with_keys(
            "Location (%{keys})",
            Some("Location"),
            Keys::One(LOCATION.shown()),
        ),
        placeholder: tr("Enter a path or URI…"),
        navigate: with_keys(
            "Navigate (%{keys})",
            Some("Navigate"),
            Keys::One(ENTER.shown()),
        ),
        cancel: with_keys(
            "Cancel (%{keys})",
            Some("Cancel"),
            Keys::One(ESCAPE.shown()),
        ),
        copy: tr("Copy path"),
        copied: tr("Path copied"),
        suggestions: String::new(),
    }
}

pub(crate) fn with_keys(message: &str, keyless: Option<&str>, keys: Keys) -> String {
    let label = keys::label(&keys);
    if let Some(keyless) = keyless.filter(|_| label.is_empty()) {
        return tr(keyless);
    }
    rust_i18n::t!(message, keys = label).into_owned()
}

/// The shortcut for the address bar, which works without network discovery, and the words
/// around it.
pub(crate) struct AddressHint {
    pub(crate) before: String,
    pub(crate) keys: String,
    pub(crate) after: String,
}

impl fmt::Display for AddressHint {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}{}{}", self.before, self.keys, self.after)
    }
}

pub(crate) fn address_hint() -> Option<AddressHint> {
    const KEYS: &str = "\u{0}";
    let keys = keys::label(&Keys::One(LOCATION.shown()));
    let hint = rust_i18n::t!("Press %{keys} to enter an address instead.", keys = KEYS);
    let (before, after) = hint.split_once(KEYS).filter(|_| !keys.is_empty())?;
    Some(AddressHint {
        before: before.to_owned(),
        keys,
        after: after.to_owned(),
    })
}

pub(crate) fn with_address_hint(message: &str) -> String {
    match address_hint() {
        Some(hint) => format!("{message}\n{hint}"),
        None => message.to_owned(),
    }
}
