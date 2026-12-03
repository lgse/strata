// SPDX-License-Identifier: MIT

use super::descent::{SlashEdit, slash_over};

#[test]
fn a_lone_slash_over_a_query_enters_and_any_other_edit_types() {
    let sl = |before, caret| Some(SlashEdit { before, caret });
    for (before, after, entered, descends) in [
        ("doc", "doc/", sl("doc", 3), true),
        ("doc", "/", sl("doc", 3), true),
        ("hello", "h/o", sl("hello", 4), true),
        ("ab", "a/b", sl("ab", 1), true),
        ("ab", "/ab", sl("ab", 0), true),
        ("a/", "a//", sl("a/", 2), true),
        ("", "/", sl("", 0), false),
        ("  ", "  /", sl("  ", 2), false),
        ("", "foo/bar", None, false),
        ("doc", "doc/x", None, false),
        ("doc", "do", None, false),
        ("doc/", "/", None, false),
        ("été", "été/", sl("été", 5), true),
        ("café", "ca/fé", sl("café", 2), true),
        ("café", "caé", None, false),
        ("日本語", "本語", None, false),
        ("doc", "doc//", None, false),
    ] {
        let got = slash_over(before, after);
        assert_eq!(
            (got, got.is_some_and(|e| e.descends())),
            (entered, descends),
            "{before}->{after}"
        );
    }
}

/// Polls the GLib main context until the filter debounce timer fires and queues
/// its Rune update, without advancing Rune frames prematurely.
fn wait_for_debounce(host: &crate::host::offscreen::Offscreen) {
    let deadline = std::time::Instant::now() + crate::test_support::PATIENCE;
    while host.app().filter.debounce.borrow().is_some() {
        assert!(
            std::time::Instant::now() < deadline,
            "filter debounce timer did not fire within {:?}",
            crate::test_support::PATIENCE
        );
        if !glib::MainContext::default().iteration(false) {
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
    }
    while glib::MainContext::default().iteration(false) {}
}

mod hosted {
    use rune::{Key, Mods};
    use strata_components::collection::selection::Extend;
    use strata_core::{i18n::join_sentences, model::Location};
    use strata_fs::services::{SearchCoverage, SearchItem};

    use super::super::{
        Where, delivered, has_pending_search, is_open, open, picked, queried, session::Batch,
        status,
    };
    use crate::{
        commands::Holds,
        filter::Filter,
        host::offscreen::Offscreen,
        shell,
        slots::Part,
        startup::{UiThread, load_settings},
        test_support::{
            PATIENCE, fixture, in_own_process,
            view::{all, field, idle, press, text},
        },
    };

    const MODULE: &str = "filter::tests::hosted";

    fn ctrl() -> Mods {
        Mods {
            ctrl: true,
            ..Default::default()
        }
    }
    fn tenxer_mods() -> Mods {
        let mut m = ctrl();
        (m.cmd, m.shift) = (true, true);
        m
    }
    fn type_text(h: &mut Offscreen, s: &str) {
        for ch in s.chars() {
            press(h, Key::Text(ch.to_string()), Mods::default());
        }
    }
    fn new_host(ui: UiThread, mode: &str, extra: &str) -> Offscreen {
        let cfg = strata_core::storage::config_directory().join("settings.toml");
        std::fs::create_dir_all(cfg.parent().unwrap()).unwrap();
        std::fs::write(&cfg, format!("browser_mode = \"{mode}\"\n{extra}")).unwrap();
        Offscreen::new(ui, load_settings())
    }
    fn open_listed(h: &mut Offscreen, place: Where, path: &std::path::Path) {
        h.app().open(Location::local(path));
        assert!(h.run_until(PATIENCE, |h| place.listed(h.app(), 0)));
        idle(h);
    }
    fn shown_names(h: &Offscreen, place: Where) -> Vec<String> {
        place
            .shown_with_selection(h.app(), 0)
            .map(|(s, _)| (0..s.len()).map(|i| s.entry(i).name.to_owned()).collect())
            .unwrap_or_default()
    }
    fn wait_names(h: &mut Offscreen, place: Where, want: &[&str]) {
        assert!(h.run_until(PATIENCE, |h| !has_pending_search(h.app())
            && shown_names(h, place) == want));
    }
    fn status_nodes(h: &Offscreen) -> Vec<(String, String)> {
        let t = h.tree();
        all(&t, &|n| n["key"] == "filter-status")
            .into_iter()
            .map(|n| (text(n, "role"), text(n, "name")))
            .collect()
    }
    fn row_description(h: &Offscreen, name: &str) -> String {
        let t = h.tree();
        let node = all(&t, &|n| {
            matches!(
                n["role"].as_str(),
                Some("list-box-option" | "list-item" | "grid-cell")
            ) && n["name"] == name
        })
        .into_iter()
        .next()
        .unwrap_or_else(|| panic!("row `{name}` not found in tree"));
        text(node, "description")
    }
    fn deliver(h: &mut Offscreen, query: &str, items: Vec<SearchItem>, coverage: SearchCoverage) {
        h.runtime().update(|a, tx| {
            let b = Batch {
                generation: a.filter.session.generation(),
                query: query.into(),
                has_more: false,
                candidates: items.len(),
                items,
                indexing: false,
                coverage,
            };
            assert!(delivered(a, b, tx));
        });
        h.runtime().frame(0.0);
    }
    fn toggle_subfolders(h: &mut Offscreen, expected: bool) {
        press(h, Key::Text(",".into()), ctrl());
        h.runtime()
            .update(|_, tx| tx.focus("settings-switch-subfolders", true));
        h.runtime().frame(0.0);
        press(h, Key::Text(" ".into()), Mods::default());
        assert_eq!(
            shell::preferences(h.app()).filter_include_subfolders,
            expected
        );
        press(h, Key::Escape, Mods::default());
    }

    #[test]
    fn debounce_stale_batch_range_down_and_slash_descent() {
        in_own_process(
            &format!("{MODULE}::debounce_stale_batch_range_down_and_slash_descent"),
            &[],
            || {
                let ui = UiThread::claim().expect("UI thread");
                let folder = fixture();

                // 1. Superseded debounce searches nothing; stale batch dropped; Ctrl+F->Down selects last in Columns.
                let mut h = new_host(ui, "columns", "");
                open_listed(&mut h, Where::Columns, folder.path());

                h.runtime().update(|a, tx| {
                    assert!(open(a, None, tx));
                    queried(a, "readme".into(), tx);
                });
                super::wait_for_debounce(&h);
                h.runtime().update(|a, tx| queried(a, "todo".into(), tx));
                h.runtime().frame(0.0);
                assert!(!h.app().filter.session.is_active());

                h.runtime()
                    .update(|a, tx| assert!(open(a, Some("photo"), tx)));
                assert!(h.run_until(PATIENCE, |h| h.app().filter.found.len() == 1));
                h.runtime().update(|a, tx| {
                    let stale = Batch {
                        generation: a.filter.session.generation(),
                        query: "readme".into(),
                        items: vec![],
                        has_more: false,
                        candidates: 0,
                        indexing: false,
                        coverage: Default::default(),
                    };
                    assert!(!delivered(a, stale, tx));
                });
                assert_eq!(h.app().filter.found.len(), 1);

                press(&mut h, Key::Escape, Mods::default());
                press(&mut h, Key::Text("f".into()), ctrl());
                type_text(&mut h, "txt");
                assert!(h.run_until(PATIENCE, |h| {
                    h.app()
                        .columns
                        .shown_with_selection(0)
                        .is_some_and(|(s, _)| s.len() == 4)
                }));
                press(&mut h, Key::Down, Mods::default());
                press(&mut h, Key::End, Mods::default());
                let shift = Mods {
                    shift: true,
                    ..Default::default()
                };
                press(&mut h, Key::Home, shift);
                press(&mut h, Key::Text("f".into()), ctrl());
                press(&mut h, Key::Down, Mods::default());
                let (src, sel) = h.app().columns.shown_with_selection(0).unwrap();
                assert_eq!((sel.len(), sel.cursor_index(src)), (1, Some(3)));
                drop(h);

                // 2. Ctrl+F->Down over a range in Icons selects first.
                let mut h = new_host(ui, "icons", "");
                open_listed(&mut h, Where::Icons, folder.path());
                press(&mut h, Key::Text("f".into()), ctrl());
                type_text(&mut h, "txt");
                assert!(h.run_until(PATIENCE, |h| h.app().filter.pane.source().len() == 4));
                h.runtime().update(|a, tx| {
                    let (s, c) = a.filter.pane.parts_mut();
                    let _ = c.selection.select_only(s, 0);
                    let _ = c.selection.extend_to(s, 3, Extend::Replace);
                    c.note_selection(s);
                    picked(a);
                    tx.focus("icons", true);
                });
                h.runtime().frame(0.0);
                press(&mut h, Key::Text("f".into()), ctrl());
                press(&mut h, Key::Down, Mods::default());
                let p = &h.app().filter.pane;
                assert_eq!(
                    (
                        p.collection().selection.len(),
                        p.collection().selection.cursor_index(p.source())
                    ),
                    (1, Some(0))
                );
                drop(h);

                // 3. `/` descent in Columns and List enters folder keeping empty filter focused.
                let pics = Location::local(folder.path().join("pictures"));
                for (mode, place) in [("columns", Where::Columns), ("list", Where::List)] {
                    let mut h = new_host(ui, mode, "");
                    open_listed(&mut h, place, folder.path());
                    press(&mut h, Key::Text("f".into()), ctrl());
                    type_text(&mut h, "pictures");
                    assert!(h.run_until(PATIENCE, |h| !h.app().filter.found.is_empty()));
                    press(&mut h, Key::Text("/".into()), Mods::default());
                    assert!(h.run_until(PATIENCE, |h| {
                        h.app().browser().location_at(0) == Some(pics.clone())
                            && place.listed(h.app(), 0)
                            && field(h) == Some((String::new(), true))
                    }));
                    assert_eq!(<Filter as Part>::keyboard(h.app()), Some(Holds::Filter));
                }
            },
        );
    }

    #[test]
    fn live_tenxer_and_subfolder_toggles_and_partial_coverage_lifecycle() {
        in_own_process(
            &format!("{MODULE}::live_tenxer_and_subfolder_toggles_and_partial_coverage_lifecycle"),
            &[],
            || {
                let ui = UiThread::claim().expect("UI thread");
                let dir = tempfile::tempdir().unwrap();
                std::fs::write(dir.path().join("readme.md"), "hello").unwrap();
                std::fs::write(dir.path().join("note-a.md"), "root").unwrap();
                let sub = dir.path().join("alpha-folder");
                std::fs::create_dir(&sub).unwrap();
                std::fs::write(sub.join("note-b.md"), "nested").unwrap();
                std::fs::write(sub.join("deep.txt"), "deep").unwrap();
                let inner = sub.join("inner");
                std::fs::create_dir(&inner).unwrap();
                std::fs::write(inner.join("leaf.md"), "leaf").unwrap();
                let root_prefix = dir.path().to_string_lossy().into_owned();

                // 1. Toggling 10xer & Include subfolders + partial coverage banner across Columns, List, Icons.
                for (mode, place) in [
                    ("columns", Where::Columns),
                    ("list", Where::List),
                    ("icons", Where::Icons),
                ] {
                    let mut h = new_host(
                        ui,
                        mode,
                        "tenxer_mode = false\nfilter_include_subfolders = true\n",
                    );
                    open_listed(&mut h, place, dir.path());

                    press(&mut h, Key::Text("f".into()), ctrl());
                    type_text(&mut h, "rdm");
                    assert!(h.run_until(PATIENCE, |h| place.shows_hits(h.app(), 0)
                        && status(h.app()).as_deref() == Some("No matching files")));
                    press(&mut h, Key::Command('m'), tenxer_mods());
                    wait_names(&mut h, place, &["readme.md"]);
                    press(&mut h, Key::Command('m'), tenxer_mods());
                    wait_names(&mut h, place, &[]);
                    if mode == "columns" {
                        h.runtime()
                            .update(|a, _| shell::saved(a).change(|s| s.tenxer_mode = true));
                        wait_names(&mut h, place, &["readme.md"]);
                        h.runtime()
                            .update(|a, _| shell::saved(a).change(|s| s.tenxer_mode = false));
                        idle(&mut h);
                    }

                    // Partial coverage banner lifecycle (once, in Columns — shared FilterBar).
                    press(&mut h, Key::Escape, Mods::default());
                    press(&mut h, Key::Text("f".into()), ctrl());
                    type_text(&mut h, "note-b");
                    wait_names(&mut h, place, &["note-b.md"]);
                    let desc = row_description(&h, "note-b.md");
                    assert!(
                        desc.ends_with("alpha-folder/note-b.md") && !desc.contains(&root_prefix),
                        "{mode} recursive description should be relative, got `{desc}`"
                    );
                    if mode == "columns" {
                        // Columns -> List -> Columns preserves relative path in Columns.
                        press(&mut h, Key::Text("3".into()), ctrl());
                        assert!(
                            h.run_until(PATIENCE, |h| Where::shown(h.app()) == Some(Where::List)
                                && row_description(h, "note-b.md") == "alpha-folder/note-b.md")
                        );
                        press(&mut h, Key::Text("1".into()), ctrl());
                        assert!(h.run_until(PATIENCE, |h| Where::shown(h.app())
                            == Some(Where::Columns)
                            && row_description(h, "note-b.md") == "File, alpha-folder/note-b.md"));

                        let hit = h.app().filter.items[0].clone();
                        let limit_cov = SearchCoverage {
                            entry_limit: true,
                            ..Default::default()
                        };
                        let limit_msg = limit_cov.message();
                        assert!(limit_msg.contains("Settings → General → Search & filtering."));
                        deliver(&mut h, "note-b", vec![hit.clone()], limit_cov);
                        assert_eq!(status_nodes(&h), [("status".into(), limit_msg)]);
                        let un = SearchCoverage {
                            unreadable: true,
                            ..Default::default()
                        };
                        deliver(&mut h, "note-b", vec![], un);
                        assert_eq!(
                            status_nodes(&h),
                            [(
                                "status".into(),
                                join_sentences("No matching files", &un.message())
                            )]
                        );
                        deliver(&mut h, "note-b", vec![hit], Default::default());
                        assert!(status_nodes(&h).is_empty());
                    }

                    toggle_subfolders(&mut h, false);
                    wait_names(&mut h, place, &[]);
                    if mode == "columns" {
                        // Direct child with subfolders off carries no path subtitle.
                        press(&mut h, Key::Escape, Mods::default());
                        press(&mut h, Key::Text("f".into()), ctrl());
                        type_text(&mut h, "note-a");
                        wait_names(&mut h, place, &["note-a.md"]);
                        assert_eq!(row_description(&h, "note-a.md"), "File");
                        press(&mut h, Key::Escape, Mods::default());
                        press(&mut h, Key::Text("f".into()), ctrl());
                        type_text(&mut h, "note-b");
                        wait_names(&mut h, place, &[]);
                    }
                    toggle_subfolders(&mut h, true);
                    wait_names(&mut h, place, &["note-b.md"]);
                    if mode == "columns" {
                        // Filtering nested column (depth 1) strips column 1's folder, not column 0.
                        press(&mut h, Key::Escape, Mods::default());
                        h.app().browser().select(0, 0);
                        assert!(h.run_until(PATIENCE, |h| {
                            h.app().columns.column_count() >= 2 && Where::Columns.listed(h.app(), 1)
                        }));
                        h.runtime()
                            .update(|_, tx| tx.focus(Where::Columns.view_key(), true));
                        idle(&mut h);
                        press(&mut h, Key::Right, Mods::default());
                        assert!(h.run_until(PATIENCE, |h| h.app().columns.active() == 1));
                        press(&mut h, Key::Text("f".into()), ctrl());
                        type_text(&mut h, "leaf");
                        assert!(h.run_until(PATIENCE, |h| {
                            !has_pending_search(h.app())
                                && Where::Columns.shows_hits(h.app(), 1)
                                && row_description(h, "leaf.md") == "File, inner/leaf.md"
                        }));
                    }
                }

                // 2. 10xer `f`/`s` scope isolation & exit close, low entry limit E2E.
                let mut h = new_host(
                    ui,
                    "columns",
                    "tenxer_mode = true\nfilter_include_subfolders = true\n",
                );
                open_listed(&mut h, Where::Columns, dir.path());

                h.runtime()
                    .update(|_, tx| tx.focus(Where::Columns.view_key(), true));
                idle(&mut h);
                press(&mut h, Key::Text("f".into()), Mods::default());
                type_text(&mut h, "note");
                press(&mut h, Key::Enter, Mods::default());
                wait_names(&mut h, Where::Columns, &["note-a.md"]);
                let g0 = h.app().filter.session.generation();
                h.runtime()
                    .update(|a, _| shell::saved(a).change(|s| s.filter_include_subfolders = false));
                idle(&mut h);
                assert_eq!(h.app().filter.session.generation(), g0);
                h.runtime()
                    .update(|a, _| shell::saved(a).change(|s| s.tenxer_mode = false));
                idle(&mut h);
                assert!(!is_open(h.app()) && !Where::Columns.shows_hits(h.app(), 0));

                press(&mut h, Key::Command('m'), tenxer_mods());
                press(&mut h, Key::Text("s".into()), Mods::default());
                type_text(&mut h, "deep");
                press(&mut h, Key::Enter, Mods::default());
                wait_names(&mut h, Where::Columns, &["deep.txt"]);
                assert_eq!(
                    super::super::current_hit_path(h.app()).as_deref(),
                    Some("alpha-folder/deep.txt")
                );
                assert_eq!(
                    row_description(&h, "deep.txt"),
                    "File, alpha-folder/deep.txt"
                );
                let g1 = h.app().filter.session.generation();
                h.runtime()
                    .update(|a, _| shell::saved(a).change(|s| s.filter_include_subfolders = true));
                idle(&mut h);
                assert_eq!(h.app().filter.session.generation(), g1);
                press(&mut h, Key::Command('m'), tenxer_mods());
                assert!(!is_open(h.app()));

                // Low search_entry_limit E2E + raising clears banner.
                let many = tempfile::tempdir().unwrap();
                for i in 0..6 {
                    std::fs::write(many.path().join(format!("item-{i}.txt")), "x").unwrap();
                }
                h.runtime()
                    .update(|a, _| shell::saved(a).change(|s| s.search_entry_limit = 2));
                open_listed(&mut h, Where::Columns, many.path());
                press(&mut h, Key::Text("f".into()), ctrl());
                type_text(&mut h, "item");
                let want_msg = SearchCoverage {
                    entry_limit: true,
                    ..Default::default()
                }
                .message();
                assert!(h.run_until(PATIENCE, |h| !has_pending_search(h.app())
                    && status(h.app()).as_deref() == Some(want_msg.as_str())));
                h.runtime()
                    .update(|a, _| shell::saved(a).change(|s| s.search_entry_limit = 0));
                press(&mut h, Key::Text("-".into()), Mods::default());
                assert!(h.run_until(PATIENCE, |h| !has_pending_search(h.app())
                    && shown_names(h, Where::Columns).len() == 6
                    && status(h.app()).is_none()));
                drop(h);

                // 3. Cross-window sibling Include subfolders toggle refreshes sibling open filter.
                let mut first = new_host(
                    ui,
                    "columns",
                    "tenxer_mode = false\nfilter_include_subfolders = true\n",
                );
                let mut second = Offscreen::new(ui, shell::share_settings(first.app()));
                open_listed(&mut second, Where::Columns, dir.path());
                press(&mut second, Key::Text("f".into()), ctrl());
                type_text(&mut second, "note-b");
                wait_names(&mut second, Where::Columns, &["note-b.md"]);
                for (enabled, want) in [(false, &[][..]), (true, &["note-b.md"][..])] {
                    first.runtime().update(|a, _| {
                        shell::saved(a).change(|s| s.filter_include_subfolders = enabled)
                    });
                    second
                        .runtime()
                        .update(|a, tx| assert!(shell::settle(a, tx) && has_pending_search(a)));
                    wait_names(&mut second, Where::Columns, want);
                }
            },
        );
    }
}

mod descent;
mod in_place;
mod tenxer_focus;
mod thumbs;
