// SPDX-License-Identifier: MIT

use rune::{Key, KeyEvent, Mods, Tx};
use strata_core::model::Location;

use crate::{
    App,
    host::offscreen::Offscreen,
    shell,
    test_support::{
        PATIENCE, folder_of, hosted, send_key,
        view::{all, text},
    },
};

const MODULE: &str = "footer::tests";

/// Every selected file's size known: each file holds its three-byte name.
const EVERY_SIZE: &str = "64 files selected (192 B)";

fn press(host: &mut Offscreen, key: Key, mods: Mods) {
    send_key(host, KeyEvent { key, mods });
    while host.turn() {}
}

fn shift() -> Mods {
    Mods {
        shift: true,
        ..Mods::default()
    }
}

/// The count the footer draws, and its accessible description.
fn drawn_with_description(host: &Offscreen) -> Option<(String, String)> {
    let tree = host.tree();
    let count = all(&tree, &|node| node["key"] == "footer-count");
    count
        .first()
        .map(|node| (text(node, "name"), text(node, "description")))
}

/// The count the footer draws.
fn drawn(host: &Offscreen) -> Option<String> {
    drawn_with_description(host).map(|(name, _)| name)
}

fn counts_every_size(host: &Offscreen) -> bool {
    drawn(host).as_deref() == Some(EVERY_SIZE)
}

fn short_listing(host: &mut Offscreen) -> tempfile::TempDir {
    host.runtime().set_viewport((800.0, 300.0), 1.0);
    let names: Vec<String> = (0..64).map(|n| format!("f{n:02}")).collect();
    let folder = folder_of(&names.iter().map(String::as_str).collect::<Vec<_>>());
    std::fs::create_dir(folder.path().join("a-folder")).expect("folder");
    host.app().open(Location::local(folder.path()));
    let counted = |host: &Offscreen| host.app().browser().column_entry_counts(0).is_some();
    assert!(host.run_until(PATIENCE, counted), "the folder's listing");
    while host.turn() {}
    host.runtime().update(|app: &mut App, tx: &mut Tx| {
        let view = shell::view_focus(app).expect("a view").to_owned();
        tx.focus(view, true);
    });
    while host.turn() {}
    press(host, Key::Down, Mods::default());
    folder
}

#[test]
fn a_selection_counts_its_files_with_the_sizes_of_rows_never_shown() {
    hosted(
        MODULE,
        "a_selection_counts_its_files_with_the_sizes_of_rows_never_shown",
        |mut host| {
            let _folder = short_listing(&mut host);
            press(&mut host, Key::End, shift());
            assert!(
                host.run_until(PATIENCE, counts_every_size),
                "the count has every selected file's size: {:?}",
                drawn(&host)
            );
        },
    );
}

#[test]
fn a_reload_while_the_sizes_are_out_asks_for_them_again() {
    hosted(
        MODULE,
        "a_reload_while_the_sizes_are_out_asks_for_them_again",
        |mut host| {
            let _folder = short_listing(&mut host);
            send_key(
                &mut host,
                KeyEvent {
                    key: Key::End,
                    mods: shift(),
                },
            );
            // Two frames and no GLib dispatch: the count has asked, and no fill has landed.
            shell::publish(&mut host.runtime().state);
            host.runtime().frame(0.0);
            host.runtime().frame(0.0);
            host.runtime()
                .update(|app: &mut App, _: &mut Tx| app.browser().reload_active());
            assert!(
                host.run_until(PATIENCE, counts_every_size),
                "the count has every selected file's size after the reload: {:?}",
                drawn(&host)
            );
        },
    );
}

fn ctrl() -> Mods {
    Mods {
        ctrl: true,
        ..Mods::default()
    }
}

fn clipboard_badge(host: &Offscreen) -> Option<(String, String)> {
    let tree = host.tree();
    let badge = all(&tree, &|node| node["key"] == "footer-clipboard");
    badge
        .first()
        .map(|node| (text(node, "name"), text(node, "description")))
}

fn footer_present(host: &Offscreen) -> bool {
    let tree = host.tree();
    !all(&tree, &|node| node["key"] == "footer").is_empty()
}

fn run_cmd(host: &mut Offscreen, id: &'static str, on: crate::commands::On) {
    host.runtime().update(move |app, tx| {
        let _ = crate::commands::run(app, id, on, tx);
    });
    while host.turn() {}
}

fn set_paste_keys(host: &mut Offscreen, keys: &[&str]) {
    let values: Vec<String> = keys.iter().map(|s| (*s).to_owned()).collect();
    host.runtime().update(move |app, _| {
        shell::saved(app).change(|s| {
            s.keymap.default.insert("paste".to_owned(), values.into());
        });
    });
    while host.turn() {}
}

#[test]
fn clipboard_badge_follows_copy_cut_paste_and_text_copy() {
    hosted(
        MODULE,
        "clipboard_badge_follows_copy_cut_paste_and_text_copy",
        |mut host| {
            let folder = folder_of(&["note.txt"]);
            let dest = folder.path().join("dest");
            std::fs::create_dir(&dest).expect("dest folder");
            host.app().open(Location::local(folder.path()));
            assert!(host.run_until(PATIENCE, |h| {
                h.app().browser().column_entry_counts(0).is_some()
            }));
            while host.turn() {}

            let note_id =
                shell::id_of(host.app(), &Location::local(folder.path().join("note.txt")));
            assert_eq!(clipboard_badge(&host), None);

            run_cmd(&mut host, "copy", crate::commands::On::Row((0, note_id)));
            assert_eq!(
                clipboard_badge(&host),
                Some((
                    "Files on clipboard".to_owned(),
                    "Press Ctrl+V to paste into a supported directory.".to_owned(),
                ))
            );

            run_cmd(
                &mut host,
                "paste",
                crate::commands::On::Place(Location::local(&dest)),
            );
            assert!(host.run_until(PATIENCE, |_| dest.join("note.txt").exists()));
            while host.turn() {}
            assert!(
                clipboard_badge(&host).is_some(),
                "pasting a copy keeps the clipboard badge"
            );
            std::fs::remove_file(dest.join("note.txt")).expect("cleanup copy");

            run_cmd(
                &mut host,
                "copy-path",
                crate::commands::On::Row((0, note_id)),
            );
            assert_eq!(
                clipboard_badge(&host),
                None,
                "copying text clears the files badge"
            );

            run_cmd(&mut host, "cut", crate::commands::On::Row((0, note_id)));
            assert!(clipboard_badge(&host).is_some());

            run_cmd(
                &mut host,
                "paste",
                crate::commands::On::Place(Location::local(&dest)),
            );
            assert!(host.run_until(PATIENCE, |_| dest.join("note.txt").exists()));
            while host.turn() {}
            assert_eq!(
                clipboard_badge(&host),
                None,
                "consuming a cut withdraws the clipboard badge"
            );
        },
    );
}

#[test]
fn clipboard_badge_keeps_footer_visible_without_hints_and_follows_paste_keymap() {
    hosted(
        MODULE,
        "clipboard_badge_keeps_footer_visible_without_hints_and_follows_paste_keymap",
        |mut host| {
            let folder = folder_of(&["alpha.txt"]);
            let alpha = Location::local(folder.path().join("alpha.txt"));
            host.runtime().update(|app, _| {
                shell::saved(app).change(|s| s.show_keybinding_hints = false);
            });
            while host.turn() {}
            assert!(!footer_present(&host));

            let seed = alpha.clone();
            host.runtime()
                .update(move |app, _| crate::clipboard::write_test_files(app, &[seed]));
            while host.turn() {}
            assert!(
                footer_present(&host) && clipboard_badge(&host).is_some(),
                "clipboard badge alone reveals the footer when hints and count are absent"
            );

            run_cmd(&mut host, "copy-path", crate::commands::On::Place(alpha));
            assert!(
                !footer_present(&host),
                "clearing file clipboard hides the footer again"
            );

            host.app().open(Location::local(folder.path()));
            assert!(host.run_until(PATIENCE, |h| {
                h.app().browser().column_entry_counts(0).is_some()
            }));
            while host.turn() {}
            host.app().browser().select(0, 0);
            while host.turn() {}
            press(&mut host, Key::Command('c'), ctrl());

            set_paste_keys(&mut host, &["<Control><Shift>v"]);
            assert_eq!(
                clipboard_badge(&host),
                Some((
                    "Files on clipboard".to_owned(),
                    "Press Ctrl+Shift+V to paste into a supported directory.".to_owned(),
                ))
            );

            set_paste_keys(&mut host, &[]);
            assert_eq!(
                clipboard_badge(&host),
                Some(("Files on clipboard".to_owned(), String::new()))
            );
        },
    );
}

fn fixture_with_folder_and_two_files(host: &mut Offscreen) -> tempfile::TempDir {
    let dir = tempfile::tempdir().expect("fixture dir");
    std::fs::write(dir.path().join("one.txt"), "one").expect("one.txt");
    std::fs::write(dir.path().join("two.txt"), "two").expect("two.txt");
    std::fs::create_dir(dir.path().join("folder")).expect("folder");
    host.app().open(Location::local(dir.path()));
    assert!(
        host.run_until(PATIENCE, |h| {
            h.app().browser().column_entry_counts(0).map(|c| c.total) == Some(3)
        }),
        "fixture folder listed"
    );
    while host.turn() {}
    dir
}

fn position_of(host: &Offscreen, name: &str) -> usize {
    (0..3)
        .find(|&pos| {
            host.app()
                .browser()
                .entry_at(0, pos)
                .is_some_and(|entry| entry.display_name == name)
        })
        .expect("entry position")
}

fn wait_count(host: &mut Offscreen, expected: &str) {
    assert!(
        host.run_until(PATIENCE, |h| drawn(h).as_deref() == Some(expected)),
        "expected footer count {expected:?}, got {:?}",
        drawn(host)
    );
}

fn wait_count_with_date(host: &mut Offscreen, prefix: &str) {
    let fallback = format!("{prefix}—");
    assert!(
        host.run_until(PATIENCE, |h| {
            drawn(h)
                .as_deref()
                .is_some_and(|s| s.starts_with(prefix) && s != fallback)
        }),
        "expected footer count starting with {prefix:?} and a filled date, got {:?}",
        drawn(host)
    );
}

#[test]
fn single_selection_mode_switches_and_empty_folder_match_gtk() {
    hosted(
        MODULE,
        "single_selection_mode_switches_and_empty_folder_match_gtk",
        |mut host| {
            let dir = fixture_with_folder_and_two_files(&mut host);
            host.app().browser().set_selection(0, &[], None);
            while host.turn() {}
            assert_eq!(
                drawn_with_description(&host),
                Some(("3 items".to_owned(), "2 files, 1 folder".to_owned()))
            );

            let folder = position_of(&host, "folder");
            let one = position_of(&host, "one.txt");
            let two = position_of(&host, "two.txt");

            host.app()
                .browser()
                .set_selection(0, &[one, two], Some(two));
            wait_count(&mut host, "2 files selected (6 B)");

            host.app().browser().set_selection(0, &[0, 1, 2], Some(2));
            wait_count(&mut host, "1 folder, 2 files selected");

            for (cmd, shows_date) in [
                ("view-columns", true),
                ("view-icons", true),
                ("view-list", false),
            ] {
                run_cmd(&mut host, cmd, crate::commands::On::Focus);
                host.app()
                    .browser()
                    .set_selection(0, &[folder], Some(folder));
                if shows_date {
                    wait_count_with_date(&mut host, "folder — ");
                } else {
                    wait_count(&mut host, "folder");
                }

                host.app().browser().set_selection(0, &[one], Some(one));
                if shows_date {
                    wait_count_with_date(&mut host, "one.txt (3 B) — ");
                } else {
                    wait_count(&mut host, "one.txt (3 B)");
                }
                assert_eq!(
                    drawn_with_description(&host).map(|(_, d)| d).as_deref(),
                    Some(
                        "1 of 3 items selected. Size includes selected files only; folder contents are not counted."
                    )
                );
            }

            // Live mode switch restyles the selected entry without reselecting.
            run_cmd(&mut host, "view-icons", crate::commands::On::Focus);
            wait_count_with_date(&mut host, "one.txt (3 B) — ");

            // Live date_format preference change updates the footer date format.
            host.runtime().update(|app, tx| {
                shell::saved(app).change(|s| s.date_format = "iso".to_owned());
                shell::sync_live_preferences(app, tx);
            });
            assert!(
                host.run_until(PATIENCE, |h| {
                    drawn(h).as_deref().is_some_and(|s| {
                        s.strip_prefix("one.txt (3 B) — ")
                            .is_some_and(|d| d.len() == 16 && d.contains('-') && d.contains(':'))
                    })
                }),
                "ISO date format should apply live: {:?}",
                drawn(&host)
            );

            // Empty folder shows "0 items".
            host.app().open(Location::local(dir.path().join("folder")));
            wait_count(&mut host, "0 items");
        },
    );
}

#[test]
fn active_filter_shows_result_count_and_escape_restores_selection_summary() {
    hosted(
        MODULE,
        "active_filter_shows_result_count_and_escape_restores_selection_summary",
        |mut host| {
            let _dir = fixture_with_folder_and_two_files(&mut host);
            let one = position_of(&host, "one.txt");
            host.app().browser().set_selection(0, &[one], Some(one));
            wait_count_with_date(&mut host, "one.txt (3 B) — ");

            run_cmd(&mut host, "filter", crate::commands::On::Focus);
            for ch in "one".chars() {
                send_key(
                    &mut host,
                    KeyEvent {
                        key: Key::Text(ch.to_string()),
                        mods: Mods::default(),
                    },
                );
            }
            wait_count(&mut host, "1 item");
            assert_eq!(
                drawn_with_description(&host).map(|(_, d)| d).as_deref(),
                Some("1 file, 0 folders")
            );

            for ch in "zzz".chars() {
                send_key(
                    &mut host,
                    KeyEvent {
                        key: Key::Text(ch.to_string()),
                        mods: Mods::default(),
                    },
                );
            }
            wait_count(&mut host, "0 items");
            assert_eq!(
                drawn_with_description(&host).map(|(_, d)| d).as_deref(),
                Some("0 files, 0 folders")
            );

            press(&mut host, Key::Escape, Mods::default());
            wait_count_with_date(&mut host, "one.txt (3 B) — ");
        },
    );
}

#[test]
fn columns_filter_blur_close_restores_selection_summary_immediately() {
    hosted(
        MODULE,
        "columns_filter_blur_close_restores_selection_summary_immediately",
        |mut host| {
            let _dir = fixture_with_folder_and_two_files(&mut host);
            let one = position_of(&host, "one.txt");
            host.app().browser().set_selection(0, &[one], Some(one));
            wait_count_with_date(&mut host, "one.txt (3 B) — ");

            run_cmd(&mut host, "filter", crate::commands::On::Focus);
            for ch in "one".chars() {
                send_key(
                    &mut host,
                    KeyEvent {
                        key: Key::Text(ch.to_string()),
                        mods: Mods::default(),
                    },
                );
            }
            wait_count(&mut host, "1 item");

            host.runtime().update(|_, tx| {
                tx.focus("footer-shortcuts", true);
            });
            host.runtime().frame(0.0);
            assert!(
                crate::filter::footer_counts(host.app()).is_some(),
                "focus committed on frame 1 before blur::follow runs"
            );
            host.runtime().frame(0.0);
            assert!(
                crate::filter::footer_counts(host.app()).is_none(),
                "blur::follow closed the filter on frame 2"
            );
            let text = drawn(&host).expect("footer count");
            assert!(
                text.starts_with("one.txt (3 B) — "),
                "blur-close frame should restore selection summary immediately, got {text:?}"
            );
        },
    );
}

#[test]
fn closing_filter_after_reload_still_fills_selected_sizes() {
    hosted(
        MODULE,
        "closing_filter_after_reload_still_fills_selected_sizes",
        |mut host| {
            let _folder = short_listing(&mut host);
            press(&mut host, Key::End, shift());
            assert!(host.run_until(PATIENCE, counts_every_size));

            run_cmd(&mut host, "filter", crate::commands::On::Focus);
            for ch in "f00".chars() {
                send_key(
                    &mut host,
                    KeyEvent {
                        key: Key::Text(ch.to_string()),
                        mods: Mods::default(),
                    },
                );
            }
            wait_count(&mut host, "1 item");

            let before = host.app().browser().column_request_id(0);
            host.runtime()
                .update(|app: &mut App, _: &mut Tx| app.browser().reload_active());
            assert!(
                host.run_until(PATIENCE, |h| {
                    h.app().browser().column_request_id(0) != before
                        && h.app().browser().column_entry_counts(0).map(|c| c.total) == Some(65)
                }),
                "reloaded listing while filtered"
            );
            while host.turn() {}

            press(&mut host, Key::Escape, Mods::default());
            assert!(
                host.run_until(PATIENCE, counts_every_size),
                "closing the filter must request missing metadata for selected rows: {:?}",
                drawn(&host)
            );
        },
    );
}

fn has_key(host: &Offscreen, key: &str) -> bool {
    let tree = host.tree();
    !all(&tree, &|node| node["key"] == key).is_empty()
}

fn footer_bar_order(host: &Offscreen) -> Vec<String> {
    let tree = host.tree();
    all(&tree, &|node| {
        node["key"] == "footer" || node["key"] == "chooser-footer"
    })
    .into_iter()
    .filter_map(|node| node["key"].as_str().map(str::to_owned))
    .collect()
}

fn write_instant_action() {
    let dir = strata_core::storage::config_directory()
        .join("actions")
        .join("noop");
    std::fs::create_dir_all(&dir).expect("action folder");
    let manifest = "schema_version = 1\nid = \"noop\"\nname = \"Noop\"\nmenu = \"top\"\n[when]\nkinds = [\"file\"]\n[run]\nruntime = \"command\"\nprogram = \"/bin/true\"\n";
    std::fs::write(dir.join("action.toml"), manifest).expect("action.toml");
}

fn enqueue_shared_job(browser: &mut Offscreen, chooser: &mut Offscreen, folder: &std::path::Path) {
    use strata_fs::services::{InvocationSource, JobRequest};

    browser.runtime().update(|app, _| {
        crate::custom_actions::shared_registry(app);
    });
    let actions = |app: &App| {
        app.custom_actions
            .catalog()
            .map_or_else(Vec::new, |catalog| catalog.actions().to_vec())
    };
    assert!(
        browser.run_until(PATIENCE, |h| !actions(h.app()).is_empty()),
        "custom action loaded"
    );
    let target = folder.join("alpha.txt");
    let parent = folder.to_path_buf();
    let mut queued = false;
    browser.runtime().update(|app, _| {
        let request = JobRequest {
            action: actions(app)[0].clone(),
            inputs: vec![target],
            parent,
            source: InvocationSource::Selection,
        };
        queued = crate::custom_actions::shared_jobs(app)
            .enqueue(request)
            .is_ok();
    });
    assert!(queued, "shared custom-action job queued");
    assert!(
        browser.run_until(PATIENCE, |h| !h.app().custom_actions.job_rows.is_empty()),
        "browser synced shared job row"
    );
    assert!(
        chooser.run_until(PATIENCE, |h| !h.app().custom_actions.job_rows.is_empty()),
        "chooser synced shared job row"
    );
    while browser.turn() {}
    while chooser.turn() {}
}

fn seed_clipboard(host: &mut Offscreen, file: &Location) {
    let file = file.clone();
    host.runtime().update(move |app, _| {
        crate::clipboard::write_test_files(app, &[file]);
    });
    while host.turn() {}
}

type ChooserResult = std::rc::Rc<
    std::cell::RefCell<Option<Result<crate::portal::SelectedResult, crate::portal::PortalError>>>,
>;

fn open_chooser_sibling(
    ui: crate::startup::UiThread,
    browser: &Offscreen,
    dir: &std::path::Path,
) -> (Offscreen, ChooserResult) {
    use std::{cell::RefCell, rc::Rc};

    use crate::{
        chooser::source::ChooserFileSource,
        portal::{ChooserKind, ChooserRequest},
    };

    let completed = Rc::new(RefCell::new(None));
    let slot = Rc::clone(&completed);
    let request = ChooserRequest {
        token: "footer-chooser-test".into(),
        title: "Open".into(),
        accept_label: "Open".into(),
        modal: true,
        parent: None,
        parent_size_hint: None,
        initial_directory: dir.to_path_buf(),
        kind: ChooserKind::Open {
            directory: false,
            multiple: false,
        },
        filters: Vec::new(),
        current_filter: None,
        choices: Vec::new(),
    };
    let app = App::new_chooser(
        &ui,
        shell::share_settings(browser.app()),
        (
            request,
            ChooserFileSource::new(None),
            None,
            Box::new(move |result| {
                *slot.borrow_mut() = Some(result);
            }),
        ),
    );
    let mut chooser = Offscreen::from_app(ui, app, (1200.0, 800.0));
    chooser.app().open(Location::local(dir));
    assert!(
        chooser.run_until(PATIENCE, |h| {
            h.app().browser().column_entry_counts(0).is_some()
        }),
        "chooser listing loaded"
    );
    while chooser.turn() {}
    (chooser, completed)
}

fn toggle_tenxer(host: &mut Offscreen) {
    let mods = Mods {
        ctrl: true,
        cmd: true,
        shift: true,
        ..Mods::default()
    };
    press(host, Key::Command('m'), mods);
}

fn assert_chooser_tenxer_footer(chooser: &mut Offscreen) {
    assert_eq!(
        footer_bar_order(chooser),
        vec!["footer".to_owned(), "chooser-footer".to_owned()],
        "10xer footer must sit above the chooser action bar"
    );
    assert!(has_key(chooser, "footer-shortcuts"));
    assert!(has_key(chooser, "footer-tenxer"));
    assert!(
        drawn(chooser)
            .as_deref()
            .is_some_and(|text| text.starts_with("alpha.txt (9 B)")),
        "expected chooser footer count for focused item, got {:?}",
        drawn(chooser)
    );
    assert!(
        crate::clipboard::has_files(chooser.app()),
        "clipboard still has files"
    );
    assert!(
        !has_key(chooser, "footer-clipboard"),
        "chooser footer must omit the browser clipboard badge"
    );
    assert!(
        !has_key(chooser, "jobs"),
        "chooser footer must omit the browser jobs indicator"
    );
}

#[test]
fn chooser_footer_follows_tenxer_mode_and_omits_browser_badges() {
    crate::test_support::in_own_process(
        &format!("{MODULE}::chooser_footer_follows_tenxer_mode_and_omits_browser_badges"),
        &[],
        || {
            write_instant_action();
            let folder = folder_of(&["alpha.txt", "beta.txt"]);
            let alpha = Location::local(folder.path().join("alpha.txt"));
            let ui = crate::startup::UiThread::claim().expect("UI thread");
            let mut browser = Offscreen::new(ui, crate::startup::load_settings());
            browser.app().open(Location::local(folder.path()));
            assert!(browser.run_until(PATIENCE, |h| {
                h.app().browser().column_entry_counts(0).is_some()
            }));
            while browser.turn() {}

            let (mut chooser, completed) = open_chooser_sibling(ui, &browser, folder.path());
            seed_clipboard(&mut browser, &alpha);
            seed_clipboard(&mut chooser, &alpha);
            enqueue_shared_job(&mut browser, &mut chooser, folder.path());

            // Normal browser window keeps its full footer with tenxer_mode = false.
            assert!(footer_present(&browser));
            assert!(has_key(&browser, "footer-shortcuts"));
            assert!(has_key(&browser, "footer-clipboard"));
            assert!(has_key(&browser, "footer-count"));
            assert!(has_key(&browser, "jobs"));

            // Chooser hides the footer completely when tenxer_mode = false.
            assert!(!shell::preferences(chooser.app()).tenxer_mode);
            assert!(shell::preferences(chooser.app()).show_keybinding_hints);
            assert_eq!(
                footer_bar_order(&chooser),
                vec!["chooser-footer".to_owned()],
                "chooser must not mount footer when tenxer_mode is off"
            );
            for key in [
                "footer-shortcuts",
                "footer-clipboard",
                "footer-count",
                "jobs",
            ] {
                assert!(!has_key(&chooser, key), "unexpected {key} when 10xer off");
            }

            // Toggling tenxer_mode ON inside the chooser shows the footer above the action bar
            // while omitting browser-only clipboard and jobs badges.
            toggle_tenxer(&mut chooser);
            assert!(shell::preferences(chooser.app()).tenxer_mode);
            assert_chooser_tenxer_footer(&mut chooser);

            // Hiding keybinding hints removes F1 Shortcuts while keeping the rest of the bar.
            chooser.runtime().update(|app, _| {
                shell::saved(app).change(|s| s.show_keybinding_hints = false);
            });
            while chooser.turn() {}
            assert!(footer_present(&chooser));
            assert!(!has_key(&chooser, "footer-shortcuts"));
            assert!(has_key(&chooser, "footer-tenxer"));
            assert!(has_key(&chooser, "footer-count"));

            // Toggling tenxer_mode OFF hides the chooser footer again without cancelling.
            toggle_tenxer(&mut chooser);
            assert!(!shell::preferences(chooser.app()).tenxer_mode);
            assert_eq!(
                footer_bar_order(&chooser),
                vec!["chooser-footer".to_owned()]
            );
            assert!(completed.borrow().is_none());

            // Live preference sync from a sibling window also toggles the chooser footer.
            toggle_tenxer(&mut browser);
            assert!(chooser.run_until(PATIENCE, |h| {
                shell::preferences(h.app()).tenxer_mode && footer_present(h)
            }));
            toggle_tenxer(&mut browser);
            assert!(chooser.run_until(PATIENCE, |h| {
                !shell::preferences(h.app()).tenxer_mode && !footer_present(h)
            }));
        },
    );
}

#[test]
fn single_selection_omits_unknown_and_unavailable_modified_dates() {
    use std::ffi::OsString;

    use strata_components::footer::{CountWords, Listing, Selected, summary};
    use strata_core::model::{EntryKind, FileEntry, MetadataValue};

    let make_entry = |modified: MetadataValue<i64>| FileEntry {
        location: Location::local(std::path::Path::new("/tmp/remote.txt")),
        thumbnail_path: None,
        native_name: OsString::from("remote.txt"),
        display_name: "remote.txt".to_owned(),
        kind: EntryKind::File,
        size: MetadataValue::Known(42),
        modified_unix_seconds: modified,
        created_unix_seconds: MetadataValue::Unknown,
        recent_unix_seconds: MetadataValue::Unknown,
        mode: MetadataValue::Unknown,
        image_dimensions: MetadataValue::Unknown,
        child_count: MetadataValue::Unknown,
        duration_seconds: MetadataValue::Unknown,
        listable: MetadataValue::Unknown,
        is_hidden: false,
        recent_uri: None,
    };

    for modified in [MetadataValue::Unknown, MetadataValue::Unavailable] {
        let single = super::count::single_selection(make_entry(modified), true);
        assert_eq!(single.modified, None);
        let listing = Listing {
            total: 1,
            files: 1,
            folders: 0,
            selected: Some(Selected {
                count: 1,
                details: None,
                single: Some(single),
            }),
            filter: None,
        };
        assert_eq!(
            summary(&listing, &CountWords::default()).text,
            "remote.txt (42 B)"
        );
    }

    let known =
        super::count::single_selection(make_entry(MetadataValue::Known(1_700_000_000)), true);
    assert!(
        known
            .modified
            .as_deref()
            .is_some_and(|date| !date.is_empty() && date != "—"),
        "known timestamp should produce a formatted date, got {:?}",
        known.modified
    );

    let hidden =
        super::count::single_selection(make_entry(MetadataValue::Known(1_700_000_000)), false);
    assert_eq!(hidden.modified, None);
}

#[test]
fn selecting_sole_item_in_one_item_folder_shows_item_details() {
    hosted(
        MODULE,
        "selecting_sole_item_in_one_item_folder_shows_item_details",
        |mut host| {
            let dir = tempfile::tempdir().expect("sole-item dir");
            std::fs::write(dir.path().join("only_one.txt"), "hello").expect("only_one.txt");
            host.app().open(Location::local(dir.path()));
            assert!(
                host.run_until(PATIENCE, |h| {
                    h.app().browser().column_entry_counts(0).map(|c| c.total) == Some(1)
                }),
                "sole-item folder listed"
            );
            while host.turn() {}

            host.app().browser().set_selection(0, &[0], Some(0));
            wait_count_with_date(&mut host, "only_one.txt (5 B) — ");
            assert_eq!(
                drawn_with_description(&host).map(|(_, d)| d).as_deref(),
                Some(
                    "1 of 1 item selected. Size includes selected files only; folder contents are not counted."
                )
            );
        },
    );
}

#[test]
fn idle_browser_panes_omit_unnamed_collection_status_and_announce_multi_selection() {
    hosted(
        MODULE,
        "idle_browser_panes_omit_unnamed_collection_status_and_announce_multi_selection",
        |mut host| {
            let folder = folder_of(&["alpha.txt", "beta.txt", "gamma.txt"]);
            host.app().open(Location::local(folder.path()));
            assert!(
                host.run_until(PATIENCE, |h| {
                    h.app().browser().column_entry_counts(0).map(|c| c.total) == Some(3)
                }),
                "folder listed"
            );
            while host.turn() {}

            for mode in ["columns", "list", "icons"] {
                host.runtime().update(|app: &mut App, tx: &mut Tx| {
                    crate::appearance::views::switch(app, mode, tx);
                    if let Some(view) = shell::view_focus(app) {
                        tx.focus(view.to_owned(), true);
                    }
                });
                while host.turn() {}

                let idle_tree = host.tree();
                let idle_status = all(&idle_tree, &|node| node["key"] == "status");
                assert!(
                    idle_status.is_empty(),
                    "{mode}: idle pane must not expose unnamed label#status nodes: {idle_status:?}"
                );

                // Selecting multiple items mounts a polite status node with the selection count.
                press(&mut host, Key::Command('a'), ctrl());
                let multi_tree = host.tree();
                let multi_status = all(&multi_tree, &|node| node["key"] == "status");
                assert_eq!(
                    multi_status.len(),
                    1,
                    "{mode}: expected one status node for multi-selection"
                );
                assert_eq!(text(multi_status[0], "role"), "status");
                assert_eq!(text(multi_status[0], "name"), "3 items selected");

                // Clearing selection removes the status node cleanly instead of leaving an unnamed label.
                press(&mut host, Key::Escape, Mods::default());
                let cleared_tree = host.tree();
                assert!(
                    all(&cleared_tree, &|node| node["key"] == "status").is_empty(),
                    "{mode}: clearing selection removes status node"
                );
            }
        },
    );
}
