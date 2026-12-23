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
    chooser::{geometry::SizeHints, source::ChooserFileSource},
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

fn open_req(dir: std::path::PathBuf, token: &str) -> ChooserRequest {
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

fn replace_settings(contents: &str) {
    let path = settings_path();
    let parent = path.parent().unwrap();
    fs::create_dir_all(parent).unwrap();
    let tmp = parent.join(".portal-external-settings.tmp");
    fs::write(&tmp, contents).unwrap();
    fs::rename(&tmp, &path).unwrap();
}

fn open_chooser(ui: UiThread, daemon: &mut Saved, folder: &Path, token: &str) -> Offscreen {
    let app = build_chooser_state(
        &ui,
        daemon,
        open_req(folder.to_path_buf(), token),
        Box::new(|_| {}),
    );
    app.open(Location::local(folder));
    Offscreen::from_app(ui, app, (1200.0, 800.0))
}

fn settle_hosts(hosts: &mut [&mut Offscreen]) {
    strata_core::storage::writer::settle();
    for _ in 0..4 {
        if !hosts.iter_mut().fold(false, |any, h| {
            let mut moved = false;
            while h.turn() {
                moved = true;
            }
            any || moved
        }) {
            break;
        }
    }
}

fn read_saved() -> Preferences {
    strata_core::storage::writer::flush_at_exit();
    toml::from_str(&fs::read_to_string(settings_path()).unwrap()).unwrap()
}

#[test]
fn chooser_poll_wakes_sibling_chooser_windows_when_glib_queues_updates_for_them() {
    in_own_process(
        "host::portal::tests::chooser_poll_wakes_sibling_chooser_windows_when_glib_queues_updates_for_them",
        &[],
        || {
            let ui = UiThread::claim().unwrap();
            let folder = fixture();
            let app_a = App::new_chooser(
                &ui,
                startup::load_settings(),
                (
                    open_req(folder.path().to_path_buf(), "req-a"),
                    ChooserFileSource::new(None),
                    None,
                    Box::new(|_| {}),
                ),
            );
            let (id_a, later_a) = (
                shell::window_id(&app_a),
                shell::window_later(&app_a).downgrade(),
            );
            let mut host_a = Offscreen::from_app(ui, app_a, (1200.0, 800.0));

            let (wa, wb, wc) = (
                Rc::new(Cell::new(0)),
                Rc::new(Cell::new(0)),
                Rc::new(Cell::new(0)),
            );
            let (inbox_b, inbox_c) = (Inbox::<App>::new(), Inbox::<App>::new());
            let later_b = inbox_b.later();
            for (id, later, c) in [
                (id_a, later_a, &wa),
                (id_a + 100, later_b.downgrade(), &wb),
                (id_a + 101, inbox_c.later().downgrade(), &wc),
            ] {
                let c = c.clone();
                queues::follow_with(id, later, move || c.set(c.get() + 1));
            }

            let sib = later_b.clone();
            glib::idle_add_local_once(move || sib.then(|_, _| true));
            host_a.runtime().update(|app: &mut App, tx: &mut Tx| {
                chooser_poll(app, 0.0, tx);
            });
            assert!(!inbox_b.is_empty() && (wa.get(), wb.get(), wc.get()) == (0, 1, 0));

            queues::forget(id_a + 100);
            later_b.then(|_, _| true);
            host_a.runtime().update(|app: &mut App, tx: &mut Tx| {
                chooser_poll(app, 0.1, tx);
            });
            assert_eq!(wb.get(), 1);

            host_a
                .runtime()
                .update(|app: &mut App, tx: &mut Tx| close_chooser(app, tx));
            shell::window_later(host_a.app()).then(|_, _| true);
            queues::wake_pending();
            assert_eq!(wa.get(), 0);
        },
    );
}

#[test]
fn portal_daemon_settings_recovery_live_sync_and_inflight_save_protection() {
    const BROKEN: &str = "show_hidden = [unclosed\n";
    in_own_process(
        "host::portal::tests::portal_daemon_settings_recovery_live_sync_and_inflight_save_protection",
        &[],
        || {
            replace_settings(BROKEN);
            let (ui, folder) = (UiThread::claim().unwrap(), fixture());

            // 1. Broken settings.toml logs once, stays untouched, and choosers share in-session edits.
            let mut state = None;
            let logs = strata_test_support::capture_logs(|| {
                let mut daemon = configure_daemon_settings(startup::load_settings());
                let a = open_chooser(ui, &mut daemon, folder.path(), "req-1");
                let b = open_chooser(ui, &mut daemon, folder.path(), "req-2");
                state = Some((daemon, a, b));
            });
            assert_eq!(
                logs.lines()
                    .filter(|l| l.contains("unable to load settings"))
                    .count(),
                1
            );
            let (mut daemon, mut first, mut second) = state.unwrap();
            first
                .runtime()
                .update(|app, _| shell::saved(app).change(|s| s.show_hidden = true));
            assert!(second.run_until(PATIENCE, |h| shell::preferences(h.app()).show_hidden));
            settle_hosts(&mut [&mut first, &mut second]);
            assert_eq!(fs::read_to_string(settings_path()).unwrap(), BROKEN);

            let relog = strata_test_support::capture_logs(|| {
                let third = open_chooser(ui, &mut daemon, folder.path(), "req-3");
                assert!(shell::preferences(third.app()).show_hidden);
            });
            assert_eq!(
                relog
                    .lines()
                    .filter(|l| l.contains("unable to load settings"))
                    .count(),
                0
            );

            // 2. External repair adopts new values (transparency, AsyncOnly) and live-syncs edits.
            replace_settings(
                "mode = \"theme\"\ntheme = \"nord\"\nshow_hidden = false\nfolders_first = true\ntenxer_mode = false\ntransparency_enabled = true\nbackground_transparency = 30\n",
            );
            let mut fourth = open_chooser(ui, &mut daemon, folder.path(), "req-4");
            assert_eq!(shell::preferences(fourth.app()).theme, "nord");
            assert!(
                shell::transparency(fourth.app()).enabled
                    && shell::transparency(fourth.app()).background_transparency == 30
            );
            assert_eq!(
                shell::themes(fourth.app())
                    .system_appearance()
                    .startup_mode(),
                SystemAppearanceStartup::AsyncOnly
            );
            assert!(
                first.run_until(PATIENCE, |h| shell::preferences(h.app()).theme == "nord"
                    && !shell::preferences(h.app()).show_hidden)
            );
            for h in [&mut first, &mut fourth] {
                assert!(h.run_until(PATIENCE, |h| {
                    h.app().browser().column_entry_counts(0).is_some()
                }));
            }

            first.runtime().update(|app, tx| {
                shell::saved(app).change(|s| s.show_hidden = true);
                commands::run(app, "view-list", On::Focus, tx);
            });
            assert!(
                fourth.run_until(PATIENCE, |h| shell::preferences(h.app()).show_hidden
                    && shell::shown_view(h.app()).is_some_and(|v| (v.shows)("list")))
            );
            fourth
                .runtime()
                .update(|app, _| shell::saved(app).change(|s| s.folders_first = false));
            assert!(first.run_until(PATIENCE, |h| !shell::preferences(h.app()).folders_first));
            settle_hosts(&mut [&mut first, &mut second, &mut fourth]);
            let saved = read_saved();
            assert!(saved.show_hidden && !saved.folders_first && saved.browser_mode == "list");

            // 3. In-flight save is never clobbered by external edit; once settled, both merge.
            let held = strata_core::storage::writer::hold();
            first
                .runtime()
                .update(|app, _| shell::saved(app).change(|s| s.tenxer_mode = true));
            replace_settings(
                "mode = \"theme\"\ntheme = \"onedark-dark\"\nshow_hidden = true\ntenxer_mode = false\n",
            );
            let fifth = open_chooser(ui, &mut daemon, folder.path(), "req-5");
            assert!(
                shell::preferences(fifth.app()).tenxer_mode
                    && shell::preferences(fifth.app()).theme == "nord"
            );

            drop(held);
            settle_hosts(&mut [&mut first, &mut fourth]);
            let sixth = open_chooser(ui, &mut daemon, folder.path(), "req-6");
            assert_eq!(
                (
                    shell::preferences(sixth.app()).theme.as_str(),
                    shell::preferences(sixth.app()).tenxer_mode
                ),
                ("onedark-dark", true)
            );
            let saved = read_saved();
            assert!(saved.show_hidden && saved.tenxer_mode && saved.theme == "onedark-dark");
        },
    );
}

#[test]
fn chooser_window_applies_saved_interface_font_to_rune() {
    in_own_process(
        "host::portal::tests::chooser_window_applies_saved_interface_font_to_rune",
        &[],
        || {
            replace_settings(
                "mode = \"theme\"\ntheme = \"nord\"\ninterface_font = \"IBM Plex Sans\"\n",
            );
            let ui = UiThread::claim().unwrap();
            let folder = fixture();
            let mut daemon = startup::load_settings();
            let state = build_chooser_state(
                &ui,
                &mut daemon,
                open_req(folder.path().to_path_buf(), "req-font"),
                Box::new(|_| {}),
            );
            let font = state.look.font.clone().expect("saved font in look");
            state.open(Location::local(folder.path()));
            let mut host = Offscreen::from_app(ui, state, (1200.0, 800.0));
            assert!(host.run_until(PATIENCE, |h| {
                h.runtime_ref().font_families() == (font.ui.as_str(), font.mono.as_str())
            }));
        },
    );
}

#[test]
fn portal_host_sizes_chooser_from_compositor_hint_and_display_geometry() {
    let d = |size, scale, primary| rune::Display {
        id: None,
        name: None,
        position: (0, 0),
        size,
        scale,
        primary,
    };
    for (hint, displays, parent, expected) in [
        (None, vec![d((800, 600), 1.0, true)], None, (640.0, 468.0)),
        (
            None,
            vec![d((2560, 1440), 1.0, false)],
            None,
            (1000.0, 680.0),
        ),
        (
            Some((800, 600)),
            vec![d((2560, 1440), 1.0, false), d((1920, 1080), 1.0, false)],
            Some((2000, 1400)),
            (640.0, 468.0),
        ),
        (None, vec![d((1920, 1080), 0.0, true)], None, (920.0, 580.0)),
    ] {
        assert_eq!(
            resolved_chooser_size(
                hint,
                || displays.clone(),
                SizeHints {
                    saved: None,
                    parent,
                }
            ),
            expected
        );
    }
}

#[test]
fn chooser_keeps_the_size_the_user_gave_it_and_no_other() {
    in_own_process(
        "host::portal::tests::chooser_keeps_the_size_the_user_gave_it_and_no_other",
        &[],
        || {
            let (ui, folder) = (UiThread::claim().unwrap(), fixture());
            let mut daemon = configure_daemon_settings(startup::load_settings());
            for (resized, maximized, kept) in [
                (None, false, None),
                (Some((1600.0, 900.0)), true, None),
                (Some((1600.0, 900.0)), false, Some((1600, 900))),
                (None, false, Some((1600, 900))),
            ] {
                let mut host = open_chooser(ui, &mut daemon, folder.path(), "req");
                host.turn();
                if let Some(size) = resized {
                    host.runtime().set_viewport(size, 1.0);
                    host.runtime().set_maximized(maximized);
                }
                settle_hosts(&mut [&mut host]);
                host.runtime()
                    .update(|app: &mut App, tx: &mut Tx| close_chooser(app, tx));
                settle_hosts(&mut [&mut host]);
                daemon.refresh_from_disk();
                assert_eq!(
                    daemon.preferences().chooser_size,
                    kept,
                    "resized={resized:?} maximized={maximized}"
                );
            }
            assert_eq!(read_saved().chooser_size, Some((1600, 900)));
        },
    );
}
