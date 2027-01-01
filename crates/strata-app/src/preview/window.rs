// SPDX-License-Identifier: MIT

use std::{
    cell::RefCell,
    collections::HashMap,
    rc::Rc,
    sync::atomic::{AtomicU64, Ordering},
    time::Duration,
};

use rune::{AppHandle, El, Tx, WindowHandle};
use strata_components::{
    header::{Shown, WindowAction, WindowButtons, WindowChrome, WindowControls},
    preview_drawer::{DrawerRules, HeaderInfo, PreviewDrawer, PreviewTarget},
};
use strata_core::{
    i18n::tr,
    model::{FileEntry, Location},
};
use strata_desktop::settings::PreviewDestination;

use super::{
    DocumentScroll, SavedPanelState, keys, labels, load, preview_target, session, viewer::Viewer,
};
use crate::{
    App, filter,
    settings::Saved,
    shell,
    slots::{Frame, Later},
};

const FOCUS_PREVIEW_DELAY: Duration = Duration::from_millis(75);
pub(crate) const WINDOW_SIZE: (f32, f32) = (640.0, 580.0);
pub(crate) const WINDOW_MIN_SIZE: (f32, f32) = (360.0, 320.0);

fn next_generation() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

/// What the active browser selection asks a standalone preview window to display.
#[derive(Clone, Debug)]
pub(crate) enum WindowSelection {
    /// Folder, empty selection, multiple selection, or disconnected column.
    Cleared,
    /// One file that Strata cannot preview.
    Unsupported {
        entry: FileEntry,
        depth: Option<usize>,
    },
    /// One previewable file.
    Supported {
        entry: FileEntry,
        depth: Option<usize>,
    },
}

/// Snapshot pushed from the owning browser window into its standalone preview window.
#[derive(Clone, Debug)]
pub(crate) struct ShowPayload {
    pub(crate) target: WindowSelection,
    pub(crate) listing: Option<(Vec<FileEntry>, bool)>,
    pub(crate) cursor: Option<Location>,
    pub(crate) focus_content: bool,
    /// The place in the file a search result opens at.
    pub(crate) jump: Option<PreviewTarget>,
}

/// Request queued by a browser window when opening its standalone preview window.
pub(crate) struct PendingOpen {
    pub(crate) generation: u64,
    pub(crate) browser_id: u64,
    pub(crate) browser_key: String,
    pub(crate) browser_later: Later<App>,
    pub(crate) browser_window: Option<WindowHandle>,
    pub(crate) settings: Saved,
    pub(crate) focus_on_open: bool,
    pub(crate) initial: ShowPayload,
    pub(crate) link: Rc<RefCell<WindowLink>>,
}

/// Runtime handles attached to a [`WindowLink`] once a preview window starts.
pub(crate) struct RuntimeBinding {
    pub(crate) generation: u64,
    pub(crate) later: Later<App>,
    pub(crate) handle: Option<AppHandle<App>>,
    pub(crate) window: Option<WindowHandle>,
    pub(crate) key: Option<String>,
}

/// State held on a standalone preview window's [`shell::Window`] linking it back to its browser.
pub(crate) struct PreviewWindowHost {
    pub(crate) generation: u64,
    pub(crate) browser_id: u64,
    pub(crate) browser_key: String,
    pub(crate) browser_later: Later<App>,
    pub(crate) browser_window: Option<WindowHandle>,
    pub(crate) link: Rc<RefCell<WindowLink>>,
    pub(crate) source_depth: Option<usize>,
    pub(crate) source_listing: Option<(Vec<FileEntry>, bool)>,
    pub(crate) source_cursor: Option<Location>,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum ActiveMedia {
    #[default]
    None,
    Media,
    Route,
}

/// Shared coordination between one browser window and its owned preview window.
#[derive(Default)]
pub(crate) struct WindowLink {
    generation: u64,
    open: bool,
    pending_open: Option<PendingOpen>,
    preview_later: Option<Later<App>>,
    preview_handle: Option<AppHandle<App>>,
    preview_window: Option<WindowHandle>,
    preview_key: Option<String>,
    close_requested: bool,
    focus_requested: bool,
    browser_focus_return: bool,
    focus_timer: Option<glib::SourceId>,
    active_media: ActiveMedia,
    video_position: Option<(Location, Duration)>,
}

impl WindowLink {
    fn cancel_timer(&mut self) {
        if let Some(source) = self.focus_timer.take() {
            source.remove();
        }
    }

    fn reset_open_state(&mut self) {
        self.cancel_timer();
        self.open = false;
        self.pending_open = None;
        self.preview_later = None;
        self.preview_handle = None;
        self.preview_window = None;
        self.preview_key = None;
        self.focus_requested = false;
        self.active_media = ActiveMedia::None;
        self.video_position = None;
    }
}

thread_local! {
    static LINKS: RefCell<HashMap<u64, Rc<RefCell<WindowLink>>>> = RefCell::new(HashMap::new());
}

fn existing_link(browser_id: u64) -> Option<Rc<RefCell<WindowLink>>> {
    LINKS.with(|links| links.borrow().get(&browser_id).cloned())
}

fn link_for(browser_id: u64) -> Rc<RefCell<WindowLink>> {
    LINKS.with(|links| {
        links
            .borrow_mut()
            .entry(browser_id)
            .or_insert_with(|| Rc::new(RefCell::new(WindowLink::default())))
            .clone()
    })
}

/// Whether `app` is configured to open previews in a separate window (never true in choosers
/// or inside a preview window itself).
pub(crate) fn uses_window(app: &App) -> bool {
    !app.browser.is_chooser_mode()
        && !app.is_preview_window()
        && shell::preferences(app).preview_destination == PreviewDestination::Window
}

/// Whether single-click file previews are active for `app`.
pub(crate) fn single_click_enabled(app: &App) -> bool {
    shell::preferences(app).single_click_previews && !uses_window(app)
}

/// Whether `browser_id` currently owns an open (or opening) preview window.
pub(crate) fn is_open_for(browser_id: u64) -> bool {
    existing_link(browser_id).is_some_and(|link| link.borrow().open)
}

/// Whether `browser_id`'s open preview window currently displays a media player (`Viewer::Media`).
pub(crate) fn is_media_player_for(browser_id: u64) -> bool {
    existing_link(browser_id).is_some_and(|link| {
        let link = link.borrow();
        link.open && link.active_media == ActiveMedia::Media
    })
}

/// Whether `browser_id`'s open preview window currently accepts transport controls (`Media` or `Route`).
pub(crate) fn is_transport_for(browser_id: u64) -> bool {
    existing_link(browser_id).is_some_and(|link| {
        let link = link.borrow();
        link.open && link.active_media != ActiveMedia::None
    })
}

pub(crate) fn take_pending_open(browser_id: u64) -> Option<PendingOpen> {
    existing_link(browser_id).and_then(|link| link.borrow_mut().pending_open.take())
}

pub(crate) fn take_focus_request(browser_id: u64) -> bool {
    existing_link(browser_id).is_some_and(|link| {
        let mut link = link.borrow_mut();
        std::mem::take(&mut link.focus_requested)
    })
}

pub(crate) fn take_close_request(browser_id: u64) -> bool {
    existing_link(browser_id).is_some_and(|link| {
        let mut link = link.borrow_mut();
        std::mem::take(&mut link.close_requested)
    })
}

#[cfg(any(test, feature = "qa"))]
pub(crate) fn take_browser_focus_return(browser_id: u64) -> bool {
    existing_link(browser_id).is_some_and(|link| {
        let mut link = link.borrow_mut();
        std::mem::take(&mut link.browser_focus_return)
    })
}

pub(crate) fn attach_runtime(link: &Rc<RefCell<WindowLink>>, binding: RuntimeBinding) {
    let mut state = link.borrow_mut();
    if state.generation != binding.generation || !state.open {
        return;
    }
    state.preview_later = Some(binding.later);
    state.preview_handle = binding.handle;
    state.preview_window = binding.window;
    state.preview_key = binding.key;
}

pub(crate) fn bind_window_handle(
    link: &Rc<RefCell<WindowLink>>,
    generation: u64,
    window: WindowHandle,
    key: String,
) {
    let mut state = link.borrow_mut();
    if state.generation != generation || !state.open {
        return;
    }
    state.preview_window = Some(window);
    state.preview_key = Some(key);
}

/// Drops the link for a browser window that closed.
pub(crate) fn forget_browser(browser_id: u64) {
    close_for_browser(browser_id);
    LINKS.with(|links| {
        links.borrow_mut().remove(&browser_id);
    });
}

/// Classifies the browser's current single-file selection for Window mode.
pub(crate) fn window_selection(app: &App) -> WindowSelection {
    if let Some(depth) = filter::targets::showing_depth(app) {
        if app.browser.column_disconnected(depth) {
            return WindowSelection::Cleared;
        }
        return filter_selection(app, depth);
    }
    let Some(depth) = app.browser.active_depth() else {
        return WindowSelection::Cleared;
    };
    if app.browser.column_disconnected(depth) {
        return WindowSelection::Cleared;
    }
    let count = app.browser.selected_count();
    if count > 1 {
        return WindowSelection::Cleared;
    }
    if count == 1 {
        let entry = app.browser.selected_entries().into_iter().next();
        return classify_entry(entry, Some(depth));
    }
    if shell::preferences(app).tenxer_mode {
        let entry = app.browser.cursor_entry(depth);
        return classify_entry(entry, Some(depth));
    }
    WindowSelection::Cleared
}

fn filter_selection(app: &App, depth: usize) -> WindowSelection {
    let Some((selected, _)) = filter::targets::selected_with_depth(app) else {
        return WindowSelection::Cleared;
    };
    if selected.len() > 1 {
        return WindowSelection::Cleared;
    }
    if selected.len() == 1 {
        return classify_entry(selected.into_iter().next(), Some(depth));
    }
    if shell::preferences(app).tenxer_mode {
        let entry = filter::targets::under_cursor(app).map(|(_, entry)| entry);
        return classify_entry(entry, Some(depth));
    }
    WindowSelection::Cleared
}

pub(crate) fn classify_entry(entry: Option<FileEntry>, depth: Option<usize>) -> WindowSelection {
    let Some(entry) = entry else {
        return WindowSelection::Cleared;
    };
    if entry.is_directory() {
        return WindowSelection::Cleared;
    }
    if super::entry_supports_quick_preview(&entry) {
        WindowSelection::Supported { entry, depth }
    } else {
        WindowSelection::Unsupported { entry, depth }
    }
}

fn build_payload(app: &App, target: WindowSelection, focus_content: bool) -> ShowPayload {
    let depth = match &target {
        WindowSelection::Supported { depth, .. } | WindowSelection::Unsupported { depth, .. } => {
            *depth
        }
        WindowSelection::Cleared => None,
    };
    let listing = depth.and_then(|d| labels::listing_at_depth(app, d));
    let cursor = match &target {
        WindowSelection::Supported { entry, .. } | WindowSelection::Unsupported { entry, .. } => {
            Some(entry.location.clone())
        }
        WindowSelection::Cleared => None,
    };
    ShowPayload {
        target,
        listing,
        cursor,
        focus_content,
        jump: None,
    }
}

fn wake_preview_handle(handle: Option<&AppHandle<App>>) {
    if let Some(handle) = handle {
        handle.update_if(crate::host::windowed::pump);
    }
    crate::host::queues::wake_pending();
}

fn queue_show(link: &mut WindowLink, payload: ShowPayload) -> Option<Option<AppHandle<App>>> {
    if let Some(pending) = &mut link.pending_open {
        if payload.focus_content {
            pending.focus_on_open = true;
        }
        let waiting = pending.initial.jump;
        let same_file = pending.initial.cursor == payload.cursor;
        pending.initial = payload;
        if same_file {
            pending.initial.jump = pending.initial.jump.or(waiting);
        }
        return None;
    }
    let later = link.preview_later.as_ref()?;
    later.then(move |app: &mut App, tx: &mut Tx| apply_show(app, payload, tx));
    Some(link.preview_handle.clone())
}

/// Opens the browser's preview window if closed, or updates it if already open.
pub(crate) fn open_or_update(
    app: &mut App,
    target: WindowSelection,
    focus_on_open: bool,
    tx: &mut Tx,
) {
    let payload = build_payload(app, target, focus_on_open);
    open_with(app, payload, tx);
}

/// Opens or updates the preview window for a search result, at the place in the file it names.
pub(super) fn open_at_target(
    app: &mut App,
    target: WindowSelection,
    jump: Option<PreviewTarget>,
    tx: &mut Tx,
) {
    let payload = ShowPayload {
        jump,
        ..build_payload(app, target, false)
    };
    open_with(app, payload, tx);
}

fn open_with(app: &mut App, payload: ShowPayload, tx: &mut Tx) {
    let browser_id = shell::window_id(app);
    let link = link_for(browser_id);
    let focus_on_open = payload.focus_content;
    let (wake, window_to_focus) = {
        let mut state = link.borrow_mut();
        state.cancel_timer();
        if !state.open {
            let generation = next_generation();
            state.generation = generation;
            state.open = true;
            state.close_requested = false;
            state.browser_focus_return = false;
            let browser_window = shell::window_handle(app).cloned();
            let browser_key = browser_window
                .as_ref()
                .map(|h| h.key().to_owned())
                .unwrap_or_else(|| "window".to_owned());
            state.pending_open = Some(PendingOpen {
                generation,
                browser_id,
                browser_key,
                browser_later: shell::window_later(app),
                browser_window,
                settings: shell::share_settings(app),
                focus_on_open,
                initial: payload,
                link: Rc::clone(&link),
            });
            tx.wake_after(Duration::ZERO);
            return;
        }
        let wake = queue_show(&mut state, payload);
        let window_to_focus = if focus_on_open {
            state.focus_requested = true;
            if let Some(key) = &state.preview_key {
                tx.focus_window(key.clone());
            }
            state.preview_window.clone()
        } else {
            None
        };
        (wake, window_to_focus)
    };
    if let Some(handle) = wake {
        wake_preview_handle(handle.as_ref());
    }
    if let Some(window) = window_to_focus {
        window.show();
        window.focus();
    }
}

/// Follows a browser selection change when a preview window is already open.
/// Never opens a closed preview window and never raises or focuses an open one.
pub(crate) fn follow_selection(app: &mut App, target: WindowSelection, debounce: bool) {
    let browser_id = shell::window_id(app);
    let Some(link) = existing_link(browser_id) else {
        return;
    };
    if !link.borrow().open {
        return;
    }
    if !debounce || matches!(target, WindowSelection::Cleared) {
        let payload = build_payload(app, target, false);
        let wake = {
            let mut state = link.borrow_mut();
            state.cancel_timer();
            if state.open {
                queue_show(&mut state, payload)
            } else {
                None
            }
        };
        if let Some(handle) = wake {
            wake_preview_handle(handle.as_ref());
        }
        return;
    }
    let mut state = link.borrow_mut();
    state.cancel_timer();
    let generation = state.generation;
    let browser_later = shell::window_later(app);
    let link_for_timer = Rc::clone(&link);
    let source = glib::timeout_add_local_once(FOCUS_PREVIEW_DELAY, move || {
        let mut state = link_for_timer.borrow_mut();
        state.focus_timer = None;
        if !state.open || state.generation != generation {
            return;
        }
        drop(state);
        let link_for_browser = Rc::clone(&link_for_timer);
        browser_later.then(move |browser_app: &mut App, _: &mut Tx| {
            if !super::follow::follows_window_selection(browser_app) {
                return false;
            }
            let wake = {
                let mut state = link_for_browser.borrow_mut();
                if state.open && state.generation == generation {
                    let payload = build_payload(browser_app, window_selection(browser_app), false);
                    queue_show(&mut state, payload)
                } else {
                    None
                }
            };
            if let Some(handle) = wake {
                wake_preview_handle(handle.as_ref());
            }
            false
        });
        if let Some(handle) = crate::host::windowed::handle_of(browser_id) {
            handle.update_if(crate::host::windowed::pump);
        }
        crate::host::queues::wake_pending();
    });
    state.focus_timer = Some(source);
}

/// Closes `browser_id`'s open preview window, if any.
pub(crate) fn close_for_browser(browser_id: u64) {
    let Some(link) = existing_link(browser_id) else {
        return;
    };
    let (window, later, handle) = {
        let mut state = link.borrow_mut();
        if !state.open && state.pending_open.is_none() {
            return;
        }
        let window = state.preview_window.take();
        let later = state.preview_later.take();
        let handle = state.preview_handle.take();
        state.reset_open_state();
        state.close_requested = true;
        (window, later, handle)
    };
    if let Some(later) = later {
        later.then(|app: &mut App, tx: &mut Tx| {
            stop_preview_state(app, tx);
            tx.close_window();
            false
        });
        if let Some(handle) = handle {
            handle.update_if(crate::host::windowed::pump);
        }
        crate::host::queues::wake_pending();
    }
    if let Some(window) = window {
        window.close();
    }
}

/// Focuses an already-open preview window for `browser_id` and moves focus into its viewer.
pub(crate) fn focus_for_browser(app: &mut App, tx: &mut Tx) -> bool {
    let browser_id = shell::window_id(app);
    let Some(link) = existing_link(browser_id) else {
        return false;
    };
    let (window, handle, queued) = {
        let mut state = link.borrow_mut();
        if !state.open {
            return false;
        }
        if let Some(pending) = &mut state.pending_open {
            pending.focus_on_open = true;
            pending.initial.focus_content = true;
            return true;
        }
        state.focus_requested = true;
        if let Some(key) = &state.preview_key {
            tx.focus_window(key.clone());
        }
        let queued = if let Some(later) = &state.preview_later {
            later.then(|preview_app: &mut App, tx: &mut Tx| {
                let _ = keys::focus_loaded_or_pending(preview_app, tx);
                true
            });
            true
        } else {
            false
        };
        (
            state.preview_window.clone(),
            state.preview_handle.clone(),
            queued,
        )
    };
    if let Some(window) = window {
        window.show();
        window.focus();
    }
    if queued {
        wake_preview_handle(handle.as_ref());
    }
    true
}

pub(crate) fn scroll_for_browser(app: &App, motion: DocumentScroll) -> bool {
    let browser_id = shell::window_id(app);
    let Some(link) = existing_link(browser_id) else {
        return false;
    };
    let handle = {
        let state = link.borrow();
        if !state.open {
            return false;
        }
        let Some(later) = &state.preview_later else {
            return false;
        };
        later.then(move |preview_app: &mut App, tx: &mut Tx| {
            super::scroll_document(preview_app, motion, tx)
        });
        state.preview_handle.clone()
    };
    wake_preview_handle(handle.as_ref());
    true
}

pub(crate) fn step_media_for_browser(app: &App, next: bool) -> bool {
    let browser_id = shell::window_id(app);
    let Some(link) = existing_link(browser_id) else {
        return false;
    };
    let handle = {
        let state = link.borrow();
        if !state.open || state.active_media != ActiveMedia::Media {
            return false;
        }
        let Some(later) = &state.preview_later else {
            return false;
        };
        later.then(move |preview_app: &mut App, tx: &mut Tx| {
            super::step_media(preview_app, next, tx)
        });
        state.preview_handle.clone()
    };
    wake_preview_handle(handle.as_ref());
    true
}

pub(crate) fn media_command_for_browser(
    app: &App,
    media: strata_components::media_player::MediaCommand,
    route: Option<strata_components::viewers::route::RouteCommand>,
) -> bool {
    let browser_id = shell::window_id(app);
    let Some(link) = existing_link(browser_id) else {
        return false;
    };
    let handle = {
        let state = link.borrow();
        let allowed = match state.active_media {
            ActiveMedia::Media => true,
            ActiveMedia::Route => route.is_some(),
            ActiveMedia::None => false,
        };
        if !state.open || !allowed {
            return false;
        }
        let Some(later) = &state.preview_later else {
            return false;
        };
        later.then(
            move |preview_app: &mut App, tx: &mut Tx| match &preview_app.preview.viewer {
                Viewer::Route(_) => {
                    route.is_some_and(|cmd| super::route::command(preview_app, cmd))
                }
                Viewer::Media(_) => super::media::command(preview_app, media, tx),
                _ => false,
            },
        );
        state.preview_handle.clone()
    };
    wake_preview_handle(handle.as_ref());
    true
}

/// Synchronizes panel vs separate-window preview state when `preview_destination` changes or a
/// parked tab becomes active.
pub(super) fn sync_destination(app: &mut App, tx: &mut Tx) -> bool {
    if app.is_preview_window() || app.browser.is_chooser_mode() {
        return false;
    }
    if uses_window(app) {
        return enter_window_destination(app, tx);
    }
    leave_window_destination(app, tx)
}

fn enter_window_destination(app: &mut App, tx: &mut Tx) -> bool {
    let had_panel =
        app.preview.enabled || app.preview.drawer.is_open() || app.preview.reserve_columns;
    app.preview
        .saved_panel_state
        .get_or_insert(SavedPanelState {
            enabled: app.preview.enabled,
            reserve_columns: app.preview.reserve_columns,
        });
    app.preview.reserve_columns = false;
    app.preview.reload_on_tab_shown = false;
    if app.preview.enabled || app.preview.drawer.is_open() {
        session::close(app, tx);
    } else {
        session::sync_reservation(app);
    }
    shell::for_each_parked_preview(app, |parked| {
        parked.saved_panel_state.get_or_insert(SavedPanelState {
            enabled: parked.enabled,
            reserve_columns: parked.reserve_columns,
        });
        parked.enabled = false;
        parked.reserve_columns = false;
        parked.reload_on_tab_shown = false;
        parked.drawer.reserve(false);
    });
    had_panel
}

fn leave_window_destination(app: &mut App, tx: &mut Tx) -> bool {
    let closed_window = is_open_for(shell::window_id(app));
    if closed_window {
        close_for_browser(shell::window_id(app));
    }
    let was_reserved = app.preview.drawer.is_reserved();
    // Keep `saved_panel_state` on parked tabs so `tab_shown` restores each tab with its own `Tx`.
    let restored = if let Some(saved) = app.preview.saved_panel_state.take() {
        restore_active_panel(app, saved, tx)
    } else {
        session::sync_reservation(app);
        false
    };
    let reserved_changed = app.preview.drawer.is_reserved() != was_reserved;
    closed_window || restored || reserved_changed
}

fn restore_active_panel(app: &mut App, saved: SavedPanelState, tx: &mut Tx) -> bool {
    let changed = app.preview.reserve_columns != saved.reserve_columns
        || app.preview.enabled != saved.enabled;
    app.preview.reserve_columns = saved.reserve_columns;
    session::sync_reservation(app);
    if !saved.enabled {
        return changed;
    }
    app.preview.dismissed = false;
    app.preview.enabled = true;
    let (depth, entry) = session::selected_entry(app);
    if let Some(target) = preview_target(entry) {
        session::show(app, target, depth, tx);
    } else {
        session::show_empty_slot_after_switch(app, true, tx);
    }
    true
}

pub(crate) fn prepare_handoff_for_browser(app: &App, location: &Location) -> Option<Duration> {
    let browser_id = shell::window_id(app);
    let link = existing_link(browser_id)?;
    let (handoff, handle, queued) = {
        let state = link.borrow();
        if !state.open {
            return None;
        }
        let handoff = state
            .video_position
            .as_ref()
            .filter(|(loc, _)| loc == location)
            .map(|(_, pos)| *pos);
        let queued = if let Some(later) = &state.preview_later {
            let location = location.clone();
            later.then(move |preview_app: &mut App, tx: &mut Tx| {
                let _ = super::prepare_handoff(preview_app, &location, tx);
                true
            });
            true
        } else {
            false
        };
        (handoff, state.preview_handle.clone(), queued)
    };
    if queued {
        wake_preview_handle(handle.as_ref());
    }
    handoff
}

/// Seeds a newly constructed preview window `App` with its initial payload.
pub(crate) fn init_app(app: &mut App, initial: ShowPayload) {
    app.preview.enabled = true;
    let later = shell::window_later(app);
    later.then(move |app: &mut App, tx: &mut Tx| apply_show(app, initial, tx));
}

/// Ensures keyboard focus lands inside the preview viewer when the window gains focus with no
/// focused element (e.g., after focusing an inactive preview window via the window switcher).
pub(crate) fn focus_content_if_unfocused(app: &mut App, tx: &mut Tx) {
    if tx.focused().is_some() {
        return;
    }
    if !keys::focus_loaded_or_pending(app, tx) {
        app.preview.drawer.focus_content();
    }
}

pub(crate) fn apply_show(app: &mut App, payload: ShowPayload, tx: &mut Tx) -> bool {
    if let Some(host) = app.preview_host_mut() {
        host.source_listing = payload.listing;
        host.source_cursor = payload.cursor;
        host.source_depth = match &payload.target {
            WindowSelection::Supported { depth, .. }
            | WindowSelection::Unsupported { depth, .. } => *depth,
            WindowSelection::Cleared => None,
        };
    }
    match payload.target {
        WindowSelection::Cleared => {
            session::clear_target(app, tx);
            app.preview.enabled = true;
            app.preview.header = HeaderInfo::new(tr("Preview"));
            set_preview_title(app, None, tx);
        }
        WindowSelection::Unsupported { entry, depth } => {
            show_unsupported(app, entry, depth, tx);
        }
        WindowSelection::Supported { entry, depth } => {
            if payload.focus_content {
                app.preview.loader.focus_archive_on_ready = true;
            }
            let current = app.preview.current.as_ref();
            let same_file = current.is_some_and(|shown| shown.location == entry.location);
            // The reveal of a search result follows it here, and must not cancel its target.
            let waiting = app.preview.pending_target.filter(|_| same_file);
            session::show_with_target(app, entry.clone(), depth, payload.jump.or(waiting), tx);
            set_preview_title(app, Some(&entry.display_name), tx);
            if payload.focus_content {
                let _ = keys::focus_loaded_or_pending(app, tx);
            }
        }
    }
    sync_link_state(app);
    true
}

fn show_unsupported(app: &mut App, entry: FileEntry, depth: Option<usize>, tx: &mut Tx) {
    session::clear_target(app, tx);
    app.preview.enabled = true;
    app.preview.current = Some(entry.clone());
    app.preview.current_depth = depth;
    app.preview.header_source = Some((entry.clone(), None));
    app.preview.header = load::identity_for(&app.look, &entry, None);
    let later = app.preview.loader.later.clone();
    app.preview.details.load(&entry, later);
    app.preview.drawer.open(&app.look, tx);
    app.preview.viewer = Viewer::Message {
        title: tr("No preview available."),
        detail: None,
        can_open: false,
    };
    set_preview_title(app, Some(&entry.display_name), tx);
}

fn set_preview_title(app: &mut App, name: Option<&str>, tx: &mut Tx) {
    let title = match name {
        Some(name) if !name.is_empty() => format!("{name} — {}", tr("Preview")),
        _ => tr("Preview"),
    };
    app.set_window_title(title.clone());
    tx.set_title(title);
}

fn stop_preview_state(app: &mut App, tx: &mut Tx) {
    app.preview.media_checks.stop();
    app.preview.enabled = false;
    app.preview.child_pane = false;
    session::clear_target(app, tx);
}

/// Closes this standalone preview window, returning focus to its source browser list when focused.
pub(crate) fn close_self(app: &mut App, return_focus_if_active: bool, tx: &mut Tx) {
    let should_return = return_focus_if_active && shell::window_active(app);
    stop_preview_state(app, tx);
    if let Some(host) = app.preview_host() {
        let mut link = host.link.borrow_mut();
        if link.generation == host.generation {
            link.reset_open_state();
            if should_return {
                link.browser_focus_return = true;
            }
            drop(link);
            if should_return {
                focus_browser_list(host, Some(tx));
            }
        }
    }
    tx.close_window();
}

/// Runs when Rune notifies that this preview window closed (via WM close or `close_window`).
pub(crate) fn on_closed(app: &mut App) {
    let was_active = shell::window_active(app);
    app.preview.media_checks.stop();
    app.preview.loader.cancel();
    app.preview.details.clear();
    app.preview.viewer.stop();
    app.preview.viewer = Viewer::Empty;
    if let Some(host) = app.preview_host() {
        let was_open = {
            let mut link = host.link.borrow_mut();
            if link.generation != host.generation {
                false
            } else {
                let was_open = link.open;
                link.reset_open_state();
                if was_open && was_active {
                    link.browser_focus_return = true;
                }
                was_open
            }
        };
        if was_open && was_active {
            focus_browser_list(host, None);
        }
    }
}

/// Returns keyboard focus to the source browser window's list while keeping this preview open.
pub(crate) fn return_focus_to_browser(app: &mut App, tx: &mut Tx) {
    let Some(host) = app.preview_host() else {
        return;
    };
    {
        let mut link = host.link.borrow_mut();
        if link.generation != host.generation {
            return;
        }
        link.browser_focus_return = true;
    }
    focus_browser_list(host, Some(tx));
}

fn focus_browser_list(host: &PreviewWindowHost, tx: Option<&mut Tx>) {
    if let Some(tx) = tx {
        tx.focus_window(host.browser_key.clone());
    }
    if let Some(window) = &host.browser_window {
        window.focus();
    }
    host.browser_later
        .then(|browser_app: &mut App, tx: &mut Tx| {
            if !shell::modal_open(browser_app)
                && let Some(view) = shell::view_focus(browser_app)
            {
                tx.focus(view, true);
            }
            true
        });
    if let Some(handle) = crate::host::windowed::handle_of(host.browser_id) {
        handle.update_if(crate::host::windowed::pump);
    }
    crate::host::queues::wake_pending();
}

/// Mirrors active media playback state back to the owning browser link during `poll`.
pub(crate) fn sync_link_state(app: &App) {
    let Some(host) = app.preview_host() else {
        return;
    };
    let mut link = host.link.borrow_mut();
    if link.generation != host.generation || !link.open {
        return;
    }
    link.active_media = match &app.preview.viewer {
        Viewer::Media(_) => ActiveMedia::Media,
        Viewer::Route(_) => ActiveMedia::Route,
        _ => ActiveMedia::None,
    };
    link.video_position = match (&app.preview.current, &app.preview.viewer) {
        (Some(entry), Viewer::Media(media)) => media
            .handoff_position()
            .map(|pos| (entry.location.clone(), pos)),
        _ => None,
    };
}

pub(crate) fn active_listing(app: &App) -> Option<(Vec<FileEntry>, bool)> {
    app.preview_host()?.source_listing.clone()
}

pub(crate) fn source_cursor(app: &App) -> Option<Location> {
    app.preview_host()?.source_cursor.clone()
}

pub(crate) fn step_in_browser(app: &mut App, location: Location) {
    let (browser_id, browser_later, source_depth) = {
        let Some(host) = app.preview_host_mut() else {
            return;
        };
        host.source_cursor = Some(location.clone());
        (
            host.browser_id,
            host.browser_later.clone(),
            host.source_depth,
        )
    };
    browser_later.then(move |browser_app: &mut App, tx: &mut Tx| {
        let Some(depth) = source_depth.or_else(|| browser_app.browser.active_depth()) else {
            return false;
        };
        let Some(view) = shell::shown_view(browser_app) else {
            return false;
        };
        let at = (depth, shell::id_of(browser_app, &location));
        (view.rows.select_only)(browser_app, at, tx);
        (view.rows.reveal)(browser_app, at, tx);
        shell::settle(browser_app, tx);
        true
    });
    if let Some(handle) = crate::host::windowed::handle_of(browser_id) {
        handle.update_if(crate::host::windowed::pump);
    }
    crate::host::queues::wake_pending();
}

pub(crate) fn open_in_browser(app: &App, location: Location) {
    let Some(host) = app.preview_host() else {
        return;
    };
    host.browser_later
        .then(move |browser_app: &mut App, tx: &mut Tx| {
            browser_app.browser.open_location(location);
            shell::settle(browser_app, tx);
            true
        });
    if let Some(handle) = crate::host::windowed::handle_of(host.browser_id) {
        handle.update_if(crate::host::windowed::pump);
    }
    crate::host::queues::wake_pending();
}

pub(crate) fn extract_here_in_browser(app: &App, picked: crate::archive::members::Picked) {
    let Some(host) = app.preview_host() else {
        return;
    };
    host.browser_later
        .then(move |browser_app: &mut App, tx: &mut Tx| {
            crate::archive::members::extract_picked_here(browser_app, picked, tx);
            true
        });
    if let Some(handle) = crate::host::windowed::handle_of(host.browser_id) {
        handle.update_if(crate::host::windowed::pump);
    }
    crate::host::queues::wake_pending();
}

pub(crate) fn extract_to_in_browser(app: &App, picked: crate::archive::members::Picked) {
    let Some(host) = app.preview_host() else {
        return;
    };
    host.browser_later
        .then(move |browser_app: &mut App, _: &mut Tx| {
            crate::archive::members::extract_picked_to(browser_app, picked);
            true
        });
    if let Some(handle) = crate::host::windowed::handle_of(host.browser_id) {
        handle.update_if(crate::host::windowed::pump);
    }
    crate::host::queues::wake_pending();
}

fn on_window_action(app: &mut App, action: WindowAction, tx: &mut Tx) {
    match action {
        WindowAction::Minimize => tx.minimize(),
        WindowAction::ToggleMaximize => tx.toggle_maximized(),
        WindowAction::Close => close_self(app, true, tx),
    }
}

fn window_controls(app: &App, chrome: &WindowChrome) -> Option<(El, f32)> {
    let prefs = shell::preferences(app);
    let buttons = WindowButtons {
        minimize: prefs.window_show_minimize,
        maximize: prefs.window_show_maximize,
        close: prefs.window_show_close,
    };
    let shown = Shown::new(buttons, chrome);
    let count =
        usize::from(shown.minimize) + usize::from(shown.maximize) + usize::from(shown.close);
    if count == 0 {
        return None;
    }
    let controls = WindowControls {
        buttons,
        chrome,
        labels: shell::window_header_labels(app),
    }
    .build("preview-window", &app.look, on_window_action)?;
    let width = count as f32 * app.look.frame.control
        + (count.saturating_sub(1)) as f32 * app.look.frame.inset;
    Some((controls, width))
}

/// Builds the full UI tree for a standalone preview window.
pub(crate) fn view(app: &App, chrome: &WindowChrome, frame: &mut Frame<'_, App>) -> El {
    let tenxer = shell::preferences(app).tenxer_mode;
    let text_focused = app.preview.viewer.is_page_input_focused()
        || app.preview.viewer.is_prompt_focused()
        || app.preview.viewer.is_plugin_text_focused();
    let mut drawer =
        PreviewDrawer::new(&app.preview.drawer, |app: &mut App| &mut app.preview.drawer)
            .rules(DrawerRules::STRATA)
            .labels(labels::drawer())
            .open_allowed(true)
            .focused(false)
            .find_keys(keys::find_keys_for(tenxer, text_focused))
            .hosted(&app.preview.viewer, |app: &mut App| &mut app.preview.viewer)
            .on_intent(super::on_intent);

    if app.preview.current.is_some() {
        drawer = drawer.header(app.preview.header.clone());
        let body = app
            .preview
            .viewer
            .build(app, frame.cx)
            .unwrap_or_else(|| rune::el().key("preview-awaiting").w_full().h_full());
        drawer = drawer.content(app.preview.details.wrap_body(&app.look, body));
    } else {
        drawer = drawer
            .header(HeaderInfo::new(tr("Preview")))
            .placeholder(tr("No preview for this selection"));
    }

    drawer.build_window(window_controls(app, chrome), &app.look, frame.cx)
}
