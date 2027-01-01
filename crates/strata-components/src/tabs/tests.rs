// SPDX-License-Identifier: MIT

use rune::{Key, KeyEvent, Mods, Tx};
use strata_kit::icons::IconName;

use super::*;
use crate::contract::dnd::{
    DropAction, DropActions, DropData, DropHover, DropOffer, Dropped, URI_LIST,
};

fn tabs(n: u64) -> Vec<Tab<'static>> {
    (1..=n)
        .map(|i| Tab::new(TabId(i), format!("f{i}"), IconName::Folder))
        .collect()
}

fn tick(st: &mut BrowserTabsState, now: f64, d: &TabsData<'_>) -> Vec<TabsIntent> {
    st.tick(now, d, &mut Tx::default())
        .intents
        .into_iter()
        .filter(|i| !matches!(i, TabsIntent::Title(_)))
        .collect()
}

fn sprung(id: u64) -> Vec<TabsIntent> {
    vec![TabsIntent::Select {
        id: TabId(id),
        via: Via::Spring,
    }]
}

#[test]
fn tabs_data_closed_stack_titles_spring_drop_zones_and_reorder_state() {
    let t = tabs(3);
    assert_eq!(
        (
            TabsData::new(&t, Some(TabId(3))).step(1),
            TabsData::new(&t, Some(TabId(1))).step(-1),
            TabsData::new(&t, None).step(1),
        ),
        (Some(TabId(1)), Some(TabId(3)), None)
    );
    let d = TabsData::new(&t, Some(TabId(3)));
    assert_eq!(
        (
            d.moved(TabId(3), 1),
            d.moved(TabId(3), -1),
            d.moved(TabId(1), -1)
        ),
        (None, Some(1), None)
    );
    assert_eq!(
        (
            TabsData::new(&t, Some(TabId(2))).after_close(TabId(2)),
            TabsData::new(&t, Some(TabId(3))).after_close(TabId(3)),
            TabsData::new(&t, Some(TabId(1))).after_close(TabId(3)),
            TabsData::new(&tabs(1), Some(TabId(1))).after_close(TabId(1)),
        ),
        (Some(TabId(3)), Some(TabId(2)), Some(TabId(1)), None)
    );

    assert_eq!(
        elide_end("Quarterly reports and invoices", LABEL_CHARS),
        "Quarterly reports and…"
    );
    assert_eq!(
        elide_end(&"äöü".repeat(8), LABEL_CHARS).chars().count(),
        LABEL_CHARS
    );
    let f = TitleFormat::default();
    assert_eq!(
        (
            window_title(Some("docs"), &f).as_str(),
            window_title(None, &f).as_str()
        ),
        ("docs — Strata", "Strata")
    );

    let mut closed = ClosedTabs::new();
    for i in 1..=21 {
        closed.record(i, 4);
    }
    assert_eq!(closed.len(), CLOSED_TABS_KEPT);
    let first = closed.reopen().unwrap();
    assert_eq!(
        (first.item, first.index_in(6), first.index_in(2)),
        (21, 4, 2)
    );
    assert_eq!(
        std::iter::from_fn(|| closed.reopen().map(|c| c.item)).collect::<Vec<_>>(),
        (2..=20).rev().collect::<Vec<_>>()
    );

    // Title emits once per active-tab name change.
    let titles = |st: &mut BrowserTabsState, d: &TabsData<'_>| -> Vec<String> {
        st.tick(0.0, d, &mut Tx::default())
            .intents
            .into_iter()
            .filter_map(|i| match i {
                TabsIntent::Title(t) => Some(t),
                _ => None,
            })
            .collect()
    };
    let mut st = BrowserTabsState::default();
    let mut t2 = tabs(2);
    assert_eq!(
        titles(&mut st, &TabsData::new(&t2, Some(TabId(1)))),
        ["f1 — Strata"]
    );
    assert!(titles(&mut st, &TabsData::new(&t2, Some(TabId(1)))).is_empty());
    t2[0].name = "docs".into();
    assert_eq!(
        titles(&mut st, &TabsData::new(&t2, Some(TabId(1)))),
        ["docs — Strata"]
    );

    // Spring-loading & drop hover matching.
    let mut st = BrowserTabsState::default();
    let d1 = TabsData::new(&t, Some(TabId(1)));
    assert!(st.hover_tab(TabId(2), DropHover::Accepting, Some(HOVER_DELAY), 1.0));
    assert!(
        tick(&mut st, 1.0, &d1).is_empty()
            && !st.hover_tab(TabId(2), DropHover::Accepting, Some(HOVER_DELAY), 1.3)
    );
    assert_eq!((tick(&mut st, 1.45, &d1), st.spring()), (sprung(2), None));

    st.hover_tab(TabId(2), DropHover::Accepting, Some(HOVER_DELAY), 2.0);
    let _ = tick(&mut st, 2.0, &d1);
    st.hover_tab(TabId(2), DropHover::Left, None, 2.3);
    st.hover_tab(TabId(3), DropHover::Accepting, Some(HOVER_DELAY), 2.3);
    assert!(tick(&mut st, 2.5, &d1).is_empty() && tick(&mut st, 2.75, &d1) == sprung(3));
    assert!(!st.hover_tab(TabId(2), DropHover::Accepting, None, 3.0));
    st.hover_tab(TabId(3), DropHover::Accepting, Some(HOVER_DELAY), 5.0);
    let _ = tick(&mut st, 5.0, &d1);
    assert!(tick(&mut st, 6.0, &TabsData::new(&t[..2], Some(TabId(1)))).is_empty());
    assert!(st.hover_tab(TabId(2), DropHover::Accepting, Some(HOVER_DELAY), 0.0));
    assert!(
        tick(&mut st, 7.5, &d1).is_empty() && tick(&mut st, 7.5 + HOVER_DELAY, &d1) == sprung(2)
    );

    st.set_drop_hover(DropSite::Tab(TabId(1)), DropHover::Accepting);
    st.set_drop_hover(DropSite::Tab(TabId(2)), DropHover::Left);
    assert_eq!(
        st.drop_hover(),
        Some((DropSite::Tab(TabId(1)), DropHover::Accepting))
    );
    st.set_drop_hover(DropSite::Tab(TabId(1)), DropHover::Left);
    assert_eq!(st.drop_hover(), None);

    // Drop zones & variable-width ReorderState.
    struct MiniHost {
        state: BrowserTabsState,
        open: Option<TabOpen>,
        heard: Vec<TabsIntent>,
    }
    let cx = drops::Ctx::<MiniHost> {
        access: |h| &mut h.state,
        emit: std::rc::Rc::new(|h, intent, _| h.heard.push(intent)),
        action: Some(std::rc::Rc::new(|_, _, _, _| Some(DropAction::Move))),
        opens: Some(std::rc::Rc::new(|h, offer| {
            offer.local.then_some(h.open)?
        })),
        guard_none: true,
        content: &[],
        spring: Some(HOVER_DELAY),
        len: 3,
    };
    let offer =
        DropOffer::new(vec![URI_LIST.into()], DropActions::COPY | DropActions::MOVE).local(true);
    let mods = Mods::default();
    let folder = drops::tab(
        &cx,
        drops::TabSpec {
            id: TabId(2),
            index: 1,
            accepts: Accepts::ALL,
            active: false,
        },
    )
    .unwrap();
    let trash = drops::tab(
        &cx,
        drops::TabSpec {
            id: TabId(3),
            index: 2,
            accepts: Accepts::NONE,
            active: false,
        },
    )
    .unwrap();
    let strip = drops::opener(&cx, DropSite::Strip);
    let mut host = MiniHost {
        state: BrowserTabsState::default(),
        open: Some(TabOpen::AtEnd),
        heard: Vec::new(),
    };
    assert_eq!(
        (
            folder.choose(&host, &offer, mods),
            trash.choose(&host, &offer, mods),
            trash.rejects(),
            strip.choose(&host, &offer, mods)
        ),
        (Some(DropAction::Move), None, true, Some(DropAction::Copy))
    );
    let mut tx = Tx::default();
    let dropped = Dropped::new(offer.clone(), DropData::default(), mods);
    folder.deliver(&mut host, dropped.clone(), &mut tx);
    strip.deliver(&mut host, dropped.clone(), &mut tx);
    assert!(matches!(
        host.heard.as_slice(),
        [
            TabsIntent::DropInto { id: TabId(2), .. },
            TabsIntent::OpenTabs { at: 3, .. }
        ]
    ));
    host.open = Some(TabOpen::AtGap);
    host.heard.clear();
    assert_eq!(trash.choose(&host, &offer, mods), Some(DropAction::Copy));
    trash.deliver(&mut host, dropped, &mut tx);
    assert!(matches!(
        host.heard.as_slice(),
        [TabsIntent::OpenTabs { at: 3, .. }]
    ));

    let widths = [155.0_f32, 74.0];
    assert_eq!(
        (
            drag::target_index(&widths, 0.0, 1, -114.5),
            drag::target_index(&widths, 0.0, 0, 74.0)
        ),
        (0, 1)
    );
    assert_eq!(
        (
            drag::landing_slot(&widths, 0.0, [50.0, 20.0], 0.0),
            drag::landing_slot(&widths, 0.0, [210.0, 20.0], 0.0)
        ),
        (0, 2)
    );
    let press = |s: &mut drag::ReorderState| {
        s.press(drag::PressSpec {
            from: 1,
            grab: [20.0, 10.0],
            widths: widths.to_vec(),
            gap: 0.0,
            tear: None,
        })
    };
    let mut st = drag::ReorderState::default();
    press(&mut st);
    assert!(
        !st.follow(-2.0, 0.0)
            && matches!(st.release(false, true), drag::Release::Click)
            && st.take_swallowed_click()
    );
    press(&mut st);
    assert!(
        st.follow(10.0, 0.0)
            && matches!(st.release(false, true), drag::Release::None)
            && !st.take_swallowed_click()
    );
    press(&mut st);
    assert!(
        st.follow(-114.5, 0.0)
            && matches!(
                st.release(false, false),
                drag::Release::Reorder { from: 1, to: 0 }
            )
    );
    press(&mut st);
    assert!(
        st.follow(-114.5, 0.0)
            && matches!(st.release(true, true), drag::Release::None)
            && !st.take_swallowed_click()
    );
}

#[test]
fn mounted_pointer_actions_drag_cancel_and_tear_out_hand_off() {
    struct TabHost {
        strip: BrowserTabsState,
        look: strata_kit::look::Look,
        intents: Vec<TabsIntent>,
        tear_out: bool,
        controls_pressed: bool,
        close_word: Option<&'static str>,
    }
    fn tab_view(s: &TabHost, cx: &mut rune::Cx<TabHost>) -> rune::El {
        let items = [
            Tab::new(TabId(1), "Applications", IconName::Folder),
            Tab::new(TabId(2), "~", IconName::Home),
        ];
        let d = TabsData::new(&items, Some(TabId(1)));
        let mut b = BrowserTabs::new(
            &d,
            &s.strip,
            |s: &mut TabHost| &mut s.strip,
            |s| &mut s.strip.drag,
        )
        .on_intent(|s, intent, _| s.intents.push(intent));
        if let Some(close) = s.close_word {
            b = b.words(TabWords {
                close,
                ..TabWords::default()
            });
        }
        if s.tear_out {
            let mut layer = Vec::new();
            let controls = rune::row()
                .key("win-controls")
                .size(40.0, 20.0)
                .on_press(|s: &mut TabHost, _: &mut Tx| s.controls_pressed = true);
            let band = b
                .trailing(Some(controls))
                .tear_out(true)
                .build_layered(&s.look, cx, &mut layer);
            rune_kit::root(band, layer)
        } else {
            b.build(&s.look, cx)
        }
    }
    let mount = |tear_out: bool, close_word: Option<&'static str>| {
        let host = TabHost {
            strip: BrowserTabsState::default(),
            look: strata_kit::look::Look::default(),
            intents: Vec::new(),
            tear_out,
            controls_pressed: false,
            close_word,
        };
        let mut rt = rune::Runtime::new(
            host,
            tab_view,
            (600.0, if tear_out { 200.0 } else { 48.0 }),
            rune::Env::default(),
        );
        rt.frame(0.0);
        rt.frame(1.0 / 60.0);
        rt
    };
    let live = |rt: &rune::Runtime<TabHost>, k: &str| {
        rt.elements()
            .into_iter()
            .find(|e| !e.exiting && e.key.as_deref() == Some(k))
            .expect(k)
    };
    let click = |rt: &mut rune::Runtime<TabHost>, x: f32, y: f32| {
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.0);
    };

    // 1. Custom close words + select, close, new tab intents.
    let mut rt = mount(false, Some("Fermer l’onglet"));
    let labels: Vec<_> = rt
        .elements()
        .into_iter()
        .filter(|e| !e.exiting && e.role == "button" && e.label.as_deref() != Some("New tab"))
        .map(|e| e.label.unwrap_or_default())
        .collect();
    assert_eq!(labels, ["Fermer l’onglet", "Fermer l’onglet"]);
    let t2 = live(&rt, "t-tabs-2").visible;
    click(&mut rt, t2[0] + 24.0, t2[1] + t2[3] / 2.0);
    let close2 = rt
        .elements()
        .into_iter()
        .filter(|e| !e.exiting && e.key.as_deref() == Some("close"))
        .nth(1)
        .unwrap()
        .visible;
    click(
        &mut rt,
        close2[0] + close2[2] / 2.0,
        close2[1] + close2[3] / 2.0,
    );
    let nb = live(&rt, "tabs-new").visible;
    click(&mut rt, nb[0] + nb[2] / 2.0, nb[1] + nb[3] / 2.0);
    assert_eq!(
        rt.state.intents,
        [
            TabsIntent::Select {
                id: TabId(2),
                via: Via::Strip
            },
            TabsIntent::Close { id: TabId(2) },
            TabsIntent::New
        ]
    );

    // 2. Cancelled or slop-exceeded drag never swallows subsequent Space activation.
    for (escape, dx) in [(true, 10.0_f32), (false, 0.0)] {
        let mut rt = mount(false, None);
        let t1 = live(&rt, "t-tabs-1").visible;
        let (x, y) = (t1[0] + 24.0, t1[1] + t1[3] / 2.0);
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        rt.pointer_move(x + 12.0, y);
        if escape {
            rt.key(KeyEvent {
                key: Key::Escape,
                mods: Mods::default(),
            });
        } else {
            rt.pointer_move(x + dx, y);
        }
        rt.pointer_up(x + dx, y);
        rt.frame(0.0);
        assert!(rt.state.intents.is_empty());
        rt.update(|_, tx| tx.focus("t-tabs-2", true));
        rt.frame(0.0);
        rt.key(KeyEvent {
            key: Key::Text(" ".into()),
            mods: Mods::default(),
        });
        rt.frame(0.0);
        assert_eq!(
            rt.state.intents,
            [TabsIntent::Select {
                id: TabId(2),
                via: Via::Strip
            }]
        );
    }

    // The trailing controls and tear-out gesture still work after a live layout switch.
    let mut rt = mount(true, None);
    let _ = live(&rt, "hairline");
    rt.update(|s, _| {
        strata_kit::overrides::Overrides::parse(r#"layout = "floating""#).apply(&mut s.look);
    });
    rt.frame(0.0);
    rt.frame(1.0 / 60.0);
    assert!(
        !rt.elements()
            .iter()
            .any(|e| !e.exiting && e.key.as_deref() == Some("hairline"))
    );
    let [x, y, w, h] = live(&rt, "win-controls").visible;
    click(&mut rt, x + w / 2.0, y + h / 2.0);
    assert!(rt.state.controls_pressed);

    let t2 = live(&rt, "t-tabs-2").visible;
    let (x, y) = (t2[0] + 24.0, t2[1] + t2[3] / 2.0);
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.pointer_move(x, y + 50.0);
    rt.frame(0.0);
    rt.frame(1.0 / 60.0);
    let has = |rt: &rune::Runtime<TabHost>, k: &str| {
        rt.elements()
            .iter()
            .any(|e| !e.exiting && e.key.as_deref() == Some(k))
    };
    assert!(
        has(&rt, "tabs-ghost") && has(&rt, "tabs-anchor") && live(&rt, "t-tabs-2").opacity < 0.01
    );
    rt.update(|s, _| s.strip.hand_off());
    rt.frame(0.0);
    rt.frame(1.0 / 60.0);
    assert!(!has(&rt, "tabs-ghost") && live(&rt, "t-tabs-2").opacity < 0.01);
}
