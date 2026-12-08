// SPDX-License-Identifier: MIT

use std::cell::Cell;
use std::rc::Rc;

use rune::{Chord, Cx, Env, Key, KeyEvent, Mods, Runtime, col};
use strata_kit::look::Look;

use super::data::{Keys, Section, Shortcut, ShortcutData};
use super::search::{Index, Line, fold, fold_query, lines};
use super::state::{ReferenceKeys, ReferenceState};
use super::{ReferenceLabels, ShortcutReference, chord_label, keymap_rows, note};
use crate::collection::keyboard::{Command, KeyMap, Letters, Target};
use crate::contract::Direction;

fn data() -> ShortcutData {
    ShortcutData {
        sections: vec![
            Section {
                title: "Files".into(),
                rows: vec![
                    Shortcut::new("Copy", Keys::one("Ctrl+C")),
                    Shortcut::new("Rename next", Keys::any(["Tab", "Shift+Tab"]))
                        .context("", " in a rename"),
                    Shortcut::new("Kopieren", Keys::one("Strg+C")).search(["copy", "ctrl+c"]),
                ],
            },
            Section {
                title: "Tools".into(),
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

fn shown(d: &ShortcutData, q: &str, cat: Option<usize>) -> Vec<String> {
    let idx = Index::build(d);
    lines(&d.sections, &idx, &fold_query(q), cat, 1)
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
fn search_folding_caching_routing_and_keymap_rows() {
    let d = data();
    for (q, cat, want) in [
        ("COPY", None, vec!["Copy", "Kopieren"]),
        ("in a rename", None, vec!["Rename next"]),
        ("ctrl+0", None, vec!["Text size"]),
        ("1-9", None, vec!["Go to tab"]),
        ("copy", Some(1), vec![]),
    ] {
        assert_eq!(shown(&d, q, cat), want, "q={q:?}");
    }
    let tr = ShortcutData {
        sections: vec![Section {
            title: "Sütun görünümünde gezinme".into(),
            rows: vec![
                Shortcut::new("Görünen kenar çubuğuna odaklan", Keys::one("İlk bölmede ←")),
                Shortcut::new("Sıralama ölçütü", Keys::one("Ctrl+S")),
            ],
        }],
        revision: 1,
    };
    for q in ["ilk bölme", "İLK", "sıralama", "SIRALAMA", "siralama"] {
        assert_eq!(shown(&tr, q, None).len(), 1, "q={q:?}");
    }
    let txt = "İlk bölmede";
    assert_eq!(
        &txt[fold(txt).ranges(txt, &fold_query("ilk"))[0].clone()],
        "İlk"
    );
    let txt = "Größe ändern";
    assert_eq!(
        &txt[fold(txt).ranges(txt, &fold_query("ÄND"))[0].clone()],
        "änd"
    );

    // State preserves query/category across close, caches Rc, forgets removed category.
    let mut s = ReferenceState::new();
    s.toggle();
    s.set_query("copy");
    s.set_category(Some("Tools".into()));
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
    d2.sections.pop();
    d2.revision += 1;
    let _ = s.lines(&d2, 1);
    assert_eq!(s.category(), None);

    // Toggle chords, panel routing, note(), keymap_rows().
    assert!(
        ReferenceKeys::tenxer().toggles_typed(&key(Key::Text("~".into()), shift()))
            && !ReferenceKeys::default().toggles_typed(&key(Key::Text("~".into()), shift()))
    );
    let keys = ReferenceKeys {
        categories: vec![Chord::parse("ctrl+g").unwrap()],
        list: Vec::new(),
        ..ReferenceKeys::default()
    };
    let n = note(&keys, chord_label);
    assert!(n[0] == "Ctrl+G categories" && !n.iter().any(|h| h.ends_with(" list")));

    let desc = |c: Command| (!matches!(c, Command::Swallow)).then(|| format!("{c:?}"));
    let find =
        |rows: &[Shortcut], a: &str| rows.iter().find(|r| r.action == a).map(|r| r.keys.text());
    let mut map = KeyMap::default_map();
    let rows = keymap_rows(&map, Letters::Pass, desc, Some("Same as"), chord_label);
    assert_eq!(
        find(&rows, &format!("{:?}", Command::Select(Target::First))).as_deref(),
        Some("Home / Ctrl+\u{2191}")
    );
    map.unbind(Command::SelectAll);
    assert_eq!(
        find(
            &keymap_rows(&map, Letters::Pass, desc, None, chord_label),
            &format!("{:?}", Command::SelectAll)
        ),
        None
    );
    let tx_rows = keymap_rows(&KeyMap::tenxer(), Letters::Pass, desc, None, chord_label);
    assert_eq!(
        find(
            &tx_rows,
            &format!("{:?}", Command::Cursor(Target::Step(Direction::Down)))
        )
        .as_deref(),
        Some("\u{2193} / j")
    );
    let ar = keymap_rows(
        &KeyMap::default_map(),
        Letters::Arrows,
        desc,
        Some("Same as"),
        chord_label,
    );
    let at = ar.iter().position(|r| r.action == "Same as").unwrap();
    assert_eq!(
        (ar[at].keys.text().as_str(), ar[at - 1].keys.text().as_str()),
        ("h / j / k / l", "\u{2191}")
    );
}

struct Host {
    reference: ReferenceState,
    data: ShortcutData,
    keys: ReferenceKeys,
    look: Look,
    vp: (f32, f32),
    empty_note: bool,
    views: Cell<usize>,
    passed: Vec<KeyEvent>,
}

fn mount(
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
        ..Default::default()
    });
    let h = Host {
        reference,
        data,
        keys,
        look,
        vp,
        empty_note,
        views: Cell::new(0),
        passed: Vec::new(),
    };
    let mut rt = Runtime::new(
        h,
        |s: &Host, _: &mut Cx<Host>| {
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
            rune_kit::root(col().size(s.vp.0, s.vp.1), layer)
        },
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

fn el_rect(rt: &Runtime<Host>, k: &str) -> [f32; 4] {
    rt.elements()
        .into_iter()
        .find(|e| !e.exiting && e.key.as_deref() == Some(k))
        .expect(k)
        .rect
}

#[test]
fn mounted_live_scroll_paste_ime_large_text_pills_and_status_a11y() {
    // 1. Live-only 0-view scrolling (Down / Ctrl+L / PageDown / End / Home).
    let mut rt = mount(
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
    assert!(
        rt.state.reference.scroll_offset() >= 199.0
            && rt.state.views.get() == views0
            && rt.live_only_warnings().is_empty()
    );
    rt.key(key(Key::Command('l'), ctrl()));
    rt.frame(1.0 / 60.0);
    let vr = rt.state.views.get();
    rt.key(key(Key::PageDown, Mods::default()));
    rt.frame(1.0 / 60.0);
    let pd = rt.state.reference.scroll_offset();
    rt.key(key(Key::End, Mods::default()));
    rt.frame(1.0 / 60.0);
    let end = rt.state.reference.scroll_offset();
    rt.key(key(Key::Home, Mods::default()));
    rt.frame(1.0 / 60.0);
    assert!(
        pd > 200.0
            && end > pd
            && rt.state.reference.scroll_offset() == 0.0
            && rt.state.views.get() == vr
    );

    // 2. Paste (Ctrl+V + Shift+Insert), Ctrl+Space passthrough, and IME preedit yield.
    let mut ime = mount(
        long_data(),
        ReferenceKeys::tenxer(),
        13,
        (1200.0, 800.0),
        false,
    );
    ime.on_key = Some(|s, ev, _| {
        s.passed.push(ev.clone());
        false
    });
    let board = rune::clipboard::memory();
    board.set_text("copy");
    ime.use_clipboard(&board);
    ime.key(key(Key::Command('v'), ctrl()));
    ime.frame(1.0 / 60.0);
    ime.frame(1.0 / 60.0);
    board.set_text("2");
    ime.key(key(Key::Insert, shift()));
    ime.frame(1.0 / 60.0);
    ime.frame(1.0 / 60.0);
    assert!(ime.state.reference.query() == "copy2" && ime.state.passed.is_empty());
    ime.key(key(Key::Text(" ".into()), ctrl()));
    ime.frame(1.0 / 60.0);
    assert!(ime.state.reference.query() == "copy2" && ime.state.passed.iter().any(|e| e.mods.ctrl));

    let mut ime = mount(
        long_data(),
        ReferenceKeys::tenxer(),
        13,
        (1200.0, 800.0),
        false,
    );
    ime.ime(rune::Ime::Preedit("か".into(), None, Vec::new()));
    ime.frame(1.0 / 60.0);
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

    // 3. Large-text single-row category pills reveal on Right, Tab to results, empty note, status a11y.
    let sec = |t: &str, r: &[(&str, &str)]| Section {
        title: t.into(),
        rows: r
            .iter()
            .map(|(a, k)| Shortcut::new(*a, Keys::one(*k)))
            .collect(),
    };
    let realistic = ShortcutData {
        sections: vec![
            sec(
                "List navigation",
                &[("Move", "\u{2191}"), ("Open", "Enter")],
            ),
            sec("Places", &[("Home", "Alt+Home")]),
            sec("Files", &[("Copy", "Ctrl+C"), ("Rename", "F2")]),
            sec("Preview", &[("Toggle", "Space")]),
            sec("Search", &[("Find", "Ctrl+F")]),
            sec("Media", &[("Play", "Space")]),
            sec("Custom actions", &[("Terminal", "Ctrl+Shift+T")]),
        ],
        revision: 1,
    };
    let mut lt = mount(
        realistic,
        ReferenceKeys::default(),
        48,
        (1200.0, 760.0),
        true,
    );
    assert!(
        lt.elements()
            .iter()
            .all(|e| e.key.as_deref() != Some("ref-note"))
    );
    let (strip, y0) = (
        el_rect(&lt, "ref-categories-scroll"),
        el_rect(&lt, "ref-category-0")[1],
    );
    assert!((0..=7).all(|i| (el_rect(&lt, &format!("ref-category-{i}"))[1] - y0).abs() <= 0.5));
    lt.check_live_only(true);
    lt.key(key(Key::Tab, Mods::default()));
    for _ in 1..=7 {
        lt.key(key(Key::Right, Mods::default()));
        lt.frame(1.0 / 60.0);
    }
    for _ in 0..20 {
        lt.frame(1.0 / 60.0);
    }
    let last = el_rect(&lt, "ref-category-7");
    assert!(
        lt.live_only_warnings().is_empty()
            && last[0] >= strip[0] - 1.0
            && last[0] + last[2] <= strip[0] + strip[2] + 1.0
    );
    lt.key(key(Key::Enter, Mods::default()));
    lt.key(key(Key::Tab, Mods::default()));
    lt.frame(1.0 / 60.0);
    let foc = lt
        .elements()
        .into_iter()
        .find(|e| !e.exiting && e.focused)
        .and_then(|e| e.key);
    assert_eq!(
        (lt.state.reference.category().as_deref(), foc.as_deref()),
        (Some("Custom actions"), Some("ref-results"))
    );

    let status = |rt: &Runtime<Host>| {
        rt.accessibility_tree()
            .nodes
            .into_iter()
            .find(|(_, n)| n.author_id() == Some("ref-status"))
            .map(|(_, n)| (n.role(), n.label().map(str::to_owned), n.live()))
            .unwrap()
    };
    lt.update(|s, _| s.reference.set_category(None));
    lt.frame(1.0 / 60.0);
    assert_eq!(
        status(&lt),
        (
            rune::accesskit::Role::Status,
            None,
            Some(rune::accesskit::Live::Polite)
        )
    );
    for (q, want) in [
        ("Rename", Some("1 matching shortcut")),
        ("Space", Some("2 matching shortcuts")),
        ("no-such-xyz", Some("No matching shortcuts")),
    ] {
        lt.update(|s, _| s.reference.set_query(q));
        lt.frame(1.0 / 60.0);
        assert_eq!(status(&lt).1.as_deref(), want);
    }
}
