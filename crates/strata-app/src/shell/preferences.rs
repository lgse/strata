// SPDX-License-Identifier: MIT

//! Window-level preference propagation, theme/look updates, and GIO power-saver tracking.

use std::{rc::Rc, time::Duration};

use rune::Tx;
use strata_core::model::ViewPreferences;
use strata_fs::app::{Browser, FreshnessInput};

use super::{App, Window, preferences, shown_view, view_modes};
use crate::{
    settings::Saved,
    slots::{Later, View},
    theme::{
        CustomThemeSnapshot, LookContext, OmarchyAdoption, OmarchyRead, OverridesSnapshot,
        ThemeEngine,
    },
};

pub(super) struct PowerMonitorGuard {
    monitor: gio::PowerProfileMonitor,
    handler: Option<glib::SignalHandlerId>,
}

impl Drop for PowerMonitorGuard {
    fn drop(&mut self) {
        use gio::prelude::*;
        if let Some(handler) = self.handler.take() {
            self.monitor.disconnect(handler);
        }
    }
}

pub(super) struct WindowServices {
    pub(super) themes: ThemeEngine,
    pub(super) power_saver: bool,
    pub(super) power_monitor: Option<PowerMonitorGuard>,
}

impl WindowServices {
    pub(super) fn load(settings: &mut Saved, later: &Later<App>, is_chooser: bool) -> Self {
        settings.report_to(later.clone(), is_chooser);
        let themes = ThemeEngine::load(settings, later.clone(), is_chooser);
        let (power_saver, power_monitor) = follow_power_saver(later.clone());
        Self {
            themes,
            power_saver,
            power_monitor,
        }
    }
}

#[cfg(test)]
fn follow_power_saver(_: Later<App>) -> (bool, Option<PowerMonitorGuard>) {
    (false, None)
}

#[cfg(not(test))]
fn follow_power_saver(later: Later<App>) -> (bool, Option<PowerMonitorGuard>) {
    use gio::prelude::*;
    let monitor = gio::PowerProfileMonitor::get_default();
    let enabled = monitor.is_power_saver_enabled();
    let handler = monitor.connect_power_saver_enabled_notify(move |monitor| {
        let saving = monitor.is_power_saver_enabled();
        later.then(move |app: &mut App, _: &mut Tx| {
            if app.window.power_saver != saving {
                app.window.power_saver = saving;
                sync_freshness(app);
            }
            false
        });
    });
    (
        enabled,
        Some(PowerMonitorGuard {
            monitor,
            handler: Some(handler),
        }),
    )
}

fn look_context<'a>(
    window: &Window,
    preview: Option<&'a strata_kit::theme::Theme>,
) -> LookContext<'a> {
    LookContext {
        transparency: window.settings.transparency(),
        animations_allowed: window.animations_allowed,
        system_reduced_motion: window.system_reduced_motion,
        window_active: window.active,
        text_scale: window.text_scale,
        preview,
    }
}

pub(super) fn set_text_scale_tx(app: &mut App, scale: f32, tx: &mut Tx) -> bool {
    let scale = crate::theme::sanitize_text_scale(scale);
    app.window.seen_text_scale.set(scale);
    if app.window.text_scale.to_bits() == scale.to_bits() {
        return false;
    }
    app.window.text_scale = scale;
    follow_look_tx(app, tx);
    true
}

pub(super) fn set_system_reduced_motion_tx(app: &mut App, reduced: bool, tx: &mut Tx) -> bool {
    app.window.seen_system_reduced_motion.set(reduced);
    if app.window.system_reduced_motion == reduced {
        return false;
    }
    app.window.system_reduced_motion = reduced;
    follow_look_tx(app, tx);
    true
}

pub(super) fn desired_window_backdrop(
    frosted_glass: bool,
    supported: bool,
) -> rune::WindowBackdrop {
    if frosted_glass && supported {
        rune::WindowBackdrop::Blur
    } else {
        rune::WindowBackdrop::None
    }
}

pub(super) fn sync_window_backdrop_tx(app: &App, tx: &mut Tx) {
    let desired = desired_window_backdrop(
        app.look.transparency.frosted_glass,
        app.window.backdrop_blur_supported.get(),
    );
    if app.window.requested_backdrop.get() == desired {
        return;
    }
    app.window.requested_backdrop.set(desired);
    tx.set_window_backdrop(desired);
}

pub(crate) fn follow_look(app: &mut App) {
    let App { look, window, .. } = app;
    let preview = window.settings.theme_preview();
    let ctx = look_context(window, preview.as_ref());
    window
        .themes
        .apply(look, window.settings.preferences(), ctx);
    crate::appearance::density::follow_saved(app);
    crate::preview::sync_theme(app);
}

/// Updates the look with colour motion and font family switching on `tx`.
pub(crate) fn follow_look_tx(app: &mut App, tx: &mut Tx) {
    let App { look, window, .. } = app;
    let preview = window.settings.theme_preview();
    let ctx = look_context(window, preview.as_ref());
    let next = window.themes.build_look(window.settings.preferences(), ctx);
    window.themes.apply_tx(look, next, tx);
    sync_window_backdrop_tx(app, tx);
    crate::appearance::density::follow_saved(app);
    let _ = crate::preview::refresh_header(app);
    crate::preview::sync_theme(app);
}

pub(super) fn sync_touchpad_scroll_speed(app: &mut App, tx: &mut Tx) {
    let speed = preferences(app).touchpad_scroll_speed;
    if app.window.applied_touchpad_speed.replace(speed) != Some(speed) {
        tx.set_trackpad_scroll_multiplier(speed.multiplier());
    }
}

pub(super) fn sync_columns_width_ratio(app: &mut App, tx: &mut Tx) -> bool {
    let ratios = preferences(app).columns_width_ratio.clone();
    app.columns
        .set_width_ratios(ratios.as_slice(), &app.look, tx)
}

pub(crate) fn sync_live_preferences(app: &mut App, tx: &mut Tx) {
    let saved = preferences(app);
    let plugins_enabled = saved.plugins_enabled;
    let ratios = saved.columns_width_ratio.clone();
    app.columns.refresh_mirror_preferences(saved);
    let format = saved.date_format();
    strata_core::util::set_date_format(format.clone());
    app.columns.sync_date_format(format.clone());
    app.icons.sync_date_format(format.clone());
    app.list.sync_date_format(format);
    let columns_resized = app
        .columns
        .set_width_ratios(ratios.as_slice(), &app.look, tx);
    let plugins_toggled = crate::plugins::sync_globally_enabled(app, plugins_enabled, tx);
    let properties = crate::properties::sync_date_format(app);
    if app.list.is_relative_dates() {
        tx.wake_after(Duration::ZERO);
    }
    if crate::preview::sync_preferences(app, tx) || properties || plugins_toggled || columns_resized
    {
        tx.wake_after(Duration::ZERO);
    }
}

pub(crate) fn follow_another_window(app: &mut App, tx: &mut Tx) -> bool {
    let followed = app.window.settings.follow();
    let reload_custom = app.window.settings.take_custom_themes_reload();
    if reload_custom {
        app.window.themes.ensure_custom_watch();
        app.window
            .themes
            .reload_custom(app.window.settings.preferences());
    }
    if !followed && !reload_custom {
        return false;
    }
    tracing::trace!(
        window = app.window.id,
        "followed another window's change of the settings"
    );
    super::live_keys(app);
    follow_look_tx(app, tx);
    sync_live_preferences(app, tx);
    if app.is_preview_window() {
        return true;
    }
    let saved = preferences(app).clone();
    crate::thumbnails::set_worker_limit(saved.thumbnail_workers);
    let _ = app
        .window
        .thumbnails_mut()
        .set_enabled(saved.show_thumbnails);
    app.columns.show_sizes(saved.columns_show_sizes);
    if !app.browser.is_chooser_mode() {
        let width = saved
            .browser_column_width
            .map_or(strata_components::columns::width::STANDARD, |w| w as f32);
        if app.columns.has_default_ratios() {
            app.columns.set_default_width(width);
        } else {
            app.columns.apply_default_width(width, &app.look, tx);
        }
    }
    crate::list::sync_plugin_columns(app);
    sync_folder_sorts(app);
    let sort = strata_desktop::settings::sort_preferences(&saved);
    sync_default_preferences(app, sort);
    sync_preserve_fill_on_removal(app, saved.tenxer_mode);
    sync_freshness(app);
    crate::settings_dialog::sync_update_preferences(app);
    super::refresh_worn(app);
    sync_view_and_grouping(app, tx);
    crate::sidebar::sync_preferences(app, tx);
    crate::filter::sync_preferences(app, tx);
    true
}

pub(super) fn sync_view_and_grouping(app: &mut App, tx: &mut Tx) {
    if let Some(mode) = view_modes::shared(app)
        && view_modes::show(app, &mode, tx)
    {
        return;
    }
    if super::grouping_changed(app) {
        crate::filter::close_for_regroup(app, tx);
        super::regroup(app, tx);
    }
}

pub(crate) fn themes(app: &App) -> &ThemeEngine {
    &app.window.themes
}

#[cfg(any(test, feature = "qa", feature = "rune-tooling"))]
pub(crate) fn set_system_dark(app: &mut App, dark: Option<bool>) {
    app.window.themes.override_system_dark(dark);
    follow_look(app);
}

pub(crate) fn reload_custom_themes(app: &mut App) -> bool {
    let Window {
        themes, settings, ..
    } = &mut app.window;
    themes.reload_custom(settings.preferences())
}

pub(crate) fn adopt_custom_themes(app: &mut App, snapshot: CustomThemeSnapshot) -> bool {
    let Window {
        themes, settings, ..
    } = &mut app.window;
    themes.adopt_custom_themes(settings.preferences(), snapshot)
}

pub(crate) fn adopt_overrides(app: &mut App, snapshot: OverridesSnapshot) -> bool {
    app.window.themes.adopt_overrides(snapshot)
}

#[cfg(test)]
pub(crate) fn reload_overrides(app: &mut App) -> bool {
    app.window.themes.reload_overrides()
}

fn apply_omarchy_adoption(app: &mut App, outcome: OmarchyAdoption) -> bool {
    match outcome {
        OmarchyAdoption::Unchanged => false,
        OmarchyAdoption::Changed => {
            if !app.window.themes.omarchy_available() {
                crate::settings_dialog::on_omarchy_removed(app, false);
            }
            true
        }
        OmarchyAdoption::RemovedWhileFollowing => {
            crate::settings_dialog::on_omarchy_removed(app, true);
            app.window.settings.clear_theme_preview();
            app.window
                .settings
                .change(|prefs| prefs.mode = "theme".to_owned());
            true
        }
    }
}

pub(crate) fn adopt_omarchy(app: &mut App, read: OmarchyRead) -> bool {
    let Window {
        themes, settings, ..
    } = &mut app.window;
    let outcome = themes.adopt_omarchy(settings, read);
    apply_omarchy_adoption(app, outcome)
}

pub(crate) fn adopt_window_radius(app: &mut App, radius: u32) -> bool {
    app.window.themes.adopt_window_radius(radius)
}

#[cfg(test)]
pub(crate) fn reload_omarchy(app: &mut App) -> bool {
    let Window {
        themes, settings, ..
    } = &mut app.window;
    let outcome = themes.reload_omarchy(settings);
    apply_omarchy_adoption(app, outcome)
}

pub(crate) fn language_restart_required(app: &App) -> bool {
    app.window.settings.language_restart_required()
}

pub(super) fn sync_browser_freshness(
    browser: &Rc<Browser>,
    view: Option<&'static View<App>>,
    watch_network_folders: bool,
    power_saver: bool,
) {
    let current = browser.freshness_input();
    browser.set_freshness(FreshnessInput {
        scope: view.map_or(current.scope, |shown| shown.rechecks),
        watch_network_folders,
        power_saver,
        ..current
    });
}

/// Applies `watch_network_folders` and `power_saver` across every tab's browser.
pub(crate) fn sync_freshness(app: &mut App) {
    let watch_network = preferences(app).watch_network_folders;
    let power_saver = app.window.power_saver;
    let shown = shown_view(app);
    sync_browser_freshness(&app.browser, shown, watch_network, power_saver);
    app.window.tabs.for_each_parked(|browser, view| {
        sync_browser_freshness(browser, view, watch_network, power_saver);
    });
}

/// Applies `remember_folder_views` across every tab's browser and resyncs open columns' sorts.
pub(crate) fn sync_folder_sorts(app: &mut App) {
    let saved = preferences(app);
    app.window.folder_views.sync_sorts(&app.browser, saved);
    app.window.tabs.for_each_parked(|browser, _| {
        app.window.folder_views.sync_sorts(browser, saved);
    });
}

/// Applies default sort preferences across every tab's browser.
pub(crate) fn sync_default_preferences(app: &mut App, sort: ViewPreferences) {
    app.browser.apply_default_preferences(sort);
    app.browser.resync_column_sorts();
    app.window.tabs.for_each_parked(|browser, _| {
        browser.apply_default_preferences(sort);
        browser.resync_column_sorts();
    });
}

/// Applies `tenxer_mode` removal-fill preservation across every tab's browser.
pub(crate) fn sync_preserve_fill_on_removal(app: &mut App, enabled: bool) {
    app.browser.set_preserve_fill_on_removal(enabled);
    app.window.tabs.for_each_parked(|browser, _| {
        browser.set_preserve_fill_on_removal(enabled);
    });
}

/// Resyncs open columns' sorts across the active and parked tabs.
pub(crate) fn resync_column_sorts(app: &mut App) {
    app.browser.resync_column_sorts();
    app.window.tabs.for_each_parked(|browser, _| {
        browser.resync_column_sorts();
    });
}

#[cfg(test)]
mod tests;
