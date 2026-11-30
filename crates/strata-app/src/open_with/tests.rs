// SPDX-License-Identifier: MIT

use std::{collections::HashSet, ffi::OsStr, os::unix::fs::PermissionsExt, path::Path};

use gio::prelude::*;
use rune::{Key, KeyEvent, Mods, Tx};
use strata_components::contract::Rect;
use strata_core::model::Location;

use super::{
    launch::command_line_at,
    recent::{MAX_PER_TYPE, State, load_from, parse_state, prune_unknown, record_in, save_to},
};
use crate::{
    App,
    commands::{self, On, Outcome},
    error_dialog,
    host::offscreen::Offscreen,
    menus, shell,
    startup::{self, UiThread},
    test_support::{PATIENCE, fixture, in_own_process, send_key},
};

const MODULE: &str = "open_with::tests";

fn types(values: &[&str]) -> Vec<String> {
    values.iter().map(|value| (*value).to_owned()).collect()
}

fn known(values: &[&str]) -> HashSet<String> {
    values.iter().map(|value| (*value).to_owned()).collect()
}

#[test]
fn recent_history_round_trips_and_matches_toml_crate_format() {
    let dir = tempfile::tempdir().expect("history dir");
    let path = dir.path().join("recent-apps.toml");
    let mut state = State::default();
    record_in(&mut state, &types(&["text/plain"]), "alpha.desktop");
    record_in(
        &mut state,
        &types(&["text/plain", "image/png"]),
        "beta.desktop",
    );
    for index in 0..MAX_PER_TYPE + 2 {
        record_in(
            &mut state,
            &types(&["application/pdf"]),
            &format!("pdf-{index}.desktop"),
        );
    }
    prune_unknown(
        &mut state,
        &known(&[
            "alpha.desktop",
            "beta.desktop",
            "pdf-6.desktop",
            "pdf-5.desktop",
        ]),
    );
    save_to(&path, &mut state);

    let raw = std::fs::read_to_string(&path).expect("saved history");
    let parsed_toml: toml::Value = toml::from_str(&raw).expect("valid TOML for GTK reader");
    assert_eq!(parsed_toml["version"].as_integer(), Some(1));

    let restored = load_from(&path);
    assert_eq!(
        restored.recent_ids(&types(&["text/plain", "image/png"])),
        ["beta.desktop", "alpha.desktop"]
    );
    assert_eq!(
        restored.recent_ids(&types(&["application/pdf"])),
        ["pdf-6.desktop", "pdf-5.desktop"]
    );

    let inline = format!(
        "version = 1\n[types]\n\"text/plain\" = [{{ app = \"beta.desktop\", seq = {} }}, {{ app = \"alpha.desktop\", seq = {} }}]\n",
        u64::MAX,
        u64::MAX - 1
    );
    let mut exhausted = parse_state(&inline).expect("inline table history");
    record_in(&mut exhausted, &types(&["text/plain"]), "gamma.desktop");
    assert_eq!(
        exhausted.recent_ids(&types(&["text/plain"])),
        ["gamma.desktop", "beta.desktop", "alpha.desktop"]
    );
    assert!(parse_state("not = [valid").is_err());
    std::fs::write(&path, "version = 99\n").expect("unsupported version");
    assert!(
        load_from(&path)
            .recent_ids(&types(&["text/plain"]))
            .is_empty()
    );
}

#[test]
fn timed_player_command_lines_insert_start_flags_before_placeholders() {
    for (exec, seconds, expected) in [
        ("mpv -- %U", 12.5, Some("mpv --start=12.500 -- %U")),
        ("vlc %f", 3.0, Some("vlc --start-time=3.000 %f")),
        ("celluloid %U", 8.5, Some("celluloid --mpv-start=8.500 %U")),
        ("mplayer %f", 4.0, Some("mplayer -ss 4.000 %f")),
        (
            "env LC_ALL=C flatpak run io.mpv.Mpv @@u %U @@",
            7.25,
            Some("env LC_ALL=C flatpak run io.mpv.Mpv --start=7.250 @@u %U @@"),
        ),
        ("gedit %U", 5.0, None),
    ] {
        assert_eq!(
            command_line_at(exec, seconds).as_deref(),
            expected,
            "{exec}"
        );
    }
}

fn hosted_with_apps(name: &str, run: impl FnOnce(Offscreen, std::path::PathBuf)) {
    let data_dirs = tempfile::tempdir().expect("isolated XDG_DATA_DIRS");
    if Path::new("/usr/share/mime").exists() {
        std::os::unix::fs::symlink("/usr/share/mime", data_dirs.path().join("mime"))
            .expect("link mime database");
    }
    in_own_process(
        &format!("{MODULE}::{name}"),
        &[("XDG_DATA_DIRS", data_dirs.path().as_os_str())],
        || {
            let log = install_fake_apps();
            let settings = startup::load_settings();
            let ui = UiThread::claim().expect("the UI thread");
            run(Offscreen::new(ui, settings), log);
        },
    );
}

fn install_fake_apps() -> std::path::PathBuf {
    let data = glib::user_data_dir();
    let apps = data.join("applications");
    std::fs::create_dir_all(&apps).expect("applications dir");
    let config = glib::user_config_dir();
    std::fs::create_dir_all(&config).expect("config dir");
    let bin = data.join("record-open");
    let log = data.join("opened.log");
    std::fs::write(
        &bin,
        format!("#!/bin/sh\nprintf '%s\\n' \"$@\" > \"{}\"\n", log.display()),
    )
    .expect("recorder script");
    std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).expect("chmod");
    for (id, display, mime) in [
        (
            "strata-alpha.desktop",
            "Alpha Viewer",
            "text/plain;text/markdown;",
        ),
        (
            "strata-beta.desktop",
            "Beta Editor",
            "text/plain;text/markdown;",
        ),
    ] {
        std::fs::write(
            apps.join(id),
            format!(
                "[Desktop Entry]\nType=Application\nName={display}\nExec={} {id} %U\nMimeType={mime}\n",
                bin.display()
            ),
        )
        .expect("desktop file");
    }
    std::fs::write(
        config.join("mimeapps.list"),
        "[Default Applications]\ntext/plain=strata-alpha.desktop;\ntext/markdown=strata-alpha.desktop;\n[Added Associations]\ntext/plain=strata-alpha.desktop;strata-beta.desktop;\ntext/markdown=strata-alpha.desktop;strata-beta.desktop;\n",
    )
    .expect("mimeapps.list");
    log
}

fn open_fixture(host: &mut Offscreen, root: &Path) {
    host.app().open(Location::local(root));
    assert!(
        host.run_until(PATIENCE, |h| h.app().columns.listed(0)),
        "fixture listed"
    );
    while host.turn() {}
}

fn open_chooser_for_todo(host: &mut Offscreen, root: &Path) {
    let todo_loc = Location::local(root.join("todo.txt"));
    let todo_id = shell::id_of(host.app(), &todo_loc);
    host.runtime().update(move |app: &mut App, tx: &mut Tx| {
        menus::open(
            app,
            menus::Request {
                depth: 0,
                entry: Some(todo_id),
                anchor: Rect::new(12.0, 12.0, 0.0, 0.0),
            },
            tx,
        );
    });
    assert!(
        host.run_until(PATIENCE, |h| h.app().open_with.menu_selection.is_some()),
        "context menu MIME lookup settled"
    );
    host.runtime().update(move |app: &mut App, tx: &mut Tx| {
        app.menu.state.close();
        assert_eq!(
            commands::run(app, "open-with", On::Row((0, todo_id)), tx),
            Outcome::Ran
        );
    });
    while host.turn() {}
    assert!(host.app().open_with.open);
}

fn press_key(host: &mut Offscreen, key: Key) {
    send_key(
        host,
        KeyEvent {
            key,
            mods: Mods::default(),
        },
    );
    while host.turn() {}
}

#[test]
fn chooser_filters_clears_on_escape_and_saves_default_on_open() {
    hosted_with_apps(
        "chooser_filters_clears_on_escape_and_saves_default_on_open",
        |mut host, log| {
            let folder = fixture();
            open_fixture(&mut host, folder.path());
            open_chooser_for_todo(&mut host, folder.path());

            for ch in "no-match".chars() {
                press_key(&mut host, Key::Text(ch.to_string()));
            }
            assert_eq!(
                host.app().open_with.form.as_ref().expect("form").selected,
                None
            );

            // First Escape clears the search query without closing the chooser.
            press_key(&mut host, Key::Escape);
            assert!(host.app().open_with.open);
            assert!(
                host.app()
                    .open_with
                    .form
                    .as_ref()
                    .expect("form")
                    .search
                    .text
                    .is_empty()
            );

            // Down selects Beta Editor; toggling Always use and pressing Enter saves default & launches.
            press_key(&mut host, Key::Down);
            host.runtime().update(|app: &mut App, _: &mut Tx| {
                super::toggle_always_use(app);
            });
            press_key(&mut host, Key::Enter);
            assert!(!host.app().open_with.open);
            // The launcher writes its line after creating the log: wait for the line itself.
            let launched = |_: &Offscreen| {
                std::fs::read_to_string(&log)
                    .is_ok_and(|opened| opened.contains("strata-beta.desktop"))
            };
            assert!(
                host.run_until(PATIENCE, launched),
                "Beta Editor launched todo.txt: {:?}",
                std::fs::read_to_string(&log)
            );
            let info = gio::File::for_path(folder.path().join("todo.txt"))
                .query_info(
                    "standard::content-type",
                    gio::FileQueryInfoFlags::NONE,
                    gio::Cancellable::NONE,
                )
                .expect("todo.txt info");
            let mime = info.content_type().expect("todo.txt content type");
            let default = gio::AppInfo::default_for_type(&mime, false).expect("saved default");
            assert_eq!(default.id().as_deref(), Some("strata-beta.desktop"));
        },
    );
}

#[test]
fn multi_selection_menu_adds_shared_open_and_refuses_trash_open() {
    hosted_with_apps(
        "multi_selection_menu_adds_shared_open_and_refuses_trash_open",
        |mut host, log| {
            let folder = fixture();
            open_fixture(&mut host, folder.path());

            let names = ["readme.md".to_owned(), "todo.txt".to_owned()];
            assert!(host.app().browser().select_entries_by_name_at(0, &names));
            while host.turn() {}
            let todo_id =
                shell::id_of(host.app(), &Location::local(folder.path().join("todo.txt")));
            host.runtime().update(move |app: &mut App, tx: &mut Tx| {
                menus::open(
                    app,
                    menus::Request {
                        depth: 0,
                        entry: Some(todo_id),
                        anchor: Rect::new(12.0, 12.0, 0.0, 0.0),
                    },
                    tx,
                );
            });
            let has_open = host.run_until(PATIENCE, |h| {
                h.app().menu.state.model().is_some_and(|model| {
                    model
                        .sections
                        .iter()
                        .flat_map(|s| &s.items)
                        .any(|item| &*item.action == "open")
                })
            });
            assert!(
                has_open,
                "shared default added Open row to multi-selection menu"
            );

            host.runtime().update(move |app: &mut App, tx: &mut Tx| {
                app.menu.state.close();
                assert_eq!(
                    commands::run(app, "open", On::Row((0, todo_id)), tx),
                    Outcome::Ran
                );
            });
            let lines = |log: &Path| {
                std::fs::read_to_string(log).map_or(0, |opened| opened.lines().count())
            };
            assert!(
                host.run_until(PATIENCE, |_| lines(&log) >= 3),
                "shared default launched"
            );
            while host.turn() {}
            assert_eq!(lines(&log), 3, "{:?}", std::fs::read_to_string(&log));

            // Trash locations are refused synchronously with an error dialog.
            let trash = Location::uri("trash:///todo.txt");
            host.runtime().update(move |app: &mut App, _: &mut Tx| {
                super::open_location_at(app, &trash, None);
            });
            while host.turn() {}
            let (_, _, title, _, detail) =
                error_dialog::shown_details(host.app()).expect("trash refusal");
            assert_eq!(title, "Unable to open item");
            assert!(detail.contains("Trash"), "{detail}");
            let _ = OsStr::new("");
        },
    );
}

#[test]
fn open_with_keys_follow_structural_bindings_and_keep_typing_unaliased() {
    hosted_with_apps(
        "open_with_keys_follow_structural_bindings_and_keep_typing_unaliased",
        |mut host, _log| {
            use strata_desktop::keys::{Binding, Key as DesktopKey, Map, bindings::ESCAPE};

            // Add Ctrl+[ as a structural alias for Escape.
            host.runtime().update(|app: &mut App, _| {
                shell::saved(app).change(|s| {
                    s.keymap.set_bindings(
                        Map::Default,
                        ESCAPE,
                        vec![
                            Binding::plain(DesktopKey::Escape),
                            Binding::ctrl(DesktopKey::bracketleft),
                        ],
                    );
                });
            });
            while host.turn() {}

            let folder = fixture();
            open_fixture(&mut host, folder.path());
            open_chooser_for_todo(&mut host, folder.path());

            // Move focus to the first list row and type 'j' (a structural Down alias outside dialogs):
            // Open With uses untyped() so 'j' redirects into search typing instead of moving focus.
            press_key(&mut host, Key::Down);
            let row0 = super::view::row_key(
                host.app().open_with.form.as_ref().expect("form").generation,
                0,
            );
            host.runtime().update(move |app: &mut App, tx: &mut Tx| {
                if let Some(form) = app.open_with.form.as_mut() {
                    form.search.focused = false;
                }
                tx.focus(row0, true);
            });
            while host.turn() {}
            press_key(&mut host, Key::Text("j".into()));
            assert_eq!(
                host.app()
                    .open_with
                    .form
                    .as_ref()
                    .expect("form")
                    .search
                    .text,
                "j",
                "plain 'j' in Open With list must type into search, not act as Down"
            );

            // Pressing the structural Escape alias (Ctrl+[) clears the search field via KeyPress::is(ESCAPE_ANY).
            host.runtime().key(KeyEvent {
                key: Key::Text("[".into()),
                mods: Mods {
                    ctrl: true,
                    cmd: true,
                    ..Mods::default()
                },
            });
            while host.turn() {}
            assert_eq!(
                host.app()
                    .open_with
                    .form
                    .as_ref()
                    .expect("form")
                    .search
                    .text,
                "",
                "structural Escape alias clears Open With search"
            );
        },
    );
}

fn focus_row0(host: &mut Offscreen) {
    let row0 = super::view::row_key(
        host.app().open_with.form.as_ref().expect("form").generation,
        0,
    );
    let expected = row0.clone();
    host.runtime().update(move |app: &mut App, tx: &mut Tx| {
        if let Some(form) = app.open_with.form.as_mut() {
            form.search.focused = false;
        }
        tx.focus(row0, true);
    });
    while host.turn() {}
    assert_eq!(
        host.runtime().presented_focus_key(),
        Some(expected.as_str()),
        "row 0 holds focus before list typing"
    );
}

fn search_text(host: &Offscreen) -> String {
    host.app()
        .open_with
        .form
        .as_ref()
        .expect("form")
        .search
        .text
        .clone()
}

fn press_ctrl_text(host: &mut Offscreen, text: &str) {
    host.runtime().key(KeyEvent {
        key: Key::Text(text.into()),
        mods: Mods {
            ctrl: true,
            ..Mods::default()
        },
    });
    while host.turn() {}
}

#[test]
fn list_typing_preserves_multi_codepoint_commits_and_ignores_modified_or_control_text() {
    crate::test_support::hosted(
        MODULE,
        "list_typing_preserves_multi_codepoint_commits_and_ignores_modified_or_control_text",
        |mut host| {
            use strata_desktop::keys::{Binding, Key as DesktopKey, Map, bindings::LEFT};

            let folder = fixture();
            open_fixture(&mut host, folder.path());
            host.runtime().update(|app: &mut App, _| {
                crate::shell::saved(app).change(|s| {
                    s.keymap.set_bindings(
                        Map::Default,
                        LEFT,
                        vec![
                            Binding::plain(DesktopKey::Left),
                            Binding::ctrl(DesktopKey::h),
                        ],
                    );
                });
            });
            while host.turn() {}
            open_chooser_for_todo(&mut host, folder.path());

            focus_row0(&mut host);
            press_ctrl_text(&mut host, "code");
            assert_eq!(
                search_text(&host),
                "",
                "Ctrl-modified multi-codepoint text is ignored"
            );

            press_ctrl_text(&mut host, "h");
            assert_eq!(
                search_text(&host),
                "",
                "Ctrl-modified structural alias does not type into search"
            );

            press_key(&mut host, Key::Text("a\nb".into()));
            assert_eq!(
                search_text(&host),
                "",
                "text containing control characters is ignored"
            );

            press_key(&mut host, Key::Text("日本語".into()));
            assert_eq!(
                search_text(&host),
                "日本語",
                "multi-codepoint IME commit redirects to search"
            );

            press_key(&mut host, Key::Escape);
            assert_eq!(search_text(&host), "");
            focus_row0(&mut host);
            press_key(&mut host, Key::Text("e\u{0301}".into()));
            assert_eq!(
                search_text(&host),
                "e\u{0301}",
                "decomposed multi-scalar character redirects to search"
            );
        },
    );
}

#[test]
fn open_with_dialog_localizes_close_button_label() {
    crate::test_support::hosted(
        MODULE,
        "open_with_dialog_localizes_close_button_label",
        |mut host| {
            let folder = fixture();
            open_fixture(&mut host, folder.path());

            let previous_locale = rust_i18n::locale().to_string();
            rust_i18n::set_locale("fr");
            let expected = strata_core::i18n::tr("Close dialog");
            open_chooser_for_todo(&mut host, folder.path());
            let generation = host.app().open_with.form.as_ref().expect("form").generation;
            let close_key = format!("{}-close", super::view::dialog_key(generation));
            let close_label = host
                .runtime()
                .elements()
                .into_iter()
                .find(|el| el.key.as_deref() == Some(close_key.as_str()))
                .and_then(|el| el.label);
            rust_i18n::set_locale(&previous_locale);

            assert_ne!(expected, "Close dialog");
            assert_eq!(close_label.as_deref(), Some(expected.as_str()));
        },
    );
}

fn hosted_in_flatpak_portal(
    name: &str,
    run: impl FnOnce(Offscreen, super::portal::tests::MockPortal),
) {
    use super::portal::tests::{MockPortal, PrivateBus};

    let full_name = format!("{MODULE}::{name}");
    let in_child = std::env::var("STRATA_ISOLATED_TEST").as_deref() == Ok(full_name.as_str());
    let bus = (!in_child).then(PrivateBus::start);
    let address = bus
        .as_ref()
        .map(|b| b.address().to_owned())
        .or_else(|| std::env::var("DBUS_SESSION_BUS_ADDRESS").ok())
        .expect("private D-Bus address");

    in_own_process(
        &full_name,
        &[("DBUS_SESSION_BUS_ADDRESS", OsStr::new(&address))],
        || {
            super::apps::set_uses_portal_for_test(Some(true));
            let portal = MockPortal::start_on(&address);
            let settings = startup::load_settings();
            let ui = UiThread::claim().expect("the UI thread");
            run(Offscreen::new(ui, settings), portal);
        },
    );
}

fn wait_for_portal_calls(
    host: &mut Offscreen,
    portal: &super::portal::tests::MockPortal,
    expected: usize,
) {
    assert!(
        host.run_until(PATIENCE, |_| portal.calls().len() >= expected),
        "expected {expected} portal calls, saw {:?}",
        portal.calls()
    );
    while host.turn() {}
}

fn open_entry_menu_and_run(
    host: &mut Offscreen,
    entry_id: strata_components::contract::EntryId,
    action: &'static str,
) {
    host.runtime().update(move |app: &mut App, tx: &mut Tx| {
        menus::open(
            app,
            menus::Request {
                depth: 0,
                entry: Some(entry_id),
                anchor: Rect::new(12.0, 12.0, 0.0, 0.0),
            },
            tx,
        );
    });
    assert!(
        host.run_until(PATIENCE, |h| h.app().open_with.menu_selection.is_some()),
        "entry menu lookup settled"
    );
    host.runtime().update(move |app: &mut App, tx: &mut Tx| {
        app.menu.state.close();
        assert_eq!(
            commands::run(app, action, On::Row((0, entry_id)), tx),
            Outcome::Ran
        );
    });
}

fn open_folder_menu_and_run(host: &mut Offscreen, action: &'static str) {
    host.runtime().update(|app: &mut App, tx: &mut Tx| {
        menus::open(
            app,
            menus::Request {
                depth: 0,
                entry: None,
                anchor: Rect::new(12.0, 12.0, 0.0, 0.0),
            },
            tx,
        );
    });
    assert!(
        host.run_until(PATIENCE, |h| h.app().open_with.folder_selection.is_some()),
        "folder menu lookup settled"
    );
    host.runtime().update(move |app: &mut App, tx: &mut Tx| {
        app.menu.state.close();
        assert_eq!(commands::run(app, action, On::Column(0), tx), Outcome::Ran);
    });
}

fn assert_single_open_file(
    portal: &super::portal::tests::MockPortal,
    expected_ask: bool,
    expected_path: &Path,
) {
    let calls = portal.calls();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].method, "OpenFile");
    assert_eq!(calls[0].ask, Some(expected_ask));
    assert_eq!(calls[0].fd_path.as_deref(), Some(expected_path));
}

#[test]
fn flatpak_open_with_sets_ask_true_while_open_and_activation_set_ask_false() {
    hosted_in_flatpak_portal(
        "flatpak_open_with_sets_ask_true_while_open_and_activation_set_ask_false",
        |mut host, portal| {
            let folder = fixture();
            open_fixture(&mut host, folder.path());

            let todo_path = std::fs::canonicalize(folder.path().join("todo.txt")).expect("todo");
            let readme_path =
                std::fs::canonicalize(folder.path().join("readme.md")).expect("readme");
            let folder_path = std::fs::canonicalize(folder.path()).expect("folder");
            let todo_loc = Location::local(folder.path().join("todo.txt"));
            let todo_id = shell::id_of(host.app(), &todo_loc);

            // Context menu Open With… on todo.txt delegates to portal with ask = true.
            open_entry_menu_and_run(&mut host, todo_id, "open-with");
            wait_for_portal_calls(&mut host, &portal, 1);
            assert!(!host.app().open_with.open);
            assert_single_open_file(&portal, true, &todo_path);

            // Single-file activation (default Open) delegates to portal with ask = false.
            portal.clear_calls();
            host.runtime().update(move |app: &mut App, _: &mut Tx| {
                super::open_location_at(app, &todo_loc, None);
            });
            wait_for_portal_calls(&mut host, &portal, 1);
            assert_single_open_file(&portal, false, &todo_path);

            // Multi-selection Open sends sequential OpenFile calls with ask = false.
            portal.clear_calls();
            let names = ["readme.md".to_owned(), "todo.txt".to_owned()];
            assert!(host.app().browser().select_entries_by_name_at(0, &names));
            while host.turn() {}
            open_entry_menu_and_run(&mut host, todo_id, "open");
            wait_for_portal_calls(&mut host, &portal, 2);
            let calls = portal.calls();
            assert_eq!(calls.len(), 2);
            assert!(
                calls
                    .iter()
                    .all(|call| call.method == "OpenFile" && call.ask == Some(false))
            );
            let opened: Vec<&Path> = calls
                .iter()
                .filter_map(|call| call.fd_path.as_deref())
                .collect();
            assert!(opened.contains(&readme_path.as_path()));
            assert!(opened.contains(&todo_path.as_path()));

            // Folder background Open With… sends OpenFile for the directory with ask = true.
            portal.clear_calls();
            open_folder_menu_and_run(&mut host, "open-with");
            wait_for_portal_calls(&mut host, &portal, 1);
            assert_single_open_file(&portal, true, &folder_path);
        },
    );
}

#[test]
fn flatpak_batch_cancel_stops_silently_and_response_two_shows_error_dialog() {
    use super::portal::tests::MockReply;

    hosted_in_flatpak_portal(
        "flatpak_batch_cancel_stops_silently_and_response_two_shows_error_dialog",
        |mut host, portal| {
            let folder = fixture();
            open_fixture(&mut host, folder.path());

            let batch = || {
                vec![
                    gio::File::for_path(folder.path().join("readme.md")),
                    gio::File::for_path(folder.path().join("todo.txt")),
                ]
            };

            // Response code 1 (user dismissed chooser) stops remaining files silently.
            portal.queue_reply(MockReply::cancelled());
            let files = batch();
            host.runtime().update(move |app: &mut App, _: &mut Tx| {
                super::launch::launch_with_portal(files, true, app.open_with.later.clone());
            });
            wait_for_portal_calls(&mut host, &portal, 1);
            let settle_until = std::time::Instant::now() + std::time::Duration::from_millis(80);
            while std::time::Instant::now() < settle_until {
                host.turn();
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            assert_eq!(
                portal.calls().len(),
                1,
                "cancelling first file must stop remaining files in the batch"
            );
            assert!(
                error_dialog::shown_details(host.app()).is_none(),
                "portal response 1 (cancelled) must not show an error dialog"
            );

            // Response code 2 (portal error) stops remaining files and shows an error dialog.
            portal.clear_calls();
            portal.queue_reply(MockReply::failed());
            let files = batch();
            host.runtime().update(move |app: &mut App, _: &mut Tx| {
                super::launch::launch_with_portal(files, true, app.open_with.later.clone());
            });
            assert!(
                host.run_until(PATIENCE, |h| error_dialog::shown_details(h.app()).is_some()),
                "portal response 2 must surface error dialog"
            );
            while host.turn() {}
            assert_eq!(
                portal.calls().len(),
                1,
                "portal failure must stop remaining files in the batch"
            );
            let (_, _, title, _, detail) =
                error_dialog::shown_details(host.app()).expect("portal failure dialog");
            assert_eq!(title, "Unable to open file");
            assert!(!detail.is_empty());
        },
    );
}

fn encode_solid_png(width: u32, height: u32, rgba: [u8; 4]) -> Vec<u8> {
    let image = image::RgbaImage::from_pixel(width, height, image::Rgba(rgba));
    let mut bytes = std::io::Cursor::new(Vec::new());
    image
        .write_to(&mut bytes, image::ImageFormat::Png)
        .expect("encode png");
    bytes.into_inner()
}

struct IconFixtures {
    direct_png: std::path::PathBuf,
    themed_png: std::path::PathBuf,
}

fn install_icon_test_apps(data_dir: &Path) -> IconFixtures {
    let user_data = glib::user_data_dir();
    let apps_dir = user_data.join("applications");
    std::fs::create_dir_all(&apps_dir).expect("applications dir");
    let config_dir = glib::user_config_dir();
    std::fs::create_dir_all(&config_dir).expect("config dir");

    let direct_dir = user_data.join("direct-icons");
    std::fs::create_dir_all(&direct_dir).expect("direct icon dir");
    let direct_png = direct_dir.join("direct-red.png");
    std::fs::write(&direct_png, encode_solid_png(32, 32, [220, 40, 40, 255]))
        .expect("write direct png");
    let direct_svg = direct_dir.join("direct-green.svg");
    std::fs::write(
        &direct_svg,
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="48" height="48"><rect width="48" height="48" fill="#18a34a"/></svg>"##,
    )
    .expect("write direct svg");

    let themed_png_dir = data_dir.join("icons/hicolor/48x48/apps");
    std::fs::create_dir_all(&themed_png_dir).expect("hicolor 48x48 dir");
    let themed_png = themed_png_dir.join("demo-app.png");
    std::fs::write(&themed_png, encode_solid_png(48, 48, [30, 100, 220, 255]))
        .expect("write themed png");

    let themed_svg_dir = data_dir.join("icons/hicolor/scalable/apps");
    std::fs::create_dir_all(&themed_svg_dir).expect("hicolor scalable dir");
    let themed_svg = themed_svg_dir.join("demo-vec.svg");
    std::fs::write(
        &themed_svg,
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="64" height="64"><circle cx="32" cy="32" r="28" fill="#eab308"/></svg>"##,
    )
    .expect("write themed svg");

    let missing_file = direct_dir.join("does-not-exist.png");
    let specs: [(&str, &str, Option<String>); 7] = [
        (
            "demo-file-png.desktop",
            "Demo File PNG",
            Some(direct_png.to_string_lossy().into_owned()),
        ),
        (
            "demo-file-svg.desktop",
            "Demo File SVG",
            Some(direct_svg.to_string_lossy().into_owned()),
        ),
        (
            "demo-themed-png.desktop",
            "Demo Themed PNG",
            Some("demo-app".to_owned()),
        ),
        (
            "demo-themed-svg.desktop",
            "Demo Themed SVG",
            Some("demo-vec".to_owned()),
        ),
        (
            "demo-missing-themed.desktop",
            "Demo Missing Themed",
            Some("strata-nonexistent-icon-xyz".to_owned()),
        ),
        (
            "demo-missing-file.desktop",
            "Demo Missing File",
            Some(missing_file.to_string_lossy().into_owned()),
        ),
        ("demo-no-icon.desktop", "Demo No Icon", None),
    ];

    let mut ids = Vec::new();
    for (id, name, icon) in specs {
        let icon_line = icon
            .map(|value| format!("Icon={value}\n"))
            .unwrap_or_default();
        std::fs::write(
            apps_dir.join(id),
            format!(
                "[Desktop Entry]\nType=Application\nName={name}\nExec=/bin/true %U\nMimeType=text/plain;\n{icon_line}"
            ),
        )
        .expect("write desktop entry");
        ids.push(id);
    }
    let joined = ids.join(";");
    std::fs::write(
        config_dir.join("mimeapps.list"),
        format!("[Added Associations]\ntext/plain={joined};\n"),
    )
    .expect("write mimeapps.list");

    IconFixtures {
        direct_png,
        themed_png,
    }
}

fn row_icon_role(host: &Offscreen, app_id: &str) -> Option<&'static str> {
    let form = host.app().open_with.form.as_ref()?;
    let index = form
        .entries
        .iter()
        .position(|entry| entry.app.id().as_deref() == Some(app_id))?;
    let key = super::view::icon_key(form.generation, index);
    host.runtime_ref()
        .elements()
        .into_iter()
        .find(|el| el.key.as_deref() == Some(key.as_str()))
        .map(|el| el.role)
}

fn cached_entry_image(host: &Offscreen, app_id: &str) -> Option<rune::Image> {
    let form = host.app().open_with.form.as_ref()?;
    let entry = form
        .entries
        .iter()
        .find(|entry| entry.app.id().as_deref() == Some(app_id))?;
    let spec = entry.icon.as_ref()?;
    host.app().open_with.icons.cached_image(
        spec,
        host.app().look.icon_size.lg,
        host.runtime_ref().window_scale(),
    )
}

#[test]
fn chooser_resolves_file_and_themed_app_icons_and_falls_back_when_missing() {
    let data_dirs = tempfile::tempdir().expect("isolated XDG_DATA_DIRS");
    if Path::new("/usr/share/mime").exists() {
        std::os::unix::fs::symlink("/usr/share/mime", data_dirs.path().join("mime"))
            .expect("link mime database");
    }
    let data_path = data_dirs.path().to_path_buf();
    in_own_process(
        &format!(
            "{MODULE}::chooser_resolves_file_and_themed_app_icons_and_falls_back_when_missing"
        ),
        &[("XDG_DATA_DIRS", data_path.as_os_str())],
        || {
            let active_data_dir = std::path::PathBuf::from(
                std::env::var_os("XDG_DATA_DIRS").expect("isolated XDG_DATA_DIRS in child"),
            );
            let fixtures = install_icon_test_apps(&active_data_dir);
            let settings = startup::load_settings();
            let ui = UiThread::claim().expect("the UI thread");
            let mut host = Offscreen::new(ui, settings);
            let folder = fixture();
            open_fixture(&mut host, folder.path());
            open_chooser_for_todo(&mut host, folder.path());

            let resolved_ids = [
                "demo-file-png.desktop",
                "demo-file-svg.desktop",
                "demo-themed-png.desktop",
                "demo-themed-svg.desktop",
            ];
            let fallback_ids = [
                "demo-missing-themed.desktop",
                "demo-missing-file.desktop",
                "demo-no-icon.desktop",
            ];

            let settled = host.run_until(PATIENCE, |h| {
                resolved_ids
                    .iter()
                    .all(|id| row_icon_role(h, id) == Some("image"))
                    && fallback_ids
                        .iter()
                        .all(|id| row_icon_role(h, id) == Some("icon"))
            });
            if !settled {
                let diag: Vec<_> = resolved_ids
                    .iter()
                    .chain(fallback_ids.iter())
                    .map(|id| {
                        let role = row_icon_role(&host, id);
                        let img = cached_entry_image(&host, id)
                            .map(|im| (im.is_ready(), im.size(), im.error().map(|e| e.0.clone())));
                        (*id, role, img)
                    })
                    .collect();
                panic!("icons did not settle as expected: {diag:#?}");
            }

            // Each resolved app renders its own distinct decoded icon pixels.
            let mut signatures = HashSet::new();
            for id in resolved_ids {
                let image = cached_entry_image(&host, id).expect("cached resolved image");
                let size = image.size().expect("decoded icon dimensions");
                assert!(size[0] > 0 && size[1] > 0, "{id} decoded empty");
                signatures.insert(image.pixels().signature());
            }
            assert_eq!(
                signatures.len(),
                resolved_ids.len(),
                "distinct app icons must produce distinct decoded pixel buffers"
            );

            // Deleting source files after first render must keep cached icons intact across rebuilds.
            let file_png_id = cached_entry_image(&host, "demo-file-png.desktop")
                .expect("cached file png")
                .id();
            let themed_png_id = cached_entry_image(&host, "demo-themed-png.desktop")
                .expect("cached themed png")
                .id();
            std::fs::remove_file(&fixtures.direct_png).expect("remove direct png");
            std::fs::remove_file(&fixtures.themed_png).expect("remove themed png");

            for ch in "demo".chars() {
                press_key(&mut host, Key::Text(ch.to_string()));
            }
            press_key(&mut host, Key::Escape);

            assert_eq!(row_icon_role(&host, "demo-file-png.desktop"), Some("image"));
            assert_eq!(
                row_icon_role(&host, "demo-themed-png.desktop"),
                Some("image")
            );
            assert_eq!(
                cached_entry_image(&host, "demo-file-png.desktop")
                    .expect("still cached")
                    .id(),
                file_png_id
            );
            assert_eq!(
                cached_entry_image(&host, "demo-themed-png.desktop")
                    .expect("still cached")
                    .id(),
                themed_png_id
            );
        },
    );
}

#[test]
fn bytes_icon_and_hidpi_svg_icon_resolve_through_icon_store() {
    crate::test_support::hosted(
        MODULE,
        "bytes_icon_and_hidpi_svg_icon_resolve_through_icon_store",
        |host| {
            let store = &host.app().open_with.icons;
            let bytes = glib::Bytes::from_owned(encode_solid_png(40, 20, [10, 180, 220, 255]));
            let bytes_icon: gio::Icon = gio::BytesIcon::new(&bytes).upcast();
            let bytes_spec =
                super::icons::IconSpec::from_gicon(&bytes_icon).expect("bytes icon spec");
            let decoded = store.resolve(None, &bytes_spec, 20.0, 1.0);
            assert_eq!(decoded.wait(), Ok([20, 10]));
            let _ = store.resolve(None, &bytes_spec, 20.0, 2.0);
            let decoded_2x = store
                .cached_image(&bytes_spec, 20.0, 2.0)
                .expect("2x bytes icon cached");
            assert_eq!(decoded_2x.wait(), Ok([40, 20]));
            assert_eq!(
                store.resolve(None, &bytes_spec, 20.0, 2.0).size(),
                Some([40, 20])
            );

            let dir = tempfile::tempdir().expect("svg icon dir");
            let svg_path = dir.path().join("sharp.svg");
            std::fs::write(
                &svg_path,
                r##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24"><rect width="24" height="24" fill="#6366f1"/></svg>"##,
            )
            .expect("write svg");
            let file_icon: gio::Icon = gio::FileIcon::new(&gio::File::for_path(&svg_path)).upcast();
            let svg_spec = super::icons::IconSpec::from_gicon(&file_icon).expect("file icon spec");

            let at_1x = store.resolve(None, &svg_spec, 20.0, 1.0);
            assert_eq!(at_1x.wait(), Ok([20, 20]));
            let _ = store.resolve(None, &svg_spec, 20.0, 2.0);
            let at_2x = store
                .cached_image(&svg_spec, 20.0, 2.0)
                .expect("2x svg icon cached");
            assert_eq!(at_2x.wait(), Ok([40, 40]));
            assert_eq!(
                store.resolve(None, &svg_spec, 20.0, 2.0).size(),
                Some([40, 40])
            );
        },
    );
}

fn install_windowed_cache_test_apps() {
    let user_data = glib::user_data_dir();
    let apps_dir = user_data.join("applications");
    std::fs::create_dir_all(&apps_dir).expect("applications dir");
    let config_dir = glib::user_config_dir();
    std::fs::create_dir_all(&config_dir).expect("config dir");

    let svg_path = user_data.join("scale-test.svg");
    std::fs::write(
        &svg_path,
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24"><rect width="24" height="24" fill="#2563eb"/></svg>"##,
    )
    .expect("write scale svg");

    for (id, name, icon) in [
        (
            "demo-scale-svg.desktop",
            "Demo Scale SVG",
            svg_path.to_string_lossy().into_owned(),
        ),
        (
            "demo-missing-windowed.desktop",
            "Demo Missing Windowed",
            "strata-nonexistent-windowed-icon".to_owned(),
        ),
    ] {
        std::fs::write(
            apps_dir.join(id),
            format!(
                "[Desktop Entry]\nType=Application\nName={name}\nExec=/bin/true %U\nMimeType=text/plain;\nIcon={icon}\n"
            ),
        )
        .expect("write desktop entry");
    }
    std::fs::write(
        config_dir.join("mimeapps.list"),
        "[Added Associations]\ntext/plain=demo-scale-svg.desktop;demo-missing-windowed.desktop;\n",
    )
    .expect("write mimeapps.list");
}

#[test]
fn window_image_cache_settles_fallback_and_scale_change_through_poll() {
    use std::sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    };

    let data_dirs = tempfile::tempdir().expect("isolated XDG_DATA_DIRS");
    if Path::new("/usr/share/mime").exists() {
        std::os::unix::fs::symlink("/usr/share/mime", data_dirs.path().join("mime"))
            .expect("link mime database");
    }
    let data_path = data_dirs.path().to_path_buf();
    in_own_process(
        &format!("{MODULE}::window_image_cache_settles_fallback_and_scale_change_through_poll"),
        &[("XDG_DATA_DIRS", data_path.as_os_str())],
        || {
            install_windowed_cache_test_apps();
            let settings = startup::load_settings();
            let ui = UiThread::claim().expect("the UI thread");
            let mut host = Offscreen::new(ui, settings);

            // Mirror `host/windowed.rs`: bind a shared window ImageCache whose waker only wakes
            // the loop without pushing a `Later` commit, exercising `OpenWith`'s `Part::poll`.
            let scheduled = Arc::new(AtomicBool::new(false));
            host.app_mut()
                .window
                .set_image_cache(Arc::new(rune::ImageCache::new(Arc::new(move || {
                    if !scheduled.swap(true, Ordering::AcqRel) {
                        let flag = Arc::clone(&scheduled);
                        glib::MainContext::default().invoke(move || {
                            flag.store(false, Ordering::Release);
                        });
                    }
                }))));

            let folder = fixture();
            open_fixture(&mut host, folder.path());
            open_chooser_for_todo(&mut host, folder.path());

            // Without any user input, the missing icon settles to `FileCode` (`role == "icon"`)
            // and the SVG icon settles at 1x and paints into the atlas.
            assert!(
                host.run_until(PATIENCE, |h| {
                    row_icon_role(h, "demo-missing-windowed.desktop") == Some("icon")
                        && row_icon_role(h, "demo-scale-svg.desktop") == Some("image")
                        && cached_entry_image(h, "demo-scale-svg.desktop").is_some_and(|img| {
                            img.size() == Some([20, 20])
                                && h.runtime_ref().images.has_slot(img.pixels(), 0)
                        })
                }),
                "window ImageCache must settle both missing fallback and 1x icon via Part::poll"
            );

            // Changing display scale 1.0 -> 2.0 must settle and swap the 2x Pixels into the atlas
            // via `Part::poll` without any further user input.
            let viewport = host.runtime_ref().window_viewport();
            host.runtime().set_viewport(viewport, 2.0);
            assert!(
                host.run_until(PATIENCE, |h| {
                    cached_entry_image(h, "demo-scale-svg.desktop").is_some_and(|img| {
                        img.size() == Some([40, 40])
                            && h.runtime_ref().images.has_slot(img.pixels(), 0)
                    })
                }),
                "scale change 1x -> 2x must swap newly decoded 2x icon into atlas via Part::poll"
            );
        },
    );
}

fn settle_async_fallbacks(host: &mut Offscreen) {
    let settle_until = std::time::Instant::now() + std::time::Duration::from_millis(80);
    while std::time::Instant::now() < settle_until {
        host.turn();
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

fn trigger_open(host: &mut Offscreen, location: &Location, times: usize) {
    let loc = location.clone();
    host.runtime().update(move |app: &mut App, _: &mut Tx| {
        for _ in 0..times {
            super::open_location_at(app, &loc, None);
        }
    });
}

fn write_unassociated_file(folder: &Path) -> Location {
    let path = folder.join("unassociated.bin");
    std::fs::write(&path, [0x00_u8, 0x01, 0x02, 0x03]).expect("write unassociated file");
    let info = gio::File::for_path(&path)
        .query_info(
            "standard::content-type",
            gio::FileQueryInfoFlags::NONE,
            gio::Cancellable::NONE,
        )
        .expect("unassociated info");
    let mime = info.content_type().expect("unassociated content type");
    assert!(
        gio::AppInfo::default_for_type(&mime, false).is_none(),
        "test fixture must have no default handler for {mime}"
    );
    Location::local(path)
}

#[test]
fn fallback_chooser_opens_once_on_double_activation_and_preserves_search_input() {
    hosted_with_apps(
        "fallback_chooser_opens_once_on_double_activation_and_preserves_search_input",
        |mut host, _log| {
            let folder = fixture();
            let unassociated = write_unassociated_file(folder.path());
            open_fixture(&mut host, folder.path());

            // Rapid double activation spawns two fallback reads; only the first may open the chooser.
            trigger_open(&mut host, &unassociated, 2);
            assert!(
                host.run_until(PATIENCE, |h| h.app().open_with.open),
                "fallback chooser opened on unassociated file"
            );
            settle_async_fallbacks(&mut host);
            assert_eq!(
                host.app().open_with.opened,
                1,
                "double activation must open the fallback chooser only once"
            );

            // Typing into the open chooser must not be wiped by another fallback completion.
            for ch in "beta".chars() {
                press_key(&mut host, Key::Text(ch.to_string()));
            }
            assert_eq!(search_text(&host), "beta");
            trigger_open(&mut host, &unassociated, 1);
            settle_async_fallbacks(&mut host);
            assert!(host.app().open_with.open);
            assert_eq!(host.app().open_with.opened, 1);
            assert_eq!(
                search_text(&host),
                "beta",
                "late fallback completion must preserve existing search query"
            );

            // First Escape clears search; second closes the chooser.
            press_key(&mut host, Key::Escape);
            press_key(&mut host, Key::Escape);
            assert!(!host.app().open_with.open);

            // Hidden window or foreign modal blocks fallback activation.
            host.runtime()
                .update(|app, tx| shell::window_shown(app, false, tx));
            trigger_open(&mut host, &unassociated, 1);
            settle_async_fallbacks(&mut host);
            assert!(!host.app().open_with.open);
            assert_eq!(host.app().open_with.opened, 1);
            host.runtime()
                .update(|app, tx| shell::window_shown(app, true, tx));

            host.runtime().update(|app, _| {
                error_dialog::show(app, error_dialog::Error::new("Busy", "Another dialog"));
            });
            while host.turn() {}
            trigger_open(&mut host, &unassociated, 1);
            settle_async_fallbacks(&mut host);
            assert!(!host.app().open_with.open);
            assert_eq!(host.app().open_with.opened, 1);
            press_key(&mut host, Key::Escape);
            assert!(!shell::modal_open(host.app()));

            // Control cases: reopening after closing and explicit Open With still work normally.
            trigger_open(&mut host, &unassociated, 1);
            assert!(
                host.run_until(PATIENCE, |h| h.app().open_with.open),
                "fallback chooser reopens after being closed"
            );
            assert_eq!(host.app().open_with.opened, 2);
            press_key(&mut host, Key::Escape);
            assert!(!host.app().open_with.open);

            open_chooser_for_todo(&mut host, folder.path());
            assert!(host.app().open_with.open);
            assert_eq!(host.app().open_with.opened, 3);
        },
    );
}

struct AdminOrLocalSource;

impl strata_fs::services::FileSource for AdminOrLocalSource {
    fn validate_location(
        &self,
        location: &Location,
    ) -> Result<(), strata_fs::services::LocationValidationError> {
        if location.is_administrator() {
            return Ok(());
        }
        strata_fs::adapters::LocalFileSource.validate_location(location)
    }

    fn enumerate(
        &self,
        request: strata_fs::services::DirectoryRequest,
        emit: std::rc::Rc<dyn Fn(strata_fs::services::DirectoryEvent)>,
    ) -> strata_fs::services::LoadHandle {
        use strata_core::model::{EntryKind, FileEntry, MetadataValue};
        use strata_fs::services::{DirectoryEvent, LoadHandle};
        if !request.location.is_administrator() {
            return strata_fs::adapters::LocalFileSource.enumerate(request, emit);
        }
        let entry = FileEntry {
            location: Location::uri("admin:///etc/hosts"),
            thumbnail_path: None,
            native_name: std::ffi::OsString::from("hosts"),
            display_name: "hosts".to_owned(),
            kind: EntryKind::File,
            size: MetadataValue::Unknown,
            modified_unix_seconds: MetadataValue::Unknown,
            created_unix_seconds: MetadataValue::Unknown,
            recent_unix_seconds: MetadataValue::Unknown,
            recent_uri: None,
            mode: MetadataValue::Unknown,
            image_dimensions: MetadataValue::Unknown,
            child_count: MetadataValue::Unknown,
            duration_seconds: MetadataValue::Unknown,
            listable: MetadataValue::Known(true),
            is_hidden: false,
        };
        emit(DirectoryEvent::Batch {
            request_id: request.id,
            entries: vec![entry],
        });
        emit(DirectoryEvent::Finished {
            request_id: request.id,
            truncated: false,
            can_trash: Some(false),
            can_delete: Some(true),
        });
        LoadHandle::new(|| {})
    }
}

fn footer_flash(host: &Offscreen) -> Option<String> {
    let tree = host.tree();
    crate::test_support::view::all(&tree, &|node| node["key"] == "footer-flash")
        .first()
        .map(|node| crate::test_support::view::text(node, "name"))
}

fn bind_default_open_with(host: &mut Offscreen) {
    host.runtime().update(|app: &mut App, _: &mut Tx| {
        shell::saved(app).change(|settings| {
            settings.tenxer_mode = false;
            settings.show_keybinding_hints = false;
            settings.keymap.default.insert(
                strata_desktop::keys::bindings::OPEN_WITH.id().to_owned(),
                toml::Value::Array(vec![toml::Value::String("<Control><Shift>o".to_owned())]),
            );
        });
        shell::live_keys(app).follow(shell::preferences(app));
    });
    while host.turn() {}
}

fn press_default_open_with(host: &mut Offscreen) {
    send_key(
        host,
        KeyEvent {
            key: Key::Command('o'),
            mods: Mods {
                ctrl: true,
                cmd: true,
                shift: true,
                ..Mods::default()
            },
        },
    );
    while host.turn() {}
}

fn open_location_and_focus(host: &mut Offscreen, location: Location, select_name: Option<&str>) {
    let target = location.clone();
    host.app().open(location);
    assert!(
        host.run_until(PATIENCE, |h| {
            h.app().browser().active_location().as_ref() == Some(&target)
                && h.app()
                    .browser()
                    .column_snapshot(0)
                    .is_some_and(|col| !col.loading)
        }),
        "location listed: {target:?}"
    );
    while host.turn() {}
    let name = select_name.map(str::to_owned);
    host.runtime().update(move |app: &mut App, tx: &mut Tx| {
        if let Some(name) = name {
            app.browser.select_entries_by_name_at(0, &[name]);
        }
        shell::settle(app, tx);
        tx.focus(crate::columns::VIEW, true);
    });
    while host.turn() {}
}

fn assert_refusal_flash(
    host: &mut Offscreen,
    location: Location,
    select_name: Option<&str>,
    expected: &str,
) {
    open_location_and_focus(host, location, select_name);
    press_default_open_with(host);
    assert!(
        host.run_until(PATIENCE, |h| footer_flash(h).as_deref() == Some(expected)),
        "expected refusal flash {expected:?}, got {:?}",
        footer_flash(host)
    );
    assert!(!host.app().open_with.open);
    host.runtime()
        .frame(strata_components::filter_bar::FLASH_FOR + 0.1);
    while host.turn() {}
    assert_eq!(
        footer_flash(host),
        None,
        "footer flash must clear after FLASH_FOR in default mode"
    );
}

#[test]
fn default_map_open_with_flashes_refusals_in_footer_and_opens_valid_file() {
    let data_dirs = tempfile::tempdir().expect("isolated XDG_DATA_DIRS");
    if Path::new("/usr/share/mime").exists() {
        std::os::unix::fs::symlink("/usr/share/mime", data_dirs.path().join("mime"))
            .expect("link mime database");
    }
    in_own_process(
        &format!("{MODULE}::default_map_open_with_flashes_refusals_in_footer_and_opens_valid_file"),
        &[("XDG_DATA_DIRS", data_dirs.path().as_os_str())],
        || {
            let _log = install_fake_apps();
            let settings = startup::load_settings();
            let ui = UiThread::claim().expect("the UI thread");
            let mut host =
                Offscreen::with_source(std::rc::Rc::new(AdminOrLocalSource), ui, settings);
            bind_default_open_with(&mut host);

            let empty = tempfile::tempdir().expect("empty folder");
            let files = tempfile::tempdir().expect("files folder");
            std::fs::write(files.path().join("note.txt"), "hello").expect("write note.txt");
            std::os::unix::fs::symlink(
                files.path().join("missing-target"),
                files.path().join("broken-link"),
            )
            .expect("create broken symlink");

            for (location, selected, expected) in [
                (Location::local(empty.path()), None, "Nothing to open"),
                (
                    Location::local(files.path()),
                    Some("broken-link"),
                    "Broken symbolic links cannot be opened with an application",
                ),
                (
                    Location::uri("admin:///etc"),
                    Some("hosts"),
                    super::launch::ADMINISTRATOR_OPEN_REFUSAL,
                ),
            ] {
                assert_refusal_flash(&mut host, location, selected, expected);
            }

            // Control case: valid file opens the chooser normally without flashing a refusal.
            open_location_and_focus(&mut host, Location::local(files.path()), Some("note.txt"));
            press_default_open_with(&mut host);
            assert!(
                host.run_until(PATIENCE, |h| h.app().open_with.open),
                "bound OPEN_WITH in default map must open chooser for valid file"
            );
            assert_eq!(footer_flash(&host), None);
        },
    );
}
