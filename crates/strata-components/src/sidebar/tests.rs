// SPDX-License-Identifier: MIT

use std::borrow::Cow;
use std::rc::Rc;

use strata_kit::icons::IconName;

use super::build::gap_at;
use super::*;
use crate::contract::dnd::{DropAction, DropActions, DropHover, DropOffer, URI_LIST};

fn offer(actions: DropActions, local: bool, serial: u64) -> DropOffer {
    let mimes: Rc<[Cow<'static, str>]> = Rc::from([Cow::Borrowed(URI_LIST)]);
    DropOffer::new(mimes, actions).local(local).serial(serial)
}

#[test]
fn the_toggle_steps_full_rail_hidden_full_and_names_the_next_step() {
    let mut w = Width::default();
    let mut seen = Vec::new();
    for _ in 0..3 {
        seen.push((w.shown(), w.next_label()));
        w.advance();
    }
    assert_eq!(
        seen,
        [
            (Step::Full, "Compact sidebar"),
            (Step::Rail, "Hide sidebar"),
            (Step::Hidden, "Show sidebar"),
        ]
    );
    assert_eq!(w.shown(), Step::Full);
}

// browser/sidebar/rail: "A rail chosen with the toggle stays when the window widens".
#[test]
fn a_chosen_rail_ignores_the_fit_rule() {
    let mut w = Width::default();
    w.advance();
    w.set_auto_rail(true);
    w.set_auto_rail(false);
    assert_eq!(w.shown(), Step::Rail);
}

#[test]
fn choosing_the_rail_over_an_automatic_rail_keeps_it_when_room_returns() {
    let mut w = Width::default();
    w.set_auto_rail(true);
    assert_eq!(w.shown(), Step::Rail);
    w.choose(Step::Rail);
    w.set_auto_rail(false);
    assert_eq!(w.shown(), Step::Rail);
}

#[test]
fn stepping_from_hidden_shows_the_full_sidebar_until_the_fit_rule_next_rails_it() {
    let mut w = Width::default();
    w.set_auto_rail(true);
    w.advance();
    assert_eq!(w.shown(), Step::Hidden);
    w.advance();
    assert_eq!(w.shown(), Step::Full, "full, though the rule had railed it");
    w.set_auto_rail(true);
    assert_eq!(w.shown(), Step::Rail);
    assert_eq!(w.chosen(), Step::Full, "an automatic rail isn't a choice");
}

#[test]
fn a_hidden_sidebar_ignores_the_fit_rule() {
    let mut w = Width::default().with_step(Step::Hidden);
    w.set_auto_rail(true);
    assert_eq!(w.shown(), Step::Hidden);
    assert!(!w.auto_rail());
}

#[test]
fn the_full_width_comes_back_at_least_at_the_minimum() {
    let mut w = Width::new(40.0);
    assert_eq!(w.full_width(), MIN_WIDTH);
    w.pane.set_width(260.0);
    w.advance();
    w.advance();
    w.advance();
    assert_eq!(
        w.full_width(),
        260.0,
        "the rail and hidden steps keep the width"
    );
}

#[test]
fn gaps_take_copies_and_local_moves_but_refuse_a_foreign_move_only_drag() {
    let both = DropActions::COPY | DropActions::MOVE;
    let unchecked = PinVerdict::Unchecked;
    assert_eq!(
        pin_action(&offer(both, true, 1), unchecked),
        Some(DropAction::Copy)
    );
    assert_eq!(
        pin_action(&offer(DropActions::MOVE, true, 1), unchecked),
        Some(DropAction::Move),
        "a local move pins, and Strata's sources never delete"
    );
    assert_eq!(
        pin_action(&offer(DropActions::COPY, false, 1), unchecked),
        Some(DropAction::Copy)
    );
    assert_eq!(
        pin_action(&offer(DropActions::MOVE, false, 1), unchecked),
        None
    );
    assert_eq!(
        pin_action(&offer(DropActions::LINK, false, 1), unchecked),
        None
    );
}

#[test]
fn a_refused_drag_shows_no_line_and_is_refused() {
    let check = PinCheck {
        local: PinVerdict::Refused,
        ..PinCheck::default()
    };
    let o = offer(DropActions::COPY, true, 3);
    assert!(!check.shows(check.verdict(&o)));
    assert_eq!(pin_action(&o, check.verdict(&o)), None);
}

#[test]
fn under_wait_a_foreign_drag_shows_the_line_only_once_confirmed() {
    let mut check = PinCheck {
        unchecked: Unchecked::Wait,
        ..PinCheck::default()
    };
    let o = offer(DropActions::COPY, false, 7);
    assert!(!check.shows(check.verdict(&o)), "unchecked");
    check.foreign = Some((7, PinVerdict::Checking));
    assert!(!check.shows(check.verdict(&o)), "checking");
    check.foreign = Some((6, PinVerdict::Folders));
    assert!(!check.shows(check.verdict(&o)), "another drag's verdict");
    check.foreign = Some((7, PinVerdict::Folders));
    assert!(check.shows(check.verdict(&o)));
}

#[test]
fn the_gaps_read_the_verdict_on_the_drag_over_them() {
    let mut s = SidebarState::default();
    s.pin_check.foreign = Some((9, PinVerdict::Refused));
    s.pin_check.local = PinVerdict::Folders;
    s.note_drag(&offer(DropActions::COPY, false, 9));
    assert_eq!(s.gap_verdict(), PinVerdict::Refused);
    s.note_drag(&offer(DropActions::COPY, true, 10));
    assert_eq!(s.gap_verdict(), PinVerdict::Folders);
}

// browser/sidebar: "Only one sidebar drop site shows an indicator at a time".
#[test]
fn one_site_holds_the_indicator_and_a_late_leave_never_clears_another() {
    let mut s = SidebarState::default();
    let row = DropSite::Item(ItemId::Pin("a".into()));
    s.set_drop_hover(row.clone(), DropHover::Accepting);
    s.set_drop_hover(DropSite::Gap(1), DropHover::Accepting);
    s.set_drop_hover(row, DropHover::Left);
    assert_eq!(
        s.drop_over(),
        Some(&(DropSite::Gap(1), DropHover::Accepting))
    );
    s.set_drop_hover(DropSite::Gap(1), DropHover::Left);
    assert!(!s.dragging());
}

#[test]
fn a_gap_names_the_pins_on_either_side() {
    let pins = [Pin::new("a", "A"), Pin::new("b", "B")];
    let ids = |g: Gap| (g.index, g.before, g.after);
    assert_eq!(ids(gap_at(&pins, 0)), (0, None, Some("a".into())));
    assert_eq!(
        ids(gap_at(&pins, 1)),
        (1, Some("a".into()), Some("b".into()))
    );
    assert_eq!(ids(gap_at(&pins, 2)), (2, Some("b".into()), None));
    assert_eq!(ids(gap_at(&[], 0)), (0, None, None));
}

fn dev(id: &str) -> Device {
    Device::new(id, id, IconName::Drive, "/")
}

fn gap_zone(check: PinCheck, verdict: PinVerdict) -> crate::contract::dnd::DropZone<SidebarState> {
    let emit: Emit<SidebarState> = Rc::new(|_, _, _| {});
    super::drops::gap(
        |s: &mut SidebarState| s,
        &emit,
        gap_at(&[], 0),
        verdict,
        &check,
    )
}

#[test]
fn under_wait_a_gap_refuses_a_drop_the_host_hasnt_confirmed() {
    let state = SidebarState::default();
    let o = offer(DropActions::COPY, false, 4);
    let mods = rune::Mods::default();
    let wait = PinCheck {
        unchecked: Unchecked::Wait,
        ..PinCheck::default()
    };
    for v in [
        PinVerdict::Unchecked,
        PinVerdict::Checking,
        PinVerdict::Refused,
    ] {
        assert_eq!(
            gap_zone(wait.clone(), v).choose(&state, &o, mods),
            None,
            "{v:?}"
        );
    }
    assert_eq!(
        gap_zone(wait, PinVerdict::Folders).choose(&state, &o, mods),
        Some(DropAction::Copy)
    );
    let accept = PinCheck::default();
    for v in [PinVerdict::Unchecked, PinVerdict::Checking] {
        assert_eq!(
            gap_zone(accept.clone(), v).choose(&state, &o, mods),
            Some(DropAction::Copy),
            "{v:?}"
        );
    }
    assert_eq!(
        gap_zone(accept, PinVerdict::Refused).choose(&state, &o, mods),
        None
    );
}

struct MountedHost {
    sidebar: SidebarState,
    look: strata_kit::look::Look,
    places: Vec<Place>,
    pins: Vec<Pin>,
    devices: Vec<Device>,
    intents: Vec<SidebarIntent>,
}

fn mounted_view(h: &MountedHost, _: &mut rune::Cx<MountedHost>) -> rune::El {
    let data = SidebarData {
        places: &h.places,
        pins: &h.pins,
        devices: &h.devices,
        labels: SidebarLabels {
            pinned: "PINNED",
            devices: "DEVICES",
            rows: |n| format!("{n} items"),
            ..SidebarLabels::default()
        },
        ..SidebarData::default()
    };
    PlacesSidebar::new(&h.sidebar, |h: &mut MountedHost| &mut h.sidebar, data)
        .on_intent(|h, intent, _| h.intents.push(intent))
        .build(&h.look)
}

fn mount_sidebar() -> rune::Runtime<MountedHost> {
    let look = strata_kit::look::Look::default();
    let host = MountedHost {
        sidebar: SidebarState::new(&look),
        look,
        places: vec![Place::folder("home", "Home", IconName::Home)],
        pins: vec![Pin::new("docs", "Docs")],
        devices: vec![
            dev("mounted").mounted(true),
            dev("unmounted").mounted(false),
        ],
        intents: Vec::new(),
    };
    let mut rt = rune::Runtime::new(host, mounted_view, (260.0, 500.0), rune::Env::default());
    rt.frame(0.0);
    rt.frame(1.0 / 60.0);
    rt
}

fn element_center<S: 'static>(rt: &rune::Runtime<S>, key: &str) -> (f32, f32) {
    let e = rt
        .elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some(key))
        .expect(key);
    (
        e.visible[0] + e.visible[2] / 2.0,
        e.visible[1] + e.visible[3] / 2.0,
    )
}

#[test]
fn row_press_middle_click_and_keyboard_activation_route_cleanly() {
    use rune::{Key, KeyEvent, Mods, PointerButton};

    let mut rt = mount_sidebar();
    let (hx, hy) = element_center(&rt, "places-place-home");
    rt.pointer_move(hx, hy);
    rt.pointer_down(hx, hy);
    rt.pointer_up(hx, hy);
    rt.frame(1.0 / 60.0);
    rt.button_down(hx, hy, PointerButton::Middle);
    rt.button_up(hx, hy, PointerButton::Middle);
    rt.frame(1.0 / 60.0);

    let (ux, uy) = element_center(&rt, "places-device-unmounted");
    rt.pointer_move(ux, uy);
    rt.button_down(ux, uy, PointerButton::Middle);
    rt.button_up(ux, uy, PointerButton::Middle);
    rt.frame(1.0 / 60.0);

    let home = ItemId::Place("home".into());
    rt.update(|_, tx| tx.focus("places-place-home", true));
    rt.frame(1.0 / 60.0);
    for key in [Key::Enter, Key::Text(" ".into())] {
        rt.key(KeyEvent {
            key,
            mods: Mods::default(),
        });
        rt.frame(1.0 / 60.0);
    }
    rt.update(|_, tx| tx.focus("places-heading-pinned", true));
    rt.frame(1.0 / 60.0);
    rt.key(KeyEvent {
        key: Key::Enter,
        mods: Mods::default(),
    });
    rt.frame(1.0 / 60.0);

    assert_eq!(
        rt.state.intents,
        [
            SidebarIntent::Open {
                item: home.clone(),
                via: Via::Pointer,
            },
            SidebarIntent::OpenInNewTab { item: home.clone() },
            SidebarIntent::Open {
                item: home.clone(),
                via: Via::Keyboard,
            },
            SidebarIntent::Open {
                item: home,
                via: Via::Keyboard,
            },
            SidebarIntent::SectionToggled {
                section: Section::Pinned,
                collapsed: true,
            },
        ]
    );
}

#[test]
fn row_drag_outside_sidebar_reports_start_move_and_outside_release() {
    let look = strata_kit::look::Look::default();
    let host = MountedHost {
        sidebar: SidebarState::new(&look),
        look,
        places: vec![Place::folder("home", "Home", IconName::Home)],
        pins: vec![Pin::new("docs", "Docs")],
        devices: Vec::new(),
        intents: Vec::new(),
    };
    let mut rt = rune::Runtime::new(
        host,
        |h: &MountedHost, _: &mut rune::Cx<MountedHost>| {
            let data = SidebarData {
                places: &h.places,
                pins: &h.pins,
                devices: &h.devices,
                labels: SidebarLabels {
                    pinned: "PINNED",
                    devices: "DEVICES",
                    rows: |n| format!("{n} items"),
                    ..SidebarLabels::default()
                },
                ..SidebarData::default()
            };
            PlacesSidebar::new(&h.sidebar, |h: &mut MountedHost| &mut h.sidebar, data)
                .reorder(true)
                .on_intent(|h, intent, _| h.intents.push(intent))
                .build(&h.look)
        },
        (260.0, 500.0),
        rune::Env::default(),
    );
    rt.frame(0.0);
    rt.frame(1.0 / 60.0);
    let (hx, hy) = element_center(&rt, "places-place-home");
    rt.pointer_move(hx, hy);
    rt.pointer_down(hx, hy);
    rt.pointer_move(hx + 24.0, hy);
    rt.frame(1.0 / 60.0);
    rt.pointer_move(360.0, hy);
    rt.frame(1.0 / 60.0);
    rt.pointer_up(360.0, hy);
    rt.frame(1.0 / 60.0);

    let home = ItemId::Place("home".into());
    assert!(
        rt.state
            .intents
            .contains(&SidebarIntent::RowDragStart { item: home.clone() })
    );
    assert!(
        rt.state
            .intents
            .iter()
            .any(|intent| matches!(intent, SidebarIntent::RowDragMove { item, landing: None, .. } if *item == home))
    );
    assert_eq!(
        rt.state.intents.last(),
        Some(&SidebarIntent::RowDragEnd {
            item: home.clone(),
            dropped_outside: Some([360.0, hy]),
        })
    );
    assert!(
        !rt.state
            .intents
            .iter()
            .any(|intent| matches!(intent, SidebarIntent::Open { .. })),
        "dragging past slop must not fire Open"
    );

    // Drag past row slop and return onto the row: Rune suppresses on_press_tx natively.
    rt.state.intents.clear();
    rt.pointer_move(hx, hy);
    rt.pointer_down(hx, hy);
    rt.pointer_move(hx + 24.0, hy);
    rt.frame(1.0 / 60.0);
    rt.pointer_move(hx, hy);
    rt.frame(1.0 / 60.0);
    rt.pointer_up(hx, hy);
    rt.frame(1.0 / 60.0);
    assert!(
        !rt.state
            .intents
            .iter()
            .any(|intent| matches!(intent, SidebarIntent::Open { .. })),
        "returning to the row after dragging past slop must not fire Open: {:?}",
        rt.state.intents
    );
    assert!(
        rt.state
            .intents
            .contains(&SidebarIntent::RowDragStart { item: home })
    );
}

struct ResizeHost {
    sidebar: SidebarState,
    look: strata_kit::look::Look,
    places: Vec<Place>,
    confined: bool,
    show_overlay: bool,
    bg_drags: usize,
    file_drags: usize,
    overlay_presses: usize,
}

fn resize_view(h: &ResizeHost, _: &mut rune::Cx<ResizeHost>) -> rune::El {
    let data = SidebarData {
        places: &h.places,
        ..SidebarData::default()
    };
    let sidebar = PlacesSidebar::new(&h.sidebar, |h: &mut ResizeHost| &mut h.sidebar, data)
        .confined_grip(h.confined)
        .on_background_drag(|h, d, _| {
            if d.phase == rune::Phase::Down {
                h.bg_drags += 1;
            }
        })
        .build(&h.look);
    let files = rune::col().key("files-pane").grow(1.0).h_full().on_drag(
        |h: &mut ResizeHost, d: &mut rune::Drag, _| {
            if d.phase == rune::Phase::Down {
                h.file_drags += 1;
            }
        },
    );
    let window = rune::row()
        .key("split")
        .w_full()
        .h_full()
        .child(sidebar)
        .child(files);
    let mut layer = Vec::new();
    if h.show_overlay {
        let edge = h.sidebar.width.full_width();
        layer.push(
            rune::el()
                .key("overlay-menu")
                .absolute(edge - 24.0, 200.0)
                .size(120.0, 120.0)
                .fill(h.look.kit.c.surface_raised)
                .on_press(|h: &mut ResizeHost| h.overlay_presses += 1),
        );
    }
    rune_kit::root(window, layer)
}

fn mount_resize(confined: bool, show_overlay: bool) -> rune::Runtime<ResizeHost> {
    let look = strata_kit::look::Look::default();
    let host = ResizeHost {
        sidebar: SidebarState::new(&look),
        look,
        places: vec![Place::folder("home", "Home", IconName::Home)],
        confined,
        show_overlay,
        bg_drags: 0,
        file_drags: 0,
        overlay_presses: 0,
    };
    let mut rt = rune::Runtime::new(host, resize_view, (800.0, 500.0), rune::Env::default());
    rt.frame(0.0);
    rt.frame(1.0 / 60.0);
    rt
}

fn drag_horizontal(rt: &mut rune::Runtime<ResizeHost>, from_x: f32, to_x: f32, y: f32) {
    rt.pointer_move(from_x, y);
    rt.frame(1.0 / 60.0);
    rt.pointer_down(from_x, y);
    rt.frame(1.0 / 60.0);
    rt.pointer_move(to_x, y);
    rt.frame(1.0 / 60.0);
    rt.pointer_up(to_x, y);
    rt.frame(1.0 / 60.0);
}

#[test]
fn wide_grip_resizes_clamps_cancels_resets_and_leaves_file_pane_untouched() {
    use rune::{Cursor, Key, KeyEvent, Mods};

    let mut rt = mount_resize(false, false);
    let default = rt.state.sidebar.width.pane.default_width();
    let y = 250.0;

    drag_horizontal(&mut rt, default + 2.0, default + 42.0, y);
    assert_eq!(rt.state.file_drags, 1);
    assert_eq!(rt.state.sidebar.width.full_width(), default);

    // Grabbing inside the 7 pt trailing grip takes the resize cursor and resizes cleanly.
    rt.pointer_move(default - 5.0, y);
    rt.frame(1.0 / 60.0);
    assert_eq!(rt.cursor(), Cursor::ResizeColumn);
    drag_horizontal(&mut rt, default - 5.0, default + 35.0, y);
    assert_eq!(rt.state.sidebar.width.full_width(), default + 40.0);
    assert_eq!(rt.state.bg_drags, 0);

    // Dragging left past MIN_WIDTH clamps at MIN_WIDTH.
    let now = rt.state.sidebar.width.full_width();
    drag_horizontal(&mut rt, now - 3.0, now - 303.0, y);
    assert_eq!(rt.state.sidebar.width.full_width(), MIN_WIDTH);

    // Dragging right past MAX_WIDTH clamps at MAX_WIDTH.
    drag_horizontal(&mut rt, MIN_WIDTH - 2.0, MIN_WIDTH + 498.0, y);
    assert_eq!(rt.state.sidebar.width.full_width(), MAX_WIDTH);

    // Pressing Escape mid-drag restores the starting width and clears resizing state.
    let start_x = MAX_WIDTH - 2.0;
    rt.pointer_move(start_x, y);
    rt.pointer_down(start_x, y);
    rt.frame(1.0 / 60.0);
    rt.pointer_move(start_x - 60.0, y);
    rt.frame(1.0 / 60.0);
    assert!(rt.state.sidebar.resizing);
    rt.key(KeyEvent {
        key: Key::Escape,
        mods: Mods::default(),
    });
    rt.pointer_up(start_x - 60.0, y);
    for _ in 0..40 {
        rt.frame(1.0 / 60.0);
    }
    assert_eq!(rt.state.sidebar.width.full_width(), MAX_WIDTH);
    assert!(!rt.state.sidebar.resizing);

    // Double-clicking the grip resets to the default width.
    let reset_x = MAX_WIDTH - 3.0;
    rt.pointer_move(reset_x, y);
    rt.frame(1.0 / 60.0);
    rt.pointer_down(reset_x, y);
    rt.pointer_up(reset_x, y);
    rt.frame(0.1);
    rt.pointer_down(reset_x, y);
    rt.pointer_up(reset_x, y);
    rt.frame(1.0 / 60.0);
    assert_eq!(rt.state.sidebar.width.full_width(), default);
}

#[test]
fn confined_grip_leaves_adjacent_whitespace_to_marquee_and_file_pane() {
    use rune::Cursor;

    let mut rt = mount_resize(true, false);
    let edge = rt.state.sidebar.width.full_width();
    let y = 250.0;

    // 2 pt left of the divider reaches the sidebar's background drag instead of resizing.
    drag_horizontal(&mut rt, edge - 2.0, edge + 38.0, y);
    assert_eq!(rt.state.bg_drags, 1);
    assert_eq!(rt.state.sidebar.width.full_width(), edge);

    // 2 pt right of the divider reaches the sibling file pane instead of resizing.
    drag_horizontal(&mut rt, edge + 2.0, edge + 42.0, y);
    assert_eq!(rt.state.file_drags, 1);
    assert_eq!(rt.state.sidebar.width.full_width(), edge);

    // The 1 pt trailing border still resizes.
    rt.pointer_move(edge - 0.5, y);
    rt.frame(1.0 / 60.0);
    assert_eq!(rt.cursor(), Cursor::ResizeColumn);
    drag_horizontal(&mut rt, edge - 0.5, edge + 29.5, y);
    assert_eq!(rt.state.sidebar.width.full_width(), edge + 30.0);
}

#[test]
fn rail_and_hidden_modes_expose_no_resize_grip() {
    use rune::Cursor;

    let mut rt = mount_resize(false, false);
    let initial = rt.state.sidebar.width.full_width();
    let rail_edge = strata_kit::slots::sidebar::rail_width(&rt.state.look);
    let y = 250.0;

    rt.update(|h, _| h.sidebar.width.choose(Step::Rail));
    for _ in 0..40 {
        rt.frame(1.0 / 60.0);
    }
    rt.pointer_move(rail_edge, y);
    rt.frame(1.0 / 60.0);
    assert_ne!(rt.cursor(), Cursor::ResizeColumn);
    drag_horizontal(&mut rt, rail_edge, rail_edge + 50.0, y);
    assert_eq!(rt.state.sidebar.width.full_width(), initial);

    rt.update(|h, _| h.sidebar.width.choose(Step::Hidden));
    for _ in 0..40 {
        rt.frame(1.0 / 60.0);
    }
    assert!(
        rt.elements()
            .into_iter()
            .all(|e| e.key.as_deref() != Some("places-grip"))
    );
}

#[test]
fn overlay_above_sidebar_wins_pointer_hits_over_wide_grip() {
    let mut rt = mount_resize(false, true);
    let edge = rt.state.sidebar.width.full_width();
    let y = 250.0;

    drag_horizontal(&mut rt, edge - 3.0, edge + 37.0, y);
    assert_eq!(rt.state.overlay_presses, 1);
    assert_eq!(rt.state.sidebar.width.full_width(), edge);
}

#[test]
fn device_eject_button_heading_toggle_and_pending_row_behave_cleanly() {
    let look = strata_kit::look::Look::default();
    let host = MountedHost {
        sidebar: SidebarState::new(&look),
        look,
        places: vec![Place::folder("home", "Home", IconName::Home)],
        pins: vec![Pin::new("docs", "Docs")],
        devices: vec![
            dev("usb").mounted(true).release(Release::Eject),
            dev("busy").mounted(true).pending(true),
        ],
        intents: Vec::new(),
    };
    let mut rt = rune::Runtime::new(host, mounted_view, (260.0, 500.0), rune::Env::default());
    rt.frame(0.0);
    rt.frame(1.0 / 60.0);

    // Clicking the eject button emits Eject without opening the row or triggering resize.
    let (ex, ey) = element_center(&rt, "places-device-usb-eject");
    rt.pointer_move(ex, ey);
    rt.pointer_down(ex, ey);
    rt.pointer_up(ex, ey);
    rt.frame(1.0 / 60.0);

    // Clicking a pending-release row emits nothing because it is disabled.
    let (bx, by) = element_center(&rt, "places-device-busy");
    rt.pointer_move(bx, by);
    rt.pointer_down(bx, by);
    rt.pointer_up(bx, by);
    rt.frame(1.0 / 60.0);

    // Clicking the DEVICES heading toggles the section cleanly.
    let (dx, dy) = element_center(&rt, "places-heading-devices");
    rt.pointer_move(dx, dy);
    rt.pointer_down(dx, dy);
    rt.pointer_up(dx, dy);
    rt.frame(1.0 / 60.0);

    assert_eq!(
        rt.state.intents,
        [
            SidebarIntent::Eject("usb".into()),
            SidebarIntent::SectionToggled {
                section: Section::Devices,
                collapsed: true,
            },
        ]
    );
}

fn overflowing_sidebar_host() -> MountedHost {
    let look = strata_kit::look::Look::default();
    let places = (0..6)
        .map(|i| Place::folder(format!("p{i}"), format!("Place {i}"), IconName::Folder))
        .collect();
    let pins = (0..6)
        .map(|i| Pin::new(format!("pin{i}"), format!("Pin {i}")))
        .collect();
    let devices = (0..6)
        .map(|i| {
            dev(&format!("usb{i}"))
                .mounted(true)
                .release(Release::Eject)
        })
        .collect();
    MountedHost {
        sidebar: SidebarState::new(&look),
        look,
        places,
        pins,
        devices,
        intents: Vec::new(),
    }
}

fn settle_frames<S: 'static>(rt: &mut rune::Runtime<S>, count: usize) -> bool {
    let mut animating = false;
    for _ in 0..count {
        animating = rt.frame(1.0 / 60.0);
    }
    animating
}

fn mounted_key<S: 'static>(rt: &rune::Runtime<S>, key: &str) -> bool {
    rt.elements()
        .into_iter()
        .any(|e| !e.exiting && e.key.as_deref() == Some(key))
}

fn start_thumb_drag(rt: &mut rune::Runtime<MountedHost>) -> (f32, f32) {
    let (tx, ty) = element_center(rt, "thumb");
    rt.pointer_move(tx, ty);
    rt.pointer_down(tx, ty);
    rt.frame(1.0 / 60.0);
    assert!(rt.state.sidebar.scroll_bar.is_dragging());
    (tx, ty)
}

#[test]
fn scrollbar_hides_when_items_fit_and_tracks_wheel_and_thumb_drag_on_overflow() {
    let mut fitting = mount_sidebar();
    let animating = settle_frames(&mut fitting, 10);
    assert!(mounted_key(&fitting, "places-scrollbar"));
    assert!(!fitting.state.sidebar.scroll_bar.overflows());
    assert!(!animating);
    assert_eq!(fitting.wake_deadline(), None);

    let mut rt = rune::Runtime::new(
        overflowing_sidebar_host(),
        mounted_view,
        (260.0, 220.0),
        rune::Env::default(),
    );
    let animating = settle_frames(&mut rt, 10);
    assert!(mounted_key(&rt, "places-scrollbar"));
    assert!(rt.state.sidebar.scroll_bar.overflows());
    assert_eq!(rt.state.sidebar.scroll_bar.pos().offset[1], 0.0);
    assert!(!animating);
    assert_eq!(rt.wake_deadline(), None);

    let (lx, ly) = element_center(&rt, "places-place-p1");
    rt.wheel(lx, ly, -80.0);
    settle_frames(&mut rt, 4);
    let after_list_wheel = rt.state.sidebar.scroll_bar.pos().offset[1];
    assert!(after_list_wheel > 0.0, "wheel over list scrolls sidebar");

    let (bx, by) = element_center(&rt, "places-scrollbar");
    rt.wheel(bx, by, -80.0);
    settle_frames(&mut rt, 4);
    let after_bar_wheel = rt.state.sidebar.scroll_bar.pos().offset[1];
    assert!(
        after_bar_wheel > after_list_wheel,
        "wheel over scrollbar forwards to sidebar viewport"
    );

    let (tx, ty) = start_thumb_drag(&mut rt);
    rt.pointer_move(tx, ty + 80.0);
    rt.frame(1.0 / 60.0);
    let after_drag = rt.state.sidebar.scroll_bar.pos().offset[1];
    assert!(
        after_drag > after_bar_wheel,
        "dragging thumb scrolls further"
    );
    rt.pointer_up(tx, ty + 80.0);
    let animating = settle_frames(&mut rt, 30);
    assert!(!rt.state.sidebar.scroll_bar.is_dragging());
    assert!(!animating);
    assert_eq!(rt.wake_deadline(), None);
}

#[test]
fn overflowing_scrollbar_leaves_resize_grip_and_device_eject_untouched() {
    use rune::Cursor;

    let mut host = overflowing_sidebar_host();
    host.places = vec![Place::folder("home", "Home", IconName::Home)];
    host.pins = Vec::new();
    let mut rt = rune::Runtime::new(host, mounted_view, (400.0, 180.0), rune::Env::default());
    settle_frames(&mut rt, 10);
    assert!(rt.state.sidebar.scroll_bar.overflows());

    let (ex, ey) = element_center(&rt, "places-device-usb0-eject");
    rt.pointer_move(ex, ey);
    rt.pointer_down(ex, ey);
    rt.pointer_up(ex, ey);
    rt.frame(1.0 / 60.0);
    assert_eq!(rt.state.intents, [SidebarIntent::Eject("usb0".into())]);
    assert!(!rt.state.sidebar.scroll_bar.is_dragging());

    let start_width = rt.state.sidebar.width.full_width();
    let grip_x = start_width - 3.0;
    let grip_y = 90.0;
    rt.pointer_move(grip_x, grip_y);
    rt.frame(1.0 / 60.0);
    assert_eq!(rt.cursor(), Cursor::ResizeColumn);
    rt.pointer_down(grip_x, grip_y);
    rt.frame(1.0 / 60.0);
    rt.pointer_move(grip_x + 40.0, grip_y);
    rt.frame(1.0 / 60.0);
    rt.pointer_up(grip_x + 40.0, grip_y);
    rt.frame(1.0 / 60.0);
    assert_eq!(rt.state.sidebar.width.full_width(), start_width + 40.0);
    assert_eq!(rt.state.sidebar.scroll_bar.pos().offset[1], 0.0);
    assert!(!rt.state.sidebar.scroll_bar.is_dragging());
}

#[test]
fn scrollbar_works_in_rail_mode_and_releases_on_mode_transitions() {
    let mut rt = rune::Runtime::new(
        overflowing_sidebar_host(),
        mounted_view,
        (260.0, 220.0),
        rune::Env::default(),
    );
    settle_frames(&mut rt, 10);
    assert!(rt.state.sidebar.scroll_bar.overflows());

    // Begin dragging the thumb in Full mode, then switch to Rail mid-drag.
    start_thumb_drag(&mut rt);
    rt.update(|h, _| h.sidebar.width.choose(Step::Rail));
    settle_frames(&mut rt, 40);
    assert!(!rt.state.sidebar.scroll_bar.is_dragging());
    assert!(mounted_key(&rt, "places-scrollbar"));
    assert!(rt.state.sidebar.scroll_bar.overflows());

    // Row activation and wheel scrolling keep working in overflowing Rail mode.
    let (rx, ry) = element_center(&rt, "places-place-p0");
    rt.pointer_move(rx, ry);
    rt.pointer_down(rx, ry);
    rt.pointer_up(rx, ry);
    rt.frame(1.0 / 60.0);
    assert_eq!(
        rt.state.intents,
        [SidebarIntent::Open {
            item: ItemId::Place("p0".into()),
            via: Via::Pointer,
        }]
    );
    rt.wheel(rx, ry, -80.0);
    settle_frames(&mut rt, 4);
    assert!(rt.state.sidebar.scroll_bar.pos().offset[1] > 0.0);

    // Begin a thumb drag in Rail mode, then hide the sidebar mid-drag.
    start_thumb_drag(&mut rt);
    rt.update(|h, _| h.sidebar.width.choose(Step::Hidden));
    let animating = settle_frames(&mut rt, 40);
    assert!(!rt.state.sidebar.scroll_bar.is_dragging());
    assert!(!mounted_key(&rt, "places-scrollbar"));
    assert!(!animating);
    assert_eq!(rt.wake_deadline(), None);

    // Restoring Full mode remounts the scrollbar cleanly and settles idle.
    rt.update(|h, _| h.sidebar.width.choose(Step::Full));
    let animating = settle_frames(&mut rt, 120);
    assert!(mounted_key(&rt, "places-scrollbar"));
    assert!(rt.state.sidebar.scroll_bar.overflows());
    assert!(!animating);
    assert_eq!(rt.wake_deadline(), None);
}

fn look_at_text_size(text_size: u16) -> strata_kit::look::Look {
    let params = strata_kit::shape::LookParams {
        text_size,
        ..strata_kit::shape::LookParams::default()
    };
    strata_kit::look::Look::fallback(false).with_params(&params)
}

fn element_rect<S: 'static>(rt: &rune::Runtime<S>, key: &str) -> [f32; 4] {
    rt.elements()
        .into_iter()
        .find(|e| !e.exiting && e.key.as_deref() == Some(key))
        .unwrap_or_else(|| panic!("missing element {key}"))
        .rect
}

fn click_point<S: 'static>(rt: &mut rune::Runtime<S>, x: f32, y: f32) {
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(1.0 / 60.0);
}

fn scaled_split_view(h: &MountedHost, cx: &mut rune::Cx<MountedHost>) -> rune::El {
    rune::row()
        .w_full()
        .h_full()
        .child(mounted_view(h, cx))
        .child(rune::col().grow(1.0).h_full())
}

fn mount_scaled_sidebar(text_size: u16, step: Step) -> rune::Runtime<MountedHost> {
    let look = look_at_text_size(text_size);
    let mut sidebar = SidebarState::new(&look);
    if text_size >= 48 {
        sidebar.width.pane.set_width(320.0);
    }
    sidebar.width.choose(step);
    let host = MountedHost {
        sidebar,
        look,
        places: vec![
            Place::folder("home", "Home", IconName::Home),
            Place::trash("Trash", true),
        ],
        pins: vec![Pin::new("docs", "Docs")],
        devices: vec![
            dev("sdd1")
                .mounted(true)
                .lock(LockState::Unlocked)
                .release(Release::Eject),
            dev("sdc1")
                .mounted(true)
                .lock(LockState::Locked)
                .release(Release::Eject),
            dev("busy").mounted(true).pending(true),
        ],
        intents: Vec::new(),
    };
    let mut rt = rune::Runtime::new(
        host,
        scaled_split_view,
        (420.0, 900.0),
        rune::Env::default(),
    );
    settle_frames(&mut rt, 6);
    rt
}

fn assert_device_action_bounds(
    rt: &rune::Runtime<MountedHost>,
    id: &str,
    text_size: u16,
) -> ([f32; 4], [f32; 4]) {
    let row = element_rect(rt, &format!("places-device-{id}"));
    let lock = element_rect(rt, &format!("places-device-{id}-lock"));
    let eject = element_rect(rt, &format!("places-device-{id}-eject"));
    let icon_size = rows::action_icon_size(&rt.state.look);

    assert!(
        lock[0] + lock[2] <= eject[0] + 0.01,
        "text_size={text_size} {id}: lock {lock:?} collides horizontally with eject {eject:?}"
    );
    for (name, btn) in [("lock", lock), ("eject", eject)] {
        assert!(
            btn[2] >= icon_size && btn[3] >= icon_size,
            "text_size={text_size} {id} {name}: button {btn:?} must enclose icon {icon_size}"
        );
        assert!(
            btn[1] >= row[1] - 0.01 && btn[1] + btn[3] <= row[1] + row[3] + 0.01,
            "text_size={text_size} {id} {name}: button {btn:?} overflows row {row:?}"
        );
    }
    (lock, eject)
}

#[test]
fn device_actions_scale_without_collision_or_row_overflow_across_text_sizes() {
    let default_look = look_at_text_size(13);
    assert_eq!(rows::action_slot(&default_look), 20.0);
    assert_eq!(strata_kit::slots::sidebar::icon_box(&default_look), 16.0);
    assert_eq!(strata_kit::slots::sidebar::rail_width(&default_look), 32.0);

    for text_size in [8, 13, 25, 32, 38, 48] {
        let mut rt = mount_scaled_sidebar(text_size, Step::Full);
        let (lock1, eject1) = assert_device_action_bounds(&rt, "sdd1", text_size);
        let (lock2, eject2) = assert_device_action_bounds(&rt, "sdc1", text_size);

        assert!(
            lock1[1] + lock1[3] <= lock2[1] + 0.01 && eject1[1] + eject1[3] <= eject2[1] + 0.01,
            "text_size={text_size}: adjacent device actions overlap vertically ({lock1:?} vs {lock2:?})"
        );

        let busy_row = element_rect(&rt, "places-device-busy");
        let busy_status = element_rect(&rt, "status");
        assert!(
            busy_status[1] >= busy_row[1] - 0.01
                && busy_status[1] + busy_status[3] <= busy_row[1] + busy_row[3] + 0.01,
            "text_size={text_size}: busy slot {busy_status:?} overflows row {busy_row:?}"
        );

        let heading = element_rect(&rt, "places-heading-devices");
        let chevron_slots: Vec<[f32; 4]> = rt
            .elements()
            .into_iter()
            .filter(|e| !e.exiting && e.key.as_deref() == Some("chevron-slot"))
            .map(|e| e.rect)
            .collect();
        assert!(
            chevron_slots.iter().any(|slot| {
                slot[1] >= heading[1] - 0.01 && slot[1] + slot[3] <= heading[1] + heading[3] + 0.01
            }),
            "text_size={text_size}: heading chevron slot must fit inside {heading:?} (saw {chevron_slots:?})"
        );

        // Clicking near the inner edges between adjacent rows still hits the intended row's button.
        click_point(
            &mut rt,
            lock1[0] + lock1[2] * 0.5,
            lock1[1] + lock1[3] - 1.0,
        );
        click_point(
            &mut rt,
            eject1[0] + eject1[2] * 0.5,
            eject1[1] + eject1[3] * 0.5,
        );
        click_point(&mut rt, lock2[0] + lock2[2] * 0.5, lock2[1] + 1.0);
        click_point(
            &mut rt,
            eject2[0] + eject2[2] * 0.5,
            eject2[1] + eject2[3] * 0.5,
        );

        assert_eq!(
            rt.state.intents,
            [
                SidebarIntent::Lock("sdd1".into()),
                SidebarIntent::Eject("sdd1".into()),
                SidebarIntent::Unlock("sdc1".into()),
                SidebarIntent::Eject("sdc1".into()),
            ],
            "text_size={text_size}"
        );
    }
}

#[test]
fn rail_mode_scales_width_and_encloses_icons_across_text_sizes() {
    let mut prev_rail_w = 0.0;
    for text_size in [8, 13, 25, 32, 38, 48] {
        let mut rt = mount_scaled_sidebar(text_size, Step::Rail);
        let sidebar = element_rect(&rt, "places");
        let icon_size = rt.state.look.icon_size.md;
        let expected_rail = strata_kit::slots::sidebar::rail_width(&rt.state.look);

        assert!(
            (sidebar[2] - expected_rail).abs() <= 0.5,
            "text_size={text_size}: rail width {} != expected {expected_rail}",
            sidebar[2]
        );
        assert!(
            sidebar[2] > prev_rail_w,
            "text_size={text_size}: rail width {} did not grow past {prev_rail_w}",
            sidebar[2]
        );
        prev_rail_w = sidebar[2];

        for key in [
            "places-place-home",
            "places-place-trash",
            "places-device-sdd1",
        ] {
            let row = element_rect(&rt, key);
            assert!(
                row[2] >= icon_size && row[3] >= icon_size,
                "text_size={text_size} {key}: rail row {row:?} clips icon {icon_size}"
            );
            assert!(
                row[0] >= sidebar[0] - 0.01 && row[0] + row[2] <= sidebar[0] + sidebar[2] + 0.01,
                "text_size={text_size} {key}: rail row {row:?} overflows sidebar {sidebar:?}"
            );
        }

        let trash_box = element_rect(&rt, "places-trash-icon");
        assert!(
            trash_box[2] >= icon_size && trash_box[3] >= icon_size,
            "text_size={text_size}: trash icon box {trash_box:?} must enclose {icon_size}"
        );

        let (dx, dy) = element_center(&rt, "places-device-sdd1");
        click_point(&mut rt, dx, dy);
        assert_eq!(
            rt.state.intents,
            [SidebarIntent::Open {
                item: ItemId::Device("sdd1".into()),
                via: Via::Pointer,
            }],
            "text_size={text_size}"
        );
    }
}

#[test]
fn device_group_dividers_render_between_groups_in_full_and_rail_modes_without_affecting_a11y_or_keyboard_nav()
 {
    use rune::{Key, KeyEvent, Mods};

    let make_devices = |first_flagged: bool| {
        vec![
            dev("d1a").divider_before(first_flagged),
            dev("d1b"),
            dev("d2").divider_before(true),
            dev("d3a").divider_before(true),
            dev("d3b"),
        ]
    };

    for step in [Step::Full, Step::Rail] {
        let look = strata_kit::look::Look::default();
        let mut sidebar = SidebarState::new(&look);
        sidebar.width.choose(step);
        let host = MountedHost {
            sidebar,
            look,
            places: vec![Place::folder("home", "Home", IconName::Home)],
            pins: Vec::new(),
            devices: make_devices(false),
            intents: Vec::new(),
        };
        let mut rt = rune::Runtime::new(host, mounted_view, (260.0, 600.0), rune::Env::default());
        settle_frames(&mut rt, 6);

        // Dividers appear only before subsequent group heads (d2, d3a).
        let divider_keys: Vec<String> = rt
            .elements()
            .into_iter()
            .filter(|e| !e.exiting)
            .filter_map(|e| e.key)
            .filter(|k| k.starts_with("places-device-divider-"))
            .collect();
        assert_eq!(
            divider_keys,
            ["places-device-divider-d2", "places-device-divider-d3a"],
            "step={step:?}"
        );

        // Each divider is a 1 px hairline horizontally inset inside the rows and vertically
        // positioned between the neighboring groups, producing a wider gap than within a group.
        let r_d1a = element_rect(&rt, "places-device-d1a");
        let r_d1b = element_rect(&rt, "places-device-d1b");
        let r_d2 = element_rect(&rt, "places-device-d2");
        let r_d3a = element_rect(&rt, "places-device-d3a");
        let r_d3b = element_rect(&rt, "places-device-d3b");
        let div_d2 = element_rect(&rt, "places-device-divider-d2");
        let div_d3a = element_rect(&rt, "places-device-divider-d3a");

        for (name, div, prev, next) in [("d2", div_d2, r_d1b, r_d2), ("d3a", div_d3a, r_d2, r_d3a)]
        {
            assert!(
                div[2] > 0.0 && (div[3] - 1.0).abs() <= 0.01,
                "step={step:?} {name}: expected 1 px hairline with positive width, got {div:?}"
            );
            assert!(
                div[0] > next[0] && div[0] + div[2] < next[0] + next[2],
                "step={step:?} {name}: divider {div:?} should be inset inside row {next:?}"
            );
            assert!(
                div[1] > prev[1] + prev[3] && div[1] + div[3] < next[1],
                "step={step:?} {name}: divider {div:?} should sit between {prev:?} and {next:?}"
            );
        }
        let intra_group_gap = r_d1b[1] - (r_d1a[1] + r_d1a[3]);
        let inter_group_gap = r_d2[1] - (r_d1b[1] + r_d1b[3]);
        let trailing_intra_gap = r_d3b[1] - (r_d3a[1] + r_d3a[3]);
        assert!(
            inter_group_gap > intra_group_gap && (trailing_intra_gap - intra_group_gap).abs() < 0.1,
            "step={step:?}: inter-group gap ({inter_group_gap}) should exceed intra-group gaps ({intra_group_gap}, {trailing_intra_gap})"
        );

        // Dividers stay hidden from AccessKit and do not inflate the DEVICES count.
        let a11y = rt.accessibility_tree();
        let (heading_id, heading_node) = a11y
            .nodes
            .iter()
            .find(|(_, n)| n.label() == Some("DEVICES"))
            .expect("DEVICES heading");
        assert_eq!(
            heading_node.description(),
            Some("5 items"),
            "step={step:?}: heading count must exclude dividers"
        );
        let devices_group = &a11y
            .nodes
            .iter()
            .find(|(_, n)| {
                n.role() == rune::accesskit::Role::Group && n.children().contains(heading_id)
            })
            .expect("DEVICES group in accessibility tree")
            .1;
        let child_labels: Vec<Option<&str>> = devices_group
            .children()
            .iter()
            .filter_map(|id| a11y.nodes.iter().find(|(nid, _)| nid == id))
            .map(|(_, node)| node.label())
            .collect();
        assert_eq!(
            child_labels,
            [
                Some("DEVICES"),
                Some("d1a"),
                Some("d1b"),
                Some("d2"),
                Some("d3a"),
                Some("d3b"),
            ],
            "step={step:?}: dividers must be a11y_hidden"
        );

        // Keyboard Up/Down/Home/End navigation crosses dividers seamlessly.
        let focused_key = |rt: &rune::Runtime<MountedHost>| -> Option<String> {
            rt.elements()
                .into_iter()
                .find(|e| !e.exiting && e.focused)
                .and_then(|e| e.key)
        };
        let send = |rt: &mut rune::Runtime<MountedHost>, key: Key| {
            rt.key(KeyEvent {
                key,
                mods: Mods::default(),
            });
            rt.frame(1.0 / 60.0);
        };
        rt.update(|_, tx| tx.focus("places-device-d1a", true));
        rt.frame(1.0 / 60.0);
        assert_eq!(focused_key(&rt).as_deref(), Some("places-device-d1a"));
        for expected in [
            "places-device-d1b",
            "places-device-d2",
            "places-device-d3a",
            "places-device-d3b",
        ] {
            send(&mut rt, Key::Down);
            assert_eq!(
                focused_key(&rt).as_deref(),
                Some(expected),
                "step={step:?} Down"
            );
        }
        for expected in [
            "places-device-d3a",
            "places-device-d2",
            "places-device-d1b",
            "places-device-d1a",
        ] {
            send(&mut rt, Key::Up);
            assert_eq!(
                focused_key(&rt).as_deref(),
                Some(expected),
                "step={step:?} Up"
            );
        }
        send(&mut rt, Key::End);
        assert_eq!(
            focused_key(&rt).as_deref(),
            Some("places-device-d3b"),
            "step={step:?} End"
        );
        send(&mut rt, Key::Home);
        assert_eq!(
            focused_key(&rt).as_deref(),
            Some("places-place-home"),
            "step={step:?} Home"
        );

        // Even if the first device sets divider_before(true), no divider renders above index 0.
        rt.update(|h, _| h.devices = make_devices(true));
        settle_frames(&mut rt, 4);
        assert!(
            !mounted_key(&rt, "places-device-divider-d1a"),
            "step={step:?}: never render a divider above the first device row"
        );

        // Collapsing DEVICES hides dividers along with rows.
        rt.update(|h, _| h.sidebar.devices_collapsed = true);
        settle_frames(&mut rt, 10);
        assert!(!mounted_key(&rt, "places-device-divider-d2"));
        assert!(!mounted_key(&rt, "places-device-divider-d3a"));
    }
}

struct DeviceNavHost {
    sidebar: SidebarState,
    look: strata_kit::look::Look,
    places: Vec<Place>,
    devices: Vec<Device>,
    current: Option<ItemId>,
    tenxer: bool,
    intents: Vec<SidebarIntent>,
}

fn device_nav_view(h: &DeviceNavHost, _: &mut rune::Cx<DeviceNavHost>) -> rune::El {
    let data = SidebarData {
        places: &h.places,
        devices: &h.devices,
        current: h.current.as_ref(),
        labels: SidebarLabels {
            pinned: "PINNED",
            devices: "DEVICES",
            rows: |n| format!("{n} items"),
            ..SidebarLabels::default()
        },
        ..SidebarData::default()
    };
    let sidebar = PlacesSidebar::new(&h.sidebar, |h: &mut DeviceNavHost| &mut h.sidebar, data)
        .tenxer(h.tenxer)
        .on_intent(|h, intent, _| h.intents.push(intent))
        .build(&h.look);
    let stop = |k| {
        rune::el()
            .key(k)
            .role("button")
            .label(k)
            .size(60.0, 28.0)
            .focusable(true)
    };
    rune::row()
        .w_full()
        .h_full()
        .child(stop("before-control"))
        .child(sidebar)
        .child(stop("after-control"))
}

fn mount_device_nav(devices: Vec<Device>, tenxer: bool) -> rune::Runtime<DeviceNavHost> {
    let look = strata_kit::look::Look::default();
    let host = DeviceNavHost {
        sidebar: SidebarState::new(&look),
        look,
        places: vec![Place::folder("home", "Home", IconName::Home)],
        devices,
        current: Some(ItemId::Place("home".into())),
        tenxer,
        intents: Vec::new(),
    };
    let mut rt = rune::Runtime::new(
        host,
        device_nav_view,
        (460.0, 500.0),
        rune::Env::new(true, 1.0),
    );
    settle_frames(&mut rt, 4);
    rt
}

fn focus_state<S: 'static>(rt: &rune::Runtime<S>, key: &str) -> (bool, bool) {
    rt.elements()
        .into_iter()
        .find(|e| !e.exiting && e.key.as_deref() == Some(key))
        .map(|e| (e.focused, e.focus_visible))
        .unwrap_or_else(|| panic!("missing element {key}"))
}

fn current_focus<S: 'static>(rt: &rune::Runtime<S>) -> Option<String> {
    rt.elements()
        .into_iter()
        .find(|e| !e.exiting && e.focused)
        .and_then(|e| e.key)
}

fn focus_and_frame<S: 'static>(rt: &mut rune::Runtime<S>, key: &'static str) {
    rt.update(move |_, tx| tx.focus(key, true));
    rt.frame(1.0 / 60.0);
}

fn send_key<S: 'static>(rt: &mut rune::Runtime<S>, key: rune::Key, shift: bool) {
    rt.key(rune::KeyEvent {
        key,
        mods: rune::Mods {
            shift,
            ..rune::Mods::default()
        },
    });
    rt.frame(1.0 / 60.0);
}

#[test]
fn device_action_buttons_are_keyboard_focusable_and_activate_on_return_and_space() {
    use rune::Key;

    let mut rt = mount_device_nav(
        vec![
            dev("vault")
                .mounted(false)
                .lock(LockState::Locked)
                .release(Release::Eject),
            dev("usb").mounted(true).release(Release::Unmount),
            dev("plain").mounted(true),
        ],
        false,
    );

    // Non-device rows and 0-action devices leave the sidebar directly on Tab without leaking into device actions.
    for start in ["places-place-home", "places-device-plain"] {
        focus_and_frame(&mut rt, start);
        send_key(&mut rt, Key::Tab, false);
        assert_eq!(
            current_focus(&rt).as_deref(),
            Some("after-control"),
            "Tab from {start}"
        );
    }

    // Tab from vault visits Unlock -> Eject -> after-control (skipping usb's action button).
    focus_and_frame(&mut rt, "places-device-vault");
    assert_eq!(current_focus(&rt).as_deref(), Some("places-device-vault"));
    for expected in [
        "places-device-vault-lock",
        "places-device-vault-eject",
        "after-control",
    ] {
        send_key(&mut rt, Key::Tab, false);
        assert_eq!(current_focus(&rt).as_deref(), Some(expected), "Tab");
        assert_eq!(focus_state(&rt, expected), (true, true));
    }

    // Shift+Tab from vault-eject walks back through vault-lock -> vault -> before-control.
    focus_and_frame(&mut rt, "places-device-vault-eject");
    for expected in [
        "places-device-vault-lock",
        "places-device-vault",
        "before-control",
    ] {
        send_key(&mut rt, Key::Tab, true);
        assert_eq!(current_focus(&rt).as_deref(), Some(expected), "Shift+Tab");
        assert_eq!(focus_state(&rt, expected), (true, true));
    }

    // Shift+Tab from places-device-usb leaves directly to before-control (not vault-eject).
    focus_and_frame(&mut rt, "places-device-usb");
    send_key(&mut rt, Key::Tab, true);
    assert_eq!(current_focus(&rt).as_deref(), Some("before-control"));

    // Shift+Tab from after-control enters the sidebar at the selected row, then leaves to before-control.
    for (selected, expected) in [
        (ItemId::Place("home".into()), "places-place-home"),
        (ItemId::Device("vault".into()), "places-device-vault"),
    ] {
        rt.update(move |h, _| h.current = Some(selected));
        settle_frames(&mut rt, 2);
        focus_and_frame(&mut rt, "after-control");
        send_key(&mut rt, Key::Tab, true);
        assert_eq!(current_focus(&rt).as_deref(), Some(expected));
        send_key(&mut rt, Key::Tab, true);
        assert_eq!(current_focus(&rt).as_deref(), Some("before-control"));
    }

    // Even when a later row (usb) is selected, Tab out of vault's last action exits to after-control
    // rather than jumping back into usb, and Shift+Tab from after-control still returns to usb.
    rt.update(|h, _| h.current = Some(ItemId::Device("usb".into())));
    settle_frames(&mut rt, 2);
    focus_and_frame(&mut rt, "places-device-vault");
    for expected in [
        "places-device-vault-lock",
        "places-device-vault-eject",
        "after-control",
    ] {
        send_key(&mut rt, Key::Tab, false);
        assert_eq!(
            current_focus(&rt).as_deref(),
            Some(expected),
            "Tab with later row selected"
        );
    }
    send_key(&mut rt, Key::Tab, true);
    assert_eq!(current_focus(&rt).as_deref(), Some("places-device-usb"));

    // Return and Space activate Unlock, Eject, and Lock without opening the device row.
    focus_and_frame(&mut rt, "places-device-vault-lock");
    send_key(&mut rt, Key::Enter, false);
    send_key(&mut rt, Key::Text(" ".into()), false);
    send_key(&mut rt, Key::Tab, false);
    assert_eq!(
        current_focus(&rt).as_deref(),
        Some("places-device-vault-eject")
    );
    send_key(&mut rt, Key::Enter, false);
    send_key(&mut rt, Key::Text(" ".into()), false);

    rt.update(|h, _| h.devices[0].lock = Some(LockState::Unlocked));
    settle_frames(&mut rt, 2);
    focus_and_frame(&mut rt, "places-device-vault-lock");
    send_key(&mut rt, Key::Enter, false);
    send_key(&mut rt, Key::Text(" ".into()), false);
    assert_eq!(
        rt.state.intents,
        [
            SidebarIntent::Unlock("vault".into()),
            SidebarIntent::Unlock("vault".into()),
            SidebarIntent::Eject("vault".into()),
            SidebarIntent::Eject("vault".into()),
            SidebarIntent::Lock("vault".into()),
            SidebarIntent::Lock("vault".into()),
        ]
    );

    // Rail mode omits inline action buttons, so Tab steps directly from device row to after-control.
    rt.update(|h, _| h.sidebar.width.choose(Step::Rail));
    settle_frames(&mut rt, 40);
    assert!(!mounted_key(&rt, "places-device-vault-lock"));
    assert!(!mounted_key(&rt, "places-device-vault-eject"));
    focus_and_frame(&mut rt, "places-device-vault");
    send_key(&mut rt, Key::Tab, false);
    assert_eq!(current_focus(&rt).as_deref(), Some("after-control"));
}

#[test]
fn arrows_home_end_and_tenxer_step_rows_from_device_action_buttons() {
    use rune::Key;

    let devices = vec![
        dev("vault")
            .mounted(false)
            .lock(LockState::Locked)
            .release(Release::Eject),
        dev("busy").mounted(true).pending(true),
        dev("usb").mounted(true).release(Release::Unmount),
    ];
    let mut rt = mount_device_nav(devices.clone(), false);

    // Down from Unlock skips pending row to usb; single-action Shift+Tab returns to usb; Up/Home/End step rows.
    for (start, key, shift, expected) in [
        (
            "places-device-vault-lock",
            Key::Down,
            false,
            "places-device-usb",
        ),
        (
            "places-device-usb",
            Key::Tab,
            false,
            "places-device-usb-eject",
        ),
        (
            "places-device-usb-eject",
            Key::Tab,
            true,
            "places-device-usb",
        ),
        (
            "places-device-usb-eject",
            Key::Up,
            false,
            "places-device-vault",
        ),
        (
            "places-device-vault-eject",
            Key::Up,
            false,
            "places-heading-devices",
        ),
        (
            "places-device-vault-eject",
            Key::Home,
            false,
            "places-place-home",
        ),
        (
            "places-device-vault-lock",
            Key::End,
            false,
            "places-device-usb",
        ),
        (
            "places-device-usb-eject",
            Key::Down,
            false,
            "places-device-usb-eject",
        ),
    ] {
        focus_and_frame(&mut rt, start);
        send_key(&mut rt, key, shift);
        assert_eq!(
            current_focus(&rt).as_deref(),
            Some(expected),
            "from {start}"
        );
    }

    // Tenxer keys (j/k/l/h) work on the device row itself (combined with Tab) and on inline action buttons.
    let mut tenxer_rt = mount_device_nav(devices, true);
    focus_and_frame(&mut tenxer_rt, "places-device-vault");
    send_key(&mut tenxer_rt, Key::Text("l".into()), false);
    send_key(&mut tenxer_rt, Key::Text("j".into()), false);
    tenxer_rt.frame(1.0 / 60.0);
    assert_eq!(
        current_focus(&tenxer_rt).as_deref(),
        Some("places-device-usb")
    );
    focus_and_frame(&mut tenxer_rt, "places-device-vault");
    send_key(&mut tenxer_rt, Key::Text("k".into()), false);
    tenxer_rt.frame(1.0 / 60.0);
    assert_eq!(
        current_focus(&tenxer_rt).as_deref(),
        Some("places-heading-devices")
    );
    focus_and_frame(&mut tenxer_rt, "places-device-vault");
    send_key(&mut tenxer_rt, Key::Text("h".into()), false);
    focus_and_frame(&mut tenxer_rt, "places-device-vault");
    send_key(&mut tenxer_rt, Key::Tab, false);
    assert_eq!(
        current_focus(&tenxer_rt).as_deref(),
        Some("places-device-vault-lock")
    );
    // Modified keys rejected by the action button must not bubble into the parent row's tenxer_key.
    for (key, mods) in [
        (
            Key::Left,
            rune::Mods {
                alt: true,
                ..rune::Mods::default()
            },
        ),
        (
            Key::Backspace,
            rune::Mods {
                ctrl: true,
                ..rune::Mods::default()
            },
        ),
    ] {
        tenxer_rt.key(rune::KeyEvent { key, mods });
        tenxer_rt.frame(1.0 / 60.0);
    }
    send_key(&mut tenxer_rt, Key::Text("l".into()), false);
    send_key(&mut tenxer_rt, Key::Text("j".into()), false);
    assert_eq!(
        current_focus(&tenxer_rt).as_deref(),
        Some("places-device-usb")
    );
    focus_and_frame(&mut tenxer_rt, "places-device-usb-eject");
    send_key(&mut tenxer_rt, Key::Text("k".into()), false);
    assert_eq!(
        current_focus(&tenxer_rt).as_deref(),
        Some("places-device-vault")
    );
    focus_and_frame(&mut tenxer_rt, "places-device-usb-eject");
    send_key(&mut tenxer_rt, Key::Text("h".into()), false);
    assert_eq!(
        tenxer_rt.state.intents,
        [
            SidebarIntent::Open {
                item: ItemId::Device("vault".into()),
                via: Via::Keyboard,
            },
            SidebarIntent::LeaveToFiles,
            SidebarIntent::Unlock("vault".into()),
            SidebarIntent::LeaveToFiles,
        ]
    );
}

#[test]
fn pointer_clicking_device_action_button_activates_without_stealing_focus_or_showing_ring() {
    let mut rt = mount_device_nav(
        vec![
            dev("vault")
                .mounted(false)
                .lock(LockState::Locked)
                .release(Release::Eject),
        ],
        false,
    );

    // Clicking while another control holds focus keeps focus there and never focuses the action button.
    focus_and_frame(&mut rt, "before-control");
    let (lx, ly) = element_center(&rt, "places-device-vault-lock");
    click_point(&mut rt, lx, ly);
    assert_eq!(current_focus(&rt).as_deref(), Some("before-control"));
    assert_eq!(focus_state(&rt, "places-device-vault-lock"), (false, false));

    // Clicking while nothing is focused leaves nothing focused and paints no focus ring.
    rt.update(|_, tx| tx.blur());
    rt.frame(1.0 / 60.0);
    let (ex, ey) = element_center(&rt, "places-device-vault-eject");
    click_point(&mut rt, ex, ey);
    assert_eq!(current_focus(&rt), None);
    assert_eq!(
        focus_state(&rt, "places-device-vault-eject"),
        (false, false)
    );

    // Clicking an already keyboard-focused action button hides its keyboard focus ring.
    focus_and_frame(&mut rt, "places-device-vault-eject");
    assert_eq!(focus_state(&rt, "places-device-vault-eject"), (true, true));
    click_point(&mut rt, ex, ey);
    assert!(!focus_state(&rt, "places-device-vault-eject").1);

    assert_eq!(
        rt.state.intents,
        [
            SidebarIntent::Unlock("vault".into()),
            SidebarIntent::Eject("vault".into()),
            SidebarIntent::Eject("vault".into()),
        ]
    );
}

fn rect_approx_eq(a: [f32; 4], b: [f32; 4]) -> bool {
    a.iter().zip(b).all(|(x, y)| (x - y).abs() <= 1.0)
}

fn has_filled_rect<S: 'static>(rt: &rune::Runtime<S>, rect: [f32; 4]) -> bool {
    rt.instances.iter().any(|inst| {
        inst.params[1] == rune::render::KIND_RECT
            && inst.fill[3] > 0.0
            && rect_approx_eq(inst.rect, rect)
    })
}

fn has_focus_ring_rect<S: 'static>(rt: &rune::Runtime<S>, rect: [f32; 4]) -> bool {
    rt.instances.iter().any(|inst| {
        inst.params[1] == rune::render::KIND_RECT
            && inst.fill[3] == 0.0
            && inst.border[3] > 0.0
            && rect_approx_eq(inst.rect, rect)
    })
}

fn action_icon_opacity<S: 'static>(rt: &rune::Runtime<S>, button_key: &str) -> f32 {
    let elements = rt.elements();
    let btn_idx = elements
        .iter()
        .position(|e| !e.exiting && e.key.as_deref() == Some(button_key))
        .unwrap_or_else(|| panic!("missing action button {button_key}"));
    elements
        .iter()
        .find(|e| !e.exiting && e.parent == Some(btn_idx) && e.key.as_deref() == Some("icon"))
        .unwrap_or_else(|| panic!("missing icon child under {button_key}"))
        .opacity
}

fn mount_device_action_theme(dark: bool) -> rune::Runtime<DeviceNavHost> {
    let look = strata_kit::look::Look::fallback(dark);
    let host = DeviceNavHost {
        sidebar: SidebarState::new(&look),
        look,
        places: vec![Place::folder("home", "Home", IconName::Home)],
        devices: vec![
            dev("vault")
                .mounted(false)
                .lock(LockState::Locked)
                .release(Release::Eject),
        ],
        current: Some(ItemId::Place("home".into())),
        tenxer: false,
        intents: Vec::new(),
    };
    let mut rt = rune::Runtime::new(
        host,
        device_nav_view,
        (460.0, 500.0),
        rune::Env::new(true, 1.0),
    );
    settle_frames(&mut rt, 4);
    rt
}

fn assert_device_action_hover_and_press(
    rt: &mut rune::Runtime<DeviceNavHost>,
    row_rect: [f32; 4],
    keys: (&str, &str),
    theme: &str,
) {
    let (button_key, sibling_key) = keys;
    let btn_rect = element_rect(rt, button_key);
    let (bx, by) = element_center(rt, button_key);

    // Hover: pointer cursor, no background fill pill, icon brightens, row highlight runs behind.
    rt.pointer_move(bx, by);
    rt.frame(1.0 / 60.0);
    assert_eq!(
        rt.cursor(),
        rune::Cursor::Pointer,
        "{theme} {button_key}: hover cursor"
    );
    assert!(
        !has_filled_rect(rt, btn_rect),
        "{theme} {button_key}: hover must not paint a background fill pill"
    );
    assert!(
        !has_focus_ring_rect(rt, btn_rect),
        "{theme} {button_key}: hover must not paint a focus ring"
    );
    assert_eq!(action_icon_opacity(rt, button_key), 1.0);
    assert_eq!(action_icon_opacity(rt, sibling_key), 0.75);
    assert!(
        has_filled_rect(rt, row_rect),
        "{theme} {button_key}: row hover highlight must stay visible behind hovered action"
    );

    // Held press: still no background fill pill or focus ring, icon remains bright.
    rt.pointer_down(bx, by);
    rt.frame(1.0 / 60.0);
    assert!(
        !has_filled_rect(rt, btn_rect),
        "{theme} {button_key}: press must not paint a background fill pill"
    );
    assert!(
        !has_focus_ring_rect(rt, btn_rect),
        "{theme} {button_key}: press must not paint a focus ring"
    );
    assert_eq!(action_icon_opacity(rt, button_key), 1.0);
    assert!(
        has_filled_rect(rt, row_rect),
        "{theme} {button_key}: row highlight must stay visible during action press"
    );

    rt.pointer_up(bx, by);
    rt.frame(1.0 / 60.0);
    assert_eq!(focus_state(rt, button_key), (false, false));
}

fn assert_device_action_keyboard_focus(rt: &mut rune::Runtime<DeviceNavHost>, theme: &str) {
    use rune::Key;

    rt.pointer_move(440.0, 480.0);
    rt.frame(1.0 / 60.0);
    focus_and_frame(rt, "places-device-vault");
    for (focused_key, sibling_key) in [
        ("places-device-vault-lock", "places-device-vault-eject"),
        ("places-device-vault-eject", "places-device-vault-lock"),
    ] {
        send_key(rt, Key::Tab, false);
        let rect = element_rect(rt, focused_key);
        assert_eq!(focus_state(rt, focused_key), (true, true));
        assert!(
            !has_filled_rect(rt, rect),
            "{theme} {focused_key}: keyboard focus must not paint a fill pill"
        );
        assert!(
            has_focus_ring_rect(rt, rect),
            "{theme} {focused_key}: keyboard focus must paint the inset focus ring"
        );
        assert_eq!(action_icon_opacity(rt, focused_key), 1.0);
        assert_eq!(action_icon_opacity(rt, sibling_key), 0.75);
    }
}

#[test]
fn device_action_buttons_brighten_glyph_without_background_pill_on_hover_press_and_focus() {
    for dark in [true, false] {
        let theme = if dark { "dark" } else { "light" };
        let mut rt = mount_device_action_theme(dark);
        let row_rect = element_rect(&rt, "places-device-vault");
        let lock_rect = element_rect(&rt, "places-device-vault-lock");
        let eject_rect = element_rect(&rt, "places-device-vault-eject");

        // At rest: no fill pill on either action, both icons at 0.75.
        assert!(!has_filled_rect(&rt, lock_rect), "{theme}: lock rest fill");
        assert!(
            !has_filled_rect(&rt, eject_rect),
            "{theme}: eject rest fill"
        );
        assert_eq!(action_icon_opacity(&rt, "places-device-vault-lock"), 0.75);
        assert_eq!(action_icon_opacity(&rt, "places-device-vault-eject"), 0.75);

        // Hovering row body highlights the row without brightening either action icon.
        rt.pointer_move(row_rect[0] + 12.0, row_rect[1] + row_rect[3] * 0.5);
        rt.frame(1.0 / 60.0);
        assert!(has_filled_rect(&rt, row_rect), "{theme}: row hover fill");
        assert_eq!(action_icon_opacity(&rt, "places-device-vault-lock"), 0.75);
        assert_eq!(action_icon_opacity(&rt, "places-device-vault-eject"), 0.75);

        assert_device_action_hover_and_press(
            &mut rt,
            row_rect,
            ("places-device-vault-lock", "places-device-vault-eject"),
            theme,
        );
        assert_device_action_hover_and_press(
            &mut rt,
            row_rect,
            ("places-device-vault-eject", "places-device-vault-lock"),
            theme,
        );
        assert_eq!(
            rt.state.intents,
            [
                SidebarIntent::Unlock("vault".into()),
                SidebarIntent::Eject("vault".into()),
            ]
        );

        assert_device_action_keyboard_focus(&mut rt, theme);

        // Selected device row: hovering Eject still paints no fill pill over the row selection.
        rt.update(|h, tx| {
            h.current = Some(ItemId::Device("vault".into()));
            tx.blur();
        });
        settle_frames(&mut rt, 2);
        let (ex, ey) = element_center(&rt, "places-device-vault-eject");
        rt.pointer_move(ex, ey);
        rt.frame(1.0 / 60.0);
        assert!(has_filled_rect(&rt, row_rect), "{theme}: selected row fill");
        assert!(
            !has_filled_rect(&rt, eject_rect),
            "{theme}: selected row eject hover must not paint a fill pill"
        );
        assert_eq!(action_icon_opacity(&rt, "places-device-vault-eject"), 1.0);
    }
}

struct PendingDeviceHost {
    sidebar: SidebarState,
    look: strata_kit::look::Look,
    devices: Vec<Device>,
    releasing: &'static str,
    intents: Vec<SidebarIntent>,
}

fn pending_device_view(h: &PendingDeviceHost, _: &mut rune::Cx<PendingDeviceHost>) -> rune::El {
    let data = SidebarData {
        devices: &h.devices,
        labels: SidebarLabels {
            devices: "DEVICES",
            rows: |n| format!("{n} items"),
            device: DeviceLabels {
                eject: "Eject",
                unmount: "Unmount",
                unlock: "Unlock",
                lock: "Lock",
                releasing: h.releasing,
            },
            ..SidebarLabels::default()
        },
        ..SidebarData::default()
    };
    PlacesSidebar::new(&h.sidebar, |h: &mut PendingDeviceHost| &mut h.sidebar, data)
        .on_intent(|h, intent, _| h.intents.push(intent))
        .build(&h.look)
}

fn mount_pending_devices(
    dark: bool,
    step: Step,
    releasing: &'static str,
) -> rune::Runtime<PendingDeviceHost> {
    let look = strata_kit::look::Look::fallback(dark);
    let mut sidebar = SidebarState::new(&look);
    sidebar.width.choose(step);
    let host = PendingDeviceHost {
        sidebar,
        look,
        devices: vec![
            Device::new("idle", "Idle USB", IconName::Drive, "/media/idle")
                .mounted(true)
                .release(Release::Eject),
            Device::new("busy", "Slow USB", IconName::Drive, "/media/slow")
                .mounted(true)
                .release(Release::Eject)
                .pending(true),
        ],
        releasing,
        intents: Vec::new(),
    };
    let mut rt = rune::Runtime::new(
        host,
        pending_device_view,
        (260.0, 400.0),
        rune::Env::new(true, 1.0),
    );
    settle_frames(&mut rt, 6);
    rt
}

fn direct_child<S: 'static>(
    rt: &rune::Runtime<S>,
    parent_key: &str,
    child_key: &str,
) -> Option<rune::ElementInfo> {
    let elements = rt.elements();
    let parent_idx = elements
        .iter()
        .position(|e| !e.exiting && e.key.as_deref() == Some(parent_key))?;
    elements
        .into_iter()
        .find(|e| !e.exiting && e.parent == Some(parent_idx) && e.key.as_deref() == Some(child_key))
}

fn spinner_dot_count<S: 'static>(rt: &rune::Runtime<S>, row_key: &str) -> usize {
    let elements = rt.elements();
    let Some(row_idx) = elements
        .iter()
        .position(|e| !e.exiting && e.key.as_deref() == Some(row_key))
    else {
        return 0;
    };
    let Some(status_idx) = elements.iter().position(|e| {
        !e.exiting && e.parent == Some(row_idx) && e.key.as_deref() == Some("status")
    }) else {
        return 0;
    };
    elements
        .iter()
        .enumerate()
        .filter(|&(idx, e)| {
            !e.exiting
                && e.key.as_deref().is_some_and(|k| k.starts_with('d'))
                && std::iter::successors(e.parent, |&p| elements[p].parent).any(|p| p == status_idx)
                && idx != status_idx
        })
        .count()
}

fn assert_pending_a11y<S: 'static>(
    rt: &rune::Runtime<S>,
    row_key: &str,
    expected: (&str, &str),
    ctx: &str,
) {
    use rune::accesskit::Role;

    let (label, releasing) = expected;
    let tree = rt.accessibility_tree();
    let (_, row_node) = tree
        .nodes
        .iter()
        .find(|(_, n)| n.author_id() == Some(row_key))
        .unwrap_or_else(|| panic!("{ctx}: missing a11y node for {row_key}"));
    assert_eq!(row_node.role(), Role::Button, "{ctx}: row role");
    assert_eq!(row_node.label(), Some(label), "{ctx}: row label");
    assert_eq!(
        row_node.description(),
        Some(releasing),
        "{ctx}: row description"
    );
    assert!(row_node.is_disabled(), "{ctx}: row must report disabled");

    let progress_nodes: Vec<_> = row_node
        .children()
        .iter()
        .filter_map(|id| tree.nodes.iter().find(|(nid, _)| nid == id))
        .map(|(_, n)| n)
        .filter(|n| n.role() == Role::ProgressIndicator)
        .collect();
    assert_eq!(
        progress_nodes.len(),
        1,
        "{ctx}: expected one progressbar child under {row_key}, got {progress_nodes:?}"
    );
    assert_eq!(progress_nodes[0].author_id(), Some("status"));
    assert_eq!(progress_nodes[0].label(), Some(releasing));
    assert!(
        tree.nodes
            .iter()
            .all(|(_, n)| !(n.role() == Role::ProgressIndicator && n.label() == Some("Loading"))),
        "{ctx}: inner Spinner default Loading label must stay hidden"
    );
}

fn assert_pending_hover_and_press(
    rt: &mut rune::Runtime<PendingDeviceHost>,
    expected_tooltip: Option<&str>,
    ctx: &str,
) {
    let idle_rect = element_rect(rt, "places-device-idle");
    let busy_rect = element_rect(rt, "places-device-busy");
    rt.pointer_move(
        idle_rect[0] + idle_rect[2] * 0.25,
        idle_rect[1] + idle_rect[3] * 0.5,
    );
    rt.frame(1.0 / 60.0);
    assert!(has_filled_rect(rt, idle_rect), "{ctx}: idle hover fill");

    let (bx, by) = (
        busy_rect[0] + busy_rect[2] * 0.25,
        busy_rect[1] + busy_rect[3] * 0.5,
    );
    rt.pointer_move(bx, by);
    rt.frame(1.0 / 60.0);
    assert!(
        !has_filled_rect(rt, busy_rect),
        "{ctx}: pending row must suppress hover fill"
    );
    if let Some(tip) = expected_tooltip {
        rt.frame(1.0);
        assert_eq!(
            rt.help_tooltip().map(|(text, _)| text),
            Some(tip),
            "{ctx}: pending rail row tooltip should open on hover"
        );
    }
    rt.pointer_down(bx, by);
    rt.frame(1.0 / 60.0);
    assert!(
        !has_filled_rect(rt, busy_rect),
        "{ctx}: pending row must suppress press fill"
    );
    rt.pointer_up(bx, by);
    rt.frame(1.0 / 60.0);
    assert!(
        rt.state.intents.is_empty(),
        "{ctx}: clicking pending row emits no intent"
    );
}

#[test]
fn pending_device_row_dims_content_suppresses_hover_and_exposes_spinner_in_full_mode() {
    const RELEASING: &str = "Writing data to the drive. Do not unplug it.";

    for dark in [true, false] {
        let theme = if dark { "dark" } else { "light" };
        let mut rt = mount_pending_devices(dark, Step::Full, RELEASING);

        let idle_icon = direct_child(&rt, "places-device-idle", "icon").expect("idle icon");
        let idle_label = direct_child(&rt, "places-device-idle", "label").expect("idle label");
        let busy_icon = direct_child(&rt, "places-device-busy", "icon").expect("busy icon");
        let busy_label = direct_child(&rt, "places-device-busy", "label").expect("busy label");
        let busy_status = direct_child(&rt, "places-device-busy", "status").expect("busy status");

        assert_eq!(idle_icon.layer_opacity, 1.0, "{theme}: idle icon opacity");
        assert_eq!(idle_label.layer_opacity, 1.0, "{theme}: idle label opacity");
        assert!(busy_icon.layer_opacity < idle_icon.layer_opacity && busy_icon.layer_opacity > 0.0);
        assert!(
            busy_label.layer_opacity < idle_label.layer_opacity && busy_label.layer_opacity > 0.0
        );
        assert_eq!(busy_status.layer_opacity, 1.0);
        assert_eq!(busy_status.opacity, 1.0);
        assert!(spinner_dot_count(&rt, "places-device-busy") > 0);
        assert!(!mounted_key(&rt, "places-device-busy-eject"));

        let busy_info = rt
            .elements()
            .into_iter()
            .find(|e| !e.exiting && e.key.as_deref() == Some("places-device-busy"))
            .expect("busy row info");
        assert!(!busy_info.focusable, "{theme}: pending row not focusable");
        assert_eq!(busy_info.help, None, "{theme}: full row carries no tooltip");

        let ctx = format!("{theme} full");
        assert_pending_hover_and_press(&mut rt, None, &ctx);
        assert_pending_a11y(&rt, "places-device-busy", ("Slow USB", RELEASING), &ctx);
    }
}

#[test]
fn pending_device_row_replaces_icon_with_spinner_and_updates_tooltip_in_rail_mode() {
    const RELEASING: &str = "Writing data to the drive. Do not unplug it.";
    let expected_help = format!("Slow USB — {RELEASING}");

    for dark in [true, false] {
        let theme = if dark { "dark" } else { "light" };
        let mut rt = mount_pending_devices(dark, Step::Rail, RELEASING);

        assert!(direct_child(&rt, "places-device-idle", "icon").is_some());
        assert!(direct_child(&rt, "places-device-idle", "status").is_none());
        assert!(direct_child(&rt, "places-device-busy", "icon").is_none());
        let busy_status =
            direct_child(&rt, "places-device-busy", "status").expect("rail busy status");
        assert_eq!(busy_status.layer_opacity, 1.0);
        assert!(spinner_dot_count(&rt, "places-device-busy") > 0);

        let elements = rt.elements();
        let idle_info = elements
            .iter()
            .find(|e| !e.exiting && e.key.as_deref() == Some("places-device-idle"))
            .expect("idle rail row");
        let busy_info = elements
            .iter()
            .find(|e| !e.exiting && e.key.as_deref() == Some("places-device-busy"))
            .expect("busy rail row");
        assert_eq!(idle_info.help.as_deref(), Some("Idle USB"));
        assert_eq!(busy_info.help.as_deref(), Some(expected_help.as_str()));
        assert!(!busy_info.focusable, "{theme}: pending rail row disabled");

        let ctx = format!("{theme} rail");
        assert_pending_hover_and_press(&mut rt, Some(&expected_help), &ctx);
        assert_pending_a11y(&rt, "places-device-busy", ("Slow USB", RELEASING), &ctx);
    }

    // Without a host-supplied releasing label, the rail tooltip falls back to the bare device name.
    let rt = mount_pending_devices(true, Step::Rail, "");
    let busy_info = rt
        .elements()
        .into_iter()
        .find(|e| !e.exiting && e.key.as_deref() == Some("places-device-busy"))
        .expect("busy rail row without releasing label");
    assert_eq!(busy_info.help.as_deref(), Some("Slow USB"));
}

fn assert_full_rail_y_invariant(
    rt: &mut rune::Runtime<MountedHost>,
    keys: &[&str],
    separators: &[&str],
    context: &str,
) {
    let capture = |rt: &rune::Runtime<MountedHost>| -> Vec<(&str, [f32; 4])> {
        keys.iter()
            .map(|&key| (key, element_rect(rt, key)))
            .collect()
    };

    let full = capture(rt);
    for &sep in separators {
        let rect = element_rect(rt, sep);
        assert!(
            !has_filled_rect(rt, rect),
            "{context}: {sep} must stay transparent in full mode ({rect:?})"
        );
    }

    rt.update(|h, _| h.sidebar.width.choose(Step::Rail));
    rt.frame(1.0 / 60.0);
    let mid_rail = capture(rt);
    settle_frames(rt, 40);
    let rail = capture(rt);
    for &sep in separators {
        let rect = element_rect(rt, sep);
        assert!(
            has_filled_rect(rt, rect),
            "{context}: {sep} must paint its hairline in rail mode ({rect:?})"
        );
    }

    for ((key, full_rect), ((_, mid_rect), (_, rail_rect))) in
        full.iter().zip(mid_rail.iter().zip(&rail))
    {
        assert!(
            (full_rect[1] - mid_rect[1]).abs() <= 0.01
                && (full_rect[3] - mid_rect[3]).abs() <= 0.01,
            "{context} {key}: vertical layout bounced mid-transition ({full_rect:?} vs {mid_rect:?})"
        );
        assert!(
            (full_rect[1] - rail_rect[1]).abs() <= 0.01
                && (full_rect[3] - rail_rect[3]).abs() <= 0.01,
            "{context} {key}: vertical layout shifted between full ({full_rect:?}) and rail ({rail_rect:?})"
        );
    }

    rt.update(|h, _| h.sidebar.width.choose(Step::Full));
    settle_frames(rt, 40);
    let restored = capture(rt);
    for ((key, full_rect), (_, back_rect)) in full.iter().zip(&restored) {
        assert!(
            (full_rect[1] - back_rect[1]).abs() <= 0.01,
            "{context} {key}: full Y drifted after round-trip ({full_rect:?} vs {back_rect:?})"
        );
    }
    for &sep in separators {
        let rect = element_rect(rt, sep);
        assert!(
            !has_filled_rect(rt, rect),
            "{context}: {sep} must return to transparent in full mode ({rect:?})"
        );
    }
}

#[test]
fn toggling_full_and_rail_preserves_vertical_positions_across_sections_and_text_sizes() {
    let all_keys = [
        "places-place-home",
        "places-place-trash",
        "places-heading-pinned",
        "places-pin-archive",
        "places-pin-documents",
        "places-heading-devices",
        "places-device-sdd1",
        "places-device-sdc1",
        "places-device-busy",
    ];
    let separators = ["places-separator-pinned", "places-separator-devices"];

    for text_size in [8, 13, 25, 48] {
        let look = look_at_text_size(text_size);
        let mut sidebar = SidebarState::new(&look);
        if text_size >= 48 {
            sidebar.width.pane.set_width(320.0);
        }
        let host = MountedHost {
            sidebar,
            look,
            places: vec![
                Place::folder("home", "Home", IconName::Home),
                Place::trash("Trash", true),
            ],
            pins: vec![
                Pin::new("archive", "archive"),
                Pin::new("documents", "documents"),
            ],
            devices: vec![
                dev("sdd1")
                    .mounted(true)
                    .lock(LockState::Unlocked)
                    .release(Release::Eject),
                dev("sdc1")
                    .mounted(true)
                    .divider_before(true)
                    .release(Release::Eject),
                dev("busy").mounted(true).pending(true),
            ],
            intents: Vec::new(),
        };
        let mut rt = rune::Runtime::new(
            host,
            scaled_split_view,
            (420.0, 1200.0),
            rune::Env::default(),
        );
        settle_frames(&mut rt, 6);
        assert_full_rail_y_invariant(
            &mut rt,
            &all_keys,
            &separators,
            &format!("expanded text_size={text_size}"),
        );
    }

    // Collapsed sections also keep their heading positions invariant between Full and Rail.
    let look = look_at_text_size(13);
    let mut sidebar = SidebarState::new(&look);
    sidebar.pinned_collapsed = true;
    sidebar.devices_collapsed = true;
    let host = MountedHost {
        sidebar,
        look,
        places: vec![Place::folder("home", "Home", IconName::Home)],
        pins: vec![Pin::new("archive", "archive")],
        devices: vec![dev("sdd1").mounted(true)],
        intents: Vec::new(),
    };
    let mut rt = rune::Runtime::new(
        host,
        scaled_split_view,
        (420.0, 600.0),
        rune::Env::default(),
    );
    settle_frames(&mut rt, 6);
    assert_full_rail_y_invariant(
        &mut rt,
        &[
            "places-place-home",
            "places-heading-pinned",
            "places-heading-devices",
        ],
        &separators,
        "collapsed sections",
    );
}

#[test]
fn toggling_full_and_rail_preserves_vertical_positions_with_zero_pins_or_no_places() {
    // Zero pins + devices: only the DEVICES separator mounts, with zero Y shift across modes.
    let look = look_at_text_size(13);
    let host = MountedHost {
        sidebar: SidebarState::new(&look),
        look,
        places: vec![
            Place::folder("home", "Home", IconName::Home),
            Place::trash("Trash", false),
        ],
        pins: Vec::new(),
        devices: vec![dev("usb1").mounted(true), dev("usb2").mounted(false)],
        intents: Vec::new(),
    };
    let mut rt = rune::Runtime::new(
        host,
        scaled_split_view,
        (420.0, 600.0),
        rune::Env::default(),
    );
    settle_frames(&mut rt, 6);
    assert!(!mounted_key(&rt, "places-separator-pinned"));
    assert_full_rail_y_invariant(
        &mut rt,
        &[
            "places-place-home",
            "places-place-trash",
            "places-heading-devices",
            "places-device-usb1",
            "places-device-usb2",
        ],
        &["places-separator-devices"],
        "zero pins + devices",
    );

    // Zero places + pins + devices: no leading separator above PINNED, separator before DEVICES.
    let look = look_at_text_size(13);
    let host = MountedHost {
        sidebar: SidebarState::new(&look),
        look,
        places: Vec::new(),
        pins: vec![Pin::new("archive", "archive")],
        devices: vec![dev("usb1").mounted(true)],
        intents: Vec::new(),
    };
    let mut rt = rune::Runtime::new(
        host,
        scaled_split_view,
        (420.0, 600.0),
        rune::Env::default(),
    );
    settle_frames(&mut rt, 6);
    assert!(!mounted_key(&rt, "places-separator-pinned"));
    assert_full_rail_y_invariant(
        &mut rt,
        &[
            "places-heading-pinned",
            "places-pin-archive",
            "places-heading-devices",
            "places-device-usb1",
        ],
        &["places-separator-devices"],
        "zero places + pins + devices",
    );
}

fn hit_has_key<S: 'static>(rt: &rune::Runtime<S>, x: f32, y: f32, key: &str) -> bool {
    rt.elements_at_with(x, y, rune::Pick::new().transparent(true))
        .iter()
        .any(|p| p.path().split('/').any(|seg| seg == key))
}

#[test]
fn zero_pins_empty_drop_zone_fills_blank_space_in_full_and_rail_and_preserves_overflow_scroll() {
    let look = strata_kit::look::Look::default();
    let host = MountedHost {
        sidebar: SidebarState::new(&look),
        look: look.clone(),
        places: vec![
            Place::folder("home", "Home", IconName::Home),
            Place::trash("Trash", false),
        ],
        pins: Vec::new(),
        devices: Vec::new(),
        intents: Vec::new(),
    };
    let mut rt = rune::Runtime::new(
        host,
        scaled_split_view,
        (420.0, 600.0),
        rune::Env::default(),
    );
    settle_frames(&mut rt, 6);

    // Non-drag layout leaves empty PINNED completely unmounted.
    assert!(!mounted_key(&rt, "places-section-pinned"));
    assert!(!mounted_key(&rt, "places-band-0"));
    assert!(!rt.state.sidebar.scroll_bar.overflows());

    // Enter a local folder drag over the sidebar.
    rt.update(|h, _| {
        h.sidebar.pin_check.local = PinVerdict::Folders;
        h.sidebar.note_drag(&offer(DropActions::COPY, true, 1));
        h.sidebar
            .set_drop_hover(DropSite::Background, DropHover::Rejecting);
    });
    settle_frames(&mut rt, 40);

    for step in [Step::Full, Step::Rail] {
        rt.update(|h, _| h.sidebar.width.choose(step));
        settle_frames(&mut rt, 40);
        assert!(
            !rt.state.sidebar.scroll_bar.overflows(),
            "{step:?}: filling empty blank space must not trigger scroll overflow"
        );
        let [hx, hy, hw, hh] = element_rect(&rt, "places-heading-pinned");
        let [_, sy, _, sh] = element_rect(&rt, "places-scroll");
        let mid_x = hx + hw / 2.0;
        let below_heading = hy + hh + 40.0;
        let near_bottom = sy + sh - 10.0;
        assert!(
            hit_has_key(&rt, mid_x, below_heading, "places-band-0"),
            "{step:?}: 40 pt below PINNED heading must hit places-band-0"
        );
        assert!(
            hit_has_key(&rt, mid_x, near_bottom, "places-band-0"),
            "{step:?}: blank space near sidebar bottom must hit places-band-0"
        );

        // Accepting hover paints the insertion line immediately below PINNED, not mid-sidebar.
        rt.update(|h, _| {
            h.sidebar
                .set_drop_hover(DropSite::Gap(0), DropHover::Accepting);
        });
        settle_frames(&mut rt, 40);
        let [_, ly, _, lh] = element_rect(&rt, "line");
        assert!(
            ly >= hy + hh && ly + lh <= hy + hh + strata_kit::slots::sidebar::gap_open(&look),
            "{step:?}: insertion line must stay right below PINNED heading (heading bottom {}, line {ly}..{})",
            hy + hh,
            ly + lh
        );
    }

    // Full <-> Rail vertical alignment stays invariant while dragging with zero pins too.
    rt.update(|h, _| h.sidebar.width.choose(Step::Full));
    settle_frames(&mut rt, 40);
    assert_full_rail_y_invariant(
        &mut rt,
        &[
            "places-place-home",
            "places-place-trash",
            "places-heading-pinned",
        ],
        &["places-separator-pinned"],
        "zero pins while dragging",
    );

    // Ending the drag unmounts empty PINNED cleanly.
    rt.update(|h, _| h.sidebar.end_drag());
    settle_frames(&mut rt, 40);
    assert!(!mounted_key(&rt, "places-section-pinned"));
    assert!(!mounted_key(&rt, "places-band-0"));

    // Overflowing places list stays scrollable while empty PINNED is revealed during a drag.
    let places: Vec<Place> = (0..10)
        .map(|i| Place::folder(format!("p{i}"), format!("Place {i}"), IconName::Folder))
        .collect();
    let mut overflowing = rune::Runtime::new(
        MountedHost {
            sidebar: SidebarState::new(&look),
            look: look.clone(),
            places,
            pins: Vec::new(),
            devices: Vec::new(),
            intents: Vec::new(),
        },
        scaled_split_view,
        (420.0, 220.0),
        rune::Env::default(),
    );
    overflowing.update(|h, _| {
        h.sidebar.pin_check.local = PinVerdict::Folders;
        h.sidebar.note_drag(&offer(DropActions::COPY, true, 2));
        h.sidebar
            .set_drop_hover(DropSite::Background, DropHover::Rejecting);
    });
    settle_frames(&mut overflowing, 40);
    assert!(
        overflowing.state.sidebar.scroll_bar.overflows(),
        "overflowing places list must remain scrollable during empty-pin drag"
    );
    let [_, _, _, gap_h] = element_rect(&overflowing, "places-gap-0");
    assert!(
        gap_h >= strata_kit::slots::sidebar::row_height(&look),
        "empty pin gap must retain at least one row height when the sidebar overflows ({gap_h})"
    );
}

#[test]
fn zero_pins_with_devices_pins_below_heading_without_stealing_device_drops_or_showing_refused_line()
{
    let look = strata_kit::look::Look::default();
    let host = MountedHost {
        sidebar: SidebarState::new(&look),
        look: look.clone(),
        places: vec![Place::folder("home", "Home", IconName::Home)],
        pins: Vec::new(),
        devices: vec![dev("usb1").mounted(true)],
        intents: Vec::new(),
    };
    let mut rt = rune::Runtime::new(
        host,
        scaled_split_view,
        (420.0, 600.0),
        rune::Env::default(),
    );
    settle_frames(&mut rt, 40);

    rt.update(|h, _| {
        h.sidebar.pin_check.local = PinVerdict::Folders;
        h.sidebar.note_drag(&offer(DropActions::COPY, true, 1));
        h.sidebar
            .set_drop_hover(DropSite::Background, DropHover::Rejecting);
    });
    settle_frames(&mut rt, 40);

    let [hx, hy, hw, hh] = element_rect(&rt, "places-heading-pinned");
    let [dx, dy, dw, dh] = element_rect(&rt, "places-device-usb1");
    let device_y_before = dy;

    assert!(
        hit_has_key(&rt, hx + hw / 2.0, hy + hh + 20.0, "places-band-0"),
        "dropping in the revealed empty PINNED area above DEVICES must hit places-band-0"
    );
    assert!(
        !hit_has_key(&rt, dx + dw / 2.0, dy + dh / 2.0, "places-band-0"),
        "empty PINNED drop band must not overlap device rows"
    );
    assert!(
        hit_has_key(&rt, dx + dw / 2.0, dy + dh / 2.0, "places-device-usb1"),
        "device row must remain hittable below empty PINNED"
    );

    // Hovering Gap(0) shows the insertion line without shifting DEVICES vertically.
    rt.update(|h, _| {
        h.sidebar
            .set_drop_hover(DropSite::Gap(0), DropHover::Accepting);
    });
    settle_frames(&mut rt, 40);
    assert!(mounted_key(&rt, "line"));
    let [_, device_y_open, _, _] = element_rect(&rt, "places-device-usb1");
    assert!(
        (device_y_before - device_y_open).abs() <= 0.01,
        "hovering empty PINNED gap must not shift DEVICES ({device_y_before} vs {device_y_open})"
    );

    // A refused drag (e.g. plain file) suppresses the insertion line.
    rt.update(|h, _| {
        h.sidebar.pin_check.local = PinVerdict::Refused;
        h.sidebar.note_drag(&offer(DropActions::COPY, true, 2));
        h.sidebar
            .set_drop_hover(DropSite::Gap(0), DropHover::Accepting);
    });
    settle_frames(&mut rt, 40);
    assert!(
        !mounted_key(&rt, "line"),
        "refused drag must not show insertion line in empty PINNED gap"
    );
}
