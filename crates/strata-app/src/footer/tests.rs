// SPDX-License-Identifier: MIT

use std::{cell::RefCell, path::Path, rc::Rc};

use rune::{Key, KeyEvent, Mods, Tx};
use strata_components::footer::{CountWords, Listing, Selected, summary};
use strata_core::model::{EntryKind, FileEntry, Location, MetadataValue};
use strata_fs::services::{InvocationSource, JobRequest};

use crate::{
    App,
    chooser::source::ChooserFileSource,
    commands::{self, On},
    host::offscreen::Offscreen,
    portal::{ChooserKind, ChooserRequest},
    shell,
    startup::UiThread,
    test_support::{
        PATIENCE, folder_of, hosted, in_own_process, send_key,
        view::{all, press, text},
    },
};

const MODULE: &str = "footer::tests";
const EVERY_SIZE: &str = "64 files selected (192 B)";

fn keyed<'a>(tree: &'a serde_json::Value, key: &str) -> Option<&'a serde_json::Value> {
    all(tree, &|n| n["key"] == key).into_iter().next()
}
fn act(host: &mut Offscreen, f: impl FnOnce(&mut App, &mut Tx)) {
    host.runtime().update(f);
    while host.turn() {}
}
fn mods(ctrl: bool, shift: bool, cmd: bool) -> Mods {
    Mods {
        ctrl,
        shift,
        cmd,
        ..Mods::default()
    }
}
fn type_text(host: &mut Offscreen, s: &str) {
    for ch in s.chars() {
        send_key(
            host,
            KeyEvent {
                key: Key::Text(ch.to_string()),
                mods: Mods::default(),
            },
        );
    }
}
fn run_cmd(host: &mut Offscreen, id: &'static str, on: On) {
    act(host, move |a, tx| {
        let _ = commands::run(a, id, on, tx);
    });
}
fn wait_for_entry(host: &mut Offscreen, name: &str) {
    let named = std::collections::HashSet::from([name.to_owned()]);
    assert!(host.run_until(PATIENCE, |h| {
        !h.app().browser().entries_named(&named).is_empty()
    }));
    while host.turn() {}
}
/// Pastes and waits for the operation and its reveal, which outlive the file's arrival on disk.
fn paste_note_into(host: &mut Offscreen, dest: &Path) {
    let pasted = dest.join("note.txt");
    run_cmd(host, "paste", On::Place(Location::local(dest)));
    assert!(host.run_until(PATIENCE, |h| {
        let browser = h.app().browser();
        let revealed = browser
            .selected_entries()
            .iter()
            .any(|entry| entry.location.native_path() == Some(pasted.as_path()));
        revealed && pasted.exists() && !browser.has_foreground_operation()
    }));
    while host.turn() {}
}
fn open_dir(host: &mut Offscreen, path: &Path, total: Option<usize>) {
    host.app().open(Location::local(path));
    assert!(host.run_until(PATIENCE, |h| {
        h.app()
            .browser()
            .column_entry_counts(0)
            .is_some_and(|c| total.is_none_or(|n| c.total == n))
    }));
    while host.turn() {}
}
fn node_pair(host: &Offscreen, key: &str) -> Option<(String, String)> {
    keyed(&host.tree(), key).map(|n| (text(n, "name"), text(n, "description")))
}
fn drawn(host: &Offscreen) -> Option<String> {
    node_pair(host, "footer-count").map(|(n, _)| n)
}
fn has_key(host: &Offscreen, key: &str) -> bool {
    keyed(&host.tree(), key).is_some()
}
fn wait_count(host: &mut Offscreen, expected: &str) {
    assert!(
        host.run_until(PATIENCE, |h| drawn(h).as_deref() == Some(expected)),
        "got {:?}",
        drawn(host)
    );
}
fn wait_dated(host: &mut Offscreen, prefix: &str) {
    let fallback = format!("{prefix}—");
    assert!(host.run_until(PATIENCE, |h| {
        drawn(h)
            .as_deref()
            .is_some_and(|s| s.starts_with(prefix) && s != fallback)
    }));
}

#[test]
fn selection_sizes_reload_and_filter_recovery() {
    hosted(
        MODULE,
        "selection_sizes_reload_and_filter_recovery",
        |mut host| {
            host.runtime().set_viewport((800.0, 300.0), 1.0);
            let names: Vec<String> = (0..64).map(|n| format!("f{n:02}")).collect();
            let folder = folder_of(&names.iter().map(String::as_str).collect::<Vec<_>>());
            std::fs::create_dir(folder.path().join("a-folder")).unwrap();
            open_dir(&mut host, folder.path(), Some(65));
            act(&mut host, |a, tx| {
                tx.focus(shell::view_focus(a).unwrap().to_owned(), true)
            });

            press(&mut host, Key::Down, Mods::default());
            send_key(
                &mut host,
                KeyEvent {
                    key: Key::End,
                    mods: mods(false, true, false),
                },
            );
            shell::publish(&mut host.runtime().state);
            host.runtime().frame(0.0);
            host.runtime().frame(0.0);
            host.runtime()
                .update(|a: &mut App, _| a.browser().reload_active());
            wait_count(&mut host, EVERY_SIZE);

            run_cmd(&mut host, "filter", On::Focus);
            type_text(&mut host, "f00");
            wait_count(&mut host, "1 item");
            let before = host.app().browser().column_request_id(0);
            host.runtime()
                .update(|a: &mut App, _| a.browser().reload_active());
            assert!(
                host.run_until(PATIENCE, |h| h.app().browser().column_request_id(0)
                    != before
                    && h.app().browser().column_entry_counts(0).map(|c| c.total)
                        == Some(65))
            );
            while host.turn() {}
            press(&mut host, Key::Escape, Mods::default());
            wait_count(&mut host, EVERY_SIZE);
        },
    );
}

#[test]
fn clipboard_badge_lifecycle_visibility_and_paste_keymap() {
    hosted(
        MODULE,
        "clipboard_badge_lifecycle_visibility_and_paste_keymap",
        |mut host| {
            let folder = folder_of(&["note.txt"]);
            let dest = folder.path().join("dest");
            std::fs::create_dir(&dest).unwrap();
            let note_loc = Location::local(folder.path().join("note.txt"));

            act(&mut host, |a, _| {
                shell::saved(a).change(|s| s.show_keybinding_hints = false)
            });
            assert!(!has_key(&host, "footer"));
            let seed = note_loc.clone();
            act(&mut host, move |a, _| {
                crate::clipboard::write_test_files(a, &[seed])
            });
            assert!(has_key(&host, "footer") && has_key(&host, "footer-clipboard"));
            run_cmd(&mut host, "copy-path", On::Place(note_loc.clone()));
            assert!(!has_key(&host, "footer"));

            open_dir(&mut host, folder.path(), None);
            let note_id = shell::id_of(host.app(), &note_loc);
            run_cmd(&mut host, "copy", On::Row((0, note_id)));
            assert_eq!(
                node_pair(&host, "footer-clipboard"),
                Some((
                    "Files on clipboard".into(),
                    "Press Ctrl+V to paste into a supported directory.".into()
                ))
            );
            paste_note_into(&mut host, &dest);
            assert!(has_key(&host, "footer-clipboard"));
            std::fs::remove_file(dest.join("note.txt")).unwrap();

            run_cmd(&mut host, "cut", On::Row((0, note_id)));
            paste_note_into(&mut host, &dest);
            assert!(host.run_until(PATIENCE, |h| !has_key(h, "footer-clipboard")));

            std::fs::write(folder.path().join("alpha.txt"), "a").unwrap();
            open_dir(&mut host, folder.path(), None);
            wait_for_entry(&mut host, "alpha.txt");
            host.app().browser().select(0, 0);
            while host.turn() {}
            press(&mut host, Key::Command('c'), mods(true, false, false));
            assert!(host.run_until(PATIENCE, |h| has_key(h, "footer-clipboard")));
            for (keys, desc) in [
                (
                    &["<Control><Shift>v"][..],
                    "Press Ctrl+Shift+V to paste into a supported directory.",
                ),
                (&[][..], ""),
            ] {
                let vals: Vec<String> = keys.iter().map(|s| (*s).to_owned()).collect();
                act(&mut host, move |a, _| {
                    shell::saved(a).change(|s| {
                        s.keymap.default.insert("paste".into(), vals.into());
                    })
                });
                assert_eq!(
                    node_pair(&host, "footer-clipboard"),
                    Some(("Files on clipboard".into(), desc.into()))
                );
            }
        },
    );
}

#[test]
fn selection_modes_filter_blur_empty_sole_item_and_status_a11y() {
    let make = |modified: MetadataValue<i64>| FileEntry {
        location: Location::local(Path::new("/tmp/remote.txt")),
        thumbnail_path: None,
        native_name: "remote.txt".into(),
        display_name: "remote.txt".into(),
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
    for m in [MetadataValue::Unknown, MetadataValue::Unavailable] {
        let single = super::count::single_selection(make(m), true);
        let l = Listing {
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
            summary(&l, &CountWords::default()).text,
            "remote.txt (42 B)"
        );
    }
    assert!(
        super::count::single_selection(make(MetadataValue::Known(1_700_000_000)), true)
            .modified
            .is_some()
    );
    assert_eq!(
        super::count::single_selection(make(MetadataValue::Known(1_700_000_000)), false).modified,
        None
    );

    hosted(
        MODULE,
        "selection_modes_filter_blur_empty_sole_item_and_status_a11y",
        |mut host| {
            let dir = tempfile::tempdir().unwrap();
            std::fs::write(dir.path().join("one.txt"), "one").unwrap();
            std::fs::write(dir.path().join("two.txt"), "two").unwrap();
            std::fs::create_dir(dir.path().join("folder")).unwrap();
            let sole = tempfile::tempdir().unwrap();
            std::fs::write(sole.path().join("only_one.txt"), "hello").unwrap();

            open_dir(&mut host, dir.path(), Some(3));
            host.app().browser().set_selection(0, &[], None);
            while host.turn() {}
            assert_eq!(
                node_pair(&host, "footer-count"),
                Some(("3 items".into(), "2 files, 1 folder".into()))
            );

            let pos = |h: &Offscreen, name: &str| {
                (0..3)
                    .find(|&p| {
                        h.app()
                            .browser()
                            .entry_at(0, p)
                            .is_some_and(|e| e.display_name == name)
                    })
                    .unwrap()
            };
            let (one, two) = (pos(&host, "one.txt"), pos(&host, "two.txt"));
            host.app()
                .browser()
                .set_selection(0, &[one, two], Some(two));
            wait_count(&mut host, "2 files selected (6 B)");
            host.app().browser().set_selection(0, &[0, 1, 2], Some(2));
            wait_count(&mut host, "1 folder, 2 files selected");

            for (cmd, dated) in [
                ("view-columns", true),
                ("view-icons", true),
                ("view-list", false),
            ] {
                run_cmd(&mut host, cmd, On::Focus);
                host.app().browser().set_selection(0, &[one], Some(one));
                if dated {
                    wait_dated(&mut host, "one.txt (3 B) — ");
                } else {
                    wait_count(&mut host, "one.txt (3 B)");
                }
            }

            // Live ISO date_format update without reselecting.
            run_cmd(&mut host, "view-icons", On::Focus);
            act(&mut host, |a, tx| {
                shell::saved(a).change(|s| s.date_format = "iso".into());
                shell::sync_live_preferences(a, tx);
            });
            assert!(
                host.run_until(PATIENCE, |h| drawn(h).as_deref().is_some_and(|s| s
                    .strip_prefix("one.txt (3 B) — ")
                    .is_some_and(|d| d.len() == 16 && d.contains('-'))))
            );

            // Filter counts, Escape restore, and Columns blur-close restore.
            run_cmd(&mut host, "view-columns", On::Focus);
            run_cmd(&mut host, "filter", On::Focus);
            type_text(&mut host, "one");
            wait_count(&mut host, "1 item");
            type_text(&mut host, "zzz");
            wait_count(&mut host, "0 items");
            press(&mut host, Key::Escape, Mods::default());
            wait_dated(&mut host, "one.txt (3 B) — ");

            run_cmd(&mut host, "filter", On::Focus);
            type_text(&mut host, "one");
            wait_count(&mut host, "1 item");
            host.runtime()
                .update(|_, tx| tx.focus("footer-shortcuts", true));
            host.runtime().frame(0.0);
            assert!(crate::filter::footer_counts(host.app()).is_some());
            host.runtime().frame(0.0);
            assert!(
                crate::filter::footer_counts(host.app()).is_none()
                    && drawn(&host).unwrap().starts_with("one.txt (3 B) — ")
            );

            // Idle panes omit status; Ctrl+A announces count; Escape clears.
            act(&mut host, |a, tx| {
                tx.focus(shell::view_focus(a).unwrap().to_owned(), true)
            });
            press(&mut host, Key::Escape, Mods::default());
            assert!(!has_key(&host, "status"));
            press(&mut host, Key::Command('a'), mods(true, false, false));
            assert_eq!(
                node_pair(&host, "status").map(|(n, _)| n).as_deref(),
                Some("3 items selected")
            );
            press(&mut host, Key::Escape, Mods::default());
            assert!(!has_key(&host, "status"));

            open_dir(&mut host, &dir.path().join("folder"), Some(0));
            wait_count(&mut host, "0 items");
            open_dir(&mut host, sole.path(), Some(1));
            host.app().browser().set_selection(0, &[0], Some(0));
            wait_dated(&mut host, "only_one.txt (5 B) — ");
            assert_eq!(
                node_pair(&host, "footer-count").map(|(_, d)| d).as_deref(),
                Some(
                    "1 of 1 item selected. Size includes selected files only; folder contents are not counted."
                )
            );
        },
    );
}

#[test]
fn chooser_footer_follows_tenxer_mode_and_omits_browser_badges() {
    in_own_process(
        &format!("{MODULE}::chooser_footer_follows_tenxer_mode_and_omits_browser_badges"),
        &[],
        || {
            let act_dir = strata_core::storage::config_directory().join("actions/noop");
            std::fs::create_dir_all(&act_dir).unwrap();
            std::fs::write(act_dir.join("action.toml"), "schema_version = 1\nid = \"noop\"\nname = \"Noop\"\nmenu = \"top\"\n[when]\nkinds = [\"file\"]\n[run]\nruntime = \"command\"\nprogram = \"/bin/true\"\n").unwrap();

            let folder = folder_of(&["alpha.txt", "beta.txt"]);
            let alpha = Location::local(folder.path().join("alpha.txt"));
            let ui = UiThread::claim().unwrap();
            let mut browser = Offscreen::new(ui, crate::startup::load_settings());
            open_dir(&mut browser, folder.path(), None);

            let completed = Rc::new(RefCell::new(None));
            let slot = Rc::clone(&completed);
            let req = ChooserRequest {
                token: "t".into(),
                title: "Open".into(),
                accept_label: "Open".into(),
                modal: true,
                parent: None,
                parent_size_hint: None,
                initial_directory: folder.path().to_path_buf(),
                kind: ChooserKind::Open {
                    multiple: false,
                    directory: false,
                },
                filters: vec![],
                current_filter: None,
                choices: vec![],
            };
            let app = App::new_chooser(
                &ui,
                shell::share_settings(browser.app()),
                (
                    req,
                    ChooserFileSource::new(None),
                    None,
                    Box::new(move |r| *slot.borrow_mut() = Some(r)),
                ),
            );
            let mut chooser = Offscreen::from_app(ui, app, (1200.0, 800.0));
            open_dir(&mut chooser, folder.path(), None);

            for h in [&mut browser, &mut chooser] {
                let f = alpha.clone();
                act(h, move |a, _| crate::clipboard::write_test_files(a, &[f]));
            }
            browser.runtime().update(|a, _| {
                crate::custom_actions::shared_registry(a);
            });
            assert!(browser.run_until(PATIENCE, |h| {
                h.app()
                    .custom_actions
                    .catalog()
                    .is_some_and(|c| !c.actions().is_empty())
            }));
            let (target, parent) = (folder.path().join("alpha.txt"), folder.path().to_path_buf());
            browser.runtime().update(move |a, _| {
                let action = a.custom_actions.catalog().unwrap().actions()[0].clone();
                assert!(
                    crate::custom_actions::shared_jobs(a)
                        .enqueue(JobRequest {
                            action,
                            inputs: vec![target],
                            parent,
                            source: InvocationSource::Selection
                        })
                        .is_ok()
                );
            });
            for h in [&mut browser, &mut chooser] {
                assert!(h.run_until(PATIENCE, |h| !h.app().custom_actions.job_rows.is_empty()));
                while h.turn() {}
            }

            let bar_order = |h: &Offscreen| {
                all(&h.tree(), &|n| {
                    n["key"] == "footer" || n["key"] == "chooser-footer"
                })
                .into_iter()
                .filter_map(|n| n["key"].as_str().map(str::to_owned))
                .collect::<Vec<_>>()
            };
            let toggle = |h: &mut Offscreen| press(h, Key::Command('m'), mods(true, true, true));

            assert!(
                ["footer", "footer-clipboard", "footer-count", "jobs"]
                    .iter()
                    .all(|k| has_key(&browser, k))
            );
            assert!(
                bar_order(&chooser) == vec!["chooser-footer"]
                    && !has_key(&chooser, "footer-count")
                    && !has_key(&chooser, "jobs")
            );

            toggle(&mut chooser);
            assert_eq!(bar_order(&chooser), vec!["footer", "chooser-footer"]);
            assert!(
                has_key(&chooser, "footer-tenxer")
                    && drawn(&chooser)
                        .as_deref()
                        .is_some_and(|t| t.starts_with("alpha.txt (9 B)"))
            );
            assert!(
                crate::clipboard::has_files(chooser.app())
                    && !has_key(&chooser, "footer-clipboard")
                    && !has_key(&chooser, "jobs")
            );

            toggle(&mut chooser);
            assert!(bar_order(&chooser) == vec!["chooser-footer"] && completed.borrow().is_none());
            toggle(&mut browser);
            assert!(
                chooser.run_until(PATIENCE, |h| shell::preferences(h.app()).tenxer_mode
                    && has_key(h, "footer"))
            );
            toggle(&mut browser);
            assert!(
                chooser.run_until(PATIENCE, |h| !shell::preferences(h.app()).tenxer_mode
                    && !has_key(h, "footer"))
            );
        },
    );
}

#[test]
fn sort_indicator_splits_localized_template_across_word_orders() {
    in_own_process(
        &format!("{MODULE}::sort_indicator_splits_localized_template_across_word_orders"),
        &[],
        || {
            rust_i18n::set_locale("en");
            let en = super::build_sort_indicator("Git status");
            assert_eq!(en.prefix, "Sorted by ");
            assert_eq!(en.field, "Git status");
            assert_eq!(en.suffix, "");
            assert_eq!(en.accessible, "Sorted by Git status");

            rust_i18n::set_locale("ja");
            let ja = super::build_sort_indicator("Git ステータス");
            assert_eq!(ja.field, "Git ステータス");
            assert!(
                !ja.suffix.is_empty(),
                "Japanese places verb phrase after column: {ja:?}"
            );
            assert_eq!(
                format!("{}{}{}", ja.prefix, ja.field, ja.suffix),
                ja.accessible
            );

            rust_i18n::set_locale("ko");
            let ko = super::build_sort_indicator("Git 상태");
            assert_eq!(ko.field, "Git 상태");
            assert!(
                !ko.suffix.is_empty(),
                "Korean places suffix after column: {ko:?}"
            );
            assert_eq!(
                format!("{}{}{}", ko.prefix, ko.field, ko.suffix),
                ko.accessible
            );
        },
    );
}
