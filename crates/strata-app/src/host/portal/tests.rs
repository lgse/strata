// SPDX-License-Identifier: MIT

use std::{cell::Cell, fs, path::Path, rc::Rc};

use rune::Tx;
use strata_core::model::Location;
use strata_desktop::settings::{Preferences, settings_path};

use super::{
    build_chooser_state, chooser_poll, close_chooser, configure_daemon_settings,
    resolved_chooser_size,
};
use crate::{
    App,
    chooser::source::ChooserFileSource,
    commands::{self, On},
    host::{offscreen::Offscreen, queues},
    portal::{ChooserKind, ChooserRequest},
    settings::Saved,
    shell,
    slots::Inbox,
    startup::{self, UiThread},
    test_support::{PATIENCE, fixture, in_own_process},
    theme::SystemAppearanceStartup,
};

fn open_request(dir: std::path::PathBuf, token: &str) -> ChooserRequest {
    ChooserRequest {
        token: token.to_owned(),
        title: "Open".into(),
        accept_label: "Open".into(),
        modal: true,
        parent: None,
        parent_size_hint: None,
        initial_directory: dir,
        kind: ChooserKind::Open {
            directory: false,
            multiple: false,
        },
        filters: Vec::new(),
        current_filter: None,
        choices: Vec::new(),
    }
}

#[test]
fn chooser_poll_wakes_sibling_chooser_windows_when_glib_queues_updates_for_them() {
    in_own_process(
        "host::portal::tests::chooser_poll_wakes_sibling_chooser_windows_when_glib_queues_updates_for_them",
        &[],
        || {
            let ui = UiThread::claim().expect("UI thread");
            let folder = fixture();
            let app_a = App::new_chooser(
                &ui,
                startup::load_settings(),
                (
                    open_request(folder.path().to_path_buf(), "req-a"),
                    ChooserFileSource::new(None),
                    None,
                    Box::new(|_| {}),
                ),
            );
            let id_a = shell::window_id(&app_a);
            let later_a = shell::window_later(&app_a).downgrade();
            let mut host_a = Offscreen::from_app(ui, app_a, (1200.0, 800.0));

            let woke_a = Rc::new(Cell::new(0usize));
            let woke_b = Rc::new(Cell::new(0usize));
            let woke_c = Rc::new(Cell::new(0usize));

            let inbox_b = Inbox::<App>::new();
            let later_b = inbox_b.later();
            let inbox_c = Inbox::<App>::new();

            let id_b = id_a + 100;
            let id_c = id_a + 101;
            queues::follow_with(id_a, later_a, {
                let count = woke_a.clone();
                move || count.set(count.get() + 1)
            });
            queues::follow_with(id_b, later_b.downgrade(), {
                let count = woke_b.clone();
                move || count.set(count.get() + 1)
            });
            queues::follow_with(id_c, inbox_c.later().downgrade(), {
                let count = woke_c.clone();
                move || count.set(count.get() + 1)
            });

            // A GLib callback triggered during chooser A's poll queues work for sibling chooser B.
            let sibling_b_queue = later_b.clone();
            glib::idle_add_local_once(move || {
                sibling_b_queue.then(|_, _| true);
            });

            host_a.runtime().update(|app: &mut App, tx: &mut Tx| {
                chooser_poll(app, 0.0, tx);
            });

            assert!(
                !inbox_b.is_empty(),
                "GLib callback ran during chooser A's poll and queued onto sibling B"
            );
            assert_eq!(
                woke_b.get(),
                1,
                "portal chooser_poll must wake sibling chooser windows with pending updates"
            );
            assert_eq!(
                woke_c.get(),
                0,
                "idle sibling chooser windows must not be spuriously woken"
            );
            assert_eq!(
                woke_a.get(),
                0,
                "the polled chooser already settled its own queue"
            );

            // Forgetting a closed chooser prevents further wakes.
            queues::forget(id_b);
            later_b.then(|_, _| true);
            host_a.runtime().update(|app: &mut App, tx: &mut Tx| {
                chooser_poll(app, 0.1, tx);
            });
            assert_eq!(
                woke_b.get(),
                1,
                "closed sibling chooser must not be woken after forget"
            );

            // Closing chooser A also unregisters it from the wake queue.
            host_a.runtime().update(|app: &mut App, tx: &mut Tx| {
                close_chooser(app, tx);
            });
            shell::window_later(host_a.app()).then(|_, _| true);
            queues::wake_pending();
            assert_eq!(
                woke_a.get(),
                0,
                "close_chooser must unregister the closing chooser from wake_pending"
            );
        },
    );
}

fn replace_settings_file(contents: &str) {
    let path = settings_path();
    let parent = path.parent().expect("config dir");
    fs::create_dir_all(parent).expect("create config dir");
    let temp = parent.join(".portal-external-settings.tmp");
    fs::write(&temp, contents).expect("write temp settings");
    fs::rename(&temp, &path).expect("replace settings atomically");
}

fn open_portal_chooser(
    ui: UiThread,
    daemon_settings: &mut Saved,
    folder: &Path,
    token: &str,
) -> Offscreen {
    let app = build_chooser_state(
        &ui,
        daemon_settings,
        open_request(folder.to_path_buf(), token),
        Box::new(|_| {}),
    );
    app.open(Location::local(folder));
    Offscreen::from_app(ui, app, (1200.0, 800.0))
}

fn settle_hosts(hosts: &mut [&mut Offscreen]) {
    strata_core::storage::writer::settle();
    for _ in 0..4 {
        let mut any = false;
        for host in hosts.iter_mut() {
            while host.turn() {
                any = true;
            }
        }
        if !any {
            break;
        }
    }
}

#[test]
fn portal_daemon_logs_unreadable_settings_once_across_choosers_and_recovers_when_fixed() {
    const BROKEN: &str = "show_hidden = [unclosed\n";
    in_own_process(
        "host::portal::tests::portal_daemon_logs_unreadable_settings_once_across_choosers_and_recovers_when_fixed",
        &[],
        || {
            replace_settings_file(BROKEN);
            let ui = UiThread::claim().expect("UI thread");
            let folder = fixture();

            let mut daemon_and_choosers = None;
            let logs = strata_test_support::capture_logs(|| {
                let mut daemon_settings = configure_daemon_settings(startup::load_settings());
                let first = open_portal_chooser(ui, &mut daemon_settings, folder.path(), "req-1");
                let second = open_portal_chooser(ui, &mut daemon_settings, folder.path(), "req-2");
                daemon_and_choosers = Some((daemon_settings, first, second));
            });
            let warning_count = logs
                .lines()
                .filter(|line| line.contains("unable to load settings"))
                .count();
            assert_eq!(
                warning_count, 1,
                "unreadable settings must log once at daemon startup, not per chooser:\n{logs}"
            );

            let (mut daemon_settings, mut first, mut second) =
                daemon_and_choosers.expect("daemon and choosers");
            first.runtime().update(|app, _| {
                shell::saved(app).change(|saved| saved.show_hidden = true);
            });
            assert!(
                second.run_until(PATIENCE, |h| shell::preferences(h.app()).show_hidden),
                "in-session preference changes still sync between choosers while settings.toml is broken"
            );
            settle_hosts(&mut [&mut first, &mut second]);
            assert_eq!(
                fs::read_to_string(settings_path()).expect("broken file preserved"),
                BROKEN,
                "broken settings.toml must never be overwritten"
            );

            // Opening a third chooser while the broken file is unchanged logs no extra warning.
            let third_logs = strata_test_support::capture_logs(|| {
                let third = open_portal_chooser(ui, &mut daemon_settings, folder.path(), "req-3");
                assert!(shell::preferences(third.app()).show_hidden);
            });
            assert_eq!(
                third_logs
                    .lines()
                    .filter(|line| line.contains("unable to load settings"))
                    .count(),
                0,
                "unchanged broken settings.toml must not re-log on subsequent chooser opens:\n{third_logs}"
            );

            // Fixing settings.toml externally lets the next chooser adopt it and restores saving.
            replace_settings_file(
                "mode = \"theme\"\ntheme = \"nord\"\nshow_hidden = false\ntenxer_mode = true\n",
            );
            let mut fourth = open_portal_chooser(ui, &mut daemon_settings, folder.path(), "req-4");
            assert_eq!(shell::preferences(fourth.app()).theme, "nord");
            assert!(!shell::preferences(fourth.app()).show_hidden);
            assert!(shell::preferences(fourth.app()).tenxer_mode);

            fourth.runtime().update(|app, _| {
                shell::saved(app).change(|saved| saved.folder_peeking = true);
            });
            settle_hosts(&mut [&mut first, &mut second, &mut fourth]);
            strata_core::storage::writer::flush_at_exit();
            let saved: Preferences =
                toml::from_str(&fs::read_to_string(settings_path()).expect("read saved settings"))
                    .expect("parse saved settings");
            assert!(saved.folder_peeking);
        },
    );
}

#[test]
fn portal_daemon_shares_store_and_coordinated_saves_across_concurrent_choosers() {
    in_own_process(
        "host::portal::tests::portal_daemon_shares_store_and_coordinated_saves_across_concurrent_choosers",
        &[],
        || {
            replace_settings_file(
                "mode = \"system\"\ntheme = \"tokyo-night\"\nshow_hidden = false\nfolders_first = true\ntenxer_mode = false\n",
            );
            let ui = UiThread::claim().expect("UI thread");
            let folder = fixture();
            let mut daemon_settings = configure_daemon_settings(startup::load_settings());

            let mut first = open_portal_chooser(ui, &mut daemon_settings, folder.path(), "req-a");
            let mut second = open_portal_chooser(ui, &mut daemon_settings, folder.path(), "req-b");
            for host in [&mut first, &mut second] {
                assert_eq!(
                    shell::themes(host.app()).system_appearance().startup_mode(),
                    SystemAppearanceStartup::AsyncOnly,
                    "portal daemon choosers must keep system appearance discovery async-only"
                );
                assert!(
                    host.run_until(PATIENCE, |h| {
                        h.app().browser().column_entry_counts(0).is_some()
                    }),
                    "chooser directory listed"
                );
            }

            first.runtime().update(|app, tx| {
                shell::saved(app).change(|saved| {
                    saved.show_hidden = true;
                    saved.tenxer_mode = true;
                });
                commands::run(app, "view-list", On::Focus, tx);
            });
            assert!(
                second.run_until(PATIENCE, |h| {
                    let prefs = shell::preferences(h.app());
                    prefs.show_hidden
                        && prefs.tenxer_mode
                        && shell::shown_view(h.app()).is_some_and(|view| (view.shows)("list"))
                }),
                "second concurrent chooser synchronizes preferences and view mode live"
            );

            second.runtime().update(|app, _| {
                shell::saved(app).change(|saved| saved.folders_first = false);
            });
            assert!(
                first.run_until(PATIENCE, |h| !shell::preferences(h.app()).folders_first),
                "first concurrent chooser synchronizes preference changes from second chooser"
            );

            settle_hosts(&mut [&mut first, &mut second]);
            strata_core::storage::writer::flush_at_exit();
            let saved: Preferences =
                toml::from_str(&fs::read_to_string(settings_path()).expect("read settings.toml"))
                    .expect("parse settings.toml");
            assert!(saved.show_hidden);
            assert!(saved.tenxer_mode);
            assert!(!saved.folders_first);
            assert_eq!(saved.browser_mode, "list");
        },
    );
}

#[test]
fn portal_daemon_adopts_external_settings_without_clobbering_in_flight_saves() {
    in_own_process(
        "host::portal::tests::portal_daemon_adopts_external_settings_without_clobbering_in_flight_saves",
        &[],
        || {
            replace_settings_file(
                "mode = \"theme\"\ntheme = \"tokyo-night\"\nshow_hidden = false\ntenxer_mode = false\n",
            );
            let ui = UiThread::claim().expect("UI thread");
            let folder = fixture();
            let mut daemon_settings = configure_daemon_settings(startup::load_settings());

            let mut first = open_portal_chooser(ui, &mut daemon_settings, folder.path(), "req-1");
            assert_eq!(shell::preferences(first.app()).theme, "tokyo-night");
            assert!(!shell::preferences(first.app()).show_hidden);

            // External edit (e.g., from a normal Strata browser window) between chooser requests.
            replace_settings_file(
                "mode = \"theme\"\ntheme = \"nord\"\nshow_hidden = true\ntransparency_enabled = true\nbackground_transparency = 30\n",
            );
            let second = open_portal_chooser(ui, &mut daemon_settings, folder.path(), "req-2");
            assert_eq!(shell::preferences(second.app()).theme, "nord");
            assert!(shell::preferences(second.app()).show_hidden);
            assert!(shell::transparency(second.app()).enabled);
            assert_eq!(
                shell::transparency(second.app()).background_transparency,
                30
            );
            assert!(
                first.run_until(PATIENCE, |h| {
                    shell::preferences(h.app()).theme == "nord"
                        && shell::preferences(h.app()).show_hidden
                }),
                "already-open chooser also adopts refreshed external settings"
            );

            // Hold the writer so first's save stays in-flight while an external edit arrives.
            let held = strata_core::storage::writer::hold();
            first.runtime().update(|app, _| {
                shell::saved(app).change(|saved| saved.tenxer_mode = true);
            });
            replace_settings_file(
                "mode = \"theme\"\ntheme = \"onedark-dark\"\nshow_hidden = true\ntenxer_mode = false\n",
            );
            let third = open_portal_chooser(ui, &mut daemon_settings, folder.path(), "req-3");
            assert!(
                shell::preferences(third.app()).tenxer_mode,
                "opening a chooser during an in-flight save must not clobber pending local edits"
            );
            assert_eq!(
                shell::preferences(third.app()).theme,
                "nord",
                "external reload waits until the in-flight save completes"
            );

            drop(held);
            settle_hosts(&mut [&mut first]);
            let fourth = open_portal_chooser(ui, &mut daemon_settings, folder.path(), "req-4");
            assert_eq!(
                shell::preferences(fourth.app()).theme,
                "onedark-dark",
                "once the in-flight save merges and settles, the next chooser adopts the external theme"
            );
            assert!(
                shell::preferences(fourth.app()).tenxer_mode,
                "our merged in-flight save remains preserved after reloading"
            );
        },
    );
}

#[test]
fn portal_host_sizes_chooser_from_compositor_hint_and_display_geometry() {
    let display = |size: (u32, u32), scale: f64, primary: bool| rune::Display {
        id: None,
        name: None,
        position: (0, 0),
        size,
        scale,
        primary,
    };

    assert_eq!(
        resolved_chooser_size(None, || vec![display((800, 600), 1.0, true)], None),
        (640.0, 468.0),
        "800x600 primary display avoids 920x580 overflow"
    );
    assert_eq!(
        resolved_chooser_size(None, || vec![display((2560, 1440), 1.0, false)], None),
        (1000.0, 680.0),
        "sole 1440p display expands chooser up to 1000x680"
    );
    assert_eq!(
        resolved_chooser_size(
            Some((800, 600)),
            || vec![
                display((2560, 1440), 1.0, false),
                display((1920, 1080), 1.0, false),
            ],
            Some((2000, 1400)),
        ),
        (640.0, 468.0),
        "Hyprland focused-monitor hint resolves multi-monitor Wayland and caps oversized parent"
    );
    assert_eq!(
        resolved_chooser_size(None, || vec![display((1920, 1080), 0.0, true)], None),
        (920.0, 580.0),
        "degenerate display scale falls back cleanly to 920x580"
    );
}
