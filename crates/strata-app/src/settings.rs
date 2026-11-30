// SPDX-License-Identifier: MIT

use std::{cell::RefCell, io, path::Path, rc::Rc};

use strata_core::model::ViewPreferences;
use strata_desktop::settings::{
    ADOPTED_DEFAULT_KEYS, Commit, FinishedSave, Preferences, RunePreferences, SaveOutcome,
    SaveProblem, Saving, ThemeAvailability, TransparencyPreferences,
    save_notice::{NoticeProblem, SaveSubject, save_notice_summary, save_notice_text},
    store_sort,
};
use strata_fs::services::io_error_detail;
use strata_kit::theme::Theme;

use crate::{
    App,
    slots::{Later, WeakLater},
    theme::ThemePreview,
};

/// A save or startup-read notice waiting to be shown once per failure streak.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PendingSaveNotice {
    pub(crate) title: String,
    pub(crate) summary: String,
    pub(crate) message: String,
}

#[derive(Default)]
struct NoticeStreaks {
    settings_shown: bool,
    folder_views_shown: bool,
    pending: Option<PendingSaveNotice>,
}

struct NoticeFailure<'a> {
    subject: SaveSubject,
    problem: NoticeProblem,
    path: &'a Path,
    error: &'a io::Error,
}

impl NoticeStreaks {
    fn arm(&mut self, subject: SaveSubject) {
        match subject {
            SaveSubject::Settings => self.settings_shown = false,
            SaveSubject::FolderViews => self.folder_views_shown = false,
        }
    }

    fn raise(&mut self, failure: NoticeFailure<'_>) -> bool {
        let shown = match failure.subject {
            SaveSubject::Settings => &mut self.settings_shown,
            SaveSubject::FolderViews => &mut self.folder_views_shown,
        };
        if *shown {
            return false;
        }
        *shown = true;
        let reason = io_error_detail(failure.error);
        let (title, message) =
            save_notice_text(failure.subject, failure.problem, failure.path, &reason);
        self.pending = Some(PendingSaveNotice {
            title,
            summary: save_notice_summary(),
            message,
        });
        true
    }
}

struct Store {
    preferences: Preferences,
    transparency: TransparencyPreferences,
    saving: Saving,
    /// Live preview pushed from any window's custom theme editor.
    theme_preview: Option<ThemePreview>,
    theme_preview_generation: u64,
    /// Bumps whenever a window saves, edits, or deletes a custom theme file.
    custom_themes_version: u64,
    /// Moves with every change any window makes.
    version: u64,
    /// The windows reading the store, each by its [`Saved::id`], to be told of a change.
    windows: Vec<(u64, WeakLater<App>)>,
    /// The id the next window's [`Saved`] takes.
    next: u64,
    /// Forces non-blocking async system appearance startup for this process (e.g. D-Bus service).
    async_system_appearance: bool,
}

impl Store {
    fn tell_others(&mut self, changed_by: u64) {
        self.windows.retain(|(_, later)| later.is_live());
        for (id, later) in &self.windows {
            if *id == changed_by {
                continue;
            }
            if let Some(later) = later.upgrade() {
                later.then(crate::shell::follow_another_window);
            }
        }
        crate::host::queues::wake_pending();
    }
}

/// Lightweight handle allowing a dropped window's theme editor to cancel its own preview.
#[derive(Clone)]
pub(crate) struct ThemePreviewHandle {
    store: Rc<RefCell<Store>>,
    window_id: u64,
}

impl ThemePreviewHandle {
    pub(crate) fn cancel_from(&self, generation: u64) {
        if let Ok(mut store) = self.store.try_borrow_mut()
            && store
                .theme_preview
                .as_ref()
                .is_some_and(|preview| preview.generation == generation)
        {
            store.theme_preview = None;
            store.version += 1;
            store.tell_others(self.window_id);
        }
    }
}

pub(crate) struct Saved {
    store: Rc<RefCell<Store>>,
    /// This window's place among the store's windows.
    id: u64,
    /// The values as of `version`.
    preferences: Preferences,
    transparency: TransparencyPreferences,
    custom_themes_version: u64,
    version: u64,
    later: Option<Later<App>>,
    notices: NoticeStreaks,
}

impl Drop for Saved {
    fn drop(&mut self) {
        if let Ok(mut store) = self.store.try_borrow_mut() {
            store.windows.retain(|(id, _)| *id != self.id);
        }
    }
}

impl Saved {
    pub(crate) fn load() -> Self {
        let (preferences, rune, saving) = strata_desktop::settings::load_rune();
        rust_i18n::set_locale(saving.startup_locale());
        let store = Store {
            preferences: preferences.clone(),
            transparency: rune.transparency,
            saving,
            theme_preview: None,
            theme_preview_generation: 0,
            custom_themes_version: 0,
            version: 0,
            windows: Vec::new(),
            next: 1,
            async_system_appearance: false,
        };
        Self {
            store: Rc::new(RefCell::new(store)),
            id: 0,
            preferences,
            transparency: rune.transparency,
            custom_themes_version: 0,
            version: 0,
            later: None,
            notices: NoticeStreaks::default(),
        }
    }

    /// The same settings for another window of the process, as they are now.
    pub(crate) fn share(&self) -> Self {
        let mut store = self.store.borrow_mut();
        let id = store.next;
        store.next += 1;
        Self {
            store: Rc::clone(&self.store),
            id,
            preferences: store.preferences.clone(),
            transparency: store.transparency,
            custom_themes_version: store.custom_themes_version,
            version: store.version,
            later: None,
            notices: NoticeStreaks::default(),
        }
    }

    pub(crate) fn report_to(&mut self, later: Later<App>) {
        let mut store = self.store.borrow_mut();
        store.windows.retain(|(id, _)| *id != self.id);
        store.windows.push((self.id, later.downgrade()));
        self.later = Some(later);
    }

    /// Marks this process's shared settings so system appearance discovery stays non-blocking.
    pub(crate) fn set_async_system_appearance(&self) {
        self.store.borrow_mut().async_system_appearance = true;
    }

    /// Returns the process-shared system appearance monitor and a guard keeping `later` registered.
    pub(crate) fn system_appearance(
        &self,
        later: WeakLater<App>,
        async_only: bool,
    ) -> (
        crate::theme::SystemAppearance,
        crate::theme::SystemAppearanceGuard,
    ) {
        let async_only = async_only || self.store.borrow().async_system_appearance;
        let startup = crate::theme::SystemAppearanceStartup::from_saved_mode(
            &self.preferences.mode,
            async_only,
        );
        let appearance = crate::theme::SystemAppearance::load(startup);
        let guard = appearance.listen(later);
        (appearance, guard)
    }

    pub(crate) fn preferences(&self) -> &Preferences {
        &self.preferences
    }

    /// Current process-wide `(check_for_updates, release_channel)` from the shared store,
    /// without advancing this window's `follow()` version.
    pub(crate) fn live_update_preferences(&self) -> (bool, strata_desktop::services::Channel) {
        let store = self.store.borrow();
        (
            store.preferences.check_for_updates,
            store.preferences.release_channel(),
        )
    }

    /// Whether the process-wide shared preferences are currently in `"omarchy"` mode,
    /// without advancing this window's `follow()` version.
    pub(crate) fn live_mode_is_omarchy(&self) -> bool {
        self.store.borrow().preferences.mode == "omarchy"
    }

    pub(crate) fn transparency(&self) -> TransparencyPreferences {
        self.transparency
    }

    pub(crate) fn theme_preview(&self) -> Option<Theme> {
        self.store
            .borrow()
            .theme_preview
            .as_ref()
            .map(|preview| preview.theme.clone())
    }

    pub(crate) fn preview_handle(&self) -> ThemePreviewHandle {
        ThemePreviewHandle {
            store: Rc::clone(&self.store),
            window_id: self.id,
        }
    }

    /// Starts or updates the process-wide theme preview and notifies other open windows.
    pub(crate) fn set_theme_preview(&mut self, theme: Theme) -> u64 {
        let mut store = self.store.borrow_mut();
        store.theme_preview_generation = store.theme_preview_generation.wrapping_add(1);
        let generation = store.theme_preview_generation;
        store.theme_preview = Some(ThemePreview { generation, theme });
        store.version += 1;
        self.version = store.version;
        store.tell_others(self.id);
        generation
    }

    /// Clears any active process-wide theme preview and notifies other open windows.
    pub(crate) fn clear_theme_preview(&mut self) -> bool {
        let mut store = self.store.borrow_mut();
        if store.theme_preview.take().is_none() {
            return false;
        }
        store.version += 1;
        self.version = store.version;
        store.tell_others(self.id);
        true
    }

    /// Cancels the process-wide preview only if no newer preview has replaced `generation`.
    pub(crate) fn cancel_theme_preview_from(&mut self, generation: u64) -> bool {
        let mut store = self.store.borrow_mut();
        if !store
            .theme_preview
            .as_ref()
            .is_some_and(|preview| preview.generation == generation)
        {
            return false;
        }
        store.theme_preview = None;
        store.version += 1;
        self.version = store.version;
        store.tell_others(self.id);
        true
    }

    #[cfg(test)]
    pub(crate) fn is_theme_previewing(&self) -> bool {
        self.store.borrow().theme_preview.is_some()
    }

    /// Notifies other open windows to reload custom themes from disk immediately.
    pub(crate) fn notify_custom_themes_changed(&mut self) {
        let mut store = self.store.borrow_mut();
        store.custom_themes_version += 1;
        self.custom_themes_version = store.custom_themes_version;
        store.version += 1;
        self.version = store.version;
        store.tell_others(self.id);
    }

    pub(crate) fn take_custom_themes_reload(&mut self) -> bool {
        let store = self.store.borrow();
        if store.custom_themes_version == self.custom_themes_version {
            return false;
        }
        self.custom_themes_version = store.custom_themes_version;
        true
    }

    pub(crate) fn change_transparency(
        &mut self,
        change: impl FnOnce(&mut TransparencyPreferences),
    ) {
        self.follow();
        change(&mut self.transparency);
        self.transparency.normalize();
        self.commit();
    }

    /// How many windows the store would tell of a change, this one among them.
    #[cfg(test)]
    pub(crate) fn windows_told(&self) -> usize {
        let store = self.store.borrow();
        store
            .windows
            .iter()
            .filter(|(_, later)| later.is_live())
            .count()
    }

    pub(crate) fn follow(&mut self) -> bool {
        let store = self.store.borrow();
        if store.version == self.version {
            return false;
        }
        self.preferences = store.preferences.clone();
        self.transparency = store.transparency;
        self.version = store.version;
        true
    }

    /// Puts this window's values into the store, as the process's from now on.
    fn publish(&mut self, store: &mut Store) {
        store.preferences = self.preferences.clone();
        store.transparency = self.transparency;
        store.version += 1;
        self.version = store.version;
    }

    /// Puts this window's values into the store when they differ from the process's.
    fn publish_changed(&mut self, store: &mut Store) {
        if store.preferences != self.preferences || store.transparency != self.transparency {
            self.publish(store);
        }
    }

    pub(crate) fn language_restart_required(&self) -> bool {
        self.preferences.language.locale() != self.store.borrow().saving.startup_locale()
    }

    pub(crate) fn can_adopt_defaults(&self) -> bool {
        self.store.borrow().saving.load_failure().is_none()
    }

    /// Repairs loaded theme and mode choices at startup without counting a user change.
    pub(crate) fn normalize_themes(
        &mut self,
        theme_is_known: impl Fn(&str) -> bool,
        available: ThemeAvailability,
    ) {
        self.follow();
        self.preferences
            .normalize_theme_selection(theme_is_known, available);
        let shared = Rc::clone(&self.store);
        let store = &mut *shared.borrow_mut();
        if store.preferences != self.preferences {
            self.publish(store);
            store.tell_others(self.id);
        }
        store.saving.rebase(&self.preferences);
    }

    pub(crate) fn adopt_defaults_from_disk(&mut self, saved: Preferences) -> bool {
        self.follow();
        let shared = Rc::clone(&self.store);
        let store = &mut *shared.borrow_mut();
        if store.saving.load_failure().is_some()
            || ADOPTED_DEFAULT_KEYS
                .iter()
                .any(|key| store.saving.setting_unsaved(key))
        {
            return false;
        }
        if !self.preferences.adopt_defaults(saved) {
            return false;
        }
        self.publish(store);
        store
            .saving
            .record_adopted(&self.preferences, &ADOPTED_DEFAULT_KEYS);
        store.tell_others(self.id);
        true
    }

    pub(crate) fn take_notice(&mut self) -> Option<PendingSaveNotice> {
        self.notices.pending.take()
    }

    pub(crate) fn folder_views_saved(&mut self) {
        self.notices.arm(SaveSubject::FolderViews);
    }

    pub(crate) fn report_folder_views_problem(
        &mut self,
        problem: NoticeProblem,
        path: &Path,
        error: &io::Error,
    ) -> bool {
        self.notices.raise(NoticeFailure {
            subject: SaveSubject::FolderViews,
            problem,
            path,
            error,
        })
    }

    pub(crate) fn store_view(&mut self, view: ViewPreferences) {
        self.change(|preferences| {
            preferences.show_hidden = view.show_hidden;
            preferences.folders_first = view.folders_first;
            store_sort(preferences, view.sort_options());
        });
    }

    pub(crate) fn mutate(&mut self, change: impl FnOnce(&mut Preferences) -> bool) -> bool {
        self.follow();
        let changed = change(&mut self.preferences);
        if changed {
            let shared = Rc::clone(&self.store);
            self.publish(&mut shared.borrow_mut());
        }
        changed
    }

    pub(crate) fn mutate_in_place<R>(&mut self, change: impl FnOnce(&mut Preferences) -> R) -> R {
        self.follow();
        let result = change(&mut self.preferences);
        let shared = Rc::clone(&self.store);
        self.publish_changed(&mut shared.borrow_mut());
        result
    }

    pub(crate) fn commit(&mut self) {
        let shared = Rc::clone(&self.store);
        let store = &mut *shared.borrow_mut();
        self.publish_changed(store);
        store.tell_others(self.id);
        let Commit { save, problem, .. } = store.saving.commit_rune(
            &self.preferences,
            RunePreferences {
                transparency: self.transparency,
            },
        );
        match problem {
            Some(SaveProblem::UnreadableAtStartup { path }) => {
                if let Some(error) = store.saving.load_failure() {
                    self.notices.raise(NoticeFailure {
                        subject: SaveSubject::Settings,
                        problem: NoticeProblem::UnreadableAtStartup,
                        path: &path,
                        error,
                    });
                }
            }
            Some(SaveProblem::Snapshot { path, error }) => {
                tracing::warn!(%error, path = %path.display(), "unable to save the settings");
                self.notices.raise(NoticeFailure {
                    subject: SaveSubject::Settings,
                    problem: NoticeProblem::WriteFailed,
                    path: &path,
                    error: &error,
                });
            }
            None => {}
        }
        let Some(save) = save else {
            return;
        };
        let later = self.later.clone();
        glib::MainContext::default().spawn_local(async move {
            let finished = save.finished().await;
            if let Some(later) = later {
                later.then(move |app: &mut App, _| crate::shell::saved(app).saved(finished));
            }
        });
    }

    pub(crate) fn change(&mut self, change: impl FnOnce(&mut Preferences)) {
        self.follow();
        let was_restore_tabs = self.preferences.restore_tabs;
        change(&mut self.preferences);
        if was_restore_tabs && !self.preferences.restore_tabs {
            strata_desktop::tabs_session::remove();
        }
        self.commit();
    }

    fn saved(&mut self, finished: FinishedSave) -> bool {
        let outcome = self.store.borrow_mut().saving.saved(finished);
        match outcome {
            SaveOutcome::Saved => {
                self.notices.arm(SaveSubject::Settings);
                false
            }
            SaveOutcome::Failed { path, error } => {
                tracing::warn!(%error, path = %path.display(), "unable to save the settings");
                self.notices.raise(NoticeFailure {
                    subject: SaveSubject::Settings,
                    problem: NoticeProblem::WriteFailed,
                    path: &path,
                    error: &error,
                })
            }
            SaveOutcome::Superseded => false,
        }
    }
}

#[cfg(test)]
mod tests;
