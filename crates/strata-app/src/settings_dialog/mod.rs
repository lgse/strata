// SPDX-License-Identifier: MIT

use std::cell::Cell;

use rune::{
    Color, Cursor, El, KeyEvent, ScrollSpec, Side, TextEdit, TextStyle, Tx, col, el, icon, row,
    text,
};
use rune_kit::{Placement, popover};
use strata_components::{
    controls::{
        number_field::{NumberFieldState, Range},
        settings_search::{SearchIndex, SettingsSearchState},
    },
    dialog::{ClosingShield, DialogShell},
    scroll::{Bar, overlay},
};
use strata_core::i18n::{count, integer, tr};
use strata_desktop::{
    build_info::updater_enabled,
    keys::{
        Active, Modifiers,
        bindings::{ESCAPE_ANY, SETTINGS},
    },
    settings::{
        COLUMN_WIDTH_STEP, CornerRoundness, DEFAULT_COLUMN_WIDTH, MAX_COLUMN_WIDTH,
        MAX_PREVIEW_VIDEO_START, MIN_COLUMN_WIDTH, Preferences, ScrollbarHoverWidth, TextSize,
    },
};
use strata_kit::icons::IconName;

use crate::{
    App, buttons,
    commands::{self, Action, Call, Holds, Keys, Outcome as CommandOutcome, Situation, Stage},
    shell,
    slots::{Frame, Part, Place, Scope, Setup},
};

mod actions;
mod appearance_page;
mod column_ratio;
pub(crate) mod controls;
mod date_pattern;
mod desktop_integration;
mod diagnostics;
mod exclusions;
mod extras;
mod folder_picker;
mod font_picker;
mod fonts;
mod general;
mod general_more;
mod install_command;
mod integrations;
mod keyboard;
mod library;
mod notice;
mod pages;
mod plugins;
mod privacy;
mod responsive;
mod search_index;
mod slider_field;
mod surfaces;
mod templates;
mod terminal_section;
#[cfg(test)]
pub(crate) mod tests;
mod theme_editor;
mod transparency_section;
mod updates;

pub(crate) use extras::updates::{Notice as ExtrasNotice, notice as extras_notice};
pub(crate) use notice::deliver as deliver_save_notice;
pub(crate) use updates::{
    AvailableUpdate, available_update, register_window as register_updates_window,
    schedule_rollback_cleanup, schedule_startup_check as schedule_startup_update_check,
    shutdown as shutdown_updates,
};

pub(crate) fn sync_update_preferences(app: &mut App) {
    updates::sync_observed_preferences(app);
}

pub(crate) fn is_capturing_shortcut(app: &App, tx: &Tx) -> bool {
    app.settings_dialog.is_open() && keyboard::is_capturing(app, tx)
}

use controls::PageCtx;
use responsive::{DIALOG_HEIGHT, DIALOG_WIDTH, ResponsiveLayout};

pub(super) const COMPACT_SEARCH_KEY: &str = "settings-search-compact";
pub(super) const COMPACT_SEARCH_POPOVER_KEY: &str = "settings-search-popover";
const COMPACT_SEARCH_POPOVER_WIDTH: f32 = 260.0;
const RAIL_SCROLL: &str = "settings-rail-scroll";
pub(super) const STACKED_CLOSING_SHIELD_KEY: &str = "settings-stacked-closing-shield";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum PageId {
    #[default]
    General,
    Appearance,
    Keyboard,
    Actions,
    Integrations,
    Plugins,
    Updates,
    Diagnostics,
    About,
}

struct NavEntry {
    id: PageId,
    key: &'static str,
    label: &'static str,
    subtitle: &'static str,
    accessible: &'static str,
    icon: IconName,
}

const NAVIGATION: [NavEntry; 9] = [
    NavEntry {
        id: PageId::General,
        key: "general",
        label: "General",
        subtitle: "Browsing, search, files",
        accessible: "General",
        icon: IconName::Sliders,
    },
    NavEntry {
        id: PageId::Appearance,
        key: "theme",
        label: "Appearance",
        subtitle: "Theme, text, motion",
        accessible: "Appearance settings",
        icon: IconName::Palette,
    },
    NavEntry {
        id: PageId::Keyboard,
        key: "keyboard",
        label: "Keyboard",
        subtitle: "Shortcuts for each mode",
        accessible: "Keyboard settings",
        icon: IconName::Keyboard,
    },
    NavEntry {
        id: PageId::Actions,
        key: "actions",
        label: "Actions",
        subtitle: "Custom actions",
        accessible: "Actions",
        icon: IconName::Play,
    },
    NavEntry {
        id: PageId::Integrations,
        key: "integrations",
        label: "Integrations",
        subtitle: "Apps and services",
        accessible: "Integrations",
        icon: IconName::Blocks,
    },
    NavEntry {
        id: PageId::Plugins,
        key: "plugins",
        label: "Plugins",
        subtitle: "Previews and extensions",
        accessible: "Plugins",
        icon: IconName::Puzzle,
    },
    NavEntry {
        id: PageId::Updates,
        key: "updates",
        label: "Updates",
        subtitle: "Channel, release notes",
        accessible: "Updates",
        icon: IconName::Downloads,
    },
    NavEntry {
        id: PageId::Diagnostics,
        key: "diagnostics",
        label: "Diagnostics",
        subtitle: "Troubleshooting",
        accessible: "Diagnostics",
        icon: IconName::Stethoscope,
    },
    NavEntry {
        id: PageId::About,
        key: "about",
        label: "About",
        subtitle: "Version and links",
        accessible: "About",
        icon: IconName::Info,
    },
];

impl PageId {
    pub(super) fn from_key(key: &str) -> Option<Self> {
        NAVIGATION
            .iter()
            .find_map(|entry| (entry.key == key && entry_shown(entry)).then_some(entry.id))
    }

    const fn key(self) -> &'static str {
        match self {
            Self::General => "general",
            Self::Appearance => "theme",
            Self::Actions => "actions",
            Self::Plugins => "plugins",
            Self::Keyboard => "keyboard",
            Self::Integrations => "integrations",
            Self::Updates => "updates",
            Self::Diagnostics => "diagnostics",
            Self::About => "about",
        }
    }

    const fn title(self) -> &'static str {
        match self {
            Self::General => "General",
            Self::Appearance => "Appearance",
            Self::Actions => "Actions",
            Self::Plugins => "Plugins",
            Self::Keyboard => "Keyboard",
            Self::Integrations => "Integrations",
            Self::Updates => "Updates",
            Self::Diagnostics => "Diagnostics",
            Self::About => "About",
        }
    }

    pub(super) fn nav_key(self) -> String {
        format!("settings-nav-{}", self.key())
    }
}

fn entry_shown(entry: &NavEntry) -> bool {
    match entry.id {
        PageId::Updates => updater_enabled(),
        PageId::Plugins => cfg!(feature = "plugins"),
        _ => true,
    }
}

pub(crate) struct SettingsDialog {
    open: bool,
    /// True while the Settings layer is mounted in Rune's last built tree, so
    /// focus-blur observers wait for the unmount commit's `focus_return` pass.
    in_tree: Cell<bool>,
    return_focus: Option<String>,
    page: PageId,
    open_choice: Option<&'static str>,
    search_popover_open: bool,
    search: SettingsSearchState,
    index: SearchIndex,
    index_stamp: search_index::IndexStamp,
    workers: NumberFieldState,
    video_start: NumberFieldState,
    column_width: NumberFieldState,
    text_size: NumberFieldState,
    roundness: NumberFieldState,
    scrollbar_hover_width: slider_field::SliderFieldState,
    touchpad_scroll_speed: slider_field::SliderFieldState,
    transparency: transparency_section::TransparencySliders,
    theme_query: TextEdit,
    theme_filter: appearance_page::ThemeFilter,
    theme_editor: theme_editor::ThemeEditorState,
    font_picker: font_picker::FontPickerState,
    page_bar: Bar,
    rail_bar: Bar,
    theme_bar: Bar,
    choice_bar: Bar,
    notice: notice::NoticeState,
    later: crate::slots::Later<App>,
    exclusions: exclusions::ExclusionsState,
    terminal: terminal_section::TerminalState,
    column_ratio: column_ratio::Draft,
    date_pattern: date_pattern::Draft,
    templates: templates::TemplatesState,
    updates: updates::UpdatesState,
    actions: actions::ActionsState,
    plugins: plugins::PluginsPageState,
    keyboard: keyboard::KeyboardState,
    integrations: integrations::IntegrationsState,
    extras: extras::ExtrasState,
    diagnostics: diagnostics::DiagnosticsState,
    desktop_integration: desktop_integration::DesktopIntegrationState,
    thumbnail_removal: privacy::Removal,
    stacked_shield: ClosingShield,
    #[cfg(test)]
    folder_picker: Option<folder_picker::FolderPickerOverride>,
    #[cfg(test)]
    restart_hook: Option<std::rc::Rc<dyn Fn() -> bool>>,
}

struct InitialFields {
    workers: NumberFieldState,
    video_start: NumberFieldState,
    column_width: NumberFieldState,
    text_size: NumberFieldState,
    roundness: NumberFieldState,
    scrollbar_hover_width: slider_field::SliderFieldState,
    touchpad_scroll_speed: slider_field::SliderFieldState,
}

impl InitialFields {
    fn from_preferences(prefs: &Preferences) -> Self {
        let column_px = prefs
            .browser_column_width
            .unwrap_or(DEFAULT_COLUMN_WIDTH)
            .clamp(MIN_COLUMN_WIDTH, MAX_COLUMN_WIDTH);
        Self {
            workers: NumberFieldState::new(
                prefs.thumbnail_workers as f64,
                Range::new(1.0, 16.0, 1.0),
            ),
            video_start: NumberFieldState::new(
                f64::from(prefs.preview_video_start),
                Range::new(0.0, f64::from(MAX_PREVIEW_VIDEO_START), 5.0),
            ),
            column_width: NumberFieldState::new(
                f64::from(column_px),
                Range::new(
                    f64::from(MIN_COLUMN_WIDTH),
                    f64::from(MAX_COLUMN_WIDTH),
                    f64::from(COLUMN_WIDTH_STEP),
                ),
            ),
            text_size: NumberFieldState::new(
                f64::from(prefs.text_size.root_font_px()),
                Range::new(f64::from(TextSize::MIN), f64::from(TextSize::MAX), 1.0),
            ),
            roundness: NumberFieldState::new(
                f64::from(prefs.corner_roundness.percent()),
                Range::new(
                    f64::from(CornerRoundness::MIN),
                    f64::from(CornerRoundness::MAX),
                    f64::from(CornerRoundness::STEP),
                ),
            ),
            scrollbar_hover_width: slider_field::SliderFieldState::new(
                f64::from(prefs.scrollbar_hover_width.get()),
                Range::new(
                    f64::from(ScrollbarHoverWidth::MIN),
                    f64::from(ScrollbarHoverWidth::MAX),
                    1.0,
                )
                .page(4.0),
                " px",
            ),
            touchpad_scroll_speed: general::touchpad_scroll_speed_state(prefs),
        }
    }
}

impl SettingsDialog {
    fn from_preferences(prefs: &Preferences, later: crate::slots::Later<App>) -> Self {
        let locale = rust_i18n::locale().to_string();
        let updates = updates::UpdatesState::new(prefs);
        let avail = search_index::Availability {
            system: true,
            omarchy: false,
            udiskie: !strata_desktop::build_info::runtime_integrations_enabled(),
            update_channel: updates.has_release_channel(),
            update_release: updates.has_release_picker(),
            update_notes: updates.has_release_notes(),
        };
        let keymap = strata_desktop::keys::Keymap::defaults();
        let index = search_index::build_index(1, avail, &keymap, None, None);
        let index_stamp = search_index::IndexStamp::new(locale, avail, None, None, 0);
        let fields = InitialFields::from_preferences(prefs);
        Self {
            open: false,
            in_tree: Cell::new(false),
            return_focus: None,
            page: PageId::General,
            open_choice: None,
            search_popover_open: false,
            search: SettingsSearchState::new(),
            index,
            index_stamp,
            workers: fields.workers,
            video_start: fields.video_start,
            column_width: fields.column_width,
            text_size: fields.text_size,
            roundness: fields.roundness,
            scrollbar_hover_width: fields.scrollbar_hover_width,
            touchpad_scroll_speed: fields.touchpad_scroll_speed,
            transparency: transparency_section::TransparencySliders::new(),
            theme_query: TextEdit::default(),
            theme_filter: appearance_page::ThemeFilter::All,
            theme_editor: theme_editor::ThemeEditorState::new(later.clone()),
            font_picker: font_picker::FontPickerState::new(later.clone()),
            page_bar: controls::settings_bar(),
            rail_bar: controls::settings_bar(),
            theme_bar: controls::settings_bar(),
            choice_bar: controls::settings_bar(),
            notice: notice::NoticeState::default(),
            later: later.clone(),
            exclusions: exclusions::ExclusionsState::new(),
            terminal: terminal_section::TerminalState::new(),
            column_ratio: column_ratio::Draft::new(&prefs.columns_width_ratio),
            date_pattern: date_pattern::Draft::default(),
            templates: templates::TemplatesState::new(),
            updates,
            actions: actions::ActionsState::new(later.clone()),
            plugins: plugins::PluginsPageState::new(later.clone()),
            keyboard: keyboard::KeyboardState::default(),
            integrations: integrations::IntegrationsState::new(later.clone()),
            extras: extras::ExtrasState::new(later.clone()),
            diagnostics: diagnostics::DiagnosticsState::new(later.clone()),
            desktop_integration: desktop_integration::DesktopIntegrationState::new(later),
            thumbnail_removal: privacy::Removal::default(),
            stacked_shield: ClosingShield::new(STACKED_CLOSING_SHIELD_KEY),
            #[cfg(test)]
            folder_picker: None,
            #[cfg(test)]
            restart_hook: None,
        }
    }

    pub(crate) fn poll_editor_highlight(&mut self) -> bool {
        self.actions.poll_editor_highlight()
    }

    pub(super) fn is_open(&self) -> bool {
        self.open
    }

    /// Whether Settings is open or still mounted in Rune's last built tree awaiting unmount.
    pub(crate) fn holds_focus_until_unmount(&self) -> bool {
        self.open || self.in_tree.get()
    }

    /// Whether Settings, its save-failure notice, or the standalone update dialog is open.
    pub(crate) fn dialog_open(&self) -> bool {
        self.open || self.notice.is_open() || self.updates.dialog_open()
    }

    pub(super) fn select_page(&mut self, page: PageId, tenxer_mode: bool) -> bool {
        let changed = self.page != page;
        self.set_page(page);
        if page == PageId::Keyboard {
            self.keyboard.build_once(tenxer_mode);
        }
        if changed && page == PageId::Integrations {
            self.integrations.mark_needs_scan();
        }
        changed
    }

    pub(super) fn set_page(&mut self, page: PageId) {
        if self.page != page {
            self.page = page;
            self.open_choice = None;
            self.font_picker.close();
            self.updates.close_release_picker();
            self.plugins.close_popovers();
            self.page_bar.release();
            self.theme_bar.release();
            self.choice_bar.release();
            self.exclusions.release_bar();
            self.templates.release_bar();
            self.plugins.release_bars();
            self.keyboard.end_capture();
            if page != PageId::Integrations {
                self.integrations.clear_pending_focus();
            }
        }
    }

    fn release_bars(&self) {
        self.page_bar.release();
        self.rail_bar.release();
        self.theme_bar.release();
        self.choice_bar.release();
        self.font_picker.release_bar();
        self.updates.release_picker_bar();
        self.exclusions.release_bar();
        self.templates.release_bar();
        self.plugins.release_bars();
    }

    fn hold_number_fields(&mut self, held: bool) {
        self.workers.hold(held);
        self.video_start.hold(held);
        self.column_width.hold(held);
        self.text_size.hold(held);
        self.roundness.hold(held);
        self.scrollbar_hover_width.hold(held);
        self.touchpad_scroll_speed.hold(held);
        self.transparency.hold(held);
        self.theme_editor.hold_fields(held);
        self.plugins.hold_fields(held);
    }

    fn numeric_field_focused(&self) -> bool {
        [
            &self.workers,
            &self.video_start,
            &self.column_width,
            &self.text_size,
            &self.roundness,
        ]
        .iter()
        .any(|field| field.edit().focused)
            || self.scrollbar_hover_width.focused()
            || self.touchpad_scroll_speed.focused()
            || self.transparency.has_focused_field()
    }

    fn appearance_field_focused(&self) -> bool {
        self.theme_query.focused
            || (self.page == PageId::Appearance
                && (self.theme_editor.has_focused_field() || self.font_picker.has_focused_field()))
    }

    fn text_field_focused(&self) -> bool {
        self.search.edit().focused
            || self.appearance_field_focused()
            || self.exclusions.focused()
            || self.templates.focused()
            || self.terminal.input.focused
            || self.column_ratio.input.focused
            || self.date_pattern.input.focused
            || self.numeric_field_focused()
            || self.keyboard.query.focused
            || self.actions.has_focused_field()
            || (self.page == PageId::Plugins && self.plugins.has_focused_field())
            || (self.page == PageId::Integrations && self.integrations.has_focused_field())
    }

    /// Whether one of the pages' choice menus is open over Settings, with no message over it.
    fn choice_menu_open(&self) -> bool {
        self.open && !self.message_open() && self.open_choice.is_some()
    }

    fn popover_open(&self) -> bool {
        self.choice_menu_open()
            || (self.open
                && (self.actions.popover_open()
                    || (self.page == PageId::Plugins && self.plugins.popover_open())
                    || (self.page == PageId::Appearance
                        && (self.theme_editor.popover_open() || self.font_picker.is_open()))
                    || (self.page == PageId::Updates && self.updates.release_picker_open())))
    }

    fn modal_field_active(&self) -> bool {
        self.open && !self.message_open() && (self.text_field_focused() || self.search_popover_open)
    }

    fn message_open(&self) -> bool {
        self.notice.is_open() || self.keyboard.confirm_open() || self.theme_editor.confirm_open()
    }
}

const OPEN_SETTINGS: Action<App> = Action::new("settings", open_command)
    .command(SETTINGS)
    .keys(&[
        Keys::at(Stage::Unclaimed, &[SETTINGS.ignoring(Modifiers::empty())]).when(no_modal_open),
    ]);

fn no_modal_open(app: &App, _: &Situation) -> bool {
    !shell::modal_open(app)
}

fn open_command(app: &mut App, _: &Call<'_>, tx: &mut Tx) -> CommandOutcome {
    open_settings_tx(app, tx);
    CommandOutcome::Ran
}

fn initial_focus_key(app: &App) -> String {
    let search = controls::search_handle();
    if search.shows_page(app, app.settings_dialog.page.key()) {
        app.settings_dialog.page.nav_key()
    } else if ResponsiveLayout::for_app(app).compact_nav {
        COMPACT_SEARCH_KEY.to_owned()
    } else {
        search.field_key()
    }
}

pub(crate) fn open_settings_tx(app: &mut App, tx: &mut Tx) {
    if app.settings_dialog.open {
        return;
    }
    let return_focus = crate::filter::focused_field_key(app, tx.focused());
    actions::ensure_observing(app);
    plugins::ensure_observing(app);
    if updater_enabled() {
        updates::ensure_method_detected(app);
    }
    sync_search_index(app);
    controls::search_handle().refresh(app, tx);
    follow_visible_search_page(app, tx);
    keyboard::follow_search(app, false);
    let prefs = shell::preferences(app).clone();
    let transparency = shell::transparency(app);
    let (roundness, _) = shell::themes(app).corner_roundness(&prefs);
    let state = &mut app.settings_dialog;
    general::sync_general_fields(state, &prefs);
    appearance_page::sync_appearance_fields(state, &prefs, roundness);
    terminal_section::sync_field(&mut state.terminal, &prefs);
    state.transparency.sync(transparency);
    state.column_ratio = column_ratio::Draft::new(&prefs.columns_width_ratio);
    state.date_pattern = date_pattern::Draft::new(&prefs.custom_date_format);
    state.open = true;
    state.return_focus = return_focus;
    state.open_choice = None;
    state.font_picker.close();
    state.updates.close_release_picker();
    state.search_popover_open = false;
    state.thumbnail_removal.on_open();
    let on_integrations = state.page == PageId::Integrations;
    let on_updates = state.page == PageId::Updates;
    if on_integrations {
        state.integrations.mark_needs_scan();
    }
    desktop_integration::on_open(app);
    terminal_section::on_open(app);
    templates::on_open(app);
    if on_integrations {
        integrations::ensure_scanned(app);
    }
    if on_updates {
        updates::on_updates_page_shown(app);
    }
    tx.focus_when_shown(initial_focus_key(app), tx.focus_visible() || tx.by_keys());
}

pub(crate) fn open_diagnostics_tx(app: &mut App, tx: &mut Tx) {
    open_settings_tx(app, tx);
    on_nav_press(app, PageId::Diagnostics, tx);
    tx.focus_when_shown(
        PageId::Diagnostics.nav_key(),
        tx.focus_visible() || tx.by_keys(),
    );
}

pub(crate) fn open_plugins_settings_tx(app: &mut App, plugin_id: Option<&str>, tx: &mut Tx) {
    if !cfg!(feature = "plugins") {
        return;
    }
    // A previous Settings search can hide the plugin that reported a preview error.
    if plugin_id.is_some() && app.settings_dialog.search.searching() {
        app.settings_dialog.search.set_text("");
    }
    open_settings_tx(app, tx);
    on_nav_press(app, PageId::Plugins, tx);
    if let Some(id) = plugin_id {
        plugins::reveal_plugin(app, id, tx);
    }
    tx.focus_when_shown(
        PageId::Plugins.nav_key(),
        tx.focus_visible() || tx.by_keys(),
    );
}

/// Opens the page that lists what `notice` is about.
pub(crate) fn open_extras_updates_tx(app: &mut App, notice: ExtrasNotice, tx: &mut Tx) {
    let page = if notice.plugins > 0 && cfg!(feature = "plugins") {
        PageId::Plugins
    } else {
        PageId::Integrations
    };
    if app.settings_dialog.search.searching() {
        app.settings_dialog.search.set_text("");
    }
    open_settings_tx(app, tx);
    on_nav_press(app, page, tx);
    tx.focus_when_shown(page.nav_key(), tx.focus_visible() || tx.by_keys());
}

pub(crate) fn open_update_dialog_tx(app: &mut App, opener: Option<String>, tx: &mut Tx) {
    if !updater_enabled() {
        return;
    }
    updates::dialog::open_available_tx(app, opener, tx);
}

pub(super) fn close_settings(app: &mut App) {
    theme_editor::closed(app);
    let state = &mut app.settings_dialog;
    state.open = false;
    state.return_focus = None;
    state.open_choice = None;
    state.font_picker.closed();
    state.search_popover_open = false;
    state.release_bars();
    state.hold_number_fields(false);
    state.search.edit_mut().focused = false;
    state.theme_query.replace_text("");
    state.theme_filter = appearance_page::ThemeFilter::All;
    state.exclusions.closed();
    state.templates.closed();
    state.updates.closed();
    state.actions.closed();
    state.plugins.closed();
    state.keyboard.closed();
    state.integrations.closed();
    state.extras.closed();
    state.diagnostics.closed();
    state.desktop_integration.closed();
}

fn dismiss_settings_or_notice(app: &mut App, tx: &mut Tx) {
    if app.settings_dialog.notice.is_open() {
        notice::dismiss(app);
        return;
    }
    if app.settings_dialog.keyboard.confirm_open() {
        keyboard::reset_all::dismiss(app);
        return;
    }
    if app.settings_dialog.theme_editor.confirm_open() {
        theme_editor::dismiss_delete(app);
        return;
    }
    if app.settings_dialog.page == PageId::Appearance
        && (font_picker::close_open_popover(app, true, tx)
            || theme_editor::close_open_popover(app, true, tx))
    {
        return;
    }
    if app.settings_dialog.page == PageId::Updates && updates::close_release_picker(app, true, tx) {
        return;
    }
    if app.settings_dialog.page == PageId::Plugins && plugins::close_open_popover(app, true, tx) {
        return;
    }
    if app.settings_dialog.search_popover_open {
        app.settings_dialog.search_popover_open = false;
        tx.focus(COMPACT_SEARCH_KEY, true);
        return;
    }
    close_settings(app);
}

impl Part for SettingsDialog {
    const SCOPE: Scope = Scope::Window;
    const PLACE: Place<App> = Place::Dialogs(build);
    const COMMANDS: &'static [Action<App>] = &[OPEN_SETTINGS];

    fn new(setup: &Setup<'_>) -> Self {
        Self::from_preferences(setup.settings, setup.later.clone())
    }

    fn keyboard(app: &App) -> Option<Holds> {
        let dialog = &app.settings_dialog;
        if !dialog.open && !dialog.notice.is_open() && !dialog.updates.dialog_open() {
            return None;
        }
        if dialog.updates.dialog_open() || dialog.message_open() {
            return Some(Holds::Modal { field: false });
        }
        if dialog.popover_open() {
            return Some(Holds::Popover);
        }
        Some(Holds::Modal {
            field: dialog.modal_field_active(),
        })
    }

    fn poll(app: &mut App, clock: f64, tx: &mut Tx) -> bool {
        if !app.settings_dialog.open {
            app.settings_dialog.stacked_shield.disarm();
            return updates::poll_background(app, tx);
        }
        let mut changed = false;
        changed |= app.settings_dialog.stacked_shield.poll::<App>(clock, tx);
        changed |= sync_open_settings(app);
        changed |= controls::search_handle().tick(app, clock, tx);
        changed |= follow_visible_search_page(app, tx);
        changed |= keyboard::follow_search(app, false);
        let hold_fields = crate::menus::field_menu_open(app, tx);
        app.settings_dialog.hold_number_fields(hold_fields);
        changed |= general_more::workers_field().poll(app, tx);
        changed |= general::video_start_field().poll(app, tx);
        changed |= general::column_width_field().poll(app, tx);
        changed |= general::touchpad_scroll_speed_field().poll(app, tx);
        changed |= appearance_page::text_size_field().poll(app, tx);
        changed |= appearance_page::roundness_field().poll(app, tx);
        changed |= appearance_page::scrollbar_hover_width_field().poll(app, tx);
        if app.settings_dialog.page != PageId::Appearance
            && app.settings_dialog.theme_editor.popover_open()
        {
            changed |= theme_editor::close_open_popover(app, false, tx);
        }
        changed |= theme_editor::poll(app, tx);
        changed |= transparency_section::poll(app, tx);
        changed |= actions::poll(app, tx);
        changed |= plugins::poll(app, tx);
        changed |= keyboard::poll(app, tx);
        changed |= integrations::poll(app, clock, tx);
        changed |= diagnostics::poll(app, clock, tx);
        changed |= desktop_integration::poll(app, clock, tx);
        changed |= updates::poll(app, tx);
        let prefs = shell::preferences(app).clone();
        let transparency = shell::transparency(app);
        let (roundness, _) = shell::themes(app).corner_roundness(&prefs);
        let state = &mut app.settings_dialog;
        general::sync_general_fields(state, &prefs);
        appearance_page::sync_appearance_fields(state, &prefs, roundness);
        terminal_section::sync_field(&mut state.terminal, &prefs);
        state.column_ratio.sync(&prefs.columns_width_ratio);
        state.date_pattern.sync(&prefs.custom_date_format);
        state.transparency.sync(transparency);
        changed
    }
}

pub(crate) fn on_omarchy_removed(app: &mut App, was_following: bool) {
    if was_following {
        app.settings_dialog.theme_editor.clear_preview_tracking();
    }
    if app.settings_dialog.open_choice == Some("omarchy-variant") {
        app.settings_dialog.open_choice = None;
    }
}

fn search_availability(app: &App) -> search_index::Availability {
    search_index::Availability {
        system: shell::themes(app).system_available(),
        omarchy: shell::themes(app).omarchy_available(),
        udiskie: app.settings_dialog.desktop_integration.udiskie_available(),
        update_channel: app.settings_dialog.updates.has_release_channel(),
        update_release: app.settings_dialog.updates.has_release_picker(),
        update_notes: app.settings_dialog.updates.has_release_notes(),
    }
}

fn sync_search_index(app: &mut App) {
    let avail = search_availability(app);
    let keymap = shell::live_keys(app).keymap();
    let catalog = app
        .custom_actions
        .catalog()
        .or_else(|| app.settings_dialog.actions.loaded_catalog());
    let plugin_service = crate::plugins::service(app);
    let plugins_list = plugin_service.descriptors();
    let plugins_revision = plugin_service.revision();
    let state = &mut app.settings_dialog;
    controls::sync_search_index_if_needed(
        &mut state.index,
        &mut state.index_stamp,
        search_index::IndexInputs {
            avail,
            keymap: &keymap,
            catalog: catalog.as_ref(),
            plugins: Some(&plugins_list),
            plugins_revision,
        },
    );
}

fn follow_visible_search_page(app: &mut App, tx: &mut Tx) -> bool {
    if !app.settings_dialog.search.searching() || app.settings_dialog.search.no_results() {
        return false;
    }
    let search = controls::search_handle();
    if search.shows_page(app, app.settings_dialog.page.key()) {
        return false;
    }
    let Some(next) = NAVIGATION
        .iter()
        .find(|entry| entry_shown(entry) && search.shows_page(app, entry.key))
        .map(|entry| entry.id)
    else {
        return false;
    };
    let tenxer_mode = shell::preferences(app).tenxer_mode;
    if app.settings_dialog.select_page(next, tenxer_mode) {
        tx.scroll_to_instant(controls::PAGE_SCROLL, 0.0, 0.0);
        return true;
    }
    false
}

fn sync_open_settings(app: &mut App) -> bool {
    let mut changed = false;
    if app.settings_dialog.search_popover_open && !ResponsiveLayout::for_app(app).compact_nav {
        app.settings_dialog.search_popover_open = false;
        changed = true;
    }
    let avail = search_availability(app);
    if app.settings_dialog.open_choice == Some("omarchy-variant")
        && (!avail.omarchy || shell::preferences(app).mode != "omarchy")
    {
        app.settings_dialog.open_choice = None;
        changed = true;
    }
    if app.settings_dialog.open_choice == Some("release-channel") && !avail.update_channel {
        app.settings_dialog.open_choice = None;
        changed = true;
    }
    if app.settings_dialog.updates.release_picker_open() && !avail.update_release {
        app.settings_dialog.updates.close_release_picker();
        changed = true;
    }
    sync_search_index(app);
    match app.settings_dialog.page {
        PageId::Actions | PageId::Keyboard if !app.settings_dialog.actions.is_observing() => {
            actions::ensure_observing(app);
        }
        PageId::Plugins if !app.settings_dialog.plugins.is_observing() => {
            plugins::ensure_observing(app);
        }
        PageId::Integrations => integrations::ensure_scanned(app),
        PageId::Updates => updates::on_updates_page_shown(app),
        _ => {}
    }
    extras::page_shown(app);
    changed
}

fn build(app: &App, frame: &mut Frame<'_, App>) -> Option<El> {
    if !app.settings_dialog.open {
        app.settings_dialog.in_tree.set(false);
        app.settings_dialog.stacked_shield.disarm();
        notice::build_dialog(app, frame);
        updates::dialog::build(app, frame);
        return None;
    }
    app.settings_dialog.in_tree.set(true);
    let layout = ResponsiveLayout::for_app(app);
    let search = controls::search_handle();
    let mut menu_layer = Vec::new();
    let rail = build_rail(app, &search, layout);
    let main = build_main_column(app, &search, layout, &mut menu_layer);
    if layout.compact_nav && app.settings_dialog.search_popover_open {
        menu_layer.push(build_compact_search_popover(app, &search));
    }
    let body = row()
        .key("settings-body")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .instant_changes()
        .child(rail)
        .child(main);
    let mut stacked_layer = Vec::new();
    let animate_stacked = app.look.animations && !frame.cx.is_reduced_motion();
    let ((), stacked_shield) =
        app.settings_dialog
            .stacked_shield
            .scope::<App, _>(animate_stacked, || {
                let mut stacked_frame = Frame {
                    cx: frame.cx,
                    layer: &mut stacked_layer,
                };
                actions::build_overlays(app, stacked_frame.layer);
                keyboard::build_reset_all_dialog(app, &mut stacked_frame);
                theme_editor::build_delete_dialog(app, &mut stacked_frame);
                notice::build_dialog(app, &mut stacked_frame);
                updates::dialog::build(app, &mut stacked_frame);
            });
    let stacked = crate::conflict_dialog::is_open(app);
    let mut shell = DialogShell::new("settings", tr("Settings"), close_settings)
        .on_dismiss_tx(dismiss_settings_or_notice)
        .open(true)
        .blocking(app.settings_dialog.stacked_shield.is_closing())
        .stacked(stacked)
        .instant()
        .reduced_motion(frame.cx.is_reduced_motion())
        .width(DIALOG_WIDTH)
        .height(DIALOG_HEIGHT)
        .margin(app.look.space.xxl)
        .fill(app.look.transparency.overlay_color(app.look.kit.c.bg_base))
        .panel_radius(app.look.kit.radius.xl)
        .child(body);
    if let Some(stacked_shield) = stacked_shield {
        shell = shell.child(strata_platform::dnd::pass_through(stacked_shield));
    }
    if let Some(target) = return_focus_target(app) {
        shell = shell.return_focus(target);
    }
    shell.build(&app.look, frame.layer);
    frame.layer.extend(menu_layer);
    frame.layer.extend(stacked_layer);
    None
}

/// Moves the keyboard to the page's entry in the rail as a pressed control turns itself off;
/// Rune would hand it to the search field. Returns whether to show the ring on handing it back.
fn step_aside(app: &App, tx: &mut Tx) -> bool {
    let ring = tx.focus_visible() || tx.by_keys();
    tx.focus(app.settings_dialog.page.nav_key(), ring);
    ring
}

/// Closing Settings returns focus to the active file view, never header or sidebar chrome;
/// the one exception is a pane-filter field that held focus when Settings opened and is still
/// mounted (filter results share the file view's focus key).
fn return_focus_target(app: &App) -> Option<String> {
    app.settings_dialog
        .return_focus
        .as_deref()
        .filter(|key| crate::filter::shown_field_key(app).as_deref() == Some(*key))
        .map(str::to_owned)
        .or_else(|| shell::view_focus(app).map(str::to_owned))
}

fn build_rail(
    app: &App,
    search: &strata_components::controls::settings_search::SettingsSearch<App>,
    layout: ResponsiveLayout,
) -> El {
    let look = &app.look;
    let compact = layout.compact_nav;
    let visible_entries: Vec<&NavEntry> = NAVIGATION
        .iter()
        .filter(|entry| entry_shown(entry) && search.shows_page(app, entry.key))
        .collect();
    let nav_keys: Vec<String> = visible_entries
        .iter()
        .map(|entry| entry.id.nav_key().to_owned())
        .collect();
    let nav_items: Vec<El> = visible_entries
        .into_iter()
        .map(|entry| nav_button(app, entry, compact))
        .collect();
    let nav_list = rail_nav_list(app, nav_items, nav_keys, compact);
    let rail = col()
        .key("settings-rail")
        .w(layout.rail_width())
        .h_full()
        .min_h(0.0)
        // The dialog's own border is drawn over the rail's first column.
        .pl(1.0)
        .border_sides([0.0, 1.0, 0.0, 0.0], controls::panel_border(look))
        .border_layout();
    if compact {
        rail.pt(12.0)
            .gap(10.0)
            .items_center()
            .child(compact_search_button(app))
            .child(nav_list)
    } else {
        // GTK's heading sits 2 px down and its search 1 px closer than its 12 px margin implies.
        rail.pt(18.0)
            .gap(13.0)
            .child(
                text(tr("SETTINGS"))
                    .font(TextStyle {
                        tracking: 2.0,
                        ..fonts::heading(look)
                    })
                    .color(look.kit.c.text_muted)
                    .mt(2.0)
                    .px(22.0),
            )
            .child(
                col()
                    .w_full()
                    .px(12.0)
                    .pb(3.0)
                    .child(search.field(app, look)),
            )
            .child(nav_list)
    }
}

fn rail_nav_list(app: &App, nav_items: Vec<El>, nav_keys: Vec<String>, compact: bool) -> El {
    let look = &app.look;
    let rail_bar = &app.settings_dialog.rail_bar;
    let mut inner = col()
        .w_full()
        .min_w(0.0)
        .px(if compact { 8.0 } else { 12.0 })
        .pb(if compact { 12.0 } else { 16.0 })
        .gap(2.0)
        .children(nav_items);
    if compact {
        inner = inner.items_center();
    }
    let inner = buttons::vertical_arrows::<App>(inner, nav_keys, RAIL_SCROLL);
    let viewport = col()
        .key(RAIL_SCROLL)
        .w_full()
        .h_full()
        .min_h(0.0)
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .on_scroll_offset(rail_bar.watch())
        .child(inner);
    let bar_el = rail_bar
        .build::<App>(
            "settings-rail-scrollbar",
            RAIL_SCROLL,
            controls::settings_bar_look(
                look,
                controls::SCROLLBAR_EDGE_INSET,
                controls::SCROLLBAR_END_INSET,
            ),
        )
        .wheel_scrolls(RAIL_SCROLL);
    col()
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .child(rail_bar.area(overlay(viewport, [bar_el])))
}

fn compact_search_button(app: &App) -> El {
    let look = &app.look;
    let kit = &look.kit;
    let c = &kit.c;
    let open = app.settings_dialog.search_popover_open;
    let label = tr("Search settings");
    let btn = el()
        .role("button")
        .label(label.clone())
        .help(label)
        .help_side(Side::Right)
        .expanded(open)
        .size(42.0, 42.0)
        .center()
        .radius(look.round(8.0))
        .fill(look.fill.muted)
        .border(1.0, controls::control_border(look))
        .hover_fill(kit.alpha(c.bg_accent, 0.14))
        .hover_border(c.border_active)
        .press_fill(look.fill.highlight)
        .press_scale(controls::PRESS_SCALE)
        .focusable(true)
        .focus_ring(2.0, -2.0, c.border_focus)
        .cursor(Cursor::Pointer)
        .child(
            icon(look.icon(IconName::Search), fonts::icon_size(look, 18.0))
                .color(kit.alpha(c.icon_accent, 0.65))
                .a11y_hidden(),
        )
        .on_press(|app: &mut App, tx: &mut Tx| {
            if app.settings_dialog.search_popover_open {
                app.settings_dialog.search_popover_open = false;
            } else {
                open_compact_search_popover(app, tx);
            }
        });
    let btn = buttons::open_on_down(
        btn,
        |app: &App| app.settings_dialog.search_popover_open,
        open_compact_search_popover,
    );
    buttons::on_return(COMPACT_SEARCH_KEY, btn)
}

fn open_compact_search_popover(app: &mut App, tx: &mut Tx) {
    app.settings_dialog.search_popover_open = true;
    app.settings_dialog.open_choice = None;
    app.settings_dialog.font_picker.close();
    app.settings_dialog.updates.close_release_picker();
    app.settings_dialog.plugins.close_popovers();
    tx.focus_when_shown(controls::search_handle().field_key(), true);
}

fn build_compact_search_popover(
    app: &App,
    search: &strata_components::controls::settings_search::SettingsSearch<App>,
) -> El {
    let look = &app.look;
    let kit = &look.kit;
    let body = col()
        .key(COMPACT_SEARCH_POPOVER_KEY)
        .role("dialog")
        .label(tr("Search settings"))
        .w(COMPACT_SEARCH_POPOVER_WIDTH)
        .padding(look.space.sm)
        .focus_return(COMPACT_SEARCH_KEY)
        .on_key_preview(commands::key_preview)
        .on_key(|app: &mut App, ev: &KeyEvent, tx: &mut Tx| {
            let at = Situation::of(app, tx);
            if commands::read(app, ev, &at, tx).untyped().is(ESCAPE_ANY) {
                app.settings_dialog.search_popover_open = false;
                tx.focus(COMPACT_SEARCH_KEY, true);
                return true;
            }
            false
        })
        .modal_tx(true, |app: &mut App, tx: &mut Tx| {
            app.settings_dialog.search_popover_open = false;
            tx.focus(COMPACT_SEARCH_KEY, false);
        })
        .modal_wheel_outside(true)
        .instant_changes()
        .child(search.field(app, look));
    let surface = strata_kit::transparency::raised_popover(look, body, kit.radius.md)
        .border(1.0, look.transparency.frosted_border(kit.c.border_base));
    popover::anchored(
        kit,
        surface,
        COMPACT_SEARCH_KEY,
        Placement::RightStart,
        look.space.xs,
    )
}

struct NavColors {
    fill: Color,
    hover: Color,
    icon: Color,
    title: Color,
}

fn nav_colors(look: &strata_kit::look::Look, active: bool) -> NavColors {
    let kit = &look.kit;
    let c = &kit.c;
    if active {
        NavColors {
            fill: kit.alpha(c.bg_accent, 0.10),
            hover: kit.alpha(c.bg_accent, 0.18),
            icon: c.icon_accent,
            title: c.text_base,
        }
    } else {
        NavColors {
            fill: Color::TRANSPARENT,
            hover: kit.alpha(c.bg_accent, 0.15),
            icon: kit.alpha(c.icon_accent, 0.65),
            title: c.text_muted,
        }
    }
}

fn nav_button(app: &App, entry: &NavEntry, compact: bool) -> El {
    let look = &app.look;
    let kit = &look.kit;
    let colors = nav_colors(look, app.settings_dialog.page == entry.id);
    let page = entry.id;
    let badge = nav_badge(app, entry);
    let mut btn = nav_button_body(look, entry, &colors, (compact, badge))
        .radius(look.round(8.0))
        .fill(colors.fill)
        .hover_group()
        .hover_fill(colors.hover)
        .press_scale(controls::PRESS_SCALE)
        .focusable(true)
        .focus_ring(2.0, -2.0, kit.c.border_focus)
        .cursor(Cursor::Pointer)
        .on_press(move |app: &mut App, tx: &mut Tx| on_nav_press(app, page, tx));
    let updates = extras_page(page).map_or(0, extras::updates::count);
    if updates > 0 {
        btn = btn.description(count("extra_updates", updates));
    }
    if entry.id == app.settings_dialog.page {
        btn = btn.autofocus();
    }
    buttons::on_return(entry.id.nav_key(), btn)
}

fn nav_button_body(
    look: &strata_kit::look::Look,
    entry: &NavEntry,
    colors: &NavColors,
    (compact, badge): (bool, Option<El>),
) -> El {
    let kit = &look.kit;
    let glyph = icon(look.icon(entry.icon), fonts::icon_size(look, 18.0))
        .color(colors.icon)
        .a11y_hidden();
    if compact {
        let body = el()
            .role("button")
            .label(tr(entry.accessible))
            .help(tr(entry.label))
            .help_side(Side::Right)
            .size(44.0, 44.0)
            .center()
            .child(glyph);
        return body.children(badge.map(|badge| badge.pin(None, Some(6.0), Some(6.0), None)));
    }
    let body = row()
        .role("button")
        .label(tr(entry.accessible))
        .w_full()
        .min_h(46.0)
        .px(11.0)
        .py(4.0)
        .gap(10.0)
        .items_center()
        .child(glyph)
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .child(
                    text(tr(entry.label))
                        .font(fonts::title(look))
                        .color(colors.title)
                        .group_color(kit.c.text_base)
                        .truncate()
                        .a11y_hidden(),
                )
                .child(
                    text(tr(entry.subtitle))
                        .font(fonts::nav_subtitle(look))
                        .color(colors.title)
                        .group_color(kit.c.text_base)
                        .truncate()
                        .a11y_hidden(),
                ),
        );
    body.children(badge)
}

/// A dot for an update of Strata, a number for those of plugins and integrations.
fn nav_badge(app: &App, entry: &NavEntry) -> Option<El> {
    let look = &app.look;
    let c = &look.kit.c;
    let badge = match extras_page(entry.id) {
        Some(page) => {
            let updates = extras::updates::count(page);
            let number = text(integer(updates as u64))
                .font(fonts::badge(look))
                .color(c.text_accent);
            let pill = el()
                .px(6.0)
                .py(1.0)
                .radius(look.round(8.0))
                .fill(look.kit.alpha(c.bg_accent, 0.18));
            (updates > 0).then(|| pill.child(number))
        }
        None => (entry.id == PageId::Updates && updates::available_update(app).is_some())
            .then(|| el().size(6.0, 6.0).radius(3.0).fill(c.icon_accent)),
    };
    badge.map(|badge| {
        badge
            .key(format!("settings-nav-{}-badge", entry.key))
            .a11y_hidden()
    })
}

const fn extras_page(page: PageId) -> Option<extras::Page> {
    match page {
        PageId::Plugins => Some(extras::Page::Plugins),
        PageId::Integrations => Some(extras::Page::Integrations),
        _ => None,
    }
}

fn on_nav_press(app: &mut App, page: PageId, tx: &mut Tx) {
    app.settings_dialog.search_popover_open = false;
    app.settings_dialog.integrations.clear_pending_focus();
    let tenxer_mode = shell::preferences(app).tenxer_mode;
    if app.settings_dialog.select_page(page, tenxer_mode) {
        tx.scroll_to_instant(controls::PAGE_SCROLL, 0.0, 0.0);
    }
    match page {
        PageId::General => desktop_integration::on_page_selected(app, page),
        PageId::Actions => actions::ensure_observing(app),
        PageId::Plugins => plugins::ensure_observing(app),
        PageId::Keyboard => {
            keyboard::on_shown(app, false);
        }
        PageId::Integrations => integrations::ensure_scanned(app),
        PageId::Updates => updates::on_updates_page_shown(app),
        _ => {}
    }
}

fn close_button(look: &strata_kit::look::Look) -> El {
    let kit = &look.kit;
    let c = &kit.c;
    buttons::on_return(
        "settings-close",
        el().role("button")
            .label(tr("Close settings"))
            .padding(4.0)
            .min_w(32.0)
            .min_h(32.0)
            .center()
            .radius(kit.radius.sm)
            .fill(Color::TRANSPARENT)
            .hover_fill(kit.alpha(c.bg_accent, 0.15))
            .press_fill(kit.alpha(c.bg_accent, 0.22))
            .press_scale(controls::PRESS_SCALE)
            .focusable(true)
            .focus_ring(2.0, -2.0, c.border_focus)
            .cursor(Cursor::Pointer)
            .child(
                icon(look.icon(IconName::Close), fonts::icon_size(look, 18.0))
                    .color(kit.alpha(c.icon_accent, 0.65))
                    .a11y_hidden(),
            )
            .on_press(|app: &mut App, _: &mut Tx| close_settings(app)),
    )
}

fn build_main_column(
    app: &App,
    search: &strata_components::controls::settings_search::SettingsSearch<App>,
    layout: ResponsiveLayout,
    menu_layer: &mut Vec<El>,
) -> El {
    let look = &app.look;
    let c = &look.kit.c;
    let page = app.settings_dialog.page;
    let heading = if app.settings_dialog.search.no_results() {
        search.results_title().to_owned()
    } else {
        tr(page.title())
    };
    let topbar = row()
        .w_full()
        .h(58.0)
        .pl(24.0)
        .pr(12.0)
        .py(12.0)
        .gap(look.space.md)
        .items_center()
        .border_sides([0.0, 0.0, 1.0, 0.0], controls::panel_border(look))
        .child(
            text(heading)
                .font(fonts::page_title(look))
                .color(c.text_base)
                .grow(1.0),
        )
        .child(close_button(look));
    let (pad_x, pad_y, bottom_pad) = layout.content_padding();
    let body = if app.settings_dialog.search.no_results() {
        col()
            .w_full()
            .grow(1.0)
            .px(pad_x)
            .pt(pad_y)
            .pb(bottom_pad)
            .child(search.empty(look))
    } else {
        let ctx = PageCtx {
            app,
            search,
            layout,
        };
        let content = build_page_content(ctx, page, menu_layer);
        build_page_scroll(app, content, (pad_x, pad_y, bottom_pad))
    };
    col()
        .w_full()
        .grow(1.0)
        .h_full()
        .min_w(0.0)
        .min_h(0.0)
        .child(topbar)
        .child(body)
}

fn build_page_scroll(
    app: &App,
    content: Vec<El>,
    (pad_x, pad_y, bottom_pad): (f32, f32, f32),
) -> El {
    let look = &app.look;
    let page_bar = &app.settings_dialog.page_bar;
    let inner = col()
        .w_full()
        .min_w(0.0)
        .px(pad_x)
        .pt(pad_y)
        .pb(bottom_pad)
        .children(content);
    let viewport = col()
        .key(controls::PAGE_SCROLL)
        .w_full()
        .h_full()
        .min_h(0.0)
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .on_scroll_offset(page_bar.watch())
        .child(inner);
    let bar_el = page_bar
        .build::<App>(
            "settings-page-scrollbar",
            controls::PAGE_SCROLL,
            controls::settings_bar_look(
                look,
                controls::SCROLLBAR_EDGE_INSET,
                controls::SCROLLBAR_END_INSET,
            ),
        )
        .wheel_scrolls(controls::PAGE_SCROLL);
    col()
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .child(page_bar.area(overlay(viewport, [bar_el])))
}

fn build_page_content(ctx: PageCtx<'_>, page: PageId, menu_layer: &mut Vec<El>) -> Vec<El> {
    match page {
        PageId::General => general::build(ctx, menu_layer),
        PageId::Appearance => appearance_page::build(ctx, menu_layer),
        PageId::Actions => actions::build(ctx),
        PageId::Plugins => plugins::build(ctx, menu_layer),
        PageId::Keyboard => keyboard::build(ctx),
        PageId::Integrations => integrations::build(ctx),
        PageId::Updates => pages::updates_page(ctx, menu_layer),
        PageId::Diagnostics => diagnostics::build(ctx),
        PageId::About => pages::about_page(ctx),
    }
}

pub(super) fn restart_process(app: &mut App, tx: &mut Tx) {
    #[cfg(test)]
    if let Some(hook) = app.settings_dialog.restart_hook.clone() {
        shell::restart_application(app, tx, move || hook());
        return;
    }
    updates::restart::restart(app, tx);
}
