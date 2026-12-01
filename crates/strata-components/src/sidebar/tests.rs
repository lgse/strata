// SPDX-License-Identifier: MIT

use std::borrow::Cow;
use std::rc::Rc;

use rune::{Cursor, Key, KeyEvent, Mods, PointerButton, Runtime};
use strata_kit::icons::IconName;
use strata_kit::look::Look;

use super::build::gap_at;
use super::*;
use crate::contract::dnd::{DropAction, DropActions, DropHover, DropOffer, URI_LIST};

fn offer(actions: DropActions, local: bool, serial: u64) -> DropOffer {
    DropOffer::new(Rc::from([Cow::Borrowed(URI_LIST)]), actions)
        .local(local)
        .serial(serial)
}
fn dev(id: &str) -> Device {
    Device::new(id, id, IconName::Drive, "/")
}
fn settle<S: 'static>(rt: &mut Runtime<S>, n: usize) -> bool {
    let mut a = false;
    for _ in 0..n {
        a = rt.frame(1.0 / 60.0);
    }
    a
}
fn el<S: 'static>(rt: &Runtime<S>, k: &str) -> Option<rune::ElementInfo> {
    rt.elements()
        .into_iter()
        .find(|e| !e.exiting && e.key.as_deref() == Some(k))
}
fn rect<S: 'static>(rt: &Runtime<S>, k: &str) -> [f32; 4] {
    el(rt, k).expect(k).rect
}
fn center<S: 'static>(rt: &Runtime<S>, k: &str) -> (f32, f32) {
    let e = el(rt, k).expect(k);
    (
        e.visible[0] + e.visible[2] / 2.0,
        e.visible[1] + e.visible[3] / 2.0,
    )
}
fn click_xy<S: 'static>(rt: &mut Runtime<S>, x: f32, y: f32) {
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(1.0 / 60.0);
}
fn click_key<S: 'static>(rt: &mut Runtime<S>, k: &str) {
    let (x, y) = center(rt, k);
    click_xy(rt, x, y);
}
fn focused<S: 'static>(rt: &Runtime<S>) -> Option<String> {
    rt.elements()
        .into_iter()
        .find(|e| !e.exiting && e.focused)
        .and_then(|e| e.key)
}
fn focus_on<S: 'static>(rt: &mut Runtime<S>, k: &'static str) {
    rt.update(move |_, tx| tx.focus(k, true));
    rt.frame(1.0 / 60.0);
}
fn press_key<S: 'static>(rt: &mut Runtime<S>, key: Key, shift: bool) {
    rt.key(KeyEvent {
        key,
        mods: Mods {
            shift,
            ..Mods::default()
        },
    });
    rt.frame(1.0 / 60.0);
}
fn hit_has<S: 'static>(rt: &Runtime<S>, x: f32, y: f32, k: &str) -> bool {
    rt.elements_at_with(x, y, rune::Pick::new().transparent(true))
        .iter()
        .any(|p| p.path().split('/').any(|s| s == k))
}

struct Host {
    sidebar: SidebarState,
    look: Look,
    places: Vec<Place>,
    pins: Vec<Pin>,
    devices: Vec<Device>,
    current: Option<ItemId>,
    reorder: bool,
    tenxer: bool,
    with_stops: bool,
    confined: bool,
    overlay: bool,
    releasing: &'static str,
    intents: Vec<SidebarIntent>,
    bg_drags: usize,
    file_drags: usize,
    ov_hits: usize,
}

impl Host {
    fn new(look: Look) -> Self {
        Self {
            sidebar: SidebarState::new(&look),
            look,
            places: vec![Place::folder("home", "Home", IconName::Home)],
            pins: vec![Pin::new("docs", "Docs")],
            devices: vec![
                dev("mounted").mounted(true),
                dev("unmounted").mounted(false),
            ],
            current: None,
            reorder: false,
            tenxer: false,
            with_stops: false,
            confined: false,
            overlay: false,
            releasing: "",
            intents: Vec::new(),
            bg_drags: 0,
            file_drags: 0,
            ov_hits: 0,
        }
    }
}

fn host_view(h: &Host, _: &mut rune::Cx<Host>) -> rune::El {
    let data = SidebarData {
        places: &h.places,
        pins: &h.pins,
        devices: &h.devices,
        current: h.current.as_ref(),
        labels: SidebarLabels {
            pinned: "PINNED",
            devices: "DEVICES",
            rows: |n| format!("{n} items"),
            device: DeviceLabels {
                eject: "Eject",
                unmount: "Unmount",
                unlock: "Unlock",
                lock: "Lock",
                releasing: h.releasing,
            },
        },
    };
    let sb = PlacesSidebar::new(&h.sidebar, |h: &mut Host| &mut h.sidebar, data)
        .reorder(h.reorder)
        .tenxer(h.tenxer)
        .confined_grip(h.confined)
        .on_background_drag(|h, d, _| {
            if d.phase == rune::Phase::Down {
                h.bg_drags += 1
            }
        })
        .on_intent(|h, i, _| h.intents.push(i))
        .build(&h.look);
    let mut layer = Vec::new();
    if h.overlay {
        let ov = rune::el()
            .absolute(h.sidebar.width.full_width() - 24.0, 200.0)
            .size(120.0, 120.0)
            .on_press(|h: &mut Host| h.ov_hits += 1);
        layer.push(ov);
    }
    let body = if h.with_stops {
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
            .child(sb)
            .child(stop("after-control"))
    } else {
        let files =
            rune::col()
                .grow(1.0)
                .h_full()
                .on_drag(|h: &mut Host, d: &mut rune::Drag, _| {
                    if d.phase == rune::Phase::Down {
                        h.file_drags += 1
                    }
                });
        rune::row().w_full().h_full().child(sb).child(files)
    };
    rune_kit::root(body, layer)
}

fn mount(h: Host, size: (f32, f32)) -> Runtime<Host> {
    let mut rt = Runtime::new(h, host_view, size, rune::Env::new(true, 1.0));
    settle(&mut rt, 6);
    rt
}

#[test]
fn width_cycle_and_pin_gap_dnd_rules() {
    let mut w = Width::default();
    let seq: Vec<_> = (0..3)
        .map(|_| {
            let s = (w.shown(), w.next_label());
            w.advance();
            s
        })
        .collect();
    assert_eq!(
        seq,
        [
            (Step::Full, "Compact sidebar"),
            (Step::Rail, "Hide sidebar"),
            (Step::Hidden, "Show sidebar")
        ]
    );
    w.advance();
    w.set_auto_rail(true);
    w.set_auto_rail(false);
    assert_eq!(w.shown(), Step::Rail);
    let mut w = Width::default();
    w.set_auto_rail(true);
    w.advance();
    assert_eq!(w.shown(), Step::Hidden);
    w.advance();
    assert_eq!(w.shown(), Step::Full);
    w.set_auto_rail(true);
    assert_eq!((w.shown(), w.chosen()), (Step::Rail, Step::Full));
    let mut h = Width::default().with_step(Step::Hidden);
    h.set_auto_rail(true);
    assert_eq!((h.shown(), h.auto_rail()), (Step::Hidden, false));
    let mut w = Width::new(40.0);
    assert_eq!(w.full_width(), MIN_WIDTH);
    w.pane.set_width(260.0);
    for _ in 0..3 {
        w.advance();
    }
    assert_eq!(w.full_width(), 260.0);

    for (acts, local, want) in [
        (
            DropActions::COPY | DropActions::MOVE,
            true,
            Some(DropAction::Copy),
        ),
        (DropActions::MOVE, true, Some(DropAction::Move)),
        (DropActions::COPY, false, Some(DropAction::Copy)),
        (DropActions::MOVE, false, None),
        (DropActions::LINK, false, None),
    ] {
        assert_eq!(
            pin_action(&offer(acts, local, 1), PinVerdict::Unchecked),
            want
        );
    }
    let refused = PinCheck {
        local: PinVerdict::Refused,
        ..PinCheck::default()
    };
    let lo = offer(DropActions::COPY, true, 3);
    assert!(
        !refused.shows(refused.verdict(&lo)) && pin_action(&lo, refused.verdict(&lo)).is_none()
    );

    let mut wait = PinCheck {
        unchecked: Unchecked::Wait,
        ..PinCheck::default()
    };
    let fo = offer(DropActions::COPY, false, 7);
    assert!(!wait.shows(wait.verdict(&fo)));
    wait.foreign = Some((6, PinVerdict::Folders));
    assert!(!wait.shows(wait.verdict(&fo)));
    wait.foreign = Some((7, PinVerdict::Folders));
    assert!(wait.shows(wait.verdict(&fo)));

    let mut s = SidebarState::default();
    s.pin_check.foreign = Some((9, PinVerdict::Refused));
    s.pin_check.local = PinVerdict::Folders;
    s.note_drag(&offer(DropActions::COPY, false, 9));
    assert_eq!(s.gap_verdict(), PinVerdict::Refused);
    s.note_drag(&offer(DropActions::COPY, true, 10));
    assert_eq!(s.gap_verdict(), PinVerdict::Folders);

    let row_site = DropSite::Item(ItemId::Pin("a".into()));
    s.set_drop_hover(row_site.clone(), DropHover::Accepting);
    s.set_drop_hover(DropSite::Gap(1), DropHover::Accepting);
    s.set_drop_hover(row_site, DropHover::Left);
    assert_eq!(
        s.drop_over(),
        Some(&(DropSite::Gap(1), DropHover::Accepting))
    );
    s.set_drop_hover(DropSite::Gap(1), DropHover::Left);
    assert!(!s.dragging());

    let pins = [Pin::new("a", "A"), Pin::new("b", "B")];
    assert_eq!(
        (gap_at(&pins, 0).before, gap_at(&pins, 0).after),
        (None, Some("a".into()))
    );
    assert_eq!(
        (gap_at(&pins, 1).before, gap_at(&pins, 1).after),
        (Some("a".into()), Some("b".into()))
    );
    assert_eq!(
        (gap_at(&pins, 2).before, gap_at(&pins, 2).after),
        (Some("b".into()), None)
    );

    let emit: Emit<SidebarState> = Rc::new(|_, _, _| {});
    let zone = |cfg: PinCheck, v| {
        super::drops::gap(|s: &mut SidebarState| s, &emit, gap_at(&[], 0), v, &cfg)
    };
    let o = offer(DropActions::COPY, false, 4);
    let wc = PinCheck {
        unchecked: Unchecked::Wait,
        ..PinCheck::default()
    };
    assert_eq!(
        zone(wc.clone(), PinVerdict::Unchecked).choose(&s, &o, Mods::default()),
        None
    );
    assert_eq!(
        zone(wc, PinVerdict::Folders).choose(&s, &o, Mods::default()),
        Some(DropAction::Copy)
    );
    assert_eq!(
        zone(PinCheck::default(), PinVerdict::Refused).choose(&s, &o, Mods::default()),
        None
    );
}

#[test]
fn activation_row_drag_resize_grip_and_scrollbar_lifecycle() {
    // 1. Pointer, middle-click, eject, pending ignore, heading toggle, keyboard Enter/Space, row drag.
    let mut h = Host::new(Look::default());
    h.devices = vec![
        dev("usb").mounted(true).release(Release::Eject),
        dev("unmounted").mounted(false),
        dev("busy").mounted(true).pending(true),
    ];
    let mut rt = mount(h, (260.0, 500.0));
    let (hx, hy) = center(&rt, "places-place-home");
    click_xy(&mut rt, hx, hy);
    rt.button_down(hx, hy, PointerButton::Middle);
    rt.button_up(hx, hy, PointerButton::Middle);
    rt.frame(1.0 / 60.0);
    let (ux, uy) = center(&rt, "places-device-unmounted");
    rt.button_down(ux, uy, PointerButton::Middle);
    rt.button_up(ux, uy, PointerButton::Middle);
    rt.frame(1.0 / 60.0);
    click_key(&mut rt, "places-device-busy");
    click_key(&mut rt, "places-device-usb-eject");
    click_key(&mut rt, "places-heading-devices");
    focus_on(&mut rt, "places-place-home");
    press_key(&mut rt, Key::Enter, false);
    press_key(&mut rt, Key::Text(" ".into()), false);
    let home = ItemId::Place("home".into());
    assert_eq!(
        rt.state.intents,
        [
            SidebarIntent::Open {
                item: home.clone(),
                via: Via::Pointer
            },
            SidebarIntent::OpenInNewTab { item: home.clone() },
            SidebarIntent::Eject("usb".into()),
            SidebarIntent::SectionToggled {
                section: Section::Devices,
                collapsed: true
            },
            SidebarIntent::Open {
                item: home.clone(),
                via: Via::Keyboard
            },
            SidebarIntent::Open {
                item: home.clone(),
                via: Via::Keyboard
            },
        ]
    );

    let mut dh = Host::new(Look::default());
    dh.reorder = true;
    dh.devices.clear();
    let mut drt = mount(dh, (260.0, 500.0));
    let (hx, hy) = center(&drt, "places-place-home");
    drt.pointer_move(hx, hy);
    drt.pointer_down(hx, hy);
    drt.pointer_move(hx + 24.0, hy);
    drt.frame(1.0 / 60.0);
    drt.pointer_move(360.0, hy);
    drt.frame(1.0 / 60.0);
    drt.pointer_up(360.0, hy);
    drt.frame(1.0 / 60.0);
    assert!(
        drt.state
            .intents
            .contains(&SidebarIntent::RowDragStart { item: home.clone() })
    );
    assert_eq!(
        drt.state.intents.last(),
        Some(&SidebarIntent::RowDragEnd {
            item: home,
            dropped_outside: Some([360.0, hy])
        })
    );
    assert!(
        !drt.state
            .intents
            .iter()
            .any(|i| matches!(i, SidebarIntent::Open { .. }))
    );

    // 2. Resize grip: wide/confined, clamp, Escape cancel, double-click reset, hidden omit, overlay wins.
    let drag_x = |rt: &mut Runtime<Host>, a: f32, b: f32| {
        rt.pointer_move(a, 250.0);
        rt.frame(1.0 / 60.0);
        rt.pointer_down(a, 250.0);
        rt.frame(1.0 / 60.0);
        rt.pointer_move(b, 250.0);
        rt.frame(1.0 / 60.0);
        rt.pointer_up(b, 250.0);
        rt.frame(1.0 / 60.0);
    };
    let mount_r = |confined, overlay| {
        let mut h = Host::new(Look::default());
        h.pins.clear();
        h.devices.clear();
        h.confined = confined;
        h.overlay = overlay;
        mount(h, (800.0, 500.0))
    };
    let mut rt = mount_r(false, false);
    let def = rt.state.sidebar.width.pane.default_width();
    drag_x(&mut rt, def + 2.0, def + 42.0);
    assert_eq!(
        (rt.state.file_drags, rt.state.sidebar.width.full_width()),
        (1, def)
    );
    rt.pointer_move(def - 5.0, 250.0);
    rt.frame(1.0 / 60.0);
    assert_eq!(rt.cursor(), Cursor::ResizeColumn);
    drag_x(&mut rt, def - 5.0, def + 35.0);
    assert_eq!(
        (rt.state.sidebar.width.full_width(), rt.state.bg_drags),
        (def + 40.0, 0)
    );
    drag_x(&mut rt, def + 37.0, def - 263.0);
    assert_eq!(rt.state.sidebar.width.full_width(), MIN_WIDTH);
    drag_x(&mut rt, MIN_WIDTH - 2.0, MIN_WIDTH + 498.0);
    assert_eq!(rt.state.sidebar.width.full_width(), MAX_WIDTH);

    rt.pointer_move(MAX_WIDTH - 2.0, 250.0);
    rt.pointer_down(MAX_WIDTH - 2.0, 250.0);
    rt.frame(1.0 / 60.0);
    rt.pointer_move(MAX_WIDTH - 62.0, 250.0);
    rt.frame(1.0 / 60.0);
    press_key(&mut rt, Key::Escape, false);
    rt.pointer_up(MAX_WIDTH - 62.0, 250.0);
    settle(&mut rt, 40);
    assert_eq!(
        (
            rt.state.sidebar.width.full_width(),
            rt.state.sidebar.resizing
        ),
        (MAX_WIDTH, false)
    );

    let rx = MAX_WIDTH - 3.0;
    rt.pointer_move(rx, 250.0);
    rt.pointer_down(rx, 250.0);
    rt.pointer_up(rx, 250.0);
    rt.frame(0.1);
    rt.pointer_down(rx, 250.0);
    rt.pointer_up(rx, 250.0);
    rt.frame(1.0 / 60.0);
    assert_eq!(rt.state.sidebar.width.full_width(), def);
    rt.update(|h, _| h.sidebar.width.choose(Step::Hidden));
    settle(&mut rt, 40);
    assert!(el(&rt, "places-grip").is_none());

    let mut conf = mount_r(true, false);
    let e = conf.state.sidebar.width.full_width();
    drag_x(&mut conf, e - 2.0, e + 38.0);
    drag_x(&mut conf, e + 2.0, e + 42.0);
    assert_eq!(
        (
            conf.state.bg_drags,
            conf.state.file_drags,
            conf.state.sidebar.width.full_width()
        ),
        (1, 1, e)
    );
    drag_x(&mut conf, e - 0.5, e + 29.5);
    assert_eq!(conf.state.sidebar.width.full_width(), e + 30.0);

    let mut ov = mount_r(false, true);
    drag_x(&mut ov, def - 3.0, def + 37.0);
    assert_eq!(
        (ov.state.ov_hits, ov.state.sidebar.width.full_width()),
        (1, def)
    );

    // 3. Overflow scrollbar: wheel, thumb drag, Rail/Hidden/Full transitions.
    let mut sh = Host::new(Look::default());
    sh.places = (0..6)
        .map(|i| Place::folder(format!("p{i}"), format!("P{i}"), IconName::Folder))
        .collect();
    sh.pins = (0..6)
        .map(|i| Pin::new(format!("pin{i}"), format!("Pin{i}")))
        .collect();
    sh.devices = (0..6)
        .map(|i| {
            dev(&format!("usb{i}"))
                .mounted(true)
                .release(Release::Eject)
        })
        .collect();
    let mut rt = mount(sh, (260.0, 220.0));
    assert!(rt.state.sidebar.scroll_bar.overflows() && rt.wake_deadline().is_none());
    let (lx, ly) = center(&rt, "places-place-p1");
    rt.wheel(lx, ly, -80.0);
    settle(&mut rt, 4);
    let y1 = rt.state.sidebar.scroll_bar.pos().offset[1];
    assert!(y1 > 0.0);
    let (tx, ty) = center(&rt, "thumb");
    rt.pointer_move(tx, ty);
    rt.pointer_down(tx, ty);
    rt.frame(1.0 / 60.0);
    rt.pointer_move(tx, ty + 80.0);
    rt.frame(1.0 / 60.0);
    assert!(
        rt.state.sidebar.scroll_bar.is_dragging()
            && rt.state.sidebar.scroll_bar.pos().offset[1] > y1
    );

    rt.update(|h, _| h.sidebar.width.choose(Step::Rail));
    settle(&mut rt, 40);
    assert!(!rt.state.sidebar.scroll_bar.is_dragging());
    let (rlx, rly) = center(&rt, "places");
    rt.wheel(rlx, rly, 400.0);
    settle(&mut rt, 10);
    click_key(&mut rt, "places-place-p0");
    assert_eq!(
        rt.state.intents,
        [SidebarIntent::Open {
            item: ItemId::Place("p0".into()),
            via: Via::Pointer
        }]
    );
    rt.update(|h, _| h.sidebar.width.choose(Step::Hidden));
    assert!(!settle(&mut rt, 40) && el(&rt, "places-scrollbar").is_none());
    rt.update(|h, _| h.sidebar.width.choose(Step::Full));
    assert!(
        !settle(&mut rt, 120)
            && el(&rt, "places-scrollbar").is_some()
            && rt.wake_deadline().is_none()
    );
}

#[test]
fn device_dividers_keyboard_nav_tenxer_pending_rail_and_zero_pins_drop_zone() {
    // 1. Device dividers & keyboard nav across dividers.
    let mut h = Host::new(Look::default());
    h.pins.clear();
    h.devices = vec![
        dev("d1a").divider_before(true),
        dev("d1b"),
        dev("d2").divider_before(true),
    ];
    let mut rt = mount(h, (260.0, 600.0));
    assert!(
        el(&rt, "places-device-divider-d1a").is_none()
            && el(&rt, "places-device-divider-d2").is_some()
    );
    let a11y = rt.accessibility_tree();
    let (_, hnode) = a11y
        .nodes
        .iter()
        .find(|(_, n)| n.label() == Some("DEVICES"))
        .unwrap();
    assert_eq!(hnode.description(), Some("3 items"));
    focus_on(&mut rt, "places-device-d1a");
    for (k, want) in [
        (Key::Down, "places-device-d1b"),
        (Key::Down, "places-device-d2"),
        (Key::Home, "places-place-home"),
        (Key::End, "places-device-d2"),
    ] {
        press_key(&mut rt, k, false);
        assert_eq!(focused(&rt).as_deref(), Some(want));
    }
    rt.update(|h, _| h.sidebar.devices_collapsed = true);
    settle(&mut rt, 10);
    assert!(el(&rt, "places-device-divider-d2").is_none());

    // 2. Device action keyboard Tab/Shift+Tab, arrows skipping pending, Enter/Space, Rail omit, and tenxer keys.
    let nav_host = |tenxer: bool| {
        let mut h = Host::new(Look::default());
        h.pins.clear();
        h.current = Some(ItemId::Device("usb".into()));
        h.tenxer = tenxer;
        h.with_stops = true;
        h.devices = vec![
            dev("vault")
                .mounted(false)
                .lock(LockState::Locked)
                .release(Release::Eject),
            dev("busy").mounted(true).pending(true),
            dev("usb").mounted(true).release(Release::Unmount),
            dev("plain").mounted(true),
        ];
        mount(h, (460.0, 500.0))
    };
    let mut rt = nav_host(false);
    focus_on(&mut rt, "places-device-vault");
    for want in [
        "places-device-vault-lock",
        "places-device-vault-eject",
        "after-control",
    ] {
        press_key(&mut rt, Key::Tab, false);
        assert_eq!(focused(&rt).as_deref(), Some(want));
    }
    press_key(&mut rt, Key::Tab, true);
    assert_eq!(focused(&rt).as_deref(), Some("places-device-usb"));
    focus_on(&mut rt, "places-device-vault-eject");
    for want in [
        "places-device-vault-lock",
        "places-device-vault",
        "before-control",
    ] {
        press_key(&mut rt, Key::Tab, true);
        assert_eq!(focused(&rt).as_deref(), Some(want));
    }

    focus_on(&mut rt, "places-device-vault-lock");
    press_key(&mut rt, Key::Enter, false);
    press_key(&mut rt, Key::Text(" ".into()), false);
    press_key(&mut rt, Key::Tab, false);
    press_key(&mut rt, Key::Enter, false);
    rt.update(|h, _| h.devices[0].lock = Some(LockState::Unlocked));
    settle(&mut rt, 2);
    focus_on(&mut rt, "places-device-vault-lock");
    press_key(&mut rt, Key::Enter, false);
    assert_eq!(
        rt.state.intents,
        [
            SidebarIntent::Unlock("vault".into()),
            SidebarIntent::Unlock("vault".into()),
            SidebarIntent::Eject("vault".into()),
            SidebarIntent::Lock("vault".into()),
        ]
    );

    for (start, k, want) in [
        ("places-device-vault-lock", Key::Down, "places-device-usb"),
        ("places-device-usb-eject", Key::Up, "places-device-vault"),
        (
            "places-device-vault-eject",
            Key::Up,
            "places-heading-devices",
        ),
    ] {
        focus_on(&mut rt, start);
        press_key(&mut rt, k, false);
        assert_eq!(focused(&rt).as_deref(), Some(want));
    }
    focus_on(&mut rt, "before-control");
    click_key(&mut rt, "places-device-vault-lock");
    assert_eq!(focused(&rt).as_deref(), Some("before-control"));

    rt.update(|h, _| h.sidebar.width.choose(Step::Rail));
    settle(&mut rt, 40);
    assert!(el(&rt, "places-device-vault-lock").is_none());
    focus_on(&mut rt, "places-device-vault");
    press_key(&mut rt, Key::Tab, false);
    assert_eq!(focused(&rt).as_deref(), Some("after-control"));

    let mut tx = nav_host(true);
    focus_on(&mut tx, "places-device-vault");
    press_key(&mut tx, Key::Text("l".into()), false);
    press_key(&mut tx, Key::Text("j".into()), false);
    tx.frame(1.0 / 60.0);
    assert_eq!(focused(&tx).as_deref(), Some("places-device-usb"));
    focus_on(&mut tx, "places-device-vault");
    press_key(&mut tx, Key::Tab, false);
    press_key(&mut tx, Key::Text("l".into()), false);
    focus_on(&mut tx, "places-device-usb-eject");
    press_key(&mut tx, Key::Text("k".into()), false);
    assert_eq!(focused(&tx).as_deref(), Some("places-device-vault"));
    press_key(&mut tx, Key::Text("h".into()), false);
    assert_eq!(
        tx.state.intents,
        [
            SidebarIntent::Open {
                item: ItemId::Device("vault".into()),
                via: Via::Keyboard
            },
            SidebarIntent::Unlock("vault".into()),
            SidebarIntent::LeaveToFiles,
        ]
    );

    // 3. Pending row a11y progressbar & Rail tooltip; Full <-> Rail vertical stability.
    const REL: &str = "Writing data to the drive.";
    let mut ph = Host::new(Look::fallback(true));
    ph.releasing = REL;
    ph.places = vec![
        Place::folder("home", "Home", IconName::Home),
        Place::trash("Trash", true),
    ];
    ph.devices = vec![
        Device::new("busy", "Slow USB", IconName::Drive, "/media/slow")
            .mounted(true)
            .release(Release::Eject)
            .pending(true),
    ];
    let mut rt = mount(ph, (320.0, 600.0));
    let keys = [
        "places-place-home",
        "places-heading-pinned",
        "places-pin-docs",
        "places-heading-devices",
        "places-device-busy",
    ];
    let full_y: Vec<_> = keys.iter().map(|&k| rect(&rt, k)[1]).collect();
    assert!(
        !el(&rt, "places-device-busy").unwrap().focusable
            && el(&rt, "places-device-busy-eject").is_none()
    );
    let tree = rt.accessibility_tree();
    let (_, row_n) = tree
        .nodes
        .iter()
        .find(|(_, n)| n.author_id() == Some("places-device-busy"))
        .unwrap();
    assert!(row_n.is_disabled() && row_n.description() == Some(REL));
    assert!(tree.nodes.iter().any(
        |(_, n)| n.role() == rune::accesskit::Role::ProgressIndicator && n.label() == Some(REL)
    ));
    rt.update(|h, _| h.sidebar.width.choose(Step::Rail));
    settle(&mut rt, 40);
    for (y0, &k) in full_y.iter().zip(&keys) {
        assert!((y0 - rect(&rt, k)[1]).abs() <= 0.01);
    }
    assert_eq!(
        el(&rt, "places-device-busy").unwrap().help.as_deref(),
        Some("Slow USB — Writing data to the drive.")
    );

    // 4. Zero-pins empty drop zone fills blank space and respects devices below.
    let look = Look::default();
    let start_drag = |rt: &mut Runtime<Host>, verdict: PinVerdict, site: DropSite| {
        rt.update(move |h, _| {
            h.sidebar.pin_check.local = verdict;
            h.sidebar.note_drag(&offer(DropActions::COPY, true, 1));
            h.sidebar.set_drop_hover(site, DropHover::Accepting);
        });
        settle(rt, 40);
    };
    let mut h = Host::new(look.clone());
    h.pins.clear();
    h.devices.clear();
    let mut rt = mount(h, (420.0, 600.0));
    assert!(el(&rt, "places-section-pinned").is_none());
    start_drag(&mut rt, PinVerdict::Folders, DropSite::Background);
    for step in [Step::Full, Step::Rail] {
        rt.update(|h, _| h.sidebar.width.choose(step));
        settle(&mut rt, 40);
        let [hx, hy, hw, hh] = rect(&rt, "places-heading-pinned");
        let [_, sy, _, sh] = rect(&rt, "places-scroll");
        assert!(
            !rt.state.sidebar.scroll_bar.overflows()
                && hit_has(&rt, hx + hw / 2.0, sy + sh - 10.0, "places-band-0")
        );
        start_drag(&mut rt, PinVerdict::Folders, DropSite::Gap(0));
        let [_, ly, _, lh] = rect(&rt, "line");
        assert!(ly >= hy + hh && ly + lh <= hy + hh + strata_kit::slots::sidebar::gap_open(&look));
    }
    rt.update(|h, _| h.sidebar.end_drag());
    settle(&mut rt, 40);
    assert!(el(&rt, "places-section-pinned").is_none());

    let mut wd = Host::new(look);
    wd.pins.clear();
    wd.devices = vec![dev("usb1").mounted(true)];
    let mut rt = mount(wd, (420.0, 600.0));
    start_drag(&mut rt, PinVerdict::Folders, DropSite::Background);
    let [hx, hy, hw, hh] = rect(&rt, "places-heading-pinned");
    let [dx, dy, dw, dh] = rect(&rt, "places-device-usb1");
    assert!(hit_has(&rt, hx + hw / 2.0, hy + hh + 20.0, "places-band-0"));
    assert!(
        !hit_has(&rt, dx + dw / 2.0, dy + dh / 2.0, "places-band-0")
            && hit_has(&rt, dx + dw / 2.0, dy + dh / 2.0, "places-device-usb1")
    );
    start_drag(&mut rt, PinVerdict::Folders, DropSite::Gap(0));
    assert!(el(&rt, "line").is_some() && (rect(&rt, "places-device-usb1")[1] - dy).abs() <= 0.01);
    start_drag(&mut rt, PinVerdict::Refused, DropSite::Gap(0));
    assert!(el(&rt, "line").is_none());
}
