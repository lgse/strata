// SPDX-License-Identifier: MIT

#![expect(
    clippy::single_range_in_vec_init,
    reason = "matched text is a list of ranges: a one-range list is meant, not an array of its bounds"
)]

use super::fixture::{self, KEYBOARD_SHORTCUTS, SHORTCUTS};
use super::matching::{MAX_QUERY_CHARS, Prepared, normalized, title_ranges};
use super::state::Change;
use super::{IndexPage, IndexRow, SearchIndex, SettingsSearch, SettingsSearchState};

#[cfg(not(debug_assertions))]
mod perf;

fn find(index: &SearchIndex, query: &str) -> (Option<String>, Vec<String>) {
    let m = Prepared::new(index).find(&normalized(query));
    let page = m.best.map(|(.., p)| index.pages[p].key.clone());
    let rows = index
        .rows
        .iter()
        .zip(&m.rows)
        .filter(|(_, s)| **s)
        .map(|(r, _)| r.key.clone())
        .collect();
    (page, rows)
}

fn translated(rows: Vec<IndexRow>) -> SearchIndex {
    SearchIndex {
        revision: 1,
        pages: vec![IndexPage::new("general", "Allgemein")],
        rows,
    }
}

#[test]
fn strata_queries_matching_typos_cjk_unicode_and_title_ranges() {
    let index = fixture::index();
    type QueryCase<'a> = (&'a [&'a str], Option<&'a str>, &'a [&'a str], &'a [&'a str]);
    let cases: &[QueryCase<'_>] = &[
        (&["font size", "tezt size"], Some("theme"), &["text"], &[]),
        (
            &["Rename", "F2"],
            Some("keyboard"),
            &["keymap.rename", KEYBOARD_SHORTCUTS],
            &["keymap.undo"],
        ),
        (
            &["Ctrl+R"],
            Some("keyboard"),
            &["keymap.redo", "keymap.refresh"],
            &["keymap.copy"],
        ),
        (
            &["Sort chord"],
            Some("keyboard"),
            &["keymap.sort_chord", KEYBOARD_SHORTCUTS],
            &["keymap.copy"],
        ),
        (
            &["Resize images"],
            Some("keyboard"),
            &["keymap.custom_action_1"],
            &["keymap.copy"],
        ),
        (
            &["copy"],
            Some("actions"),
            &["import-action", "version", "keymap.copy"],
            &[],
        ),
        (
            &["import"],
            Some("actions"),
            &["import-action"],
            &["custom-actions"],
        ),
        (&["channel"], Some("updates"), &["channel"], &["check"]),
        (
            &["rollback", "downgrade"],
            Some("updates"),
            &["release"],
            &[],
        ),
        (&["miller"], None, &["columns-sizes"], &[]),
        (
            &["catppuccin", "monochrome"],
            Some("theme"),
            &["file-icon-colors"],
            &[],
        ),
        (&["3d", "mesh"], Some("theme"), &["stl-thumbnails"], &[]),
        (
            &["Corner roundness", "radius"],
            Some("theme"),
            &["roundness"],
            &[],
        ),
        (
            &["Show thumbnails", "photos"],
            Some("theme"),
            &["show-thumbnails"],
            &[],
        ),
        (
            &["typeface", "family"],
            Some("theme"),
            &["interface-font"],
            &[],
        ),
        (
            &["troubleshoot", "ffmpeg"],
            Some("diagnostics"),
            &["diagnostics"],
            &[],
        ),
        (
            &["add-ons", "plugins"],
            Some("integrations"),
            &["integrations"],
            &[],
        ),
        (
            &["Magyar", "Hungarian"],
            Some("general"),
            &["language"],
            &[],
        ),
        (
            &["nfs", "smb"],
            Some("general"),
            &["watch-network-folders"],
            &[],
        ),
        (
            &["per folder"],
            Some("general"),
            &["folder-views", "forget-folder-views"],
            &[],
        ),
        (
            &["timeout"],
            Some("general"),
            &["search-time-limit"],
            &["search-entry-limit"],
        ),
        (&["miles", "gpx"], Some("general"), &["units"], &[]),
        (&["units"], Some("general"), &["units"], &["language"]),
    ];
    for &(queries, page, shown, hidden) in cases {
        for &q in queries {
            let (best, rows) = find(&index, q);
            if let Some(p) = page {
                assert_eq!(best.as_deref(), Some(p), "{q:?}");
            }
            for &r in shown {
                assert!(rows.iter().any(|x| x == r), "{q:?} shows {r}");
            }
            for &r in hidden {
                assert!(!rows.iter().any(|x| x == r), "{q:?} hides {r}");
            }
        }
    }

    // Keyboard page queries list every shortcut row; keybindings tie goes to general's hints.
    let kb_rows: Vec<String> = SHORTCUTS.iter().map(|(k, ..)| k.to_string()).collect();
    let (page, rows) = find(&index, "keybindings");
    assert!(page.as_deref() == Some("general") && rows.contains(&"hints".to_string()));
    for q in ["keybindings", "hotkeys", "keymap", "remap"] {
        let (p, rows) = find(&index, q);
        assert!(kb_rows.iter().all(|r| rows.contains(r)), "{q:?}");
        if q != "keybindings" {
            assert_eq!(p.as_deref(), Some("keyboard"), "{q:?}");
        }
    }

    // Omitted pages & orphan members never match; overlong/empty/punctuation queries match nothing.
    let no_updates = fixture::index_without(&["updates"]);
    assert_eq!(find(&no_updates, "release channel"), (None, Vec::new()));
    let orphan = SearchIndex {
        revision: 1,
        pages: vec![IndexPage::new("one", "One")],
        rows: vec![
            IndexRow::new("units", "one", "Units"),
            IndexRow::new("keys", "two", "Shortcuts"),
            IndexRow::member("reload", "two", "keys", "Reload folder"),
        ],
    };
    assert_eq!(find(&orphan, "reload"), (None, Vec::new()));
    let mut st = SettingsSearchState::new();
    st.set_text("reload");
    let r = st.plan(&orphan).unwrap();
    st.store(r);
    assert!(st.count() == Some(0) && st.no_results());
    assert_eq!(
        find(&index, &"a ".repeat(MAX_QUERY_CHARS / 2 + 1)),
        (None, Vec::new())
    );
    for q in ["", "   ", "+-+"] {
        st.set_text(q);
        if let Some(r) = st.plan(&index) {
            st.store(r);
        }
        assert!(!st.searching());
    }

    // Typo tolerance (<4: 0, 4..5: 1, >=6: 2) and whole-title / contiguous ranking.
    let typos = translated(vec![
        IndexRow::new("tab", "general", "Tab"),
        IndexRow::new("text", "general", "Text"),
        IndexRow::new("folder", "general", "Folders"),
    ]);
    let shows = |q: &str, r: &str| find(&typos, q).1.contains(&r.to_string());
    assert!(
        !shows("tbx", "tab")
            && shows("tezt", "text")
            && !shows("tezz", "text")
            && shows("foldre", "folder")
            && !shows("fxldxx", "folder")
    );
    let rank = SearchIndex {
        revision: 1,
        pages: vec![IndexPage::new("one", "One"), IndexPage::new("two", "Two")],
        rows: vec![
            IndexRow::new("apart", "one", "Limit size"),
            IndexRow::new("inside", "two", "Size limits"),
        ],
    };
    assert_eq!(find(&rank, "size limit").0.as_deref(), Some("two"));

    // Translated title/source/keywords & CJK substring matching.
    let de = translated(vec![
        IndexRow::new("show-thumbnails", "general", "Miniaturansichten anzeigen")
            .source_title("Show thumbnails")
            .keywords("Bilder Fotos"),
    ]);
    for q in ["Miniaturansichten", "show thumbnails", "fotos", "allgemein"] {
        assert_eq!(find(&de, q).1, ["show-thumbnails"]);
    }
    let tr = translated(vec![
        IndexRow::new(
            "sidebar-focus",
            "general",
            "İlk bölmede kenar çubuğuna odaklan",
        ),
        IndexRow::new("sort", "general", "Sıralama ölçütü").keywords("KISAYOL"),
    ]);
    for (q, want) in [
        ("ilk bölme", "sidebar-focus"),
        ("İLK", "sidebar-focus"),
        ("siralama", "sort"),
        ("SIRALAMA", "sort"),
        ("kısayol", "sort"),
    ] {
        assert_eq!(find(&tr, q).1, [want], "q={q:?}");
    }
    let cjk = translated(vec![
        IndexRow::new("video", "general", "硬件加速视频预览"),
        IndexRow::new("default-directory", "general", "デフォルトのディレクトリ"),
        IndexRow::new("omarchy-variant", "general", "Omarchy 主题变体"),
    ]);
    assert_eq!(
        (
            find(&cjk, "视频预览").1,
            find(&cjk, "の").1,
            find(&cjk, "Omarchy主题变体").1
        ),
        (vec!["video".into()], vec![], vec!["omarchy-variant".into()])
    );

    // title_ranges: prefixes, typos, unicode lowercasing (Greek/Turkish), byte boundaries.
    for (title, query, want) in [
        ("Text size", "te si", &[0..2, 5..7][..]),
        ("Text size", "tezt", &[]),
        ("Thumbnail size", "size thumbnail", &[0..9, 10..14]),
        ("Größe der Schrift", "grö", &[0..4]),
        ("硬件加速视频预览", "视频预览", &[12..24]),
        ("ΟΔΟΣ", "οδος", &[0..8]),
        ("Οδός ΟΔΟΣ", "οδος", &[9..17]),
        ("İstanbul", "istanbul", &[0..9]),
        ("İstanbul", "istan", &[0..6]),
        ("İlk bölmede", "ilk", &[0..4]),
        ("SIRALAMA", "sıra", &[0..4]),
        ("Thumbnail size", "thumbnails", &[0..9, 10..11]),
    ] {
        let q = normalized(query);
        let got = title_ranges(title, &q);
        assert!(
            got.iter()
                .all(|r| title.is_char_boundary(r.start) && title.is_char_boundary(r.end))
        );
        assert_eq!(got, want, "{title:?} vs {query:?}");
    }
}

#[test]
fn search_state_revisions_visibility_and_jump() {
    let mut index = fixture::index();
    let mut st = SettingsSearchState::new();
    let type_in = |st: &mut SettingsSearchState, idx: &SearchIndex, q: &str| {
        st.set_text(q);
        st.plan(idx).map(|r| st.store(r))
    };
    assert_eq!(
        type_in(&mut st, &index, "license"),
        Some(Change::Query(Some("about".into())))
    );
    assert_eq!(
        (st.count(), type_in(&mut st, &index, "license")),
        (Some(1), None)
    );
    assert_eq!(
        type_in(&mut st, &index, "License "),
        Some(Change::Query(Some("about".into())))
    );
    assert_eq!(type_in(&mut st, &index, "zzzz"), Some(Change::Query(None)));
    assert!(st.no_results());
    assert_eq!(
        type_in(&mut st, &index, ""),
        Some(Change::Query(Some("general".into())))
    );
    assert!(!st.searching() && !st.no_results());

    st.set_text("resize");
    let r = st.plan(&index).unwrap();
    st.store(r);
    let before = st.count().unwrap();
    index.rows.retain(|r| r.key != "keymap.custom_action_1");
    index.revision += 1;
    let r = st.plan(&index).unwrap();
    assert_eq!((st.store(r), st.count()), (Change::Rows, Some(before - 2)));

    struct Host {
        search: SettingsSearchState,
        index: SearchIndex,
        went: Vec<(String, Option<String>)>,
    }
    let s = SettingsSearch::new(
        "s",
        |h: &Host| &h.search,
        |h: &mut Host| &mut h.search,
        |h: &Host| &h.index,
    )
    .on_navigate(|h: &mut Host, to, _| h.went.push((to.page, to.row)));
    let mut h = Host {
        went: Vec::new(),
        search: SettingsSearchState::new(),
        index: SearchIndex {
            revision: 1,
            pages: vec![IndexPage::new("one", "One"), IndexPage::new("two", "Two")],
            rows: vec![
                IndexRow::new("units", "one", "Units").section("language-units"),
                IndexRow::new("language", "one", "Language").section("language-units"),
                IndexRow::new("glow", "two", "Element glow").section("effects"),
            ],
        },
    };
    assert!(s.shows_section(&h, "effects") && s.shows_page(&h, "two"));
    let mut tx = rune::Tx::default();
    h.search.set_text("units");
    s.refresh(&mut h, &mut tx);
    assert!(
        s.shows_section(&h, "language-units")
            && !s.shows_section(&h, "effects")
            && s.shows_section(&h, "about-links")
    );
    assert!(
        s.shows_page(&h, "one")
            && !s.shows_page(&h, "two")
            && s.shows_row(&h, "units")
            && !s.shows_row(&h, "language")
            && s.shows_row(&h, "not-indexed")
    );

    h.went.clear();
    h.index
        .rows
        .insert(0, IndexRow::new("extra", "two", "Extra"));
    h.index.revision += 1;
    assert!(s.jump(&mut h, &mut tx));
    assert_eq!(
        (h.search.highlighted(), h.went.as_slice()),
        (
            Some("units"),
            [("one".into(), Some("units".into()))].as_slice()
        )
    );
}
