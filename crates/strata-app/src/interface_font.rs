// SPDX-License-Identifier: MIT

//! Which installed font families can draw the interface.
//!
//! Rune takes each character from the first family in the list that maps it, so a family
//! with no Latin letters at all (a Thai or emoji font) leaves them to the bundled font. A
//! family that maps only some of them breaks every word: Omarchy's logo font maps seven
//! lowercase letters to blank glyphs, and an interface set in it loses exactly those.
//!
//! Rune's `installed_families` does not report what a family maps, so this builds a second
//! font index beside Rune's. Replace it with Rune's own query once
//! <https://github.com/anomalyco/rune/issues/4538> provides one.

use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex, PoisonError},
};

use fontique::{Collection, CollectionOptions, SourceCache};
use strata_kit::typography::font_choices;

#[cfg(test)]
mod tests;

static VERDICTS: LazyLock<Mutex<HashMap<String, bool>>> = LazyLock::new(Mutex::default);

/// Reads the character maps of installed families without shaping text.
pub(crate) struct Probe {
    fonts: Collection,
    sources: SourceCache,
}

impl Probe {
    pub(crate) fn system() -> Self {
        Self::over(Collection::new(CollectionOptions {
            shared: false,
            system_fonts: true,
        }))
    }

    fn over(fonts: Collection) -> Self {
        Self {
            fonts,
            sources: SourceCache::default(),
        }
    }

    /// Whether text set in `family` stays whole: the family maps every ASCII letter or none
    /// of them. A family that is not installed or cannot be read passes, because Rune then
    /// draws the bundled font instead.
    pub(crate) fn draws_text(&mut self, family: &str) -> bool {
        self.keeps_words_whole(family).unwrap_or(true)
    }

    fn keeps_words_whole(&mut self, family: &str) -> Option<bool> {
        let family = self.fonts.family_by_name(family)?;
        let font = family.default_font().or_else(|| family.fonts().first())?;
        let data = font.load(Some(&mut self.sources))?;
        let glyphs = font.charmap_index().charmap(data.as_ref())?;
        let letters = ('a'..='z').chain('A'..='Z');
        let mapped = letters
            .clone()
            .filter(|&c| glyphs.map(c).is_some_and(|glyph| glyph != 0))
            .count();
        Some(mapped == 0 || mapped == letters.count())
    }

    /// The picker's choices among `families`: the ones that keep text whole.
    fn choices(&mut self, families: impl IntoIterator<Item = String>) -> Vec<String> {
        font_choices(
            families
                .into_iter()
                .filter(|family| self.draws_text(family)),
        )
    }
}

/// The installed families the interface font picker offers. Reads every family's font file,
/// so it belongs on a worker thread.
pub(crate) fn installed_choices() -> Vec<String> {
    let installed = rune::text::installed_families()
        .iter()
        .map(|family| family.name().to_owned());
    Probe::system().choices(installed)
}

/// Whether a saved `family` may become the interface font. Each family is probed once per
/// process.
pub(crate) fn usable(family: &str) -> bool {
    let mut verdicts = VERDICTS.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(&verdict) = verdicts.get(family) {
        return verdict;
    }
    let verdict = Probe::system().draws_text(family);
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
