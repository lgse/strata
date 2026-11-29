// SPDX-License-Identifier: MIT

use std::collections::HashSet;
use std::time::Duration;

use rune::{AppHandle, El, Tx, WindowHandle};
use strata_components::{collection::element::RowMarks, contract::EntryId};
use strata_core::model::{FileEntry, Location};
use strata_desktop::keys::{
    Modifiers,
    bindings::{COPY, COPY_PATH, CUT},
};
use strata_platform::clipboard::{
    self as platform, Change, Clipboard as PlatformClipboard, Content, CopyId, Data, Error, Files,
    Limits, Lost, ReadError, Selection,
    files::{GNOME_COPIED_FILES, URI_LIST},
};

/// Bounded read used only to check whether an external file offer is non-empty.
const OFFER_PROBE_LIMITS: Limits = Limits {
    max_bytes: 64 << 10,
    idle: Duration::from_secs(2),
};

const OFFER_PROBE_MIMES: [&str; 2] = [GNOME_COPIED_FILES, URI_LIST];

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
#[cfg(test)]
mod tests;

use matching::{LocationSet, same_locations};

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
    peer: peers::Peer,
    handle: PlatformClipboard<App>,
    owned: Option<CopyId>,
    has_files: bool,
    has_image: bool,
    read_revision: u64,
    offer_serial: u64,
    pending_read: Option<u64>,
    needs_probe: bool,
    fallback: Fallback,
    copied: Vec<Location>,
    cut: Vec<Location>,
    copied_ids: HashSet<EntryId>,
    cut_ids: HashSet<EntryId>,
}

impl Drop for Clipboard {
    fn drop(&mut self) {
        if let Some(copy) = self.owned
            && !self.cut.is_empty()
        {
            peers::remember_orphaned_cut(copy, std::mem::take(&mut self.cut));
        }
    }
}

fn nothing(_: &App, _: &mut Frame<'_, App>) -> Option<El> {
    None
}

impl Part for Clipboard {
    const PLACE: Place<App> = Place::Overlays(nothing);
    const SCOPE: Scope = Scope::Window;

    fn new(setup: &Setup<'_>) -> Self {
        Self {
            ids: setup.ids.clone(),
            peer: peers::Peer::join(setup.later),
            handle: PlatformClipboard::new().on_change(changed),
            owned: None,
            has_files: false,
            has_image: false,
            read_revision: 0,
            offer_serial: 0,
            pending_read: None,
            needs_probe: false,
            fallback: Fallback::Empty,
            copied: Vec::new(),
            cut: Vec::new(),
            copied_ids: HashSet::new(),
            cut_ids: HashSet::new(),
        }
    }

    const COMMANDS: &'static [Action<App>] = &[
        Action::new("copy", copied).command(COPY).keys(&[Keys::at(
            Stage::FileCommands,
            &[COPY.ignoring(Modifiers::empty())],
        )
        .when(|_, at| !at.text() && !at.within("preview"))]),
        Action::new("cut", cut).command(CUT).keys(&[Keys::at(
            Stage::FileCommands,
            &[CUT.ignoring(Modifiers::empty())],
        )
        .when(|_, at| !at.text() && !at.within("preview"))]),
        Action::new("copy-path", copy_path)
            .command(COPY_PATH)
            .keys(&[Keys::at(
                Stage::ItemNavigation,
                &[COPY_PATH.ignoring(Modifiers::empty())],
            )
            .when(|app, at| !at.text() && filter::targets::selected(app).is_none())]),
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

    fn clear_marks(&mut self) {
        self.copied.clear();
        self.cut.clear();
        self.copied_ids.clear();
        self.cut_ids.clear();
    }

    fn set_marks(&mut self, copied: Vec<Location>, cut: Vec<Location>) {
        self.copied_ids = copied.iter().map(|loc| self.ids.of(loc)).collect();
        self.cut_ids = cut.iter().map(|loc| self.ids.of(loc)).collect();
        self.copied = copied;
        self.cut = cut;
    }

    fn bump_revision(&mut self) -> u64 {
        self.needs_probe = false;
        self.read_revision = self.read_revision.wrapping_add(1);
        self.read_revision
    }

    fn forget_owned(&mut self) -> u64 {
        self.owned = None;
        self.clear_marks();
        self.has_files = false;
        self.has_image = false;
        self.bump_revision()
    }

    /// Whether another window of this process holds files or an image on the clipboard.
    fn another_window_offer(&self) -> Option<(bool, bool)> {
        let offer = self.handle.offered(Selection::Clipboard)?;
        offer.ours.filter(|copy| Some(*copy) != self.owned)?;
        Some((Files::offered(&offer.mimes), offers_image(&offer.mimes)))
    }

    fn sync_another_window_offer(&mut self) {
        let (files, image) = self.another_window_offer().unwrap_or((false, false));
        self.has_files = files;
        self.has_image = image;
    }

    fn apply_offered_read(&mut self, revision: u64, has_files: bool) {
        if self.pending_read == Some(revision) {
            self.pending_read = None;
        }
        if self.read_revision == revision {
            self.has_files = has_files;
        }
    }

    fn start_offer_probe(&mut self, revision: u64, mimes: &[&str]) {
        if self.pending_read.is_some() {
            self.needs_probe = true;
            return;
        }
        self.pending_read = Some(revision);
        self.needs_probe = false;
        if self
            .handle
            .read(
                Selection::Clipboard,
                mimes,
                OFFER_PROBE_LIMITS,
                move |app, result, _| finish_offer_probe(app, revision, result),
            )
            .is_err()
        {
            self.pending_read = None;
        }
    }

    fn write_files(&mut self, locations: &[Location], cut: bool) -> bool {
        let Some((files, text)) = paths::files_for_locations(locations, cut) else {
            return false;
        };
        let content = files.add_to(Content::new().text(&text));
        match self.handle.copy(Selection::Clipboard, content) {
            Ok(copy_id) => {
                peers::forget_orphaned_cut();
                self.owned = Some(copy_id);
                self.has_files = true;
                self.has_image = false;
                self.bump_revision();
                true
            }
            Err(Error::NotAttached) => {
                peers::forget_orphaned_cut();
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

    fn clear_files(&mut self) {
        if let Some(copy_id) = self.owned {
            if self.handle.clear(copy_id).unwrap_or(false) {
                peers::forget_orphaned_cut();
                self.owned = None;
                self.has_files = false;
                self.has_image = false;
                self.bump_revision();
            }
        } else if matches!(self.fallback, Fallback::Files(_)) {
            peers::forget_orphaned_cut();
            self.fallback = Fallback::Empty;
            self.has_files = false;
            self.has_image = false;
            self.bump_revision();
        }
    }

    fn sync_cut_offer(&mut self, remaining: &[Location]) {
        if self.owned.is_none() && !matches!(self.fallback, Fallback::Files(_)) {
            return;
        }
        if remaining.is_empty() {
            self.clear_files();
        } else {
            let _ = self.write_files(remaining, true);
        }
    }

    pub(crate) fn write_text(&mut self, text: &str) {
        self.clear_marks();
        match self
            .handle
            .copy(Selection::Clipboard, Content::new().text(text))
        {
            Ok(copy_id) => {
                peers::forget_orphaned_cut();
                self.owned = Some(copy_id);
                self.has_files = false;
                self.has_image = false;
                self.bump_revision();
            }
            Err(Error::NotAttached) => {
                peers::forget_orphaned_cut();
                self.owned = None;
                self.fallback = Fallback::Text(text.to_owned());
                self.has_files = false;
                self.has_image = false;
                self.bump_revision();
            }
            Err(error) => tracing::warn!(%error, "unable to write text to the clipboard"),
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
    if let Err(error) = platform::shutdown() {
        tracing::warn!(%error, "unable to shut down the clipboard");
    }
}

fn decode_probe_files(data: &Data) -> Option<Files> {
    match data.mime.as_str() {
        GNOME_COPIED_FILES => Files::decode(Some(&data.bytes), None, None),
        URI_LIST => Files::decode(None, Some(&data.bytes), None),
        _ => None,
    }
}

fn finish_offer_probe(app: &mut App, revision: u64, result: Result<Data, ReadError>) {
    if app.clipboard.pending_read == Some(revision) {
        app.clipboard.pending_read = None;
    }
    if app.clipboard.read_revision != revision {
        if app.clipboard.needs_probe {
            let latest = app.clipboard.read_revision;
            app.clipboard.start_offer_probe(latest, &OFFER_PROBE_MIMES);
        }
        return;
    }
    match result {
        Ok(data) => {
            let any = decode_probe_files(&data)
                .is_some_and(|files| !paths::locations_from_files(&files).is_empty());
            if !any
                && data.mime == GNOME_COPIED_FILES
                && app
                    .clipboard
                    .handle
                    .offered(Selection::Clipboard)
                    .is_some_and(|offer| offer.mimes.iter().any(|mime| mime == URI_LIST))
            {
                app.clipboard.start_offer_probe(revision, &[URI_LIST]);
                return;
            }
            app.clipboard.apply_offered_read(revision, any);
        }
        // An offer larger than the probe cap still carries file URIs; paste reads with full limits.
        Err(ReadError::TooLarge) => app.clipboard.apply_offered_read(revision, true),
        Err(_) => app.clipboard.apply_offered_read(revision, false),
    }
}

fn offers_image(mimes: &[String]) -> bool {
    mimes.iter().any(|mime| {
        IMAGE_MIMES
            .iter()
            .any(|wanted| mime.eq_ignore_ascii_case(wanted))
    })
}

/// Handles selection ownership and offer notifications from `strata_platform::clipboard`.
pub(crate) fn changed(app: &mut App, change: &Change, _: &mut Tx) {
    match change {
        Change::Offered {
            selection: Selection::Clipboard,
            mimes,
        } => {
            peers::forget_orphaned_cut();
            let revision = app.clipboard.forget_owned();
            app.clipboard.offer_serial = app.clipboard.offer_serial.wrapping_add(1);
            app.clipboard.has_image = offers_image(mimes);
            if Files::offered(mimes) {
                app.clipboard
                    .start_offer_probe(revision, &OFFER_PROBE_MIMES);
            }
        }
        Change::Emptied {
            selection: Selection::Clipboard,
        } => {
            peers::forget_orphaned_cut();
            app.clipboard.forget_owned();
            app.clipboard.offer_serial = app.clipboard.offer_serial.wrapping_add(1);
        }
        Change::Lost {
            selection: Selection::Clipboard,
            copy,
            why,
        } => {
            if app.clipboard.owned == Some(*copy) {
                app.clipboard.forget_owned();
                app.clipboard.sync_another_window_offer();
            } else if matches!(why, Lost::Cleared | Lost::Refused | Lost::Failed) {
                app.clipboard.sync_another_window_offer();
            }
        }
        // A copy made in another window of this process is never `Offered`.
        Change::Holding {
            selection: Selection::Clipboard,
            copy,
        } if app.clipboard.owned != Some(*copy) => {
            if let Some((files, image)) = app.clipboard.another_window_offer() {
                app.clipboard.has_files = files;
                app.clipboard.has_image = image;
            }
        }
        _ => {}
    }
}

#[cfg(any(test, feature = "qa"))]
pub(crate) fn offer_serial(app: &App) -> u64 {
    app.clipboard.offer_serial
}

#[cfg(any(test, feature = "qa"))]
pub(crate) fn settled_since(app: &App, before: u64) -> bool {
    app.clipboard.offer_serial > before
        && app.clipboard.pending_read != Some(app.clipboard.read_revision)
        && !app.clipboard.needs_probe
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
    let _ = app.clipboard.write_files(locations, false);
}

#[cfg(test)]
pub(crate) fn write_test_image(app: &mut App, bytes: Vec<u8>) {
    peers::forget_orphaned_cut();
    app.clipboard.clear_marks();
    app.clipboard.owned = None;
    app.clipboard.fallback = Fallback::Image(bytes);
    app.clipboard.has_files = false;
    app.clipboard.has_image = true;
    app.clipboard.bump_revision();
}

/// Whether Paste should be enabled for `location`.
pub(crate) fn may_paste(app: &App, location: &Location) -> bool {
    !paths::is_trash(location)
        && !location.is_recent_location()
        && (has_files(app) || (has_image(app) && location.native_path().is_some()))
}

/// Copy and cut marks for entry `id`.
pub(crate) fn marks(app: &App, id: EntryId) -> RowMarks {
    with_marks(app, id, RowMarks::default())
}

/// Adds copy and cut marks for entry `id` onto `marks`.
pub(crate) fn with_marks(app: &App, id: EntryId, mut marks: RowMarks) -> RowMarks {
    marks.cut = app.clipboard.cut_ids.contains(&id);
    marks.copied = !marks.cut && app.clipboard.copied_ids.contains(&id);
    marks
}

/// Whether `sources` matches the window's active cut selection.
pub(crate) fn is_cut_match(app: &App, sources: &[Location]) -> bool {
    same_locations(sources, &app.clipboard.cut)
}

fn retain_untransferred(cut: &mut Vec<Location>, transferred: &LocationSet<'_>) {
    cut.retain(|location| !transferred.contains(location));
}

fn complete_local_cut_transfer(app: &mut App, transferred: &[Location]) -> bool {
    if app.clipboard.cut.is_empty() || transferred.is_empty() {
        return false;
    }
    let before = app.clipboard.cut.len();
    let mut remaining = std::mem::take(&mut app.clipboard.cut);
    retain_untransferred(&mut remaining, &LocationSet::new(transferred));
    if remaining.len() == before {
        app.clipboard.cut = remaining;
        return false;
    }
    app.clipboard.set_marks(Vec::new(), remaining.clone());
    app.clipboard.sync_cut_offer(&remaining);
    true
}

/// Consumes moved cut items on this window and across sibling windows after a transfer finishes.
pub(crate) fn complete_cut_transfer(app: &mut App, transferred: &[Location]) {
    if transferred.is_empty() {
        return;
    }
    let consumed_locally = complete_local_cut_transfer(app, transferred);
    if !consumed_locally {
        peers::reconcile_orphaned_cut(app, transferred);
    }
    peers::broadcast_cut_transfer(Some(&app.clipboard.peer), transferred);
}

/// Queues cut reconciliation across all live windows (used from browser listeners, including hidden tabs).
pub(crate) fn broadcast_moved_locations(transferred: &[Location]) {
    peers::broadcast_cut_transfer(None, transferred);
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
            #[cfg(test)]
            Fallback::Image(_) => None,
            Fallback::Empty | Fallback::Text(_) => None,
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
        copy_entries(app, &entries);
        return Yank::Done;
    }
    if cut_entries(app, &entries) {
        Yank::Done
    } else {
        Yank::Refused
    }
}

pub(crate) fn unyank(app: &mut App) {
    app.clipboard.clear_marks();
    app.clipboard.clear_files();
}

fn copy_entries(app: &mut App, entries: &[FileEntry]) -> bool {
    let locations: Vec<Location> = entries.iter().map(|e| e.location.clone()).collect();
    if app.clipboard.write_files(&locations, false) {
        app.clipboard.set_marks(locations, Vec::new());
        return true;
    }
    false
}

fn cut_entries(app: &mut App, entries: &[FileEntry]) -> bool {
    if entries.is_empty() || entries.iter().any(|e| !paths::can_remove(&e.location)) {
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
    if !cut_entries(app, &entries) && matches!(call.on, On::Focus) {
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
