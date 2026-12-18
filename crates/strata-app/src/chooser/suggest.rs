// SPDX-License-Identifier: MIT

//! The Name field's suggestions: the files and folders a typed name could become.

use std::path::{Path, PathBuf};

use glib::JoinHandle;
use rune::Tx;
use strata_components::suggestions::{Candidate, Command, Completion, CompletionQuery, Out};
use strata_core::model::Location;
use strata_desktop::keys::{
    KeyPress,
    bindings::{COMPLETE, DOWN, ENTER, PAGE_DOWN_KEY, PAGE_UP_KEY, UP},
};
use strata_fs::{adapters::probes, services::guess_content_type};
use strata_kit::icons::IconName;

use super::{
    path_input::{NameInput, active_local_folder, classify_name_input},
    source::{CompiledFilter, chooser_location_allowed},
    state,
};
use crate::{App, location::matched_bytes};

const MAX_SUGGESTIONS: usize = 50;
const MAX_SCANNED_ENTRIES: usize = 10_000;
/// How far Page Up and Page Down move the highlight.
const PAGE: i32 = 5;

/// The suggestions for the typed name, and the listing in flight for them.
#[derive(Default)]
pub(crate) struct NameSuggestions {
    model: Completion,
    listing: Option<JoinHandle<()>>,
}

impl NameSuggestions {
    pub(crate) fn model(&self) -> &Completion {
        &self.model
    }

    pub(crate) fn is_open(&self) -> bool {
        self.model.is_open()
    }

    /// Forgets the suggestions: the name was set for the user, not typed.
    pub(crate) fn clear(&mut self) {
        self.model.clear();
        self.stop();
    }

    /// Hides the list, which Down shows again. True when it was showing.
    pub(crate) fn dismiss(&mut self) -> bool {
        let open = self.model.is_open();
        self.model.dismiss();
        self.stop();
        open
    }

    fn stop(&mut self) {
        if let Some(listing) = self.listing.take() {
            listing.abort();
        }
    }
}

/// The folder to list for a typed name, and which of its children to offer.
struct Listing {
    folder: PathBuf,
    /// What the typed text holds before the name being typed: `sub/`, `~/`, or nothing.
    prepend: String,
    leaf: String,
    typed: String,
    include_hidden: bool,
    filter: Option<CompiledFilter>,
    root: Option<PathBuf>,
}

impl Listing {
    fn plan(app: &App, typed: &str) -> Option<Self> {
        // A URL's path is not a folder to list.
        if typed.is_empty() || typed.contains("://") {
            return None;
        }
        let base = active_local_folder(app);
        let (prepend, leaf) = typed
            .rfind('/')
            .map_or(("", typed), |at| typed.split_at(at + 1));
        let names_folder = if prepend.is_empty() { typed } else { prepend };
        let folder = match classify_name_input(names_folder, base.as_deref()) {
            Ok(NameInput::Basename) => base?,
            Ok(NameInput::LocalPath { path, .. }) if !prepend.is_empty() => path,
            _ => return None,
        };
        let root = app.browser.confined_to();
        if !chooser_location_allowed(root.as_deref(), &Location::local(&folder)) {
            return None;
        }
        Some(Self {
            folder,
            prepend: prepend.to_owned(),
            leaf: leaf.to_owned(),
            typed: typed.to_owned(),
            include_hidden: leaf.starts_with('.') || app.browser.preferences().show_hidden,
            filter: app
                .chooser
                .active
                .as_ref()
                .and_then(|active| active.selected_compiled_filter().cloned()),
            root,
        })
    }

    async fn candidates(self) -> Vec<Candidate> {
        if let Some(root) = &self.root
            && !probes::real_folder(&self.folder)
                .await
                .is_ok_and(|real| real.starts_with(root))
        {
            return Vec::new();
        }
        let children = probes::children(
            &self.folder,
            &self.leaf,
            self.include_hidden,
            MAX_SCANNED_ENTRIES,
        )
        .await;
        let mut candidates: Vec<Candidate> = children
            .into_iter()
            .filter(|child| child.folder || self.accepts(&child.name))
            .map(|child| self.candidate(&child))
            .collect();
        candidates.sort_by_cached_key(|candidate| candidate.label.to_lowercase());
        candidates.truncate(MAX_SUGGESTIONS);
        // The one name already typed in full has nothing left to suggest.
        if let [only] = candidates.as_slice()
            && only.replacement == self.typed
        {
            return Vec::new();
        }
        candidates
    }

    fn accepts(&self, file_name: &str) -> bool {
        self.filter.as_ref().is_none_or(|filter| {
            let (content_type, _) = guess_content_type(Path::new(file_name));
            filter.matches_file(file_name, &content_type)
        })
    }

    fn candidate(&self, child: &probes::Child) -> Candidate {
        let (label, icon) = if child.folder {
            (format!("{}/", child.name), IconName::Folder)
        } else {
            (child.name.clone(), IconName::File)
        };
        let matched = matched_bytes(&label, self.leaf.chars().count());
        Candidate::new(label.clone(), format!("{}{label}", self.prepend))
            .matched(matched)
            .icon(icon)
    }
}

/// The user changed the Name field's text.
pub(super) fn edited(app: &mut App) {
    let Some(active) = app.chooser.active.as_mut() else {
        return;
    };
    let text = active.name.text.clone();
    let query = active.suggestions.model.request(&text);
    list(app, query);
}

/// The Name field lost the keyboard.
pub(super) fn blurred(app: &mut App) {
    if let Some(active) = app.chooser.active.as_mut() {
        active.suggestions.dismiss();
    }
}

/// Lists the suggestions for `query`, and answers the model once they are in.
fn list(app: &mut App, query: CompletionQuery) {
    let listing = Listing::plan(app, &query.text);
    let later = app.chooser.later.clone();
    let Some(active) = app.chooser.active.as_mut() else {
        return;
    };
    active.suggestions.stop();
    let generation = query.generation;
    let Some(listing) = listing else {
        arrived(app, generation, Vec::new());
        return;
    };
    let task = glib::MainContext::default().spawn_local(async move {
        let candidates = listing.candidates().await;
        later.then(move |app: &mut App, _: &mut Tx| {
            arrived(app, generation, candidates);
            true
        });
    });
    active.suggestions.listing = Some(task);
}

fn arrived(app: &mut App, generation: u64, candidates: Vec<Candidate>) {
    let Some(active) = app.chooser.active.as_mut() else {
        return;
    };
    let text = active.name.text.clone();
    if let Some(out) = active
        .suggestions
        .model
        .arrive(generation, candidates, &text)
    {
        apply(app, out);
    }
}

/// What the model asks of the field: a name to hold, a listing to drop, one to start.
fn apply(app: &mut App, out: Out) {
    let Some(active) = app.chooser.active.as_mut() else {
        return;
    };
    if out.cancelled {
        active.suggestions.stop();
    }
    let mut query = out.queries.into_iter().next_back();
    if let Some(text) = out.text {
        active.name.replace_text(text.clone());
        active.name.set_caret(text.len());
        // A folder taken goes on to what it holds.
        if query.is_none() && text.ends_with('/') {
            query = Some(active.suggestions.model.request(&text));
        }
        state::name_changed(app);
    }
    if let Some(query) = query {
        list(app, query);
    }
}

/// A press on suggestion `index`: the field takes its name.
pub(super) fn choose(app: &mut App, index: usize, _: &mut Tx) {
    let Some(active) = app.chooser.active.as_mut() else {
        return;
    };
    if let Some(out) = active.suggestions.model.choose(index) {
        apply(app, out);
    }
}

fn command(app: &App, press: &KeyPress) -> Option<Command> {
    let active = app.chooser.active.as_ref()?;
    let model = &active.suggestions.model;
    let open = model.is_open();
    if press.is(ENTER) {
        Some(Command::Activate)
    } else if press.is(COMPLETE) {
        (open || model.is_pending()).then_some(Command::Complete)
    } else if press.is(DOWN) {
        (open || !active.name.text.is_empty()).then_some(Command::Down)
    } else if press.is(UP) {
        open.then_some(Command::Step(-1))
    } else if press.is(PAGE_DOWN_KEY) {
        open.then_some(Command::Step(PAGE))
    } else if press.is(PAGE_UP_KEY) {
        open.then_some(Command::Step(-PAGE))
    } else {
        None
    }
}

/// A key in the Name field, before the field and the chooser's own keys. True takes it.
pub(super) fn key(app: &mut App, press: &KeyPress, tx: &Tx) -> bool {
    let Some(command) = command(app, press) else {
        return false;
    };
    // A held Enter takes no suggestion: the chooser ignores it as it does for accepting.
    if command == Command::Activate && tx.key_repeat() {
        return false;
    }
    let Some(active) = app.chooser.active.as_mut() else {
        return false;
    };
    let text = active.name.text.clone();
    let (out, proceeds) = active.suggestions.model.press(command, true, &text);
    apply(app, out);
    !proceeds
}
