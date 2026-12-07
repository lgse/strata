// SPDX-License-Identifier: MIT

//! Preview drawer viewer adapter for Tier 1 (`PluginSimpleView`) and Tier 2 (`LuauView`)
//! custom Luau preview plugins, plus non-fatal runtime error cards with built-in fallback.

use std::collections::HashMap;
use std::rc::Rc;

use rune::{Align, Cx, El, ImageCache, Pixels, Tx, col, el, icon, row, text};
use rune_kit::Button;
use strata_components::code_view::highlight::Highlighter;
use strata_components::luau_view::{LuauView, LuauViewIntent, LuauViewState};
use strata_components::preview_drawer::{FindStatus, HostedPreview};
use strata_components::viewers::plugin_simple::{
    PluginSimpleIntent, PluginSimpleState, PluginSimpleView,
};
use strata_core::i18n::tr;
use strata_core::model::FileEntry;
use strata_kit::icons::IconName;
use strata_kit::look::Look;
use strata_plugin_ir::{
    PanelCtx, PanelPreview, PluginFindStatus, PreviewViewportCtx, SimplePreview,
};

use super::labels;
use crate::plugins::{DecodedPluginImage, PluginService, PluginSessionEvent};
use crate::{App, buttons, shell};

/// Root key for the Tier 1 simple plugin preview viewer.
pub(crate) const PLUGIN_SIMPLE_KEY: &str = "preview-plugin-simple";
/// Root key for the Tier 2 interactive panel plugin preview viewer.
pub(crate) const PLUGIN_PANEL_KEY: &str = "preview-plugin-panel";
/// Root key for the plugin error card.
pub(crate) const PLUGIN_ERROR_KEY: &str = "preview-plugin-error";
/// Key of the "Show built-in preview" button on a plugin error card.
pub(crate) const PLUGIN_FALLBACK_BTN_KEY: &str = "preview-plugin-fallback";
/// Key of the "Open Settings" button on a plugin error card.
pub(crate) const PLUGIN_SETTINGS_BTN_KEY: &str = "preview-plugin-settings";
/// Key of the "Copy traceback" button on a plugin error card.
pub(crate) const PLUGIN_COPY_TRACEBACK_KEY: &str = "preview-plugin-copy-traceback";

pub(super) enum PluginBody {
    Simple {
        preview: Box<SimplePreview>,
        state: PluginSimpleState,
    },
    Panel {
        preview: Box<PanelPreview>,
        state: Box<LuauViewState>,
        find_status: Option<FindStatus>,
    },
    Error {
        message: String,
        traceback: String,
        can_fallback_builtin: bool,
    },
}

pub(super) struct PluginInit {
    pub(super) plugin_id: String,
    pub(super) plugin_name: String,
    pub(super) session_id: u64,
    pub(super) entry: FileEntry,
    pub(super) service: Rc<PluginService>,
    pub(super) viewport_ctx: PreviewViewportCtx,
    pub(super) wrap: bool,
    pub(super) was_pre_builtin: bool,
}

pub(super) struct PluginViewer {
    pub(super) plugin_id: String,
    pub(super) plugin_name: String,
    pub(super) session_id: u64,
    pub(super) entry: FileEntry,
    pub(super) header_details: Vec<String>,
    pub(super) body: PluginBody,
    service: Rc<PluginService>,
    viewport_ctx: PreviewViewportCtx,
    find_query: Option<String>,
    wrap: bool,
    was_pre_builtin: bool,
    session_closed: bool,
    cached_text_focused: bool,
}

pub(super) struct PanelResources<'a> {
    pub(super) image_cache: Option<&'a std::sync::Arc<ImageCache>>,
    pub(super) highlighter: &'a Highlighter,
}

impl PluginViewer {
    pub(super) fn simple(
        init: PluginInit,
        preview: Box<SimplePreview>,
        decoded_image: Option<DecodedPluginImage>,
        cache: Option<&ImageCache>,
    ) -> Self {
        let mut state = PluginSimpleState::new();
        if let Some(img) = decoded_image {
            let pixels = Pixels::new();
            shell::upload_rgba(cache, &pixels, img.width, img.height, img.rgba);
            state.set_image(pixels, [img.width, img.height], img.has_alpha);
        }
        let header_details = preview.header_details.clone();
        Self {
            plugin_id: init.plugin_id,
            plugin_name: init.plugin_name,
            session_id: init.session_id,
            entry: init.entry,
            header_details,
            body: PluginBody::Simple { preview, state },
            service: init.service,
            viewport_ctx: init.viewport_ctx,
            find_query: None,
            wrap: init.wrap,
            was_pre_builtin: init.was_pre_builtin,
            session_closed: false,
            cached_text_focused: false,
        }
    }

    pub(super) fn panel(
        init: PluginInit,
        preview: Box<PanelPreview>,
        decoded_paths: HashMap<String, DecodedPluginImage>,
        resources: PanelResources<'_>,
    ) -> Self {
        let mut state = LuauViewState::new();
        upload_decoded_paths(
            &mut state,
            decoded_paths,
            resources.image_cache.map(std::sync::Arc::as_ref),
        );
        state.sync(
            &preview.node,
            PLUGIN_PANEL_KEY,
            resources.image_cache,
            Some(resources.highlighter),
        );
        let header_details = preview.header_details.clone();
        let wrap = preview.wrap.unwrap_or(init.wrap);
        Self {
            plugin_id: init.plugin_id,
            plugin_name: init.plugin_name,
            session_id: init.session_id,
            entry: init.entry,
            header_details,
            body: PluginBody::Panel {
                preview,
                state: Box::new(state),
                find_status: None,
            },
            service: init.service,
            viewport_ctx: init.viewport_ctx,
            find_query: None,
            wrap,
            was_pre_builtin: init.was_pre_builtin,
            session_closed: false,
            cached_text_focused: false,
        }
    }

    pub(super) fn error(
        init: PluginInit,
        message: String,
        traceback: String,
        can_fallback_builtin: bool,
    ) -> Self {
        Self {
            plugin_id: init.plugin_id,
            plugin_name: init.plugin_name,
            session_id: init.session_id,
            entry: init.entry,
            header_details: Vec::new(),
            body: PluginBody::Error {
                message,
                traceback,
                can_fallback_builtin,
            },
            service: init.service,
            viewport_ctx: init.viewport_ctx,
            find_query: None,
            wrap: init.wrap,
            was_pre_builtin: init.was_pre_builtin,
            session_closed: true,
            cached_text_focused: false,
        }
    }

    pub(super) fn panel_ctx(&self) -> PanelCtx {
        PanelCtx {
            viewport: self.viewport_ctx.clone(),
            config: serde_json::Map::new(),
            find_query: self.find_query.clone(),
            wrap: self.wrap,
        }
    }

    pub(super) fn is_panel(&self) -> bool {
        matches!(self.body, PluginBody::Panel { .. })
    }

    pub(super) fn shows(&self, entry: &FileEntry) -> bool {
        self.entry.location == entry.location
    }

    pub(super) fn is_text_input_focused(&self) -> bool {
        let PluginBody::Panel { state, .. } = &self.body else {
            return false;
        };
        self.cached_text_focused
            || state.text_edits.values().any(|edit| edit.focused)
            || state.number_fields.values().any(|nf| nf.edit().focused)
    }

    pub(super) fn is_text_input_focused_tx(&self, tx: &Tx) -> bool {
        let PluginBody::Panel { state, .. } = &self.body else {
            return false;
        };
        state.has_focused_text_input(tx)
    }

    pub(super) fn is_dropdown_open(&self) -> bool {
        matches!(
            &self.body,
            PluginBody::Panel { state, .. } if state.open_dropdown.is_some()
        )
    }

    pub(super) fn owns_focus_key(&self, focused: Option<&str>) -> bool {
        let Some(key) = focused else {
            return false;
        };
        if key.starts_with("preview-plugin") {
            return true;
        }
        let PluginBody::Panel { preview, state, .. } = &self.body else {
            return false;
        };
        if state.focused_input.as_deref() == Some(key)
            || state.sliders.contains_key(key)
            || state.viewports.contains_key(key)
            || view_node_owns_key(&preview.node, key)
        {
            return true;
        }
        let Some(stem) = strip_control_suffix(key) else {
            return false;
        };
        state.text_edits.contains_key(stem)
            || state.number_fields.contains_key(stem)
            || state.viewports.contains_key(stem)
            || state.open_dropdown.as_deref() == Some(stem)
            || view_node_owns_key(&preview.node, stem)
    }

    pub(super) fn leaves_on_left(&self) -> bool {
        if self.is_text_input_focused() {
            return false;
        }
        !matches!(
            &self.body,
            PluginBody::Panel { preview, .. } if preview.captures_left_key
        )
    }

    pub(super) fn apply_session_event(
        &mut self,
        event: PluginSessionEvent,
        image_cache: Option<&std::sync::Arc<ImageCache>>,
        highlighter: &Highlighter,
    ) -> bool {
        match event {
            PluginSessionEvent::PanelUpdated {
                panel,
                decoded_paths,
                find_status,
                update_find_status,
            } => {
                let PluginBody::Panel {
                    preview,
                    state,
                    find_status: current_status,
                } = &mut self.body
                else {
                    return false;
                };
                upload_decoded_paths(
                    state,
                    decoded_paths,
                    image_cache.map(std::sync::Arc::as_ref),
                );
                state.sync(
                    &panel.node,
                    PLUGIN_PANEL_KEY,
                    image_cache,
                    Some(highlighter),
                );
                self.header_details = panel.header_details.clone();
                if let Some(wrap) = panel.wrap {
                    self.wrap = wrap;
                }
                *preview = panel;
                if update_find_status {
                    *current_status = find_status.map(to_find_status);
                }
                true
            }
            PluginSessionEvent::FindStatusUpdated(status) => {
                let PluginBody::Panel { find_status, .. } = &mut self.body else {
                    return false;
                };
                *find_status = status.map(to_find_status);
                true
            }
            PluginSessionEvent::Error { message, traceback } => {
                self.session_closed = true;
                self.cached_text_focused = false;
                self.header_details.clear();
                self.body = PluginBody::Error {
                    message,
                    traceback,
                    can_fallback_builtin: self.was_pre_builtin,
                };
                true
            }
        }
    }

    pub(super) fn request_rerender(&mut self, look: &Look) -> bool {
        self.viewport_ctx.is_light = crate::plugins::is_light_look(look);
        self.viewport_ctx.reduce_motion = !look.animations;
        if self.is_panel() && !self.session_closed {
            self.service
                .send_render(&self.plugin_id, self.session_id, self.panel_ctx());
            return true;
        }
        false
    }

    pub(super) fn set_wrap(&mut self, wrap: bool) {
        if self.wrap == wrap {
            return;
        }
        self.wrap = wrap;
        if self.wrap().is_some() && !self.session_closed {
            self.service
                .send_render(&self.plugin_id, self.session_id, self.panel_ctx());
        }
    }

    pub(super) fn poll(&mut self, tx: &mut Tx) -> bool {
        let PluginBody::Panel { state, .. } = &mut self.body else {
            self.cached_text_focused = false;
            return false;
        };
        let focused = state.has_focused_text_input(tx);
        let focus_changed = self.cached_text_focused != focused;
        self.cached_text_focused = focused;
        state.poll(tx) | focus_changed
    }

    pub(super) fn poll_async(&mut self, tx: &mut Tx) -> bool {
        self.poll(tx)
    }

    pub(super) fn reset_viewport(&mut self) {
        if let PluginBody::Simple { state, .. } = &mut self.body {
            let _ = state.viewport.reset();
        }
    }

    pub(super) fn stop(&mut self) {
        if !self.session_closed {
            self.session_closed = true;
            self.service.close_session(&self.plugin_id, self.session_id);
        }
    }

    pub(super) fn dispatch_action(&self, handler: String, payload: serde_json::Value) {
        if !self.session_closed {
            self.service.send_action(
                &self.plugin_id,
                self.session_id,
                handler,
                payload,
                self.panel_ctx(),
            );
        }
    }

    pub(super) fn dispatch_key(&self, event: strata_plugin_ir::PluginKeyEvent) {
        if !self.session_closed {
            self.service
                .send_key(&self.plugin_id, self.session_id, event, self.panel_ctx());
        }
    }
}

impl Drop for PluginViewer {
    fn drop(&mut self) {
        self.stop();
    }
}

impl HostedPreview for PluginViewer {
    fn wrap(&self) -> Option<bool> {
        match &self.body {
            PluginBody::Panel { preview, .. } => preview.wrap.map(|_| self.wrap),
            _ => None,
        }
    }

    fn searchable(&self) -> bool {
        matches!(&self.body, PluginBody::Panel { preview, .. } if preview.searchable)
    }

    fn find(&mut self, query: &str) {
        self.find_query = (!query.is_empty()).then(|| query.to_owned());
        if self.is_panel() && !self.session_closed {
            self.service.send_find(
                &self.plugin_id,
                self.session_id,
                query.to_owned(),
                self.panel_ctx(),
            );
        }
    }

    fn find_step(&mut self, forward: bool) {
        if self.is_panel() && !self.session_closed {
            self.service.send_find_step(
                &self.plugin_id,
                self.session_id,
                forward,
                self.panel_ctx(),
            );
        }
    }

    fn find_status(&self) -> Option<FindStatus> {
        match &self.body {
            PluginBody::Panel { find_status, .. } => *find_status,
            _ => None,
        }
    }

    fn find_end(&mut self) {
        self.find_query = None;
        if let PluginBody::Panel { find_status, .. } = &mut self.body {
            *find_status = None;
        }
        if self.is_panel() && !self.session_closed {
            self.service
                .send_find_end(&self.plugin_id, self.session_id, self.panel_ctx());
        }
    }

    fn busy(&self) -> Option<&str> {
        match &self.body {
            PluginBody::Panel { preview, .. } => preview.busy.as_deref(),
            _ => None,
        }
    }
}

fn to_find_status(status: PluginFindStatus) -> FindStatus {
    FindStatus {
        current: status.current,
        total: status.total,
    }
}

fn strip_control_suffix(key: &str) -> Option<&str> {
    for suffix in ["-input", "-trigger", "-switch", "-copy", "-picture"] {
        if let Some(stem) = key.strip_suffix(suffix) {
            return Some(stem);
        }
    }
    for marker in ["-seg-", "-opt-"] {
        if let Some((stem, idx)) = key.rsplit_once(marker)
            && !idx.is_empty()
            && idx.bytes().all(|b| b.is_ascii_digit())
        {
            return Some(stem);
        }
    }
    None
}

fn view_node_owns_key(node: &strata_plugin_ir::ViewNode, target: &str) -> bool {
    use strata_plugin_ir::ViewNode;
    let custom_key = match node {
        ViewNode::Row { props, .. }
        | ViewNode::Col { props, .. }
        | ViewNode::Stack { props, .. }
        | ViewNode::Box { props, .. }
        | ViewNode::Scroll { props, .. }
        | ViewNode::Grid { props, .. }
        | ViewNode::Spacer { props, .. }
        | ViewNode::Text { props, .. }
        | ViewNode::Icon { props, .. }
        | ViewNode::Image { props, .. }
        | ViewNode::ImageViewport { props, .. }
        | ViewNode::CodeBlock { props, .. }
        | ViewNode::Canvas { props, .. }
        | ViewNode::InfoRow { props, .. }
        | ViewNode::Badge { props, .. }
        | ViewNode::SectionHeader { props, .. }
        | ViewNode::Separator { props, .. }
        | ViewNode::Progress { props, .. }
        | ViewNode::Button { props, .. }
        | ViewNode::Toggle { props, .. }
        | ViewNode::Slider { props, .. }
        | ViewNode::Dropdown { props, .. }
        | ViewNode::Segmented { props, .. }
        | ViewNode::TextField { props, .. }
        | ViewNode::NumberField { props, .. }
        | ViewNode::MenuRow { props, .. } => props.events.key.as_deref(),
    };
    if custom_key.is_some_and(|k| k == target) {
        return true;
    }
    match node {
        ViewNode::Row { children, .. }
        | ViewNode::Col { children, .. }
        | ViewNode::Stack { children, .. }
        | ViewNode::Box { children, .. }
        | ViewNode::Scroll { children, .. }
        | ViewNode::Grid { children, .. } => children
            .iter()
            .any(|child| view_node_owns_key(child, target)),
        _ => false,
    }
}

fn upload_decoded_paths(
    state: &mut LuauViewState,
    decoded_paths: HashMap<String, DecodedPluginImage>,
    cache: Option<&ImageCache>,
) {
    for (path, img) in decoded_paths {
        let pixels = Pixels::new();
        shell::upload_rgba(cache, &pixels, img.width, img.height, img.rgba);
        state.insert_resolved_image(path, pixels, [img.width, img.height], img.has_alpha);
    }
}

pub(super) struct SimpleAccess {
    pub(super) get: fn(&App) -> &PluginSimpleState,
    pub(super) get_mut: fn(&mut App) -> &mut PluginSimpleState,
}

pub(super) struct PanelAccess {
    pub(super) get: fn(&App) -> &LuauViewState,
    pub(super) get_mut: fn(&mut App) -> &mut LuauViewState,
}

pub(super) struct PluginViewAccess {
    pub(super) simple: SimpleAccess,
    pub(super) panel: PanelAccess,
}

pub(super) fn build_view(
    viewer: &PluginViewer,
    app: &App,
    cx: &mut Cx<App>,
    access: PluginViewAccess,
) -> El {
    match &viewer.body {
        PluginBody::Simple { preview, .. } => {
            PluginSimpleView::new(preview, access.simple.get, access.simple.get_mut)
                .key(PLUGIN_SIMPLE_KEY)
                .labels(labels::plugin_simple())
                .drag_source(crate::dnd::binder(app), crate::dnd::preview_drag_source())
                .on_intent(on_simple_intent)
                .build(app, &app.look, cx)
        }
        PluginBody::Panel { preview, .. } => {
            let mut view = LuauView::new(&preview.node, access.panel.get, access.panel.get_mut)
                .key(PLUGIN_PANEL_KEY)
                .labels(labels::luau_view())
                .on_intent(on_panel_intent);
            if let Some(cache) = app.window.image_cache() {
                view = view.image_cache(std::sync::Arc::clone(cache));
            }
            view.build(app, &app.look, cx)
        }
        PluginBody::Error {
            message,
            traceback,
            can_fallback_builtin,
        } => build_error_card(
            app,
            ErrorCardSpec {
                plugin_id: &viewer.plugin_id,
                plugin_name: &viewer.plugin_name,
                message,
                traceback,
                can_fallback_builtin: *can_fallback_builtin,
            },
        ),
    }
}

fn on_simple_intent(app: &mut App, intent: PluginSimpleIntent, _tx: &mut Tx) {
    match intent {
        PluginSimpleIntent::CopyValue(value) => app.clipboard.write_text(&value),
        PluginSimpleIntent::Action { handler, payload } => {
            if let super::viewer::Viewer::Plugin(plugin) = &app.preview.viewer {
                plugin.dispatch_action(handler, payload);
            }
        }
    }
}

fn on_panel_intent(app: &mut App, intent: LuauViewIntent, _tx: &mut Tx) {
    match intent {
        LuauViewIntent::CopyText(value) => app.clipboard.write_text(&value),
        LuauViewIntent::Action { handler, payload } => {
            if let super::viewer::Viewer::Plugin(plugin) = &app.preview.viewer {
                plugin.dispatch_action(handler, payload);
            }
        }
        LuauViewIntent::KeyPressed(event) => {
            if let super::viewer::Viewer::Plugin(plugin) = &app.preview.viewer {
                plugin.dispatch_key(event);
            }
        }
    }
}

struct ErrorCardSpec<'a> {
    plugin_id: &'a str,
    plugin_name: &'a str,
    message: &'a str,
    traceback: &'a str,
    can_fallback_builtin: bool,
}

fn build_error_card(app: &App, spec: ErrorCardSpec<'_>) -> El {
    let look = &app.look;
    let kit = &look.kit;
    let c = &kit.c;

    let header = row()
        .items_center()
        .gap(look.space.sm)
        .child(
            icon(look.icon(IconName::Warning), look.icon_size.lg)
                .color(c.danger.fg)
                .a11y_hidden(),
        )
        .child(
            col()
                .gap(look.space.xxs)
                .child(
                    text(tr("Plugin error"))
                        .font(kit.ty.ui_medium)
                        .color(c.text_base),
                )
                .child(
                    text(spec.plugin_name.to_owned())
                        .font(kit.ty.small)
                        .color(c.text_muted),
                ),
        );

    let mut card = col()
        .key(PLUGIN_ERROR_KEY)
        .w_full()
        .h_full()
        .px(look.space.xl)
        .py(look.space.xl)
        .gap(look.space.md)
        .center()
        .child(
            col()
                .max_w(520.0)
                .w_full()
                .padding(look.space.lg)
                .gap(look.space.md)
                .radius(look.round(10.0))
                .fill(c.layer_01)
                .border(1.0, c.danger.border)
                .child(header)
                .child(
                    text(spec.message.to_owned())
                        .font(kit.ty.ui)
                        .color(c.text_base)
                        .selectable(true)
                        .selection_color(kit.selection())
                        .wrap(),
                )
                .children(build_traceback_block(look, spec.traceback))
                .child(build_error_actions(
                    app,
                    spec.plugin_id,
                    spec.traceback,
                    spec.can_fallback_builtin,
                )),
        );
    if app.preview.content_focus != super::ContentFocus::None {
        card = card.focusable(true).no_focus_ring();
    }
    card
}

fn build_traceback_block(look: &Look, traceback: &str) -> Option<El> {
    let trimmed = traceback.trim();
    if trimmed.is_empty() {
        return None;
    }
    let kit = &look.kit;
    let c = &kit.c;
    Some(
        el().w_full()
            .max_h(200.0)
            .padding(look.space.md)
            .radius(look.round(6.0))
            .fill(c.danger.bg)
            .border(1.0, c.border_muted)
            .child(
                text(trimmed.to_owned())
                    .font(kit.ty.mono)
                    .color(c.text_muted)
                    .align(Align::Start)
                    .selectable(true)
                    .selection_color(kit.selection())
                    .wrap_anywhere(),
            ),
    )
}

fn build_error_actions(
    app: &App,
    plugin_id: &str,
    traceback: &str,
    can_fallback_builtin: bool,
) -> El {
    let look = &app.look;
    let mut actions = row().flex_wrap().gap(look.space.sm);

    if can_fallback_builtin {
        let label = tr("Show built-in preview");
        let btn = Button::new(&label)
            .on_press(|app: &mut App| super::load::show_builtin_preview(app))
            .build(&look.kit);
        actions = actions.child(buttons::on_return(PLUGIN_FALLBACK_BTN_KEY, btn));
    }

    if !traceback.trim().is_empty() {
        let label = tr("Copy traceback");
        let copied = traceback.to_owned();
        let btn = Button::new(&label)
            .on_press(move |app: &mut App| app.clipboard.write_text(&copied))
            .build(&look.kit);
        actions = actions.child(buttons::on_return(PLUGIN_COPY_TRACEBACK_KEY, btn));
    }

    if !app.browser.is_chooser_mode() {
        let label = tr("Open Settings");
        let pid = plugin_id.to_owned();
        let btn = Button::new(&label)
            .on_press_tx(move |app: &mut App, tx: &mut Tx| {
                crate::settings_dialog::open_plugins_settings_tx(app, Some(&pid), tx);
            })
            .build(&look.kit);
        actions = actions.child(buttons::on_return(PLUGIN_SETTINGS_BTN_KEY, btn));
    }

    actions
}
