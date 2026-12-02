// SPDX-License-Identifier: MIT

use rune::{Key, KeyEvent, Mods, TextEdit};

use crate::collection::selection::{AnchorRule, Position, Selection};
use crate::contract::{EntryId, EntryKind, ListEntry, ListSource};
use crate::filter_bar::filter::{FilterBar, FilterIntent, FilterState, Polled, Results, Shows};

fn source(names: &[&str]) -> ListSource {
    ListSource::new(
        names
            .iter()
            .enumerate()
            .map(|(i, n)| ListEntry::new(EntryId::new(i as u64 + 1), *n, EntryKind::File, "file"))
            .collect(),
    )
}

fn id(n: u64) -> EntryId {
    EntryId::new(n)
}

fn typed(st: &mut FilterState, text: &str) -> Polled {
    let _ = st.open();
    st.edit = TextEdit::new(text);
    st.edit.focused = true;
    let out = st.text_changed(Position::default);
    st.shown(text);
    out
}

fn r<'a>(source: &'a ListSource, selection: &'a Selection) -> Results<'a> {
    Results { source, selection }
}

#[test]
fn filter_targeting_pick_modes_reveal_close_and_focus_handoff() {
    let src = source(&["a", "b", "c", "d"]);
    let mut sel = Selection::new();

    // 1. Top outline while focused; target persists on blur; waits for matching shown query.
    let mut st = FilterState::new();
    let _ = typed(&mut st, "re");
    assert_eq!(st.target(r(&src, &sel)), Some(id(1)));
    assert_eq!(st.outlined(r(&src, &sel)), Some(id(1)));
    st.edit.focused = false;
    assert_eq!(st.outlined(r(&src, &sel)), None);
    assert_eq!(st.target(r(&src, &sel)), Some(id(1)));
    st.edit = TextEdit::new("report");
    assert_eq!(st.target(r(&src, &sel)), None);
    st.shown("report");
    assert_eq!(st.target(r(&src, &sel)), Some(id(1)));

    // 2. Pick switches to first/last selected; clearing returns to top; same-query keeps pick, edit/restart drops it.
    let mut st = FilterState::new();
    let _ = typed(&mut st, "x");
    let _ = sel.select_only(&src, 1);
    let _ = sel.toggle(&src, 3);
    assert_eq!(st.landing(r(&src, &sel)), Some(id(1)));
    st.pick();
    assert_eq!(st.target(r(&src, &sel)), Some(id(2)));
    assert_eq!(st.outlined(r(&src, &sel)), None);
    assert!(!st.shown("x") && st.tracker.picked);
    st.edit.text = "xy".into();
    let _ = st.text_changed(Position::default);
    assert!(st.shown("xy") && !st.tracker.picked);
    st.pick();
    st.edit.text = "xyz".into();
    let _ = st.text_changed(Position::default);
    st.pick();
    assert!(!st.shown("xyz") && st.tracker.picked && st.tracker.query.as_deref() == Some("xyz"));
    st.edit.text = "xyzw".into();
    let _ = st.text_changed(Position::default);
    assert!(st.shown("xyzw") && !st.tracker.picked);
    st.pick();
    st.restart();
    assert!(st.shown("xyzw") && !st.tracker.picked);
    let _ = sel.clear();
    assert_eq!(st.outlined(r(&src, &sel)), Some(id(1)));

    let mut st = FilterState::new();
    st.set_pick_last(true);
    let _ = typed(&mut st, "x");
    let _ = sel.select_only(&src, 3);
    let _ = sel.toggle(&src, 1);
    st.pick();
    assert_eq!(st.target(r(&src, &sel)), Some(id(4)));

    // 3. Tenxer SearchResults vs InPlace & pre-results targeting.
    let _ = sel.clear();
    let _ = sel.move_cursor(&src, 2, AnchorRule::Move);
    let mut st = FilterState::new();
    st.set_tenxer(true);
    let _ = typed(&mut st, "x");
    assert_eq!(st.target(r(&src, &sel)), Some(id(3)));
    let mut empty_sel = Selection::new();
    assert_eq!(st.target(r(&src, &empty_sel)), Some(id(1)));
    st.set_shows(Shows::InPlace);
    assert_eq!(st.target(r(&src, &empty_sel)), None);
    let _ = empty_sel.select_only(&src, 1);
    assert_eq!(st.target(r(&src, &empty_sel)), Some(id(2)));

    // 4. Reveal fires once per batch, pauses after scroll, resumes on edit.
    let mut st = FilterState::new();
    let _ = typed(&mut st, "a");
    assert_eq!(st.take_reveal(r(&src, &sel)), Some(0));
    assert_eq!(st.take_reveal(r(&src, &sel)), None);
    st.results_scrolled();
    st.shown("a");
    assert_eq!(st.take_reveal(r(&src, &sel)), None);
    st.edit.text = "ab".into();
    let _ = st.text_changed(Position::default);
    st.shown("ab");
    assert_eq!(st.take_reveal(r(&src, &sel)), Some(0));

    // 5. Close/clear restores listing position; InPlace restores None; tick tracks focus.
    let before = Position {
        cursor: Some(id(7)),
        selected: vec![id(7)],
        ..Position::default()
    };
    let mut st = FilterState::new();
    assert_eq!(
        st.open_with("r", before.clone()).intents,
        [FilterIntent::Query { text: "r".into() }]
    );
    assert_eq!(
        st.close().intents,
        [
            FilterIntent::ShowListing {
                restore: Some(before.clone())
            },
            FilterIntent::Closed
        ]
    );
    let _ = st.open_with("r", before.clone());
    st.edit = TextEdit::new("");
    assert_eq!(
        st.text_changed(Position::default).intents,
        [FilterIntent::ShowListing {
            restore: Some(before.clone())
        }]
    );
    assert!(st.is_open());

    let mut st = FilterState::new();
    st.set_shows(Shows::InPlace);
    let _ = st.open_with("r", before);
    assert_eq!(
        st.close().intents,
        [
            FilterIntent::ShowListing { restore: None },
            FilterIntent::Closed
        ]
    );

    let mut st = FilterState::new();
    let _ = st.open();
    assert!(st.tick().changed && !st.tick().changed);
    st.edit.focused = false;
    assert!(st.tick().changed && st.is_open());
    st.focus_field();
    assert!(st.edit.focused);
    assert_eq!(st.close().intents, [FilterIntent::Closed]);

    // 6. Mounted FilterBar: Down and Escape focus results even without focus_return.
    struct Host {
        look: strata_kit::look::Look,
        filter: FilterState,
        source: ListSource,
        selection: Selection,
    }
    fn view(h: &Host, _: &mut rune::Cx<Host>) -> rune::El {
        let bar = FilterBar::new("bar", |h: &Host| &h.filter, |h: &mut Host| &mut h.filter)
            .results(|h: &Host| Results {
                source: &h.source,
                selection: &h.selection,
            });
        rune::col()
            .w_full()
            .h_full()
            .children(bar.build(h, &h.look))
            .child(
                rune::el()
                    .key("results")
                    .role("listbox")
                    .label("Results")
                    .size(200.0, 200.0)
                    .focusable(true),
            )
    }
    let mut filter = FilterState::new();
    let _ = typed(&mut filter, "a");
    let host = Host {
        look: strata_kit::look::Look::fallback(false),
        filter,
        source: source(&["alpha", "beta"]),
        selection: Selection::new(),
    };
    let mut rt = rune::Runtime::new(host, view, (400.0, 300.0), rune::Env::new(false, 1.0));
    rt.frame(1.0 / 60.0);
    let mut focused = None;
    rt.key(KeyEvent {
        key: Key::Down,
        mods: Mods::default(),
    });
    rt.frame(1.0 / 60.0);
    rt.frame(1.0 / 60.0);
    rt.update(|_, tx| focused = tx.focused().map(str::to_owned));
    assert_eq!(focused.as_deref(), Some("results"));

    rt.update(|h, _| h.filter.focus_field());
    rt.frame(1.0 / 60.0);
    rt.key(KeyEvent {
        key: Key::Escape,
        mods: Mods::default(),
    });
    rt.frame(1.0 / 60.0);
    rt.update(|_, tx| focused = tx.focused().map(str::to_owned));
    assert!(!rt.state.filter.is_open() && focused.as_deref() == Some("results"));
}

#[test]
fn field_menu_toggle_routes_between_intent_and_runes_native_menu() {
    struct Host {
        look: strata_kit::look::Look,
        filter: FilterState,
        field_menu: bool,
        heard: Vec<FilterIntent>,
    }
    fn view(h: &Host, _: &mut rune::Cx<Host>) -> rune::El {
        let bar = FilterBar::new("bar", |h: &Host| &h.filter, |h: &mut Host| &mut h.filter)
            .field_menu(h.field_menu)
            .on_intent(|h: &mut Host, intent, _| h.heard.push(intent));
        rune::col()
            .w_full()
            .h_full()
            .children(bar.build(h, &h.look))
    }
    let shift_f10 = KeyEvent {
        key: Key::Function(10),
        mods: Mods {
            shift: true,
            ..Mods::default()
        },
    };
    let check = |rt: &rune::Runtime<Host>, emit: bool| {
        let emitted = rt
            .state
            .heard
            .iter()
            .any(|i| matches!(i, FilterIntent::FieldMenu { .. }));
        assert_eq!((emitted, rt.popup_menu().is_some()), (emit, !emit));
    };
    for field_menu in [true, false] {
        let mut filter = FilterState::new();
        let _ = typed(&mut filter, "notes");
        let host = Host {
            look: strata_kit::look::Look::fallback(false),
            filter,
            field_menu,
            heard: Vec::new(),
        };
        let mut rt = rune::Runtime::new(host, view, (400.0, 200.0), rune::Env::new(false, 1.0));
        rt.frame(1.0 / 60.0);
        let [x, y, w, h] = rt
            .elements()
            .into_iter()
            .find(|e| !e.exiting && e.key.as_deref() == Some("bar-field"))
            .expect("bar-field")
            .visible;
        rt.pointer_move(x + w / 2.0, y + h / 2.0);
        rt.secondary_down(x + w / 2.0, y + h / 2.0);
        rt.secondary_up(x + w / 2.0, y + h / 2.0);
        rt.frame(1.0 / 60.0);
        check(&rt, field_menu);

        for ev in [KeyEvent::from(Key::ContextMenu), shift_f10.clone()] {
            rt.state.heard.clear();
            let _ = rt.resolve_popup(None);
            rt.frame(1.0 / 60.0);
            rt.key(ev);
            rt.frame(1.0 / 60.0);
            check(&rt, field_menu);
        }
    }
}
