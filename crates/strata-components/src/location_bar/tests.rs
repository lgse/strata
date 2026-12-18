// SPDX-License-Identifier: MIT

use rune::{Key, KeyEvent, Mods, PhysicalInput, PointerButton, Tx};

use super::*;
use crate::contract::dnd::DropHover;

fn query(p: &Polled) -> CompletionQuery {
    p.intents
        .iter()
        .find_map(|i| match i {
            LocationIntent::Complete(q) => Some(q.clone()),
            _ => None,
        })
        .expect("query")
}

fn two() -> Vec<Candidate> {
    vec![
        Candidate::new("Desktop/", "~/Desktop/"),
        Candidate::new("Documents/", "~/Documents/"),
    ]
}

#[test]
fn state_machine_completions_copy_feedback_and_spring_timers() {
    assert_eq!(elide_middle("short", CRUMB_CHARS), "short");
    assert_eq!(
        elide_middle(
            "a-rather-long-folder-name-to-shorten-in-the-middle",
            CRUMB_CHARS
        ),
        "a-rather-long-f…en-in-the-middle"
    );
    assert_eq!(
        elide_middle(&"é".repeat(40), CRUMB_CHARS).chars().count(),
        CRUMB_CHARS
    );

    let mut s = LocationBarState::new();
    let p = s.begin_edit("~/Projects");
    assert!(
        s.editing()
            && s.edit.focused
            && s.edit.range() == (0, 10)
            && query(&p).text == "~/Projects"
    );
    s.edit.replace_text("~/Mu");
    let p2 = s.begin_edit("~/Projects");
    assert_eq!(
        (
            s.edit.text.as_str(),
            s.edit.range(),
            query(&p2).text.as_str()
        ),
        ("~/Mu", (0, 4), "~/Mu")
    );
    assert_eq!(
        s.cancel().intents,
        [LocationIntent::CancelCompletion, LocationIntent::Cancelled]
    );

    let _ = s.begin_edit("~");
    assert_eq!(
        s.submit("/tmp".into()).intents,
        [
            LocationIntent::CancelCompletion,
            LocationIntent::Submit {
                text: "/tmp".into()
            }
        ]
    );

    // Blur cancels only after focus was observed on a tick.
    let mut tx = Tx::default();
    let _ = s.begin_edit("~");
    s.edit.focused = false;
    assert!(s.tick(0.0, &mut tx).intents.is_empty());
    s.edit.focused = true;
    let _ = s.tick(0.1, &mut tx);
    s.edit.focused = false;
    assert!(
        s.tick(0.2, &mut tx)
            .intents
            .contains(&LocationIntent::Cancelled)
            && !s.editing()
    );

    // Stale/closed completions dropped; choose submits even while keys wait; navigated yields only when unfocused.
    let first = query(&s.begin_edit("~"));
    s.edit.replace_text("~/D");
    let second = query(&s.edited());
    assert!(!s.deliver(Completions::new(first.generation, two())).changed && !s.suggestions_open());
    assert!(
        s.deliver(Completions::new(second.generation, two()))
            .changed
            && s.suggestions_open()
    );
    s.edit.replace_text("~/Do");
    let _ = s.edited();
    let _ = s.command(crate::suggestions::Command::Complete);
    assert!(s.choose(1).intents.contains(&LocationIntent::Submit {
        text: "~/Documents/".into()
    }));
    let third = query(&s.begin_edit("~"));
    let _ = s.cancel();
    let _ = s.deliver(Completions::new(third.generation, two()));
    assert!(!s.suggestions_open());

    let _ = s.begin_edit("~");
    s.edit.replace_text("~/Mu");
    let _ = s.navigated();
    assert!(s.editing());
    s.edit.focused = false;
    let _ = s.navigated();
    assert!(!s.editing());

    // Copy feedback expires after COPIED_FOR and restarts on second press.
    s.show_copied(10.0);
    let _ = s.tick(10.0, &mut tx);
    let _ = s.tick(11.5, &mut tx);
    assert!(s.copied());
    s.show_copied(11.5);
    let _ = s.tick(11.5, &mut tx);
    assert!(s.tick(11.5 + COPIED_FOR, &mut tx).changed && !s.copied());

    // Drop hover matching and spring-load timers (rest, leave, switch, disabled, zero-clock).
    s.set_drop_hover(2, DropHover::Accepting);
    s.set_drop_hover(1, DropHover::Left);
    assert_eq!(s.drop_hover(), Some((2, DropHover::Accepting)));
    s.set_drop_hover(2, DropHover::Left);
    assert_eq!(s.drop_hover(), None);

    let open = [LocationIntent::Open {
        id: "/home/demo".into(),
        via: Via::Spring,
    }];
    s.drag_over(
        1,
        "/home/demo",
        DropHover::Accepting,
        Some(SPRING_DELAY),
        1.0,
    );
    assert!(s.tick(1.0, &mut tx).intents.is_empty());
    s.drag_over(
        1,
        "/home/demo",
        DropHover::Accepting,
        Some(SPRING_DELAY),
        1.5,
    );
    assert!(s.tick(1.5, &mut tx).intents.is_empty());
    assert_eq!(s.tick(1.0 + SPRING_DELAY, &mut tx).intents, open);
    assert!(s.tick(3.0, &mut tx).intents.is_empty());

    s.drag_over(
        1,
        "/home/demo",
        DropHover::Accepting,
        Some(SPRING_DELAY),
        4.0,
    );
    let _ = s.tick(4.0, &mut tx);
    s.drag_over(1, "/home/demo", DropHover::Left, Some(SPRING_DELAY), 4.5);
    assert!(s.tick(4.0 + SPRING_DELAY, &mut tx).intents.is_empty());

    s.drag_over(
        1,
        "/home/demo",
        DropHover::Accepting,
        Some(SPRING_DELAY),
        5.0,
    );
    let _ = s.tick(5.0, &mut tx);
    s.drag_over(0, "/", DropHover::Accepting, Some(SPRING_DELAY), 5.5);
    assert!(s.tick(5.0 + SPRING_DELAY, &mut tx).intents.is_empty());
    s.drag_over(0, "/", DropHover::Left, Some(SPRING_DELAY), 5.9);

    s.drag_over(1, "/home/demo", DropHover::Accepting, None, 6.0);
    let _ = s.tick(6.0, &mut tx);
    assert!(s.tick(7.0, &mut tx).intents.is_empty());

    s.drag_over(
        1,
        "/home/demo",
        DropHover::Accepting,
        Some(SPRING_DELAY),
        0.0,
    );
    assert!(s.tick(2.5, &mut tx).intents.is_empty());
    assert_eq!(s.tick(2.5 + SPRING_DELAY, &mut tx).intents, open);
}

struct CrumbHost {
    look: strata_kit::look::Look,
    trail: Trail,
    state: LocationBarState,
    open_in_new: bool,
    with_scroller: bool,
    intents: Vec<LocationIntent>,
    secondary_hits: u32,
    views: std::cell::Cell<u32>,
}

fn crumb_view(h: &CrumbHost, cx: &mut rune::Cx<CrumbHost>) -> rune::El {
    h.views.set(h.views.get() + 1);
    let mut layer = Vec::new();
    let bar = LocationBar::new(
        "loc",
        &h.look,
        &h.trail,
        &h.state,
        |h: &mut CrumbHost| &mut h.state,
        |h: &mut CrumbHost, intent, _| h.intents.push(intent),
    )
    .open_in_new(h.open_in_new)
    .build(cx, &mut layer);
    if !h.with_scroller {
        return rune_kit::root(bar, layer);
    }
    let mut list = rune::col().w_full();
    for i in 0..30 {
        list = list.child(rune::el().key(format!("row-{i}")).w_full().h(28.0));
    }
    let scroller = rune::col()
        .key("below-scroll")
        .w_full()
        .h(140.0)
        .scroll(rune::ScrollSpec {
            stick_bottom: false,
        })
        .on_secondary_press(|h: &mut CrumbHost, _, _| h.secondary_hits += 1)
        .child(list);
    rune_kit::root(
        rune::col().w_full().h_full().child(bar).child(scroller),
        layer,
    )
}

fn short_trail() -> Trail {
    Trail::new(
        vec![
            Crumb::new("0", "~"),
            Crumb::new("1", "Projects"),
            Crumb::new("2", "strata"),
        ],
        "~/Projects/strata",
    )
}

fn deep_trail(levels: usize) -> Trail {
    let mut crumbs = vec![Crumb::new("0", "~")];
    let mut path = String::from("~");
    for i in 1..=levels {
        let ch = char::from(b'a' + ((i - 1) % 26) as u8);
        let name = format!("lvl_{i:02}_{}", ch.to_string().repeat(18));
        path.push('/');
        path.push_str(&name);
        crumbs.push(Crumb::new(i.to_string(), name));
    }
    Trail::new(crumbs, path)
}

fn mount(
    trail: Trail,
    size: (f32, f32),
    open_in_new: bool,
    anim: bool,
    scroller: bool,
) -> rune::Runtime<CrumbHost> {
    let mut look = strata_kit::look::Look::default();
    look.animations = anim;
    let host = CrumbHost {
        look,
        trail,
        state: LocationBarState::new(),
        open_in_new,
        with_scroller: scroller,
        intents: Vec::new(),
        secondary_hits: 0,
        views: std::cell::Cell::new(0),
    };
    let mut rt = rune::Runtime::new(host, crumb_view, size, rune::Env::default());
    frames(&mut rt, 4);
    rt
}

fn el(rt: &rune::Runtime<CrumbHost>, key: &str) -> rune::ElementInfo {
    rt.elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some(key))
        .expect(key)
}

fn center(rt: &rune::Runtime<CrumbHost>, key: &str) -> (f32, f32) {
    let e = el(rt, key);
    (
        e.visible[0] + e.visible[2] / 2.0,
        e.visible[1] + e.visible[3] / 2.0,
    )
}

fn frames(rt: &mut rune::Runtime<CrumbHost>, n: usize) {
    for _ in 0..n {
        rt.frame(1.0 / 60.0);
    }
}

fn resize(rt: &mut rune::Runtime<CrumbHost>, w: f32) {
    rt.set_viewport((w, 48.0), 1.0);
    frames(rt, 4);
}

fn assert_current_visible(rt: &rune::Runtime<CrumbHost>) {
    let (strip, cur) = (el(rt, "loc-crumbs"), el(rt, "loc-current"));
    assert!(
        cur.visible[2] > 0.0
            && cur.rect[0] >= strip.rect[0] - 1.0
            && cur.rect[0] + cur.rect[2] <= strip.rect[0] + strip.rect[2] + 1.0
    );
}

#[test]
fn empty_space_click_edits_drag_cancels_and_outside_press_dismisses() {
    let mut rt = mount(short_trail(), (500.0, 220.0), true, false, false);
    rt.check_live_only(false);
    let (x, y) = center(&rt, "loc-crumbs-space");
    rt.pointer_move(x, y);
    frames(&mut rt, 1);
    let views = rt.state.views.get();
    for dx in 1..=4 {
        rt.pointer_move(x + dx as f32, y);
        frames(&mut rt, 1);
    }
    assert_eq!(
        rt.state.views.get(),
        views,
        "pointer motion over the bar rebuilds nothing"
    );
    rt.pointer_down(x, y);
    frames(&mut rt, 1);
    assert!(rt.state.state.editing());
    rt.pointer_move(x + 4.0, y + 2.0);
    frames(&mut rt, 1);
    rt.pointer_up(x + 4.0, y + 2.0);
    frames(&mut rt, 1);
    assert!(
        rt.state.state.editing(),
        "sub-threshold click slip keeps the edit"
    );

    rt.pointer_down(250.0, 200.0);
    frames(&mut rt, 1);
    rt.pointer_up(250.0, 200.0);
    frames(&mut rt, 1);
    assert!(
        !rt.state.state.editing() && rt.state.intents.contains(&LocationIntent::Cancelled),
        "an outside primary press cancels like Escape"
    );

    let mut rt = mount(short_trail(), (500.0, 220.0), true, false, false);
    let (x, y) = center(&rt, "loc-crumbs-space");
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    frames(&mut rt, 1);
    assert!(rt.state.state.editing());
    rt.pointer_move(x + 12.0, y);
    assert_eq!(
        rt.take_titlebar_action(),
        Some(rune::TitlebarAction::Drag),
        "the same gesture still becomes the window drag"
    );
    frames(&mut rt, 1);
    rt.pointer_up(x + 12.0, y);
    frames(&mut rt, 1);
    assert!(
        !rt.state.state.editing(),
        "the optimistic edit leaves with the drag"
    );
}

#[test]
fn completion_popup_clicks_submit_instead_of_dismissing_as_outside() {
    let mut rt = mount(short_trail(), (500.0, 220.0), true, false, false);
    rt.update(|h, _| {
        let q = query(&h.state.begin_edit("~/D"));
        let _ = h.state.deliver(Completions::new(q.generation, two()));
    });
    frames(&mut rt, 2);
    assert!(rt.state.state.suggestions_open());
    let (x, y) = center(&rt, "loc-option-1");
    rt.pointer_down(x, y);
    frames(&mut rt, 1);
    rt.pointer_up(x, y);
    frames(&mut rt, 1);
    assert!(
        rt.state.intents.contains(&LocationIntent::Submit {
            text: "~/Documents/".into()
        }),
        "popup row click submits; intents: {:?}",
        rt.state.intents
    );
}

#[test]
fn mounted_middle_press_copy_reveal_overflow_pinning_and_ancestor_menu() {
    // 1. Middle-click & Ctrl+middle-click intents; disabled emits nothing.
    let mut rt = mount(short_trail(), (500.0, 48.0), true, true, false);
    let (x, y) = center(&rt, "loc-crumb-1");
    rt.pointer_move(x, y);
    rt.button_down(x, y, PointerButton::Middle);
    rt.button_up(x, y, PointerButton::Middle);
    frames(&mut rt, 1);
    rt.physical_input(PhysicalInput::Modifiers(Mods {
        ctrl: true,
        ..Mods::default()
    }));
    rt.button_down(x, y, PointerButton::Middle);
    rt.button_up(x, y, PointerButton::Middle);
    frames(&mut rt, 1);
    assert_eq!(
        rt.state.intents,
        [
            LocationIntent::OpenInNewTab { id: "1".into() },
            LocationIntent::OpenInNewWindow { id: "1".into() }
        ]
    );
    let mut dis = mount(short_trail(), (500.0, 48.0), false, true, false);
    dis.pointer_move(x, y);
    dis.button_down(x, y, PointerButton::Middle);
    dis.button_up(x, y, PointerButton::Middle);
    frames(&mut dis, 1);
    assert!(dis.state.intents.is_empty());

    // 2. Copy path button reveals on hover/focus/copied without flicker and resets after COPIED_FOR.
    let copy = el(&rt, "loc-copy");
    assert!(
        copy.opacity == 0.0
            && copy.focusable
            && rt.accessibility_json().to_string().contains("Copy path")
    );
    let (cx, cy) = center(&rt, "loc-current");
    rt.pointer_move(cx, cy);
    frames(&mut rt, 16);
    assert!((el(&rt, "loc-copy").opacity - 1.0).abs() < 1e-3);
    let (bx, by) = center(&rt, "loc-copy");
    rt.pointer_move(bx, by);
    for _ in 0..8 {
        frames(&mut rt, 1);
        assert!((el(&rt, "loc-copy").opacity - 1.0).abs() < 1e-3);
    }
    let (ax, ay) = center(&rt, "loc-crumb-0");
    rt.pointer_move(ax, ay);
    frames(&mut rt, 16);
    assert!(el(&rt, "loc-copy").opacity < 1e-3);

    let mut rt = mount(short_trail(), (500.0, 48.0), true, false, false);
    let tab = KeyEvent {
        key: Key::Tab,
        mods: Mods::default(),
    };
    for _ in 0..8 {
        rt.key(tab.clone());
        frames(&mut rt, 1);
        if el(&rt, "loc-copy").focused {
            break;
        }
    }
    assert!(el(&rt, "loc-copy").focused && el(&rt, "loc-copy").opacity == 1.0);
    rt.key(tab);
    frames(&mut rt, 1);
    assert!(!el(&rt, "loc-copy").focused && el(&rt, "loc-copy").opacity == 0.0);

    let (bx, by) = center(&rt, "loc-copy");
    rt.pointer_move(bx, by);
    rt.pointer_down(bx, by);
    rt.pointer_up(bx, by);
    frames(&mut rt, 1);
    let (ax, ay) = center(&rt, "loc-crumb-0");
    rt.pointer_move(ax, ay);
    frames(&mut rt, 1);
    assert_eq!(
        (
            rt.state.intents.as_slice(),
            el(&rt, "loc-copy").label.as_deref(),
            el(&rt, "loc-copy").opacity
        ),
        (
            [LocationIntent::CopyPath].as_slice(),
            Some("Path copied"),
            1.0
        )
    );
    rt.update(|h, tx| {
        let _ = h.state.tick(tx.clock() + COPIED_FOR + 0.1, tx);
    });
    frames(&mut rt, 1);
    assert_eq!(
        (
            el(&rt, "loc-copy").label.as_deref(),
            el(&rt, "loc-copy").opacity
        ),
        (Some("Copy path"), 0.0)
    );

    // 3. Overflow end-pinning across resizes, manual scroll preservation, and repinning on wheel/edit-exit/nav.
    let mut rt = mount(deep_trail(3), (1200.0, 48.0), true, false, false);
    assert_eq!(rt.state.state.feed.get().max[0], 0.0);
    resize(&mut rt, 280.0);
    assert!(rt.state.state.feed.get().max[0] > 0.0);
    assert_current_visible(&rt);

    let mut rt = mount(deep_trail(10), (1200.0, 48.0), true, false, false);
    for w in [600.0, 420.0, 1000.0] {
        resize(&mut rt, w);
        assert_current_visible(&rt);
    }
    let (sx, sy) = center(&rt, "loc-crumbs");
    rt.wheel_xy(sx, sy, 0.0, 240.0);
    frames(&mut rt, 4);
    let scrolled = rt.state.state.feed.get();
    assert!(scrolled.offset[0] < scrolled.max[0] - 100.0);
    resize(&mut rt, 600.0);
    assert!((rt.state.state.feed.get().offset[0] - scrolled.offset[0]).abs() <= 1.0);
    let (sx, sy) = center(&rt, "loc-crumbs");
    rt.wheel_xy(sx, sy, -(rt.state.state.feed.get().max[0] + 200.0), 0.0);
    frames(&mut rt, 4);
    resize(&mut rt, 420.0);
    assert_current_visible(&rt);

    let (sx, sy) = center(&rt, "loc-crumbs");
    rt.wheel_xy(sx, sy, 240.0, 0.0);
    frames(&mut rt, 4);
    rt.update(|h, _| {
        let _ = h.state.begin_edit(&h.trail.text);
    });
    frames(&mut rt, 1);
    rt.update(|h, _| {
        let _ = h.state.cancel();
    });
    frames(&mut rt, 4);
    resize(&mut rt, 360.0);
    assert_current_visible(&rt);

    let (sx, sy) = center(&rt, "loc-crumbs");
    rt.wheel_xy(sx, sy, 240.0, 0.0);
    frames(&mut rt, 4);
    rt.update(|h, _| {
        h.trail = deep_trail(9);
        let _ = h.state.navigated();
    });
    frames(&mut rt, 4);
    resize(&mut rt, 320.0);
    assert_current_visible(&rt);

    // 4. Ancestor menu dismisses on outside wheel (scrolling list) and reposts secondary click.
    let mut rt = mount(deep_trail(3), (480.0, 220.0), true, false, true);
    let before_y = el(&rt, "row-0").rect[1];
    let sr = el(&rt, "below-scroll").rect;
    let (sx, sy) = (sr[0] + 400.0, sr[1] + 100.0);
    rt.update(|h, _| h.state.open_menu(10.0, 10.0));
    frames(&mut rt, 1);
    rt.wheel_xy(sx, sy, 0.0, -120.0);
    frames(&mut rt, 4);
    assert!(rt.state.state.menu().is_none() && el(&rt, "row-0").rect[1] < before_y);

    rt.update(|h, _| h.state.open_menu(10.0, 10.0));
    frames(&mut rt, 1);
    rt.secondary_down(sx, sy);
    frames(&mut rt, 1);
    rt.secondary_up(sx, sy);
    frames(&mut rt, 1);
    assert!(rt.state.state.menu().is_none() && rt.state.secondary_hits == 1);
}

#[test]
fn overflowing_breadcrumbs_stay_unclipped_quiet_at_rest_and_interactive() {
    let trail = Trail::new(
        vec![
            Crumb::new("/", "/").joins_next(true),
            Crumb::new("/tmp", "tmp"),
            Crumb::new(
                "/tmp/strata-rune-fixture-nwAe8v",
                "strata-rune-fixture-nwAe8v",
            ),
        ],
        "/tmp/strata-rune-fixture-nwAe8v",
    );
    for (text_size, width, height) in [(48_u16, 472.0_f32, 97.0_f32), (14, 195.0, 36.0)] {
        let mut look =
            strata_kit::look::Look::fallback(false).with_params(&strata_kit::look::LookParams {
                text_size,
                ..Default::default()
            });
        look.animations = false;
        look.slots.scroll.hover_width = Some(8.0);
        let host = CrumbHost {
            look,
            trail: trail.clone(),
            state: LocationBarState::new(),
            open_in_new: true,
            with_scroller: false,
            intents: Vec::new(),
            secondary_hits: 0,
            views: std::cell::Cell::new(0),
        };
        let mut rt = rune::Runtime::new(host, crumb_view, (width, height), rune::Env::default());
        frames(&mut rt, 6);

        // Initial programmatic end-pin does not flash the overlay scrollbar and keeps the
        // current crumb and Copy path button reachable inside the strip.
        assert_eq!(el(&rt, "loc-crumbs-bar").opacity, 0.0);
        assert_current_visible(&rt);
        let copy = el(&rt, "loc-copy");
        assert!(copy.visible[2] > 0.0);

        // Clicking Copy path routes CopyPath even in tight overflowing headers.
        let (bx, by) = center(&rt, "loc-copy");
        rt.pointer_move(bx, by);
        rt.pointer_down(bx, by);
        rt.pointer_up(bx, by);
        frames(&mut rt, 1);
        assert_eq!(rt.state.intents, [LocationIntent::CopyPath]);

        // Vertical wheel scrolling reveals the overlay bar and moves left into ancestors.
        let before = rt.state.state.feed.get().offset[0];
        let (sx, sy) = center(&rt, "loc-crumbs");
        rt.wheel_xy(sx, sy, 0.0, 120.0);
        frames(&mut rt, 4);
        assert!(rt.state.state.feed.get().offset[0] < before);
        assert!(el(&rt, "loc-crumbs-bar").opacity > 0.0);
    }
}

mod perf;
