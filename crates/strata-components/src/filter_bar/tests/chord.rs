// SPDX-License-Identifier: MIT

use rune::{Chord, Cx, El, Env, Key, KeyEvent, Modifier, Mods, Runtime, Tx, col, el, row};
use strata_kit::look::{Look, LookParams};

use crate::filter_bar::chord::{
    self, ChordMap, ChordOption, ChordOutcome, ChordState, option_key, panel_key,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Go {
    First,
    Last,
    Home,
}

fn go() -> ChordMap<Go> {
    let c = |s: &str| Chord::parse(s).expect("a chord");
    ChordMap {
        mark: "g-".into(),
        name: "Keys after g".into(),
        options: vec![
            ChordOption::new("g", "First item", vec![(c("g"), Go::First)]),
            ChordOption::new("G", "Last item", vec![(c("shift+g"), Go::Last)]),
            ChordOption::new("h", "Home", vec![(c("h"), Go::Home)]),
            ChordOption::mention("Shift", "Reverse"),
        ],
    }
}

fn typed(c: &str, shift: bool) -> KeyEvent {
    KeyEvent {
        key: Key::Text(c.into()),
        mods: Mods {
            shift,
            ..Mods::default()
        },
    }
}

#[test]
fn the_next_key_completes_cancels_or_passes() {
    let tx = Tx::default();
    let mut st = ChordState::new();
    assert_eq!(st.key(&typed("g", false), &tx), None, "nothing armed");

    st.arm(go());
    let shift = KeyEvent {
        key: Key::Modifier {
            modifier: Modifier::ShiftLeft,
            pressed: true,
        },
        mods: Mods {
            shift: true,
            ..Mods::default()
        },
    };
    assert_eq!(st.key(&shift, &tx), Some(ChordOutcome::Pass));
    assert!(st.is_armed());
    assert_eq!(
        st.key(&typed("G", true), &tx),
        Some(ChordOutcome::Completed(Go::Last))
    );
    assert!(!st.is_armed());

    st.arm(go());
    assert_eq!(
        st.key(&typed("g", false), &tx),
        Some(ChordOutcome::Completed(Go::First))
    );

    st.arm(go());
    let esc = KeyEvent {
        key: Key::Escape,
        mods: Mods::default(),
    };
    assert_eq!(st.key(&esc, &tx), Some(ChordOutcome::Cancelled));

    st.arm(go());
    assert_eq!(st.key(&typed("q", false), &tx), Some(ChordOutcome::Unknown));
    assert!(!st.is_armed());
}

const CHORD_KEY: &str = "footer-chord";

struct Scene {
    look: Look,
    chord: ChordState<()>,
    viewport_width: Option<f32>,
}

fn look_for(text_size: u16) -> Look {
    Look::fallback(true).with_params(&LookParams {
        text_size,
        ..LookParams::default()
    })
}

fn mount(scene: Scene, viewport: (f32, f32)) -> Runtime<Scene> {
    fn view(s: &Scene, _: &mut Cx<Scene>) -> El {
        let mut layer = Vec::new();
        if let Some(p) = chord::panel_in(&s.look, CHORD_KEY, &s.chord, s.viewport_width) {
            layer.push(p);
        }
        let footer = row()
            .key("footer")
            .w_full()
            .h(s.look.frame.bar)
            .px(s.look.space.sm)
            .items_center()
            .child(el().grow(1.0))
            .children(chord::pill(&s.look, CHORD_KEY, &s.chord));
        let body = col()
            .w_full()
            .h_full()
            .child(el().w_full().grow(1.0).min_h(0.0))
            .child(footer);
        rune_kit::root(body, layer)
    }

    let mut rt = Runtime::new(scene, view, viewport, Env::new(true, 1.0));
    rt.frame(0.0);
    for _ in 0..30 {
        rt.frame(1.0 / 60.0);
    }
    rt
}

fn rect_of(rt: &Runtime<Scene>, key: &str) -> [f32; 4] {
    rt.elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some(key))
        .unwrap_or_else(|| panic!("expected element keyed {key}"))
        .target
}

fn label_of(rt: &Runtime<Scene>, key: &str) -> Option<String> {
    rt.elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some(key))
        .and_then(|e| e.label)
}

fn go_full_map() -> ChordMap<()> {
    let entries = [
        ("g", "First item"),
        ("f", "Follow search result"),
        ("h", "Home"),
        ("d", "Downloads"),
        ("c", "Config"),
        ("t", "Trash"),
        ("n", "Network"),
        ("r", "Recent"),
        ("k", "Documents"),
        ("m", "Music"),
        ("p", "Pictures"),
        ("v", "Videos"),
        ("1–9", "Pins"),
        ("+ / −", "Pin / unpin folder"),
        ("Space", "Type a path"),
    ];
    ChordMap {
        mark: "g-".into(),
        name: "g-".into(),
        options: entries
            .into_iter()
            .map(|(cap, label)| ChordOption::mention(cap, label))
            .collect(),
    }
}

fn deep_bookmarks_map() -> (ChordMap<()>, String) {
    let deep = "/tmp/fixture/very-deep-directory-name-01/very-deep-directory-name-02/very-deep-directory-name-03/very-deep-directory-name-04";
    assert!(deep.len() > 120);
    let entries = [
        ("a", "/home/user/Documents"),
        ("b", deep),
        ("c", "/home/user/Downloads"),
        ("d", "/home/user/Pictures"),
    ];
    (
        ChordMap {
            mark: "'-".into(),
            name: "'-".into(),
            options: entries
                .into_iter()
                .map(|(cap, label)| ChordOption::mention(cap, label))
                .collect(),
        },
        deep.to_owned(),
    )
}

fn assert_contained_horizontally(panel: [f32; 4], opt: [f32; 4], viewport_w: f32, tag: &str) {
    assert!(
        panel[0] >= -0.5 && panel[0] + panel[2] <= viewport_w + 0.5,
        "{tag}: panel {panel:?} overflows viewport width {viewport_w}"
    );
    assert!(
        opt[2] > 0.0 && opt[3] > 0.0,
        "{tag}: option {opt:?} must have positive size"
    );
    assert!(
        opt[0] >= panel[0] - 0.5 && opt[0] + opt[2] <= panel[0] + panel[2] + 0.5,
        "{tag}: option {opt:?} overflows panel {panel:?}"
    );
    assert!(
        opt[0] >= -0.5 && opt[0] + opt[2] <= viewport_w + 0.5,
        "{tag}: option {opt:?} overflows viewport width {viewport_w}"
    );
}

#[test]
fn deep_bookmarks_stay_contained_in_two_columns_without_overlap_or_crushing() {
    let (map, deep_path) = deep_bookmarks_map();
    for (text_size, viewport_hint) in [
        (13_u16, Some(1200.0_f32)),
        (33, Some(1200.0)),
        (13, None),
        (33, None),
    ] {
        let mut chord = ChordState::new();
        chord.arm(map.clone());
        let rt = mount(
            Scene {
                look: look_for(text_size),
                chord,
                viewport_width: viewport_hint,
            },
            (1200.0, 760.0),
        );
        let panel = rect_of(&rt, &panel_key(CHORD_KEY));
        let tag = format!("text_size={text_size}, hint={viewport_hint:?}");
        assert!(
            panel[1] >= -0.5 && panel[1] + panel[3] <= 760.0 + 0.5,
            "{tag}: panel {panel:?} overflows viewport height"
        );
        let opts: Vec<[f32; 4]> = (0..4)
            .map(|i| rect_of(&rt, &option_key(CHORD_KEY, i)))
            .collect();
        for (i, &opt) in opts.iter().enumerate() {
            assert_contained_horizontally(panel, opt, 1200.0, &format!("{tag} option {i}"));
            assert!(
                opt[1] >= panel[1] - 0.5 && opt[1] + opt[3] <= panel[1] + panel[3] + 0.5,
                "{tag}: option {i} {opt:?} overflows panel vertically {panel:?}"
            );
        }
        // Two columns: options 0..2 in column 1, options 2..4 in column 2, with zero overlap.
        assert!(
            opts[0][0] + opts[0][2] <= opts[2][0] + 0.5
                && opts[1][0] + opts[1][2] <= opts[3][0] + 0.5,
            "{tag}: column 1 overlaps column 2: col1=({:?}, {:?}), col2=({:?}, {:?})",
            opts[0],
            opts[1],
            opts[2],
            opts[3]
        );
        // Column 2 must retain readable width rather than being crushed by the 120+ char path.
        assert!(
            opts[2][2] >= 120.0 && opts[3][2] >= 120.0,
            "{tag}: column 2 was crushed: col2=({:?}, {:?})",
            opts[2],
            opts[3]
        );
        // AccessKit retains the full untruncated path label, and the rendered text stays inside
        // its option row without overflowing the column.
        assert_eq!(
            label_of(&rt, &option_key(CHORD_KEY, 1)).as_deref(),
            Some(format!("b: {deep_path}").as_str()),
            "{tag}: full path preserved in accessible label"
        );
        let deep_text = rt
            .elements()
            .into_iter()
            .find(|e| e.text.as_deref() == Some(deep_path.as_str()))
            .expect("deep bookmark label element")
            .target;
        assert!(
            deep_text[2] > 0.0
                && deep_text[0] > opts[1][0]
                && deep_text[0] + deep_text[2] <= opts[1][0] + opts[1][2] + 0.5,
            "{tag}: deep label {deep_text:?} overflows option row {:?}",
            opts[1]
        );
    }
}

#[test]
fn go_chord_at_narrow_viewport_and_large_text_falls_back_to_scrollable_single_column() {
    let mut chord = ChordState::new();
    chord.arm(go_full_map());
    let mut rt = mount(
        Scene {
            look: look_for(33),
            chord,
            viewport_width: Some(640.0),
        },
        (640.0, 480.0),
    );
    let panel = rect_of(&rt, &panel_key(CHORD_KEY));
    let footer = rect_of(&rt, "footer");
    assert!(
        panel[0] >= -0.5 && panel[0] + panel[2] <= 640.0 + 0.5,
        "panel {panel:?} overflows 640px width"
    );
    assert!(
        panel[1] >= -0.5 && panel[1] + panel[3] <= footer[1] + 0.5 && panel[1] + panel[3] <= 480.0,
        "panel {panel:?} overflows 480px height or overlaps footer {footer:?}"
    );

    let opts: Vec<[f32; 4]> = (0..15)
        .map(|i| rect_of(&rt, &option_key(CHORD_KEY, i)))
        .collect();
    let first_x = opts[0][0];
    for (i, &opt) in opts.iter().enumerate() {
        assert_contained_horizontally(panel, opt, 640.0, &format!("narrow option {i}"));
        assert!(
            (opt[0] - first_x).abs() < 0.5,
            "expected single-column alignment for option {i}: {opt:?} vs first_x={first_x}"
        );
    }
    // Options stack strictly downward in one column.
    for pair in opts.windows(2) {
        assert!(
            pair[1][1] >= pair[0][1] + pair[0][3] - 0.5,
            "options overlap vertically: {:?} vs {:?}",
            pair[0],
            pair[1]
        );
    }
    // 15 large-text rows exceed the available room above the footer, so the panel clamps vertically
    // and scrolls on wheel input to bring trailing options into view.
    let content_h = (opts[14][1] + opts[14][3]) - opts[0][1];
    assert!(
        content_h > panel[3],
        "expected scrollable overflow inside clamped panel: content_h={content_h}, panel={panel:?}"
    );
    let last_key = option_key(CHORD_KEY, 14);
    let last_before = rt.presented(&last_key).expect("option 14 presented").0[1];
    let (cx, cy) = (panel[0] + panel[2] * 0.5, panel[1] + panel[3] * 0.5);
    rt.wheel(cx, cy, -240.0);
    for _ in 0..30 {
        rt.frame(1.0 / 60.0);
    }
    let last_after = rt.presented(&last_key).expect("option 14 presented").0[1];
    assert!(
        last_after < last_before - 10.0,
        "wheel should scroll clamped chord panel: before={last_before}, after={last_after}"
    );
}

#[test]
fn go_chord_at_standard_desktop_viewport_stays_compact_two_columns() {
    let mut chord = ChordState::new();
    chord.arm(go_full_map());
    let rt = mount(
        Scene {
            look: look_for(13),
            chord,
            viewport_width: Some(1200.0),
        },
        (1200.0, 760.0),
    );
    let panel = rect_of(&rt, &panel_key(CHORD_KEY));
    assert!(
        panel[2] < 700.0,
        "short g- options should remain compact, not stretch to full window: {panel:?}"
    );
    let opts: Vec<[f32; 4]> = (0..15)
        .map(|i| rect_of(&rt, &option_key(CHORD_KEY, i)))
        .collect();
    for (i, &opt) in opts.iter().enumerate() {
        assert_contained_horizontally(panel, opt, 1200.0, &format!("desktop option {i}"));
        assert!(
            opt[1] >= panel[1] - 0.5 && opt[1] + opt[3] <= panel[1] + panel[3] + 0.5,
            "desktop option {i} {opt:?} overflows panel vertically {panel:?}"
        );
    }
    // 15 options split into 8 in column 1 (0..8) and 7 in column 2 (8..15).
    assert!(
        opts[0][0] + opts[0][2] <= opts[8][0] + 0.5,
        "expected two non-overlapping columns: col1={:?}, col2={:?}",
        opts[0],
        opts[8]
    );
    assert!(
        (opts[0][1] - opts[8][1]).abs() < 0.5,
        "column 2 should start aligned with column 1: {:?} vs {:?}",
        opts[0],
        opts[8]
    );
}

#[test]
fn resizing_viewport_switches_between_two_and_one_column_cleanly() {
    let mut chord = ChordState::new();
    chord.arm(go_full_map());
    let mut rt = mount(
        Scene {
            look: look_for(33),
            chord,
            viewport_width: Some(1200.0),
        },
        (1200.0, 760.0),
    );
    let wide_0 = rect_of(&rt, &option_key(CHORD_KEY, 0));
    let wide_8 = rect_of(&rt, &option_key(CHORD_KEY, 8));
    assert!(
        wide_0[0] + wide_0[2] <= wide_8[0] + 0.5,
        "1200px @ 33px should lay out two columns: {wide_0:?} vs {wide_8:?}"
    );

    rt.set_viewport((640.0, 480.0), 1.0);
    rt.update(|s, _| s.viewport_width = Some(640.0));
    for _ in 0..30 {
        rt.frame(1.0 / 60.0);
    }
    let panel = rect_of(&rt, &panel_key(CHORD_KEY));
    let narrow_0 = rect_of(&rt, &option_key(CHORD_KEY, 0));
    let narrow_8 = rect_of(&rt, &option_key(CHORD_KEY, 8));
    assert_contained_horizontally(panel, narrow_0, 640.0, "resized option 0");
    assert_contained_horizontally(panel, narrow_8, 640.0, "resized option 8");
    assert!(
        (narrow_0[0] - narrow_8[0]).abs() < 0.5,
        "resized 640px @ 33px should collapse to one column: {narrow_0:?} vs {narrow_8:?}"
    );
}
