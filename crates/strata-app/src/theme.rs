// SPDX-License-Identifier: MIT

use std::path::PathBuf;

use rune::Tx;
use strata_core::storage;
use strata_desktop::settings::{
    CornerRoundness, FileIconColors, Preferences, ThemeAvailability, TransparencyPreferences,
    settings_path,
};
use strata_kit::{
    fonts::FAMILIES,
    icons::{catppuccin, lucide},
    look::{Look, LookParams},
    overrides::Overrides,
    theme::{Colors, Library, Source, Theme, switch},
    transparency::TransparencyParams,
};

use crate::{App, interface_font, settings::Saved, slots::Later};

mod corners;
pub(crate) mod custom;
mod omarchy;
mod overrides;
mod system_appearance;
mod watch;

use corners::WindowCorners;
pub(crate) use omarchy::OmarchyRead;
use omarchy::{
    OmarchyState, OmarchyWatcher, omarchy_state_dir, omarchy_theme_of, read_omarchy_snapshot,
};
use overrides::OverridesWatcher;
pub(crate) use overrides::{OverridesSnapshot, schedule_legacy_stylesheet_notice};
#[cfg(test)]
pub(crate) use system_appearance::ColorScheme;
pub(crate) use system_appearance::{
    StartupMode as SystemAppearanceStartup, SystemAppearance, SystemAppearanceGuard,
};
pub(crate) use watch::CustomThemeSnapshot;
use watch::CustomThemeWatcher;

#[cfg(test)]
mod tests;

/// A temporary theme previewed across open windows from the custom theme editor.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ThemePreview {
    pub(crate) generation: u64,
    pub(crate) theme: Theme,
}

/// `(dark, light)` bundled theme families paired under Follow system light/dark mode.
const SYSTEM_THEME_PAIRS: &[(&str, &str)] = &[
    ("atelier-cave", "atelier-cave-light"),
    ("atelier-dune", "atelier-dune-light"),
    ("atelier-forest", "atelier-forest-light"),
    ("atelier-heath", "atelier-heath-light"),
    ("atelier-lakeside", "atelier-lakeside-light"),
    ("atelier-seaside", "atelier-seaside-light"),
    ("ayu-dark", "ayu-light"),
    ("catppuccin-mocha", "catppuccin-latte"),
    ("classic-dark", "classic-light"),
    ("everforest-dark-hard", "everforest-light-hard"),
    ("everforest-dark-soft", "everforest-light-medium"),
    ("flexoki-dark", "flexoki-light"),
    ("github-dark", "github"),
    ("github-dark-high-contrast", "github-light-high-contrast"),
    ("google-dark", "google-light"),
    ("grayscale-dark", "grayscale-light"),
    ("gruvbox-dark-hard", "gruvbox-light-hard"),
    (
        "gruvbox-material-dark-medium",
        "gruvbox-material-light-medium",
    ),
    ("horizon-dark", "horizon-light"),
    ("material-darker", "material-lighter"),
    ("neovim-dark", "neovim-light"),
    ("nord", "nord-light"),
    ("onedark-dark", "one-light"),
    ("oxocarbon-dark", "oxocarbon-light"),
    ("papercolor-dark", "papercolor-light"),
    ("rose-pine", "rose-pine-dawn"),
    ("solarized-dark", "solarized-light"),
    ("tomorrow-night", "tomorrow"),
];

/// Outcome of applying an [`OmarchyRead`] snapshot to [`ThemeEngine`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum OmarchyAdoption {
    /// No visible or preference state changed.
    Unchanged,
    /// Omarchy palette or availability changed; callers should update Look / UI.
    Changed,
    /// Omarchy disappeared while `mode == "omarchy"`; callers should clear editor preview
    /// tracking, clear shared preview, persist `mode = "theme"`, and update Look / UI.
    RemovedWhileFollowing,
}

/// Where the window's corner roundness comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RoundnessSource {
    /// The user's own `corner_roundness`.
    Saved,
    /// The corner radius Hyprland gives windows, while following Omarchy.
    Omarchy,
    /// The user's choice for the current Omarchy theme only.
    ThemeOverride,
}

/// Holds the loaded theme catalog, user overrides, Omarchy state, and desktop light/dark monitor
/// for the window.
pub(crate) struct ThemeEngine {
    library: Library,
    omarchy: Option<OmarchyState>,
    corners: WindowCorners,
    overrides: Overrides,
    overrides_read_failed: bool,
    system: SystemAppearance,
    #[cfg(any(test, feature = "qa", feature = "rune-tooling"))]
    system_dark_override: Option<bool>,
    #[cfg(any(test, feature = "qa"))]
    animations_override: Option<bool>,
    _system_guard: SystemAppearanceGuard,
    custom_watch: CustomThemeWatcher,
    _omarchy_watch: OmarchyWatcher,
    _overrides_watch: OverridesWatcher,
}

/// Default desktop text-scaling factor when no desktop preference or preset is active.
pub(crate) const DEFAULT_TEXT_SCALE: f32 = 1.0;
const RUNE_TEXT_SCALE_MIN: f32 = 0.25;
const RUNE_TEXT_SCALE_MAX: f32 = 5.0;

/// Normalizes a desktop text-scaling factor, falling back to `1.0` for non-positive or non-finite values.
pub(crate) fn sanitize_text_scale(scale: f32) -> f32 {
    if scale.is_finite() && scale > 0.0 {
        scale
    } else {
        DEFAULT_TEXT_SCALE
    }
}

/// Parses an optional `RUNE_TEXT_SCALE` preset with Rune's `0.25..=5.0` clamp so single-frame
/// headless captures start at the right scale before the first `shell::view` run.
pub(crate) fn parse_text_scale_preset(raw: &str) -> Option<f32> {
    let parsed = raw.trim().parse::<f32>().ok()?;
    (parsed.is_finite() && parsed > 0.0)
        .then(|| parsed.clamp(RUNE_TEXT_SCALE_MIN, RUNE_TEXT_SCALE_MAX))
}

pub(crate) fn initial_text_scale() -> f32 {
    std::env::var("RUNE_TEXT_SCALE")
        .ok()
        .as_deref()
        .and_then(parse_text_scale_preset)
        .unwrap_or(DEFAULT_TEXT_SCALE)
}

/// Live window state combined with saved preferences when resolving a [`Look`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct LookContext<'a> {
    pub(crate) transparency: TransparencyPreferences,
    pub(crate) animations_allowed: bool,
    pub(crate) system_reduced_motion: bool,
    pub(crate) window_active: bool,
    pub(crate) text_scale: f32,
    pub(crate) preview: Option<&'a Theme>,
}

impl ThemeEngine {
    pub(crate) fn load(settings: &mut Saved, later: Later<App>, async_only: bool) -> Self {
        let config_dir = storage::config_directory();
        let overrides_file = config_dir.join(overrides::OVERRIDES_FILE);
        let overrides_snapshot = overrides::read_overrides(&overrides_file);
        overrides::emit_warnings(&overrides_snapshot);
        let overrides_read_failed = overrides_snapshot.read_error.is_some();
        let overrides = overrides_snapshot.overrides;

        let directory = themes_directory();
        let snapshot = watch::read_custom_themes_in(&directory);
        watch::emit_warnings(&snapshot.warnings);
        let library = Library::new(snapshot.themes);
        let omarchy_dir = omarchy_state_dir();
        let home_dir = crate::launch::home_directory();
        let omarchy_snapshot = read_omarchy_snapshot(&omarchy_dir, &home_dir);
        let mut omarchy = match omarchy_snapshot.read {
            OmarchyRead::Present(state) => Some(state),
            OmarchyRead::TransientInvalid | OmarchyRead::Removed => None,
        };
        if let Some(state) = &mut omarchy {
            state.slug =
                settings.mutate_in_place(|prefs| prefs.migrate_active_omarchy_theme(&state.slug));
        }
        let mut corners = WindowCorners::new(later.downgrade());
        if omarchy.is_some() {
            corners.follow_at_startup();
        }
        let available = ThemeAvailability {
            omarchy: omarchy.is_some(),
            settings_file_exists: settings_path().exists(),
        };
        settings.normalize_themes(|id| library.get(id).is_some(), available);
        let (system, system_guard) = settings.system_appearance(later.downgrade(), async_only);
        let custom_watch = CustomThemeWatcher::new(directory, later.downgrade());
        let omarchy_watch = OmarchyWatcher::new(
            omarchy_dir,
            home_dir,
            omarchy_snapshot.targets,
            later.downgrade(),
        );
        let overrides_watch = OverridesWatcher::new(overrides_file, later.downgrade());
        Self {
            library,
            omarchy,
            corners,
            overrides,
            overrides_read_failed,
            system,
            #[cfg(any(test, feature = "qa", feature = "rune-tooling"))]
            system_dark_override: None,
            #[cfg(any(test, feature = "qa"))]
            animations_override: None,
            _system_guard: system_guard,
            custom_watch,
            _omarchy_watch: omarchy_watch,
            _overrides_watch: overrides_watch,
        }
    }

    pub(crate) fn library(&self) -> &Library {
        &self.library
    }

    pub(crate) fn custom_theme(&self, id: &str) -> Option<&Theme> {
        self.library
            .get(id)
            .filter(|theme| theme.source == Source::Custom)
    }

    pub(crate) fn starter_colors(&self, saved: &Preferences) -> Colors {
        custom::starter_colors(&self.resolved_theme(saved))
    }

    /// Re-arms the custom themes directory watch once the directory exists on disk.
    pub(crate) fn ensure_custom_watch(&mut self) {
        self.custom_watch.ensure_folder_watch();
    }

    #[cfg(test)]
    pub(crate) fn custom_reload_count(&self) -> usize {
        self.custom_watch.reload_count()
    }

    #[cfg(test)]
    pub(crate) fn has_pending_custom_refresh(&self) -> bool {
        self.custom_watch.has_pending_refresh()
    }

    #[cfg(test)]
    pub(crate) fn has_custom_folder_watch(&self) -> bool {
        self.custom_watch.has_folder_watch()
    }

    #[cfg(test)]
    pub(crate) fn has_custom_ancestor_watch(&self) -> bool {
        self.custom_watch.has_ancestor_watch()
    }

    #[cfg(test)]
    pub(crate) fn is_custom_ancestor_watch_live(&self) -> bool {
        self.custom_watch.is_ancestor_watch_live()
    }

    #[cfg(test)]
    pub(crate) fn watched_linked_directories(&self) -> Vec<PathBuf> {
        self.custom_watch.watched_linked_directories()
    }

    #[cfg(test)]
    pub(crate) fn omarchy_reload_count(&self) -> usize {
        self._omarchy_watch.reload_count()
    }

    #[cfg(test)]
    pub(crate) fn has_pending_omarchy_refresh(&self) -> bool {
        self._omarchy_watch.has_pending_refresh()
    }

    #[cfg(test)]
    pub(crate) fn watched_omarchy_directories(&self) -> Vec<PathBuf> {
        self._omarchy_watch.watched_directories()
    }

    #[cfg(test)]
    pub(crate) fn watched_omarchy_theme_directory(&self) -> Option<PathBuf> {
        self._omarchy_watch.watched_theme_directory()
    }

    #[cfg(test)]
    pub(crate) fn all_omarchy_watches_live(&self) -> bool {
        self._omarchy_watch.all_watches_live()
    }

    #[cfg(test)]
    pub(crate) fn overrides(&self) -> &Overrides {
        &self.overrides
    }

    #[cfg(test)]
    pub(crate) fn overrides_reload_count(&self) -> usize {
        self._overrides_watch.reload_count()
    }

    #[cfg(test)]
    pub(crate) fn has_pending_overrides_refresh(&self) -> bool {
        self._overrides_watch.has_pending_refresh()
    }

    #[cfg(test)]
    pub(crate) fn has_overrides_folder_watch(&self) -> bool {
        self._overrides_watch.has_folder_watch()
    }

    #[cfg(test)]
    pub(crate) fn is_overrides_folder_watch_live(&self) -> bool {
        self._overrides_watch.is_folder_watch_live()
    }

    #[cfg(test)]
    pub(crate) fn has_overrides_ancestor_watch(&self) -> bool {
        self._overrides_watch.has_ancestor_watch()
    }

    #[cfg(test)]
    pub(crate) fn is_overrides_ancestor_watch_live(&self) -> bool {
        self._overrides_watch.is_ancestor_watch_live()
    }

    #[cfg(test)]
    pub(crate) fn watched_overrides_linked_directories(&self) -> Vec<PathBuf> {
        self._overrides_watch.watched_linked_directories()
    }

    #[cfg(test)]
    pub(crate) fn all_overrides_linked_watches_live(&self) -> bool {
        self._overrides_watch.all_linked_watches_live()
    }

    pub(crate) fn system_available(&self) -> bool {
        self.system.is_available()
    }

    #[cfg(test)]
    pub(crate) fn system_appearance(&self) -> &SystemAppearance {
        &self.system
    }

    pub(crate) fn omarchy_available(&self) -> bool {
        self.omarchy.is_some()
    }

    pub(crate) fn active_omarchy_slug(&self) -> Option<&str> {
        self.omarchy.as_ref().map(|state| state.slug.as_str())
    }

    /// Overrides the detected light/dark polarity for headless/QA environment control.
    #[cfg(any(test, feature = "qa", feature = "rune-tooling"))]
    pub(crate) fn override_system_dark(&mut self, dark: Option<bool>) {
        self.system_dark_override = dark;
    }

    /// Overrides the combined host, desktop, and `saved.reduce_motion` animation gate for QA `env`.
    #[cfg(any(test, feature = "qa"))]
    pub(crate) fn override_animations(&mut self, animations: Option<bool>) {
        self.animations_override = animations;
    }

    fn system_dark_override(&self) -> Option<bool> {
        #[cfg(any(test, feature = "qa", feature = "rune-tooling"))]
        {
            self.system_dark_override
        }
        #[cfg(not(any(test, feature = "qa", feature = "rune-tooling")))]
        {
            None
        }
    }

    fn animations_override(&self) -> Option<bool> {
        #[cfg(any(test, feature = "qa"))]
        {
            self.animations_override
        }
        #[cfg(not(any(test, feature = "qa")))]
        {
            None
        }
    }

    fn followed_omarchy(&self, saved: &Preferences) -> Option<&OmarchyState> {
        if self.system_dark_override().is_some() || saved.mode != "omarchy" {
            return None;
        }
        self.omarchy.as_ref()
    }

    /// The Omarchy theme whose corners the roundness setting edits, while following Omarchy.
    pub(crate) fn followed_omarchy_slug(&self, saved: &Preferences) -> Option<&str> {
        self.followed_omarchy(saved)
            .map(|state| state.slug.as_str())
    }

    /// The corner roundness in effect, and where it comes from.
    pub(crate) fn corner_roundness(
        &self,
        saved: &Preferences,
    ) -> (CornerRoundness, RoundnessSource) {
        if let Some(slug) = self.followed_omarchy_slug(saved) {
            if let Some(kept) = saved.omarchy_corner_roundness.get(slug) {
                return (*kept, RoundnessSource::ThemeOverride);
            }
            if let Some(matched) = self.corners.roundness() {
                return (matched, RoundnessSource::Omarchy);
            }
        }
        (saved.corner_roundness, RoundnessSource::Saved)
    }

    /// Takes Hyprland's new corner radius, and tells whether it differs from the last one.
    pub(crate) fn adopt_window_radius(&mut self, radius: u32) -> bool {
        self.corners.adopt(radius)
    }

    fn omarchy_theme(&self, saved: &Preferences) -> Option<Theme> {
        let state = self.followed_omarchy(saved)?;
        omarchy_theme_of(state, saved.omarchy_variant(Some(&state.slug)))
    }

    pub(crate) fn resolved_theme(&self, saved: &Preferences) -> Theme {
        if let Some(dark) = self.system_dark_override() {
            let paired = paired_theme_id(&saved.theme, dark);
            let theme = self.library.resolve(Some(paired));
            if theme.dark_background() == dark {
                return theme.clone();
            }
            let fallback = if dark {
                "classic-dark"
            } else {
                "classic-light"
            };
            return self.library.resolve(Some(fallback)).clone();
        }
        if let Some(theme) = self.omarchy_theme(saved) {
            return theme;
        }
        let selected = if saved.mode == "system"
            && let Some(dark) = self.system.prefers_dark()
        {
            paired_theme_id(&saved.theme, dark)
        } else {
            saved.theme.as_str()
        };
        self.library.resolve(Some(selected)).clone()
    }

    pub(crate) fn build_look(&self, saved: &Preferences, ctx: LookContext<'_>) -> Look {
        let theme = self
            .omarchy_theme(saved)
            .or_else(|| ctx.preview.cloned())
            .unwrap_or_else(|| self.resolved_theme(saved));
        let dark_bg = theme.dark_background();
        let text_size = u16::try_from(saved.text_size.root_font_px()).unwrap_or(u16::MAX);
        let roundness = u16::try_from(self.corner_roundness(saved).0.percent()).unwrap_or(u16::MAX);
        let t = ctx.transparency.normalized();
        let transparency = TransparencyParams {
            enabled: t.enabled,
            background_percent: u8::try_from(t.background_transparency).unwrap_or(100),
            raised_percent: u8::try_from(t.raised_surface_transparency).unwrap_or(100),
            frosted_glass: t.frosted_glass,
            #[expect(
                clippy::cast_possible_truncation,
                reason = "clamped 0.0..=2.0 multiplier fits f32 cleanly"
            )]
            unfocused_multiplier: t.unfocused_multiplier as f32,
            window_active: ctx.window_active,
        };
        let desktop_animations = !ctx.system_reduced_motion && self.system.animations_enabled();
        let params = LookParams {
            roundness,
            frame_density: crate::appearance::density::FRAME.saved(saved),
            content_density: crate::appearance::density::CONTENT.saved(saved),
            text_size,
            text_scale: sanitize_text_scale(ctx.text_scale),
            font: saved
                .interface_font
                .clone()
                .filter(|family| interface_font::usable(family)),
            font_weight: saved.interface_font_weight.get(),
            element_glow: saved.element_glow,
            animations: self
                .animations_override()
                .unwrap_or(ctx.animations_allowed && desktop_animations && !saved.reduce_motion),
            transparency,
            ..LookParams::default()
        };
        let mut look = theme.look().with_params(&params);
        if saved.scrollbar_expand_on_hover {
            let hover_width = u16::try_from(saved.scrollbar_hover_width.get()).unwrap_or(u16::MAX);
            look.slots.scroll.hover_width = Some(f32::from(hover_width));
        }
        look.icons = match saved.file_icon_colors {
            FileIconColors::Brand => catppuccin::for_background(dark_bg),
            FileIconColors::Theme => lucide::SET,
        };
        self.overrides.apply(&mut look);
        look
    }

    pub(crate) fn apply(&self, look: &mut Look, saved: &Preferences, ctx: LookContext<'_>) {
        *look = self.build_look(saved, ctx);
    }

    pub(crate) fn apply_tx(&self, look: &mut Look, next: Look, tx: &mut Tx) {
        if next.font != look.font {
            match &next.font {
                Some(families) => tx.set_font_families(families.ui.clone(), families.mono.clone()),
                None => tx.set_font_families(FAMILIES.0, FAMILIES.1),
            }
        }
        switch(look, next, tx);
    }

    pub(crate) fn reload_custom(&mut self, saved: &Preferences) -> bool {
        let directory = themes_directory();
        let snapshot = watch::read_custom_themes_in(&directory);
        self.custom_watch
            .sync_linked_targets(watch::linked_theme_targets(&directory));
        self.adopt_custom_themes(saved, snapshot)
    }

    pub(crate) fn adopt_custom_themes(
        &mut self,
        saved: &Preferences,
        mut snapshot: CustomThemeSnapshot,
    ) -> bool {
        watch::emit_warnings(&snapshot.warnings);
        for id in self.retained_theme_ids(saved) {
            if !snapshot.themes.iter().any(|theme| theme.id == id)
                && snapshot.present_ids.contains(id)
                && let Some(previous) = self.custom_theme(id).cloned()
            {
                snapshot.themes.push(previous);
            }
        }
        let next = Library::new(snapshot.themes);
        if next.themes() == self.library.themes() {
            return false;
        }
        self.library = next;
        true
    }

    fn retained_theme_ids<'a>(&self, saved: &'a Preferences) -> [&'a str; 2] {
        let selected = saved.theme.as_str();
        let effective = self
            .effective_system_dark(saved)
            .map_or(selected, |dark| paired_theme_id(selected, dark));
        [selected, effective]
    }

    fn effective_system_dark(&self, saved: &Preferences) -> Option<bool> {
        self.system_dark_override().or_else(|| {
            (saved.mode == "system")
                .then(|| self.system.prefers_dark())
                .flatten()
        })
    }

    #[cfg(test)]
    pub(crate) fn reload_overrides(&mut self) -> bool {
        let path = overrides::overrides_path();
        let snapshot = overrides::read_overrides(&path);
        self._overrides_watch
            .sync_linked_targets(overrides::resolve_link_targets(&path));
        self.adopt_overrides(snapshot)
    }

    pub(crate) fn adopt_overrides(&mut self, snapshot: OverridesSnapshot) -> bool {
        let read_failed = snapshot.read_error.is_some();
        if snapshot.overrides == self.overrides && read_failed == self.overrides_read_failed {
            return false;
        }
        overrides::emit_warnings(&snapshot);
        self.overrides_read_failed = read_failed;
        if snapshot.overrides == self.overrides {
            return false;
        }
        self.overrides = snapshot.overrides;
        true
    }

    #[cfg(test)]
    pub(crate) fn reload_omarchy(&mut self, settings: &mut Saved) -> OmarchyAdoption {
        let snapshot =
            read_omarchy_snapshot(&omarchy_state_dir(), &crate::launch::home_directory());
        self._omarchy_watch.sync_watches(snapshot.targets);
        self.adopt_omarchy(settings, snapshot.read)
    }

    pub(crate) fn adopt_omarchy(
        &mut self,
        settings: &mut Saved,
        read: OmarchyRead,
    ) -> OmarchyAdoption {
        match read {
            OmarchyRead::Present(mut state) => {
                // Any edit first takes in other windows' changes, which would then never redraw
                // this window.
                if settings.preferences().legacy_omarchy_variant.is_some() {
                    state.slug = settings
                        .mutate_in_place(|prefs| prefs.migrate_active_omarchy_theme(&state.slug));
                }
                if self.omarchy.as_ref() == Some(&state) {
                    return OmarchyAdoption::Unchanged;
                }
                self.omarchy = Some(state);
                self.corners.follow();
                OmarchyAdoption::Changed
            }
            OmarchyRead::TransientInvalid => OmarchyAdoption::Unchanged,
            OmarchyRead::Removed => {
                let was_available = self.omarchy.take().is_some();
                if settings.live_mode_is_omarchy() {
                    return OmarchyAdoption::RemovedWhileFollowing;
                }
                if was_available {
                    OmarchyAdoption::Changed
                } else {
                    OmarchyAdoption::Unchanged
                }
            }
        }
    }
}

pub(crate) fn themes_directory() -> PathBuf {
    storage::config_directory().join("themes")
}

fn paired_theme_id(id: &str, dark: bool) -> &str {
    for &(dark_id, light_id) in SYSTEM_THEME_PAIRS {
        if id == dark_id || id == light_id {
            return if dark { dark_id } else { light_id };
        }
    }
    id
}
