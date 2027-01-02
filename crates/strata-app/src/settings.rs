// SPDX-License-Identifier: MIT

use std::{cell::RefCell, io, path::Path, rc::Rc};

use rune::Tx;
use strata_core::model::ViewPreferences;
use strata_desktop::settings::{
    ADOPTED_DEFAULT_KEYS, Commit, ExternalReload, FinishedSave, Preferences, RunePreferences,
    SaveOutcome, SaveProblem, Saving, ThemeAvailability, TransparencyPreferences,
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

impl PendingSaveNotice {
    fn from_failure(failure: &NoticeFailure<'_>) -> Self {
        let reason = io_error_detail(failure.error);
        let (title, message) =
            save_notice_text(failure.subject, failure.problem, failure.path, &reason);
        Self {
            title,
            summary: save_notice_summary(),
            message,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Streak {
    #[default]
    Armed,
    /// A notice is queued for a window's next turn and has not opened yet.
    Pending(u64),
    Shown,
}

#[derive(Default)]
struct NoticeStreaks {
    settings: Streak,
    folder_views: Streak,
    next_generation: u64,
}

struct NoticeFailure<'a> {
    subject: SaveSubject,
    problem: NoticeProblem,
    path: &'a Path,
    error: &'a io::Error,
}

impl NoticeStreaks {
    fn streak(&self, subject: SaveSubject) -> Streak {
        match subject {
            SaveSubject::Settings => self.settings,
            SaveSubject::FolderViews => self.folder_views,
        }
    }

    fn streak_mut(&mut self, subject: SaveSubject) -> &mut Streak {
        match subject {
            SaveSubject::Settings => &mut self.settings,
            SaveSubject::FolderViews => &mut self.folder_views,
        }
    }

    fn arm(&mut self, subject: SaveSubject) {
        *self.streak_mut(subject) = Streak::Armed;
    }

    fn begin_pending(&mut self, subject: SaveSubject) -> u64 {
        self.next_generation = self.next_generation.wrapping_add(1);
        let generation = self.next_generation;
        *self.streak_mut(subject) = Streak::Pending(generation);
        generation
    }

    fn complete(&mut self, subject: SaveSubject, generation: u64, can_show: bool) -> bool {
        let streak = self.streak_mut(subject);
        if *streak != Streak::Pending(generation) {
            return false;
        }
        *streak = if can_show {
            Streak::Shown
        } else {
            Streak::Armed
        };
        can_show
    }

    fn cancel_pending(&mut self, subject: SaveSubject, generation: u64) {
        let streak = self.streak_mut(subject);
        if *streak == Streak::Pending(generation) {
            *streak = Streak::Armed;
        }
    }
}

struct StoreWindow {
    id: u64,
    later: WeakLater<App>,
    is_chooser: bool,
    active: bool,
    on_screen: bool,
}

impl StoreWindow {
    fn can_show_notice(&self) -> bool {
        !self.is_chooser && self.on_screen && self.active && self.later.is_live()
    }
}

struct QueuedNotice {
    target: Later<App>,
    subject: SaveSubject,
    generation: u64,
    notice: PendingSaveNotice,
}

/// Re-arms a pending streak if the target window drops before running its queued delivery.
struct PendingNoticeGuard {
    store: Rc<RefCell<Store>>,
    subject: SaveSubject,
    generation: u64,
    completed: bool,
}

impl PendingNoticeGuard {
    fn complete(&mut self, can_show: bool) -> bool {
        self.completed = true;
        self.store
            .borrow_mut()
            .notices
            .complete(self.subject, self.generation, can_show)
    }
}

impl Drop for PendingNoticeGuard {
    fn drop(&mut self) {
        if !self.completed
            && let Ok(mut store) = self.store.try_borrow_mut()
        {
            store.notices.cancel_pending(self.subject, self.generation);
        }
    }
}

fn notice_target(windows: &mut Vec<StoreWindow>, preferred: Option<u64>) -> Option<Later<App>> {
    windows.retain(|window| window.later.is_live());
    if let Some(id) = preferred
        && let Some(later) = windows
            .iter()
            .find(|window| window.id == id && window.can_show_notice())
            .and_then(|window| window.later.upgrade())
    {
        return Some(later);
    }
    windows
        .iter()
        .find(|window| window.can_show_notice())
        .and_then(|window| window.later.upgrade())
}

fn prepare_notice(
    notices: &mut NoticeStreaks,
    windows: &mut Vec<StoreWindow>,
    preferred: Option<u64>,
    failure: NoticeFailure<'_>,
) -> Option<QueuedNotice> {
    if notices.streak(failure.subject) != Streak::Armed {
        return None;
    }
    let target = notice_target(windows, preferred)?;
    let generation = notices.begin_pending(failure.subject);
    let notice = PendingSaveNotice::from_failure(&failure);
    Some(QueuedNotice {
        target,
        subject: failure.subject,
        generation,
        notice,
    })
}

fn dispatch_notice(shared: &Rc<RefCell<Store>>, queued: QueuedNotice) {
    let mut guard = PendingNoticeGuard {
        store: Rc::clone(shared),
        subject: queued.subject,
        generation: queued.generation,
        completed: false,
    };
    let notice = queued.notice;
    queued.target.then(move |app: &mut App, tx: &mut Tx| {
        crate::settings_dialog::deliver_save_notice(
            app,
            notice,
            |can_show| guard.complete(can_show),
            tx,
        )
    });
    crate::host::queues::wake_pending();
}

struct Store {
    preferences: Preferences,
    transparency: TransparencyPreferences,
    saving: Saving,
    notices: NoticeStreaks,
    /// Live preview pushed from any window's custom theme editor.
    theme_preview: Option<ThemePreview>,
    theme_preview_generation: u64,
    /// Bumps whenever a window saves, edits, or deletes a custom theme file.
    custom_themes_version: u64,
    /// Moves with every change any window makes.
    version: u64,
    /// Total preference commits across all windows sharing this store.
    #[cfg(test)]
    commits: u64,
    /// The windows reading the store, each by its [`Saved::id`], to be told of a change.
    windows: Vec<StoreWindow>,
    /// The id the next window's [`Saved`] takes.
    next: u64,
    /// Forces non-blocking async system appearance startup for this process (e.g. D-Bus service).
    async_system_appearance: bool,
}

impl Store {
    fn tell_others(&mut self, changed_by: u64) {
        self.windows.retain(|window| window.later.is_live());
        for window in &self.windows {
            if window.id == changed_by {
                continue;
            }
            if let Some(later) = window.later.upgrade() {
                later.then(crate::shell::follow_another_window);
            }
        }
        crate::host::queues::wake_pending();
    }

    fn finish_save(shared: &Rc<RefCell<Store>>, window_id: u64, finished: FinishedSave) {
        let queued = {
            let mut store = shared.borrow_mut();
            let outcome = store.saving.saved(finished);
            match outcome {
                SaveOutcome::Saved => {
                    store.notices.arm(SaveSubject::Settings);
                    None
                }
                SaveOutcome::Failed { path, error } => {
                    tracing::warn!(%error, path = %path.display(), "unable to save the settings");
                    let Store {
                        notices, windows, ..
                    } = &mut *store;
                    prepare_notice(
                        notices,
                        windows,
                        Some(window_id),
                        NoticeFailure {
                            subject: SaveSubject::Settings,
                            problem: NoticeProblem::WriteFailed,
                            path: &path,
                            error: &error,
                        },
                    )
                }
                SaveOutcome::Superseded => None,
            }
        };
        if let Some(queued) = queued {
            dispatch_notice(shared, queued);
        }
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
}

impl Drop for Saved {
    fn drop(&mut self) {
        if let Ok(mut store) = self.store.try_borrow_mut() {
            store.windows.retain(|window| window.id != self.id);
        }
    }
}

fn apply_process_wide(preferences: &Preferences) {
    strata_fs::adapters::private_volumes::set_enabled(preferences.encrypted_volume_data_on_volume);
}

impl Saved {
    pub(crate) fn load() -> Self {
        let (preferences, rune, saving) = strata_desktop::settings::load_rune();
        rust_i18n::set_locale(saving.startup_locale());
        apply_process_wide(&preferences);
        let store = Store {
            preferences: preferences.clone(),
            transparency: rune.transparency,
            saving,
            notices: NoticeStreaks::default(),
            theme_preview: None,
            theme_preview_generation: 0,
            custom_themes_version: 0,
            version: 0,
            #[cfg(test)]
            commits: 0,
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
        }
    }

    pub(crate) fn report_to(&mut self, later: Later<App>, is_chooser: bool) {
        let mut store = self.store.borrow_mut();
        store.windows.retain(|window| window.id != self.id);
        store.windows.push(StoreWindow {
            id: self.id,
            later: later.downgrade(),
            is_chooser,
            active: true,
            on_screen: true,
        });
    }

    pub(crate) fn set_window_active(&self, active: bool) {
        let mut store = self.store.borrow_mut();
        if let Some(window) = store.windows.iter_mut().find(|window| window.id == self.id) {
            window.active = active;
        }
    }

    pub(crate) fn set_window_on_screen(&self, on_screen: bool) {
        let mut store = self.store.borrow_mut();
        if let Some(window) = store.windows.iter_mut().find(|window| window.id == self.id) {
            window.on_screen = on_screen;
        }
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
            .filter(|window| window.later.is_live())
            .count()
    }

    /// How many times any window has committed preferences to the shared store.
    #[cfg(all(test, feature = "previews"))]
    pub(crate) fn commit_count(&self) -> u64 {
        self.store.borrow().commits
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
        apply_process_wide(&self.preferences);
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

    /// Adopts external `settings.toml` edits when no local changes are pending or unsaved.
    pub(crate) fn refresh_from_disk(&mut self) -> bool {
        self.follow();
        let shared = Rc::clone(&self.store);
        let store = &mut *shared.borrow_mut();
        let had_load_failure = store.saving.load_failure().is_some();
        let current_rune = RunePreferences {
            transparency: store.transparency,
        };
        let ExternalReload::Reloaded { preferences, rune } = store
            .saving
            .reload_rune_if_changed_on_disk(&store.preferences, current_rune)
        else {
            return false;
        };
        if had_load_failure {
            store.notices.arm(SaveSubject::Settings);
        }
        if store.preferences == *preferences && store.transparency == rune.transparency {
            return false;
        }
        self.preferences = *preferences;
        self.transparency = rune.transparency;
        self.publish(store);
        store.tell_others(self.id);
        true
    }

    pub(crate) fn folder_views_saved(&mut self) {
        self.store
            .borrow_mut()
            .notices
            .arm(SaveSubject::FolderViews);
    }

    pub(crate) fn report_folder_views_problem(
        &mut self,
        problem: NoticeProblem,
        path: &Path,
        error: &io::Error,
    ) -> bool {
        let queued = {
            let mut store = self.store.borrow_mut();
            let Store {
                notices, windows, ..
            } = &mut *store;
            prepare_notice(
                notices,
                windows,
                Some(self.id),
                NoticeFailure {
                    subject: SaveSubject::FolderViews,
                    problem,
                    path,
                    error,
                },
            )
        };
        let Some(queued) = queued else {
            return false;
        };
        dispatch_notice(&self.store, queued);
        true
    }

    pub(crate) fn store_view(&mut self, view: ViewPreferences) {
        self.change(|preferences| {
            preferences.show_hidden = view.show_hidden;
            preferences.folders_first = view.folders_first;
            preferences.hidden_last = view.hidden_last;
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
        let (save, queued) = {
            let store = &mut *shared.borrow_mut();
            #[cfg(test)]
            {
                store.commits += 1;
            }
            self.publish_changed(store);
            store.tell_others(self.id);
            let Commit { save, problem, .. } = store.saving.commit_rune(
                &self.preferences,
                RunePreferences {
                    transparency: self.transparency,
                },
            );
            let Store {
                saving,
                notices,
                windows,
                ..
            } = store;
            let queued = match problem {
                Some(SaveProblem::UnreadableAtStartup { path }) => {
                    saving.load_failure().and_then(|error| {
                        prepare_notice(
                            notices,
                            windows,
                            Some(self.id),
                            NoticeFailure {
                                subject: SaveSubject::Settings,
                                problem: NoticeProblem::UnreadableAtStartup,
                                path: &path,
                                error,
                            },
                        )
                    })
                }
                Some(SaveProblem::Snapshot { path, error }) => {
                    tracing::warn!(%error, path = %path.display(), "unable to save the settings");
                    prepare_notice(
                        notices,
                        windows,
                        Some(self.id),
                        NoticeFailure {
                            subject: SaveSubject::Settings,
                            problem: NoticeProblem::WriteFailed,
                            path: &path,
                            error: &error,
                        },
                    )
                }
                None => None,
            };
            (save, queued)
        };
        if let Some(queued) = queued {
            dispatch_notice(&shared, queued);
        }
        let Some(save) = save else {
            return;
        };
        let window_id = self.id;
        glib::MainContext::default().spawn_local(async move {
            let finished = save.finished().await;
            Store::finish_save(&shared, window_id, finished);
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
}

#[cfg(test)]
mod tests;
