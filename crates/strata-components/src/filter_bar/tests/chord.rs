// SPDX-License-Identifier: MIT

use rune::{Chord, Cx, El, Env, Key, KeyEvent, Modifier, Mods, Runtime, Tx, col, el, row};
use strata_kit::look::{Look, LookParams};

use crate::filter_bar::chord::{
    self, ChordMap, ChordOption, ChordOutcome, ChordState, option_key, panel_key,
};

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

fn mount(scene: Scene, vp: (f32, f32)) -> Runtime<Scene> {
    fn view(s: &Scene, _: &mut Cx<Scene>) -> El {
        let layer: Vec<_> = chord::panel_in(&s.look, CHORD_KEY, &s.chord, s.viewport_width)
            .into_iter()
            .collect();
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
    let mut rt = Runtime::new(scene, view, vp, Env::new(true, 1.0));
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
        .expect(key)
        .target
}

fn assert_in_x(panel: [f32; 4], opt: [f32; 4], vw: f32) {
    assert!(panel[0] >= -0.5 && panel[0] + panel[2] <= vw + 0.5);
    assert!(
        opt[2] > 0.0 && opt[0] >= panel[0] - 0.5 && opt[0] + opt[2] <= panel[0] + panel[2] + 0.5
    );
}

#[test]
fn chord_routing_and_responsive_panel_layout() {
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum Go {
        First,
        Last,
    }
    let c = |s: &str| Chord::parse(s).unwrap();
    let map = || ChordMap {
        mark: "g-".into(),
        name: "Keys after g".into(),
        options: vec![
            ChordOption::new("g", "First item", vec![(c("g"), Go::First)]),
            ChordOption::new("G", "Last item", vec![(c("shift+g"), Go::Last)]),
            ChordOption::mention("Shift", "Reverse"),
        ],
    };
    let typed = |ch: &str, shift| KeyEvent {
        key: Key::Text(ch.into()),
        mods: Mods {
            shift,
            ..Mods::default()
        },
    };

    let tx = Tx::default();
    let mut st = ChordState::new();
    assert_eq!(st.key(&typed("g", false), &tx), None);
    st.arm(map());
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

    st.arm(map());
    assert_eq!(
        st.key(&typed("g", false), &tx),
        Some(ChordOutcome::Completed(Go::First))
    );
    st.arm(map());
    let esc = KeyEvent {
        key: Key::Escape,
        mods: Mods::default(),
    };
    assert_eq!(st.key(&esc, &tx), Some(ChordOutcome::Cancelled));
    st.arm(map());
    assert_eq!(st.key(&typed("q", false), &tx), Some(ChordOutcome::Unknown));
    assert!(!st.is_armed());

    // 1. Deep bookmark path stays contained in two uncrushed columns with full AccessKit label.
    let deep = "/tmp/fixture/very-deep-directory-name-01/very-deep-directory-name-02/very-deep-directory-name-03/very-deep-directory-name-04";
    let deep_map = ChordMap {
        mark: "'-".into(),
        name: "'-".into(),
        options: [
            ("a", "/home/user/Documents"),
            ("b", deep),
            ("c", "/home/user/Downloads"),
            ("d", "/home/user/Pictures"),
        ]
        .into_iter()
        .map(|(k, l)| ChordOption::mention(k, l))
        .collect(),
    };
    let mut chord = ChordState::new();
    chord.arm(deep_map);
    let rt = mount(
        Scene {
            look: look_for(33),
            chord,
            viewport_width: Some(1200.0),
        },
        (1200.0, 760.0),
    );
    let panel = rect_of(&rt, &panel_key(CHORD_KEY));
    let opts: Vec<_> = (0..4)
        .map(|i| rect_of(&rt, &option_key(CHORD_KEY, i)))
        .collect();
    for &opt in &opts {
        assert_in_x(panel, opt, 1200.0);
    }
    assert!(opts[0][0] + opts[0][2] <= opts[2][0] + 0.5 && opts[2][2] >= 120.0);
    let opt1 = rt
        .elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some(option_key(CHORD_KEY, 1).as_str()))
        .unwrap();
    assert_eq!(opt1.label.as_deref(), Some(format!("b: {deep}").as_str()));

    // 2. Large text resizes from 2 columns (1200px) to 1 scrollable column above footer (640x480).
    let full = ChordMap {
        mark: "g-".into(),
        name: "g-".into(),
        options: (0..15)
            .map(|i| ChordOption::mention(format!("{i}"), format!("Place {i}")))
            .collect(),
    };
    let mut chord = ChordState::new();
    chord.arm(full);
    let mut rt = mount(
        Scene {
            look: look_for(33),
            chord,
            viewport_width: Some(1200.0),
        },
        (1200.0, 760.0),
    );
    let (w0, w8) = (
        rect_of(&rt, &option_key(CHORD_KEY, 0)),
        rect_of(&rt, &option_key(CHORD_KEY, 8)),
    );
    assert!(w0[0] + w0[2] <= w8[0] + 0.5);

    rt.set_viewport((640.0, 480.0), 1.0);
    rt.update(|s, _| s.viewport_width = Some(640.0));
    for _ in 0..30 {
        rt.frame(1.0 / 60.0);
    }
    let (panel, footer) = (rect_of(&rt, &panel_key(CHORD_KEY)), rect_of(&rt, "footer"));
    assert!(panel[1] >= -0.5 && panel[1] + panel[3] <= footer[1] + 0.5);
    let opts: Vec<_> = (0..15)
        .map(|i| rect_of(&rt, &option_key(CHORD_KEY, i)))
        .collect();
    for &opt in &opts {
        assert_in_x(panel, opt, 640.0);
        assert!((opt[0] - opts[0][0]).abs() < 0.5);
    }
    assert!((opts[14][1] + opts[14][3]) - opts[0][1] > panel[3]);
    let last = option_key(CHORD_KEY, 14);
    let before = rt.presented(&last).unwrap().0[1];
    rt.wheel(panel[0] + panel[2] * 0.5, panel[1] + panel[3] * 0.5, -240.0);
    for _ in 0..30 {
        rt.frame(1.0 / 60.0);
    }
    assert!(rt.presented(&last).unwrap().0[1] < before - 10.0);
}
