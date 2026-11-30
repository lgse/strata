// SPDX-License-Identifier: MIT

use super::descent::{SlashEdit, slash_over};

#[test]
fn a_lone_slash_over_a_query_enters_and_any_other_edit_types() {
    let slash = |before, caret| Some(SlashEdit { before, caret });
    let cases = [
        // Typed after the query, over the whole of it (Ctrl+A), over a partial selection,
        // inside it, and at the start of it.
        ("doc", "doc/", slash("doc", 3), true),
        ("doc", "/", slash("doc", 3), true),
        ("hello", "h/o", slash("hello", 4), true),
        ("ab", "a/b", slash("ab", 1), true),
        ("ab", "/ab", slash("ab", 0), true),
        ("a/", "a//", slash("a/", 2), true),
        // Empty and whitespace-only queries swallow `/` without scheduling descent.
        ("", "/", slash("", 0), false),
        ("  ", "  /", slash("  ", 2), false),
        ("  ", " / ", slash("  ", 1), false),
        // A pasted path holds more than the `/`; deletions hold no inserted `/`.
        ("", "foo/bar", None, false),
        ("doc", "doc/x", None, false),
        ("doc", "do", None, false),
        ("doc", "doc", None, false),
        ("foo/bar", "/bar", None, false),
        ("doc/", "/", None, false),
        // Text before the edit that is not ASCII, end and mid-query.
        ("été", "été/", slash("été", 5), true),
        ("café", "ca/fé", slash("café", 2), true),
        // A deletion just before a character of more than one byte.
        ("café", "caé", None, false),
        ("日本語", "本語", None, false),
        // More than the `/` went in.
        ("doc", "doc//", None, false),
        ("doc", "docs", None, false),
    ];
    for (before, after, entered, descends) in cases {
        let got = slash_over(before, after);
        assert_eq!(got, entered, "{before:?} to {after:?}");
        assert_eq!(
            got.is_some_and(|edit| edit.descends()),
            descends,
            "descends for {before:?} to {after:?}"
        );
    }
}

/// The hosted tests: the part's own bookkeeping, driven inside a window.
mod hosted {
    use rune::{Key, Mods};
    use strata_components::collection::selection::Extend;
    use strata_core::{i18n::join_sentences, model::Location};
    use strata_fs::services::{SearchCoverage, SearchItem};

    use super::super::{
        DEBOUNCE, Where, delivered, has_pending_search, is_open, open, picked, queried,
        session::Batch, status,
    };
    use crate::{
        commands::Holds,
        filter::Filter,
        host::offscreen::Offscreen,
        shell,
        slots::Part,
        test_support::{
            PATIENCE, fixture,
            view::{all, field, hosted_in, hosted_with, idle, press, text},
        },
    };

    const MODULE: &str = "filter::tests";

    fn opened(host: &mut Offscreen) -> tempfile::TempDir {
        let folder = fixture();
        host.app().open(Location::local(folder.path()));
        let listed = host.run_until(PATIENCE, |host| host.app().columns.listed(0));
        assert!(listed, "the fixture was not listed");
        folder
    }

    #[test]
    fn a_wait_queued_before_a_later_edit_searches_nothing() {
        hosted_in(
            MODULE,
            "columns",
            "hosted::a_wait_queued_before_a_later_edit_searches_nothing",
            |mut host| {
                let _folder = opened(&mut host);
                host.runtime().update(|app, tx| {
                    assert!(open(app, None, tx));
                    queried(app, "readme".to_owned(), tx);
                });
                // The wait ends and queues its search, and no frame applies it yet.
                std::thread::sleep(DEBOUNCE * 3);
                while glib::MainContext::default().iteration(false) {}

                host.runtime()
                    .update(|app, tx| queried(app, "todo".to_owned(), tx));
                host.runtime().frame(0.0);

                assert!(
                    !host.app().filter.session.is_active(),
                    "the earlier text was searched after the later edit"
                );
            },
        );
    }

    #[test]
    fn a_batch_for_another_text_than_the_fields_is_dropped() {
        hosted_in(
            MODULE,
            "columns",
            "hosted::a_batch_for_another_text_than_the_fields_is_dropped",
            |mut host| {
                let _folder = opened(&mut host);
                host.runtime().update(|app, tx| {
                    assert!(open(app, Some("photo"), tx));
                });
                let found = host.run_until(PATIENCE, |host| host.app().filter.found.len() == 1);
                assert!(found, "no result for the query");

                host.runtime().update(|app, tx| {
                    let stale = Batch {
                        generation: app.filter.session.generation(),
                        query: "readme".to_owned(),
                        items: Vec::new(),
                        has_more: false,
                        candidates: 0,
                        indexing: false,
                        coverage: Default::default(),
                    };
                    assert!(!delivered(app, stale, tx), "the stale batch was shown");
                });

                assert_eq!(host.app().filter.found.len(), 1, "the results shown went");
            },
        );
    }

    #[test]
    fn ctrl_f_then_down_over_a_range_selects_only_the_first_result() {
        hosted_in(
            MODULE,
            "icons",
            "hosted::ctrl_f_then_down_over_a_range_selects_only_the_first_result",
            |mut host| {
                let folder = fixture();
                host.app().open(Location::local(folder.path()));
                let listed = host.run_until(PATIENCE, |host| {
                    super::super::Where::Icons.listed(host.app(), 0)
                });
                assert!(listed, "the fixture was not listed");

                let ctrl = Mods {
                    ctrl: true,
                    ..Mods::default()
                };
                press(&mut host, Key::Text("f".to_owned()), ctrl);
                for ch in "txt".chars() {
                    press(&mut host, Key::Text(ch.to_string()), Mods::default());
                }
                let found =
                    host.run_until(PATIENCE, |host| host.app().filter.pane.source().len() == 4);
                assert!(found, "expected four .txt matches");

                host.runtime().update(|app, tx| {
                    let (source, collection) = app.filter.pane.parts_mut();
                    let _ = collection.selection.select_only(source, 0);
                    let _ = collection.selection.extend_to(source, 3, Extend::Replace);
                    collection.note_selection(source);
                    picked(app);
                    tx.focus("icons", true);
                });
                host.runtime().frame(0.0);
                {
                    let pane = &host.app().filter.pane;
                    let sel = &pane.collection().selection;
                    assert_eq!(sel.len(), 4);
                    assert_eq!(sel.cursor_index(pane.source()), Some(3));
                }

                press(&mut host, Key::Text("f".to_owned()), ctrl);
                press(&mut host, Key::Down, Mods::default());

                let pane = &host.app().filter.pane;
                let sel = &pane.collection().selection;
                assert_eq!(sel.len(), 1, "only one result stays selected");
                assert!(
                    sel.is_selected_at(pane.source(), 0),
                    "the first result is selected"
                );
                assert_eq!(sel.cursor_index(pane.source()), Some(0));
            },
        );
    }

    #[test]
    fn ctrl_f_then_down_in_columns_selects_only_the_last_result() {
        hosted_in(
            MODULE,
            "columns",
            "hosted::ctrl_f_then_down_in_columns_selects_only_the_last_result",
            |mut host| {
                let _folder = opened(&mut host);
                let ctrl = Mods {
                    ctrl: true,
                    ..Mods::default()
                };
                let shift = Mods {
                    shift: true,
                    ..Mods::default()
                };
                press(&mut host, Key::Text("f".to_owned()), ctrl);
                for ch in "txt".chars() {
                    press(&mut host, Key::Text(ch.to_string()), Mods::default());
                }
                let found = host.run_until(PATIENCE, |host| {
                    host.app()
                        .columns
                        .shown_with_selection(0)
                        .is_some_and(|(source, _)| source.len() == 4)
                });
                assert!(found, "expected four .txt matches");

                press(&mut host, Key::Down, Mods::default());
                press(&mut host, Key::End, Mods::default());
                press(&mut host, Key::Home, shift);
                {
                    let (source, sel) = host
                        .app()
                        .columns
                        .shown_with_selection(0)
                        .expect("shown results");
                    assert_eq!(sel.len(), 4);
                    assert_eq!(sel.cursor_index(source), Some(0));
                }

                press(&mut host, Key::Text("f".to_owned()), ctrl);
                press(&mut host, Key::Down, Mods::default());

                let (source, sel) = host
                    .app()
                    .columns
                    .shown_with_selection(0)
                    .expect("shown results");
                assert_eq!(sel.len(), 1, "only one result stays selected");
                assert!(sel.is_selected_at(source, 3), "the last result is selected");
                assert_eq!(sel.cursor_index(source), Some(3));
            },
        );
    }

    fn slash_descent_keeps_filter_focused(
        mode: &'static str,
        where_shown: super::super::Where,
        name: &str,
    ) {
        hosted_in(MODULE, mode, name, |mut host| {
            let folder = fixture();
            let pictures = Location::local(folder.path().join("pictures"));
            host.app().open(Location::local(folder.path()));
            assert!(
                host.run_until(PATIENCE, |host| where_shown.listed(host.app(), 0)),
                "{mode}: fixture was not listed"
            );

            let ctrl = Mods {
                ctrl: true,
                ..Mods::default()
            };
            press(&mut host, Key::Text("f".to_owned()), ctrl);
            for ch in "pictures".chars() {
                press(&mut host, Key::Text(ch.to_string()), Mods::default());
            }
            let found = host.run_until(PATIENCE, |host| !host.app().filter.found.is_empty());
            assert!(found, "{mode}: pictures match did not arrive");

            press(&mut host, Key::Text("/".to_owned()), Mods::default());

            let descended = host.run_until(PATIENCE, |host| {
                host.app().browser().location_at(0) == Some(pictures.clone())
                    && where_shown.listed(host.app(), 0)
                    && field(host) == Some((String::new(), true))
            });
            assert!(
                descended,
                "{mode}: did not descend with focused empty field: {:?}",
                field(&host)
            );
            assert_eq!(<Filter as Part>::keyboard(host.app()), Some(Holds::Filter));
        });
    }

    #[test]
    fn slash_in_columns_enters_the_folder_and_keeps_the_filter_focused() {
        slash_descent_keeps_filter_focused(
            "columns",
            super::super::Where::Columns,
            "hosted::slash_in_columns_enters_the_folder_and_keeps_the_filter_focused",
        );
    }

    #[test]
    fn slash_in_list_enters_the_folder_and_keeps_the_filter_focused() {
        slash_descent_keeps_filter_focused(
            "list",
            super::super::Where::List,
            "hosted::slash_in_list_enters_the_folder_and_keeps_the_filter_focused",
        );
    }

    fn tenxer_toggle_mods() -> Mods {
        Mods {
            ctrl: true,
            cmd: true,
            shift: true,
            ..Mods::default()
        }
    }

    fn shown_names(host: &Offscreen, place: Where) -> Vec<String> {
        let Some((source, _)) = place.shown_with_selection(host.app(), 0) else {
            return Vec::new();
        };
        (0..source.len())
            .map(|i| source.entry(i).name.to_owned())
            .collect()
    }

    fn ctrl_f_reruns_on_tenxer_toggle(mode: &'static str, place: Where, name: &str) {
        hosted_with(
            MODULE,
            mode,
            "tenxer_mode = false\n".to_owned(),
            name,
            |mut host| {
                let folder = tempfile::tempdir().expect("tempdir");
                std::fs::write(folder.path().join("readme.md"), "hello").expect("readme");
                std::fs::write(folder.path().join("notes.txt"), "world").expect("notes");
                host.app().open(Location::local(folder.path()));
                assert!(
                    host.run_until(PATIENCE, |h| place.listed(h.app(), 0)),
                    "{mode}: folder was not listed"
                );
                idle(&mut host);

                let ctrl = Mods {
                    ctrl: true,
                    ..Mods::default()
                };
                press(&mut host, Key::Text("f".to_owned()), ctrl);
                for ch in "rdm".chars() {
                    press(&mut host, Key::Text(ch.to_string()), Mods::default());
                }
                let zero_hits = host.run_until(PATIENCE, |h| {
                    place.shows_hits(h.app(), 0)
                        && status(h.app()).as_deref() == Some("No matching files")
                });
                assert!(
                    zero_hits,
                    "{mode}: substring filter for `rdm` should settle at 0 matches"
                );
                assert!(shown_names(&host, place).is_empty());

                // Toggling 10xer ON immediately re-runs the open Ctrl+F query with fuzzy matching.
                press(&mut host, Key::Command('m'), tenxer_toggle_mods());
                assert!(shell::preferences(host.app()).tenxer_mode);
                let fuzzy_hit = host.run_until(PATIENCE, |h| {
                    place.shows_hits(h.app(), 0)
                        && !has_pending_search(h.app())
                        && shown_names(h, place) == vec!["readme.md"]
                });
                assert!(
                    fuzzy_hit,
                    "{mode}: enabling 10xer should re-run `rdm` with fuzzy matching; got {:?}, status={:?}",
                    shown_names(&host, place),
                    status(host.app())
                );
                assert_eq!(status(host.app()), None);

                // Toggling 10xer OFF keeps the Ctrl+F filter open and re-runs substring matching.
                press(&mut host, Key::Command('m'), tenxer_toggle_mods());
                assert!(!shell::preferences(host.app()).tenxer_mode);
                assert!(is_open(host.app()), "{mode}: Ctrl+F filter stays open");
                assert_eq!(host.app().filter.state.text(), "rdm");
                let back_to_zero = host.run_until(PATIENCE, |h| {
                    place.shows_hits(h.app(), 0)
                        && !has_pending_search(h.app())
                        && status(h.app()).as_deref() == Some("No matching files")
                });
                assert!(
                    back_to_zero,
                    "{mode}: disabling 10xer should re-run `rdm` with substring matching; got {:?}",
                    shown_names(&host, place)
                );
                assert!(shown_names(&host, place).is_empty());

                // Preference-driven sync (e.g. from Settings or another window) also re-runs it.
                host.runtime().update(|app, _| {
                    shell::saved(app).change(|settings| settings.tenxer_mode = true);
                });
                let pref_hit = host.run_until(PATIENCE, |h| {
                    place.shows_hits(h.app(), 0)
                        && !has_pending_search(h.app())
                        && shown_names(h, place) == vec!["readme.md"]
                });
                assert!(
                    pref_hit,
                    "{mode}: preference-driven 10xer toggle should re-run `rdm`; got {:?}",
                    shown_names(&host, place)
                );
            },
        );
    }

    #[test]
    fn toggling_tenxer_during_ctrl_f_reruns_filter_in_columns() {
        ctrl_f_reruns_on_tenxer_toggle(
            "columns",
            Where::Columns,
            "hosted::toggling_tenxer_during_ctrl_f_reruns_filter_in_columns",
        );
    }

    #[test]
    fn toggling_tenxer_during_ctrl_f_reruns_filter_in_list() {
        ctrl_f_reruns_on_tenxer_toggle(
            "list",
            Where::List,
            "hosted::toggling_tenxer_during_ctrl_f_reruns_filter_in_list",
        );
    }

    #[test]
    fn toggling_tenxer_during_ctrl_f_reruns_filter_in_icons() {
        ctrl_f_reruns_on_tenxer_toggle(
            "icons",
            Where::Icons,
            "hosted::toggling_tenxer_during_ctrl_f_reruns_filter_in_icons",
        );
    }

    #[test]
    fn disabling_tenxer_closes_tenxer_owned_filters_without_restarting() {
        hosted_with(
            MODULE,
            "columns",
            "tenxer_mode = true\n".to_owned(),
            "hosted::disabling_tenxer_closes_tenxer_owned_filters_without_restarting",
            |mut host| {
                let folder = tempfile::tempdir().expect("tempdir");
                std::fs::write(folder.path().join("readme.md"), "hello").expect("readme");
                std::fs::write(folder.path().join("notes.txt"), "world").expect("notes");
                let sub = folder.path().join("sub");
                std::fs::create_dir(&sub).expect("sub");
                std::fs::write(sub.join("deep.txt"), "deep").expect("deep");
                host.app().open(Location::local(folder.path()));
                assert!(
                    host.run_until(PATIENCE, |h| Where::Columns.listed(h.app(), 0)),
                    "folder was not listed"
                );
                idle(&mut host);

                // Focus the listing and start a 10xer `f` filter matching `readme.md`.
                host.runtime().update(|_, tx| {
                    tx.focus(Where::Columns.view_key(), true);
                });
                idle(&mut host);
                press(&mut host, Key::Text("f".to_owned()), Mods::default());
                for ch in "rdm".chars() {
                    press(&mut host, Key::Text(ch.to_string()), Mods::default());
                }
                press(&mut host, Key::Enter, Mods::default());
                let matched = host.run_until(PATIENCE, |h| {
                    Where::Columns.shows_hits(h.app(), 0)
                        && shown_names(h, Where::Columns) == vec!["readme.md"]
                });
                assert!(matched, "10xer `f` filter should match readme.md");

                // Flip tenxer_mode via saved preferences so Filter::poll runs before Tenxer::poll.
                host.runtime().update(|app, _| {
                    shell::saved(app).change(|settings| settings.tenxer_mode = false);
                });
                idle(&mut host);
                assert!(!is_open(host.app()), "10xer `f` filter must close");
                assert!(!host.app().filter.session.is_active());
                assert!(!has_pending_search(host.app()));
                assert!(!Where::Columns.shows_hits(host.app(), 0));

                // Re-enable 10xer, open a subfolder `s` search, then toggle off with Ctrl+Shift+M.
                press(&mut host, Key::Command('m'), tenxer_toggle_mods());
                assert!(shell::preferences(host.app()).tenxer_mode);
                press(&mut host, Key::Text("s".to_owned()), Mods::default());
                for ch in "deep".chars() {
                    press(&mut host, Key::Text(ch.to_string()), Mods::default());
                }
                press(&mut host, Key::Enter, Mods::default());
                let deep = host.run_until(PATIENCE, |h| {
                    Where::Columns.shows_hits(h.app(), 0)
                        && shown_names(h, Where::Columns) == vec!["deep.txt"]
                });
                assert!(deep, "10xer `s` search should match sub/deep.txt");

                press(&mut host, Key::Command('m'), tenxer_toggle_mods());
                idle(&mut host);
                assert!(!is_open(host.app()), "10xer `s` search must close");
                assert!(!host.app().filter.session.is_active());
                assert!(!has_pending_search(host.app()));
                assert!(!Where::Columns.shows_hits(host.app(), 0));
            },
        );
    }

    #[test]
    fn toggling_tenxer_with_closed_or_empty_filter_starts_no_search() {
        hosted_with(
            MODULE,
            "columns",
            "tenxer_mode = false\n".to_owned(),
            "hosted::toggling_tenxer_with_closed_or_empty_filter_starts_no_search",
            |mut host| {
                let _folder = opened(&mut host);
                idle(&mut host);

                // Closed filter: toggling 10xer does not open or start a search.
                press(&mut host, Key::Command('m'), tenxer_toggle_mods());
                idle(&mut host);
                assert!(shell::preferences(host.app()).tenxer_mode);
                assert!(!is_open(host.app()));
                assert!(!host.app().filter.session.is_active());
                assert!(!has_pending_search(host.app()));

                press(&mut host, Key::Command('m'), tenxer_toggle_mods());
                idle(&mut host);
                assert!(!shell::preferences(host.app()).tenxer_mode);

                // Open Ctrl+F with an empty query: toggling 10xer starts no search.
                let ctrl = Mods {
                    ctrl: true,
                    ..Mods::default()
                };
                press(&mut host, Key::Text("f".to_owned()), ctrl);
                assert!(is_open(host.app()));
                press(&mut host, Key::Command('m'), tenxer_toggle_mods());
                idle(&mut host);
                assert!(is_open(host.app()));
                assert!(!host.app().filter.session.is_active());
                assert!(!has_pending_search(host.app()));
                assert!(!Where::Columns.shows_hits(host.app(), 0));
            },
        );
    }

    fn nested_note_fixture() -> tempfile::TempDir {
        let folder = tempfile::tempdir().expect("tempdir");
        std::fs::write(folder.path().join("note-a.md"), "root note").expect("note-a");
        let sub = folder.path().join("alpha-folder");
        std::fs::create_dir(&sub).expect("alpha-folder");
        std::fs::write(sub.join("note-b.md"), "nested note").expect("note-b");
        folder
    }

    fn toggle_subfolders_in_settings(host: &mut Offscreen, expected: bool) {
        let ctrl = Mods {
            ctrl: true,
            ..Mods::default()
        };
        press(host, Key::Text(",".to_owned()), ctrl);
        assert!(
            host.app().settings_dialog.is_open(),
            "Settings did not open"
        );
        host.runtime().update(|_, tx| {
            tx.focus("settings-switch-subfolders", true);
        });
        host.runtime().frame(0.0);
        press(host, Key::Text(" ".to_owned()), Mods::default());
        assert_eq!(
            shell::preferences(host.app()).filter_include_subfolders,
            expected,
            "Include subfolders switch did not flip"
        );
        press(host, Key::Escape, Mods::default());
        assert!(
            !host.app().settings_dialog.is_open(),
            "Settings did not close"
        );
    }

    fn ctrl_f_refreshes_on_include_subfolders_toggle(mode: &'static str, place: Where, name: &str) {
        hosted_with(
            MODULE,
            mode,
            "tenxer_mode = false\nfilter_include_subfolders = true\n".to_owned(),
            name,
            |mut host| {
                let folder = nested_note_fixture();
                host.app().open(Location::local(folder.path()));
                assert!(
                    host.run_until(PATIENCE, |h| place.listed(h.app(), 0)),
                    "{mode}: folder was not listed"
                );
                idle(&mut host);

                let ctrl = Mods {
                    ctrl: true,
                    ..Mods::default()
                };
                press(&mut host, Key::Text("f".to_owned()), ctrl);
                for ch in "note-b".chars() {
                    press(&mut host, Key::Text(ch.to_string()), Mods::default());
                }
                let nested_hit = host.run_until(PATIENCE, |h| {
                    place.shows_hits(h.app(), 0)
                        && !has_pending_search(h.app())
                        && shown_names(h, place) == vec!["note-b.md"]
                });
                assert!(
                    nested_hit,
                    "{mode}: recursive filter should find alpha-folder/note-b.md; got {:?}",
                    shown_names(&host, place)
                );
                assert_eq!(status(host.app()), None);

                toggle_subfolders_in_settings(&mut host, false);
                assert!(is_open(host.app()), "{mode}: Ctrl+F filter stays open");
                assert_eq!(host.app().filter.state.text(), "note-b");
                let flat_empty = host.run_until(PATIENCE, |h| {
                    place.shows_hits(h.app(), 0)
                        && !has_pending_search(h.app())
                        && shown_names(h, place).is_empty()
                        && status(h.app()).as_deref() == Some("No matching files")
                });
                assert!(
                    flat_empty,
                    "{mode}: disabling Include subfolders should drop nested hit; got {:?}, status={:?}",
                    shown_names(&host, place),
                    status(host.app())
                );

                toggle_subfolders_in_settings(&mut host, true);
                assert!(is_open(host.app()), "{mode}: Ctrl+F filter stays open");
                assert_eq!(host.app().filter.state.text(), "note-b");
                let restored = host.run_until(PATIENCE, |h| {
                    place.shows_hits(h.app(), 0)
                        && !has_pending_search(h.app())
                        && shown_names(h, place) == vec!["note-b.md"]
                });
                assert!(
                    restored,
                    "{mode}: re-enabling Include subfolders should restore nested hit; got {:?}",
                    shown_names(&host, place)
                );
                assert_eq!(status(host.app()), None);
            },
        );
    }

    #[test]
    fn toggling_include_subfolders_refreshes_open_ctrl_f_in_columns() {
        ctrl_f_refreshes_on_include_subfolders_toggle(
            "columns",
            Where::Columns,
            "hosted::toggling_include_subfolders_refreshes_open_ctrl_f_in_columns",
        );
    }

    #[test]
    fn toggling_include_subfolders_refreshes_open_ctrl_f_in_list() {
        ctrl_f_refreshes_on_include_subfolders_toggle(
            "list",
            Where::List,
            "hosted::toggling_include_subfolders_refreshes_open_ctrl_f_in_list",
        );
    }

    #[test]
    fn toggling_include_subfolders_refreshes_open_ctrl_f_in_icons() {
        ctrl_f_refreshes_on_include_subfolders_toggle(
            "icons",
            Where::Icons,
            "hosted::toggling_include_subfolders_refreshes_open_ctrl_f_in_icons",
        );
    }

    #[test]
    fn cross_window_include_subfolders_toggle_refreshes_sibling_open_filter() {
        crate::test_support::in_own_process(
            &format!(
                "{MODULE}::hosted::cross_window_include_subfolders_toggle_refreshes_sibling_open_filter"
            ),
            &[],
            || {
                let path = strata_desktop::settings::settings_path();
                if let Some(parent) = path.parent() {
                    std::fs::create_dir_all(parent).expect("settings dir");
                }
                std::fs::write(
                    &path,
                    "browser_mode = \"columns\"\ntenxer_mode = false\nfilter_include_subfolders = true\n",
                )
                .expect("write settings");

                let folder = nested_note_fixture();
                let ui = crate::startup::UiThread::claim().expect("the UI thread");
                let mut first = Offscreen::new(ui, crate::startup::load_settings());
                let mut second = Offscreen::new(ui, shell::share_settings(first.app()));
                second.app().open(Location::local(folder.path()));
                assert!(
                    second.run_until(PATIENCE, |h| Where::Columns.listed(h.app(), 0)),
                    "sibling folder was not listed"
                );
                idle(&mut second);

                let ctrl = Mods {
                    ctrl: true,
                    ..Mods::default()
                };
                press(&mut second, Key::Text("f".to_owned()), ctrl);
                for ch in "note-b".chars() {
                    press(&mut second, Key::Text(ch.to_string()), Mods::default());
                }
                assert!(
                    second.run_until(PATIENCE, |h| {
                        Where::Columns.shows_hits(h.app(), 0)
                            && !has_pending_search(h.app())
                            && shown_names(h, Where::Columns) == vec!["note-b.md"]
                    }),
                    "sibling recursive filter should match alpha-folder/note-b.md"
                );

                first.runtime().update(|app, _| {
                    shell::saved(app).change(|s| s.filter_include_subfolders = false);
                });
                second.runtime().update(|app, tx| {
                    assert!(shell::settle(app, tx));
                    assert!(has_pending_search(app));
                });
                assert!(
                    second.run_until(PATIENCE, |h| {
                        !shell::preferences(h.app()).filter_include_subfolders
                            && !has_pending_search(h.app())
                            && shown_names(h, Where::Columns).is_empty()
                    }),
                    "sibling filter should drop nested hit after cross-window toggle OFF"
                );

                first.runtime().update(|app, _| {
                    shell::saved(app).change(|s| s.filter_include_subfolders = true);
                });
                second.runtime().update(|app, tx| {
                    assert!(shell::settle(app, tx));
                    assert!(has_pending_search(app));
                });
                assert!(
                    second.run_until(PATIENCE, |h| {
                        shell::preferences(h.app()).filter_include_subfolders
                            && !has_pending_search(h.app())
                            && shown_names(h, Where::Columns) == vec!["note-b.md"]
                    }),
                    "sibling filter should restore nested hit after cross-window toggle ON"
                );
            },
        );
    }

    #[test]
    fn toggling_include_subfolders_with_closed_or_empty_filter_starts_no_search() {
        hosted_with(
            MODULE,
            "columns",
            "tenxer_mode = false\nfilter_include_subfolders = true\n".to_owned(),
            "hosted::toggling_include_subfolders_with_closed_or_empty_filter_starts_no_search",
            |mut host| {
                let folder = nested_note_fixture();
                host.app().open(Location::local(folder.path()));
                assert!(
                    host.run_until(PATIENCE, |h| Where::Columns.listed(h.app(), 0)),
                    "folder was not listed"
                );
                idle(&mut host);

                // Closed filter: toggling Include subfolders starts no search.
                host.runtime().update(|app, _| {
                    shell::saved(app).change(|s| s.filter_include_subfolders = false);
                });
                idle(&mut host);
                assert!(!is_open(host.app()));
                assert!(!host.app().filter.session.is_active());
                assert!(!has_pending_search(host.app()));

                // Open Ctrl+F with an empty query: toggling starts no search.
                let ctrl = Mods {
                    ctrl: true,
                    ..Mods::default()
                };
                press(&mut host, Key::Text("f".to_owned()), ctrl);
                assert!(is_open(host.app()));
                host.runtime().update(|app, _| {
                    shell::saved(app).change(|s| s.filter_include_subfolders = true);
                });
                idle(&mut host);
                assert!(is_open(host.app()));
                assert!(!host.app().filter.session.is_active());
                assert!(!has_pending_search(host.app()));
                assert!(!Where::Columns.shows_hits(host.app(), 0));
            },
        );
    }

    #[test]
    fn toggling_include_subfolders_keeps_tenxer_filter_and_search_scope() {
        hosted_with(
            MODULE,
            "columns",
            "tenxer_mode = true\nfilter_include_subfolders = true\n".to_owned(),
            "hosted::toggling_include_subfolders_keeps_tenxer_filter_and_search_scope",
            |mut host| {
                let folder = nested_note_fixture();
                host.app().open(Location::local(folder.path()));
                assert!(
                    host.run_until(PATIENCE, |h| Where::Columns.listed(h.app(), 0)),
                    "folder was not listed"
                );
                host.runtime().update(|_, tx| {
                    tx.focus(Where::Columns.view_key(), true);
                });
                idle(&mut host);

                // 10xer `f` stays flat and ignores Include subfolders toggles.
                press(&mut host, Key::Text("f".to_owned()), Mods::default());
                for ch in "note".chars() {
                    press(&mut host, Key::Text(ch.to_string()), Mods::default());
                }
                press(&mut host, Key::Enter, Mods::default());
                assert!(
                    host.run_until(PATIENCE, |h| {
                        Where::Columns.shows_hits(h.app(), 0)
                            && !has_pending_search(h.app())
                            && shown_names(h, Where::Columns) == vec!["note-a.md"]
                    }),
                    "10xer `f` filter should stay flat and match only note-a.md"
                );
                let flat_gen = host.app().filter.session.generation();
                for enabled in [false, true] {
                    host.runtime().update(|app, _| {
                        shell::saved(app).change(|s| s.filter_include_subfolders = enabled);
                    });
                    idle(&mut host);
                    assert_eq!(host.app().filter.session.generation(), flat_gen);
                    assert_eq!(shown_names(&host, Where::Columns), vec!["note-a.md"]);
                }

                // 10xer `s` stays recursive even when Include subfolders turns OFF.
                press(&mut host, Key::Text("s".to_owned()), Mods::default());
                for ch in "note-b".chars() {
                    press(&mut host, Key::Text(ch.to_string()), Mods::default());
                }
                press(&mut host, Key::Enter, Mods::default());
                assert!(
                    host.run_until(PATIENCE, |h| {
                        Where::Columns.shows_hits(h.app(), 0)
                            && !has_pending_search(h.app())
                            && shown_names(h, Where::Columns) == vec!["note-b.md"]
                    }),
                    "10xer `s` search should match alpha-folder/note-b.md"
                );
                let search_gen = host.app().filter.session.generation();
                host.runtime().update(|app, _| {
                    shell::saved(app).change(|s| s.filter_include_subfolders = false);
                });
                idle(&mut host);
                assert_eq!(host.app().filter.session.generation(), search_gen);
                assert_eq!(shown_names(&host, Where::Columns), vec!["note-b.md"]);
            },
        );
    }

    fn filter_status_nodes(host: &Offscreen) -> Vec<(String, String)> {
        let tree = host.tree();
        all(&tree, &|node| node["key"] == "filter-status")
            .into_iter()
            .map(|node| (text(node, "role"), text(node, "name")))
            .collect()
    }

    fn deliver_batch(
        host: &mut Offscreen,
        query: &str,
        items: Vec<SearchItem>,
        coverage: SearchCoverage,
    ) {
        host.runtime().update(|app, tx| {
            let batch = Batch {
                generation: app.filter.session.generation(),
                query: query.to_owned(),
                has_more: false,
                candidates: items.len(),
                items,
                indexing: false,
                coverage,
            };
            assert!(
                delivered(app, batch, tx),
                "expected active query batch to be accepted"
            );
        });
        host.runtime().frame(0.0);
    }

    fn assert_partial_coverage_status_lifecycle(mode: &'static str, place: Where, name: &str) {
        hosted_in(MODULE, mode, name, |mut host| {
            let folder = fixture();
            host.app().open(Location::local(folder.path()));
            assert!(
                host.run_until(PATIENCE, |h| place.listed(h.app(), 0)),
                "{mode}: folder was not listed"
            );
            let ctrl = Mods {
                ctrl: true,
                ..Mods::default()
            };
            press(&mut host, Key::Text("f".to_owned()), ctrl);
            for ch in "photo".chars() {
                press(&mut host, Key::Text(ch.to_string()), Mods::default());
            }
            assert!(
                host.run_until(PATIENCE, |h| {
                    place.shows_hits(h.app(), 0)
                        && !has_pending_search(h.app())
                        && shown_names(h, place) == vec!["photo.txt"]
                }),
                "{mode}: expected initial complete match"
            );
            assert_eq!(status(host.app()), None);
            assert!(filter_status_nodes(&host).is_empty());

            // Partial coverage with non-empty matches exposes role="status" with Settings hint.
            let hit = host.app().filter.items[0].clone();
            let entry_limit = SearchCoverage {
                entry_limit: true,
                ..SearchCoverage::default()
            };
            let limit_message = entry_limit.message();
            assert!(
                limit_message.contains("Settings → General → Search & filtering."),
                "expected limit hint in coverage message: {limit_message}"
            );
            deliver_batch(&mut host, "photo", vec![hit.clone()], entry_limit);
            assert_eq!(status(host.app()).as_deref(), Some(limit_message.as_str()));
            assert_eq!(
                filter_status_nodes(&host),
                vec![("status".to_owned(), limit_message.clone())],
                "{mode}: partial hits should expose a single role=status banner"
            );

            // Keyboard navigation from the field still lands on the hit without banner interference.
            press(&mut host, Key::Down, Mods::default());
            assert_eq!(
                shown_names(&host, place),
                vec!["photo.txt"],
                "{mode}: partial banner must keep result rows navigable"
            );
            let (_, selection) = place
                .shown_with_selection(host.app(), 0)
                .expect("results selection");
            assert_eq!(
                selection.len(),
                1,
                "{mode}: Down should select the match even with partial banner shown"
            );

            // Partial coverage with zero matches combines "No matching files" and the reason.
            let unreadable = SearchCoverage {
                unreadable: true,
                ..SearchCoverage::default()
            };
            let unreadable_message = unreadable.message();
            let combined = join_sentences("No matching files", &unreadable_message);
            deliver_batch(&mut host, "photo", Vec::new(), unreadable);
            assert_eq!(status(host.app()).as_deref(), Some(combined.as_str()));
            assert_eq!(
                filter_status_nodes(&host),
                vec![("status".to_owned(), combined.clone())],
                "{mode}: empty partial search should combine No matching files and reason"
            );

            // A subsequent complete batch clears the partial coverage status.
            deliver_batch(
                &mut host,
                "photo",
                vec![hit.clone()],
                SearchCoverage::default(),
            );
            assert_eq!(status(host.app()), None);
            assert!(
                filter_status_nodes(&host).is_empty(),
                "{mode}: complete batch with hits should clear partial status"
            );
            deliver_batch(&mut host, "photo", Vec::new(), SearchCoverage::default());
            assert_eq!(status(host.app()).as_deref(), Some("No matching files"));
            assert_eq!(
                filter_status_nodes(&host),
                vec![("status".to_owned(), "No matching files".to_owned())],
                "{mode}: complete empty batch should show only No matching files"
            );

            // Closing the filter drops partial coverage so reopening a fresh search never leaks it.
            deliver_batch(&mut host, "photo", vec![hit], entry_limit);
            assert_eq!(status(host.app()).as_deref(), Some(limit_message.as_str()));
            press(&mut host, Key::Escape, Mods::default());
            assert!(!is_open(host.app()));
            assert_eq!(status(host.app()), None);
            assert!(filter_status_nodes(&host).is_empty());

            press(&mut host, Key::Text("f".to_owned()), ctrl);
            for ch in "photo".chars() {
                press(&mut host, Key::Text(ch.to_string()), Mods::default());
            }
            assert!(
                host.run_until(PATIENCE, |h| {
                    place.shows_hits(h.app(), 0)
                        && !has_pending_search(h.app())
                        && shown_names(h, place) == vec!["photo.txt"]
                }),
                "{mode}: reopened search did not finish"
            );
            assert_eq!(
                status(host.app()),
                None,
                "{mode}: stale partial coverage leaked into reopened search"
            );
            assert!(filter_status_nodes(&host).is_empty());
        });
    }

    #[test]
    fn partial_coverage_exposes_status_with_hits_and_when_empty_in_columns() {
        assert_partial_coverage_status_lifecycle(
            "columns",
            Where::Columns,
            "hosted::partial_coverage_exposes_status_with_hits_and_when_empty_in_columns",
        );
    }

    #[test]
    fn partial_coverage_exposes_status_with_hits_and_when_empty_in_icons() {
        assert_partial_coverage_status_lifecycle(
            "icons",
            Where::Icons,
            "hosted::partial_coverage_exposes_status_with_hits_and_when_empty_in_icons",
        );
    }

    #[test]
    fn partial_coverage_exposes_status_with_hits_and_when_empty_in_list() {
        assert_partial_coverage_status_lifecycle(
            "list",
            Where::List,
            "hosted::partial_coverage_exposes_status_with_hits_and_when_empty_in_list",
        );
    }

    #[test]
    fn low_search_entry_limit_shows_partial_coverage_status_end_to_end() {
        hosted_in(
            MODULE,
            "columns",
            "hosted::low_search_entry_limit_shows_partial_coverage_status_end_to_end",
            |mut host| {
                let folder = tempfile::tempdir().expect("tempdir");
                for i in 0..6 {
                    std::fs::write(folder.path().join(format!("item-{i}.txt")), "x")
                        .expect("write file");
                }
                host.runtime().update(|app, _| {
                    shell::saved(app).change(|s| {
                        s.tenxer_mode = false;
                        s.search_entry_limit = 2;
                    });
                });
                host.app().open(Location::local(folder.path()));
                assert!(
                    host.run_until(PATIENCE, |h| Where::Columns.listed(h.app(), 0)),
                    "folder was not listed"
                );
                let ctrl = Mods {
                    ctrl: true,
                    ..Mods::default()
                };
                press(&mut host, Key::Text("f".to_owned()), ctrl);
                for ch in "item".chars() {
                    press(&mut host, Key::Text(ch.to_string()), Mods::default());
                }
                let expected = SearchCoverage {
                    entry_limit: true,
                    ..SearchCoverage::default()
                }
                .message();
                assert!(
                    host.run_until(PATIENCE, |h| {
                        Where::Columns.shows_hits(h.app(), 0)
                            && !has_pending_search(h.app())
                            && status(h.app()).as_deref() == Some(expected.as_str())
                    }),
                    "expected live partial coverage status {expected:?}, got {:?}",
                    status(host.app())
                );
                assert_eq!(
                    filter_status_nodes(&host),
                    vec![("status".to_owned(), expected)],
                    "live entry-limited search should render role=status banner"
                );

                // Raising the limit and querying again restarts the worker and clears partial status.
                host.runtime().update(|app, _| {
                    shell::saved(app).change(|s| s.search_entry_limit = 0);
                });
                press(&mut host, Key::Text("-".to_owned()), Mods::default());
                assert!(
                    host.run_until(PATIENCE, |h| {
                        Where::Columns.shows_hits(h.app(), 0)
                            && !has_pending_search(h.app())
                            && shown_names(h, Where::Columns).len() == 6
                            && status(h.app()).is_none()
                    }),
                    "raising entry limit should clear partial status, got {:?}",
                    status(host.app())
                );
                assert!(filter_status_nodes(&host).is_empty());
            },
        );
    }
}

mod descent;
mod in_place;
mod tenxer_focus;
mod thumbs;
