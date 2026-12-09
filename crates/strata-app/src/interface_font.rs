// SPDX-License-Identifier: MIT

//! Which installed font families can draw the interface.
//!
//! Rune takes each character from the first family in the list that maps it, so a family
//! with no Latin letters at all (a Thai or emoji font) leaves them to the bundled font. A
//! family that maps only some of them breaks every word: Omarchy's logo font maps seven
//! lowercase letters to blank glyphs, and an interface set in it loses exactly those.

use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex, PoisonError},
};

use strata_kit::typography::font_choices;

#[cfg(test)]
mod tests;

static VERDICTS: LazyLock<Mutex<HashMap<String, bool>>> = LazyLock::new(Mutex::default);

/// The ASCII letters, lowercase then uppercase.
const LETTERS: [char; 52] = {
    let mut letters = ['\0'; 52];
    let mut i = 0;
    while i < 26 {
        letters[i] = (b'a' + i as u8) as char;
        letters[26 + i] = (b'A' + i as u8) as char;
        i += 1;
    }
    letters
};

/// How many of [`LETTERS`] the installed `family` maps, or `None` when Rune cannot read it.
fn installed_coverage(family: &str) -> Option<usize> {
    rune::text::family_coverage(family, &LETTERS)
}

/// Whether text set in a family that maps `mapped` of [`LETTERS`] stays whole: it maps every
/// letter or none of them. A family that is not installed or cannot be read (`None`) passes,
/// because Rune then draws the bundled font instead.
fn keeps_words_whole(mapped: Option<usize>) -> bool {
    mapped.is_none_or(|mapped| mapped == 0 || mapped == LETTERS.len())
}

/// The picker's choices among `families`: the ones that keep text whole.
fn choices(
    families: impl IntoIterator<Item = String>,
    coverage: impl Fn(&str) -> Option<usize>,
) -> Vec<String> {
    font_choices(
        families
            .into_iter()
            .filter(|family| keeps_words_whole(coverage(family))),
    )
}

/// The installed families the interface font picker offers. Reads every family's font file,
/// so it belongs on a worker thread.
pub(crate) fn installed_choices() -> Vec<String> {
    let installed = rune::text::installed_families()
        .iter()
        .map(|family| family.name().to_owned());
    choices(installed, installed_coverage)
}

/// Whether a saved `family` may become the interface font. Each family is checked once per
/// process.
pub(crate) fn usable(family: &str) -> bool {
    let mut verdicts = VERDICTS.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(&verdict) = verdicts.get(family) {
        return verdict;
    }
    let verdict = keeps_words_whole(installed_coverage(family));
    verdicts.insert(family.to_owned(), verdict);
    verdict
}

#[cfg(test)]
pub(crate) fn set_usable(family: &str, verdict: bool) {
    VERDICTS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .insert(family.to_owned(), verdict);
}
