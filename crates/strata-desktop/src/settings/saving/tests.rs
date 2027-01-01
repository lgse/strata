// SPDX-License-Identifier: MIT

use std::{
    fs,
    future::Future,
    pin::pin,
    task::{Context, Poll, Waker},
    time::Duration,
};

use super::*;
use crate::{
    settings::{lock_saves, salvage_preferences},
    storage::writer,
};

const COMPLETE: &str = "mode = \"theme\"\ntheme = \"azure-glow\"\n";
const BROKEN: &str = "show_hidden = [unclosed\n";

fn isolated(name: &str, settings: Option<&str>, run: impl FnOnce()) {
    crate::test_support::in_own_process(&format!("settings::saving::tests::{name}"), || {
        if let Some(c) = settings {
            let p = settings_path();
            fs::create_dir_all(p.parent().expect("ok")).expect("ok");
            fs::write(p, c).expect("ok");
        }
        run();
    });
}

fn settled<T>(pending: impl Future<Output = T>) -> T {
    writer::settle();
    match pin!(pending)
        .as_mut()
        .poll(&mut Context::from_waker(Waker::noop()))
    {
        Poll::Ready(ready) => ready,
        Poll::Pending => panic!("writer settled with no result"),
    }
}

fn finish(s: &mut Saving, p: PendingSave) -> SaveOutcome {
    s.saved(settled(p.finished()))
}
fn commit_ok(s: &mut Saving, p: &Preferences) {
    let save = s.commit(p).save.expect("ok");
    assert!(matches!(finish(s, save), SaveOutcome::Saved));
}
fn saved_table() -> toml::Table {
    fs::read_to_string(settings_path())
        .expect("ok")
        .parse()
        .expect("ok")
}
fn saved_bool(key: &str) -> Option<bool> {
    saved_table().get(key).and_then(toml::Value::as_bool)
}
fn saved_str(key: &str) -> Option<String> {
    saved_table()
        .get(key)
        .and_then(toml::Value::as_str)
        .map(str::to_owned)
}

fn reload_ok(
    s: &mut Saving,
    p: &Preferences,
    r: RunePreferences,
) -> (Preferences, RunePreferences) {
    match s.reload_rune_if_changed_on_disk(p, r) {
        ExternalReload::Reloaded { preferences, rune } => (*preferences, rune),
        _ => panic!("expected reload"),
    }
}

fn is_unchanged(s: &mut Saving, p: &Preferences, r: RunePreferences) -> bool {
    matches!(
        s.reload_rune_if_changed_on_disk(p, r),
        ExternalReload::Unchanged
    )
}

fn replace_file(contents: &str) {
    let p = settings_path();
    let dir = p.parent().expect("ok");
    fs::create_dir_all(dir).expect("ok");
    let tmp = dir.join(".external.tmp");
    fs::write(&tmp, contents).expect("ok");
    fs::rename(&tmp, &p).expect("ok");
}

#[test]
fn commit_lifecycle_delta_retry_supersede_adopt_and_rebase() {
    isolated(
        "commit_lifecycle_delta_retry_supersede_adopt_and_rebase",
        Some(&format!(
            "{COMPLETE}group_by_type = true\nfrom_a_later_strata = \"kept\"\n"
        )),
        || {
            let (mut p, mut s) = load();
            p.show_hidden = true;
            let c = s.commit(&p);
            assert!(
                c.changed && c.problem.is_none() && s.unsaved() && s.setting_unsaved("show_hidden")
            );
            assert!(matches!(
                finish(&mut s, c.save.expect("ok")),
                SaveOutcome::Saved
            ));
            assert_eq!(
                (
                    saved_bool("show_hidden"),
                    saved_bool("group_by_type"),
                    saved_str("from_a_later_strata").as_deref()
                ),
                (Some(true), Some(true), Some("kept"))
            );
            assert!(
                saved_table().get("sort_key").is_none()
                    && !s.unsaved()
                    && s.commit(&p).save.is_none()
            );

            // Failed save retries on no-op commit.
            fs::remove_file(settings_path()).expect("ok");
            fs::create_dir_all(settings_path()).expect("ok");
            p.folder_peeking = true;
            let failed = s.commit(&p).save.expect("ok");
            assert!(
                matches!(finish(&mut s, failed), SaveOutcome::Failed { .. })
                    && s.setting_unsaved("folder_peeking")
            );
            fs::remove_dir(settings_path()).expect("ok");
            let retry = s.commit(&p);
            assert!(
                !retry.changed
                    && matches!(finish(&mut s, retry.save.expect("ok")), SaveOutcome::Saved)
                    && saved_bool("folder_peeking") == Some(true)
            );

            // Superseding save stays unsaved until latest finishes; unreported save wins over external change.
            p.group_by_type = false;
            let first = s.commit(&p).save.expect("ok");
            p.show_hidden = false;
            let second = s.commit(&p).save.expect("ok");
            assert!(matches!(finish(&mut s, first), SaveOutcome::Superseded) && s.unsaved());
            assert!(matches!(finish(&mut s, second), SaveOutcome::Saved) && !s.unsaved());
            p.folder_peeking = false;
            drop(s.commit(&p));
            writer::settle();
            fs::write(settings_path(), "folder_peeking = true\n").expect("ok");
            p.show_hidden = true;
            commit_ok(&mut s, &p);
            assert_eq!(saved_bool("folder_peeking"), Some(false));

            // Adopted values don't write back; rebase repairs without writing until next change.
            let rev = s.revision();
            p.icons_thumbnail_size += 16;
            assert!(
                s.record_adopted(&p, &["icons_thumbnail_size"])
                    && s.revision() != rev
                    && s.commit(&p).save.is_none()
            );
            p.group_by_type = true;
            commit_ok(&mut s, &p);
            assert!(saved_table().get("icons_thumbnail_size").is_none());

            // An optional size saves when chosen, and both committing and adopting its reset work.
            p.list_thumbnail_size = Some(40);
            commit_ok(&mut s, &p);
            assert_eq!(saved_table()["list_thumbnail_size"].as_integer(), Some(40));
            p.list_thumbnail_size = None;
            assert!(s.record_adopted(&p, &["list_thumbnail_size"]) && s.commit(&p).save.is_none());
            p.columns_thumbnail_size = Some(28);
            commit_ok(&mut s, &p);
            p.columns_thumbnail_size = None;
            commit_ok(&mut s, &p);
            assert!(saved_table().get("columns_thumbnail_size").is_none());

            let rev = s.revision();
            p.theme = "nord".into();
            s.rebase(&p);
            assert!(s.revision() == rev && s.commit(&p).save.is_none());
            p.show_hidden = false;
            commit_ok(&mut s, &p);
            assert_eq!(saved_str("theme").as_deref(), Some("nord"));
        },
    );
}

#[test]
fn salvaged_file_saves_every_filled_default_and_keeps_unknown_keys() {
    isolated(
        "salvaged_file_saves_every_filled_default_and_keeps_unknown_keys",
        Some("theme = \"nord\"\ngroup_by_type = true\nfrom_a_later_strata = \"kept\"\n"),
        || {
            let (mut p, mut s) = load();
            assert!(
                s.load_failure().is_none()
                    && p.theme == "nord"
                    && s.setting_unsaved("mode")
                    && !s.unsaved()
            );
            p.show_hidden = true;
            p.date_format = "custom".into();
            p.custom_date_format = "%Y/%m/%d".into();
            commit_ok(&mut s, &p);
            let t = saved_table();
            for (k, def) in toml::Table::try_from(Preferences::default()).expect("ok") {
                let want = match k.as_str() {
                    "theme" => toml::Value::String("nord".into()),
                    "date_format" => toml::Value::String("custom".into()),
                    "custom_date_format" => toml::Value::String("%Y/%m/%d".into()),
                    "group_by_type" | "show_hidden" => toml::Value::Boolean(true),
                    _ => def,
                };
                assert_eq!(t.get(&k), Some(&want), "{k}");
            }
            assert_eq!(saved_str("from_a_later_strata").as_deref(), Some("kept"));
        },
    );
}

#[test]
fn invalid_row_thumbnail_sizes_load_repaired() {
    for (name, saved, want) in [
        (
            "out_of_range",
            "list_thumbnail_size = 4\ncolumns_thumbnail_size = 900\n",
            (Some(16), Some(64)),
        ),
        (
            "wrong_type",
            "list_thumbnail_size = \"big\"\ncolumns_thumbnail_size = 28\n",
            (None, Some(28)),
        ),
    ] {
        let mut p = salvage_preferences(format!("{COMPLETE}{saved}").parse().expect("ok")).0;
        p.normalize_loaded();
        assert_eq!(
            (p.list_thumbnail_size, p.columns_thumbnail_size),
            want,
            "{name}"
        );
    }
}

#[test]
fn external_reload_skips_own_saves_and_handles_in_flight_and_lock_races() {
    isolated(
        "external_reload_skips_own_saves_and_handles_in_flight_and_lock_races",
        Some(&format!("{COMPLETE}show_hidden = false\n")),
        || {
            let (mut p, mut r, mut s) = load_rune();
            assert!(is_unchanged(&mut s, &p, r));
            p.show_hidden = true;
            let save = s.commit_rune(&p, r).save.expect("ok");
            assert!(
                matches!(finish(&mut s, save), SaveOutcome::Saved) && is_unchanged(&mut s, &p, r)
            );

            replace_file(
                "mode = \"theme\"\ntheme = \"nord\"\nshow_hidden = true\ntransparency_enabled = true\nbackground_transparency = 35\n",
            );
            (p, r) = reload_ok(&mut s, &p, r);
            assert!(
                p.theme == "nord"
                    && r.transparency.enabled
                    && r.transparency.background_transparency == 35
                    && is_unchanged(&mut s, &p, r)
            );

            // In-flight save blocks reload until settled, then merges external edit + local change.
            let held = writer::hold();
            p.folder_peeking = true;
            let pending = s.commit_rune(&p, r).save.expect("ok");
            replace_file(
                "mode = \"theme\"\ntheme = \"tokyo-night\"\nshow_hidden = true\nfolder_peeking = false\n",
            );
            assert!(is_unchanged(&mut s, &p, r));
            drop(held);
            assert!(matches!(finish(&mut s, pending), SaveOutcome::Saved));
            (p, r) = reload_ok(&mut s, &p, r);
            assert!(p.theme == "tokyo-night" && p.folder_peeking);

            // External edit under lock_saves before merge still reloads.
            let lock = lock_saves(&settings_path(), Duration::ZERO).expect("ok");
            p.show_hidden = false;
            let pending = s.commit_rune(&p, r).save.expect("ok");
            std::thread::sleep(Duration::from_millis(50));
            replace_file("mode = \"theme\"\ntheme = \"gruvbox\"\nshow_hidden = true\n");
            drop(lock);
            assert!(matches!(finish(&mut s, pending), SaveOutcome::Saved));
            let (p, _) = reload_ok(&mut s, &p, r);
            assert!(p.theme == "gruvbox" && !p.show_hidden);
        },
    );
}

#[test]
fn overlapping_saves_do_not_reload_our_own_changes() {
    isolated(
        "overlapping_saves_do_not_reload_our_own_changes",
        Some(COMPLETE),
        || {
            let (mut p, r, mut s) = load_rune();
            p.show_hidden = true;
            let first = s.commit_rune(&p, r).save.expect("ok");
            writer::settle();
            p.folder_peeking = true;
            let second = s.commit_rune(&p, r).save.expect("ok");
            writer::settle();
            assert!(matches!(finish(&mut s, first), SaveOutcome::Superseded));
            assert!(matches!(finish(&mut s, second), SaveOutcome::Saved));
            assert!(is_unchanged(&mut s, &p, r));

            // Coalesced writes can also report their completions in reverse order.
            let held = writer::hold();
            p.group_by_type = true;
            let first = s.commit_rune(&p, r).save.expect("ok");
            p.folder_peeking = false;
            let second = s.commit_rune(&p, r).save.expect("ok");
            drop(held);
            assert!(matches!(finish(&mut s, second), SaveOutcome::Saved));
            assert!(matches!(finish(&mut s, first), SaveOutcome::Superseded));
            assert!(is_unchanged(&mut s, &p, r));
            assert_eq!(saved_bool("folder_peeking"), Some(false));
        },
    );
}

#[test]
fn external_edit_between_overlapping_saves_reloads_after_unrelated_commit() {
    isolated(
        "external_edit_between_overlapping_saves_reloads_after_unrelated_commit",
        Some(COMPLETE),
        || {
            let (mut p, r, mut s) = load_rune();
            p.show_hidden = true;
            let first = s.commit_rune(&p, r).save.expect("ok");
            writer::settle();

            replace_file("mode = \"theme\"\ntheme = \"nord\"\nshow_hidden = true\n");
            p.folder_peeking = true;
            let second = s.commit_rune(&p, r).save.expect("ok");
            writer::settle();

            p.group_by_type = true;
            let third = s.commit_rune(&p, r).save.expect("ok");
            writer::settle();

            assert!(matches!(finish(&mut s, first), SaveOutcome::Superseded));
            assert!(matches!(finish(&mut s, third), SaveOutcome::Saved));
            assert!(matches!(finish(&mut s, second), SaveOutcome::Superseded));
            assert_ne!(p.theme, "nord");
            let (p, r) = reload_ok(&mut s, &p, r);
            assert!(
                p.theme == "nord"
                    && p.show_hidden
                    && p.folder_peeking
                    && p.group_by_type
                    && is_unchanged(&mut s, &p, r)
            );
        },
    );
}

#[test]
fn unreadable_and_deleted_settings_protect_disk_warn_once_and_recover() {
    isolated(
        "unreadable_and_deleted_settings_protect_disk_warn_once_and_recover",
        Some(BROKEN),
        || {
            let mut loaded = None;
            let logs = strata_test_support::capture_logs(|| {
                let (mut p, r, mut s) = load_rune();
                assert!(s.load_failure().is_some() && is_unchanged(&mut s, &p, r));
                p.show_hidden = true;
                let c = s.commit(&p);
                assert!(
                    c.changed
                        && c.save.is_none()
                        && matches!(c.problem, Some(SaveProblem::UnreadableAtStartup { .. }))
                );
                assert!(s.commit(&p).problem.is_none());
                writer::settle();
                assert_eq!(
                    fs::read_to_string(settings_path()).ok().as_deref(),
                    Some(BROKEN)
                );
                loaded = Some((p, r, s));
            });
            assert_eq!(
                logs.lines()
                    .filter(|l| l.contains("unable to load settings"))
                    .count(),
                1
            );

            let (mut p, mut r, mut s) = loaded.expect("ok");
            replace_file(
                "mode = \"theme\"\ntheme = \"nord\"\nshow_hidden = true\ntransparency_enabled = true\n",
            );
            (p, r) = reload_ok(&mut s, &p, r);
            assert!(s.load_failure().is_none() && p.theme == "nord" && r.transparency.enabled);
            replace_file(BROKEN);
            assert!(
                matches!(
                    s.reload_rune_if_changed_on_disk(&p, r),
                    ExternalReload::Failed
                ) && s.load_failure().is_some()
            );
            fs::remove_file(settings_path()).expect("ok");
            (p, r) = reload_ok(&mut s, &p, r);
            assert!(
                s.load_failure().is_none()
                    && p == Preferences::default()
                    && r.transparency == TransparencyPreferences::default()
            );
        },
    );
}

#[test]
fn window_button_defaults_and_explicit_overrides_across_desktops() {
    const STEP: &str = "STRATA_TEST_DESKTOP_STEP";
    const PATH: &str =
        "settings::saving::tests::window_button_defaults_and_explicit_overrides_across_desktops";
    let btns = |p: &Preferences| {
        (
            p.window_show_close,
            p.window_show_minimize,
            p.window_show_maximize,
        )
    };

    if let Ok(step) = std::env::var(STEP) {
        crate::test_support::in_own_process(PATH, || match step.as_str() {
            "first" => {
                let (mut p, mut s) = load();
                assert_eq!(btns(&p), (true, true, true));
                p.unit_system = crate::settings::UnitSystem::Imperial;
                commit_ok(&mut s, &p);
                let t = saved_table();
                assert!(
                    [
                        "window_show_close",
                        "window_show_minimize",
                        "window_show_maximize"
                    ]
                    .iter()
                    .all(|k| t.get(*k).is_none())
                );
                let held = writer::hold();
                p.window_show_close = false;
                let first = s.commit(&p).save.expect("ok");
                p.window_show_close = true;
                let second = s.commit(&p).save.expect("ok");
                drop(held);
                assert!(
                    matches!(finish(&mut s, first), SaveOutcome::Superseded)
                        && matches!(finish(&mut s, second), SaveOutcome::Saved)
                );
                assert!(
                    saved_bool("window_show_close") == Some(true)
                        && saved_table().get("window_show_minimize").is_none()
                );
            }
            "second" => {
                let (mut p, mut s) = load();
                assert_eq!(
                    (p.unit_system, btns(&p)),
                    (crate::settings::UnitSystem::Imperial, (true, false, false))
                );
                p.show_hidden = true;
                commit_ok(&mut s, &p);
                assert!(
                    saved_bool("window_show_close") == Some(true)
                        && saved_table().get("window_show_minimize").is_none()
                );
            }
            other => unreachable!("{other:?}"),
        });
        return;
    }

    let cfg = tempfile::tempdir().expect("ok");
    let home = cfg.path().as_os_str().to_owned();
    for (step, desktop) in [("first", "GNOME"), ("second", "Hyprland")] {
        crate::test_support::in_own_process_with(
            PATH,
            [
                ("XDG_CONFIG_HOME", home.clone()),
                ("XDG_CURRENT_DESKTOP", desktop.into()),
                (STEP, step.into()),
            ],
            || unreachable!(),
        );
    }
}

#[test]
fn read_only_config_override_skips_writes_and_keeps_plugins_in_user_config() {
    use std::os::unix::fs::PermissionsExt;

    const PATH: &str = "settings::saving::tests::read_only_config_override_skips_writes_and_keeps_plugins_in_user_config";
    let tmp = tempfile::tempdir().expect("ok");
    let store_cfg = tmp.path().join("store-settings.toml");
    if std::env::var_os("STRATA_CONFIG").is_none() {
        fs::write(&store_cfg, "show_hidden = true\n").expect("ok");
        fs::set_permissions(&store_cfg, fs::Permissions::from_mode(0o444)).expect("ok");
    }
    let xdg_config = tmp.path().join("xdg-config");
    crate::test_support::in_own_process_with(
        PATH,
        [
            ("XDG_CONFIG_HOME", xdg_config.into_os_string()),
            ("STRATA_CONFIG", store_cfg.clone().into_os_string()),
        ],
        || {
            let (mut prefs, mut saving) = load();
            assert!(prefs.show_hidden);
            prefs.show_hidden = false;
            let commit = saving.commit(&prefs);
            assert!(commit.changed && commit.save.is_none() && commit.problem.is_none());
            let user_config = crate::storage::config_directory();
            assert_eq!(
                crate::settings::plugins::plugins_dir(),
                user_config.join("plugins")
            );
            assert_eq!(
                crate::settings::plugins::plugins_config_path(),
                user_config.join("plugins.toml")
            );
        },
    );
    if std::env::var_os("STRATA_CONFIG").is_none() {
        assert_eq!(
            fs::read_to_string(&store_cfg).expect("ok"),
            "show_hidden = true\n"
        );
    }
}
