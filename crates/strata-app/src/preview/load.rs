// SPDX-License-Identifier: MIT

use std::{
    cell::{Cell, RefCell},
    collections::HashSet,
    path::Path,
    rc::{Rc, Weak},
    sync::Arc,
    time::Duration,
};

use rune::Tx;
use strata_components::{
    code_view::highlight::{CodeBlocks, Highlighter, Theme},
    preview_drawer::{DocumentView, HeaderInfo, HostedPreview, PreviewTarget},
    viewers::archive::PromptState,
};
use strata_core::{
    file_activity,
    i18n::{file_size, tr},
    model::{FileEntry, Location},
    util::modified_date,
};
use strata_desktop::settings::{
    Preferences, configured_hardware_acceleration, configured_video_preview_backend,
};
use strata_fs::{
    adapters::LocalPreviewProvider,
    services::{
        DocumentLayout, INCORRECT_ARCHIVE_PASSWORD, LoadHandle, MediaPreviewSize, ModelPalette,
        Preview, PreviewContent, PreviewEvent, PreviewProvider, PreviewRequest, PreviewRequestId,
        SecretString, normalize_preview_text,
    },
};
use strata_kit::{
    icons::IconName,
    look::Look,
    theme::syntax::{Editor, editor},
};
use strata_preview::sandbox::{DocumentFormat, MediaPreviewBackend, polaris_gpu_available};

use super::{
    archive,
    document::{DocumentSpec, RenderedDocument, diagram_palette},
    model, pictures, route, sheet,
    viewer::{CodeSource, RenderedBody, Viewer, build_code_state},
};
use crate::{
    App,
    listing::known,
    shell,
    slots::{Ids, Later},
};

pub(super) const TEXT_BYTE_LIMIT: usize = 1024 * 1024;
const PREVIEW_SPINNER_DELAY: Duration = Duration::from_millis(120);
pub(super) const DEFAULT_MEDIA_EDGE: i32 = 520;
/// Maximum consecutive immediate retries when `HELD_FOR_OPERATION` arrives after
/// `file_activity::is_releasing()` has already returned to `false`.
const MAX_HELD_RETRIES: u8 = 3;

thread_local! {
    static HIGHLIGHTER: RefCell<Option<Highlighter>> = const { RefCell::new(None) };
    static HIGHLIGHT_WAITERS: RefCell<Vec<Weak<Later<App>>>> = const { RefCell::new(Vec::new()) };
}

fn shared_highlighter(look: &Look, waiter: &Rc<Later<App>>) -> Highlighter {
    let weak = Rc::downgrade(waiter);
    HIGHLIGHT_WAITERS.with(|slot| {
        let mut waiters = slot.borrow_mut();
        waiters.retain(|existing| existing.strong_count() > 0);
        if !waiters.iter().any(|existing| Weak::ptr_eq(existing, &weak)) {
            waiters.push(weak);
        }
    });
    HIGHLIGHTER.with(|slot| {
        let mut slot = slot.borrow_mut();
        if let Some(existing) = slot.as_ref() {
            return existing.clone();
        }
        let highlighter = Highlighter::new(Theme::new(look.syntax, look.syntax_extra.preprocessor));
        highlighter.set_waker(Arc::new(|| {
            glib::MainContext::default().invoke(notify_highlight_waiters);
        }));
        *slot = Some(highlighter.clone());
        highlighter
    })
}

fn notify_highlight_waiters() {
    let live: Vec<Rc<Later<App>>> = HIGHLIGHT_WAITERS.with(|slot| {
        let mut waiters = slot.borrow_mut();
        waiters.retain(|weak| weak.strong_count() > 0);
        waiters.iter().filter_map(Weak::upgrade).collect()
    });
    for later in live {
        later.then(|app: &mut App, tx: &mut Tx| {
            let blocks = app.preview.loader.poll_blocks();
            let viewer = app.preview.viewer.poll_async(tx);
            let editor = app.settings_dialog.poll_editor_highlight();
            blocks | viewer | editor
        });
    }
}

#[cfg(test)]
pub(super) fn live_highlight_waiter_count() -> usize {
    HIGHLIGHT_WAITERS.with(|slot| {
        let mut waiters = slot.borrow_mut();
        waiters.retain(|weak| weak.strong_count() > 0);
        waiters.len()
    })
}

pub(super) struct Loader {
    provider: Rc<dyn PreviewProvider>,
    media_backend: Rc<Cell<MediaPreviewBackend>>,
    pub(super) later: Later<App>,
    pub(super) ids: Ids,
    waiter: Rc<Later<App>>,
    highlighter: Option<Highlighter>,
    blocks: Option<CodeBlocks>,
    last_editor: Option<Editor>,
    last_model_palette: Option<ModelPalette>,
    next_request: u64,
    pub(super) current_request: Option<PreviewRequestId>,
    active_load: Option<LoadHandle>,
    pub(super) plugin_load: Option<super::plugin_load::PluginLoadState>,
    pub(super) tried_plugins: HashSet<String>,
    skip_plugins_for_request: bool,
    spinner_timer: Rc<RefCell<Option<glib::SourceId>>>,
    pub(super) defer_on_resume: bool,
    pub(super) focus_archive_on_ready: bool,
    pub(super) focus_archive_request: Option<PreviewRequestId>,
    held_retry: Option<(Location, u8)>,
    pub(super) log_follow: Option<super::log_follow::LogFollow>,
    pub(super) log_generation: u64,
}

impl Loader {
    pub(super) fn new(later: Later<App>, ids: Ids) -> Self {
        let media_backend = Rc::new(Cell::new(MediaPreviewBackend::Automatic));
        let backend_reader = media_backend.clone();
        let waiter = Rc::new(later.clone());
        Self {
            provider: Rc::new(LocalPreviewProvider::new(Rc::new(move || {
                backend_reader.get()
            }))),
            media_backend,
            later,
            ids,
            waiter,
            highlighter: None,
            blocks: None,
            last_editor: None,
            last_model_palette: None,
            next_request: 1,
            current_request: None,
            active_load: None,
            plugin_load: None,
            tried_plugins: HashSet::new(),
            skip_plugins_for_request: false,
            spinner_timer: Rc::default(),
            defer_on_resume: false,
            focus_archive_on_ready: false,
            focus_archive_request: None,
            held_retry: None,
            log_follow: None,
            log_generation: 0,
        }
    }

    pub(super) fn provider(&self) -> Rc<dyn PreviewProvider> {
        self.provider.clone()
    }

    #[cfg(test)]
    pub(super) fn set_provider(&mut self, provider: Rc<dyn PreviewProvider>) {
        self.provider = provider;
    }

    pub(super) fn set_media_backend(&self, backend: MediaPreviewBackend) {
        self.media_backend.set(backend);
    }

    #[cfg(test)]
    pub(super) fn media_backend(&self) -> MediaPreviewBackend {
        self.media_backend.get()
    }

    pub(super) fn is_active(&self) -> bool {
        self.active_load.is_some() || self.plugin_load.is_some()
    }

    pub(super) fn clear_spinner_timer(&mut self) {
        if let Some(timer) = self.spinner_timer.borrow_mut().take() {
            timer.remove();
        }
    }

    pub(super) fn cancel(&mut self) {
        self.current_request = None;
        self.active_load = None;
        self.plugin_load = None;
        self.tried_plugins.clear();
        self.skip_plugins_for_request = false;
        self.defer_on_resume = false;
        self.focus_archive_request = None;
        self.log_follow = None;
        self.clear_spinner_timer();
    }

    pub(super) fn take_focus_archive(&mut self, expected: PreviewRequestId) -> bool {
        self.focus_archive_request.take() == Some(expected)
    }

    pub(super) fn reset_held_retry(&mut self) {
        self.held_retry = None;
    }

    fn next_held_retry(&mut self, location: &Location) -> bool {
        let attempts = match &self.held_retry {
            Some((previous, count)) if previous == location => *count,
            _ => 0,
        };
        if attempts >= MAX_HELD_RETRIES {
            self.held_retry = Some((location.clone(), MAX_HELD_RETRIES));
            return false;
        }
        self.held_retry = Some((location.clone(), attempts + 1));
        true
    }

    pub(super) fn sync_theme(&mut self, look: &Look) {
        let current = editor(look);
        if self.last_editor == Some(current) {
            return;
        }
        self.last_editor = Some(current);
        if let Some(highlighter) = &self.highlighter {
            highlighter.set_theme(Theme::new(look.syntax, look.syntax_extra.preprocessor));
        }
    }

    pub(super) fn note_model_palette(&mut self, palette: ModelPalette) -> bool {
        self.last_model_palette
            .replace(palette)
            .is_some_and(|previous| previous != palette)
    }

    pub(super) fn poll_blocks(&mut self) -> bool {
        self.blocks.as_mut().is_some_and(CodeBlocks::poll)
    }

    pub(super) fn highlighter(&mut self, look: &Look) -> Highlighter {
        if let Some(existing) = &self.highlighter {
            return existing.clone();
        }
        let highlighter = shared_highlighter(look, &self.waiter);
        self.last_editor = Some(editor(look));
        self.highlighter = Some(highlighter.clone());
        highlighter
    }

    fn blocks(&mut self, look: &Look) -> CodeBlocks {
        if let Some(existing) = &self.blocks {
            return existing.clone();
        }
        let blocks = self.highlighter(look).blocks();
        self.blocks = Some(blocks.clone());
        blocks
    }
}

pub(super) fn effective_media_backend(saved: &Preferences) -> MediaPreviewBackend {
    if !configured_hardware_acceleration(saved, polaris_gpu_available()) {
        MediaPreviewBackend::Software
    } else {
        configured_video_preview_backend(saved)
    }
}

pub(super) fn identity_for(
    look: &Look,
    entry: &FileEntry,
    content_type: Option<&str>,
) -> HeaderInfo {
    let size = known(&entry.size).map_or_else(|| "—".to_owned(), file_size);
    let modified = modified_date(entry);
    let kind = content_type
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| extension_label(entry));
    let icon = look
        .icon_named(crate::entry_icon::entry_icon(entry))
        .unwrap_or_else(|| look.icon(icon_for(entry)));
    HeaderInfo::new(entry.display_name.clone())
        .icon(icon)
        .details([size, modified, kind])
}

fn extension_label(entry: &FileEntry) -> String {
    entry
        .location
        .native_path()
        .and_then(Path::extension)
        .and_then(|ext| ext.to_str())
        .unwrap_or("file")
        .to_owned()
}

fn icon_for(entry: &FileEntry) -> IconName {
    if entry.is_directory() {
        return IconName::Folder;
    }
    IconName::FileText
}

pub(super) fn start(app: &mut App, entry: FileEntry) {
    app.preview.loader.reset_held_retry();
    let render_document = shell::preferences(app).render_documents_by_default;
    app.preview.document_view = if render_document {
        DocumentView::Rendered
    } else {
        DocumentView::Source
    };
    start_request(app, entry, render_document, None);
}

pub(super) fn start_with_password(app: &mut App, entry: FileEntry, password: SecretString) {
    app.preview.loader.reset_held_retry();
    let render_document = shell::preferences(app).render_documents_by_default;
    start_request_with_options(app, entry, render_document, Some(password), true);
}

pub(super) fn show_builtin_preview(app: &mut App) {
    let Some(entry) = app.preview.current.clone() else {
        return;
    };
    app.preview.loader.reset_held_retry();
    let render_document = app.preview.document_view == DocumentView::Rendered;
    start_request_with_options(app, entry, render_document, None, true);
}

pub(super) fn reload_rendered(app: &mut App, entry: FileEntry) {
    app.preview.loader.reset_held_retry();
    app.preview.document_view = DocumentView::Rendered;
    start_request(app, entry, true, None);
}

pub(super) fn reload_keeping_view(app: &mut App, entry: FileEntry) {
    app.preview.loader.reset_held_retry();
    let render_document = app.preview.document_view == DocumentView::Rendered;
    start_request(app, entry, render_document, None);
}

fn reload_keeping_view_retry(app: &mut App, entry: FileEntry) {
    let render_document = app.preview.document_view == DocumentView::Rendered;
    start_request(app, entry, render_document, None);
}

fn start_request(
    app: &mut App,
    entry: FileEntry,
    render_document: bool,
    archive_password: Option<SecretString>,
) {
    start_request_with_options(app, entry, render_document, archive_password, false);
}

fn start_request_with_options(
    app: &mut App,
    entry: FileEntry,
    render_document: bool,
    archive_password: Option<SecretString>,
    skip_plugins: bool,
) {
    super::ensure_operations_watch(app);
    app.preview.released_from = None;
    app.preview.archive_password.clone_from(&archive_password);
    app.preview.header_source = Some((entry.clone(), None));
    app.preview.header = identity_for(&app.look, &entry, None);
    let later = app.preview.loader.later.clone();
    app.preview.details.load(&entry, later);
    let focus_archive = std::mem::replace(&mut app.preview.loader.focus_archive_on_ready, false);
    app.preview.loader.cancel();
    let model_palette = model::palette(&app.look);
    app.preview.loader.last_model_palette = Some(model_palette);
    if app.preview.drawer.is_suspended() {
        app.preview.loader.defer_on_resume = true;
        app.preview.loader.focus_archive_on_ready = focus_archive;
        app.preview.viewer.stop();
        app.preview.viewer = Viewer::Empty;
        app.preview.outgoing_audio_art = None;
        return;
    }
    let request_id = PreviewRequestId(app.preview.loader.next_request);
    app.preview.loader.next_request = app.preview.loader.next_request.saturating_add(1);
    app.preview.loader.current_request = Some(request_id);
    app.preview.loader.skip_plugins_for_request = skip_plugins;
    if focus_archive {
        app.preview.loader.focus_archive_request = Some(request_id);
    }
    schedule_spinner(app, request_id);

    if matches!(app.preview.viewer, Viewer::Decoding(_)) {
        app.preview.viewer = Viewer::Empty;
    }
    if !skip_plugins
        && super::plugin_load::try_pre_builtin(
            app,
            super::plugin_load::PreBuiltinRequest {
                request_id,
                entry: &entry,
                render_document,
                archive_password: archive_password.clone(),
            },
        )
    {
        return;
    }
    start_builtin_for_request(app, request_id, entry, render_document, archive_password);
}

pub(super) fn start_builtin_for_request(
    app: &mut App,
    request_id: PreviewRequestId,
    entry: FileEntry,
    render_document: bool,
    archive_password: Option<SecretString>,
) {
    let model_palette = model::palette(&app.look);
    app.preview.loader.last_model_palette = Some(model_palette);
    let later = app.preview.loader.later.clone();
    let emit = Rc::new(move |event: PreviewEvent| {
        later.then(move |app: &mut App, tx: &mut Tx| on_event(app, request_id, event, tx));
    });
    if let Some(frame) = model::opening(app, &entry) {
        app.preview.viewer.stop();
        app.preview.outgoing_audio_art = None;
        app.preview.viewer = frame;
    }
    let request = PreviewRequest {
        id: request_id,
        entry,
        text_byte_limit: TEXT_BYTE_LIMIT,
        render_document,
        pdf_page: match app.preview.pending_target {
            Some(PreviewTarget::Page(page)) => {
                i32::try_from(page.saturating_sub(1)).unwrap_or(i32::MAX)
            }
            _ => 0,
        },
        media_size: MediaPreviewSize::for_viewport(DEFAULT_MEDIA_EDGE, DEFAULT_MEDIA_EDGE, 1),
        image_edge: None,
        model_palette,
        model_view: Default::default(),
        archive_password,
    };
    let handle = app.preview.loader.provider.load(request, emit);
    app.preview.loader.active_load = Some(handle);
}

fn uses_model_palette(entry: &FileEntry) -> bool {
    strata_fs::services::is_model(entry)
        || strata_fs::services::route_preview::RouteFormat::for_name(&entry.native_name).is_some()
}

/// Re-renders (or marks deferred while narrow-suspended) an open model or route preview
/// when the active `ModelPalette` changes.
pub(super) fn sync_palette(app: &mut App) -> bool {
    let palette = model::palette(&app.look);
    if !app.preview.loader.note_model_palette(palette) {
        return false;
    }
    reload_for_palette(app)
}

fn reload_for_palette(app: &mut App) -> bool {
    if !app.preview.enabled
        || app.preview.reload_on_tab_shown
        || app.preview.focus_timer.borrow().is_some()
    {
        return false;
    }
    let Some(entry) = app.preview.current.clone().filter(uses_model_palette) else {
        return false;
    };
    if app.preview.drawer.is_suspended() {
        defer_palette_reload(app);
        return false;
    }
    if !app.preview.drawer.is_open() {
        return false;
    }
    if app.preview.loader.is_active() || matches!(app.preview.viewer, Viewer::Decoding(_)) {
        reload_keeping_view(app, entry);
        return true;
    }
    match &app.preview.viewer {
        Viewer::Model(model) if model.shows(&entry) => model::rerender(app),
        Viewer::Route(route) if route.shows(&entry) => route::rerender(app),
        _ => false,
    }
}

fn defer_palette_reload(app: &mut App) {
    match &mut app.preview.viewer {
        Viewer::Model(model) if model.state.failed().is_none() => {
            model.invalidate_render();
            app.preview.loader.defer_on_resume = true;
        }
        Viewer::Route(route) => {
            route.invalidate_render();
            app.preview.loader.defer_on_resume = true;
        }
        Viewer::Decoding(_) => {
            app.preview.loader.defer_on_resume = true;
        }
        _ if app.preview.loader.is_active() => {
            app.preview.loader.cancel();
            app.preview.loader.defer_on_resume = true;
        }
        _ => {}
    }
}

/// Reloads a deferred preview when drawer space returns, preserving model camera or route state.
pub(super) fn resume_deferred(app: &mut App, entry: FileEntry) {
    let in_place = match &app.preview.viewer {
        Viewer::Model(model)
            if model.shows(&entry) && model.state.has_image() && model.state.failed().is_none() =>
        {
            model::rerender(app)
        }
        Viewer::Route(route) if route.shows(&entry) => route::rerender(app),
        _ => false,
    };
    if !in_place {
        start(app, entry);
    }
}

fn schedule_spinner(app: &mut App, expected: PreviewRequestId) {
    let later = app.preview.loader.later.clone();
    let slot = app.preview.loader.spinner_timer.clone();
    let source = glib::timeout_add_local_once(PREVIEW_SPINNER_DELAY, move || {
        slot.borrow_mut().take();
        later.then(move |app: &mut App, _: &mut Tx| {
            let waiting = app.preview.enabled
                && app.preview.loader.current_request == Some(expected)
                && app.preview.viewer.is_empty();
            if waiting {
                app.preview.viewer = Viewer::Loading;
                return true;
            }
            false
        });
    });
    app.preview.loader.spinner_timer.replace(Some(source));
}

pub(super) fn on_event(
    app: &mut App,
    expected: PreviewRequestId,
    event: PreviewEvent,
    tx: &mut Tx,
) -> bool {
    if !app.preview.enabled || app.preview.loader.current_request != Some(expected) {
        return false;
    }
    if let Some(timer) = app.preview.loader.spinner_timer.borrow_mut().take() {
        timer.remove();
    }
    match event {
        PreviewEvent::Progress { stage, .. } => {
            if model::progress(app, stage) {
                return true;
            }
            if app.preview.viewer.is_empty() {
                app.preview.viewer = Viewer::Loading;
                return true;
            }
            false
        }
        PreviewEvent::Ready(loaded) => {
            app.preview.loader.active_load = None;
            app.preview.loader.current_request = None;
            if matches!(loaded.content, PreviewContent::Unsupported)
                && !app.preview.loader.skip_plugins_for_request
            {
                let tried = app.preview.loader.tried_plugins.clone();
                match super::plugin_load::try_post_builtin(app, expected, loaded, &tried) {
                    None => return false,
                    Some(fallback_loaded) => {
                        app.preview.loader.reset_held_retry();
                        render_ready(app, fallback_loaded, tx);
                        super::wake_if_focus_handoff(app, tx);
                        return true;
                    }
                }
            }
            if !defers_secondary_load(&loaded.content) {
                app.preview.loader.reset_held_retry();
            }
            render_ready(app, loaded, tx);
            super::wake_if_focus_handoff(app, tx);
            true
        }
        PreviewEvent::NeedsPassword { entry, .. } => {
            app.preview.archive_password = None;
            app.preview.loader.active_load = None;
            app.preview.loader.current_request = None;
            app.preview.loader.reset_held_retry();
            render_password_prompt(app, (expected, &entry), None, tx);
            super::wake_if_focus_handoff(app, tx);
            true
        }
        PreviewEvent::Failed { entry, message, .. } => {
            app.preview.archive_password = None;
            app.preview.loader.active_load = None;
            app.preview.loader.current_request = None;
            render_failed(app, (expected, &entry), &message, tx);
            super::wake_if_focus_handoff(app, tx);
            true
        }
    }
}

fn render_password_prompt(
    app: &mut App,
    (expected, entry): (PreviewRequestId, &FileEntry),
    error: Option<String>,
    tx: &mut Tx,
) {
    let focus = app.preview.loader.take_focus_archive(expected);
    app.preview.outgoing_audio_art = None;
    app.preview.header_source = Some((entry.clone(), None));
    app.preview.header = identity_for(&app.look, entry, None);
    let mut prompt = match std::mem::replace(&mut app.preview.viewer, Viewer::Empty) {
        Viewer::ArchivePrompt(existing) if error.is_some() => existing,
        mut other => {
            other.stop();
            Box::new(PromptState::default())
        }
    };
    prompt.set_error(error);
    if focus {
        prompt.focus();
        super::arm_focus_handoff(app, tx);
        tx.focus_when_shown(archive::PROMPT_FIELD_KEY, true);
    }
    app.preview.viewer = Viewer::ArchivePrompt(prompt);
}

fn defers_secondary_load(content: &PreviewContent) -> bool {
    matches!(
        content,
        PreviewContent::SandboxedMedia { .. }
            | PreviewContent::Pdf { .. }
            | PreviewContent::Model { .. }
    )
}

pub(super) fn handle_held_for_operation(app: &mut App, entry: &FileEntry, tx: &mut Tx) -> bool {
    if !app.preview.enabled {
        return false;
    }
    if !file_activity::is_releasing() {
        if !app.preview.loader.next_held_retry(&entry.location) {
            return false;
        }
        app.preview.viewer.stop();
        app.preview.viewer = Viewer::Empty;
        reload_keeping_view_retry(app, entry.clone());
        tx.wake_after(Duration::ZERO);
        return true;
    }
    super::ensure_operations_watch(app);
    app.preview.loader.cancel();
    app.preview.loader.reset_held_retry();
    app.preview.viewer.stop();
    app.preview.viewer = Viewer::Empty;
    app.preview.outgoing_audio_art = None;
    app.preview.released_from = Some(super::Released::Entry {
        entry: Box::new(entry.clone()),
        depth: app.preview.current_depth,
    });
    tx.wake_after(Duration::ZERO);
    true
}

fn render_failed(
    app: &mut App,
    (expected, entry): (PreviewRequestId, &FileEntry),
    message: &str,
    tx: &mut Tx,
) {
    if message == file_activity::HELD_FOR_OPERATION {
        let focus_archive = app.preview.loader.take_focus_archive(expected);
        if focus_archive {
            app.preview.loader.focus_archive_on_ready = true;
        }
        if handle_held_for_operation(app, entry, tx) {
            return;
        }
        app.preview.loader.focus_archive_on_ready = false;
    }
    if message == INCORRECT_ARCHIVE_PASSWORD {
        render_password_prompt(app, (expected, entry), Some(tr(message)), tx);
        return;
    }
    let _ = app.preview.loader.take_focus_archive(expected);
    app.preview.viewer.stop();
    app.preview.outgoing_audio_art = None;
    let offers_open = !app.browser.is_chooser_mode()
        && message == strata_preview::sandbox::PDF_PASSWORD_PROTECTED;
    if !offers_open && let Some(family) = super::media::sequence::named_family(entry) {
        app.preview.viewer = super::media::failed(app, entry.clone(), family, message, tx);
        return;
    }
    app.preview.media_checks.stop();
    app.preview.viewer = Viewer::unavailable_message(message, offers_open);
}

pub(super) fn render_ready(app: &mut App, loaded: Preview, tx: &mut Tx) {
    let focus_archive = app.preview.loader.take_focus_archive(loaded.request_id);
    app.preview.viewer.stop();
    app.preview.header_source = Some((loaded.entry.clone(), Some(loaded.content_type.clone())));
    app.preview.header = identity_for(&app.look, &loaded.entry, Some(&loaded.content_type));
    let entry = loaded.entry.clone();
    app.preview.viewer = build_ready_viewer(app, loaded, focus_archive, tx);
    super::log_follow::start(app, &entry);
    app.preview.outgoing_audio_art = None;
    if !matches!(app.preview.viewer, Viewer::Media(_)) {
        app.preview.media_checks.stop();
    }
    app.preview.viewer.reset_viewport(tx);
    let _ = apply_pending_target(app, tx);
    reapply_active_find(app, tx);
    if super::is_relative_header_live(app) && !app.preview.dates.is_armed() {
        tx.wake_after(Duration::ZERO);
    }
}

/// Applies and clears the search-result target once its viewer is ready or already open.
pub(super) fn apply_pending_target(app: &mut App, tx: &mut Tx) -> bool {
    let Some(target) = app.preview.pending_target.take() else {
        return false;
    };
    let changed = app.preview.viewer.jump_to(target, tx);
    if changed {
        super::log_follow::open_at(app, target);
        tx.wake_after(Duration::ZERO);
    }
    changed
}

fn build_ready_viewer(app: &mut App, loaded: Preview, focus_archive: bool, tx: &mut Tx) -> Viewer {
    let wrap = shell::preferences(app).preview_text_wrap;
    let highlighter = app.preview.loader.highlighter(&app.look);
    let file_name = loaded.entry.native_name.to_string_lossy().into_owned();
    match loaded.content {
        PreviewContent::Archive { tree } => build_archive_viewer(app, &tree, focus_archive, tx),
        PreviewContent::Text { content, truncated } => Viewer::code(
            CodeSource {
                content: normalize_preview_text(&content).into_owned(),
                truncated,
                wrap,
                file_name: &file_name,
                fallback_reason: None,
            },
            &highlighter,
        ),
        PreviewContent::Document {
            source,
            document,
            fallback_reason,
            warnings,
            truncated,
        } => build_document_viewer(
            app,
            DocumentLoad {
                entry: &loaded.entry,
                content_type: &loaded.content_type,
                file_name: &file_name,
                source,
                document,
                fallback_reason,
                warnings,
                truncated,
                wrap,
            },
            &highlighter,
        ),
        PreviewContent::Rendered { document, warnings } => {
            let body = build_rendered_body(
                app,
                &loaded.entry,
                &loaded.content_type,
                (document, warnings),
                false,
                wrap,
            );
            Viewer::rendered_only(body)
        }
        content => pictures::viewer(app, Preview { content, ..loaded }, tx),
    }
}

fn build_archive_viewer(
    app: &mut App,
    tree: &strata_fs::services::ArchivePreviewTree,
    focus_archive: bool,
    tx: &mut Tx,
) -> Viewer {
    let mut state = archive::build_state(tree, &app.preview.loader.ids);
    if focus_archive {
        state.enter();
        super::arm_focus_handoff(app, tx);
        tx.focus_when_shown(archive::ARCHIVE_KEY, true);
    }
    Viewer::Archive(Box::new(state))
}

pub(super) fn reapply_active_find_pub(app: &mut App, tx: &mut Tx) {
    reapply_active_find(app, tx);
}

fn reapply_active_find(app: &mut App, tx: &mut Tx) {
    if app.preview.drawer.is_finding() {
        let query = app.preview.drawer.find_query().to_owned();
        app.preview.viewer.find(&query);
        tx.wake_after(Duration::ZERO);
    }
}

struct DocumentLoad<'a> {
    entry: &'a FileEntry,
    content_type: &'a str,
    file_name: &'a str,
    source: String,
    document: Option<DocumentLayout>,
    fallback_reason: Option<String>,
    warnings: Vec<String>,
    truncated: bool,
    wrap: bool,
}

fn build_document_viewer(
    app: &mut App,
    load: DocumentLoad<'_>,
    highlighter: &Highlighter,
) -> Viewer {
    let render_pending = load.document.is_none() && load.fallback_reason.is_none();
    let code = build_code_state(
        CodeSource {
            content: normalize_preview_text(&load.source).into_owned(),
            truncated: load.truncated,
            wrap: load.wrap,
            file_name: load.file_name,
            fallback_reason: load.fallback_reason.as_deref(),
        },
        highlighter,
    );
    let warnings = load.warnings;
    let rendered = load.document.map(|doc_layout| {
        build_rendered_body(
            app,
            load.entry,
            load.content_type,
            (doc_layout, warnings),
            true,
            load.wrap,
        )
    });
    Viewer::document(app.preview.document_view, rendered, code, render_pending)
}

fn build_rendered_body(
    app: &mut App,
    entry: &FileEntry,
    content_type: &str,
    (layout, warnings): (DocumentLayout, Vec<String>),
    source_available: bool,
    wrap: bool,
) -> RenderedBody {
    if sheet::is_table_file(content_type, &entry.native_name)
        && let Some(grid) = sheet::from_layout(&layout, &warnings, source_available)
    {
        return RenderedBody::Sheet(Box::new(grid));
    }
    let word_processor =
        !source_available && DocumentFormat::for_file(content_type, &entry.native_name).is_some();
    let blocks = app.preview.loader.blocks(&app.look);
    let later = app.preview.loader.later.clone();
    let doc = RenderedDocument::new(DocumentSpec {
        layout,
        warnings,
        wrap: (!word_processor).then_some(wrap),
        source_available,
        document_path: entry.location.native_path().map(Path::to_path_buf),
        blocks,
        later,
        image_cache: app.window.image_cache().cloned(),
        palette: diagram_palette(&app.look),
    });
    RenderedBody::Document(Box::new(doc))
}
