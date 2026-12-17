// SPDX-License-Identifier: MIT

use std::{cell::RefCell, ffi::OsString, rc::Rc};

use rune::{Key, KeyEvent, Mods, Tx};
use strata_components::{contract::EntrySource, footer::FilterCounts};
use strata_core::model::{FileEntry, Location, SortDirection};
use strata_fs::app::BrowserEvent;

use super::super::{Where, footer_counts, is_open, marks, shows_in_place, status};
use crate::{
    App,
    host::offscreen::Offscreen,
    icons::Icons,
    list::List,
    listing::Column,
    single::listing_marks,
    startup::{UiThread, load_settings},
    test_support::{
        PATIENCE, in_own_process,
        remote::{RemoteFileSource, remote_directory_entry, remote_file_entry},
        view::{idle, press},
    },
};

const MODULE: &str = "filter::tests::in_place";

fn ctrl() -> Mods {
    Mods {
        ctrl: true,
        ..Default::default()
    }
}
fn trash_entry(uri: &str, name: &str) -> FileEntry {
    FileEntry {
        native_name: OsString::from(uri.rsplit('/').next().unwrap_or(name)),
        ..remote_file_entry(Location::uri(uri), name)
    }
}
fn type_text(h: &mut Offscreen, s: &str) {
    for ch in s.chars() {
        press(h, Key::Text(ch.to_string()), Mods::default());
    }
}
fn replace_filter(h: &mut Offscreen, s: &str) {
    for _ in 0..h.app().filter.state.text().chars().count() {
        press(h, Key::Backspace, Mods::default());
    }
    type_text(h, s);
}
fn names(app: &App, place: Where, depth: usize) -> Vec<String> {
    place
        .shown_with_selection(app, depth)
        .map(|(s, _)| (0..s.len()).map(|i| s.entry(i).name.to_owned()).collect())
        .unwrap_or_default()
}
fn open_uri(h: &mut Offscreen, place: Where, uri: &str, expected: usize) {
    h.app().open(Location::uri(uri));
    assert!(h.run_until(PATIENCE, |h| {
        place.listed(h.app(), 0)
            && place
                .listing(h.app(), 0)
                .is_some_and(|l| l.len() == expected)
    }));
    idle(h);
    h.runtime()
        .update(|_: &mut App, tx: &mut Tx| tx.focus(place.view_key(), true));
    idle(h);
}
fn focused_key(h: &mut Offscreen) -> Option<String> {
    let mut f = None;
    h.runtime()
        .update(|_: &mut App, tx: &mut Tx| f = tx.focused().map(str::to_owned));
    f
}
fn rfile(uri: &str, name: &str) -> FileEntry {
    remote_file_entry(Location::uri(uri), name)
}
fn folder_recounts(h: &mut Offscreen) -> usize {
    Where::List
        .listing(h.app(), 0)
        .map_or(0, Column::folder_recounts)
}
fn counts(files: usize, folders: usize) -> Option<FilterCounts> {
    Some(FilterCounts {
        files,
        folders,
        displayed: true,
    })
}
fn remote_source() -> RemoteFileSource {
    let s = RemoteFileSource::new();
    for u in [
        "trash:///",
        "recent:///",
        "sftp://server/share",
        "sftp://server/share/docs",
    ] {
        s.mark_mounted(u);
    }
    s.set_listing(
        "trash:///",
        vec![
            trash_entry("trash:///opaque-01", "Annual Budget.pdf"),
            trash_entry("trash:///opaque-02", "Meeting Notes.md"),
            trash_entry("trash:///opaque-03", "notes_draft.txt"),
            trash_entry("trash:///opaque-04", "Project Report.txt"),
        ],
    );
    s.set_listing(
        "recent:///",
        vec![
            rfile("recent:///alpha_notes.md", "alpha_notes.md"),
            rfile("recent:///beta_notes.md", "beta_notes.md"),
            rfile("recent:///zebra.png", "zebra.png"),
        ],
    );
    s.set_listing(
        "sftp://server/share",
        vec![
            remote_directory_entry("sftp://server/share/docs", "docs"),
            rfile("sftp://server/share/alpha_log.txt", "alpha_log.txt"),
            rfile("sftp://server/share/gamma_log.txt", "gamma_log.txt"),
            rfile("sftp://server/share/readme.md", "readme.md"),
        ],
    );
    s.set_listing(
        "sftp://server/share/docs",
        vec![
            rfile("sftp://server/share/docs/archive.zip", "archive.zip"),
            rfile("sftp://server/share/docs/notes.md", "notes.md"),
            rfile("sftp://server/share/docs/spec.md", "spec.md"),
        ],
    );
    s
}
fn new_host(ui: UiThread, mode: &str, extra: &str, src: RemoteFileSource) -> Offscreen {
    let cfg = strata_core::storage::config_directory().join("settings.toml");
    std::fs::create_dir_all(cfg.parent().unwrap()).unwrap();
    std::fs::write(&cfg, format!("browser_mode = \"{mode}\"\n{extra}")).unwrap();
    Offscreen::with_source(Rc::new(src), ui, load_settings())
}

#[test]
fn in_place_filtering_matching_enter_target_refresh_multi_col_and_tenxer_across_views() {
    in_own_process(
        &format!(
            "{MODULE}::in_place_filtering_matching_enter_target_refresh_multi_col_and_tenxer_across_views"
        ),
        &[],
        || {
            let ui = UiThread::claim().expect("UI thread");

            for (mode, place) in [
                ("columns", Where::Columns),
                ("icons", Where::Icons),
                ("list", Where::List),
            ] {
                let src = remote_source();
                let updater = src.clone();
                let mut h = new_host(ui, mode, "", src);

                // 1. Trash: substring, multi-word, wildcard, typo, zero-match status, Escape restore.
                open_uri(&mut h, place, "trash:///", 4);
                press(&mut h, Key::Text("f".into()), ctrl());
                type_text(&mut h, "note");
                assert!(shows_in_place(h.app(), 0));
                assert_eq!(
                    names(h.app(), place, 0),
                    ["Meeting Notes.md", "notes_draft.txt"]
                );
                assert_eq!(
                    footer_counts(h.app()),
                    Some(FilterCounts {
                        files: 2,
                        folders: 0,
                        displayed: true
                    })
                );
                for (q, want) in [
                    ("meeting md", ["Meeting Notes.md"]),
                    ("*report*", ["Project Report.txt"]),
                    ("repoxt", ["Project Report.txt"]),
                ] {
                    replace_filter(&mut h, q);
                    assert_eq!(names(h.app(), place, 0), want, "{mode}/{q}");
                }
                replace_filter(&mut h, "zzzz");
                assert!(names(h.app(), place, 0).is_empty());
                assert_eq!(status(h.app()).as_deref(), Some("No matching files"));
                press(&mut h, Key::Escape, Mods::default());
                assert!(!is_open(h.app()) && names(h.app(), place, 0).len() == 4);

                // 2. Columns multi-column isolation + SFTP Space preview, Select All, refresh & sort reapply.
                open_uri(&mut h, place, "sftp://server/share", 4);
                if mode == "columns" {
                    h.app()
                        .browser()
                        .descend(0, Location::uri("sftp://server/share/docs"));
                    assert!(h.run_until(PATIENCE, |h| Where::Columns.listed(h.app(), 1)
                        && names(h.app(), Where::Columns, 1).len() == 3));
                    h.app().browser().set_active_column(1);
                    idle(&mut h);
                    h.runtime()
                        .update(|_, tx| tx.focus(Where::Columns.view_key(), true));
                    idle(&mut h);
                    press(&mut h, Key::Text("f".into()), ctrl());
                    type_text(&mut h, "spec");
                    assert_eq!(names(h.app(), Where::Columns, 1), ["spec.md"]);
                    assert_eq!(names(h.app(), Where::Columns, 0).len(), 4);
                    press(&mut h, Key::Escape, Mods::default());
                    h.app().browser().close_column(1);
                    h.app().browser().set_active_column(0);
                    idle(&mut h);
                }

                press(&mut h, Key::Text("f".into()), ctrl());
                type_text(&mut h, "log");
                assert_eq!(names(h.app(), place, 0), ["alpha_log.txt", "gamma_log.txt"]);
                press(&mut h, Key::Down, Mods::default());
                press(&mut h, Key::Text(" ".into()), Mods::default());
                assert!(crate::preview::is_open(h.app()));
                press(&mut h, Key::Text(" ".into()), Mods::default());
                assert!(!crate::preview::is_open(h.app()));

                h.runtime().update(|a, tx| {
                    let _ =
                        crate::commands::run(a, "select-all", crate::commands::On::Column(0), tx);
                });
                idle(&mut h);
                let mut sel: Vec<_> = h
                    .app()
                    .browser()
                    .selected_entries()
                    .into_iter()
                    .map(|e| e.display_name)
                    .collect();
                sel.sort();
                assert_eq!(sel, ["alpha_log.txt", "gamma_log.txt"]);

                updater.set_listing(
                    "sftp://server/share",
                    vec![
                        rfile("sftp://server/share/alpha_log.txt", "alpha_log.txt"),
                        rfile("sftp://server/share/beta_log.txt", "beta_log.txt"),
                        rfile("sftp://server/share/other.bin", "other.bin"),
                    ],
                );
                h.app().browser().refresh_all();
                assert!(h.run_until(PATIENCE, |h| names(h.app(), place, 0)
                    == ["alpha_log.txt", "beta_log.txt"]));
                h.app()
                    .browser()
                    .set_sort_direction(0, SortDirection::Descending);
                assert!(h.run_until(PATIENCE, |h| names(h.app(), place, 0)
                    == ["beta_log.txt", "alpha_log.txt"]));
                press(&mut h, Key::Escape, Mods::default());
                assert_eq!(
                    names(h.app(), place, 0),
                    ["other.bin", "beta_log.txt", "alpha_log.txt"]
                );

                // 3. Recent: keeps selected row, outlines top Enter target, Down/Escape/Enter.
                open_uri(&mut h, place, "recent:///", 3);
                let opened: Rc<RefCell<Vec<Location>>> = Rc::default();
                let sink = Rc::clone(&opened);
                h.app().browser().observe(move |e| {
                    if let BrowserEvent::OpenRequested { location } = e {
                        sink.borrow_mut().push(location.clone());
                    }
                });
                h.app().browser().select(0, 1);
                idle(&mut h);
                press(&mut h, Key::Text("f".into()), ctrl());
                type_text(&mut h, "notes");
                let (a_id, b_id) = {
                    let (src, sel) = place.shown_with_selection(h.app(), 0).unwrap();
                    assert!(sel.is_selected_at(src, 1));
                    (src.id_at(0), src.id_at(1))
                };
                let view_et = match place {
                    Where::Columns => crate::columns::row_marks(h.app(), 0, a_id).enter_target,
                    Where::Icons => listing_marks::<Icons>(h.app(), a_id).enter_target,
                    Where::List => listing_marks::<List>(h.app(), a_id).enter_target,
                };
                assert!(
                    marks(h.app(), 0, a_id).enter_target
                        && view_et
                        && !marks(h.app(), 0, b_id).enter_target
                );
                press(&mut h, Key::Down, Mods::default());
                assert_eq!(focused_key(&mut h).as_deref(), Some(place.view_key()));
                assert!(!marks(h.app(), 0, a_id).enter_target);
                press(&mut h, Key::Escape, Mods::default());
                press(&mut h, Key::Text("f".into()), ctrl());
                type_text(&mut h, "notes");
                press(&mut h, Key::Enter, Mods::default());
                assert_eq!(
                    *opened.borrow(),
                    [Location::uri("recent:///alpha_notes.md")]
                );
                drop(h);

                // 4. 10xer `f` on non-local narrows in place and Escape ends visual range before filter.
                let mut h = new_host(ui, mode, "tenxer_mode = true\n", remote_source());
                open_uri(&mut h, place, "sftp://server/share", 4);
                press(&mut h, Key::Text("f".into()), Mods::default());
                for ch in "log".chars() {
                    h.runtime().key(KeyEvent {
                        key: Key::Text(ch.to_string()),
                        mods: Mods::default(),
                    });
                }
                idle(&mut h);
                assert!(shows_in_place(h.app(), 0));
                assert_eq!(names(h.app(), place, 0), ["alpha_log.txt", "gamma_log.txt"]);
                press(&mut h, Key::Enter, Mods::default());
                assert_eq!(focused_key(&mut h).as_deref(), Some(place.view_key()));
                press(&mut h, Key::Text("v".into()), Mods::default());
                press(&mut h, Key::Escape, Mods::default());
                assert!(is_open(h.app()) && shows_in_place(h.app(), 0));
                press(&mut h, Key::Escape, Mods::default());
                assert!(!is_open(h.app()) && names(h.app(), place, 0).len() == 4);
            }
        },
    );
}

#[test]
fn in_place_footer_counts_are_cached_and_follow_refresh_kind_query_and_rebuilt_column() {
    in_own_process(
        &format!(
            "{MODULE}::in_place_footer_counts_are_cached_and_follow_refresh_kind_query_and_rebuilt_column"
        ),
        &[],
        || {
            let ui = UiThread::claim().expect("UI thread");
            let src = remote_source();
            let updater = src.clone();
            let mut h = new_host(ui, "list", "", src);
            open_uri(&mut h, Where::List, "sftp://server/share", 4);
            press(&mut h, Key::Text("f".into()), ctrl());
            type_text(&mut h, "log");
            assert!(shows_in_place(h.app(), 0));
            assert_eq!(footer_counts(h.app()), counts(2, 0));
            idle(&mut h);

            let settled = folder_recounts(&mut h);
            for _ in 0..3 {
                assert_eq!(footer_counts(h.app()), counts(2, 0));
            }
            assert_eq!(folder_recounts(&mut h), settled);

            updater.set_listing(
                "sftp://server/share",
                vec![
                    rfile("sftp://server/share/alpha_log.txt", "alpha_log.txt"),
                    rfile("sftp://server/share/beta_log.txt", "beta_log.txt"),
                    rfile("sftp://server/share/gamma_log.txt", "gamma_log.txt"),
                    rfile("sftp://server/share/readme.md", "readme.md"),
                ],
            );
            h.app().browser().refresh_all();
            assert!(h.run_until(PATIENCE, |h| footer_counts(h.app()) == counts(3, 0)));

            // A matching file turns into a folder.
            updater.set_listing(
                "sftp://server/share",
                vec![
                    remote_directory_entry("sftp://server/share/alpha_log.txt", "alpha_log.txt"),
                    rfile("sftp://server/share/beta_log.txt", "beta_log.txt"),
                    rfile("sftp://server/share/gamma_log.txt", "gamma_log.txt"),
                    rfile("sftp://server/share/readme.md", "readme.md"),
                ],
            );
            h.app().browser().refresh_all();
            assert!(h.run_until(PATIENCE, |h| footer_counts(h.app()) == counts(2, 1)));

            replace_filter(&mut h, "alpha");
            assert_eq!(footer_counts(h.app()), counts(0, 1));
            drop(h);

            // Going back rebuilds the filtered column for the same folder, which has lost `docs`.
            let src = remote_source();
            let updater = src.clone();
            let mut h = new_host(ui, "columns", "", src);
            open_uri(&mut h, Where::Columns, "sftp://server/share", 4);
            press(&mut h, Key::Text("f".into()), ctrl());
            type_text(&mut h, "d");
            assert_eq!(footer_counts(h.app()), counts(1, 1));
            h.app()
                .browser()
                .descend(0, Location::uri("sftp://server/share/docs"));
            assert!(h.run_until(PATIENCE, |h| Where::Columns.listed(h.app(), 1)));
            updater.set_listing(
                "sftp://server/share",
                vec![
                    rfile("sftp://server/share/alpha_log.txt", "alpha_log.txt"),
                    rfile("sftp://server/share/readme.md", "readme.md"),
                ],
            );
            h.app().browser().back();
            assert!(h.run_until(PATIENCE, |h| names(h.app(), Where::Columns, 0)
                == ["readme.md"]));
            idle(&mut h);
            assert_eq!(footer_counts(h.app()), counts(1, 0));
        },
    );
}

fn selected_names(app: &App, place: Where, depth: usize) -> Vec<String> {
    place
        .shown_with_selection(app, depth)
        .map(|(s, sel)| {
            (0..s.len())
                .filter(|i| sel.is_selected_at(s, *i))
                .map(|i| s.entry(i).name.to_owned())
                .collect()
        })
        .unwrap_or_default()
}

fn basket_names(app: &App) -> Vec<String> {
    crate::basket::targets(app, &crate::commands::On::Focus)
        .unwrap_or_default()
        .into_iter()
        .map(|entry| entry.display_name)
        .collect()
}

fn widening_source() -> RemoteFileSource {
    let src = RemoteFileSource::new();
    src.mark_mounted("sftp://server/share");
    src.set_listing(
        "sftp://server/share",
        vec![
            rfile("sftp://server/share/aa.txt", "aa.txt"),
            rfile("sftp://server/share/ab.txt", "ab.txt"),
            rfile("sftp://server/share/zz.txt", "zz.txt"),
        ],
    );
    src
}

fn assert_widened_selection_survives_step(
    h: &mut Offscreen,
    place: Where,
    mode: &str,
    step_back: &str,
) {
    assert_eq!(names(h.app(), place, 0), ["aa.txt", "ab.txt"], "{mode}");
    assert_eq!(selected_names(h.app(), place, 0), ["aa.txt"], "{mode}");
    assert_eq!(basket_names(h.app()), ["aa.txt"], "{mode}");
    press(h, Key::Enter, Mods::default());
    assert_eq!(focused_key(h).as_deref(), Some(place.view_key()), "{mode}");
    press(h, Key::Text(step_back.into()), Mods::default());
    assert_eq!(
        h.app().browser().focused_entry().map(|e| e.display_name),
        Some("aa.txt".to_owned()),
        "{mode}"
    );
    assert_eq!(selected_names(h.app(), place, 0), ["aa.txt"], "{mode}");
    assert_eq!(basket_names(h.app()), ["aa.txt"], "{mode}");
}

#[test]
fn in_place_filter_widening_restores_staged_selection() {
    in_own_process(
        &format!("{MODULE}::in_place_filter_widening_restores_staged_selection"),
        &[],
        || {
            let ui = UiThread::claim().expect("UI thread");

            for (mode, place, step_fwd, step_back) in [
                ("columns", Where::Columns, "j", "k"),
                ("icons", Where::Icons, "l", "h"),
                ("list", Where::List, "j", "k"),
            ] {
                let mut h = new_host(ui, mode, "tenxer_mode = true\n", widening_source());
                open_uri(&mut h, place, "sftp://server/share", 3);

                press(&mut h, Key::Text(" ".into()), Mods::default());
                assert_eq!(selected_names(h.app(), place, 0), ["aa.txt"], "{mode}");
                assert_eq!(basket_names(h.app()), ["aa.txt"], "{mode}");

                press(&mut h, Key::Text("f".into()), Mods::default());
                type_text(&mut h, "ab");
                assert!(shows_in_place(h.app(), 0), "{mode}");
                assert_eq!(names(h.app(), place, 0), ["ab.txt"], "{mode}");
                assert!(selected_names(h.app(), place, 0).is_empty(), "{mode}");
                assert_eq!(basket_names(h.app()), ["aa.txt"], "{mode}");

                press(&mut h, Key::Backspace, Mods::default());
                assert_widened_selection_survives_step(&mut h, place, mode, step_back);

                // Entering, narrowing, and widening in one turn before poll must also restore.
                press(&mut h, Key::Escape, Mods::default());
                assert!(!is_open(h.app()), "{mode}");
                press(&mut h, Key::Text(step_fwd.into()), Mods::default());
                for key in [
                    Key::Text("f".into()),
                    Key::Text("a".into()),
                    Key::Text("b".into()),
                    Key::Backspace,
                ] {
                    h.runtime().key(KeyEvent {
                        key,
                        mods: Mods::default(),
                    });
                }
                idle(&mut h);
                assert_widened_selection_survives_step(&mut h, place, mode, step_back);
            }
        },
    );
}
