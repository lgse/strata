// SPDX-License-Identifier: MIT

use std::{
    fs,
    future::Future,
    pin::pin,
    task::{Context, Poll, Waker},
};

use super::*;
use crate::storage::writer;

/// Runs `run` in a process of its own with `settings` as its settings file, if any.
fn isolated(name: &str, settings: Option<&str>, run: impl FnOnce()) {
    crate::test_support::in_own_process(&format!("settings::saving::tests::{name}"), || {
        if let Some(contents) = settings {
            let path = settings_path();
            fs::create_dir_all(path.parent().expect("a configuration folder"))
                .expect("configuration folder");
            fs::write(path, contents).expect("settings fixture");
        }
        run();
    });
}

fn finished(save: PendingSave) -> FinishedSave {
    writer::settle();
    let mut finished = pin!(save.finished());
    match finished
        .as_mut()
        .poll(&mut Context::from_waker(Waker::noop()))
    {
        Poll::Ready(finished) => finished,
        Poll::Pending => panic!("the writer settled and the save has no result"),
    }
}

const COMPLETE: &str = "mode = \"theme\"\ntheme = \"azure-glow\"\n";

fn saved_table() -> toml::Table {
    fs::read_to_string(settings_path())
        .expect("settings file")
        .parse()
        .expect("a table")
}

fn saved_file() -> Option<String> {
    fs::read_to_string(settings_path()).ok()
}

#[test]
fn a_commit_writes_only_what_changed_and_keeps_the_rest_of_the_file() {
    isolated(
        "a_commit_writes_only_what_changed_and_keeps_the_rest_of_the_file",
        Some(&format!(
            "{COMPLETE}group_by_type = true\nfrom_a_later_strata = \"kept\"\n"
        )),
        || {
            let (mut preferences, mut saving) = load();
            assert!(preferences.group_by_type);

            preferences.show_hidden = true;
            let commit = saving.commit(&preferences);
            assert!(commit.changed && commit.problem.is_none());
            assert!(saving.unsaved() && saving.setting_unsaved("show_hidden"));
            let outcome = saving.saved(finished(commit.save.expect("a queued save")));
            assert!(matches!(outcome, SaveOutcome::Saved));

            let table = saved_table();
            assert_eq!(table.get("show_hidden"), Some(&toml::Value::Boolean(true)));
            assert_eq!(
                table.get("group_by_type"),
                Some(&toml::Value::Boolean(true))
            );
            assert_eq!(
                table
                    .get("from_a_later_strata")
                    .and_then(toml::Value::as_str),
                Some("kept")
            );
            assert_eq!(
                table.get("sort_key"),
                None,
                "a default nobody changed is not written"
            );
            assert!(!saving.unsaved() && !saving.setting_unsaved("show_hidden"));

            let again = saving.commit(&preferences);
            assert!(!again.changed && again.save.is_none() && again.problem.is_none());
        },
    );
}

#[test]
fn an_unreadable_file_is_never_saved_over() {
    const BROKEN: &str = "show_hidden = [unclosed\n";
    isolated(
        "an_unreadable_file_is_never_saved_over",
        Some(BROKEN),
        || {
            let (mut preferences, mut saving) = load();
            assert!(saving.load_failure().is_some());

            preferences.show_hidden = true;
            let commit = saving.commit(&preferences);
            assert!(commit.changed && commit.save.is_none());
            assert!(matches!(
                commit.problem,
                Some(SaveProblem::UnreadableAtStartup { .. })
            ));
            // The problem is told with the change that met it, not with every commit.
            let again = saving.commit(&preferences);
            assert!(!again.changed && again.save.is_none() && again.problem.is_none());

            writer::settle();
            assert_eq!(saved_file().as_deref(), Some(BROKEN));
        },
    );
}

#[test]
fn a_failed_save_is_tried_again_by_a_commit_that_changes_nothing() {
    isolated(
        "a_failed_save_is_tried_again_by_a_commit_that_changes_nothing",
        None,
        || {
            let (mut preferences, mut saving) = load();
            fs::create_dir_all(settings_path()).expect("a folder where the file belongs");

            preferences.folder_peeking = true;
            let commit = saving.commit(&preferences);
            let outcome = saving.saved(finished(commit.save.expect("a queued save")));
            assert!(matches!(outcome, SaveOutcome::Failed { .. }));
            assert!(saving.unsaved() && saving.setting_unsaved("folder_peeking"));

            fs::remove_dir(settings_path()).expect("remove the folder");
            let retry = saving.commit(&preferences);
            assert!(!retry.changed);
            let outcome = saving.saved(finished(retry.save.expect("a retried save")));
            assert!(matches!(outcome, SaveOutcome::Saved));
            assert_eq!(
                saved_table().get("folder_peeking"),
                Some(&toml::Value::Boolean(true))
            );
            assert!(!saving.unsaved());
        },
    );
}

#[test]
fn only_the_latest_save_decides_whether_one_is_owed() {
    isolated(
        "only_the_latest_save_decides_whether_one_is_owed",
        None,
        || {
            let (mut preferences, mut saving) = load();
            preferences.folder_peeking = true;
            let first = saving.commit(&preferences).save.expect("a queued save");
            preferences.show_hidden = true;
            let second = saving.commit(&preferences).save.expect("a second save");

            assert!(matches!(
                saving.saved(finished(first)),
                SaveOutcome::Superseded
            ));
            assert!(
                saving.unsaved(),
                "the first result does not settle the second"
            );
            assert!(matches!(saving.saved(finished(second)), SaveOutcome::Saved));
            assert!(!saving.unsaved());

            let table = saved_table();
            assert_eq!(
                table.get("folder_peeking"),
                Some(&toml::Value::Boolean(true))
            );
            assert_eq!(table.get("show_hidden"), Some(&toml::Value::Boolean(true)));
        },
    );
}

#[test]
fn a_save_nobody_reports_is_written_again_with_the_next_one() {
    isolated(
        "a_save_nobody_reports_is_written_again_with_the_next_one",
        None,
        || {
            let (mut preferences, mut saving) = load();
            preferences.folder_peeking = true;
            drop(saving.commit(&preferences));
            writer::settle();
            assert!(saving.unsaved() && saving.setting_unsaved("folder_peeking"));

            // Another process takes the value back; this one still owes its own.
            fs::write(settings_path(), "folder_peeking = false\n").expect("another process");
            preferences.show_hidden = true;
            let commit = saving.commit(&preferences);
            let outcome = saving.saved(finished(commit.save.expect("a queued save")));
            assert!(matches!(outcome, SaveOutcome::Saved));

            let table = saved_table();
            assert_eq!(
                table.get("folder_peeking"),
                Some(&toml::Value::Boolean(true))
            );
            assert_eq!(table.get("show_hidden"), Some(&toml::Value::Boolean(true)));
            assert!(!saving.unsaved() && !saving.setting_unsaved("folder_peeking"));
        },
    );
}

#[test]
fn values_adopted_from_another_process_are_not_saved_back() {
    isolated(
        "values_adopted_from_another_process_are_not_saved_back",
        Some(COMPLETE),
        || {
            let (mut preferences, mut saving) = load();
            let before = saving.revision();

            preferences.icons_thumbnail_size += 16;
            assert!(saving.record_adopted(&preferences, &["icons_thumbnail_size"]));
            assert_ne!(saving.revision(), before);
            assert!(!saving.unsaved() && !saving.setting_unsaved("icons_thumbnail_size"));
            let unchanged = saving.commit(&preferences);
            assert!(!unchanged.changed && unchanged.save.is_none());

            preferences.show_hidden = true;
            let commit = saving.commit(&preferences);
            let outcome = saving.saved(finished(commit.save.expect("a queued save")));
            assert!(matches!(outcome, SaveOutcome::Saved));
            let table = saved_table();
            assert_eq!(table.get("show_hidden"), Some(&toml::Value::Boolean(true)));
            assert_eq!(
                table.get("icons_thumbnail_size"),
                None,
                "the other process's file holds it; this one never wrote it"
            );
        },
    );
}

#[test]
fn a_start_up_repair_is_no_change_and_is_saved_with_the_next_one() {
    isolated(
        "a_start_up_repair_is_no_change_and_is_saved_with_the_next_one",
        Some(COMPLETE),
        || {
            let (mut preferences, mut saving) = load();
            let before = saving.revision();

            preferences.theme = "nord".to_owned();
            saving.rebase(&preferences);
            assert_eq!(saving.revision(), before);
            let unchanged = saving.commit(&preferences);
            assert!(!unchanged.changed && unchanged.save.is_none());
            writer::settle();
            assert_eq!(
                saved_file().as_deref(),
                Some(COMPLETE),
                "a repair alone writes nothing"
            );

            preferences.show_hidden = true;
            let commit = saving.commit(&preferences);
            let outcome = saving.saved(finished(commit.save.expect("a queued save")));
            assert!(matches!(outcome, SaveOutcome::Saved));
            let table = saved_table();
            assert_eq!(
                table.get("theme").and_then(toml::Value::as_str),
                Some("nord")
            );
            assert_eq!(table.get("show_hidden"), Some(&toml::Value::Boolean(true)));
            assert_eq!(
                table.get("sort_key"),
                None,
                "the file is merged into, so the theme is there because the repair was recorded"
            );
        },
    );
}

#[test]
fn a_salvaged_file_is_saved_with_every_value_loading_filled_in() {
    isolated(
        "a_salvaged_file_is_saved_with_every_value_loading_filled_in",
        Some("theme = \"nord\"\ngroup_by_type = true\nfrom_a_later_strata = \"kept\"\n"),
        || {
            let (mut preferences, mut saving) = load();
            assert!(saving.load_failure().is_none());
            assert_eq!(preferences.theme, "nord");
            assert!(saving.setting_unsaved("mode") && saving.setting_unsaved("sort_key"));
            assert!(!saving.setting_unsaved("theme") && !saving.unsaved());

            preferences.show_hidden = true;
            let commit = saving.commit(&preferences);
            let outcome = saving.saved(finished(commit.save.expect("a queued save")));
            assert!(matches!(outcome, SaveOutcome::Saved));

            let table = saved_table();
            let every_default =
                toml::Table::try_from(Preferences::default()).expect("the defaults as a table");
            for (key, default) in &every_default {
                let expected = match key.as_str() {
                    "theme" => toml::Value::String("nord".to_owned()),
                    "group_by_type" | "show_hidden" => toml::Value::Boolean(true),
                    _ => default.clone(),
                };
                assert_eq!(table.get(key), Some(&expected), "{key}");
            }
            assert_eq!(
                table
                    .get("from_a_later_strata")
                    .and_then(toml::Value::as_str),
                Some("kept")
            );
        },
    );
}

fn replace_settings_file(contents: &str) {
    let path = settings_path();
    let parent = path.parent().expect("settings parent dir");
    fs::create_dir_all(parent).expect("create config dir");
    let temp = parent.join(".external-settings.tmp");
    fs::write(&temp, contents).expect("write temp settings");
    fs::rename(&temp, &path).expect("replace settings atomically");
}

#[test]
fn external_reload_detects_disk_edits_skips_own_saves_and_preserves_in_flight_saves() {
    isolated(
        "external_reload_detects_disk_edits_skips_own_saves_and_preserves_in_flight_saves",
        Some(&format!("{COMPLETE}show_hidden = false\n")),
        || {
            let (mut preferences, mut rune, mut saving) = load_rune();
            assert!(matches!(
                saving.reload_rune_if_changed_on_disk(&preferences, rune),
                ExternalReload::Unchanged
            ));

            // Completing our own save updates the observed disk state so it does not trigger a reload.
            preferences.show_hidden = true;
            let commit = saving.commit_rune(&preferences, rune);
            assert!(matches!(
                saving.saved(finished(commit.save.expect("queued save"))),
                SaveOutcome::Saved
            ));
            assert!(matches!(
                saving.reload_rune_if_changed_on_disk(&preferences, rune),
                ExternalReload::Unchanged
            ));

            // External edits to both Preferences and Rune transparency reload cleanly.
            replace_settings_file(
                "mode = \"theme\"\ntheme = \"nord\"\nshow_hidden = true\ntransparency_enabled = true\nbackground_transparency = 35\n",
            );
            let ExternalReload::Reloaded {
                preferences: reloaded_prefs,
                rune: reloaded_rune,
            } = saving.reload_rune_if_changed_on_disk(&preferences, rune)
            else {
                panic!("expected external settings edit to reload");
            };
            assert_eq!(reloaded_prefs.theme, "nord");
            assert!(reloaded_rune.transparency.enabled);
            assert_eq!(reloaded_rune.transparency.background_transparency, 35);
            preferences = *reloaded_prefs;
            rune = reloaded_rune;
            assert!(matches!(
                saving.reload_rune_if_changed_on_disk(&preferences, rune),
                ExternalReload::Unchanged
            ));

            // While an in-flight save is pending, external edits must not clobber local state.
            let held = writer::hold();
            preferences.folder_peeking = true;
            let pending = saving
                .commit_rune(&preferences, rune)
                .save
                .expect("in-flight save");
            replace_settings_file(
                "mode = \"theme\"\ntheme = \"tokyo-night\"\nshow_hidden = true\nfolder_peeking = false\n",
            );
            assert!(matches!(
                saving.reload_rune_if_changed_on_disk(&preferences, rune),
                ExternalReload::Unchanged
            ));

            drop(held);
            assert!(matches!(
                saving.saved(finished(pending)),
                SaveOutcome::Saved
            ));
            // Our merged write saw the external change, so the next check reloads the external theme
            // while preserving our persisted folder_peeking change.
            let ExternalReload::Reloaded {
                preferences: after_merge,
                ..
            } = saving.reload_rune_if_changed_on_disk(&preferences, rune)
            else {
                panic!("expected reload after save merged onto external edit");
            };
            assert_eq!(after_merge.theme, "tokyo-night");
            assert!(after_merge.folder_peeking);
        },
    );
}

#[test]
fn external_reload_does_not_relog_unchanged_broken_file_and_recovers_when_fixed() {
    const BROKEN: &str = "show_hidden = [unclosed\n";
    isolated(
        "external_reload_does_not_relog_unchanged_broken_file_and_recovers_when_fixed",
        Some(BROKEN),
        || {
            let mut loaded = None;
            let logs = strata_test_support::capture_logs(|| {
                let (preferences, rune, mut saving) = load_rune();
                assert!(saving.load_failure().is_some());
                assert!(matches!(
                    saving.reload_rune_if_changed_on_disk(&preferences, rune),
                    ExternalReload::Unchanged
                ));
                assert!(matches!(
                    saving.reload_rune_if_changed_on_disk(&preferences, rune),
                    ExternalReload::Unchanged
                ));
                loaded = Some((preferences, rune, saving));
            });
            let warning_count = logs
                .lines()
                .filter(|line| line.contains("unable to load settings"))
                .count();
            assert_eq!(
                warning_count, 1,
                "unchanged malformed settings must warn once, got:\n{logs}"
            );

            let (mut preferences, rune, mut saving) = loaded.expect("loaded state");
            replace_settings_file("mode = \"theme\"\ntheme = \"nord\"\nshow_hidden = true\n");
            let ExternalReload::Reloaded {
                preferences: fixed, ..
            } = saving.reload_rune_if_changed_on_disk(&preferences, rune)
            else {
                panic!("fixing settings.toml on disk should reload cleanly");
            };
            assert!(saving.load_failure().is_none());
            assert_eq!(fixed.theme, "nord");
            assert!(fixed.show_hidden);

            preferences = *fixed;
            preferences.folder_peeking = true;
            let commit = saving.commit_rune(&preferences, rune);
            assert!(matches!(
                saving.saved(finished(commit.save.expect("saving re-enabled"))),
                SaveOutcome::Saved
            ));
            assert_eq!(
                saved_table().get("folder_peeking"),
                Some(&toml::Value::Boolean(true))
            );
        },
    );
}

fn settled<T>(pending: impl Future<Output = T>) -> T {
    writer::settle();
    let mut pending = pin!(pending);
    match pending
        .as_mut()
        .poll(&mut Context::from_waker(Waker::noop()))
    {
        Poll::Ready(ready) => ready,
        Poll::Pending => panic!("the writer settled and the future has no result"),
    }
}

#[test]
fn external_deletion_resets_to_defaults_and_clears_load_failure() {
    isolated(
        "external_deletion_resets_to_defaults_and_clears_load_failure",
        Some(
            "mode = \"theme\"\ntheme = \"nord\"\nshow_hidden = true\ntransparency_enabled = true\n",
        ),
        || {
            let (mut preferences, mut rune, mut saving) = load_rune();
            assert_eq!(preferences.theme, "nord");
            assert!(preferences.show_hidden);
            assert!(rune.transparency.enabled);

            // Deleting a valid settings.toml resets preferences and transparency back to defaults.
            fs::remove_file(settings_path()).expect("delete valid settings.toml");
            let ExternalReload::Reloaded {
                preferences: reset_prefs,
                rune: reset_rune,
            } = saving.reload_rune_if_changed_on_disk(&preferences, rune)
            else {
                panic!("deleting settings.toml must trigger a reload");
            };
            assert_eq!(*reset_prefs, Preferences::default());
            assert_eq!(reset_rune.transparency, TransparencyPreferences::default());
            preferences = *reset_prefs;
            rune = reset_rune;
            assert!(matches!(
                saving.reload_rune_if_changed_on_disk(&preferences, rune),
                ExternalReload::Unchanged
            ));

            // Writing an unreadable file sets load_failure; deleting it clears load_failure and restores saving.
            replace_settings_file("show_hidden = [unclosed\n");
            assert!(matches!(
                saving.reload_rune_if_changed_on_disk(&preferences, rune),
                ExternalReload::Failed
            ));
            assert!(saving.load_failure().is_some());

            fs::remove_file(settings_path()).expect("delete broken settings.toml");
            let ExternalReload::Reloaded {
                preferences: recovered,
                rune: recovered_rune,
            } = saving.reload_rune_if_changed_on_disk(&preferences, rune)
            else {
                panic!("deleting broken settings.toml must recover cleanly");
            };
            assert!(saving.load_failure().is_none());
            preferences = *recovered;
            rune = recovered_rune;

            preferences.folder_peeking = true;
            let commit = saving.commit_rune(&preferences, rune);
            assert!(matches!(
                saving.saved(finished(
                    commit.save.expect("saving re-enabled after deletion")
                )),
                SaveOutcome::Saved
            ));
            assert_eq!(
                saved_table().get("folder_peeking"),
                Some(&toml::Value::Boolean(true))
            );
        },
    );
}

#[test]
fn external_edit_and_reread_before_saved_finishes_still_reloads() {
    isolated(
        "external_edit_and_reread_before_saved_finishes_still_reloads",
        Some(&format!("{COMPLETE}show_hidden = false\n")),
        || {
            let (mut preferences, rune, mut saving) = load_rune();
            preferences.show_hidden = true;
            let pending = saving
                .commit_rune(&preferences, rune)
                .save
                .expect("queued save");

            // Let our write finish on the writer thread before Saving::saved() runs on the UI thread.
            writer::settle();

            // Another process writes settings.toml and a watcher's writer::reread updates writer.known.
            replace_settings_file("mode = \"theme\"\ntheme = \"nord\"\nshow_hidden = true\n");
            let reread = settled(writer::reread(
                settings_path(),
                crate::settings::parse_preferences,
            ))
            .expect("reread channel")
            .expect("reread ok");
            assert!(reread.is_some(), "writer::reread saw the external edit");

            // Finishing our earlier save must compare against its own written_stamp, not writer.known.
            assert!(matches!(
                saving.saved(finished(pending)),
                SaveOutcome::Saved
            ));
            let ExternalReload::Reloaded {
                preferences: reloaded,
                ..
            } = saving.reload_rune_if_changed_on_disk(&preferences, rune)
            else {
                panic!("external edit followed by writer::reread must still reload");
            };
            assert_eq!(reloaded.theme, "nord");
            assert!(reloaded.show_hidden);
        },
    );
}

#[test]
fn external_edit_under_save_lock_before_merge_still_reloads() {
    use std::time::Duration;

    use crate::settings::lock_saves;

    isolated(
        "external_edit_under_save_lock_before_merge_still_reloads",
        Some(&format!("{COMPLETE}show_hidden = false\n")),
        || {
            let (mut preferences, rune, mut saving) = load_rune();
            let external_lock =
                lock_saves(&settings_path(), Duration::ZERO).expect("hold external save lock");

            preferences.show_hidden = true;
            let pending = saving
                .commit_rune(&preferences, rune)
                .save
                .expect("queued save");

            // Give the writer thread time to enter lock_saves before the external process writes.
            std::thread::sleep(Duration::from_millis(50));
            replace_settings_file("mode = \"theme\"\ntheme = \"nord\"\nshow_hidden = false\n");
            drop(external_lock);

            assert!(matches!(
                saving.saved(finished(pending)),
                SaveOutcome::Saved
            ));
            let ExternalReload::Reloaded {
                preferences: reloaded,
                ..
            } = saving.reload_rune_if_changed_on_disk(&preferences, rune)
            else {
                panic!("external edit made under lock_saves before merge must still reload");
            };
            assert_eq!(reloaded.theme, "nord");
            assert!(reloaded.show_hidden);
        },
    );
}

/// Runs `first` then `second` in separate child processes sharing one `XDG_CONFIG_HOME`,
/// each under its own `XDG_CURRENT_DESKTOP`.
fn across_desktops(
    name: &str,
    desktops: (&str, &str),
    first: impl FnOnce(),
    second: impl FnOnce(),
) {
    const STEP: &str = "STRATA_TEST_DESKTOP_STEP";
    let test_path = format!("settings::saving::tests::{name}");
    match std::env::var(STEP).as_deref() {
        Ok("first") => crate::test_support::in_own_process(&test_path, first),
        Ok("second") => crate::test_support::in_own_process(&test_path, second),
        _ => {
            let config = tempfile::tempdir().expect("shared config directory");
            let config_home = config.path().as_os_str().to_owned();
            for (step, desktop) in [("first", desktops.0), ("second", desktops.1)] {
                crate::test_support::in_own_process_with(
                    &test_path,
                    [
                        ("XDG_CONFIG_HOME", config_home.clone()),
                        ("XDG_CURRENT_DESKTOP", desktop.into()),
                        (STEP, step.into()),
                    ],
                    || unreachable!("parent dispatches {step} in a child process"),
                );
            }
        }
    }
}

#[test]
fn first_save_omits_untouched_window_button_defaults_across_desktops() {
    across_desktops(
        "first_save_omits_untouched_window_button_defaults_across_desktops",
        ("GNOME", "Hyprland"),
        || {
            let (mut preferences, mut saving) = load();
            assert!(preferences.window_show_close);
            assert!(preferences.window_show_minimize);
            assert!(preferences.window_show_maximize);

            preferences.unit_system = crate::settings::UnitSystem::Imperial;
            let commit = saving.commit(&preferences);
            assert!(matches!(
                saving.saved(finished(commit.save.expect("initial save"))),
                SaveOutcome::Saved
            ));

            let table = saved_table();
            assert_eq!(
                table.get("unit_system").and_then(toml::Value::as_str),
                Some("imperial")
            );
            for key in [
                "window_show_close",
                "window_show_minimize",
                "window_show_maximize",
            ] {
                assert_eq!(
                    table.get(key),
                    None,
                    "first save must not pin untouched desktop-default {key}"
                );
            }
        },
        || {
            let (mut preferences, mut saving) = load();
            assert_eq!(
                preferences.unit_system,
                crate::settings::UnitSystem::Imperial
            );
            assert!(!preferences.window_show_close);
            assert!(!preferences.window_show_minimize);
            assert!(!preferences.window_show_maximize);

            // Subsequent unrelated saves on the existing file keep omitting untouched window buttons.
            preferences.show_hidden = true;
            let commit = saving.commit(&preferences);
            assert!(matches!(
                saving.saved(finished(commit.save.expect("second save"))),
                SaveOutcome::Saved
            ));

            let table = saved_table();
            assert_eq!(table.get("show_hidden"), Some(&toml::Value::Boolean(true)));
            for key in [
                "window_show_close",
                "window_show_minimize",
                "window_show_maximize",
            ] {
                assert_eq!(table.get(key), None, "subsequent save must not pin {key}");
            }
        },
    );
}

#[test]
fn first_save_persists_only_explicitly_toggled_window_button_key() {
    across_desktops(
        "first_save_persists_only_explicitly_toggled_window_button_key",
        ("Hyprland", "GNOME"),
        || {
            let (mut preferences, mut saving) = load();
            assert!(!preferences.window_show_close);
            assert!(!preferences.window_show_minimize);
            assert!(!preferences.window_show_maximize);

            preferences.window_show_close = true;
            let commit = saving.commit(&preferences);
            assert!(matches!(
                saving.saved(finished(commit.save.expect("initial save"))),
                SaveOutcome::Saved
            ));

            let table = saved_table();
            assert_eq!(
                table.get("window_show_close"),
                Some(&toml::Value::Boolean(true))
            );
            assert_eq!(table.get("window_show_minimize"), None);
            assert_eq!(table.get("window_show_maximize"), None);
        },
        || {
            let (preferences, _) = load();
            assert!(preferences.window_show_close);
            assert!(
                preferences.window_show_minimize,
                "untouched minimize must follow GNOME default instead of being pinned to Hyprland"
            );
            assert!(
                preferences.window_show_maximize,
                "untouched maximize must follow GNOME default instead of being pinned to Hyprland"
            );
        },
    );
}

#[test]
fn first_save_persists_window_button_toggled_back_to_default_before_write() {
    across_desktops(
        "first_save_persists_window_button_toggled_back_to_default_before_write",
        ("GNOME", "Hyprland"),
        || {
            let (mut preferences, mut saving) = load();
            assert!(preferences.window_show_close);

            let held = writer::hold();
            preferences.window_show_close = false;
            let first = saving.commit(&preferences).save.expect("first save");
            preferences.window_show_close = true;
            let second = saving.commit(&preferences).save.expect("second save");
            drop(held);

            assert!(matches!(
                saving.saved(finished(first)),
                SaveOutcome::Superseded
            ));
            assert!(matches!(saving.saved(finished(second)), SaveOutcome::Saved));

            let table = saved_table();
            assert_eq!(
                table.get("window_show_close"),
                Some(&toml::Value::Boolean(true))
            );
            assert_eq!(table.get("window_show_minimize"), None);
            assert_eq!(table.get("window_show_maximize"), None);
        },
        || {
            let (preferences, _) = load();
            assert!(
                preferences.window_show_close,
                "explicitly toggled close choice must survive switching to Hyprland"
            );
            assert!(!preferences.window_show_minimize);
            assert!(!preferences.window_show_maximize);
        },
    );
}

#[test]
fn existing_explicit_window_button_keys_survive_unrelated_saves() {
    across_desktops(
        "existing_explicit_window_button_keys_survive_unrelated_saves",
        ("GNOME", "Hyprland"),
        || {
            let path = settings_path();
            fs::create_dir_all(path.parent().expect("config folder")).expect("config folder");
            fs::write(
                path,
                format!(
                    "{COMPLETE}window_show_close = false\nwindow_show_minimize = true\nwindow_show_maximize = false\n"
                ),
            )
            .expect("write existing settings");

            let (mut preferences, mut saving) = load();
            assert!(!preferences.window_show_close);
            assert!(preferences.window_show_minimize);
            assert!(!preferences.window_show_maximize);

            preferences.unit_system = crate::settings::UnitSystem::Imperial;
            let commit = saving.commit(&preferences);
            assert!(matches!(
                saving.saved(finished(commit.save.expect("save"))),
                SaveOutcome::Saved
            ));

            let table = saved_table();
            assert_eq!(
                table.get("unit_system").and_then(toml::Value::as_str),
                Some("imperial")
            );
            assert_eq!(
                table.get("window_show_close"),
                Some(&toml::Value::Boolean(false))
            );
            assert_eq!(
                table.get("window_show_minimize"),
                Some(&toml::Value::Boolean(true))
            );
            assert_eq!(
                table.get("window_show_maximize"),
                Some(&toml::Value::Boolean(false))
            );
        },
        || {
            let (preferences, _) = load();
            assert_eq!(
                preferences.unit_system,
                crate::settings::UnitSystem::Imperial
            );
            assert!(!preferences.window_show_close);
            assert!(preferences.window_show_minimize);
            assert!(!preferences.window_show_maximize);
        },
    );
}
