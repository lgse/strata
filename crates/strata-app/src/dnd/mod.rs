// SPDX-License-Identifier: MIT

use std::{cell::Cell, collections::HashSet};

use gio::prelude::*;
use rune::{AppHandle, Drag, El, Tx, WindowHandle};
use strata_components::{
    collection::element::RowMarks,
    contract::{
        Dnd as Binder, EntryId,
        dnd::{DragPayload, DragSource, DropActions, DropOffer},
    },
    sidebar::PinVerdict,
    tabs::TabOpen,
};
use strata_core::model::{FileEntry, Location};
use strata_desktop::keys::bindings::{ESCAPE, ESCAPE_ANY};
use strata_fs::{adapters::gio_file_for_location, services::has_web_scheme};

use crate::archive::members::Picked;

use crate::{
    App, clipboard,
    commands::{Action, Call, Keys, Outcome, Stage},
    shell,
    slots::{Frame, Later, Part, Place, Scope, Setup, TabKey},
    tab_strip,
};

pub(crate) mod adapter;
mod content;
mod drag;
mod icon;
pub(crate) mod policy;
mod registry;
mod router;
#[cfg(test)]
mod tests;

pub(crate) use content::{CONTENT_TYPES, png_of};
pub(crate) use policy::{
    DropSources, FileDrop, commit, commit_file_drop, commit_trash_drop, drop_action,
    dropped_locations, dropped_sources, locations_from_uris, shelf_folder_offer, shelf_sources,
    tab_drop_action, trash_action, validate_shelf_folders,
};
pub(crate) use registry::PointZone;

struct ActiveDrag {
    tab: TabKey,
    ids: HashSet<EntryId>,
    sources: Vec<Location>,
    folders: Option<Vec<(Location, String)>>,
    sidebar_row: bool,
    /// Items picked in an archive's preview: a drop extracts them rather than copying files.
    archive: Option<Picked>,
}

pub(crate) struct Dnd {
    later: Later<App>,
    wiring: router::Wiring,
    volumes: policy::VolumeCache,
    spring: policy::Spring,
    out: Option<ActiveDrag>,
    scale: Cell<f32>,
}

fn track_scale(app: &App, frame: &mut Frame<'_, App>) -> Option<El> {
    app.dnd.scale.set(frame.cx.env().scale);
    None
}

impl Part for Dnd {
    const PLACE: Place<App> = Place::Overlays(track_scale);
    const SCOPE: Scope = Scope::Window;

    fn new(setup: &Setup<'_>) -> Self {
        Self {
            later: setup.later.clone(),
            wiring: router::Wiring::new(),
            volumes: policy::VolumeCache::default(),
            spring: policy::Spring::default(),
            out: None,
            scale: Cell::new(1.0),
        }
    }

    fn poll(app: &mut App, clock: f64, tx: &mut Tx) -> bool {
        policy::poll_spring(app, clock, tx)
    }

    const COMMANDS: &'static [Action<App>] = &[Action::new("dnd-cancel", cancel_by_key)
        .command(ESCAPE)
        .keys(&[Keys::at(Stage::TabStrip, &[ESCAPE_ANY]).when(|app, _| is_dragging(app))])];
}

fn cancel_by_key(app: &mut App, _: &Call<'_>, tx: &mut Tx) -> Outcome {
    if !is_dragging(app) {
        return Outcome::Declined;
    }
    let wiring = app.dnd.wiring.clone();
    wiring.cancel(app, tx, true);
    on_drag_ended(app, tx);
    Outcome::Ran
}

pub(crate) fn is_dragging(app: &App) -> bool {
    app.dnd.out.is_some() || app.dnd.wiring.is_dragging()
}

pub(crate) fn has_incoming_drag(app: &App) -> bool {
    app.dnd.wiring.has_incoming_drag()
}

pub(super) fn incoming_offer(app: &App) -> Option<strata_components::contract::dnd::DropOffer> {
    app.dnd.wiring.incoming_offer()
}

pub(super) fn active_drag_serial(app: &App) -> Option<u64> {
    app.dnd.wiring.active_drag_serial()
}

pub(crate) fn is_sidebar_drag(app: &App) -> bool {
    app.dnd.out.as_ref().is_some_and(|out| out.sidebar_row)
}

pub(crate) fn local_pin_folders(app: &App) -> Option<&[(Location, String)]> {
    app.dnd.out.as_ref()?.folders.as_deref()
}

pub(super) fn drag_sources(app: &App) -> Option<&[Location]> {
    app.dnd.out.as_ref().map(|out| out.sources.as_slice())
}

/// Whether files are being dragged from this window.
pub(crate) fn dragging_files(app: &App) -> bool {
    let out = app.dnd.out.as_ref();
    out.is_some_and(|out| !out.sidebar_row && out.archive.is_none())
}

/// Whether a drag over this window may be taken as a reference to files: no dialog is open, and
/// it is not a sidebar row's or an archive member's.
pub(crate) fn refers_to_files(app: &App) -> bool {
    !shell::modal_open(app) && !is_sidebar_drag(app) && archive_drag(app).is_none()
}

/// The files a hovering drag carries, as far as is known before the drop: this window's own
/// drag, or the URIs another process lets be read.
pub(crate) fn hovering_locations(app: &App, offer: &DropOffer) -> Option<Vec<Location>> {
    match drag_sources(app) {
        Some(sources) => Some(sources.to_vec()),
        None => offer.uris.as_deref().and_then(locations_from_uris),
    }
}

/// Whether `offer` carries a list of URIs.
pub(crate) fn offers_uris(offer: &DropOffer) -> bool {
    offer.mime_types.iter().any(|mime| mime == "text/uri-list")
}

pub(crate) fn binder(app: &App) -> Binder<App> {
    app.dnd.wiring.binder()
}

pub(crate) fn drop_target_by_point(app: &App, el: El, key: &str, zoned: PointZone) -> El {
    app.dnd.wiring.drop_target_by_point(el, key, zoned)
}

pub(crate) fn bind(app: &mut App, p1: strata_platform::dnd::Dnd<App>) {
    app.dnd.wiring.bind_windowed(p1);
}

pub(crate) fn window_focus(app: &App, focused: bool) {
    app.dnd.wiring.window_focus(focused);
}

pub(crate) fn attach(
    p1: &strata_platform::dnd::Dnd<App>,
    window: &WindowHandle,
    handle: &AppHandle<App>,
) {
    if let Err(error) = p1.attach(window, handle) {
        tracing::warn!(%error, "unable to attach system drag and drop");
    }
}

pub(crate) fn detach(app: &mut App) {
    app.dnd.wiring.detach();
}

pub(crate) fn shutdown() {
    if let Err(error) = strata_platform::dnd::shutdown() {
        tracing::debug!(%error, "system drag-and-drop shutdown");
    }
}

pub(crate) fn modifiers_changed(app: &mut App, tx: &mut Tx) {
    let wiring = app.dnd.wiring.clone();
    wiring.modifiers_changed(shell::held_modifiers(app), tx);
}

pub(crate) fn repick(app: &mut App, tx: &mut Tx) {
    let wiring = app.dnd.wiring.clone();
    wiring.repick(tx);
}

pub(crate) fn keep_alive(app: &App) -> Option<El> {
    app.dnd.wiring.keep_alive(app)
}

pub(crate) fn keep_alive_drag(app: &mut App, d: &mut Drag, tx: &mut Tx) {
    let wiring = app.dnd.wiring.clone();
    wiring.keep_alive_drag(app, d, tx);
}

pub(crate) fn drag_phase(app: &mut App, d: &Drag, key: &str, tx: &mut Tx) -> bool {
    let wiring = app.dnd.wiring.clone();
    wiring.drag_phase(
        app,
        drag::Gesture {
            drag: d,
            source: key,
        },
        tx,
    )
}

pub(crate) fn with_marks(app: &App, id: EntryId, mut marks: RowMarks) -> RowMarks {
    let tab = shell::tabs::shown_tab(app);
    marks.dragging = app
        .dnd
        .out
        .as_ref()
        .is_some_and(|out| !out.sidebar_row && out.tab == tab && out.ids.contains(&id));
    marks
}

pub(crate) fn can_pin_location(location: &Location, local_only: bool) -> bool {
    (!local_only || location.native_path().is_some())
        && !clipboard::paths::is_trash(location)
        && !location.is_recent_location()
        && !location.uri_value().is_some_and(has_web_scheme)
}

fn build_entries_payload(app: &App, entries: &[FileEntry]) -> Option<(DragPayload, ActiveDrag)> {
    if entries.is_empty() {
        return None;
    }
    let mut ids = Vec::with_capacity(entries.len());
    let mut uris = Vec::with_capacity(entries.len());
    for entry in entries {
        ids.push(shell::id_of(app, &entry.location));
        uris.push(gio_file_for_location(&entry.location).uri().into());
    }
    let can_move = entries
        .iter()
        .all(|entry| clipboard::paths::can_remove(&entry.location));
    let actions = adapter::allowed_actions(can_move);
    let payload = DragPayload::new(ids.clone(), uris).actions(actions);
    let local_only = app.browser.is_chooser_mode();
    let all_folders = entries.iter().all(FileEntry::is_directory);
    let folders = (all_folders
        && entries
            .iter()
            .all(|entry| can_pin_location(&entry.location, local_only)))
    .then(|| {
        entries
            .iter()
            .map(|entry| (entry.location.clone(), entry.display_name.clone()))
            .collect()
    });
    let active = ActiveDrag {
        tab: shell::tabs::shown_tab(app),
        ids: ids.into_iter().collect(),
        sources: entries.iter().map(|entry| entry.location.clone()).collect(),
        folders,
        sidebar_row: false,
        archive: None,
    };
    Some((payload, active))
}

pub(crate) fn begin_entries(app: &mut App, entries: Vec<FileEntry>, scale: f32, tx: &mut Tx) {
    launch_entries(app, (&entries, None), scale, tx);
}

pub(crate) fn begin_shelf(app: &mut App, snapshot: crate::shelf::Snapshot, tx: &mut Tx) {
    launch_entries(app, (&snapshot.entries, Some(snapshot.expected)), 1.0, tx);
}

fn launch_entries(
    app: &mut App,
    (entries, expected): (&[FileEntry], Option<strata_fs::services::ExpectedSources>),
    scale: f32,
    tx: &mut Tx,
) {
    let Some((mut payload, active)) = build_entries_payload(app, entries) else {
        return;
    };
    let all_folders = entries.iter().all(FileEntry::is_directory);
    if let Some(expected) = expected {
        payload = payload.with_context(expected);
    }
    let icon = icon::drag_icon(&app.look, entries, scale);
    let wiring = app.dnd.wiring.clone();
    install_active_drag(app, active, all_folders.then_some(TabOpen::AtEnd));
    let launch = drag::Launch::new(payload, |app, _, tx| on_drag_ended(app, tx)).icon(icon);
    if wiring.start(app, launch, tx).is_err() {
        on_drag_ended(app, tx);
    }
}

#[cfg(test)]
pub(crate) fn drop_zone_for_test(
    app: &App,
    key: &str,
) -> Option<strata_components::contract::dnd::DropZone<App>> {
    app.dnd.wiring.zone(key)
}

#[cfg(test)]
pub(crate) fn install_entries_drag_for_test(app: &mut App, entries: &[FileEntry]) {
    let Some((_, active)) = build_entries_payload(app, entries) else {
        return;
    };
    let all_folders = entries.iter().all(FileEntry::is_directory);
    install_active_drag(app, active, all_folders.then_some(TabOpen::AtEnd));
}

pub(crate) fn preview_drag_source() -> DragSource<App> {
    DragSource::new(|app: &App| {
        let entry = crate::preview::current_entry(app)?;
        let (payload, _) = build_entries_payload(app, std::slice::from_ref(entry))?;
        Some(payload)
    })
}

pub(super) fn on_preview_drag_start(app: &mut App, _tx: &mut Tx) {
    let Some(entry) = crate::preview::current_entry(app).cloned() else {
        return;
    };
    if let Some((_, active)) = build_entries_payload(app, std::slice::from_ref(&entry)) {
        let open = entry.is_directory().then_some(TabOpen::AtEnd);
        install_active_drag(app, active, open);
    }
}

pub(crate) fn begin_archive_members(app: &mut App, tx: &mut Tx) {
    let Some(picked) = crate::archive::members::picked(app) else {
        return;
    };
    // Other applications get no files: the members exist only inside the archive.
    let payload = DragPayload::new(Vec::new(), Vec::new()).actions(DropActions::COPY);
    let wiring = app.dnd.wiring.clone();
    install_active_drag(app, archive_active(app, picked), None);
    let launch = drag::Launch::new(payload, |app, _, tx| on_drag_ended(app, tx));
    if wiring.start(app, launch, tx).is_err() {
        on_drag_ended(app, tx);
    }
}

fn archive_active(app: &App, picked: Picked) -> ActiveDrag {
    ActiveDrag {
        tab: shell::tabs::shown_tab(app),
        ids: HashSet::new(),
        sources: Vec::new(),
        folders: None,
        sidebar_row: false,
        archive: Some(picked),
    }
}

#[cfg(test)]
pub(crate) fn install_archive_drag_for_test(app: &mut App) {
    if let Some(picked) = crate::archive::members::picked(app) {
        install_active_drag(app, archive_active(app, picked), None);
    }
}

fn archive_drag(app: &App) -> Option<&Picked> {
    app.dnd.out.as_ref()?.archive.as_ref()
}

pub(crate) fn sidebar_drag_start(app: &mut App, location: Location) {
    let id = shell::id_of(app, &location);
    let uri: String = gio_file_for_location(&location).uri().into();
    let payload =
        DragPayload::new(vec![id], vec![uri]).actions(DropActions::COPY | DropActions::MOVE);
    let active = ActiveDrag {
        tab: shell::tabs::shown_tab(app),
        ids: HashSet::from([id]),
        sources: vec![location],
        folders: None,
        sidebar_row: true,
        archive: None,
    };
    let wiring = app.dnd.wiring.clone();
    let launch = drag::Launch::new(payload, |app, _, tx| on_drag_ended(app, tx));
    wiring.start_sidebar_drag(app, launch);
    install_active_drag(app, active, Some(TabOpen::AtGap));
}

pub(crate) fn sidebar_drag_move(app: &mut App, inside_sidebar: bool, at: [f32; 2], tx: &mut Tx) {
    let wiring = app.dnd.wiring.clone();
    if inside_sidebar {
        wiring.leave_hover(app, tx);
    } else {
        wiring.move_to(at, tx);
    }
}

pub(crate) fn sidebar_drag_end(app: &mut App, dropped_outside: Option<[f32; 2]>, tx: &mut Tx) {
    let wiring = app.dnd.wiring.clone();
    match dropped_outside {
        Some(at) => wiring.drop_at(at, tx),
        None => {
            wiring.cancel(app, tx, false);
            on_drag_ended(app, tx);
        }
    }
}

fn install_active_drag(app: &mut App, active: ActiveDrag, open: Option<TabOpen>) {
    let verdict = match (&active.folders, active.sidebar_row) {
        (_, true) | (None, false) => PinVerdict::Refused,
        (Some(_), false) => PinVerdict::Folders,
    };
    app.sidebar.set_local_pin_verdict(verdict);
    app.dnd.volumes.clear();
    app.dnd.out = Some(active);
    tab_strip::set_open_drag(app, open);
    crate::peek::close(app);
}

pub(super) fn on_drag_ended(app: &mut App, _tx: &mut Tx) {
    // And as it ends; where it was dropped peeks only once the pointer arrives on a row again.
    crate::peek::close(app);
    crate::peek::hold_rest(app);
    app.dnd.out = None;
    app.dnd.spring.clear();
    app.dnd.volumes.clear();
    app.sidebar.end_external_drag();
    app.columns.clear_drag_over();
    tab_strip::set_open_drag(app, None);
}
