// SPDX-License-Identifier: MIT

//! Plugin preview load orchestration: pre-builtin override pass, post-builtin fallback pass,
//! cancellation, synchronous session listener attachment, and live theme/config/reload refresh.

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use rune::Tx;
use strata_core::model::{EntryKind, FileEntry, MetadataValue};
use strata_fs::services::{Preview, PreviewRequestId, SecretString};
use strata_plugin_ir::{
    PanelPreview, PreviewCtx, PreviewFileInfo, PreviewViewportCtx, SimplePreview,
};

use super::{
    load,
    plugin::{PanelResources, PluginInit, PluginViewer},
    viewer::Viewer,
};
use crate::plugins::{
    DecodedPluginImage, PluginChange, PluginOpenOutcome, PluginService, PluginSessionEvent,
};
use crate::{App, shell};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum PluginLoadPhase {
    PreBuiltin,
    PostBuiltin,
}

/// Active in-flight plugin preview candidate queue for a single preview request.
pub(super) struct PluginLoadState {
    pub(super) request_id: PreviewRequestId,
    pub(super) entry: FileEntry,
    pub(super) render_document: bool,
    pub(super) archive_password: Option<SecretString>,
    pub(super) content_type: String,
    pub(super) phase: PluginLoadPhase,
    pub(super) remaining: VecDeque<String>,
    pub(super) active_cancel: Arc<AtomicBool>,
    pub(super) active_session: Option<(String, u64)>,
    pub(super) fallback_builtin_preview: Option<Preview>,
    service: Rc<PluginService>,
}

impl Drop for PluginLoadState {
    fn drop(&mut self) {
        self.active_cancel.store(true, Ordering::Release);
        if let Some((plugin_id, session_id)) = self.active_session.take() {
            self.service.close_session(&plugin_id, session_id);
        }
    }
}

pub(super) struct PreBuiltinRequest<'a> {
    pub(super) request_id: PreviewRequestId,
    pub(super) entry: &'a FileEntry,
    pub(super) render_document: bool,
    pub(super) archive_password: Option<SecretString>,
}

struct OpenReply {
    expected: PreviewRequestId,
    plugin_id: String,
    session_id: u64,
    outcome: PluginOpenOutcome,
}

struct MountMeta {
    plugin_id: String,
    plugin_name: String,
    session_id: u64,
}

pub(super) fn build_preview_file_info(entry: &FileEntry, mime: &str) -> PreviewFileInfo {
    let native_path = entry.location.native_path();
    let path = native_path
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_default();
    let name = if !entry.native_name.is_empty() {
        entry.native_name.to_string_lossy().into_owned()
    } else {
        entry.display_name.clone()
    };
    let name_path = Path::new(&name);
    let stem = name_path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| name.clone());
    let extension = name_path
        .extension()
        .map(|e| e.to_string_lossy().into_owned());
    let size = match entry.size {
        MetadataValue::Known(bytes) => bytes,
        _ => native_path
            .and_then(|p| std::fs::metadata(p).ok())
            .map_or(0, |m| m.len()),
    };
    let modified_unix = match entry.modified_unix_seconds {
        MetadataValue::Known(ts) => Some(ts),
        _ => None,
    };
    let is_symlink = matches!(
        entry.kind,
        EntryKind::FileSymbolicLink | EntryKind::DirectorySymbolicLink | EntryKind::SymbolicLink
    );
    PreviewFileInfo {
        path,
        name,
        stem,
        extension,
        mime: mime.to_owned(),
        size,
        modified_unix,
        is_symlink,
    }
}

pub(super) fn build_viewport_ctx(app: &App) -> PreviewViewportCtx {
    let width = app.preview.last_content_width.unwrap_or(480.0);
    let height = app.window_size().map_or(640.0, |(_, h)| h as f32);
    PreviewViewportCtx {
        width,
        height,
        scale: 1.0,
        reduce_motion: !app.look.animations,
        is_light: crate::plugins::is_light_look(&app.look),
        unit_system: "si".to_owned(),
    }
}

/// Attempts the pre-builtin (`override_builtin == true`) plugin pass for `req.entry`.
/// Returns `true` if a plugin candidate was dispatched and now owns `req.request_id`.
pub(super) fn try_pre_builtin(app: &mut App, req: PreBuiltinRequest<'_>) -> bool {
    if !shell::preferences(app).plugins_enabled {
        return false;
    }
    let service = crate::plugins::service(app);
    let (guessed_mime, _) =
        strata_fs::services::guess_content_type(Path::new(&req.entry.native_name));
    let (pre_candidates, _) = service.candidates_for(req.entry, Some(&guessed_mime));
    if pre_candidates.is_empty() {
        return false;
    }

    let request_id = req.request_id;
    app.preview.loader.plugin_load = Some(PluginLoadState {
        request_id,
        entry: req.entry.clone(),
        render_document: req.render_document,
        archive_password: req.archive_password,
        content_type: guessed_mime,
        phase: PluginLoadPhase::PreBuiltin,
        remaining: pre_candidates.into(),
        active_cancel: Arc::new(AtomicBool::new(false)),
        active_session: None,
        fallback_builtin_preview: None,
        service,
    });
    dispatch_next_candidate(app, request_id)
}

/// Attempts the post-builtin plugin pass after `LocalPreviewProvider` yielded `Unsupported`.
/// Returns `None` if a plugin candidate was dispatched, or `Some(loaded)` to fall back.
pub(super) fn try_post_builtin(
    app: &mut App,
    request_id: PreviewRequestId,
    loaded: Preview,
    tried: &HashSet<String>,
) -> Option<Preview> {
    if !shell::preferences(app).plugins_enabled {
        return Some(loaded);
    }
    let service = crate::plugins::service(app);
    let (pre_extra, post) = service.candidates_for(&loaded.entry, Some(&loaded.content_type));
    let candidates: VecDeque<String> = pre_extra
        .into_iter()
        .chain(post)
        .filter(|id| !tried.contains(id))
        .collect();
    if candidates.is_empty() {
        return Some(loaded);
    }

    let entry = loaded.entry.clone();
    let content_type = loaded.content_type.clone();
    app.preview.loader.current_request = Some(request_id);
    app.preview.loader.plugin_load = Some(PluginLoadState {
        request_id,
        entry,
        render_document: false,
        archive_password: None,
        content_type,
        phase: PluginLoadPhase::PostBuiltin,
        remaining: candidates,
        active_cancel: Arc::new(AtomicBool::new(false)),
        active_session: None,
        fallback_builtin_preview: Some(loaded),
        service,
    });
    if dispatch_next_candidate(app, request_id) {
        None
    } else {
        app.preview
            .loader
            .plugin_load
            .take()
            .and_then(|mut st| st.fallback_builtin_preview.take())
    }
}

fn dispatch_next_candidate(app: &mut App, expected: PreviewRequestId) -> bool {
    let next_plugin = {
        let Some(state) = app.preview.loader.plugin_load.as_mut() else {
            return false;
        };
        if state.request_id != expected {
            return false;
        }
        state.remaining.pop_front()
    };
    let Some(plugin_id) = next_plugin else {
        return false;
    };

    app.preview.loader.tried_plugins.insert(plugin_id.clone());
    let viewport = build_viewport_ctx(app);
    let (entry, content_type, service) = {
        let Some(state) = app.preview.loader.plugin_load.as_ref() else {
            return false;
        };
        (
            state.entry.clone(),
            state.content_type.clone(),
            Rc::clone(&state.service),
        )
    };
    let ctx = PreviewCtx {
        file: build_preview_file_info(&entry, &content_type),
        config: serde_json::Map::new(),
        viewport,
    };

    let cancel = Arc::new(AtomicBool::new(false));
    let later = app.preview.loader.later.clone();
    let plugin_id_cb = plugin_id.clone();
    let session_cell = Rc::new(std::cell::Cell::new(0u64));
    let session_cb = Rc::clone(&session_cell);

    let session_id = service.start_preview(&plugin_id, ctx, Arc::clone(&cancel), move |outcome| {
        let reply = OpenReply {
            expected,
            plugin_id: plugin_id_cb,
            session_id: session_cb.get(),
            outcome,
        };
        later.then(move |app: &mut App, tx: &mut Tx| on_plugin_open_outcome(app, reply, tx));
    });
    session_cell.set(session_id);
    // Attach synchronously so immediate timers scheduled inside `M.open` queue onto `later`
    // in FIFO order right after `OpenFinished` rather than being dropped.
    attach_session_listener(app, &service, session_id);

    if let Some(state) = app.preview.loader.plugin_load.as_mut() {
        state.active_cancel = cancel;
        state.active_session = Some((plugin_id, session_id));
    }
    true
}

fn on_plugin_open_outcome(app: &mut App, reply: OpenReply, tx: &mut Tx) -> bool {
    let is_current = app.preview.enabled
        && app.preview.loader.current_request == Some(reply.expected)
        && app
            .preview
            .loader
            .plugin_load
            .as_ref()
            .is_some_and(|st| st.request_id == reply.expected);
    if !is_current {
        crate::plugins::service(app).close_session(&reply.plugin_id, reply.session_id);
        return false;
    }

    app.preview.loader.clear_spinner_timer();
    if let Some(state) = app.preview.loader.plugin_load.as_mut()
        && state
            .active_session
            .as_ref()
            .is_some_and(|(_, sid)| *sid == reply.session_id)
    {
        state.active_session = None;
    }

    match reply.outcome {
        PluginOpenOutcome::Cancelled => {
            crate::plugins::service(app).close_session(&reply.plugin_id, reply.session_id);
            false
        }
        PluginOpenOutcome::Fallback => {
            crate::plugins::service(app).close_session(&reply.plugin_id, reply.session_id);
            handle_plugin_fallback(app, reply.expected, tx)
        }
        _ => mount_open_outcome(app, reply, tx),
    }
}

struct MountContext {
    state: PluginLoadState,
    meta: MountMeta,
}

fn mount_open_outcome(app: &mut App, reply: OpenReply, tx: &mut Tx) -> bool {
    let OpenReply {
        plugin_id,
        session_id,
        outcome,
        ..
    } = reply;
    let Some(state) = app.preview.loader.plugin_load.take() else {
        crate::plugins::service(app).close_session(&plugin_id, session_id);
        return false;
    };
    match outcome {
        PluginOpenOutcome::Simple {
            plugin_name,
            preview,
            decoded_image,
        } => {
            let ctx = MountContext {
                state,
                meta: MountMeta {
                    plugin_id,
                    plugin_name,
                    session_id,
                },
            };
            mount_simple_plugin(app, ctx, (preview, decoded_image), tx);
        }
        PluginOpenOutcome::Panel {
            plugin_name,
            panel,
            decoded_paths,
        } => {
            let ctx = MountContext {
                state,
                meta: MountMeta {
                    plugin_id,
                    plugin_name,
                    session_id,
                },
            };
            mount_panel_plugin(app, ctx, (panel, decoded_paths), tx);
        }
        PluginOpenOutcome::Error {
            plugin_name,
            message,
            traceback,
        } => {
            state.service.close_session(&plugin_id, session_id);
            let ctx = MountContext {
                state,
                meta: MountMeta {
                    plugin_id,
                    plugin_name,
                    session_id,
                },
            };
            mount_error_plugin(app, ctx, (message, traceback), tx);
        }
        PluginOpenOutcome::Cancelled | PluginOpenOutcome::Fallback => return false,
    }
    true
}

fn handle_plugin_fallback(app: &mut App, expected: PreviewRequestId, tx: &mut Tx) -> bool {
    if dispatch_next_candidate(app, expected) {
        return false;
    }
    let Some(mut state) = app.preview.loader.plugin_load.take() else {
        return false;
    };
    match state.phase {
        PluginLoadPhase::PreBuiltin => {
            load::start_builtin_for_request(
                app,
                expected,
                state.entry.clone(),
                state.render_document,
                state.archive_password.take(),
            );
            false
        }
        PluginLoadPhase::PostBuiltin => {
            app.preview.loader.current_request = None;
            if let Some(loaded) = state.fallback_builtin_preview.take() {
                load::render_ready(app, loaded, tx);
                super::wake_if_focus_handoff(app, tx);
                true
            } else {
                false
            }
        }
    }
}

fn prepare_plugin_mount(app: &mut App) {
    app.preview.loader.current_request = None;
    app.preview.loader.reset_held_retry();
    app.preview.viewer.stop();
    app.preview.media_checks.stop();
    app.preview.outgoing_audio_art = None;
}

fn mount_simple_plugin(
    app: &mut App,
    ctx: MountContext,
    (preview, decoded_image): (Box<SimplePreview>, Option<DecodedPluginImage>),
    tx: &mut Tx,
) {
    prepare_plugin_mount(app);
    let init = make_plugin_init(app, &ctx.state, ctx.meta);
    let cache = app.window.image_cache().map(Arc::as_ref);
    let viewer = PluginViewer::simple(init, preview, decoded_image, cache);
    finish_mount(app, ctx.state, viewer, tx);
}

fn mount_panel_plugin(
    app: &mut App,
    ctx: MountContext,
    (panel, decoded_paths): (Box<PanelPreview>, HashMap<String, DecodedPluginImage>),
    tx: &mut Tx,
) {
    prepare_plugin_mount(app);
    let init = make_plugin_init(app, &ctx.state, ctx.meta);
    let highlighter = app.preview.loader.highlighter(&app.look);
    let cache = app.window.image_cache();
    let resources = PanelResources {
        image_cache: cache,
        highlighter: &highlighter,
    };
    let viewer = PluginViewer::panel(init, panel, decoded_paths, resources);
    finish_mount(app, ctx.state, viewer, tx);
}

fn mount_error_plugin(
    app: &mut App,
    ctx: MountContext,
    (message, traceback): (String, String),
    tx: &mut Tx,
) {
    prepare_plugin_mount(app);
    let can_fallback = ctx.state.phase == PluginLoadPhase::PreBuiltin;
    let init = make_plugin_init(app, &ctx.state, ctx.meta);
    let viewer = PluginViewer::error(init, message, traceback, can_fallback);
    finish_mount(app, ctx.state, viewer, tx);
}

fn make_plugin_init(app: &App, state: &PluginLoadState, meta: MountMeta) -> PluginInit {
    PluginInit {
        plugin_id: meta.plugin_id,
        plugin_name: meta.plugin_name,
        session_id: meta.session_id,
        entry: state.entry.clone(),
        service: Rc::clone(&state.service),
        viewport_ctx: build_viewport_ctx(app),
        wrap: shell::preferences(app).preview_text_wrap,
        was_pre_builtin: state.phase == PluginLoadPhase::PreBuiltin,
    }
}

fn attach_session_listener(app: &App, service: &PluginService, session_id: u64) {
    let later = app.preview.loader.later.clone();
    service.attach_session(
        session_id,
        Rc::new(move |event| {
            later.then(move |app: &mut App, tx: &mut Tx| {
                on_plugin_session_event(app, session_id, event, tx)
            });
        }),
    );
}

fn finish_mount(app: &mut App, state: PluginLoadState, viewer: PluginViewer, tx: &mut Tx) {
    app.preview.header_source = Some((state.entry.clone(), Some(state.content_type.clone())));
    let mut header = load::identity_for(&app.look, &state.entry, Some(&state.content_type));
    if !viewer.header_details.is_empty() {
        header.details = viewer.header_details.clone();
    }
    app.preview.header = header;
    app.preview.viewer = Viewer::Plugin(Box::new(viewer));
    app.preview.viewer.reset_viewport(tx);
    load::reapply_active_find_pub(app, tx);
    super::wake_if_focus_handoff(app, tx);
    if super::is_relative_header_live(app) && !app.preview.dates.is_armed() {
        tx.wake_after(Duration::ZERO);
    }
}

fn on_plugin_session_event(
    app: &mut App,
    session_id: u64,
    event: PluginSessionEvent,
    tx: &mut Tx,
) -> bool {
    let matches_session = matches!(
        &app.preview.viewer,
        Viewer::Plugin(plugin) if plugin.session_id == session_id
    );
    if !matches_session {
        return false;
    }
    let highlighter = app.preview.loader.highlighter(&app.look);
    let cache = app.window.image_cache().cloned();
    let changed = match &mut app.preview.viewer {
        Viewer::Plugin(plugin) => plugin.apply_session_event(event, cache.as_ref(), &highlighter),
        _ => false,
    };
    if changed {
        let _ = super::refresh_header(app);
        tx.wake_after(Duration::ZERO);
    }
    changed
}

/// Syncs `strata.theme` into the window's `PluginService` and re-renders an active plugin panel.
pub(super) fn sync_theme(app: &mut App) -> bool {
    if !crate::plugins::sync_theme(app) {
        return false;
    }
    let look = app.look.clone();
    match &mut app.preview.viewer {
        Viewer::Plugin(plugin) => plugin.request_rerender(&look),
        _ => false,
    }
}

/// Syncs the global `plugins_enabled` preference to the window's `PluginService` and reloads
/// an open preview when the toggle changes.
pub(super) fn sync_preferences(app: &mut App) -> bool {
    let plugins_enabled = shell::preferences(app).plugins_enabled;
    crate::plugins::service(app).set_globally_enabled(plugins_enabled);
    if app.preview.last_plugins_enabled == plugins_enabled {
        return false;
    }
    app.preview.last_plugins_enabled = plugins_enabled;
    on_global_plugins_enabled_changed(app, plugins_enabled)
}

fn service_matches_entry(app: &App, entry: &FileEntry, target_id: Option<&str>) -> bool {
    let (pre, post) = crate::plugins::service(app).candidates_for(entry, None);
    match target_id {
        Some(id) => pre.iter().any(|c| c == id) || post.iter().any(|c| c == id),
        None => !pre.is_empty() || !post.is_empty(),
    }
}

/// Refreshes an open preview drawer live when a plugin reloads, changes settings, or toggles state.
pub(super) fn on_plugin_change(app: &mut App, change: &PluginChange, tx: &mut Tx) -> bool {
    if !app.preview.enabled || !app.preview.drawer.is_open() {
        return false;
    }
    let Some(entry) = app.preview.current.clone() else {
        return false;
    };
    if app.preview.drawer.is_suspended() {
        app.preview.loader.defer_on_resume = true;
        return false;
    }
    let showing_id = match &app.preview.viewer {
        Viewer::Plugin(plugin) if plugin.shows(&entry) => Some(plugin.plugin_id.as_str()),
        _ => None,
    };
    if !shell::preferences(app).plugins_enabled {
        return showing_id.is_some() && trigger_reload(app, entry, tx);
    }
    if let PluginChange::ConfigChanged { plugin_id } = change {
        return showing_id == Some(plugin_id.as_str()) && handle_config_change(app, entry, tx);
    }
    if should_reload_for_change(app, change, showing_id, &entry) {
        return trigger_reload(app, entry, tx);
    }
    false
}

fn handle_config_change(app: &mut App, entry: FileEntry, tx: &mut Tx) -> bool {
    let is_panel = matches!(&app.preview.viewer, Viewer::Plugin(p) if p.is_panel());
    if !is_panel {
        return trigger_reload(app, entry, tx);
    }
    let look = app.look.clone();
    if let Viewer::Plugin(plugin) = &mut app.preview.viewer
        && plugin.request_rerender(&look)
    {
        tx.wake_after(Duration::ZERO);
        return true;
    }
    false
}

fn should_reload_for_change(
    app: &App,
    change: &PluginChange,
    showing_id: Option<&str>,
    entry: &FileEntry,
) -> bool {
    match change {
        PluginChange::PluginReloaded { plugin_id }
        | PluginChange::OverrideBuiltinChanged { plugin_id, .. } => {
            showing_id == Some(plugin_id.as_str())
                || service_matches_entry(app, entry, Some(plugin_id))
        }
        PluginChange::EnabledChanged { plugin_id, enabled } => {
            if *enabled {
                service_matches_entry(app, entry, Some(plugin_id))
            } else {
                showing_id == Some(plugin_id.as_str())
            }
        }
        PluginChange::ReloadedAll => {
            matches!(
                app.preview.viewer,
                Viewer::Plugin(_) | Viewer::Message { .. }
            ) || service_matches_entry(app, entry, None)
        }
        PluginChange::ConfigChanged { .. } | PluginChange::HealthChanged { .. } => false,
    }
}

fn trigger_reload(app: &mut App, entry: FileEntry, tx: &mut Tx) -> bool {
    load::reload_keeping_view(app, entry);
    tx.wake_after(Duration::ZERO);
    true
}

/// Refreshes an open preview when the global `plugins_enabled` preference toggles.
fn on_global_plugins_enabled_changed(app: &mut App, enabled: bool) -> bool {
    if !app.preview.enabled || !app.preview.drawer.is_open() {
        return false;
    }
    let Some(entry) = app.preview.current.clone() else {
        return false;
    };
    let needs_reload = if enabled {
        service_matches_entry(app, &entry, None)
    } else {
        matches!(app.preview.viewer, Viewer::Plugin(_)) || app.preview.loader.plugin_load.is_some()
    };
    if needs_reload {
        load::reload_keeping_view(app, entry);
        true
    } else {
        false
    }
}
