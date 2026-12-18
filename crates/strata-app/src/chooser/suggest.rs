// SPDX-License-Identifier: MIT

//! The Name field's suggestions: the files and folders a typed name could become.

use std::path::{Path, PathBuf};

use glib::JoinHandle;
use rune::{TextEdit, Tx};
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
    state::{self, ActiveChooser, active_folder},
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
    /// The text before the caret that was last asked about.
    typed: String,
    /// The folder last asked about.
    folder: Option<PathBuf>,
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

/// What a name's suggestions complete: the text before the caret, or before the selection
/// that typing replaces. A Save's suggested name starts with its stem selected.
fn typed(name: &TextEdit) -> &str {
    &name.text[..name.range().0]
}

/// The folder a bare name is read in, as accepting it reads it: a Save lands in the selected
/// folder, an Open looks in the shown one.
fn bare_name_folder(app: &App) -> Option<PathBuf> {
    if app.chooser.is_save() {
        return active_folder(app).ok();
    }
    active_local_folder(app).or_else(|| active_folder(app).ok())
}

/// The folder to list for a typed name, and which of its children to offer.
struct Listing {
    folder: PathBuf,
    /// The folder a typed path starts from.
    base: Option<PathBuf>,
    /// What the typed text holds before the name being typed: `sub/`, `~/`, or nothing.
    prepend: String,
    leaf: String,
    /// The whole name, caret or not.
    name: String,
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
        let active = app.chooser.active.as_ref()?;
        let base = active_local_folder(app);
        let (prepend, leaf) = typed
            .rfind('/')
            .map_or(("", typed), |at| typed.split_at(at + 1));
        let names_folder = if prepend.is_empty() { typed } else { prepend };
        let folder = match classify_name_input(names_folder, base.as_deref()) {
            Ok(NameInput::Basename) => bare_name_folder(app)?,
            Ok(NameInput::LocalPath { path, .. }) if !prepend.is_empty() => path,
            _ => return None,
        };
        let root = app.browser.confined_to();
        if !chooser_location_allowed(root.as_deref(), &Location::local(&folder)) {
            return None;
        }
        Some(Self {
            folder,
            base,
            prepend: prepend.to_owned(),
            leaf: leaf.to_owned(),
            name: active.name.text.clone(),
            include_hidden: leaf.starts_with('.') || app.browser.preferences().show_hidden,
            filter: active.selected_compiled_filter().cloned(),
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
            .iter()
            .filter(|child| child.folder || self.accepts(&child.name))
            .filter_map(|child| self.candidate(child))
            .collect();
        candidates.sort_by_cached_key(|candidate| candidate.label.to_lowercase());
        let candidates = capped(candidates);
        // The one name already there in full has nothing left to suggest.
        if let [only] = candidates.as_slice()
            && only.replacement == self.name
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

    /// The suggestion for `child`, unless accepting its text would name something else: a
    /// name is read as a shell word once it holds quoting, and a folder under a Save's
    /// selected folder is read from the shown one.
    fn candidate(&self, child: &probes::Child) -> Option<Candidate> {
        let (label, icon) = if child.folder {
            (format!("{}/", child.name), IconName::Folder)
        } else {
            (child.name.clone(), IconName::File)
        };
        let replacement = format!("{}{label}", self.prepend);
        let lands = match classify_name_input(&replacement, self.base.as_deref()) {
            Ok(NameInput::Basename) => true,
            Ok(NameInput::LocalPath { path, .. }) => path == self.folder.join(&child.name),
            _ => false,
        };
        let matched = matched_bytes(&label, self.leaf.chars().count());
        lands.then(|| {
            Candidate::new(label, replacement)
                .matched(matched)
                .icon(icon)
        })
    }
}

/// At most `MAX_SUGGESTIONS` of the sorted `candidates`. The first and the last in byte order
/// stay among them: Tab completes as far as those two agree, which is as far as all do.
fn capped(candidates: Vec<Candidate>) -> Vec<Candidate> {
    if candidates.len() <= MAX_SUGGESTIONS {
        return candidates;
    }
    let by_text =
        |a: &usize, b: &usize| candidates[*a].replacement.cmp(&candidates[*b].replacement);
    let all = 0..candidates.len();
    let ends = [all.clone().min_by(by_text), all.max_by(by_text)];
    let mut keep: Vec<usize> = (0..MAX_SUGGESTIONS - ends.len())
        .chain(ends.into_iter().flatten())
        .collect();
    keep.sort_unstable();
    keep.dedup();
    let mut keep = keep.into_iter().peekable();
    candidates
        .into_iter()
        .enumerate()
        .filter_map(|(i, candidate)| keep.next_if_eq(&i).map(|_| candidate))
        .collect()
}

/// The user changed the Name field's text.
pub(super) fn edited(app: &mut App) {
    let Some(active) = app.chooser.active.as_mut() else {
        return;
    };
    let query = active.suggestions.model.request(typed(&active.name));
    list(app, query);
}

/// The caret moved: suggestions for other text go away.
pub(super) fn caret_moved(app: &mut App) {
    if let Some(active) = app.chooser.active.as_mut()
        && active.suggestions.typed != typed(&active.name)
    {
        active.suggestions.dismiss();
    }
}

/// The Name field lost the keyboard.
pub(super) fn blurred(app: &mut App) {
    if let Some(active) = app.chooser.active.as_mut() {
        active.suggestions.dismiss();
    }
}

/// The folder shown or selected changed: suggestions listed from another folder go away.
/// True when they did.
pub(super) fn moved(app: &mut App) -> bool {
    let Some(suggestions) = app
        .chooser
        .active
        .as_ref()
        .map(|active| &active.suggestions)
    else {
        return false;
    };
    if !suggestions.is_open() && !suggestions.model.is_pending() {
        return false;
    }
    let folder = Listing::plan(app, &suggestions.typed).map(|listing| listing.folder);
    if folder == suggestions.folder {
        return false;
    }
    blurred(app);
    true
}

/// Lists the suggestions for `query`, and answers the model once they are in.
fn list(app: &mut App, query: CompletionQuery) {
    let listing = Listing::plan(app, &query.text);
    let later = app.chooser.later.clone();
    let Some(active) = app.chooser.active.as_mut() else {
        return;
    };
    let suggestions = &mut active.suggestions;
    suggestions.stop();
    suggestions.folder = listing.as_ref().map(|listing| listing.folder.clone());
    suggestions.typed = query.text;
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
    suggestions.listing = Some(task);
}

fn arrived(app: &mut App, generation: u64, candidates: Vec<Candidate>) {
    let Some(active) = app.chooser.active.as_mut() else {
        return;
    };
    let model = &mut active.suggestions.model;
    if let Some(out) = model.arrive(generation, candidates, typed(&active.name)) {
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
    if let Some(completed) = out.text {
        if fill(active, &completed) && query.is_none() {
            query = Some(active.suggestions.model.request(&completed));
        }
        state::name_changed(app);
    }
    if let Some(query) = query {
        list(app, query);
    }
}

/// Puts `completed` in the field. A suggestion taken replaces the name; a completion as far as
/// the suggestions agree replaces what was typed and keeps what follows the caret, such as a
/// suggested name's extension. True when the field has more to be suggested for.
fn fill(active: &mut ActiveChooser, completed: &str) -> bool {
    let suggestions = active.suggestions.model.shown();
    let taken = suggestions
        .iter()
        .any(|candidate| candidate.replacement == completed);
    let rest = if taken {
        ""
    } else {
        &active.name.text[active.name.range().1..]
    };
    let text = format!("{completed}{rest}");
    active.name.replace_text(text);
    active.name.set_caret(completed.len());
    !taken || completed.ends_with('/')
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

fn command(active: &ActiveChooser, press: &KeyPress) -> Option<Command> {
    let open = active.suggestions.is_open();
    if press.is(DOWN) {
        return (open || !typed(&active.name).is_empty()).then_some(Command::Down);
    }
    if open { shown_command(press) } else { None }
}

/// What a key does while the list shows.
fn shown_command(press: &KeyPress) -> Option<Command> {
    if press.is(ENTER) {
        Some(Command::Activate)
    } else if press.is(COMPLETE) {
        Some(Command::Complete)
    } else if press.is(UP) {
        Some(Command::Step(-1))
    } else if press.is(PAGE_DOWN_KEY) {
        Some(Command::Step(PAGE))
    } else if press.is(PAGE_UP_KEY) {
        Some(Command::Step(-PAGE))
    } else {
        None
    }
}

/// A key in the Name field, before the field and the chooser's own keys. True takes it.
pub(super) fn key(app: &mut App, press: &KeyPress, tx: &Tx) -> bool {
    let Some(active) = app.chooser.active.as_mut() else {
        return false;
    };
    let Some(command) = command(active, press) else {
        return false;
    };
    if command == Command::Activate {
        // A held Enter takes no suggestion: the chooser ignores it as it does for accepting.
        if tx.key_repeat() {
            return false;
        }
        // Enter waits for no listing: it accepts what is typed, as it would with no list.
        if active.suggestions.model.is_pending() {
            active.suggestions.dismiss();
            return false;
        }
    }
    let model = &mut active.suggestions.model;
    let (out, proceeds) = model.press(command, true, typed(&active.name));
    apply(app, out);
    !proceeds
}
