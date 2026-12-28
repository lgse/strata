// SPDX-License-Identifier: MIT

use std::collections::HashSet;

use rune::{AppHandle, El, Tx, WindowHandle};
use strata_components::{collection::element::RowMarks, contract::EntryId};
use strata_core::model::{FileEntry, Location};
use strata_desktop::keys::{
    Modifiers,
    bindings::{COPY, COPY_PATH, CUT},
};
use strata_platform::clipboard::{
    self as platform, Change, Clipboard as PlatformClipboard, Content, CopyId, CopyState, Error,
    Files, Limits, Lost, Offered, Selection,
};

/// Supported raster image clipboard formats, PNG first to avoid re-encoding.
const IMAGE_MIMES: [&str; 5] = [
    "image/png",
    "image/jpeg",
    "image/webp",
    "image/bmp",
    "image/gif",
];

use crate::{
    App,
    commands::{Action, Call, Keys, On, Outcome, Stage},
    filter, menus, shell,
    slots::{Frame, Ids, Part, Place, Scope, Setup},
};

mod matching;
pub(crate) mod paths;
mod peers;
mod probe;
#[cfg(test)]
mod tests;

#[cfg(test)]
use matching::LocationSet;
use matching::same_locations;
use probe::{OFFER_PROBE_MIMES, OfferProbe};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
enum Fallback {
    #[default]
    Empty,
    Files(Files),
    #[cfg(test)]
    Image(Vec<u8>),
    Text(String),
}

pub(crate) struct Clipboard {
    ids: Ids,
    _peer: peers::Peer,
    handle: PlatformClipboard<App>,
    owned: Option<CopyId>,
    has_files: bool,
    has_image: bool,
    probe: OfferProbe,
    fallback: Fallback,
    copied_ids: HashSet<EntryId>,
    cut_ids: HashSet<EntryId>,
}

fn nothing(_: &App, _: &mut Frame<'_, App>) -> Option<El> {
    None
}

impl Part for Clipboard {
    const PLACE: Place<App> = Place::Overlays(nothing);
    const SCOPE: Scope = Scope::Window;

    fn new(setup: &Setup<'_>) -> Self {
        let ids = setup.ids.clone();
        let (copied_ids, cut_ids, fallback_files) = peers::snapshot_for(&ids);
        let has_files = fallback_files.is_some();
        let fallback = fallback_files.map_or(Fallback::Empty, Fallback::Files);
        Self {
            ids,
            _peer: peers::Peer::join(setup.later),
            handle: PlatformClipboard::new().on_change(changed),
            owned: None,
            has_files,
            has_image: false,
            probe: OfferProbe::default(),
            fallback,
            copied_ids,
            cut_ids,
        }
    }

    const COMMANDS: &'static [Action<App>] = &[
        Action::new("copy", copied).command(COPY).keys(&[Keys::at(
            Stage::FileCommands,
            &[COPY.ignoring(Modifiers::empty())],
        )
        .when(|_, at| !at.text() && !at.beside_files())]),
        Action::new("cut", cut).command(CUT).keys(&[Keys::at(
            Stage::FileCommands,
            &[CUT.ignoring(Modifiers::empty())],
        )
        .when(|_, at| !at.text() && !at.beside_files())]),
        Action::new("copy-path", copy_path)
            .command(COPY_PATH)
            .keys(&[Keys::at(
                Stage::ItemNavigation,
                &[COPY_PATH.ignoring(Modifiers::empty())],
            )
            .when(|app, at| {
                !at.text()
                    && !at.within(crate::shelf::PART)
                    && filter::targets::selected(app).is_none()
            })]),
        Action::new("copy-paths", copy_path).command(COPY_PATH),
        Action::new("copy-name", copy_name),
        Action::new("copy-names", copy_name),
    ];
}

impl Clipboard {
    pub(crate) fn collect_ids(&self, out: &mut impl Extend<EntryId>) {
        out.extend(self.copied_ids.iter().copied());
        out.extend(self.cut_ids.iter().copied());
    }

    fn sync_marks_from_shared(&mut self) -> bool {
        let (copied_ids, cut_ids, fallback_files) = peers::snapshot_for(&self.ids);
        let mut changed = false;
        if self.copied_ids != copied_ids {
            self.copied_ids = copied_ids;
            changed = true;
        }
        if self.cut_ids != cut_ids {
            self.cut_ids = cut_ids;
            changed = true;
        }
        changed |= self.sync_fallback_files(fallback_files);
        changed
    }

    fn sync_fallback_files(&mut self, fallback_files: Option<Files>) -> bool {
        let mut changed = false;
        if let Some(files) = fallback_files {
            if !matches!(&self.fallback, Fallback::Files(current) if current == &files) {
                self.fallback = Fallback::Files(files);
                changed = true;
            }
            if !self.has_files || self.has_image {
                self.has_files = true;
                self.has_image = false;
                self.bump_revision();
                changed = true;
            }
        } else if matches!(self.fallback, Fallback::Files(_)) {
            self.fallback = Fallback::Empty;
            self.has_files = false;
            self.has_image = false;
            self.bump_revision();
            changed = true;
        }
        changed
    }

    fn apply_clear_offer(&mut self, copy: Option<CopyId>, cleared_platform: bool) -> bool {
        let mut changed = self.sync_marks_from_shared();
        if copy.is_some() && self.owned == copy {
            self.owned = None;
            changed = true;
        }
        let external_now = self
            .offered_clipboard()
            .is_some_and(|offer| offer.ours.is_none());
        if cleared_platform && peers::active_copy().is_none() && !external_now {
            if self.has_files || self.has_image {
                self.has_files = false;
                self.has_image = false;
                changed = true;
            }
            self.bump_revision();
        }
        changed
    }

    fn set_marks(&mut self, copied: Vec<Location>, cut: Vec<Location>) {
        peers::set_marks(self.owned, copied, cut);
        let _ = self.sync_marks_from_shared();
        peers::broadcast_marks(Some(&self._peer));
    }

    fn bump_revision(&mut self) -> u64 {
        self.probe.bump_revision()
    }

    fn forget_owned_local(&mut self) -> u64 {
        self.owned = None;
        self.copied_ids.clear();
        self.cut_ids.clear();
        if matches!(self.fallback, Fallback::Files(_)) {
            self.fallback = Fallback::Empty;
        }
        self.has_files = false;
        self.has_image = false;
        self.bump_revision()
    }

    fn offered_clipboard(&self) -> Option<Offered> {
        #[cfg(test)]
        if let Some(mock) = peers::mock_offered() {
            return mock;
        }
        self.handle.offered(Selection::Clipboard)
    }

    fn copy_state(&self, copy_id: CopyId) -> Option<CopyState> {
        #[cfg(test)]
        if let Some(state) = peers::mock_state(copy_id) {
            return Some(state);
        }
        self.handle.state(copy_id)
    }

    fn owns_active_offer(&self, copy_id: CopyId) -> bool {
        match self.offered_clipboard() {
            Some(offer) => offer.ours == Some(copy_id),
            None => matches!(
                self.copy_state(copy_id),
                Some(CopyState::Pending | CopyState::Holding)
            ),
        }
    }

    /// Whether another window of this process holds files or an image on the clipboard.
    fn another_window_offer(&self) -> Option<(bool, bool)> {
        let offer = self.offered_clipboard()?;
        offer.ours.filter(|copy| Some(*copy) != self.owned)?;
        Some((Files::offered(&offer.mimes), offers_image(&offer.mimes)))
    }

    fn sync_another_window_offer(&mut self) {
        let (files, image) = self.another_window_offer().unwrap_or((false, false));
        self.has_files = files;
        self.has_image = image;
    }

    #[cfg(test)]
    fn apply_offered_read(&mut self, revision: u64, has_files: bool) {
        if self.probe.apply_result(revision) {
            self.has_files = has_files;
        }
    }

    fn write_files(&mut self, locations: &[Location], cut: bool) -> bool {
        let Some((files, text)) = paths::files_for_locations(locations, cut) else {
            return false;
        };
        let content = files.add_to(Content::new().text(&text));
        match self.handle.copy(Selection::Clipboard, content) {
            Ok(copy_id) => {
                peers::set_active_offer(Some(copy_id), None);
                self.owned = Some(copy_id);
                self.fallback = Fallback::Empty;
                self.has_files = true;
                self.has_image = false;
                self.bump_revision();
                true
            }
            Err(Error::NotAttached) => {
                peers::set_active_offer(None, Some(files.clone()));
                self.owned = None;
                self.fallback = Fallback::Files(files);
                self.has_files = true;
                self.has_image = false;
                self.bump_revision();
                true
            }
            Err(error) => {
                tracing::warn!(%error, "unable to write files to the clipboard");
                false
            }
        }
    }

    fn finish_cleared_offer(&mut self, copy: Option<CopyId>, had_fallback_files: bool) {
        let cleared_platform =
            copy.is_some_and(|copy_id| self.handle.clear(copy_id).unwrap_or(false));
        if copy.is_some() && self.owned == copy {
            self.owned = None;
        }
        let _ = self.sync_marks_from_shared();
        if cleared_platform || had_fallback_files {
            self.has_files = false;
            self.has_image = false;
            self.bump_revision();
        }
        peers::broadcast_clear_offer(Some(&self._peer), copy, cleared_platform);
    }

    fn rewrite_cut_offer(
        &mut self,
        previous_copy: Option<CopyId>,
        had_fallback_files: bool,
        remaining: &[Location],
    ) {
        if let Some(copy_id) = previous_copy {
            if self.owns_active_offer(copy_id) {
                let _ = self.write_files(remaining, true);
            } else {
                peers::clear_shared_marks();
            }
        } else if had_fallback_files {
            let _ = self.write_files(remaining, true);
        }
        let _ = self.sync_marks_from_shared();
        peers::broadcast_marks(Some(&self._peer));
    }

    pub(crate) fn write_text(&mut self, text: &str) {
        let cleared = peers::clear_shared_marks();
        let _ = self.sync_marks_from_shared();
        match self
            .handle
            .copy(Selection::Clipboard, Content::new().text(text))
        {
            Ok(copy_id) => {
                self.owned = Some(copy_id);
                self.fallback = Fallback::Empty;
                self.has_files = false;
                self.has_image = false;
                self.bump_revision();
            }
            Err(Error::NotAttached) => {
                self.owned = None;
                self.fallback = Fallback::Text(text.to_owned());
                self.has_files = false;
                self.has_image = false;
                self.bump_revision();
            }
            Err(error) => tracing::warn!(%error, "unable to write text to the clipboard"),
        }
        if cleared {
            peers::broadcast_marks(Some(&self._peer));
        }
    }
}

/// Binds the windowed host's `PlatformClipboard` handle to `app` before `on_window` attaches it.
pub(crate) fn bind(app: &mut App, handle: PlatformClipboard<App>) {
    app.clipboard.handle = handle;
}

/// Attaches `handle` to `window` on the windowed host.
pub(crate) fn attach(handle: &PlatformClipboard<App>, window: &WindowHandle, app: &AppHandle<App>) {
    if let Err(error) = handle.attach(window, app) {
        tracing::warn!(%error, "unable to attach the system clipboard");
    }
}

/// Detaches `app`'s window handle from the system clipboard hub.
pub(crate) fn detach(app: &mut App) {
    app.clipboard.handle.detach();
}

/// Tears down the clipboard and X11 hand-off before the event loop ends.
pub(crate) fn shutdown() {
    peers::clear_all();
    if let Err(error) = platform::shutdown() {
        tracing::warn!(%error, "unable to shut down the clipboard");
    }
}

fn offers_image(mimes: &[String]) -> bool {
    mimes.iter().any(|mime| {
        IMAGE_MIMES
            .iter()
            .any(|wanted| mime.eq_ignore_ascii_case(wanted))
    })
}

fn owns_current_shared_offer(app: &App) -> bool {
    peers::active_copy().is_some_and(|copy_id| app.clipboard.owns_active_offer(copy_id))
}

fn resync_active_shared_offer(app: &mut App) {
    app.clipboard.bump_revision();
    if app.clipboard.owned != peers::active_copy() {
        app.clipboard.sync_another_window_offer();
    }
    let _ = app.clipboard.sync_marks_from_shared();
}

/// Handles selection ownership and offer notifications from `strata_platform::clipboard`.
pub(crate) fn changed(app: &mut App, change: &Change, _: &mut Tx) {
    match change {
        Change::Offered {
            selection: Selection::Clipboard,
            mimes,
        } => {
            if owns_current_shared_offer(app) {
                resync_active_shared_offer(app);
                return;
            }
            if peers::clear_shared_marks() {
                peers::broadcast_marks(Some(&app.clipboard._peer));
            }
            let revision = app.clipboard.forget_owned_local();
            app.clipboard.has_image = offers_image(mimes);
            if app.clipboard.probe.note_external_offer(mimes) {
                probe::start(&mut app.clipboard, revision, &OFFER_PROBE_MIMES);
            }
        }
        Change::Emptied {
            selection: Selection::Clipboard,
        } => {
            if owns_current_shared_offer(app) {
                resync_active_shared_offer(app);
                return;
            }
            if peers::clear_shared_marks() {
                peers::broadcast_marks(Some(&app.clipboard._peer));
            }
            app.clipboard.forget_owned_local();
            app.clipboard.probe.note_offer_change();
        }
        Change::Lost {
            selection: Selection::Clipboard,
            copy,
            why,
        } => {
            if peers::clear_if_copy(*copy) {
                peers::broadcast_marks(Some(&app.clipboard._peer));
            }
            if app.clipboard.owned == Some(*copy) {
                app.clipboard.forget_owned_local();
                app.clipboard.sync_another_window_offer();
            } else if matches!(why, Lost::Cleared | Lost::Refused | Lost::Failed) {
                app.clipboard.bump_revision();
                app.clipboard.sync_another_window_offer();
            }
            let _ = app.clipboard.sync_marks_from_shared();
        }
        // A copy made in another window of this process is never `Offered`.
        Change::Holding {
            selection: Selection::Clipboard,
            copy,
        } if app.clipboard.owned != Some(*copy) => {
            app.clipboard.bump_revision();
            if let Some((files, image)) = app.clipboard.another_window_offer() {
                app.clipboard.has_files = files;
                app.clipboard.has_image = image;
            }
            let _ = app.clipboard.sync_marks_from_shared();
        }
        _ => {}
    }
}

#[cfg(any(test, feature = "qa"))]
pub(crate) fn offer_serial(app: &App) -> u64 {
    app.clipboard.probe.offer_serial()
}

#[cfg(any(test, feature = "qa"))]
pub(crate) fn settled_since(app: &App, before: u64) -> bool {
    app.clipboard.probe.settled_since(before)
}

/// Whether the clipboard currently holds file URIs.
pub(crate) fn has_files(app: &App) -> bool {
    app.clipboard.has_files
}

/// Whether the clipboard currently offers a supported raster image.
pub(crate) fn has_image(app: &App) -> bool {
    app.clipboard.has_image
}

#[cfg(test)]
pub(crate) fn fallback_text(app: &App) -> Option<&str> {
    match &app.clipboard.fallback {
        Fallback::Text(text) => Some(text.as_str()),
        Fallback::Empty | Fallback::Files(_) | Fallback::Image(_) => None,
    }
}

#[cfg(test)]
pub(crate) fn write_test_files(app: &mut App, locations: &[Location]) {
    if app.clipboard.write_files(locations, false) {
        app.clipboard.set_marks(Vec::new(), Vec::new());
    }
}

#[cfg(test)]
pub(crate) fn write_test_image(app: &mut App, bytes: Vec<u8>) {
    let cleared = peers::clear_shared_marks();
    let _ = app.clipboard.sync_marks_from_shared();
    app.clipboard.owned = None;
    app.clipboard.fallback = Fallback::Image(bytes);
    app.clipboard.has_files = false;
    app.clipboard.has_image = true;
    app.clipboard.bump_revision();
    if cleared {
        peers::broadcast_marks(Some(&app.clipboard._peer));
    }
}

/// Whether Paste should be enabled for `location`.
pub(crate) fn may_paste(app: &App, location: &Location) -> bool {
    !paths::is_trash(location)
        && !location.is_recent_location()
        && !crate::remote_status::is_location_disconnected(app, location)
        && !crate::write_access::read_only(app, location)
        && (has_files(app) || (has_image(app) && location.native_path().is_some()))
}

/// Copy and cut marks for entry `id`.
#[cfg(test)]
pub(crate) fn marks(app: &App, id: EntryId) -> RowMarks {
    with_marks(app, id, RowMarks::default())
}

/// Adds copy and cut marks for entry `id` onto `marks`.
pub(crate) fn with_marks(app: &App, id: EntryId, mut marks: RowMarks) -> RowMarks {
    marks.cut = app.clipboard.cut_ids.contains(&id);
    marks.copied = !marks.cut && app.clipboard.copied_ids.contains(&id);
    marks
}

/// Whether `sources` matches the process-wide active cut selection.
pub(crate) fn is_cut_match(_app: &App, sources: &[Location]) -> bool {
    peers::is_cut_match(sources)
}

fn retain_untransferred(cut: &mut Vec<Location>, transferred: &matching::LocationSet<'_>) {
    cut.retain(|location| !transferred.contains(location));
}

fn reconcile_cut_transfer(app: &mut App, transferred: &[Location]) -> bool {
    if transferred.is_empty() {
        return false;
    }
    let Some(update) = peers::reconcile_cut(transferred) else {
        return app.clipboard.sync_marks_from_shared();
    };
    if update.remaining.is_empty() {
        app.clipboard
            .finish_cleared_offer(update.previous_copy, update.had_fallback_files);
    } else {
        app.clipboard.rewrite_cut_offer(
            update.previous_copy,
            update.had_fallback_files,
            &update.remaining,
        );
    }
    true
}

/// Consumes moved cut items on this window and across sibling windows after a transfer finishes.
#[cfg(test)]
pub(crate) fn complete_cut_transfer(app: &mut App, transferred: &[Location]) {
    let _ = reconcile_cut_transfer(app, transferred);
}

/// Queues cut reconciliation across all live windows (used from browser listeners, including hidden tabs).
pub(crate) fn broadcast_moved_locations(transferred: &[Location]) {
    peers::broadcast_cut_transfer(transferred);
}

/// Reads file URIs and their cut marker from the clipboard, calling `deliver` on the UI thread.
pub(crate) fn read_files(
    app: &mut App,
    deliver: impl FnOnce(&mut App, Option<(Vec<Location>, bool)>, &mut Tx) + 'static,
    tx: &mut Tx,
) {
    let decode = |files: &Files| {
        let sources = paths::locations_from_files(files);
        (!sources.is_empty()).then_some((sources, files.cut))
    };
    let slot = std::rc::Rc::new(std::cell::RefCell::new(Some(deliver)));
    let slot_async = slot.clone();
    let read = app.clipboard.handle.read_files(
        Selection::Clipboard,
        Limits::default(),
        move |app, result, tx| {
            if let Some(cb) = slot_async.borrow_mut().take() {
                let decoded = result.ok().and_then(|files| decode(&files));
                cb(app, decoded, tx);
            }
        },
    );
    if matches!(read, Err(Error::NotAttached))
        && let Some(cb) = slot.borrow_mut().take()
    {
        let decoded = match &app.clipboard.fallback {
            Fallback::Files(files) => decode(files),
            Fallback::Empty => peers::fallback_files().as_ref().and_then(decode),
            #[cfg(test)]
            Fallback::Image(_) => None,
            Fallback::Text(_) => None,
        };
        cb(app, decoded, tx);
    }
}

fn offered_image_mimes(app: &App) -> Vec<String> {
    let Some(offered) = app.clipboard.handle.offered(Selection::Clipboard) else {
        return IMAGE_MIMES.iter().map(|&mime| mime.to_owned()).collect();
    };
    let mut matched = Vec::new();
    for wanted in IMAGE_MIMES {
        if let Some(found) = offered
            .mimes
            .iter()
            .find(|mime| mime.eq_ignore_ascii_case(wanted))
        {
            matched.push(found.clone());
        }
    }
    if matched.is_empty() {
        IMAGE_MIMES.iter().map(|&mime| mime.to_owned()).collect()
    } else {
        matched
    }
}

/// Reads a raster image payload from the clipboard, calling `deliver` on the UI thread.
pub(crate) fn read_image(
    app: &mut App,
    deliver: impl FnOnce(&mut App, Option<Vec<u8>>, &mut Tx) + 'static,
    tx: &mut Tx,
) {
    let mimes = offered_image_mimes(app);
    let mime_refs: Vec<&str> = mimes.iter().map(String::as_str).collect();
    let slot = std::rc::Rc::new(std::cell::RefCell::new(Some(deliver)));
    let slot_async = slot.clone();
    let read = app.clipboard.handle.read(
        Selection::Clipboard,
        &mime_refs,
        Limits::default(),
        move |app, result, tx| {
            if let Some(cb) = slot_async.borrow_mut().take() {
                let bytes = result.ok().map(|data| data.bytes).filter(|b| !b.is_empty());
                cb(app, bytes, tx);
            }
        },
    );
    if matches!(read, Err(Error::NotAttached))
        && let Some(cb) = slot.borrow_mut().take()
    {
        let bytes = match &app.clipboard.fallback {
            #[cfg(test)]
            Fallback::Image(bytes) if !bytes.is_empty() => Some(bytes.clone()),
            #[cfg(test)]
            Fallback::Image(_) => None,
            Fallback::Empty | Fallback::Files(_) | Fallback::Text(_) => None,
        };
        cb(app, bytes, tx);
    }
}

fn target_entries(app: &App, on: &On) -> Vec<FileEntry> {
    match *on {
        On::Row((depth, id)) => menus::context_entries(app, depth, id)
            .map(|(_, entries)| entries)
            .unwrap_or_default(),
        On::Focus => {
            filter::targets::selected(app).unwrap_or_else(|| app.browser.transfer_entries())
        }
        On::Column(_) | On::Place(_) => Vec::new(),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Yank {
    Nothing,
    Done,
    Refused,
}

pub(crate) fn yank_targets(app: &mut App, cut: bool) -> Yank {
    let entries = crate::tenxer::command_targets(app);
    if entries.is_empty() {
        return Yank::Nothing;
    }
    if !cut {
        return match copy_entries(app, &entries) {
            true => Yank::Done,
            false => Yank::Refused,
        };
    }
    if cut_entries(app, &entries) {
        Yank::Done
    } else {
        Yank::Refused
    }
}

pub(crate) fn unyank(app: &mut App) {
    let cleared = peers::take_file_offer();
    app.clipboard
        .finish_cleared_offer(cleared.copy, cleared.had_fallback_files);
}

fn copy_entries(app: &mut App, entries: &[FileEntry]) -> bool {
    if crate::remote_status::out_of_reach(app, None, entries) {
        return false;
    }
    let locations: Vec<Location> = entries.iter().map(|e| e.location.clone()).collect();
    if app.clipboard.write_files(&locations, false) {
        app.clipboard.set_marks(locations, Vec::new());
        return true;
    }
    false
}

fn cut_entries(app: &mut App, entries: &[FileEntry]) -> bool {
    if entries.is_empty()
        || crate::remote_status::out_of_reach(app, None, entries)
        || entries.iter().any(|e| !paths::can_remove(&e.location))
        || crate::write_access::refuse_changing(app, entries.iter().map(|e| &e.location))
    {
        return false;
    }
    let locations: Vec<Location> = entries.iter().map(|e| e.location.clone()).collect();
    if app.clipboard.write_files(&locations, true) {
        app.clipboard.set_marks(Vec::new(), locations);
        return true;
    }
    false
}

fn copied(app: &mut App, call: &Call<'_>, _: &mut Tx) -> Outcome {
    let entries = target_entries(app, &call.on);
    if entries.is_empty() {
        return match call.on {
            On::Focus => Outcome::Declined,
            _ => Outcome::Ran,
        };
    }
    copy_entries(app, &entries);
    Outcome::Ran
}

fn cut(app: &mut App, call: &Call<'_>, _: &mut Tx) -> Outcome {
    let entries = target_entries(app, &call.on);
    let explained = crate::write_access::holds(app, &entries);
    if !cut_entries(app, &entries) && !explained && matches!(call.on, On::Focus) {
        return Outcome::Declined;
    }
    Outcome::Ran
}

fn copy_path_allowed_where_focused(app: &App, call: &Call<'_>, tx: &Tx) -> bool {
    let Some(press) = call.press else {
        return true;
    };
    if press
        .modifiers()
        .intersects(Modifiers::CONTROL_MASK | Modifiers::ALT_MASK)
    {
        return true;
    }
    tx.focused() == shell::view_focus(app)
}

fn copy_path_entries(app: &App) -> Vec<FileEntry> {
    if let Some(selected) = filter::targets::selected(app) {
        if !selected.is_empty() {
            return selected;
        }
        return filter::targets::under_cursor(app)
            .map(|(_, entry)| entry)
            .into_iter()
            .collect();
    }
    let selected = app.browser.selected_entries();
    if !selected.is_empty() {
        return selected;
    }
    app.browser.focused_entry().into_iter().collect()
}

fn copy_path(app: &mut App, call: &Call<'_>, tx: &mut Tx) -> Outcome {
    if !copy_path_allowed_where_focused(app, call, tx) {
        return Outcome::Declined;
    }
    match &call.on {
        On::Place(location) => {
            let text = paths::copy_path_text(location, true);
            app.clipboard.write_text(&text);
            Outcome::Ran
        }
        On::Row((depth, id)) => {
            if let Some((_, entries)) = menus::context_entries(app, *depth, *id) {
                copy_locations_text(app, &entries);
            }
            Outcome::Ran
        }
        On::Focus => {
            let entries = copy_path_entries(app);
            if entries.is_empty() {
                return Outcome::Declined;
            }
            copy_locations_text(app, &entries);
            Outcome::Ran
        }
        On::Column(_) => Outcome::Declined,
    }
}

fn copy_locations_text(app: &mut App, entries: &[FileEntry]) {
    let text = entries
        .iter()
        .map(|entry| paths::copy_path_text(&entry.location, entry.is_directory()))
        .collect::<Vec<_>>()
        .join("\n");
    app.clipboard.write_text(&text);
}

pub(crate) fn copy_entries_text(app: &mut App, entries: &[FileEntry], names: bool) -> bool {
    if entries.is_empty() {
        return false;
    }
    if names {
        let text = entries
            .iter()
            .map(|entry| entry.display_name.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        app.clipboard.write_text(&text);
    } else {
        copy_locations_text(app, entries);
    }
    true
}

fn copy_name(app: &mut App, call: &Call<'_>, _: &mut Tx) -> Outcome {
    let On::Row((depth, id)) = call.on else {
        return Outcome::Declined;
    };
    if let Some((_, entries)) = menus::context_entries(app, depth, id) {
        let text = entries
            .iter()
            .map(|entry| entry.display_name.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        app.clipboard.write_text(&text);
    }
    Outcome::Ran
}
