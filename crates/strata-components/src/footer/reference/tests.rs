// SPDX-License-Identifier: MIT

use std::cell::Cell;
use std::rc::Rc;

use rune::{Chord, Cx, El, Env, Key, KeyEvent, Mods, Runtime, col};
use strata_kit::look::Look;

use super::data::{Keys, Section, Shortcut, ShortcutData};
use super::keys::edits;
use super::search::{Index, Line, fold, fold_query, lines};
use super::state::{ReferenceKeys, ReferenceState};
use super::{ShortcutReference, chord_label, keymap_rows, note};
use crate::collection::keyboard::{Command, KeyMap, Letters, Target};
use crate::contract::Direction;

fn data() -> ShortcutData {
    ShortcutData {
        sections: vec![
            Section {
                title: "Files and selection".to_owned(),
                rows: vec![
                    Shortcut::new("Copy", Keys::one("Ctrl+C")),
                    Shortcut::new("Rename the next item", Keys::any(["Tab", "Shift+Tab"]))
                        .context("", " in a rename"),
                    Shortcut::new("Kopieren", Keys::one("Strg+C")).search(["copy", "ctrl+c"]),
                ],
            },
            Section {
                title: "Search and tools".to_owned(),
                rows: vec![
                    Shortcut::new("Text size", Keys::any(["Ctrl++", "\u{2212}", "0"]))
                        .search(["ctrl+0"]),
                    Shortcut::new("Go to tab", Keys::one("Ctrl+Shift+1\u{2013}9")),
                ],
            },
        ],
        revision: 1,
    }
}

fn shown(d: &ShortcutData, query: &str, category: Option<usize>) -> Vec<String> {
    let index = Index::build(d);
    let l = lines(&d.sections, &index, &fold_query(query), category, 1);
    l.lines
        .iter()
        .filter_map(|line| match line {
            Line::Rows { section, first, .. } => {
                Some(d.sections[*section].rows[*first].action.clone())
            }
            Line::Heading { .. } => None,
        })
        .collect()
}

#[test]
fn a_row_stays_when_its_action_keys_context_or_terms_contain_the_query_in_any_case() {
    let d = data();
    assert_eq!(shown(&d, "COPY", None), ["Copy", "Kopieren"]);
    assert_eq!(shown(&d, "in a rename", None), ["Rename the next item"]);
    assert_eq!(shown(&d, "shift+tab", None), ["Rename the next item"]);
    assert_eq!(shown(&d, "strg+c", None), ["Kopieren"]);
    assert_eq!(shown(&d, "ctrl+c", None), ["Copy", "Kopieren"]);
    assert!(shown(&d, "zzz", None).is_empty());
    assert_eq!(
        shown(&d, "  ", None).len(),
        5,
        "a blank query keeps every row"
    );
}

#[test]
fn minus_and_en_dash_read_as_a_typed_hyphen() {
    let d = data();
    assert_eq!(shown(&d, "ctrl+0", None), ["Text size"]);
    assert_eq!(shown(&d, "/ -", None), ["Text size"]);
    assert_eq!(shown(&d, "1-9", None), ["Go to tab"]);
}

#[test]
fn a_category_shows_only_its_section() {
    let d = data();
    assert_eq!(shown(&d, "", Some(1)), ["Text size", "Go to tab"]);
    assert!(shown(&d, "copy", Some(1)).is_empty());
}

#[test]
fn lines_pair_rows_by_columns_and_number_every_row_shown() {
    let d = data();
    let index = Index::build(&d);
    let l = lines(&d.sections, &index, "", None, 2);
    assert_eq!(
        l.lines,
        [
            Line::Heading {
                section: 0,
                shown: 3
            },
            Line::Rows {
                section: 0,
                first: 0,
                second: Some(1)
            },
            Line::Rows {
                section: 0,
                first: 2,
                second: None
            },
            Line::Heading {
                section: 1,
                shown: 2
            },
            Line::Rows {
                section: 1,
                first: 0,
                second: Some(1)
            },
        ]
    );
    assert_eq!(l.matches, 5);
    assert_eq!(l.ordinal[1][1], Some(4));
    let l = lines(&d.sections, &index, "size", None, 2);
    assert_eq!(
        l.ordinal[1],
        [Some(0), None],
        "numbered among the rows shown"
    );
    assert_eq!(l.matches, 1);
}

#[test]
fn a_match_maps_back_onto_the_shown_text() {
    let text = "Größe ändern";
    let f = fold(text);
    let ranges = f.ranges(text, &fold_query("ÄND"));
    assert_eq!(&text[ranges[0].clone()], "änd");
    let keys = "Ctrl+\u{2212}";
    let f = fold(keys);
    let r = f.ranges(keys, "+-");
    assert_eq!(&keys[r[0].clone()], "+\u{2212}");
    assert!(f.ranges(keys, "").is_empty());
}

#[test]
fn the_state_keeps_its_query_and_category_across_closing() {
    let mut s = ReferenceState::new();
    s.toggle();
    assert!(s.is_open());
    s.set_query("copy");
    s.search.anchor = 0;
    s.search.focus = 0;
    s.set_category(Some("Search and tools".to_owned()));
    s.toggle();
    assert!(!s.is_open());
    s.open();
    assert_eq!(s.query(), "copy");
    assert_eq!(
        (s.search.anchor, s.search.focus),
        (0, 4),
        "reopening selects the kept query"
    );
    assert_eq!(s.category().as_deref(), Some("Search and tools"));
    assert_eq!(s.section(&data()), Some(1));
    s.set_category(Some("Gone".to_owned()));
    assert_eq!(
        s.section(&data()),
        None,
        "a category the data lost shows All"
    );
}

#[test]
fn the_lines_are_cached_until_the_query_category_or_revision_changes() {
    let mut s = ReferenceState::new();
    let mut d = data();
    let a = s.lines(&d, 1);
    assert!(Rc::ptr_eq(&a, &s.lines(&d, 1)));
    s.set_query("copy");
    let b = s.lines(&d, 1);
    assert!(!Rc::ptr_eq(&a, &b));
    d.sections[0].rows.remove(0);
    d.revision += 1;
    let c = s.lines(&d, 1);
    assert_eq!(c.matches, 1, "a new revision is indexed again");
}

fn key(key: Key, mods: Mods) -> KeyEvent {
    KeyEvent { key, mods }
}

fn shift() -> Mods {
    Mods {
        shift: true,
        ..Mods::default()
    }
}

fn ctrl() -> Mods {
    Mods {
        cmd: true,
        ctrl: true,
        ..Mods::default()
    }
}

#[test]
fn toggle_chords_match_exactly_and_tilde_only_where_typed() {
    let keys = ReferenceKeys::tenxer();
    assert!(keys.toggles_typed(&key(Key::Function(1), Mods::default())));
    assert!(!keys.toggles_typed(&key(Key::Function(1), shift())));
    assert!(!keys.toggles_typed(&key(Key::Function(1), ctrl())));
    assert!(keys.toggles_typed(&key(Key::Text("~".into()), shift())));
    assert!(!keys.toggles_typed(&key(Key::Text("\u{401}".into()), shift())));
    assert!(!ReferenceKeys::default().toggles_typed(&key(Key::Text("~".into()), shift())));
}

#[test]
fn the_search_field_keeps_its_editing_keys_and_takes_the_rest() {
    for (k, m) in [
        (Key::Text("a".into()), Mods::default()),
        (Key::Text("A".into()), shift()),
        (Key::Text(" ".into()), Mods::default()),
        (Key::Text(" ".into()), ctrl()),
        (
            Key::Text(" ".into()),
            Mods {
                shift: true,
                ..ctrl()
            },
        ),
        (Key::Command('a'), ctrl()),
        (Key::Command('c'), ctrl()),
        (Key::Command('v'), ctrl()),
        (Key::Command('x'), ctrl()),
        (Key::Command('y'), ctrl()),
        (
            Key::Command('z'),
            Mods {
                shift: true,
                ..ctrl()
            },
        ),
        (Key::Insert, shift()),
        (Key::Left, ctrl()),
        (Key::Backspace, ctrl()),
        (Key::Delete, Mods::default()),
        (Key::Tab, shift()),
    ] {
        assert!(edits(&key(k.clone(), m)), "{k:?} {m:?} edits");
    }
    for (k, m) in [
        (Key::Command(','), ctrl()),
        (Key::Command('1'), ctrl()),
        (Key::Command('k'), ctrl()),
        (
            Key::Text(" ".into()),
            Mods {
                alt: true,
                ..ctrl()
            },
        ),
        (
            Key::Text(" ".into()),
            Mods {
                logo: true,
                ..Mods::default()
            },
        ),
        (
            Key::Left,
            Mods {
                alt: true,
                ..Mods::default()
            },
        ),
        (Key::Function(2), Mods::default()),
        (Key::Function(5), Mods::default()),
        (Key::Enter, Mods::default()),
        (Key::ContextMenu, Mods::default()),
    ] {
        assert!(!edits(&key(k.clone(), m)), "{k:?} {m:?} is taken");
    }
}

#[test]
fn the_note_names_the_bound_keys() {
    let mut keys = ReferenceKeys::default();
    assert_eq!(
        note(&keys, chord_label).join(" \u{b7} "),
        "Ctrl+B categories \u{b7} Ctrl+F search \u{b7} Ctrl+L list \u{b7} j / k / \u{2191} / \u{2193} move \u{b7} Tab cycle \u{b7} Escape close"
    );
    keys.categories = vec![Chord::parse("ctrl+g").unwrap()];
    keys.list.clear();
    let n = note(&keys, chord_label);
    assert_eq!(n[0], "Ctrl+G categories");
    assert!(!n.iter().any(|h| h.ends_with(" list")));
}

#[test]
fn chords_read_as_strata_labels_them() {
    let c = |s: &str| chord_label(&Chord::parse(s).unwrap());
    assert_eq!(c("j"), "j");
    assert_eq!(c("shift+j"), "J");
    assert_eq!(c("ctrl+shift+n"), "Ctrl+Shift+N");
    assert_eq!(c("ctrl+alt+shift+super+t"), "Ctrl+Alt+Shift+Super+T");
    assert_eq!(c("shift+backquote"), "~");
    assert_eq!(c("ctrl+minus"), "Ctrl+\u{2212}");
    assert_eq!(c("up"), "\u{2191}");
    assert_eq!(c("shift+left"), "Shift+\u{2190}");
    assert_eq!(c("escape"), "Escape");
    assert_eq!(c("space"), "Space");
    assert_eq!(c("f1"), "F1");
}

fn describe(c: Command) -> Option<String> {
    match c {
        Command::Swallow => None,
        c => Some(format!("{c:?}")),
    }
}

fn row<'a>(rows: &'a [Shortcut], action: &str) -> Option<&'a Shortcut> {
    rows.iter().find(|r| r.action == action)
}

#[test]
fn every_chord_of_a_command_is_listed_and_a_command_without_one_has_no_row() {
    let map = KeyMap::default_map();
    let rows = keymap_rows(&map, Letters::Pass, describe, Some("Same as"), chord_label);
    let first = format!("{:?}", Command::Select(Target::First));
    assert_eq!(
        row(&rows, &first).unwrap().keys.text(),
        "Home / Ctrl+\u{2191}"
    );
    assert_eq!(
        row(&rows, &format!("{:?}", Command::Clear))
            .unwrap()
            .keys
            .text(),
        "Escape",
        "a tolerated chord (Shift+Escape) isn't listed"
    );
    assert!(
        row(&rows, "Same as").is_none(),
        "aliases fire only with Arrows"
    );

    let mut map = map;
    map.unbind(Command::SelectAll);
    let rows = keymap_rows(&map, Letters::Pass, describe, None, chord_label);
    assert!(row(&rows, &format!("{:?}", Command::SelectAll)).is_none());

    let rows = keymap_rows(
        &KeyMap::tenxer(),
        Letters::Pass,
        describe,
        None,
        chord_label,
    );
    assert!(rows.iter().all(|r| !r.action.contains("Swallow")));
    let down = format!("{:?}", Command::Cursor(Target::Step(Direction::Down)));
    assert_eq!(row(&rows, &down).unwrap().keys.text(), "\u{2193} / j");
}

#[test]
fn aliases_make_one_row_in_arrow_order_after_the_first_command_they_stand_for() {
    let map = KeyMap::default_map();
    let rows = keymap_rows(
        &map,
        Letters::Arrows,
        describe,
        Some("Same as"),
        chord_label,
    );
    let at = rows.iter().position(|r| r.action == "Same as").unwrap();
    assert_eq!(rows[at].keys.text(), "h / j / k / l");
    assert_eq!(
        rows[at - 1].action,
        format!("{:?}", Command::Select(Target::Step(Direction::Up)))
    );
    let up = rows
        .iter()
        .find(|r| r.action == rows[at - 1].action)
        .unwrap();
    assert_eq!(
        up.keys.text(),
        "\u{2191}",
        "the alias isn't in its command's row"
    );
    let rows = keymap_rows(&map, Letters::Arrows, describe, None, chord_label);
    assert!(rows.iter().all(|r| r.keys.text() != "h / j / k / l"));
}

#[test]
fn keys_read_as_text_with_steps_and_alternatives() {
    let k = Keys(vec![
        vec!["g".into(), "h".into()],
        vec![],
        vec!["F2".into()],
    ]);
    assert_eq!(k.text(), "g h / F2");
    assert!(Keys::default().is_empty());
    let r = Shortcut::new("x", Keys::one("/")).context("`", "` in the preview");
    assert_eq!(r.key_text(), "`/` in the preview");
}

#[test]
fn shift_is_an_editing_chord_only_with_z_and_alt_space_is_taken() {
    let cs = Mods {
        shift: true,
        ..ctrl()
    };
    assert!(edits(&key(Key::Command('z'), cs)), "Ctrl+Shift+Z redoes");
    for c in ['a', 'c', 'x', 'y', 'v'] {
        assert!(!edits(&key(Key::Command(c), cs)), "Ctrl+Shift+{c} is taken");
    }
    let alt = Mods {
        alt: true,
        ..Mods::default()
    };
    assert!(
        !edits(&key(Key::Text(" ".into()), alt)),
        "Alt+Space is taken"
    );
}

#[test]
fn a_tilde_typed_without_shift_toggles_in_tenxer() {
    // AltGr types `~` on German and French layouts: no Shift.
    let keys = ReferenceKeys::tenxer();
    assert!(keys.toggles_typed(&key(Key::Text("~".into()), Mods::default())));
    assert!(keys.toggles_typed(&key(Key::Text("~".into()), shift())));
    assert!(!keys.toggles_typed(&key(Key::Text("\u{401}".into()), shift())));
    assert!(!ReferenceKeys::default().toggles_typed(&key(Key::Text("~".into()), Mods::default())));
}

#[test]
fn a_category_the_data_lost_is_forgotten() {
    let mut s = ReferenceState::new();
    let mut d = data();
    s.set_category(Some("Search and tools".to_owned()));
    let gone = d.sections.pop().unwrap();
    d.revision += 1;
    let _ = s.lines(&d, 1);
    assert_eq!(s.category(), None);
    d.sections.push(gone);
    d.revision += 1;
    let _ = s.lines(&d, 1);
    assert_eq!(
        s.section(&d),
        None,
        "the section's return doesn't choose it again"
    );
}

#[test]
fn the_panel_takes_keys_with_focus_elsewhere_in_it() {
    let route = super::keys::Route::<ReferenceState> {
        get_mut: |s| s,
        keys: ReferenceKeys::default(),
        categories: "r-category-".to_owned(),
        search: "r-search".to_owned(),
        chosen_category: "r-category-0".to_owned(),
        results: "r-results".to_owned(),
    };
    let mut s = ReferenceState::new();
    s.open();
    let mut tx = rune::Tx::default();
    for ev in [
        key(Key::Delete, Mods::default()),
        key(Key::Text("x".into()), Mods::default()),
        key(Key::Command('v'), ctrl()),
    ] {
        assert!(route.panel_key(&mut s, &ev, &mut tx), "{ev:?} is taken");
    }
    assert!(
        !route.panel_key(&mut s, &key(Key::Tab, shift()), &mut tx),
        "Tab is Rune's"
    );
    assert!(s.is_open());
    assert!(route.panel_key(&mut s, &key(Key::Escape, ctrl()), &mut tx));
    assert!(!s.is_open(), "Escape with a modifier closes");
}

#[test]
fn super_with_a_letter_is_taken() {
    let logo = Mods {
        logo: true,
        ..Mods::default()
    };
    assert!(
        !edits(&key(Key::Text("e".into()), logo)),
        "Super+E is the desktop's or the app's"
    );
    assert!(!edits(&key(Key::Left, logo)));
}

struct ScrollHost {
    reference: ReferenceState,
    data: ShortcutData,
    keys: ReferenceKeys,
    look: Look,
    viewport: (f32, f32),
    views: Cell<usize>,
    passed_keys: Vec<KeyEvent>,
}

fn long_data() -> ShortcutData {
    let rows = |prefix: &str, count: usize| {
        (0..count)
            .map(|i| {
                Shortcut::new(
                    format!("{prefix} action {i}"),
                    Keys::one(format!("Ctrl+{i}")),
                )
            })
            .collect()
    };
    ShortcutData {
        sections: vec![
            Section {
                title: "Navigation".to_owned(),
                rows: rows("Navigate", 40),
            },
            Section {
                title: "Editing".to_owned(),
                rows: rows("Edit", 40),
            },
        ],
        revision: 1,
    }
}

fn scroll_host_view(s: &ScrollHost, _cx: &mut Cx<ScrollHost>) -> El {
    s.views.set(s.views.get() + 1);
    let mut layer = Vec::new();
    ShortcutReference::new(
        "ref",
        |s: &ScrollHost| &s.reference,
        |s: &mut ScrollHost| &mut s.reference,
        |s: &ScrollHost| &s.data,
    )
    .keys(s.keys.clone())
    .reduced_motion(true)
    .build(s, &s.look, &mut layer);
    rune_kit::root(col().size(s.viewport.0, s.viewport.1), layer)
}

fn mounted_reference() -> Runtime<ScrollHost> {
    mounted_reference_with_keys(ReferenceKeys::default())
}

fn mounted_reference_with_keys(keys: ReferenceKeys) -> Runtime<ScrollHost> {
    let mut reference = ReferenceState::new();
    reference.open();
    let state = ScrollHost {
        reference,
        data: long_data(),
        keys,
        look: Look::fallback(false),
        viewport: (1200.0, 800.0),
        views: Cell::new(0),
        passed_keys: Vec::new(),
    };
    let mut rt = Runtime::new(
        state,
        scroll_host_view,
        (1200.0, 800.0),
        Env::new(true, 1.0),
    );
    rt.frame(0.0);
    rt.frame(1.0 / 60.0);
    rt
}

#[test]
fn held_arrow_keys_from_search_accumulate_smoothly_without_view_rebuilds() {
    let mut rt = mounted_reference();
    rt.check_live_only(false);
    assert_eq!(rt.state.reference.scroll_offset(), 0.0);

    let views_before = rt.state.views.get();
    // Queue five held Down repeats before the next frame draws; every repeat must accumulate.
    for _ in 0..5 {
        rt.key(key(Key::Down, Mods::default()));
    }
    rt.frame(1.0 / 60.0);
    let after_down = rt.state.reference.scroll_offset();
    assert!(
        after_down >= 199.0,
        "held Down repeats from search should accumulate (~200pt), got {after_down}"
    );
    assert_eq!(
        rt.state.views.get(),
        views_before,
        "held Down repeats must not trigger full view rebuilds"
    );

    // Held Up repeats scroll cleanly back toward the top without rebuilding the view.
    for _ in 0..3 {
        rt.key(key(Key::Up, Mods::default()));
    }
    rt.frame(1.0 / 60.0);
    let after_up = rt.state.reference.scroll_offset();
    assert!(
        after_up < after_down - 100.0 && after_up > 0.0,
        "held Up repeats should step back smoothly: before={after_down}, after={after_up}"
    );
    assert_eq!(
        rt.state.views.get(),
        views_before,
        "held Up repeats must not trigger full view rebuilds"
    );
}

#[test]
fn results_scroll_keys_page_jump_and_clamp_at_bottom_without_view_rebuilds() {
    let mut rt = mounted_reference();
    rt.check_live_only(false);
    rt.key(key(Key::Command('l'), ctrl()));
    rt.frame(1.0 / 60.0);
    let views_in_results = rt.state.views.get();

    for _ in 0..4 {
        rt.key(key(Key::Text("j".into()), Mods::default()));
    }
    rt.frame(1.0 / 60.0);
    let after_j = rt.state.reference.scroll_offset();
    assert!(after_j >= 159.0, "held j in results accumulates: {after_j}");

    for _ in 0..2 {
        rt.key(key(Key::Text("k".into()), Mods::default()));
    }
    rt.frame(1.0 / 60.0);
    let after_k = rt.state.reference.scroll_offset();
    assert!(after_k < after_j - 70.0, "held k steps up: {after_k}");

    rt.key(key(Key::PageDown, Mods::default()));
    rt.frame(1.0 / 60.0);
    let after_pgdn = rt.state.reference.scroll_offset();
    assert!(after_pgdn > after_k + 200.0, "PageDown advances by a page");

    rt.key(key(Key::PageUp, Mods::default()));
    rt.frame(1.0 / 60.0);
    assert!(
        rt.state.reference.scroll_offset() < after_pgdn - 200.0,
        "PageUp steps back by a page"
    );

    rt.key(key(Key::End, Mods::default()));
    rt.frame(1.0 / 60.0);
    let at_end = rt.state.reference.scroll_offset();
    assert!(at_end > after_pgdn, "End jumps to the bottom: {at_end}");

    // Holding Down past the bottom clamps at max so the very first Up scrolls up immediately.
    for _ in 0..10 {
        rt.key(key(Key::Down, Mods::default()));
    }
    rt.frame(1.0 / 60.0);
    assert!((rt.state.reference.scroll_offset() - at_end).abs() < 1.0);
    rt.key(key(Key::Up, Mods::default()));
    rt.frame(1.0 / 60.0);
    assert!(rt.state.reference.scroll_offset() < at_end - 20.0);

    rt.key(key(Key::Home, Mods::default()));
    rt.frame(1.0 / 60.0);
    assert_eq!(rt.state.reference.scroll_offset(), 0.0, "Home jumps to top");
    assert_eq!(
        rt.state.views.get(),
        views_in_results,
        "all results scroll keys run live-only without view rebuilds"
    );
}

#[test]
fn scroll_keys_pass_rune_live_only_check_and_category_change_resets_scroll() {
    let mut rt = mounted_reference();
    rt.check_live_only(true);
    rt.frame(0.5);
    for _ in 0..4 {
        rt.key(key(Key::Down, Mods::default()));
        rt.frame(1.0 / 60.0);
    }
    assert!(rt.state.reference.scroll_offset() > 100.0);
    assert!(
        rt.live_only_warnings().is_empty(),
        "scroll keys must not dirty view state: {:?}",
        rt.live_only_warnings()
    );

    rt.update(|s, tx| {
        s.reference.set_category(Some("Editing".to_owned()));
        tx.scroll_to_instant("ref-results", 0.0, 0.0);
    });
    rt.frame(1.0 / 60.0);
    assert_eq!(
        rt.state.reference.scroll_offset(),
        0.0,
        "switching category resets scroll offset to top"
    );
}

#[test]
fn ctrl_v_and_shift_insert_paste_clipboard_into_reference_search() {
    let mut rt = mounted_reference();
    rt.on_key = Some(|s, ev, _| {
        s.passed_keys.push(ev.clone());
        false
    });
    let board = rune::clipboard::memory();
    board.set_text("pasted_text");
    rt.use_clipboard(&board);

    rt.key(key(Key::Command('v'), ctrl()));
    rt.frame(1.0 / 60.0);
    rt.frame(1.0 / 60.0);
    assert_eq!(
        rt.state.reference.query(),
        "pasted_text",
        "Ctrl+V must paste clipboard text into the reference search field"
    );

    board.set_text(" more");
    rt.key(key(Key::Insert, shift()));
    rt.frame(1.0 / 60.0);
    rt.frame(1.0 / 60.0);
    assert_eq!(
        rt.state.reference.query(),
        "pasted_text more",
        "Shift+Insert must paste clipboard text into the reference search field"
    );
    assert!(
        rt.state.passed_keys.is_empty(),
        "paste chords consumed by the search field must not leak to the host: {:?}",
        rt.state.passed_keys
    );
}

#[test]
fn ctrl_space_passes_through_reference_search_without_inserting_space() {
    let mut rt = mounted_reference();
    rt.state.reference.set_query("copy");
    rt.frame(1.0 / 60.0);
    rt.on_key = Some(|s, ev, _| {
        s.passed_keys.push(ev.clone());
        false
    });

    rt.key(key(Key::Text(" ".into()), ctrl()));
    rt.frame(1.0 / 60.0);
    assert!(
        rt.state
            .passed_keys
            .iter()
            .any(|ev| matches!(&ev.key, Key::Text(t) if t == " ") && ev.mods.ctrl && !ev.mods.alt),
        "Ctrl+Space must not be swallowed by the search field key handler"
    );
    assert_eq!(
        rt.state.reference.query(),
        "copy",
        "Ctrl+Space must not insert a literal space into the search query"
    );
    assert!(rt.state.reference.is_open());
}

#[test]
fn composing_in_search_yields_escape_tilde_and_scroll_until_composition_ends() {
    let mut rt = mounted_reference_with_keys(ReferenceKeys::tenxer());
    rt.check_live_only(false);

    rt.ime(rune::Ime::Preedit("か".into(), None, Vec::new()));
    rt.frame(1.0 / 60.0);
    assert!(
        rt.state.reference.search.is_composing(),
        "IME preedit activates composition in the search field"
    );

    // All 80 rows are visible here, so Down would scroll if composition did not yield.
    rt.key(key(Key::Down, Mods::default()));
    rt.frame(1.0 / 60.0);
    assert_eq!(
        rt.state.reference.scroll_offset(),
        0.0,
        "Down during IME composition must not scroll the results list"
    );
    assert!(
        rt.state.reference.search.is_composing(),
        "Down leaves composition active"
    );

    rt.key(key(Key::Escape, Mods::default()));
    rt.frame(1.0 / 60.0);
    assert!(
        rt.state.reference.is_open(),
        "Escape during IME composition must not close the reference"
    );
    assert!(
        rt.state.reference.search.is_composing(),
        "Escape leaves composition active until the IME cancels it"
    );

    rt.key(key(Key::Text("~".into()), shift()));
    rt.frame(1.0 / 60.0);
    assert!(
        rt.state.reference.is_open(),
        "~ during IME composition must not close the reference"
    );

    rt.ime(rune::Ime::Commit("action".into()));
    rt.frame(1.0 / 60.0);
    assert!(
        !rt.state.reference.search.is_composing(),
        "committing IME text ends composition"
    );
    rt.state.reference.set_query("action");
    rt.frame(1.0 / 60.0);

    rt.key(key(Key::Down, Mods::default()));
    rt.frame(1.0 / 60.0);
    assert!(
        rt.state.reference.scroll_offset() > 0.0,
        "Down resumes scrolling the results list once composition ends"
    );

    rt.key(key(Key::Text("~".into()), shift()));
    rt.frame(1.0 / 60.0);
    assert!(
        !rt.state.reference.is_open(),
        "~ closes the reference again once composition ends"
    );

    rt.update(|s, _| s.reference.open());
    rt.frame(1.0 / 60.0);
    rt.frame(1.0 / 60.0);
    rt.key(key(Key::Escape, Mods::default()));
    rt.frame(1.0 / 60.0);
    assert!(
        !rt.state.reference.is_open(),
        "Escape closes the reference again once composition ends"
    );
}

fn realistic_sections() -> ShortcutData {
    let section = |title: &str, rows: &[(&str, &str)]| Section {
        title: title.to_owned(),
        rows: rows
            .iter()
            .map(|(action, keys)| Shortcut::new(*action, Keys::one(*keys)))
            .collect(),
    };
    ShortcutData {
        sections: vec![
            section(
                "List navigation",
                &[
                    ("Move between items", "\u{2191} / \u{2193}"),
                    ("Open selected item", "Enter"),
                    ("Go to parent folder", "Alt+\u{2191}"),
                    ("Go back in history", "Alt+\u{2190}"),
                ],
            ),
            section(
                "Places",
                &[("Go to Home", "Alt+Home"), ("Toggle sidebar", "Ctrl+B")],
            ),
            section(
                "Files and selection",
                &[("Copy", "Ctrl+C"), ("Paste", "Ctrl+V"), ("Rename", "F2")],
            ),
            section("Preview", &[("Toggle preview", "Space")]),
            section(
                "Search and tools",
                &[("Find in folder", "Ctrl+F"), ("Global search", "Ctrl+K")],
            ),
            section("Preview media", &[("Play or pause", "Space")]),
            section("Custom actions", &[("Open terminal here", "Ctrl+Shift+T")]),
        ],
        revision: 1,
    }
}

fn look_at_text_size(text_size: u16) -> Look {
    Look::fallback(false).with_params(&strata_kit::shape::LookParams {
        text_size,
        ..strata_kit::shape::LookParams::default()
    })
}

fn mounted_reference_at(text_size: u16, size: (f32, f32)) -> Runtime<ScrollHost> {
    let mut reference = ReferenceState::new();
    reference.open();
    let state = ScrollHost {
        reference,
        data: realistic_sections(),
        keys: ReferenceKeys::default(),
        look: look_at_text_size(text_size),
        viewport: size,
        views: Cell::new(0),
        passed_keys: Vec::new(),
    };
    let mut rt = Runtime::new(state, scroll_host_view, size, Env::new(true, 1.0));
    rt.frame(0.0);
    rt.frame(1.0 / 60.0);
    rt.frame(1.0 / 60.0);
    rt
}

fn element_rect(rt: &Runtime<ScrollHost>, key: &str) -> [f32; 4] {
    rt.elements()
        .into_iter()
        .find(|e| !e.exiting && e.key.as_deref() == Some(key))
        .unwrap_or_else(|| panic!("missing element with key {key:?}"))
        .rect
}

fn focused_key(rt: &Runtime<ScrollHost>) -> Option<String> {
    rt.elements()
        .into_iter()
        .find(|e| !e.exiting && e.focused)
        .and_then(|e| e.key)
}

#[test]
fn large_text_size_keeps_category_pills_unclipped_and_first_shortcut_row_fully_visible() {
    for text_size in [13, 32, 48] {
        let rt = mounted_reference_at(text_size, (1200.0, 760.0));
        let strip = element_rect(&rt, "ref-categories-scroll");
        let results = element_rect(&rt, "ref-results");
        let note_rect = element_rect(&rt, "ref-note");
        let first_row = element_rect(&rt, "ref-row-0-0");
        let min_pill_h = rt.state.look.frame.control;
        let note_line = strata_kit::typography::line_of(rt.state.look.kit.ty.text_xsmall);
        let note_pad = 2.0 * (rt.state.look.space.lg + rt.state.look.space.xxs) + 2.0;

        // Compact category pills stay on one unclipped horizontal row inside their scroll strip,
        // and each pill's label stays vertically inside its pill bounds.
        let elements = rt.elements();
        let mut first_pill_y: Option<f32> = None;
        for i in 0..=7 {
            let key = format!("ref-category-{i}");
            let (pill_idx, pill) = elements
                .iter()
                .enumerate()
                .find(|(_, e)| !e.exiting && e.key.as_deref() == Some(key.as_str()))
                .map(|(idx, e)| (idx, e.rect))
                .unwrap_or_else(|| panic!("missing {key}"));
            assert!(
                pill[3] >= min_pill_h - 0.5,
                "text_size={text_size} pill {i}: height {} below min control height {min_pill_h}",
                pill[3]
            );
            assert!(
                pill[1] >= strip[1] - 0.5 && pill[1] + pill[3] <= strip[1] + strip[3] + 0.5,
                "text_size={text_size} pill {i}: {pill:?} clips vertically against strip {strip:?}"
            );
            let label = elements
                .iter()
                .find(|e| !e.exiting && e.parent == Some(pill_idx))
                .expect("pill label child")
                .rect;
            assert!(
                label[1] >= pill[1] - 0.5 && label[1] + label[3] <= pill[1] + pill[3] + 0.5,
                "text_size={text_size} pill {i}: label {label:?} clips vertically inside pill {pill:?}"
            );
            if let Some(y) = first_pill_y {
                assert!(
                    (pill[1] - y).abs() <= 0.5,
                    "text_size={text_size} pill {i}: wrapped to another row ({pill:?} vs y={y})"
                );
            } else {
                first_pill_y = Some(pill[1]);
            }
        }

        // Bottom note stays single-line instead of wrapping into multiple tall rows.
        assert!(
            note_rect[3] <= note_line + note_pad + 2.0,
            "text_size={text_size}: note {note_rect:?} wrapped past one line (line={note_line}, pad={note_pad})"
        );

        // Results viewport comfortably contains the entire first shortcut row (action + keycap).
        assert!(
            first_row[1] >= results[1] - 0.5
                && first_row[1] + first_row[3] <= results[1] + results[3] + 0.5,
            "text_size={text_size}: first row {first_row:?} clips inside results viewport {results:?}"
        );

        // Verify the keycap cell inside the first row also sits inside the visible results viewport.
        let row_idx = elements
            .iter()
            .position(|e| !e.exiting && e.key.as_deref() == Some("ref-row-0-0"))
            .expect("first row");
        let row_children: Vec<[f32; 4]> = elements
            .iter()
            .filter(|e| !e.exiting && e.parent == Some(row_idx))
            .map(|e| e.rect)
            .collect();
        assert_eq!(
            row_children.len(),
            2,
            "text_size={text_size}: first shortcut row should have action and keycap cells"
        );
        let keycap = row_children[1];
        assert!(
            keycap[1] >= results[1] - 0.5 && keycap[1] + keycap[3] <= results[1] + results[3] + 0.5,
            "text_size={text_size}: keycap {keycap:?} must be fully visible inside results {results:?}"
        );

        if text_size == 13 {
            assert!(
                results[3] >= 500.0,
                "default text_size=13 must keep spacious results viewport, got {}",
                results[3]
            );
        }
    }
}

#[test]
fn keyboard_navigation_reveals_and_activates_offscreen_compact_category_at_large_text_size() {
    let mut rt = mounted_reference_at(48, (1200.0, 760.0));
    rt.check_live_only(true);
    let strip = element_rect(&rt, "ref-categories-scroll");

    // Tab from search into the compact category strip, then step right to the last category.
    rt.key(key(Key::Tab, Mods::default()));
    rt.frame(1.0 / 60.0);
    assert_eq!(focused_key(&rt).as_deref(), Some("ref-category-0"));

    for expected in 1..=7 {
        rt.key(key(Key::Right, Mods::default()));
        rt.frame(1.0 / 60.0);
        assert_eq!(
            focused_key(&rt).as_deref(),
            Some(format!("ref-category-{expected}").as_str()),
            "Right arrow moves focus to category {expected}"
        );
    }
    // Settle scroll animation so the revealed last pill lands inside the horizontal viewport.
    for _ in 0..30 {
        rt.frame(1.0 / 60.0);
    }
    assert!(
        rt.live_only_warnings().is_empty(),
        "focusing compact category pills must stay live-only: {:?}",
        rt.live_only_warnings()
    );

    let last_pill = element_rect(&rt, "ref-category-7");
    let visible_left = strip[0];
    let visible_right = strip[0] + strip[2];
    assert!(
        last_pill[0] >= visible_left - 1.0 && last_pill[0] + last_pill[2] <= visible_right + 1.0,
        "focused last pill {last_pill:?} must scroll into view inside strip {strip:?}"
    );

    rt.key(key(Key::Enter, Mods::default()));
    rt.frame(1.0 / 60.0);
    assert_eq!(
        rt.state.reference.category().as_deref(),
        Some("Custom actions"),
        "Enter activates the revealed category pill"
    );

    rt.key(key(Key::Tab, Mods::default()));
    rt.frame(1.0 / 60.0);
    assert_eq!(
        focused_key(&rt).as_deref(),
        Some("ref-results"),
        "Tab moves from compact category strip into the results table"
    );
}

#[test]
fn empty_note_omits_bottom_note_bar() {
    let mut reference = ReferenceState::new();
    reference.open();
    let state = ScrollHost {
        reference,
        data: data(),
        keys: ReferenceKeys::default(),
        look: Look::fallback(false),
        viewport: (1200.0, 800.0),
        views: Cell::new(0),
        passed_keys: Vec::new(),
    };
    fn view_without_note(s: &ScrollHost, _cx: &mut Cx<ScrollHost>) -> El {
        let mut layer = Vec::new();
        let labels = super::ReferenceLabels {
            note: Vec::new(),
            ..super::ReferenceLabels::default()
        };
        ShortcutReference::new(
            "ref",
            |s: &ScrollHost| &s.reference,
            |s: &mut ScrollHost| &mut s.reference,
            |s: &ScrollHost| &s.data,
        )
        .labels(labels)
        .keys(s.keys.clone())
        .reduced_motion(true)
        .build(s, &s.look, &mut layer);
        rune_kit::root(col().size(s.viewport.0, s.viewport.1), layer)
    }
    let mut rt = Runtime::new(
        state,
        view_without_note,
        (1200.0, 800.0),
        Env::new(true, 1.0),
    );
    rt.frame(0.0);
    rt.frame(1.0 / 60.0);
    assert!(
        !rt.elements()
            .iter()
            .any(|el| el.key.as_deref() == Some("ref-note")),
        "empty note labels should omit ref-note"
    );
}

#[test]
fn search_status_announces_matching_phrase_while_tabs_keep_count_descriptions_and_compact_badges() {
    let mut rt = mounted_reference_at(13, (1440.0, 800.0));
    let status_node = |rt: &Runtime<ScrollHost>| {
        let tree = rt.accessibility_tree();
        tree.nodes
            .into_iter()
            .find(|(_, node)| node.author_id() == Some("ref-status"))
            .map(|(_, node)| (node.role(), node.label().map(str::to_owned), node.live()))
            .expect("ref-status node in accessibility tree")
    };

    // Empty query keeps status quiet (no label) while category tabs carry descriptive counts.
    let (role, label, live) = status_node(&rt);
    assert_eq!(role, rune::accesskit::Role::Status);
    assert_eq!(label, None, "empty query must keep ref-status quiet");
    assert_eq!(live, Some(rune::accesskit::Live::Polite));

    let a11y = rt.accessibility_tree();
    let all_tab = a11y
        .nodes
        .iter()
        .find(|(_, n)| n.author_id() == Some("ref-category-0"))
        .map(|(_, n)| n)
        .expect("All category tab");
    assert_eq!(all_tab.description(), Some("14 shortcuts"));
    // Visible sidebar badge remains a compact integer.
    let all_tab_idx = rt
        .elements()
        .iter()
        .position(|e| !e.exiting && e.key.as_deref() == Some("ref-category-0"))
        .expect("All category element");
    assert!(
        rt.elements().iter().any(|e| !e.exiting
            && e.parent == Some(all_tab_idx)
            && e.text.as_deref() == Some("14")),
        "wide category tab keeps compact numeric badge"
    );

    // Query matching 1 shortcut announces singular matching phrase.
    rt.update(|s, _| s.reference.set_query("Rename"));
    rt.frame(1.0 / 60.0);
    assert_eq!(status_node(&rt).1.as_deref(), Some("1 matching shortcut"));

    // Query matching multiple shortcuts announces plural matching phrase.
    rt.update(|s, _| s.reference.set_query("Space"));
    rt.frame(1.0 / 60.0);
    assert_eq!(status_node(&rt).1.as_deref(), Some("2 matching shortcuts"));

    // Query matching nothing announces the no-match phrase.
    rt.update(|s, _| s.reference.set_query("no-such-shortcut-xyz"));
    rt.frame(1.0 / 60.0);
    assert_eq!(status_node(&rt).1.as_deref(), Some("No matching shortcuts"));
}
