// SPDX-License-Identifier: MIT

use std::cell::Cell;
use std::rc::Rc;

use rune::{Chord, Cx, El, Env, Key, KeyEvent, Mods, Runtime, col};
use strata_kit::look::Look;

use super::data::{Keys, Section, Shortcut, ShortcutData};
use super::keys::edits;
use super::search::{Index, Line, fold, fold_query, lines};
use super::state::{ReferenceKeys, ReferenceState};
use super::{ReferenceLabels, ShortcutReference, chord_label, keymap_rows, note};
use crate::collection::keyboard::{Command, KeyMap, Letters, Target};
use crate::contract::Direction;

fn data() -> ShortcutData {
    ShortcutData {
        sections: vec![
            Section {
                title: "Files and selection".into(),
                rows: vec![
                    Shortcut::new("Copy", Keys::one("Ctrl+C")),
                    Shortcut::new("Rename the next item", Keys::any(["Tab", "Shift+Tab"]))
                        .context("", " in a rename"),
                    Shortcut::new("Kopieren", Keys::one("Strg+C")).search(["copy", "ctrl+c"]),
                ],
            },
            Section {
                title: "Search and tools".into(),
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

fn shown(d: &ShortcutData, query: &str, cat: Option<usize>) -> Vec<String> {
    let idx = Index::build(d);
    lines(&d.sections, &idx, &fold_query(query), cat, 1)
        .lines
        .iter()
        .filter_map(|l| match l {
            Line::Rows { section, first, .. } => {
                Some(d.sections[*section].rows[*first].action.clone())
            }
            Line::Heading { .. } => None,
        })
        .collect()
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
fn search_folding_caching_chords_routing_and_keymap_rows() {
    let d = data();
    for (q, cat, want) in [
        ("COPY", None, vec!["Copy", "Kopieren"]),
        ("in a rename", None, vec!["Rename the next item"]),
        ("strg+c", None, vec!["Kopieren"]),
        ("ctrl+0", None, vec!["Text size"]),
        ("/ -", None, vec!["Text size"]),
        ("1-9", None, vec!["Go to tab"]),
        ("", Some(1), vec!["Text size", "Go to tab"]),
        ("copy", Some(1), vec![]),
    ] {
        assert_eq!(shown(&d, q, cat), want, "q={q:?}");
    }
    assert_eq!(shown(&d, "  ", None).len(), 5);

    let idx = Index::build(&d);
    let paired = lines(&d.sections, &idx, "", None, 2);
    assert_eq!(
        (paired.matches, paired.ordinal[1][1], paired.lines.len()),
        (5, Some(4), 5)
    );
    let filtered = lines(&d.sections, &idx, "size", None, 2);
    assert_eq!(filtered.matches, 1);
    assert_eq!(filtered.ordinal[1], [Some(0), None]);

    let text = "Größe ändern";
    let r = fold(text).ranges(text, &fold_query("ÄND"));
    assert_eq!(&text[r[0].clone()], "änd");
    let ktxt = "Ctrl+\u{2212}";
    assert_eq!(&ktxt[fold(ktxt).ranges(ktxt, "+-")[0].clone()], "+\u{2212}");

    // State preserves query/category across close, caches Rc, and forgets removed category.
    let mut s = ReferenceState::new();
    s.toggle();
    s.set_query("copy");
    s.search.anchor = 0;
    s.search.focus = 0;
    s.set_category(Some("Search and tools".into()));
    s.toggle();
    s.open();
    assert_eq!(
        (s.query(), s.search.anchor, s.search.focus, s.section(&d)),
        ("copy", 0, 4, Some(1))
    );
    let mut d2 = data();
    let a = s.lines(&d2, 1);
    assert!(Rc::ptr_eq(&a, &s.lines(&d2, 1)));
    s.set_query("");
    assert!(!Rc::ptr_eq(&a, &s.lines(&d2, 1)));
    let gone = d2.sections.pop().unwrap();
    d2.revision += 1;
    let _ = s.lines(&d2, 1);
    assert_eq!(s.category(), None);
    d2.sections.push(gone);
    d2.revision += 1;
    let _ = s.lines(&d2, 1);
    assert_eq!(s.section(&d2), None);

    // Toggle chords & search-field edits() predicate.
    let (tenxer, plain) = (ReferenceKeys::tenxer(), ReferenceKeys::default());
    for (keys, ev, want) in [
        (&tenxer, key(Key::Function(1), Mods::default()), true),
        (&tenxer, key(Key::Function(1), shift()), false),
        (&tenxer, key(Key::Text("~".into()), shift()), true),
        (&tenxer, key(Key::Text("~".into()), Mods::default()), true),
        (&tenxer, key(Key::Text("\u{401}".into()), shift()), false),
        (&plain, key(Key::Text("~".into()), shift()), false),
    ] {
        assert_eq!(keys.toggles_typed(&ev), want);
    }
    let cs = Mods {
        shift: true,
        ..ctrl()
    };
    let alt = Mods {
        alt: true,
        ..Mods::default()
    };
    let logo = Mods {
        logo: true,
        ..Mods::default()
    };
    for (k, m, want) in [
        (Key::Text("a".into()), Mods::default(), true),
        (Key::Text(" ".into()), ctrl(), true),
        (Key::Command('v'), ctrl(), true),
        (Key::Command('z'), cs, true),
        (Key::Insert, shift(), true),
        (Key::Backspace, ctrl(), true),
        (Key::Tab, shift(), true),
        (Key::Command('c'), cs, false),
        (Key::Command('k'), ctrl(), false),
        (Key::Text(" ".into()), alt, false),
        (Key::Text("e".into()), logo, false),
        (Key::Left, alt, false),
        (Key::Enter, Mods::default(), false),
    ] {
        assert_eq!(edits(&key(k, m)), want);
    }

    // Panel routing consumes stray keys, lets Tab pass, and closes on modified Escape.
    let route = super::keys::Route::<ReferenceState> {
        get_mut: |s| s,
        keys: ReferenceKeys::default(),
        categories: "r-category-".into(),
        search: "r-search".into(),
        chosen_category: "r-category-0".into(),
        results: "r-results".into(),
    };
    let mut s = ReferenceState::new();
    s.open();
    let mut tx = rune::Tx::default();
    assert!(route.panel_key(&mut s, &key(Key::Delete, Mods::default()), &mut tx));
    assert!(!route.panel_key(&mut s, &key(Key::Tab, shift()), &mut tx) && s.is_open());
    assert!(route.panel_key(&mut s, &key(Key::Escape, ctrl()), &mut tx) && !s.is_open());

    // Notes, chord_label, Keys::text, and keymap_rows.
    let keys = ReferenceKeys {
        categories: vec![Chord::parse("ctrl+g").unwrap()],
        list: Vec::new(),
        ..ReferenceKeys::default()
    };
    let n = note(&keys, chord_label);
    assert!(n[0] == "Ctrl+G categories" && !n.iter().any(|h| h.ends_with(" list")));
    for (raw, want) in [
        ("j", "j"),
        ("shift+j", "J"),
        ("ctrl+shift+n", "Ctrl+Shift+N"),
        ("shift+backquote", "~"),
        ("ctrl+minus", "Ctrl+\u{2212}"),
        ("shift+left", "Shift+\u{2190}"),
    ] {
        assert_eq!(chord_label(&Chord::parse(raw).unwrap()), want);
    }
    assert_eq!(
        Keys(vec![
            vec!["g".into(), "h".into()],
            vec![],
            vec!["F2".into()]
        ])
        .text(),
        "g h / F2"
    );
    assert_eq!(
        Shortcut::new("x", Keys::one("/"))
            .context("`", "` in preview")
            .key_text(),
        "`/` in preview"
    );

    let desc = |c: Command| (!matches!(c, Command::Swallow)).then(|| format!("{c:?}"));
    let mut map = KeyMap::default_map();
    let rows = keymap_rows(&map, Letters::Pass, desc, Some("Same as"), chord_label);
    let find =
        |rows: &[Shortcut], a: &str| rows.iter().find(|r| r.action == a).map(|r| r.keys.text());
    assert_eq!(
        find(&rows, &format!("{:?}", Command::Select(Target::First))).as_deref(),
        Some("Home / Ctrl+\u{2191}")
    );
    assert_eq!(find(&rows, "Same as"), None);
    map.unbind(Command::SelectAll);
    let unbound = keymap_rows(&map, Letters::Pass, desc, None, chord_label);
    assert_eq!(find(&unbound, &format!("{:?}", Command::SelectAll)), None);
    let tx_rows = keymap_rows(&KeyMap::tenxer(), Letters::Pass, desc, None, chord_label);
    assert!(tx_rows.iter().all(|r| !r.action.contains("Swallow")));
    let down = format!("{:?}", Command::Cursor(Target::Step(Direction::Down)));
    assert_eq!(find(&tx_rows, &down).as_deref(), Some("\u{2193} / j"));
    let ar = keymap_rows(
        &KeyMap::default_map(),
        Letters::Arrows,
        desc,
        Some("Same as"),
        chord_label,
    );
    let at = ar.iter().position(|r| r.action == "Same as").unwrap();
    assert_eq!(ar[at].keys.text(), "h / j / k / l");
    assert_eq!(ar[at - 1].keys.text(), "\u{2191}");
}

struct Host {
    reference: ReferenceState,
    data: ShortcutData,
    keys: ReferenceKeys,
    look: Look,
    viewport: (f32, f32),
    empty_note: bool,
    views: Cell<usize>,
    passed_keys: Vec<KeyEvent>,
}

fn host_view(s: &Host, _: &mut Cx<Host>) -> El {
    s.views.set(s.views.get() + 1);
    let mut layer = Vec::new();
    let mut r = ShortcutReference::new(
        "ref",
        |s: &Host| &s.reference,
        |s: &mut Host| &mut s.reference,
        |s: &Host| &s.data,
    )
    .keys(s.keys.clone())
    .reduced_motion(true);
    if s.empty_note {
        r = r.labels(ReferenceLabels {
            note: Vec::new(),
            ..ReferenceLabels::default()
        });
    }
    r.build(s, &s.look, &mut layer);
    rune_kit::root(col().size(s.viewport.0, s.viewport.1), layer)
}

fn mount_ref(
    data: ShortcutData,
    keys: ReferenceKeys,
    text_size: u16,
    vp: (f32, f32),
    empty_note: bool,
) -> Runtime<Host> {
    let mut reference = ReferenceState::new();
    reference.open();
    let look = Look::fallback(false).with_params(&strata_kit::shape::LookParams {
        text_size,
        ..strata_kit::shape::LookParams::default()
    });
    let mut rt = Runtime::new(
        Host {
            reference,
            data,
            keys,
            look,
            viewport: vp,
            empty_note,
            views: Cell::new(0),
            passed_keys: Vec::new(),
        },
        host_view,
        vp,
        Env::new(true, 1.0),
    );
    rt.frame(0.0);
    rt.frame(1.0 / 60.0);
    rt.frame(1.0 / 60.0);
    rt
}

fn long_data() -> ShortcutData {
    let rows = |p: &str| {
        (0..40)
            .map(|i| Shortcut::new(format!("{p} action {i}"), Keys::one(format!("Ctrl+{i}"))))
            .collect()
    };
    ShortcutData {
        sections: vec![
            Section {
                title: "Navigation".into(),
                rows: rows("Navigate"),
            },
            Section {
                title: "Editing".into(),
                rows: rows("Edit"),
            },
        ],
        revision: 1,
    }
}

fn realistic_sections() -> ShortcutData {
    let sec = |t: &str, rows: &[(&str, &str)]| Section {
        title: t.into(),
        rows: rows
            .iter()
            .map(|(a, k)| Shortcut::new(*a, Keys::one(*k)))
            .collect(),
    };
    ShortcutData {
        sections: vec![
            sec(
                "List navigation",
                &[
                    ("Move", "\u{2191} / \u{2193}"),
                    ("Open", "Enter"),
                    ("Parent", "Alt+\u{2191}"),
                ],
            ),
            sec("Places", &[("Home", "Alt+Home"), ("Sidebar", "Ctrl+B")]),
            sec(
                "Files and selection",
                &[("Copy", "Ctrl+C"), ("Rename", "F2")],
            ),
            sec("Preview", &[("Toggle preview", "Space")]),
            sec(
                "Search and tools",
                &[("Find", "Ctrl+F"), ("Search", "Ctrl+K")],
            ),
            sec("Preview media", &[("Play or pause", "Space")]),
            sec("Custom actions", &[("Open terminal here", "Ctrl+Shift+T")]),
        ],
        revision: 1,
    }
}

fn el_rect(rt: &Runtime<Host>, key: &str) -> [f32; 4] {
    rt.elements()
        .into_iter()
        .find(|e| !e.exiting && e.key.as_deref() == Some(key))
        .expect(key)
        .rect
}

fn focused_key(rt: &Runtime<Host>) -> Option<String> {
    rt.elements()
        .into_iter()
        .find(|e| !e.exiting && e.focused)
        .and_then(|e| e.key)
}

#[test]
fn mounted_live_scroll_paste_ime_large_text_pills_and_status_a11y() {
    // 1. Live-only scrolling (Down/Up/j/PageDown/PageUp/End/Home) without view rebuilds + category reset.
    let mut rt = mount_ref(
        long_data(),
        ReferenceKeys::default(),
        13,
        (1200.0, 800.0),
        false,
    );
    rt.check_live_only(false);
    let views0 = rt.state.views.get();
    for _ in 0..5 {
        rt.key(key(Key::Down, Mods::default()));
    }
    rt.frame(1.0 / 60.0);
    let d1 = rt.state.reference.scroll_offset();
    assert!(d1 >= 199.0 && rt.state.views.get() == views0 && rt.live_only_warnings().is_empty());

    rt.key(key(Key::Command('l'), ctrl()));
    rt.frame(1.0 / 60.0);
    let views_res = rt.state.views.get();
    for _ in 0..4 {
        rt.key(key(Key::Text("j".into()), Mods::default()));
    }
    rt.frame(1.0 / 60.0);
    let aj = rt.state.reference.scroll_offset();
    rt.key(key(Key::PageDown, Mods::default()));
    rt.frame(1.0 / 60.0);
    let pd = rt.state.reference.scroll_offset();
    rt.key(key(Key::PageUp, Mods::default()));
    rt.frame(1.0 / 60.0);
    assert!(aj >= 159.0 && pd > aj + 200.0 && rt.state.reference.scroll_offset() < pd - 200.0);
    rt.key(key(Key::End, Mods::default()));
    rt.frame(1.0 / 60.0);
    let end = rt.state.reference.scroll_offset();
    rt.key(key(Key::Down, Mods::default()));
    rt.frame(1.0 / 60.0);
    assert!((rt.state.reference.scroll_offset() - end).abs() < 1.0);
    rt.key(key(Key::Home, Mods::default()));
    rt.frame(1.0 / 60.0);
    assert_eq!(
        (rt.state.reference.scroll_offset(), rt.state.views.get()),
        (0.0, views_res)
    );

    rt.key(key(Key::PageDown, Mods::default()));
    rt.frame(1.0 / 60.0);
    rt.update(|s, tx| {
        s.reference.set_category(Some("Editing".into()));
        tx.scroll_to_instant("ref-results", 0.0, 0.0);
    });
    rt.frame(1.0 / 60.0);
    assert_eq!(rt.state.reference.scroll_offset(), 0.0);

    // 2. Ctrl+V & Shift+Insert paste; Ctrl+Space passes through without inserting space.
    let mut rt = mount_ref(
        long_data(),
        ReferenceKeys::default(),
        13,
        (1200.0, 800.0),
        false,
    );
    rt.on_key = Some(|s, ev, _| {
        s.passed_keys.push(ev.clone());
        false
    });
    let board = rune::clipboard::memory();
    board.set_text("copy");
    rt.use_clipboard(&board);
    rt.key(key(Key::Command('v'), ctrl()));
    rt.frame(1.0 / 60.0);
    rt.frame(1.0 / 60.0);
    board.set_text("2");
    rt.key(key(Key::Insert, shift()));
    rt.frame(1.0 / 60.0);
    rt.frame(1.0 / 60.0);
    assert!(rt.state.reference.query() == "copy2" && rt.state.passed_keys.is_empty());
    rt.key(key(Key::Text(" ".into()), ctrl()));
    rt.frame(1.0 / 60.0);
    assert!(
        rt.state.reference.query() == "copy2"
            && rt
                .state
                .passed_keys
                .iter()
                .any(|ev| matches!(&ev.key, Key::Text(t) if t == " ") && ev.mods.ctrl)
    );

    // 3. IME preedit yields Down, Escape, and `~` until composition commits.
    let mut ime = mount_ref(
        long_data(),
        ReferenceKeys::tenxer(),
        13,
        (1200.0, 800.0),
        false,
    );
    ime.ime(rune::Ime::Preedit("か".into(), None, Vec::new()));
    ime.frame(1.0 / 60.0);
    assert!(ime.state.reference.search.is_composing());
    for ev in [
        key(Key::Down, Mods::default()),
        key(Key::Escape, Mods::default()),
        key(Key::Text("~".into()), shift()),
    ] {
        ime.key(ev);
        ime.frame(1.0 / 60.0);
    }
    assert!(ime.state.reference.is_open() && ime.state.reference.scroll_offset() == 0.0);
    ime.ime(rune::Ime::Commit("action".into()));
    ime.frame(1.0 / 60.0);
    ime.state.reference.set_query("action");
    ime.frame(1.0 / 60.0);
    ime.key(key(Key::Down, Mods::default()));
    ime.frame(1.0 / 60.0);
    assert!(ime.state.reference.scroll_offset() > 0.0);
    ime.key(key(Key::Text("~".into()), shift()));
    ime.frame(1.0 / 60.0);
    assert!(!ime.state.reference.is_open());

    // 4. Large-text category pills stay single-row, reveal cleanly on Right arrow, and Tab to results.
    let mut lt = mount_ref(
        realistic_sections(),
        ReferenceKeys::default(),
        48,
        (1200.0, 760.0),
        false,
    );
    let (strip, min_h, y0) = (
        el_rect(&lt, "ref-categories-scroll"),
        lt.state.look.frame.control,
        el_rect(&lt, "ref-category-0")[1],
    );
    for i in 0..=7 {
        let p = el_rect(&lt, &format!("ref-category-{i}"));
        assert!(
            p[3] >= min_h - 0.5
                && (p[1] - y0).abs() <= 0.5
                && p[1] + p[3] <= strip[1] + strip[3] + 0.5
        );
    }
    lt.check_live_only(true);
    lt.key(key(Key::Tab, Mods::default()));
    lt.frame(1.0 / 60.0);
    for _ in 1..=7 {
        lt.key(key(Key::Right, Mods::default()));
        lt.frame(1.0 / 60.0);
    }
    for _ in 0..30 {
        lt.frame(1.0 / 60.0);
    }
    let last = el_rect(&lt, "ref-category-7");
    assert!(
        lt.live_only_warnings().is_empty()
            && last[0] >= strip[0] - 1.0
            && last[0] + last[2] <= strip[0] + strip[2] + 1.0
    );
    lt.key(key(Key::Enter, Mods::default()));
    lt.frame(1.0 / 60.0);
    lt.key(key(Key::Tab, Mods::default()));
    lt.frame(1.0 / 60.0);
    assert_eq!(
        (
            lt.state.reference.category().as_deref(),
            focused_key(&lt).as_deref()
        ),
        (Some("Custom actions"), Some("ref-results"))
    );

    // 5. Empty note omits ref-note; status announces singular/plural/none while All tab keeps count description.
    let no_note = mount_ref(data(), ReferenceKeys::default(), 13, (1200.0, 800.0), true);
    assert!(
        no_note
            .elements()
            .iter()
            .all(|e| e.key.as_deref() != Some("ref-note"))
    );

    let mut st = mount_ref(
        realistic_sections(),
        ReferenceKeys::default(),
        13,
        (1440.0, 800.0),
        false,
    );
    let status = |rt: &Runtime<Host>| {
        rt.accessibility_tree()
            .nodes
            .into_iter()
            .find(|(_, n)| n.author_id() == Some("ref-status"))
            .map(|(_, n)| (n.role(), n.label().map(str::to_owned), n.live()))
            .unwrap()
    };
    assert_eq!(
        status(&st),
        (
            rune::accesskit::Role::Status,
            None,
            Some(rune::accesskit::Live::Polite)
        )
    );
    assert_eq!(
        st.accessibility_tree()
            .nodes
            .iter()
            .find(|(_, n)| n.author_id() == Some("ref-category-0"))
            .unwrap()
            .1
            .description(),
        Some("12 shortcuts")
    );
    for (q, want) in [
        ("Rename", Some("1 matching shortcut")),
        ("Space", Some("2 matching shortcuts")),
        ("no-such-xyz", Some("No matching shortcuts")),
    ] {
        st.update(|s, _| s.reference.set_query(q));
        st.frame(1.0 / 60.0);
        assert_eq!(status(&st).1.as_deref(), want);
    }
}
