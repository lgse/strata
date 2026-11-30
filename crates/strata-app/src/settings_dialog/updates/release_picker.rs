// SPDX-License-Identifier: MIT

//! "Install a specific release" picker row and lazily loaded release menu.

use std::sync::mpsc::{Receiver, TryRecvError};

use rune::{Cursor, El, KeyEvent, ScrollSpec, Tx, col, el, icon, row, text};
use rune_kit::{Button, ButtonVariant, Placement, popover};
use strata_components::scroll::Bar;
use strata_core::i18n::tr;
use strata_desktop::{
    build_info::installed_version,
    keys::bindings::ESCAPE_ANY,
    services::{Channel, ReleaseChoice, ReleaseMetadata, UpdateMethod},
};
use strata_kit::{icons::IconName, look::Look};

use super::{POLL_INTERVAL, dialog, release_notes::release_date};
use crate::{
    App, buttons,
    commands::{self, Situation},
    settings_dialog::controls::{
        PageCtx, RowSpec, SCROLLBAR_EDGE_INSET, SCROLLBAR_END_INSET, bounded_scroll_with_bar,
        choice_colors, next_choice_stop, option_row, settings_bar, settings_bar_look,
    },
    shell,
};

#[cfg(test)]
mod tests;

pub(super) const ROW_ID: &str = "release";
pub(super) const TITLE: &str = "Install a specific release";
const DESCRIPTION: &str = "Roll back or switch to another release your channel offers.";

pub(super) const WRAPPER_KEY: &str = "settings-choice-release-picker";
pub(super) const TOGGLE_KEY: &str = "settings-choice-release-picker-toggle";
pub(super) const POPOVER_KEY: &str = "settings-choice-release-picker-menu";
pub(super) const SCROLL_KEY: &str = "settings-choice-release-picker-scroll";
pub(super) const SCROLLBAR_KEY: &str = "settings-choice-release-picker-scrollbar";
pub(super) const STATUS_KEY: &str = "settings-choice-release-picker-status";
pub(super) const RETRY_KEY: &str = "settings-choice-release-picker-retry";

const MIN_POPOVER_WIDTH: f32 = 240.0;
const LIST_MAX_HEIGHT: f32 = 320.0;

type ReleaseList = Result<Vec<ReleaseChoice>, String>;

#[cfg(test)]
pub(super) type ReleaseListHook = std::rc::Rc<dyn Fn(Channel) -> Receiver<ReleaseList>>;
#[cfg(test)]
pub(super) type ReleaseCommitHook =
    std::rc::Rc<dyn Fn(ReleaseMetadata) -> Receiver<ReleaseMetadata>>;

enum ListState {
    Idle,
    Loading {
        channel: Channel,
        receiver: Receiver<ReleaseList>,
        generation: u64,
    },
    Loaded {
        channel: Channel,
        choices: Vec<ReleaseChoice>,
    },
    Failed(String),
}

struct PendingResolve {
    choice: ReleaseChoice,
    receiver: Receiver<ReleaseMetadata>,
    generation: u64,
}

pub(super) struct ReleasePickerState {
    open: bool,
    list: ListState,
    list_generation: u64,
    resolving: Option<PendingResolve>,
    resolve_generation: u64,
    bar: Bar,
    #[cfg(test)]
    pub(super) list_hook: Option<ReleaseListHook>,
    #[cfg(test)]
    pub(super) commit_hook: Option<ReleaseCommitHook>,
}

impl ReleasePickerState {
    pub(super) fn new() -> Self {
        Self {
            open: false,
            list: ListState::Idle,
            list_generation: 0,
            resolving: None,
            resolve_generation: 0,
            bar: settings_bar(),
            #[cfg(test)]
            list_hook: None,
            #[cfg(test)]
            commit_hook: None,
        }
    }

    pub(super) fn is_open(&self) -> bool {
        self.open
    }

    pub(super) fn is_resolving(&self) -> bool {
        self.resolving.is_some()
    }

    pub(super) fn is_polling(&self) -> bool {
        matches!(self.list, ListState::Loading { .. }) || self.resolving.is_some()
    }

    pub(super) fn release_bar(&self) {
        self.bar.release();
    }

    pub(super) fn close(&mut self) {
        self.open = false;
        self.bar.release();
    }

    pub(super) fn closed(&mut self) {
        self.close();
        if matches!(self.list, ListState::Loading { .. } | ListState::Failed(_)) {
            self.list_generation = self.list_generation.saturating_add(1);
            self.list = ListState::Idle;
        }
        if self.resolving.take().is_some() {
            self.resolve_generation = self.resolve_generation.saturating_add(1);
        }
    }

    fn start_load(&mut self, channel: Channel) {
        self.list_generation = self.list_generation.saturating_add(1);
        let generation = self.list_generation;
        let receiver = spawn_release_list(self, channel);
        self.list = ListState::Loading {
            channel,
            receiver,
            generation,
        };
    }

    fn ensure_loaded(&mut self, channel: Channel) -> bool {
        match &self.list {
            ListState::Loaded {
                channel: listed, ..
            } if *listed == channel => false,
            ListState::Loading {
                channel: loading, ..
            } if *loading == channel => true,
            _ => {
                self.start_load(channel);
                true
            }
        }
    }
}

pub(super) fn option_key(idx: usize) -> String {
    format!("settings-choice-release-picker-opt-{idx}")
}

fn spawn_release_list(state: &ReleasePickerState, channel: Channel) -> Receiver<ReleaseList> {
    #[cfg(test)]
    if let Some(hook) = &state.list_hook {
        return hook(channel);
    }
    #[cfg(test)]
    {
        let _ = (state, channel);
        let (tx, rx) = std::sync::mpsc::channel();
        let _ = tx.send(Ok(Vec::new()));
        rx
    }
    #[cfg(not(test))]
    {
        let _ = state;
        strata_desktop::services::fetch_releases(channel)
    }
}

fn spawn_resolve_commit(
    state: &ReleasePickerState,
    release: ReleaseMetadata,
) -> Receiver<ReleaseMetadata> {
    #[cfg(test)]
    if let Some(hook) = &state.commit_hook {
        return hook(release);
    }
    #[cfg(test)]
    {
        let _ = state;
        let (tx, rx) = std::sync::mpsc::channel();
        let _ = tx.send(release);
        rx
    }
    #[cfg(not(test))]
    {
        let _ = state;
        strata_desktop::services::resolve_release_commit(release)
    }
}

fn initial_focus_target(picker: &ReleasePickerState) -> String {
    match &picker.list {
        ListState::Loaded { choices, .. } if !choices.is_empty() => option_key(0),
        ListState::Failed(_) => RETRY_KEY.to_owned(),
        _ => POPOVER_KEY.to_owned(),
    }
}

pub(in crate::settings_dialog) fn close_open_popover(
    app: &mut App,
    return_focus_ring: bool,
    tx: &mut Tx,
) -> bool {
    if !app.settings_dialog.updates.release_picker.open {
        return false;
    }
    app.settings_dialog.updates.release_picker.close();
    tx.focus(TOGGLE_KEY, return_focus_ring);
    true
}

fn open_popover(app: &mut App, tx: &mut Tx) {
    if app.settings_dialog.updates.release_picker.is_resolving() {
        return;
    }
    app.settings_dialog.open_choice = None;
    app.settings_dialog.search_popover_open = false;
    app.settings_dialog.font_picker.close();
    app.settings_dialog.choice_bar.release();
    let channel = shell::live_update_preferences(app).1;
    let picker = &mut app.settings_dialog.updates.release_picker;
    picker.bar.release();
    picker.open = true;
    if picker.ensure_loaded(channel) {
        tx.wake_after(POLL_INTERVAL);
    }
    let target = initial_focus_target(picker);
    tx.focus_when_shown(target, tx.focus_visible() || tx.by_keys());
}

fn toggle_popover(app: &mut App, tx: &mut Tx) {
    if app.settings_dialog.updates.release_picker.open {
        close_open_popover(app, tx.focus_visible() || tx.by_keys(), tx);
    } else {
        open_popover(app, tx);
    }
}

fn retry_load(app: &mut App, tx: &mut Tx) {
    let channel = shell::live_update_preferences(app).1;
    let picker = &mut app.settings_dialog.updates.release_picker;
    picker.bar.release();
    picker.start_load(channel);
    tx.wake_after(POLL_INTERVAL);
    tx.focus_when_shown(POPOVER_KEY, tx.focus_visible() || tx.by_keys());
}

pub(super) fn on_channel_changed(app: &mut App, channel: Channel, tx: Option<&mut Tx>) {
    let picker = &mut app.settings_dialog.updates.release_picker;
    picker.list_generation = picker.list_generation.saturating_add(1);
    picker.list = ListState::Idle;
    if picker.resolving.take().is_some() {
        picker.resolve_generation = picker.resolve_generation.saturating_add(1);
    }
    if picker.open {
        picker.bar.release();
        picker.start_load(channel);
        if let Some(tx) = tx {
            tx.wake_after(POLL_INTERVAL);
        }
    }
}

fn pick_release(app: &mut App, choice: ReleaseChoice, is_installed: bool, tx: &mut Tx) {
    app.settings_dialog.updates.release_picker.close();
    if is_installed {
        tx.focus(TOGGLE_KEY, true);
        return;
    }
    let picker = &mut app.settings_dialog.updates.release_picker;
    picker.resolve_generation = picker.resolve_generation.saturating_add(1);
    let generation = picker.resolve_generation;
    let receiver = spawn_resolve_commit(picker, choice.release.clone());
    picker.resolving = Some(PendingResolve {
        choice,
        receiver,
        generation,
    });
    tx.wake_after(POLL_INTERVAL);
}

pub(super) fn poll(app: &mut App, tx: &mut Tx) -> bool {
    let mut changed = poll_list(app, tx);
    changed |= poll_resolve(app, tx);
    changed
}

fn poll_list(app: &mut App, tx: &mut Tx) -> bool {
    let picker = &mut app.settings_dialog.updates.release_picker;
    let ListState::Loading {
        channel,
        receiver,
        generation,
    } = &picker.list
    else {
        return false;
    };
    let (channel, generation) = (*channel, *generation);
    if generation != picker.list_generation {
        picker.list = ListState::Idle;
        return true;
    }
    let outcome = match receiver.try_recv() {
        Ok(result) => result.map_err(|message| {
            rust_i18n::t!("Couldn't load releases: %{message}", message = message).into_owned()
        }),
        Err(TryRecvError::Empty) => return false,
        Err(TryRecvError::Disconnected) => Err(tr("Couldn't load releases")),
    };
    match outcome {
        Ok(choices) => {
            let focus_first = picker.open && !choices.is_empty();
            picker.list = ListState::Loaded { channel, choices };
            if focus_first {
                tx.focus_when_shown(option_key(0), tx.focus_visible() || tx.by_keys());
            }
        }
        Err(message) => {
            picker.list = ListState::Failed(message);
            if picker.open {
                tx.focus_when_shown(RETRY_KEY, tx.focus_visible() || tx.by_keys());
            }
        }
    }
    true
}

fn poll_resolve(app: &mut App, tx: &mut Tx) -> bool {
    let picker = &mut app.settings_dialog.updates.release_picker;
    let Some(pending) = &picker.resolving else {
        return false;
    };
    if pending.generation != picker.resolve_generation {
        picker.resolving = None;
        return true;
    }
    let resolved = match pending.receiver.try_recv() {
        Ok(release) => release,
        Err(TryRecvError::Empty) => return false,
        Err(TryRecvError::Disconnected) => pending.choice.release.clone(),
    };
    let Some(pending) = picker.resolving.take() else {
        return true;
    };
    dialog::open_release_tx(
        app,
        dialog::ReleaseOfferSpec {
            release: resolved,
            install: pending.choice.install,
            method: UpdateMethod::InPlace,
            offer: dialog::UpdateOffer::Chosen,
            opener: Some(TOGGLE_KEY.to_owned()),
        },
        tx,
    );
    true
}

pub(super) fn build_row(ctx: PageCtx<'_>, menu_layer: &mut Vec<El>) -> Option<El> {
    if !ctx.search.shows_row(ctx.app, ROW_ID) {
        return None;
    }
    let control = build_control(ctx, menu_layer);
    option_row(ctx, RowSpec::new(ROW_ID, TITLE, DESCRIPTION), control)
}

fn build_control(ctx: PageCtx<'_>, menu_layer: &mut Vec<El>) -> El {
    let app = ctx.app;
    let compact = ctx.layout.compact_content;
    let picker = &app.settings_dialog.updates.release_picker;
    let disabled = picker.is_resolving();
    let is_open = !disabled && picker.open;
    let title = tr(TITLE);
    let current = format!("v{}", installed_version());
    let toggle = toggle_button(&app.look, (&title, &current), (compact, disabled, is_open));
    let inner = buttons::on_return(TOGGLE_KEY, toggle);
    if is_open {
        build_popover(app, &title, menu_layer);
    }
    let mut wrapper = el()
        .key(WRAPPER_KEY)
        .role("button")
        .label(title)
        .description(current)
        .disabled(disabled)
        .focusable(false)
        .child(inner);
    if compact {
        wrapper = wrapper.w_full().min_w(0.0);
    }
    wrapper
}

fn toggle_button(
    look: &Look,
    (title, current): (&str, &str),
    (compact, disabled, is_open): (bool, bool, bool),
) -> El {
    let kit = &look.kit;
    let c = &kit.c;
    let (fill, border, ink) = choice_colors(look, disabled, is_open);
    let label_slot = if compact {
        row().grow(1.0).min_w(0.0).child(
            text(current.to_owned())
                .font(kit.ty.ui)
                .color(ink)
                .truncate()
                .a11y_hidden(),
        )
    } else {
        el().grow(1.0).center().child(
            text(current.to_owned())
                .font(kit.ty.ui)
                .color(ink)
                .a11y_hidden(),
        )
    };
    let mut toggle = row()
        .role("button")
        .label(title.to_owned())
        .description(current.to_owned())
        .checked(is_open)
        .min_h(32.0)
        .px(12.0)
        .py(6.0)
        .gap(8.0)
        .items_center()
        .radius(look.round(8.0))
        .fill(fill)
        .border(1.0, border)
        .focus_ring(2.0, -2.0, c.border_focus)
        .focusable(!disabled)
        .disabled(disabled)
        .child(label_slot)
        .child(
            icon(look.icon(IconName::ChevronDown), 14.0)
                .color(ink)
                .a11y_hidden(),
        );
    toggle = if compact {
        toggle.w_full().min_w(0.0)
    } else {
        toggle.min_w(160.0)
    };
    if disabled {
        return toggle.layer_opacity(0.45);
    }
    toggle
        .cursor(Cursor::Pointer)
        .hover(c.hover)
        .press(look.fill.highlight)
        .on_press_tx(toggle_popover)
}

fn build_popover(app: &App, title: &str, menu_layer: &mut Vec<El>) {
    let look = &app.look;
    let kit = &look.kit;
    let picker = &app.settings_dialog.updates.release_picker;
    let (content, stops) = popover_content(look, picker);
    let body = col()
        .key(POPOVER_KEY)
        .role("menu")
        .label(title.to_owned())
        .min_w(MIN_POPOVER_WIDTH)
        .focusable(true)
        .focus_return(TOGGLE_KEY)
        .on_key_preview(commands::key_preview)
        .on_key(move |app: &mut App, ev: &KeyEvent, tx: &mut Tx| {
            handle_menu_key(app, ev, tx, &stops)
        })
        .modal_tx(true, |app: &mut App, tx: &mut Tx| {
            close_open_popover(app, false, tx);
        })
        .modal_wheel_outside(true)
        .child(content);
    let surface = strata_kit::transparency::raised_popover(look, body, kit.radius.md)
        .border(1.0, look.transparency.frosted_border(kit.c.border_base));
    menu_layer.push(popover::anchored(
        kit,
        surface,
        TOGGLE_KEY,
        Placement::Bottom,
        look.space.xs,
    ));
}

fn popover_content(look: &Look, picker: &ReleasePickerState) -> (El, Vec<String>) {
    match &picker.list {
        ListState::Idle | ListState::Loading { .. } => {
            (status_message(look, tr("Loading releases…")), Vec::new())
        }
        ListState::Failed(message) => (error_state(look, message), vec![RETRY_KEY.to_owned()]),
        ListState::Loaded { choices, .. } if choices.is_empty() => (
            status_message(look, tr("No releases are available on this channel.")),
            Vec::new(),
        ),
        ListState::Loaded { choices, .. } => {
            let installed = installed_version().to_string();
            let stops: Vec<String> = (0..choices.len()).map(option_key).collect();
            let rows: Vec<El> = choices
                .iter()
                .enumerate()
                .map(|(idx, choice)| {
                    let is_installed = choice.release.version == installed;
                    release_option(look, &stops[idx], choice, is_installed)
                })
                .collect();
            (scroll_list(look, &picker.bar, rows), stops)
        }
    }
}

fn status_message(look: &Look, message: String) -> El {
    col().w_full().max_w(320.0).px(12.0).py(10.0).child(
        text(message)
            .key(STATUS_KEY)
            .font(look.kit.ty.small)
            .color(look.kit.c.text_muted)
            .wrap(),
    )
}

fn error_state(look: &Look, message: &str) -> El {
    let retry = Button::new(tr("Retry"))
        .variant(ButtonVariant::Neutral)
        .on_press_tx(retry_load)
        .build(&look.kit);
    col()
        .w_full()
        .max_w(320.0)
        .px(12.0)
        .py(10.0)
        .gap(look.space.sm)
        .child(
            text(message.to_owned())
                .key(STATUS_KEY)
                .font(look.kit.ty.small)
                .color(look.kit.c.text_muted)
                .wrap(),
        )
        .child(row().child(buttons::on_return(RETRY_KEY, retry)))
}

fn scroll_list(look: &Look, bar: &Bar, rows: Vec<El>) -> El {
    let inner = col()
        .w_full()
        .min_w(0.0)
        .pl(look.space.xs)
        .pr(look.space.lg)
        .pt(look.space.xs)
        .pb(look.space.md)
        .gap(look.space.xxs)
        .children(rows);
    let viewport = col()
        .key(SCROLL_KEY)
        .w_full()
        .max_h(LIST_MAX_HEIGHT)
        .shrink()
        .min_h(0.0)
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .on_scroll_offset(bar.watch())
        .child(inner);
    bounded_scroll_with_bar(
        viewport,
        bar,
        (SCROLLBAR_KEY, SCROLL_KEY),
        settings_bar_look(look, SCROLLBAR_EDGE_INSET, SCROLLBAR_END_INSET),
    )
}

fn release_detail(release: &ReleaseMetadata) -> String {
    let kind = release.kind.localized_label();
    match release.published_at.as_deref() {
        Some(published_at) => rust_i18n::t!(
            "%{kind} · %{date}",
            kind = kind,
            date = release_date(published_at)
        )
        .into_owned(),
        None => kind,
    }
}

fn release_option(look: &Look, key: &str, choice: &ReleaseChoice, is_installed: bool) -> El {
    let kit = &look.kit;
    let c = &kit.c;
    let name = format!("v{}", choice.release.version);
    let detail = release_detail(&choice.release);
    let copy = col()
        .grow(1.0)
        .min_w(0.0)
        .gap(2.0)
        .a11y_hidden()
        .child(text(name.clone()).font(kit.ty.ui).color(c.text_base))
        .child(text(detail.clone()).font(kit.ty.small).color(c.text_muted));
    let choice = choice.clone();
    let item = row()
        .w_full()
        .min_h(look.frame.control)
        .px(look.space.sm)
        .py(look.space.xs)
        .gap(10.0)
        .items_center()
        .radius(kit.radius.sm)
        .hover(c.hover)
        .cursor(Cursor::Pointer)
        .focus_ring(2.0, -2.0, c.border_focus)
        .focusable(true)
        .role("menuitemradio")
        .label(name)
        .description(detail)
        .checked(is_installed)
        .on_press_tx(move |app: &mut App, tx: &mut Tx| {
            pick_release(app, choice.clone(), is_installed, tx);
        })
        .child(copy)
        .children(is_installed.then(|| {
            icon(look.icon(IconName::Check), 16.0)
                .color(c.icon_accent)
                .a11y_hidden()
        }));
    buttons::on_return(key.to_owned(), item)
}

fn handle_menu_key(app: &mut App, ev: &KeyEvent, tx: &mut Tx, stops: &[String]) -> bool {
    let at_ctx = Situation::of(app, tx);
    let press = commands::read(app, ev, &at_ctx, tx).untyped();
    if press.is(ESCAPE_ANY) {
        close_open_popover(app, true, tx);
        return true;
    }
    let Some(next) = next_choice_stop(&press, tx.focused(), stops) else {
        return false;
    };
    tx.focus(stops[next].clone(), true);
    true
}
