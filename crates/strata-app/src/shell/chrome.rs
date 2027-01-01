// SPDX-License-Identifier: MIT

use rune::{Cx, El, PointerButton, Tx, col, row};
use rune_kit::Spinner;
use strata_components::{
    header::{
        self, Header, HeaderLabels, Shown, WindowAction, WindowButtons, WindowChrome, header_pill,
    },
    progress_dock::Notice,
};
use strata_core::i18n::tr;
use strata_desktop::keys::{
    Keys,
    bindings::{ESCAPE, SEARCH, TAB_NEW},
};
use strata_kit::{icons::IconName, slots::pane};

use super::{
    activity_label, close_guard, follow_look_tx, live_keys, modifiers, preferences, presence,
    shown_view, siblings, sync_backdrop_from_cx, sync_reduced_motion_from_cx,
    sync_text_scale_from_cx, transparency, window_id,
};
use crate::{
    App, buttons,
    commands::{self, Holds, On, Outcome},
    location::{self, labels::with_keys},
    slots::{Frame, Slot},
};

pub(super) struct Labels {
    pub(super) window: HeaderLabels,
}

impl Labels {
    pub(super) fn translated() -> Self {
        Self {
            window: HeaderLabels {
                minimize: tr("Minimize window"),
                maximize: tr("Maximize window"),
                restore: tr("Restore window"),
                maximize_or_restore: tr("Maximize or restore window"),
                close: tr("Close window"),
            },
        }
    }
}

fn on_window_action(app: &mut App, action: WindowAction, tx: &mut Tx) {
    match action {
        WindowAction::Minimize => tx.minimize(),
        WindowAction::ToggleMaximize => tx.toggle_maximized(),
        WindowAction::Close => return close_window(app, tx),
    }
    tracing::debug!(?action, "window button");
}

pub(crate) fn close_window(app: &mut App, tx: &mut Tx) {
    if app.is_preview_window() {
        crate::preview::window::close_self(app, true, tx);
        return;
    }
    let last = crate::host::windowed::is_last_window(window_id(app));
    if let Some(refusal) = close_guard::refusal(app, last) {
        close_guard::tell(app, refusal);
        return;
    }
    #[cfg(test)]
    {
        app.window.close_requested = true;
    }
    tx.close_window();
    tracing::debug!("window closed");
}

pub(super) fn close_window_for_restart(app: &mut App, tx: &mut Tx) {
    #[cfg(test)]
    {
        app.window.close_requested = true;
    }
    #[cfg(not(test))]
    let _ = app;
    tx.close_window();
}

fn try_begin_restart(app: &mut App) -> bool {
    if let Some(refusal) = close_guard::application_refusal(app) {
        close_guard::tell(app, refusal);
        tracing::debug!(
            ?refusal,
            window = window_id(app),
            "application restart was refused"
        );
        return false;
    }
    siblings::begin_restart()
}

fn complete_restart(app: &mut App, tx: &mut Tx) -> bool {
    if let Some(refusal) = close_guard::application_refusal(app) {
        siblings::cancel_restart();
        close_guard::tell(app, refusal);
        tracing::debug!(
            ?refusal,
            window = window_id(app),
            "application restart was refused after waiter started"
        );
        return false;
    }
    siblings::close_other_windows(window_id(app));
    #[cfg(test)]
    {
        app.window.close_requested = true;
    }
    tx.quit();
    tracing::debug!(window = window_id(app), "application restart started");
    true
}

/// Checks close guards across every open window before arming the relaunch waiter and
/// closing all windows cleanly. Returns `true` when the restart started.
#[cfg(test)]
pub(crate) fn restart_application(
    app: &mut App,
    tx: &mut Tx,
    spawn_relaunch: impl FnOnce() -> bool,
) -> bool {
    if !try_begin_restart(app) {
        return false;
    }
    if !spawn_relaunch() {
        siblings::cancel_restart();
        return false;
    }
    complete_restart(app, tx)
}

struct WaiterGuard {
    child: Option<std::process::Child>,
}

impl WaiterGuard {
    fn disarm(&mut self) {
        self.child = None;
    }
}

impl Drop for WaiterGuard {
    fn drop(&mut self) {
        if let Some(mut waiter) = self.child.take() {
            siblings::cancel_restart();
            gio::spawn_blocking(move || {
                let _ = waiter.kill();
                let _ = waiter.wait();
            });
        }
    }
}

/// Checks close guards across every open window, spawns the relaunch waiter off the UI
/// thread, re-verifies close guards, and closes all windows cleanly. Kills and reaps the
/// waiter if a close guard activates before shutdown or the requesting window closes first.
pub(crate) fn restart_application_async(
    app: &mut App,
    start_waiter: impl FnOnce() -> Option<std::process::Child> + Send + 'static,
) -> bool {
    if !try_begin_restart(app) {
        return false;
    }
    let weak_later = siblings::window_later(app).downgrade();
    glib::MainContext::default().spawn_local(async move {
        let started = gio::spawn_blocking(start_waiter).await;
        let Ok(Some(waiter)) = started else {
            siblings::cancel_restart();
            return;
        };
        let mut guard = WaiterGuard {
            child: Some(waiter),
        };
        let Some(later) = weak_later.upgrade() else {
            return;
        };
        later.then(move |app: &mut App, tx: &mut Tx| {
            if complete_restart(app, tx) {
                guard.disarm();
                false
            } else {
                drop(guard);
                true
            }
        });
        crate::host::queues::wake_pending();
    });
    true
}

struct Button {
    key: &'static str,
    icon: fn(&App) -> IconName,
    face: fn(&App) -> Face,
    pressed_when_checked: bool,
    command: &'static str,
}

pub(crate) struct Face {
    pub(crate) name: String,
    /// The tooltip, which is also the description, where it is not the name.
    pub(crate) tooltip: Option<String>,
    /// Whether a toggle button is on; None for a plain button.
    pub(crate) checked: Option<bool>,
}

impl Face {
    fn named(name: String) -> Self {
        Self {
            name,
            tooltip: None,
            checked: None,
        }
    }
}

/// Before the location bar.
const LEADING: Button = Button {
    key: "sidebar-toggle",
    icon: |_| IconName::Sidebar,
    face: crate::sidebar::toggle_face,
    pressed_when_checked: false,
    command: "toggle-sidebar",
};

/// The key of the header's New tab, which the strip holds while it shows.
const NEW_TAB: &str = "new-tab";

/// After the location bar, in the header's order.
const TRAILING: [Button; 4] = [
    Button {
        key: NEW_TAB,
        icon: |_| IconName::Plus,
        face: |_| Face {
            tooltip: Some(with_keys(
                "New tab (%{keys})",
                Some("New tab"),
                Keys::One(TAB_NEW.shown()),
            )),
            ..Face::named(tr("New tab"))
        },
        pressed_when_checked: false,
        command: "tab-new",
    },
    Button {
        key: "search",
        icon: |_| IconName::Search,
        face: |_| {
            Face::named(with_keys(
                "Search (%{keys})",
                Some("Search"),
                Keys::One(SEARCH.shown()),
            ))
        },
        pressed_when_checked: false,
        command: "search",
    },
    Button {
        key: "appearance",
        icon: crate::appearance::button_icon,
        face: crate::appearance::face,
        pressed_when_checked: true,
        command: "appearance",
    },
    Button {
        key: "settings",
        icon: |_| IconName::Settings,
        face: |_| Face::named(tr("Settings")),
        pressed_when_checked: false,
        command: "settings",
    },
];

/// The window buttons enabled by the user's preferences (or the desktop session's default).
fn configured_window_buttons(app: &App) -> WindowButtons {
    let prefs = preferences(app);
    WindowButtons {
        minimize: prefs.window_show_minimize,
        maximize: prefs.window_show_maximize,
        close: prefs.window_show_close,
    }
}

fn strip_shows(app: &App) -> bool {
    let strip = app.window.here.parts.strip();
    strip.is_some_and(|strip| (strip.shows)(app))
}

fn strip_controls(app: &App, chrome: &WindowChrome) -> Option<El> {
    if !strip_shows(app) {
        return None;
    }
    header::WindowControls {
        buttons: configured_window_buttons(app),
        chrome,
        labels: &app.window.labels.window,
    }
    .build("window", &app.look, on_window_action)
}

pub(crate) fn header_last(app: &App) -> String {
    if app.browser.is_chooser_mode() {
        return "header-chooser-close".to_owned();
    }
    if strip_shows(app) {
        return format!("header-{}", TRAILING[TRAILING.len() - 1].key);
    }
    let shown = Shown::new(configured_window_buttons(app), &app.chrome());
    let buttons = [
        (shown.close, "close"),
        (shown.maximize, "maximize"),
        (shown.minimize, "minimize"),
    ];
    let button = buttons
        .into_iter()
        .find_map(|(shown, key)| shown.then_some(key));
    let last = button.unwrap_or(TRAILING[TRAILING.len() - 1].key);
    format!("header-{last}")
}

/// The commands the header's buttons run, in the header's order.
#[cfg(test)]
pub(crate) fn header_commands() -> impl Iterator<Item = &'static str> {
    let buttons = std::iter::once(&LEADING).chain(&TRAILING);
    buttons.map(|button| button.command)
}

fn build_header_action(app: &App, button: &Button) -> El {
    let look = &app.look;
    let command = button.command;
    let icon = (button.icon)(app);
    let face = (button.face)(app);
    let action = match &face.tooltip {
        Some(tooltip) => header::action(look, icon, tooltip).label(face.name),
        None => header::action(look, icon, &face.name),
    };
    let action = action
        .on_press(move |app: &mut App, tx: &mut Tx| {
            commands::run(app, command, On::Focus, tx);
        })
        .build(&look.accent_icon_kit());
    let action = match face.checked {
        Some(true) if button.pressed_when_checked => action.checked(true).fill(look.kit.c.pressed),
        Some(on) => action.checked(on),
        None => action,
    };
    buttons::on_return(format!("header-{}", button.key), action)
}

pub(crate) const ACTIVITY_KEY: &str = "header-activity";

fn build_activity_indicator(app: &App) -> Option<El> {
    let label = activity_label(app)?;
    let look = &app.look;
    Some(
        Spinner::new()
            .size(look.icon_size.md)
            .color(look.kit.c.icon_accent)
            .build(&look.kit)
            .key(ACTIVITY_KEY)
            .mx(look.space.xs)
            .label(label.to_owned())
            .description(label.to_owned())
            .help(label.to_owned()),
    )
}

fn chooser_bar(app: &App, location: Option<El>) -> El {
    let look = &app.look;
    let mut header = Header::new("header", look);
    if !app.chooser.is_confined() {
        header = header.leading(build_header_action(app, &LEADING));
    }
    if let Some(location) = location {
        header = header.center(location);
    }
    if let Some(activity) = build_activity_indicator(app) {
        header = header.action(activity);
    }
    let appearance = TRAILING
        .iter()
        .find(|button| button.key == "appearance")
        .expect("appearance action");
    let cancel_label = with_keys(
        "Cancel file selection (%{keys})",
        Some("Cancel file selection"),
        Keys::One(ESCAPE.shown()),
    );
    let close = buttons::on_return(
        "header-chooser-close".to_owned(),
        header::action(look, IconName::Close, &cancel_label)
            .on_press(|app: &mut App, tx: &mut Tx| {
                crate::chooser::cancel(app, tx);
            })
            .build(&look.accent_icon_kit()),
    );
    header
        .action(build_header_action(app, appearance))
        .action(close)
        .build()
}

const HEADER_COPY_NOTICE_SECS: f64 = 3.0;

fn build_header_pills(app: &App) -> Vec<El> {
    let Some(loc) = app
        .browser
        .active_depth()
        .and_then(|depth| app.browser.location_at(depth))
    else {
        return Vec::new();
    };
    let Some(ann) = app.plugins.annotation_for(&loc) else {
        return Vec::new();
    };
    let look = &app.look;
    ann.header_badges
        .iter()
        .enumerate()
        .map(|(idx, composed)| {
            let suffix = composed
                .badge
                .id
                .as_deref()
                .filter(|id| !id.is_empty())
                .map_or_else(|| idx.to_string(), str::to_owned);
            let key = format!("header-plugin-pill-{}-{suffix}", composed.plugin_id);
            let style =
                crate::plugins::annotations::ui::header_pill_style_for(look, &composed.badge);
            let icon = crate::plugins::annotations::ui::resolve_header_icon(look, &composed.badge);
            let pill = header_pill(look, key, &composed.badge.text)
                .icon(icon)
                .style(style);
            if let Some(copy_text) = composed.badge.copy_text.clone() {
                pill.build_interactive(move |app: &mut App, tx: &mut Tx| {
                    app.clipboard.write_text(&copy_text);
                    let message = rust_i18n::t!("Copied “%{text}”", text = &copy_text).into_owned();
                    let notice = Notice::new(message)
                        .status()
                        .shown_for(HEADER_COPY_NOTICE_SECS);
                    crate::transfer::show_notice(app, notice, tx);
                })
            } else {
                pill.build()
            }
        })
        .collect()
}

/// The header, with the location slot's element in its middle.
fn bar(app: &App, chrome: &WindowChrome, location: Option<El>) -> El {
    if app.browser.is_chooser_mode() {
        return chooser_bar(app, location);
    }
    let look = &app.look;
    let labels = &app.window.labels;
    let header = Header::new("header", look).leading(build_header_action(app, &LEADING));
    let pills = build_header_pills(app);
    let header = match (location, pills.is_empty()) {
        (Some(location), true) => header.center(location),
        (Some(location), false) => header.center(
            row()
                .grow(1.0)
                .min_w(0.0)
                .gap(look.space.xs)
                .items_center()
                .child(location)
                .children(pills),
        ),
        (None, false) => header.center(
            row()
                .grow(1.0)
                .min_w(0.0)
                .gap(look.space.xs)
                .items_center()
                .children(pills),
        ),
        (None, true) => header,
    };
    let header = match crate::shelf::counter(app) {
        Some(counter) => header.action(counter),
        None => header,
    };
    let header = match build_activity_indicator(app) {
        Some(activity) => header.action(activity),
        None => header,
    };
    // While the strip shows it holds New tab; otherwise the strip may build it as a drop target.
    let strip_new_tab = app
        .window
        .here
        .parts
        .strip()
        .and_then(|strip| strip.new_tab);
    let in_strip = strip_shows(app).then_some(NEW_TAB);
    let tenxer = preferences(app).tenxer_mode;
    let trailing = TRAILING
        .iter()
        .filter(|button| Some(button.key) != in_strip)
        .filter(|button| !(tenxer && button.key == "search"));
    let header = trailing.fold(header, |header, button| {
        let built = (button.key == NEW_TAB)
            .then(|| strip_new_tab.map(|new_tab| new_tab(app, "header-new-tab")))
            .flatten()
            .unwrap_or_else(|| build_header_action(app, button));
        header.action(built)
    });
    if in_strip.is_some() {
        return header.build();
    }
    header
        .window_buttons(
            configured_window_buttons(app),
            chrome,
            &labels.window,
            on_window_action,
        )
        .build()
}

/// What the registered parts built for one run of the view, slot by slot.
struct Placed {
    tabs: Option<El>,
    location: Option<El>,
    sidebar: Option<El>,
    /// The shown view, inside the drawer's split when there is a drawer.
    files: Option<El>,
    footer: Vec<El>,
    /// What the overlays and the dialogs leave in the tree, their surfaces being in the layer.
    anchors: Vec<El>,
}

/// What the parts of `slot` build, in the order they are registered.
fn built(app: &App, slot: Slot, frame: &mut Frame<'_, App>) -> Vec<El> {
    let builds = app.window.here.parts.of(slot);
    let builds = builds.filter_map(|part| part.place.build());
    builds.filter_map(|build| build(app, frame)).collect()
}

impl Placed {
    fn build(app: &App, chrome: &WindowChrome, frame: &mut Frame<'_, App>) -> Self {
        let mut chrome_layer = Vec::new();
        let mut chrome_frame = Frame {
            cx: &mut *frame.cx,
            layer: &mut chrome_layer,
        };
        let strip = app.window.here.parts.strip();
        let tabs = strip
            .and_then(|strip| (strip.build)(app, strip_controls(app, chrome), &mut chrome_frame));
        let location = built(app, Slot::Location, &mut chrome_frame).pop();
        let sidebar = built(app, Slot::Sidebar, &mut chrome_frame).pop();
        let view_switched = view_switched(app);
        let files = shown_files(app, view_switched, &mut chrome_frame);
        let footer = built(app, Slot::Footer, &mut chrome_frame);
        // Ambient non-modal overlays paint below popovers, menus, and dialogs so
        // visual stacking matches Rune's modal hit-test stack.
        let mut anchors = built(app, Slot::Ambient, frame);
        frame.layer.extend(chrome_layer);
        anchors.extend(built(app, Slot::Overlays, frame));
        let shield_at = frame.layer.len();
        let animate_dialogs = app.look.animations && !frame.cx.is_reduced_motion();
        let (dialogs, closing_shield) = app
            .window
            .dialog_shield
            .scope::<App, _>(animate_dialogs, || built(app, Slot::Dialogs, frame));
        anchors.extend(dialogs);
        if let Some(closing_shield) = closing_shield {
            let at = app
                .window
                .dialog_shield
                .insert_index(shield_at, frame.layer.len());
            frame
                .layer
                .insert(at, strata_platform::dnd::pass_through(closing_shield));
        }
        if let Some(field_menu) = crate::menus::build_field_menu(app, frame) {
            anchors.push(field_menu);
        }
        Self {
            tabs,
            location,
            sidebar,
            files,
            footer,
            anchors,
        }
    }
}

/// The shown view, inside the drawer's split when there is a drawer. On the commit that mounts
/// it (`switched`), nothing in it fades in or eases into place.
fn shown_files(app: &App, switched: bool, frame: &mut Frame<'_, App>) -> Option<El> {
    let mut view = built(app, Slot::View, frame)
        .pop()?
        .transition(rune::Transition::none())
        .on_focus_within_change(|app: &mut App, within, tx: &mut Tx| {
            if !within && app.tenxer.bookmark_pending {
                crate::tenxer::cancel_chord(app);
            } else {
                tx.live_only();
            }
        });
    if switched {
        view = view.instant_entrances();
    }
    let files = match app.window.here.parts.drawer() {
        Some(wrap) => wrap(app, view, frame),
        None => view,
    };
    if switched {
        // Columns' reserved preview slot must not ease shut and slide the new view open.
        return Some(files.instant_changes());
    }
    Some(files)
}

/// Whether the active `Slot::View` kind is mounting on this commit.
///
/// Tracks `mounted_at_commit` against `rune::commit_generation()` so multi-pass virtual-list
/// measurements within the same commit keep `.instant_entrances()` attached, while subsequent
/// commits in the same view animate normally.
fn view_switched(app: &App) -> bool {
    let Some(current) = app.window.shown.kind() else {
        app.window.rendered_view.set(None);
        return false;
    };
    let commit = rune::commit_generation();
    let mounted_at = match app.window.rendered_view.get() {
        Some((prev, mounted_at)) if prev == current => mounted_at,
        _ => {
            app.window.rendered_view.set(Some((current, commit)));
            commit
        }
    };
    mounted_at == commit
}

const BODY_FILES: &str = "body-files";

/// The key of the files viewport above the footer and outside the sidebar and preview drawer.
pub(crate) fn files_boundary(app: &App) -> &'static str {
    if app.window.here.parts.drawer().is_some() {
        strata_components::preview_drawer::FILES_KEY
    } else {
        BODY_FILES
    }
}

/// Under the header: the sidebar, then the files, then the shelf's drawer while it is open.
fn body(app: &App, sidebar: Option<El>, files: Option<El>) -> El {
    let body = col()
        .key("body")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .on_pointer_move_local(|app: &mut App, pointer, tx: &mut Tx| {
            if let Some(pointer_at) = shown_view(app).and_then(|view| view.pointer_at) {
                pointer_at(app, (pointer.window_x, pointer.window_y));
            }
            tx.live_only();
        });
    let files_col = col().key(BODY_FILES).grow(1.0).min_w(0.0).min_h(0.0);
    let files = pane::paint(&app.look, files_col, files.is_none())
        .children(files)
        .children(
            crate::application::argument_overlay(app)
                .or_else(|| crate::open_failed::connecting_overlay(app)),
        )
        .children(crate::sidebar::unlock_argument::overlay(app));
    let mut beside = row().key("body-beside").w_full().grow(1.0).min_h(0.0);
    if let Some(backdrop) = pane::backdrop(&app.look) {
        beside = beside.fill(backdrop);
    }
    let beside = beside
        .children(sidebar)
        .child(pane::place(&app.look, files))
        .children(crate::shelf::panel(app));
    body.child(beside)
}

/// Whether the active tab is mounting on this commit.
///
/// Tracks `mounted_at_commit` against `rune::commit_generation()` so multi-pass virtual-list
/// measurements within the same commit keep `.instant_entrances()` attached, while subsequent
/// commits in the same tab animate normally.
fn tab_switched(app: &App) -> bool {
    let current = app.window.here.key;
    let commit = rune::commit_generation();
    let mounted_at = match app.window.rendered_tab.get() {
        Some((prev, mounted_at)) if prev == current => mounted_at,
        _ => {
            app.window.rendered_tab.set(Some((current, commit)));
            commit
        }
    };
    mounted_at == commit
}

pub(crate) fn view(app: &App, cx: &mut Cx<App>) -> El {
    // A label drawn in this run reads the map and type-to-search as they are now.
    live_keys(app);
    let look = &app.look;
    let mut layer = Vec::new();
    let frame = &mut Frame {
        cx,
        layer: &mut layer,
    };
    let reduced = !look.animations || frame.cx.system_reduced_motion();
    frame.cx.reduced_motion(reduced);
    frame.cx.press_on_return();
    frame.cx.help_look(look.help_look_in(app.window.size.0));
    let chrome = WindowChrome::from_cx(frame.cx, app.window.active);
    app.window.chrome.set(chrome);
    sync_backdrop_from_cx(app, frame.cx);
    sync_text_scale_from_cx(app, frame.cx);
    sync_reduced_motion_from_cx(app, frame.cx);
    if app.is_preview_window() {
        return preview_window_view(app, &chrome, frame);
    }
    let placed =
        strata_components::key_preview::with_modal_key_preview(commands::key_preview, || {
            Placed::build(app, &chrome, frame)
        });
    let bar = bar(app, &chrome, placed.location);
    let mut tab = col()
        .key(format!("tab-{}", app.window.here.key.0))
        .transition(rune::Transition::none())
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .child(bar)
        .child(body(app, placed.sidebar, placed.files))
        .children(placed.footer)
        .children(placed.anchors);
    if tab_switched(app) {
        tab = tab.instant_entrances();
    }
    let content = col()
        .w_full()
        .h_full()
        .children(placed.tabs)
        .children(crate::dnd::keep_alive(app))
        .child(tab);
    let window = header::resize_bands(
        header::frame("window-frame", content, look, &chrome),
        true,
        &chrome,
    );
    rune_kit::root(window, layer)
        .on_key_preview(on_key_preview)
        .on_key(commands::from_element)
        .on_layout(record_window_size)
        // The window's zoom wheel, bubbling up from any scroll view (`appearance::wheel`).
        .on_wheel(crate::appearance::wheel::heard)
        .on_button(mouse_history)
        .on_window_focus(|app: &mut App, focused, tx: &mut Tx| {
            let focus_changed = app.window.active != focused;
            app.window.active = focused;
            app.window.settings.set_window_active(focused);
            if focused {
                live_keys(app);
            } else {
                app.columns.clear_location_hold();
                super::tabs::release_any_pressed_location_hold(app, tx);
            }
            presence::follow(app);
            if focus_changed && transparency(app).varies_with_focus() {
                follow_look_tx(app, tx);
            }
            if !focused && app.window.held != rune::Mods::default() {
                modifiers(app, rune::Mods::default(), tx);
            }
            location::window_focused(app, focused, tx);
        })
}

fn preview_window_view(app: &App, chrome: &WindowChrome, frame: &mut Frame<'_, App>) -> El {
    let look = &app.look;
    let content =
        strata_components::key_preview::with_modal_key_preview(commands::key_preview, || {
            let preview = crate::preview::window::view(app, chrome, frame);
            let mut anchors = built(app, Slot::Overlays, frame);
            let shield_at = frame.layer.len();
            let animate_dialogs = look.animations && !frame.cx.is_reduced_motion();
            let (dialogs, closing_shield) = app
                .window
                .dialog_shield
                .scope::<App, _>(animate_dialogs, || built(app, Slot::Dialogs, frame));
            anchors.extend(dialogs);
            if let Some(closing_shield) = closing_shield {
                let at = app
                    .window
                    .dialog_shield
                    .insert_index(shield_at, frame.layer.len());
                frame
                    .layer
                    .insert(at, strata_platform::dnd::pass_through(closing_shield));
            }
            if let Some(field_menu) = crate::menus::build_field_menu(app, frame) {
                anchors.push(field_menu);
            }
            col().w_full().h_full().child(preview).children(anchors)
        });
    let window = header::resize_bands(
        header::frame("window-frame", content, look, chrome),
        true,
        chrome,
    );
    let layer = std::mem::take(frame.layer);
    rune_kit::root(window, layer)
        .on_key_preview(on_key_preview)
        .on_key(commands::from_element)
        .on_layout(record_window_size)
        .on_window_focus(|app: &mut App, focused, tx: &mut Tx| {
            let focus_changed = app.window.active != focused;
            app.window.active = focused;
            app.window.settings.set_window_active(focused);
            if focused {
                live_keys(app);
                crate::preview::window::focus_content_if_unfocused(app, tx);
            }
            if focus_changed && transparency(app).varies_with_focus() {
                follow_look_tx(app, tx);
            }
            if !focused && app.window.held != rune::Mods::default() {
                modifiers(app, rune::Mods::default(), tx);
            }
        })
}

fn on_key_preview(app: &mut App, event: &rune::KeyEvent, tx: &mut Tx) -> bool {
    if event.key == rune::Key::Escape {
        app.columns.clear_location_hold();
        super::tabs::release_any_pressed_location_hold(app, tx);
    }
    commands::key_preview(app, event, tx)
}

fn mouse_history_blocked(app: &App) -> bool {
    super::parts(app).active().any(|part| {
        matches!(
            (part.keyboard)(app),
            Some(
                Holds::Location
                    | Holds::Edit
                    | Holds::Prompt
                    | Holds::Menu
                    | Holds::Modal { .. }
                    | Holds::Popover
            )
        )
    })
}

fn mouse_history(app: &mut App, button: PointerButton, tx: &mut Tx) -> bool {
    let command = match button {
        PointerButton::Back if app.browser.can_go_back() => "history-back",
        PointerButton::Forward if app.browser.can_go_forward() => "history-forward",
        _ => return false,
    };
    if mouse_history_blocked(app) {
        return false;
    }
    commands::run(app, command, On::Focus, tx) == Outcome::Ran
}

fn record_window_size(app: &mut App, [_, _, width, height]: [f32; 4]) {
    if app.window.size == (0.0, 0.0) {
        app.window.opened_size = (width, height);
    }
    app.window.size = (width, height);
}

#[cfg(test)]
mod tests;
