// SPDX-License-Identifier: MIT

use std::{cell::RefCell, path::Path, rc::Rc, time::Duration};

use rune::{El, Tx};
use strata_components::preview_drawer::{
    DocumentView, DrawerIntent, DrawerRules, DrawerState, HeaderInfo, HostedPreview, PreviewDrawer,
};
use strata_core::{
    i18n::tr,
    model::{EntryKind, FileEntry, Location, MetadataValue},
    util::DateFormat,
};
use strata_fs::services::{
    PreviewContent,
    file_activity::{self, Notice},
};

mod archive;
mod document;
mod follow;
mod image;
mod keys;
mod labels;
mod layout;
mod load;
mod media;
mod model;
mod pdf;
mod pictures;
mod plugin;
mod plugin_load;
mod raw;
mod route;
mod session;
mod sheet;
mod transport;
pub(crate) mod viewer;

#[cfg(test)]
mod tests;

pub(crate) use follow::{
    dismiss_for_blank_press, follow_active_column, follow_filter_close, follow_filter_pick,
    follow_reclick, note_click_opening,
};
pub(crate) use layout::draws_divider;
use load::Loader;
#[cfg(feature = "qa")]
pub(crate) use pdf::PDF_KEY;
use viewer::Viewer;

use crate::{
    App,
    commands::{Action, Holds, Situation},
    shell,
    slots::{Frame, Listener, Part, Place, Setup},
};

pub(crate) fn highlighter(app: &mut App) -> strata_components::code_view::highlight::Highlighter {
    app.preview.loader.highlighter(&app.look)
}

pub(crate) struct Preview {
    drawer: DrawerState,
    viewer: Viewer,
    detached: viewer::Detached,
    raw: raw::RawSection,
    header: HeaderInfo,
    loader: Loader,
    document_view: DocumentView,
    enabled: bool,
    reserve_columns: bool,
    dismissed: bool,
    child_pane: bool,
    current: Option<FileEntry>,
    current_depth: Option<usize>,
    header_source: Option<(FileEntry, Option<String>)>,
    content_focus: ContentFocus,
    owns_focus: bool,
    focus_handoff: Option<FocusHandoff>,
    tab_shown: bool,
    reload_on_tab_shown: bool,
    pending_focus: Option<(FileEntry, Option<usize>)>,
    click_opening: Option<ClickOpening>,
    focus_timer: Rc<RefCell<Option<glib::SourceId>>>,
    released_from: Option<Released>,
    operations: Option<file_activity::Subscription>,
    last_split_width: Option<f32>,
    last_content_width: Option<f32>,
    was_in_band: bool,
    /// Which files of the shown player's kind hold media (`media::sequence`).
    media_checks: media::Checks,
    /// A step between media files, until the file it moved to shows (`media::Stepped`).
    stepped: Option<media::Stepped>,
    /// Outgoing audio album art carried across a direct track switch for crossfade.
    outgoing_audio_art: Option<strata_components::media_player::Art>,
    /// A file opened externally, held from autoplaying until played by hand or replaced.
    handed_off: Option<Location>,
    dates: crate::list::dates::Dates,
    last_plugins_enabled: bool,
}

/// A preview load paused while a file operation holds a release fence.
#[derive(Clone, Debug)]
pub(super) enum Released {
    /// Preview target was cleared by `Notice::Releasing`; reload the cursor entry at this depth.
    Depth(Option<usize>),
    /// Preview load for `entry` was refused with `HELD_FOR_OPERATION`; reload if still targeted.
    Entry {
        entry: Box<FileEntry>,
        depth: Option<usize>,
    },
}

/// The folder a click in Columns is opening, at `depth`, until its column has loaded.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct ClickOpening {
    pub(super) depth: usize,
    pub(super) folder: Location,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum ContentFocus {
    #[default]
    None,
    Pending,
    Owned,
}

/// An in-flight focus-into-preview handoff armed by `arm_focus_handoff`.
#[derive(Clone, Debug, PartialEq, Eq)]
struct FocusHandoff {
    from: Option<String>,
    /// Remaining post-load reconciliation polls before giving up if focus never lands.
    polls_left: u8,
}

/// Post-load poll budget for a focus handoff to land once a viewer is mounted.
const FOCUS_HANDOFF_POLLS: u8 = 2;

impl Preview {
    pub(super) fn reserves_column_space(&self, app: &App) -> bool {
        self.reserve_columns && session::browsing_columns(app)
    }

    pub(super) fn reserves_empty_preview(&self, app: &App) -> bool {
        self.enabled
            && !self.child_pane
            && (session::browsing_columns(app) || session::browsing_icons(app))
    }

    pub(super) fn preview_present(&self, app: &App) -> bool {
        self.current.is_some()
            || self.reserves_empty_preview(app)
            || self.reserves_column_space(app)
    }

    fn sync_message_focus(&mut self, tx: &Tx) -> bool {
        let on_card = tx.focused() == Some(viewer::MESSAGE_KEY);
        match (self.content_focus, on_card) {
            (ContentFocus::Pending, true) => {
                self.content_focus = ContentFocus::Owned;
                false
            }
            (ContentFocus::Owned, false) => {
                self.content_focus = ContentFocus::None;
                true
            }
            _ => false,
        }
    }

    #[cfg(test)]
    pub(crate) fn media_backend(&self) -> strata_preview::sandbox::MediaPreviewBackend {
        self.loader.media_backend()
    }

    #[cfg(test)]
    pub(crate) fn is_enabled_for_test(&self) -> bool {
        self.enabled
    }
}

#[cfg(test)]
pub(crate) fn find_query_for_test(app: &App) -> &str {
    app.preview.drawer.find_query()
}

#[cfg(test)]
pub(crate) fn is_find_focused_for_test(app: &App) -> bool {
    app.preview.drawer.is_find_focused()
}

#[cfg(test)]
pub(crate) fn show_image_for_test(app: &mut App, png: Vec<u8>, tx: &mut Tx) {
    let (_, _, entry) = app.browser.focused_item().expect("selected image");
    app.preview.current = Some(entry.clone());
    app.preview.current_depth = Some(0);
    app.preview.enabled = true;
    app.preview.drawer.open(&app.look, tx);
    load::render_ready(
        app,
        strata_fs::services::Preview {
            request_id: strata_fs::services::PreviewRequestId(1),
            entry,
            content_type: "image/png".to_owned(),
            content: strata_fs::services::PreviewContent::Rasterized {
                png,
                source_size: None,
            },
        },
        tx,
    );
}

#[cfg(test)]
pub(crate) fn show_archive_tree_for_test(
    app: &mut App,
    tree: strata_fs::services::ArchivePreviewTree,
    tx: &mut Tx,
) {
    let (_, _, entry) = app.browser.focused_item().expect("selected archive");
    app.preview.current = Some(entry.clone());
    app.preview.current_depth = Some(0);
    app.preview.enabled = true;
    app.preview.drawer.open(&app.look, tx);
    app.preview.loader.focus_archive_request = Some(strata_fs::services::PreviewRequestId(2));
    load::render_ready(
        app,
        strata_fs::services::Preview {
            request_id: strata_fs::services::PreviewRequestId(2),
            entry,
            content_type: "application/zip".to_owned(),
            content: strata_fs::services::PreviewContent::Archive { tree },
        },
        tx,
    );
}

#[cfg(test)]
pub(crate) fn archive_cursor_name_for_test(app: &App) -> Option<String> {
    use strata_components::contract::EntrySource;
    let Viewer::Archive(state) = &app.preview.viewer else {
        return None;
    };
    let listing = state.listing();
    let idx = state.coll.selection.cursor_index(listing)?;
    Some(listing.entry(idx).name.to_owned())
}

#[cfg(test)]
pub(crate) fn show_archive_for_test(app: &mut App, tx: &mut Tx) {
    use strata_fs::services::{ArchiveDirectory, ArchiveNode, ArchivePreviewTree};
    show_archive_tree_for_test(
        app,
        ArchivePreviewTree {
            root: ArchiveDirectory {
                name: String::new(),
                children: vec![ArchiveNode::File {
                    name: "inside.txt".to_owned(),
                    size: 2,
                }],
            },
            file_count: 1,
        },
        tx,
    );
}

#[cfg(test)]
pub(crate) fn show_archive_prompt_for_test(app: &mut App, tx: &mut Tx) {
    let mut prompt = strata_components::viewers::archive::PromptState::default();
    prompt.focus();
    app.preview.viewer = Viewer::ArchivePrompt(Box::new(prompt));
    tx.focus_when_shown(archive::PROMPT_FIELD_KEY, true);
    arm_focus_handoff(app, tx);
}

#[cfg(test)]
pub(crate) fn archive_prompt_text_for_test(app: &App) -> Option<&str> {
    match &app.preview.viewer {
        Viewer::ArchivePrompt(prompt) => Some(&prompt.edit.text),
        _ => None,
    }
}

#[cfg(test)]
pub(crate) fn show_pdf_for_test(app: &mut App, png: &[u8]) {
    let entry = app.preview.current.clone().expect("a previewed file");
    app.preview.viewer = pdf::viewer(entry, (png, 0, 5), None);
}

#[cfg(test)]
pub(crate) fn pdf_page_input_key_for_test(app: &App) -> Option<String> {
    match &app.preview.viewer {
        Viewer::Pdf(pdf) => Some(pdf.state.page_input_key()),
        _ => None,
    }
}

#[cfg(test)]
pub(crate) fn show_message_for_test(app: &mut App, can_open: bool, tx: &mut Tx) {
    app.preview.viewer = Viewer::Message {
        title: "No visual preview".to_owned(),
        detail: None,
        can_open,
    };
    if !can_open {
        app.preview.content_focus = ContentFocus::Pending;
        tx.focus_when_shown(viewer::MESSAGE_KEY, true);
    } else {
        tx.focus_when_shown(viewer::OPEN_EXTERNAL_KEY, true);
    }
    arm_focus_handoff(app, tx);
}

#[cfg(test)]
pub(crate) fn show_message_body_for_test(app: &mut App, can_open: bool, tx: &mut Tx) {
    app.preview.viewer = Viewer::Message {
        title: "Preview unavailable".to_owned(),
        detail: Some("Open to view".to_owned()),
        can_open,
    };
    app.preview.content_focus = ContentFocus::Pending;
    tx.focus_when_shown(viewer::MESSAGE_KEY, true);
    arm_focus_handoff(app, tx);
}

fn header_matches(a: &HeaderInfo, b: &HeaderInfo) -> bool {
    a.icon.map(std::ptr::from_ref) == b.icon.map(std::ptr::from_ref)
        && a.title == b.title
        && a.details == b.details
}

pub(crate) fn refresh_header(app: &mut App) -> bool {
    let Some((entry, content_type)) = &app.preview.header_source else {
        return false;
    };
    let mut next = load::identity_for(&app.look, entry, content_type.as_deref());
    if let Some(details) = app.preview.viewer.header_details_override() {
        next.details = details.to_vec();
    }
    if header_matches(&app.preview.header, &next) {
        return false;
    }
    app.preview.header = next;
    true
}

pub(super) fn is_relative_header_live(app: &App) -> bool {
    is_visible(app)
        && app
            .preview
            .header_source
            .as_ref()
            .is_some_and(|(entry, _)| {
                matches!(entry.modified_unix_seconds, MetadataValue::Known(_))
            })
        && strata_core::util::date_format() == DateFormat::Relative
}

fn redate(app: &mut App, clock: f64, tx: &mut Tx) -> bool {
    let tick = app.preview.dates.tick(is_relative_header_live(app), clock);
    if let Some(wake) = tick.wake {
        tx.wake_after(wake);
    }
    tick.moved && refresh_header(app)
}

/// Refreshes the open viewer's listing position eyebrow and media stepping bounds.
pub(crate) fn refresh_listing(app: &mut App) -> bool {
    match &app.preview.viewer {
        Viewer::Media(_) => media::refresh_listing(app),
        Viewer::Model(_) => model::refresh_listing(app),
        Viewer::Route(_) => route::refresh_listing(app),
        _ => false,
    }
}

pub(crate) fn sync_theme(app: &mut App) {
    let _ = sync_theme_inner(app);
}

fn sync_theme_inner(app: &mut App) -> bool {
    app.preview.loader.sync_theme(&app.look);
    let viewer = app.preview.viewer.sync_theme(&app.look);
    let plugin_theme = crate::plugins::sync_theme(app);
    let plugin_rerender = if plugin_theme {
        let look = app.look.clone();
        match &mut app.preview.viewer {
            Viewer::Plugin(plugin) => plugin.request_rerender(&look),
            _ => false,
        }
    } else {
        false
    };
    let palette = load::sync_palette(app);
    viewer | plugin_rerender | palette
}

pub(crate) fn on_plugin_change(
    app: &mut App,
    change: &crate::plugins::PluginChange,
    tx: &mut Tx,
) -> bool {
    plugin_load::on_plugin_change(app, change, tx)
}

pub(crate) fn sync_media_keys(app: &mut App) {
    let _ = media::sync_keys(app);
}

pub(crate) fn sync_preferences(app: &mut App) -> bool {
    let prefs = shell::preferences(app);
    let wrap = prefs.preview_text_wrap;
    let backend = load::effective_media_backend(prefs);
    let volume = prefs.preview_volume as f32;
    let muted = prefs.preview_muted;
    let plugins_enabled = prefs.plugins_enabled;
    app.preview.viewer.set_wrap(wrap);
    let audio = app.preview.viewer.sync_audio(volume, muted);
    app.preview.loader.set_media_backend(backend);
    crate::plugins::service(app).set_globally_enabled(plugins_enabled);
    let plugins_toggled = if app.preview.last_plugins_enabled != plugins_enabled {
        app.preview.last_plugins_enabled = plugins_enabled;
        plugin_load::on_global_plugins_enabled_changed(app, plugins_enabled)
    } else {
        false
    };
    let keys = media::sync_keys(app);
    let header = refresh_header(app);
    let dates_disarmed = !is_relative_header_live(app) && app.preview.dates.disarm();
    audio | keys | header | dates_disarmed | plugins_toggled | sync_theme_inner(app)
}

/// Steps a visible media preview to the previous or next sibling media file.
pub(crate) fn step_media(app: &mut App, next: bool, tx: &mut Tx) -> bool {
    if !is_visible(app) {
        return false;
    }
    let command = if next {
        strata_components::media_player::MediaCommand::Next
    } else {
        strata_components::media_player::MediaCommand::Previous
    };
    media::command(app, command, tx)
}

/// Drops idle process-wide preview caches without disturbing any visible viewer.
pub(crate) fn clear_idle_caches(app: &App) {
    app.preview.loader.provider().clear_cache();
    strata_preview::sandbox::clear_preview_cache();
    media::clear_idle_caches();
}

impl Part for Preview {
    const PLACE: Place<App> = Place::Drawer(wrap);
    const COMMANDS: &'static [Action<App>] = keys::COMMANDS;

    fn new(setup: &Setup<'_>) -> Self {
        let mut drawer = DrawerState::new();
        drawer.reserve(setup.settings.browser_mode == "columns");
        let loader = Loader::new(setup.later.clone(), setup.ids.clone());
        loader.set_media_backend(load::effective_media_backend(setup.settings));
        Self {
            drawer,
            viewer: Viewer::Empty,
            detached: viewer::Detached::default(),
            raw: raw::RawSection::default(),
            header: HeaderInfo::default(),
            loader,
            document_view: DocumentView::Rendered,
            enabled: false,
            reserve_columns: true,
            dismissed: false,
            child_pane: false,
            current: None,
            current_depth: None,
            header_source: None,
            content_focus: ContentFocus::None,
            owns_focus: false,
            focus_handoff: None,
            tab_shown: false,
            reload_on_tab_shown: false,
            pending_focus: None,
            click_opening: None,
            focus_timer: Rc::default(),
            released_from: None,
            operations: None,
            last_split_width: None,
            last_content_width: None,
            was_in_band: false,
            media_checks: media::Checks::default(),
            stepped: None,
            outgoing_audio_art: None,
            handed_off: None,
            dates: crate::list::dates::Dates::default(),
            last_plugins_enabled: setup.settings.plugins_enabled,
        }
    }

    fn keyboard(app: &App) -> Option<Holds> {
        if app.preview.viewer.is_plugin_dropdown_open() {
            return Some(Holds::Popover);
        }
        (app.preview.drawer.is_find_focused()
            || app.preview.viewer.is_prompt_focused()
            || app.preview.viewer.is_page_input_focused()
            || app.preview.viewer.is_plugin_text_focused())
        .then_some(Holds::Field)
    }

    fn listen(_: &Setup<'_>) -> Option<Listener<App>> {
        Some(Box::new(follow::hear))
    }

    fn poll(app: &mut App, clock: f64, tx: &mut Tx) -> bool {
        ensure_operations_watch(app);
        let media_theme = sync_theme_inner(app);
        let blocks = app.preview.loader.poll_blocks();
        app.columns
            .refresh_mirror_preferences(shell::preferences(app));
        let lit = session::browsing_columns(app) && app.columns.last_edge_lit();
        let lit_changed = app.preview.drawer.line_lit() != lit;
        app.preview.drawer.light_line(lit);
        let banding = session::in_band(app);
        let band_ended = std::mem::replace(&mut app.preview.was_in_band, banding) && !banding;
        let band_synced = if band_ended && app.preview.enabled && app.preview.drawer.is_open() {
            let (depth, entry) = session::selected_entry(app);
            follow::follow_focus(app, depth.unwrap_or(0), entry, tx)
        } else {
            false
        };
        let msg_focus = app.preview.sync_message_focus(tx);
        let focus_changed = sync_preview_focus(app, tx);
        layout::sync_column_width_cap_cached(app);
        let sidebar_rail = layout::sync_sidebar_rail_cached(app);
        let viewer = app.preview.viewer.poll(clock, &app.look, tx);
        let archive = viewer::tick_archive_if_active(app, tx);
        let pdf = pdf::poll(app, clock, tx);
        let route = route::poll(app, clock, tx);
        let media = media::poll(app, clock, tx);
        let redated = redate(app, clock, tx);
        blocks
            | media_theme
            | viewer
            | archive
            | pdf
            | route
            | media
            | lit_changed
            | band_synced
            | msg_focus
            | focus_changed
            | sidebar_rail
            | redated
    }

    fn switched(app: &mut App, tx: &mut Tx) {
        let tab_shown = std::mem::take(&mut app.preview.tab_shown);
        clear_focus_handoff(app);
        session::sync_reservation(app);
        if !app.preview.enabled && !app.preview.reserves_column_space(app) {
            app.preview.drawer.close(&app.look, tx);
            return;
        }
        if app.preview.enabled && app.preview.current.is_none() {
            session::show_empty_slot_after_switch(app, tab_shown, tx);
        }
    }

    fn tab_hidden(app: &mut App, _tx: &mut Tx) {
        let pending = app.preview.pending_focus.take();
        session::cancel_focus_timer(app);
        app.preview.loader.focus_archive_on_ready = false;
        app.preview.loader.reset_held_retry();
        app.preview.loader.cancel();
        app.preview.raw.clear();
        app.preview.media_checks.stop();
        app.preview.stepped = None;
        app.preview.outgoing_audio_art = None;
        app.preview.viewer.stop();
        app.preview.viewer = Viewer::Empty;
        app.preview.last_content_width = None;
        app.preview.dates.disarm();
        clear_focus_handoff(app);
        app.preview.content_focus = ContentFocus::None;
        session::evict_current(app);
        if let Some((entry, depth)) = pending {
            app.preview.current = Some(entry);
            app.preview.current_depth = depth;
        }
        app.preview.reload_on_tab_shown = app.preview.enabled && app.preview.current.is_some();
    }

    fn tab_shown(app: &mut App, tx: &mut Tx) {
        app.preview.tab_shown = true;
        clear_focus_handoff(app);
        ensure_operations_watch(app);
        let _ = sync_preferences(app);
        if is_relative_header_live(app) && !app.preview.dates.is_armed() {
            tx.wake_after(Duration::ZERO);
        }
        let prefs = shell::preferences(app);
        app.columns.refresh_mirror_preferences(prefs);
        session::sync_reservation(app);
        let reload = std::mem::take(&mut app.preview.reload_on_tab_shown);
        if reload
            && app.preview.enabled
            && app.preview.focus_timer.borrow().is_none()
            && let Some(entry) = app.preview.current.clone()
        {
            load::reload_keeping_view(app, entry);
        }
    }
}

pub(crate) fn current_entry(app: &App) -> Option<&FileEntry> {
    app.preview.current.as_ref()
}

/// Whether the preview drawer currently owns keyboard focus (and shows its own top focus bar).
pub(crate) fn owns_focus(app: &App) -> bool {
    app.preview.drawer.is_open()
        && (app.preview.owns_focus
            || app.preview.drawer.is_find_focused()
            || app.preview.viewer.is_prompt_focused()
            || app.preview.viewer.is_page_input_focused()
            || app.preview.viewer.is_plugin_text_focused()
            || crate::menus::is_preview_text_menu(app))
}

/// Whether focus is currently inside a preview drawer showing an entry from column `depth`.
pub(crate) fn owns_focus_for_depth(app: &App, depth: usize, tx: &Tx) -> bool {
    app.preview.current_depth == Some(depth) && preview_owns_focus(app, tx)
}

/// Whether the preview drawer is currently open.
pub(crate) fn is_open(app: &App) -> bool {
    app.preview.drawer.is_open()
}

pub(crate) fn is_visible(app: &App) -> bool {
    app.preview.drawer.is_open() && !app.preview.drawer.is_suspended()
}

pub(crate) fn arm_focus_handoff(app: &mut App, tx: &mut Tx) {
    app.preview.owns_focus = true;
    app.preview.focus_handoff = Some(FocusHandoff {
        from: tx.focused().map(str::to_owned),
        polls_left: FOCUS_HANDOFF_POLLS,
    });
    tx.wake_after(std::time::Duration::ZERO);
}

pub(super) fn clear_focus_handoff(app: &mut App) {
    app.preview.owns_focus = false;
    app.preview.focus_handoff = None;
}

pub(super) fn wake_if_focus_handoff(app: &App, tx: &mut Tx) {
    if app.preview.focus_handoff.is_some() {
        tx.wake_after(std::time::Duration::ZERO);
    }
}

fn awaiting_viewer_mount(app: &App) -> bool {
    app.preview.drawer.is_open()
        && !app.preview.drawer.is_suspended()
        && (app.preview.loader.is_active()
            || matches!(app.preview.viewer, Viewer::Decoding(_))
            || app.preview.content_focus == ContentFocus::Pending)
}

fn sync_preview_focus(app: &mut App, tx: &mut Tx) -> bool {
    let actual = preview_owns_focus(app, tx);
    if actual {
        app.preview.focus_handoff = None;
    } else if should_hold_focus_handoff(app, tx) {
        return false;
    }
    let changed = app.preview.owns_focus != actual;
    app.preview.owns_focus = actual;
    changed
}

fn should_hold_focus_handoff(app: &mut App, tx: &mut Tx) -> bool {
    let awaiting = awaiting_viewer_mount(app);
    let active_drawer = app.preview.drawer.is_open() && !app.preview.drawer.is_suspended();
    let Some(handoff) = app.preview.focus_handoff.as_mut() else {
        return false;
    };
    let moved_elsewhere = tx.focused() != handoff.from.as_deref();
    if !active_drawer || moved_elsewhere {
        app.preview.focus_handoff = None;
        return false;
    }
    if awaiting {
        return true;
    }
    if handoff.polls_left > 0 {
        handoff.polls_left -= 1;
        tx.wake_after(std::time::Duration::ZERO);
        return true;
    }
    app.preview.focus_handoff = None;
    false
}

fn preview_owns_focus(app: &App, tx: &Tx) -> bool {
    if !app.preview.drawer.is_open() {
        return false;
    }
    if app.preview.drawer.is_find_focused()
        || app.preview.viewer.is_prompt_focused()
        || app.preview.viewer.is_page_input_focused()
        || app.preview.viewer.is_plugin_text_focused_tx(tx)
        || app.preview.viewer.owns_plugin_focus(tx.focused())
        || crate::menus::is_preview_text_menu(app)
    {
        return true;
    }
    tx.focused().is_some_and(is_drawer_focus_key)
}

fn is_drawer_focus_key(key: &str) -> bool {
    key != "preview-grip" && (key == "preview" || key.starts_with("preview-"))
}

fn wrap(app: &App, files: El, frame: &mut Frame<'_, App>) -> El {
    let files_key = shell::view_focus(app).unwrap_or("columns");
    let tenxer = shell::preferences(app).tenxer_mode;
    let text_focused = app.preview.viewer.is_page_input_focused()
        || app.preview.viewer.is_prompt_focused()
        || app.preview.viewer.is_plugin_text_focused();
    let mut drawer =
        PreviewDrawer::new(&app.preview.drawer, |app: &mut App| &mut app.preview.drawer)
            .arrangement(layout::arrangement(app))
            .rules(DrawerRules::STRATA)
            .labels(labels::drawer())
            .open_allowed(!app.browser.is_chooser_mode())
            .files_key(files_key)
            .focused(owns_focus(app))
            .find_keys(keys::find_keys_for(tenxer, text_focused))
            .hosted(&app.preview.viewer, |app: &mut App| &mut app.preview.viewer)
            .on_background_drag(on_background_drag)
            .on_intent(on_intent);

    if app.preview.current.is_some() {
        drawer = drawer
            .header(app.preview.header.clone())
            .drag_source(crate::dnd::binder(app), crate::dnd::preview_drag_source());
        let body = app.preview.viewer.build(app, frame.cx).unwrap_or_else(|| {
            // Keep the slot mounted while a fresh load waits on its 120 ms spinner delay.
            rune::el().key("preview-awaiting").w_full().h_full()
        });
        drawer = drawer.content(app.preview.raw.wrap_body(&app.look, body));
    } else if app.preview.reserves_empty_preview(app) {
        drawer = drawer
            .header(HeaderInfo::new(tr("Preview")))
            .placeholder(tr("No preview for this selection"));
    }

    drawer
        .build(files, &app.look, frame.cx)
        .on_layout_tx(layout::on_split_layout)
}

fn on_background_drag(app: &mut App, d: &mut rune::Drag, clears: bool, tx: &mut Tx) {
    if session::browsing_columns(app) {
        crate::columns::view(app).origin_drag(app, (d, clears), tx);
    } else if session::browsing_icons(app) {
        crate::icons::origin_drag(app, d, clears, tx);
    } else {
        crate::list::origin_drag(app, d, clears, tx);
    }
    if needs_post_drag_settle(d.phase, clears) {
        shell::publish(app);
        shell::settle(app, tx);
    }
}

fn needs_post_drag_settle(phase: rune::Phase, clears: bool) -> bool {
    if phase == rune::Phase::Up {
        return true;
    }
    phase == rune::Phase::Down && clears
}

fn on_intent(app: &mut App, intent: DrawerIntent, tx: &mut Tx) {
    match intent {
        DrawerIntent::Closed => {
            app.preview.dismissed = true;
            app.preview.enabled = false;
            app.preview.child_pane = false;
            session::clear_target(app, tx);
        }
        DrawerIntent::Open => {
            open_current(app);
            shell::settle(app, tx);
        }
        DrawerIntent::ShowView(view) => show_document_view(app, view, tx),
        DrawerIntent::SetWrap(wrap) => {
            app.preview.viewer.set_wrap(wrap);
            shell::saved(app).change(|settings| settings.preview_text_wrap = wrap);
        }
        DrawerIntent::Suspend(suspended) => on_suspend(app, suspended, tx),
        DrawerIntent::EmptySlotPressed => {
            app.columns.clear_selection();
            tx.focus(crate::columns::VIEW, false);
        }
        DrawerIntent::FocusWithin(_) => sync_drawer_focus(app, tx),
        _ => {}
    }
}

fn sync_drawer_focus(app: &mut App, tx: &mut Tx) {
    if !sync_preview_focus(app, tx) {
        tx.live_only();
    }
}

fn show_document_view(app: &mut App, view: DocumentView, tx: &mut Tx) {
    if view == DocumentView::Rendered && app.preview.viewer.take_render_pending() {
        if let Some(entry) = app.preview.current.clone() {
            load::reload_rendered(app, entry);
        }
        return;
    }
    if app.preview.viewer.show_view(view) {
        app.preview.document_view = view;
        if app.preview.drawer.is_finding() {
            let query = app.preview.drawer.find_query().to_owned();
            app.preview.viewer.find(&query);
            tx.wake_after(std::time::Duration::ZERO);
        }
    }
}

fn on_suspend(app: &mut App, suspended: bool, tx: &mut Tx) {
    if suspended {
        suspend_drawer(app, tx);
    } else {
        resume_drawer(app, tx);
    }
}

fn suspend_drawer(app: &mut App, tx: &mut Tx) {
    clear_focus_handoff(app);
    app.preview.outgoing_audio_art = None;
    if app.preview.dates.disarm() {
        tx.wake_after(Duration::ZERO);
    }
    if app.preview.loader.is_active() {
        app.preview.loader.cancel();
        app.preview.loader.defer_on_resume = true;
    }
    match &mut app.preview.viewer {
        Viewer::Media(media) => {
            if media.suspend(tx.clock()) {
                tx.wake_after(std::time::Duration::ZERO);
            }
        }
        Viewer::Model(model) => {
            if model.cancel_render() {
                app.preview.loader.defer_on_resume = true;
            }
        }
        Viewer::Route(route) => {
            route.state.pause();
            if route.cancel_render() {
                app.preview.loader.defer_on_resume = true;
            }
        }
        _ => {}
    }
}

fn resume_drawer(app: &mut App, tx: &mut Tx) {
    if session::browsing_columns(app) {
        app.columns.reveal_active(&app.look, tx);
    }
    let reload = std::mem::replace(&mut app.preview.loader.defer_on_resume, false);
    if !app.preview.enabled {
        return;
    }
    if refresh_header(app) || (is_relative_header_live(app) && !app.preview.dates.is_armed()) {
        tx.wake_after(Duration::ZERO);
    }
    if reload {
        if let Some(entry) = app.preview.current.clone() {
            load::resume_deferred(app, entry);
        }
        return;
    }
    if let Viewer::Media(media) = &mut app.preview.viewer
        && media.resume(tx.clock())
    {
        tx.wake_after(std::time::Duration::ZERO);
    }
}

/// Records an external open so an in-flight load will not autoplay beside the
/// player, pauses a matching media preview, and returns its video handoff time.
pub(crate) fn prepare_handoff(app: &mut App, location: &Location, tx: &mut Tx) -> Option<Duration> {
    app.preview.handed_off = Some(location.clone());
    if app
        .preview
        .current
        .as_ref()
        .is_none_or(|entry| entry.location != *location)
    {
        return None;
    }
    media::prepare_handoff(app, tx)
}

pub(super) fn open_current(app: &mut App) {
    if app.browser.is_chooser_mode() {
        return;
    }
    if let Some(location) = app
        .preview
        .current
        .as_ref()
        .map(|entry| entry.location.clone())
    {
        app.browser.open_location(location);
    }
}

/// Whether the Appearance popover's "Preview panel" toggle is pressed.
pub(crate) fn panel_pressed(app: &App) -> bool {
    app.preview.enabled || app.preview.reserves_column_space(app)
}

/// Closes an open preview on Escape (`Stage::Dismissal`), returning whether one closed.
pub(crate) fn dismiss_escape(app: &mut App, tx: &mut Tx) -> bool {
    if !app.preview.enabled {
        return false;
    }
    session::close(app, tx);
    if let Some(view) = shell::view_focus(app) {
        tx.focus(view, true);
    }
    true
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum DocumentScroll {
    Line(i32),
    HalfPage(i32),
    Page(i32),
    Start,
    End,
}

/// Default line-scroll step in points when a viewer has no line-height metric of its own.
const DOCUMENT_LINE_STEP: f32 = 40.0;

pub(crate) fn scroll_document(app: &mut App, motion: DocumentScroll, tx: &mut Tx) -> bool {
    if !app.preview.enabled {
        return false;
    }
    let Some(target) = app.preview.viewer.scroll_target() else {
        return false;
    };
    let page = target.pos.viewport[1].max(1.0);
    match motion {
        DocumentScroll::Line(dir) => {
            let step = line_scroll_step(app, target.kind, page);
            tx.scroll_to_y(
                target.key,
                (target.pos.offset[1] + dir as f32 * step).max(0.0),
            );
        }
        DocumentScroll::HalfPage(dir) => {
            let y = (target.pos.offset[1] + dir as f32 * (page * 0.5)).max(0.0);
            tx.scroll_to_y(target.key, y);
        }
        DocumentScroll::Page(dir) => tx.scroll_page(target.key, dir),
        DocumentScroll::Start => scroll_target_edge(app, &target, false, tx),
        DocumentScroll::End => scroll_target_edge(app, &target, true, tx),
    }
    true
}

fn scroll_target_edge(app: &App, target: &viewer::ScrollTarget, end: bool, tx: &mut Tx) {
    match target.kind {
        viewer::ScrollTargetKind::Code => {
            let _ = app.preview.viewer.scroll_code_edge(end, tx);
        }
        viewer::ScrollTargetKind::Document => {
            if !app.preview.viewer.scroll_document_edge(end, tx) {
                if end {
                    tx.scroll_to_bottom_instant(target.key.clone());
                } else {
                    tx.scroll_to_y(target.key.clone(), 0.0);
                }
            }
        }
        viewer::ScrollTargetKind::Pdf => {
            tx.scroll_to_y(target.key.clone(), if end { f32::MAX } else { 0.0 });
        }
    }
}

fn line_scroll_step(app: &App, kind: viewer::ScrollTargetKind, page: f32) -> f32 {
    if kind == viewer::ScrollTargetKind::Code {
        let ty = &app.look.kit.ty;
        return rune::TextStyle {
            size: ty.body.size,
            ..ty.mono
        }
        .line_px();
    }
    if page > 1.0 {
        (page / 10.0).clamp(24.0, DOCUMENT_LINE_STEP)
    } else {
        DOCUMENT_LINE_STEP
    }
}

pub(crate) fn scroll_lines(app: &mut App, lines: i32, tx: &mut Tx) -> bool {
    scroll_document(app, DocumentScroll::Line(lines), tx)
}

pub(crate) fn in_document_body(app: &App, at: &Situation) -> bool {
    let available = app.preview.enabled
        && !app.preview.drawer.is_find_focused()
        && !app.preview.viewer.is_prompt_focused()
        && !app.preview.viewer.is_page_input_focused()
        && !at.within("preview-grip");
    available && is_document_viewer(&app.preview.viewer) && focused_in_document_body(at)
}

fn is_document_viewer(viewer: &Viewer) -> bool {
    matches!(
        viewer,
        Viewer::Code(_) | Viewer::Document(_) | Viewer::Pdf(_)
    )
}

fn focused_in_document_body(at: &Situation) -> bool {
    const KEYS: [&str; 4] = [
        viewer::CODE_KEY,
        document::DOCUMENT_KEY,
        pdf::PDF_KEY,
        sheet::SHEET_KEY,
    ];
    KEYS.iter().any(|key| at.within(key))
        || at.focused() == Some(strata_components::preview_drawer::BODY_KEY)
}

/// Whether the open preview supports in-preview find (code, documents, sheets, and loaded PDFs).
pub(crate) fn is_searchable(app: &App) -> bool {
    app.preview.enabled && app.preview.viewer.searchable()
}

/// Element keys of viewer body surfaces (as opposed to interactive buttons, sliders, or links).
const BODY_KEYS: &[&str] = &[
    viewer::CODE_KEY,
    document::DOCUMENT_KEY,
    sheet::SHEET_KEY,
    pdf::PDF_KEY,
    image::IMAGE_KEY,
    "preview-image-picture",
    model::MODEL_KEY,
    "preview-model-picture",
    route::ROUTE_KEY,
    "preview-route-picture",
    media::MEDIA_KEY,
    "preview-media-frame",
    archive::ARCHIVE_KEY,
    plugin::PLUGIN_SIMPLE_KEY,
    plugin::PLUGIN_PANEL_KEY,
    plugin::PLUGIN_ERROR_KEY,
    viewer::MESSAGE_KEY,
    strata_components::preview_drawer::BODY_KEY,
    "preview-loading",
    "preview-awaiting",
];

/// Whether keyboard focus is on an interactive preview control (button, slider, link, divider)
/// rather than a viewer's main body surface.
pub(crate) fn is_control_focus(at: &Situation) -> bool {
    at.focused().is_some_and(|key| !BODY_KEYS.contains(&key))
}

/// Whether the open preview is showing a media player (whose own transport owns `J`/`K`).
pub(crate) fn is_media_preview(app: &App) -> bool {
    app.preview.enabled && matches!(app.preview.viewer, Viewer::Media(_))
}

pub(crate) fn in_archive_tree(app: &App, at: &Situation) -> bool {
    app.preview.enabled
        && matches!(app.preview.viewer, Viewer::Archive(_))
        && at.focused() == Some(archive::ARCHIVE_KEY)
}

pub(crate) fn select_archive_edge(app: &mut App, last: bool, tx: &mut Tx) -> bool {
    if !app.preview.enabled {
        return false;
    }
    if app.preview.viewer.select_archive_edge(last, tx) {
        tx.wake_after(Duration::ZERO);
        true
    } else {
        false
    }
}

pub(crate) fn archive_up(app: &mut App, tx: &mut Tx) -> bool {
    if !app.preview.enabled {
        return false;
    }
    if app.preview.viewer.archive_up(tx) {
        tx.wake_after(Duration::ZERO);
        true
    } else {
        false
    }
}

pub(crate) fn has_message_open_action(app: &App) -> bool {
    app.preview.enabled
        && !app.browser.is_chooser_mode()
        && matches!(app.preview.viewer, Viewer::Message { can_open: true, .. })
}

pub(crate) fn is_message_open_focused(app: &App, at: &Situation) -> bool {
    has_message_open_action(app) && at.focused() == Some(viewer::OPEN_EXTERNAL_KEY)
}

pub(crate) fn in_message_body(app: &App, at: &Situation) -> bool {
    has_message_open_action(app)
        && matches!(
            at.focused(),
            Some(viewer::MESSAGE_KEY | strata_components::preview_drawer::BODY_KEY)
        )
}

pub(crate) fn focus_message_open(app: &mut App, tx: &mut Tx) -> bool {
    if !has_message_open_action(app) {
        return false;
    }
    app.preview.content_focus = ContentFocus::None;
    tx.focus(viewer::OPEN_EXTERNAL_KEY, true);
    tx.wake_after(Duration::ZERO);
    true
}

pub(crate) fn has_top(app: &App) -> bool {
    app.preview.enabled
        && matches!(
            app.preview.viewer,
            viewer::Viewer::Code(_)
                | viewer::Viewer::Document(_)
                | viewer::Viewer::Pdf(_)
                | viewer::Viewer::Archive(_)
        )
}

pub(crate) fn to_top(app: &mut App, tx: &mut Tx) {
    if matches!(app.preview.viewer, viewer::Viewer::Archive(_)) {
        let _ = select_archive_edge(app, false, tx);
        return;
    }
    let _ = scroll_document(app, DocumentScroll::Start, tx);
}

pub(super) fn open_text_context_menu(
    app: &mut App,
    at: strata_components::contract::Point,
    tx: &mut Tx,
) {
    let Some(snapshot) = app.preview.viewer.text_menu_info(tx.text_selection()) else {
        return;
    };
    crate::menus::open_preview_text(
        app,
        crate::menus::PreviewTextRequest {
            stamp: snapshot.stamp,
            anchor: at,
            focus_key: snapshot.focus_key,
            selected: snapshot.selected,
            restore: snapshot.restore,
            can_select_all: snapshot.can_select_all,
        },
        tx,
    );
}

fn is_current_text_viewer(app: &App, stamp: crate::menus::TextViewerStamp) -> bool {
    app.preview.enabled
        && app.preview.drawer.is_open()
        && app.preview.viewer.text_viewer_stamp() == Some(stamp)
}

fn needs_selection_restore(
    app: &App,
    saved: &crate::menus::SavedPreviewSelection,
    tx: &Tx,
) -> bool {
    match saved {
        crate::menus::SavedPreviewSelection::CodeRange(..) => {
            tx.text_selection().is_none()
                || app
                    .preview
                    .viewer
                    .code_state()
                    .is_some_and(|code| code.keyboard_selection().is_none())
        }
        crate::menus::SavedPreviewSelection::DocumentRange(..) => {
            tx.text_selection().is_none()
                || app
                    .preview
                    .viewer
                    .document_state()
                    .is_some_and(|doc| doc.keyboard_selection().is_none())
        }
        crate::menus::SavedPreviewSelection::All
        | crate::menus::SavedPreviewSelection::Node(..) => tx.text_selection().is_none(),
    }
}

fn reconcile_stale_text_menu(app: &mut App, tx: &mut Tx) {
    app.preview.focus_handoff = None;
    app.preview.owns_focus = preview_owns_focus(app, tx);
    tx.wake_after(std::time::Duration::ZERO);
}

pub(crate) fn run_text_menu_action(
    app: &mut App,
    action: &str,
    outcome: &crate::menus::PreviewTextMenuOutcome<'_>,
    tx: &mut Tx,
) {
    let current = is_current_text_viewer(app, outcome.stamp);
    match action {
        "copy" => {
            if let Some(text) = outcome.selected
                && !text.is_empty()
            {
                tx.copy(text.to_owned());
            }
            if current
                && let Some(saved) = outcome.restore
                && needs_selection_restore(app, saved, tx)
            {
                app.preview.viewer.restore_text_selection(saved, tx);
            }
        }
        "select-all" if current => {
            let _ = app.preview.viewer.select_all_text(tx);
        }
        _ => {}
    }
    if current {
        tx.focus(outcome.focus_key, false);
        arm_focus_handoff(app, tx);
    } else {
        reconcile_stale_text_menu(app, tx);
    }
}

pub(crate) fn dismiss_text_menu(
    app: &mut App,
    outcome: &crate::menus::PreviewTextMenuOutcome<'_>,
    tx: &mut Tx,
) {
    if !is_current_text_viewer(app, outcome.stamp) {
        reconcile_stale_text_menu(app, tx);
        return;
    }
    if let Some(saved) = outcome.restore
        && needs_selection_restore(app, saved, tx)
    {
        app.preview.viewer.restore_text_selection(saved, tx);
    }
    tx.focus(outcome.focus_key, false);
    arm_focus_handoff(app, tx);
}

/// The listing takes the keys back; the drawer stays open (`return_from_preview`).
pub(crate) fn return_to_files(app: &mut App) {
    clear_focus_handoff(app);
    app.preview.drawer.focus_files();
}

/// Immediately focuses the listing view while keeping the preview drawer open.
pub(crate) fn return_to_files_now(app: &mut App, tx: &mut Tx) {
    clear_focus_handoff(app);
    app.preview.content_focus = ContentFocus::None;
    if let Some(view) = shell::view_focus(app) {
        tx.focus(view, true);
    }
    tx.wake_after(std::time::Duration::ZERO);
}

/// Releases keyboard focus from the preview drawer back to the active listing when leaving
/// 10xer mode, keeping the drawer open. Leaves focus untouched while a modal, popover, or menu
/// holds the keyboard.
pub(crate) fn release_focus_on_mode_exit(app: &mut App, tx: &mut Tx) {
    let at = Situation::of(app, tx);
    let held_by_overlay = matches!(
        at.holds(),
        Some(Holds::Modal { .. } | Holds::Popover | Holds::Menu)
    );
    let pending_handoff = app
        .preview
        .focus_handoff
        .as_ref()
        .is_some_and(|handoff| tx.focused() == handoff.from.as_deref());
    let preview_focused = !held_by_overlay
        && app.preview.drawer.is_open()
        && (preview_owns_focus(app, tx) || at.within("preview") || pending_handoff);
    clear_focus_handoff(app);
    app.preview.content_focus = ContentFocus::None;
    app.preview.loader.focus_archive_on_ready = false;
    app.preview.loader.focus_archive_request = None;
    if preview_focused && let Some(view) = shell::view_focus(app) {
        tx.focus_when_shown(view, true);
        tx.wake_after(std::time::Duration::ZERO);
    }
}

pub(crate) fn toggle_entry(
    app: &mut App,
    entry: Option<FileEntry>,
    depth: Option<usize>,
    tx: &mut Tx,
) {
    session::toggle(app, entry, depth, tx);
}

/// Toggles the file preview from 10xer's `i`, keeping focus in the listing.
/// Returns `false` when preview is closed and `entry` has no quick preview target.
pub(crate) fn toggle_file_without_focus(
    app: &mut App,
    entry: FileEntry,
    depth: Option<usize>,
    tx: &mut Tx,
) -> bool {
    if app.preview.enabled {
        session::close(app, tx);
        return true;
    }
    let Some(target) = preview_target(Some(entry)) else {
        return false;
    };
    session::show(app, target, depth, tx);
    true
}

/// Clears the preview's current target when navigating to a folder from the search palette.
pub(crate) fn clear_search_target(app: &mut App, tx: &mut Tx) {
    session::clear_target(app, tx);
}

/// Opens the preview drawer for a file chosen in the search palette when `search_open_files_directly` is off.
pub(crate) fn show_search_file(app: &mut App, path: &Path, name: String, tx: &mut Tx) {
    let native_name = path.file_name().unwrap_or_default().to_os_string();
    let entry = FileEntry {
        location: Location::local(path.to_path_buf()),
        native_name,
        thumbnail_path: None,
        display_name: name,
        kind: EntryKind::File,
        size: MetadataValue::Unknown,
        modified_unix_seconds: MetadataValue::Unknown,
        created_unix_seconds: MetadataValue::Unknown,
        recent_unix_seconds: MetadataValue::Unknown,
        is_hidden: false,
        mode: MetadataValue::Unknown,
        image_dimensions: MetadataValue::Unknown,
        child_count: MetadataValue::Unknown,
        duration_seconds: MetadataValue::Unknown,
        listable: MetadataValue::Unknown,
        recent_uri: None,
    };
    session::show(app, entry, app.browser.active_depth(), tx);
}

pub(crate) fn show_entry(app: &mut App, entry: FileEntry, depth: Option<usize>, tx: &mut Tx) {
    keys::enter_entry(app, entry, depth, tx);
}

/// Whether single clicks open files in the currently shown view.
pub(crate) fn one_click_files_in_shown_view(app: &App) -> bool {
    if app.browser.is_chooser_mode() {
        return false;
    }
    let settings = shell::preferences(app);
    let modes = if session::browsing_columns(app) {
        crate::clicks::columns(settings)
    } else if session::browsing_icons(app) {
        crate::clicks::icons(settings)
    } else {
        crate::clicks::list(settings)
    };
    crate::clicks::one_click_files(modes)
}

pub(crate) fn preview_target(entry: Option<FileEntry>) -> Option<FileEntry> {
    entry.filter(entry_supports_quick_preview)
}

pub(crate) fn entry_supports_quick_preview(entry: &FileEntry) -> bool {
    if !matches!(entry.kind, EntryKind::File | EntryKind::FileSymbolicLink) {
        return false;
    }
    if strata_fs::services::is_model(entry)
        || strata_fs::services::route_preview::RouteFormat::for_name(&entry.native_name).is_some()
        || strata_preview::sandbox::CoverFormat::for_name(&entry.native_name).is_some()
    {
        return entry.location.native_path().is_some();
    }
    let native_path = entry.location.native_path();
    let (content_type, uncertain) =
        strata_fs::services::guess_content_type(Path::new(&entry.native_name));
    let content = strata_fs::services::content_family(&content_type);
    if strata_fs::services::table::is_workbook(&content_type, &entry.native_name)
        || strata_preview::sandbox::DocumentFormat::for_file(&content_type, &entry.native_name)
            .is_some()
    {
        return native_path.is_some();
    }
    if native_path.is_none() && remote_unsupported(&content, &entry.native_name) {
        return false;
    }
    if native_path.is_some()
        && strata_fs::services::archive_preview_format(&entry.native_name).is_some()
    {
        return true;
    }
    if native_path.is_some()
        && crate::plugins::has_matching_preview_plugin(entry, Some(&content_type))
    {
        return true;
    }
    !matches!(content, PreviewContent::Unsupported)
        || uncertain
        || gio::content_type_is_a(&content_type, "text/plain")
        || strata_fs::services::has_plain_text_extension(&entry.native_name)
        || strata_fs::services::is_extensionless_dotfile(&entry.native_name)
}

fn remote_unsupported(content: &PreviewContent, native_name: &std::ffi::OsStr) -> bool {
    matches!(content, PreviewContent::Pdf { .. })
        || (matches!(content, PreviewContent::Media)
            && !strata_fs::services::supports_remote_video(native_name))
}

pub(super) fn ensure_operations_watch(app: &mut App) {
    if app.preview.operations.is_some() {
        return;
    }
    let weak = app.preview.loader.later.downgrade();
    let subscription = file_activity::observe(move |notice| {
        let Some(later) = weak.upgrade() else {
            return;
        };
        match notice {
            Notice::Releasing(roots) => {
                let roots = roots.to_vec();
                later
                    .then(move |app: &mut App, tx: &mut Tx| release_for_operation(app, &roots, tx));
                crate::host::queues::wake_pending();
            }
            Notice::Lifted(_) => {
                later.then(resume_after_operation);
                crate::host::queues::wake_pending();
            }
            Notice::Ended(_) => {}
        }
    });
    app.preview.operations = Some(subscription);
}

fn release_for_operation(app: &mut App, roots: &[std::path::PathBuf], tx: &mut Tx) -> bool {
    let changing = app.preview.current.as_ref().is_some_and(|entry| {
        entry
            .local_thumbnail_path()
            .is_some_and(|path| roots.iter().any(|root| path.starts_with(root)))
    });
    if !changing {
        return false;
    }
    let depth = app.preview.current_depth;
    session::clear_target(app, tx);
    app.preview.released_from = Some(Released::Depth(depth));
    true
}

fn resume_after_operation(app: &mut App, tx: &mut Tx) -> bool {
    let Some(released) = app.preview.released_from.clone() else {
        return false;
    };
    match released {
        Released::Depth(depth) => resume_released_depth(app, depth, tx),
        Released::Entry { entry, depth } => resume_released_entry(app, *entry, depth, tx),
    }
}

fn resume_released_depth(app: &mut App, depth: Option<usize>, tx: &mut Tx) -> bool {
    if !app.preview.enabled {
        app.preview.released_from = None;
        return false;
    }
    let depth = depth.or_else(|| app.browser.active_depth());
    let entry = depth
        .and_then(|d| app.browser.cursor_entry(d))
        .and_then(|entry| preview_target(Some(entry)));
    if entry
        .as_ref()
        .and_then(FileEntry::local_thumbnail_path)
        .is_some_and(file_activity::is_changing)
    {
        return false;
    }
    app.preview.released_from = None;
    if let Some(entry) = entry {
        session::show_after_focus_change(app, entry, depth, tx);
        tx.wake_after(std::time::Duration::ZERO);
        return true;
    }
    false
}

fn resume_released_entry(
    app: &mut App,
    entry: FileEntry,
    depth: Option<usize>,
    tx: &mut Tx,
) -> bool {
    let still_target = app.preview.enabled
        && app
            .preview
            .current
            .as_ref()
            .is_some_and(|current| current.location == entry.location);
    if !still_target {
        app.preview.released_from = None;
        return false;
    }
    if entry
        .local_thumbnail_path()
        .is_some_and(file_activity::is_changing)
    {
        return false;
    }
    app.preview.released_from = None;
    if app.preview.drawer.is_open() {
        load::reload_keeping_view(app, entry);
    } else {
        session::show(app, entry, depth, tx);
    }
    tx.wake_after(std::time::Duration::ZERO);
    true
}
