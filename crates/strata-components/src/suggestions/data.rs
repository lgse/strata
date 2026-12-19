// SPDX-License-Identifier: MIT

use std::ops::Range;

use strata_kit::icons::IconName;

#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Candidate {
    /// What the row shows: `Documents/`.
    pub label: String,
    pub matched: Vec<Range<usize>>,
    /// The entry's text once the suggestion is taken: `~/Documents/`.
    pub replacement: String,
    pub hint: String,
    /// Its icon.
    pub icon: IconName,
}

impl Candidate {
    /// A folder suggestion shown as `label`, completing to `replacement`.
    pub fn new(label: impl Into<String>, replacement: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            matched: Vec::new(),
            replacement: replacement.into(),
            hint: String::new(),
            icon: IconName::Folder,
        }
    }

    /// The same suggestion, with `ranges` of its label matched.
    pub fn matched(mut self, ranges: impl IntoIterator<Item = Range<usize>>) -> Self {
        self.matched = ranges.into_iter().collect();
        self
    }

    /// The same suggestion, with its parent folder `hint`.
    pub fn hint(mut self, hint: impl Into<String>) -> Self {
        self.hint = hint.into();
        self
    }

    /// The same suggestion, with `icon`.
    pub fn icon(mut self, icon: IconName) -> Self {
        self.icon = icon;
        self
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CompletionQuery {
    pub generation: u64,
    pub text: String,
}

/// The host's answer to a [`CompletionQuery`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Completions {
    pub generation: u64,
    pub candidates: Vec<Candidate>,
}

impl Completions {
    pub fn new(generation: u64, candidates: Vec<Candidate>) -> Self {
        Self {
            generation,
            candidates,
        }
    }
}
