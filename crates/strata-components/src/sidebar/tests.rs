// SPDX-License-Identifier: MIT

use std::borrow::Cow;
use std::rc::Rc;

use rune::{Cursor, Key, KeyEvent, Mods, PointerButton, Runtime};
use strata_kit::icons::IconName;
use strata_kit::look::{Look, LookParams};
use strata_kit::transparency::TransparencyParams;

use super::*;
use crate::contract::dnd::{DropAction, DropActions, DropHover, DropOffer, URI_LIST};

const DT: f64 = 1.0 / 60.0;

fn offer(actions: DropActions, local: bool, serial: u64) -> DropOffer {
    DropOffer::new(Rc::from([Cow::Borrowed(URI_LIST)]), actions)
        .local(local)
        .serial(serial)
}
fn dev(id: &str) -> Device {
    Device::new(id, id, IconName::Drive, "/")
}

struct Host {
    sb: SidebarState,
    look: Look,
    places: Vec<Place>,
    pins: Vec<Pin>,
    sections: Vec<PinSection>,
    devices: Vec<Device>,
    custom_sections: Vec<CustomSection>,
    current: Option<ItemId>,
    reorder: bool,
    tenxer: bool,
    stops: bool,
    confined: bool,
    releasing: &'static str,
    intents: Vec<SidebarIntent>,
    bg_drags: usize,
    file_drags: usize,
}
impl Host {
    fn new(look: Look) -> Self {
        Self {
            sb: SidebarState::new(&look),
            look,
            places: vec![Place::folder("home", "Home", IconName::Home)],
            pins: vec![Pin::new("docs", "Docs")],
            sections: Vec::new(),
            devices: vec![
                dev("mounted").mounted(true),
                dev("unmounted").mounted(false),
            ],
            custom_sections: Vec::new(),
            current: None,
            reorder: false,
            tenxer: false,
            stops: false,
            confined: false,
            releasing: "",
            intents: Vec::new(),
            bg_drags: 0,
            file_drags: 0,
        }
    }
}

struct Rig(Runtime<Host>);

impl Rig {
    fn new(h: Host, size: (f32, f32)) -> Self {
        let mut r = Self(Runtime::new(
            h,
            |h: &Host, _: &mut rune::Cx<Host>| {
                let data = SidebarData {
                    places: &h.places,
                    pins: &h.pins,
                    sections: &h.sections,
                    devices: &h.devices,
                    current: h.current.as_ref(),
                    labels: SidebarLabels {
                        pinned: "PINNED",
                        devices: "DEVICES",
                        rows: |n| format!("{n} items"),
                        device: DeviceLabels {
                            eject: "Eject",
                            unmount: "Unmount",
                            safely_remove: "Safely Remove",
                            unlock: "Unlock",
                            lock: "Lock",
                            releasing: h.releasing,
                        },
                    },
                };
                let sb = PlacesSidebar::new(&h.sb, |h: &mut Host| &mut h.sb, data)
                    .custom_sections(&h.custom_sections)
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
                let body = if h.stops {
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
                    let files = rune::col().grow(1.0).h_full().on_drag(
                        |h: &mut Host, d: &mut rune::Drag, _| {
                            if d.phase == rune::Phase::Down {
                                h.file_drags += 1
                            }
                        },
                    );
                    rune::row().w_full().h_full().child(sb).child(files)
                };
                rune_kit::root(body, Vec::new())
            },
            size,
            rune::Env::new(true, 1.0),
        ));
        r.settle(6);
        r
    }
    fn settle(&mut self, n: usize) -> bool {
        (0..n).fold(false, |_, _| self.0.frame(DT))
    }
    fn el(&self, k: &str) -> Option<rune::ElementInfo> {
        self.0
            .elements()
            .into_iter()
            .find(|e| !e.exiting && e.key.as_deref() == Some(k))
    }
    fn rect(&self, k: &str) -> [f32; 4] {
        self.el(k).expect(k).rect
    }
    fn mid(&self, k: &str) -> (f32, f32) {
        let v = self.el(k).expect(k).visible;
        (v[0] + v[2] / 2.0, v[1] + v[3] / 2.0)
    }
    fn click(&mut self, k: &str) {
        let (x, y) = self.mid(k);
        self.0.pointer_move(x, y);
        self.0.pointer_down(x, y);
        self.0.pointer_up(x, y);
        self.0.frame(DT);
    }
    fn button_click(&mut self, k: &str, button: PointerButton) {
        let (x, y) = self.mid(k);
        self.0.pointer_move(x, y);
        self.0.button_down(x, y, button);
        self.0.button_up(x, y, button);
        self.0.frame(DT);
    }
    fn foc(&self) -> Option<String> {
        self.0
            .elements()
            .into_iter()
            .find(|e| !e.exiting && e.focused)
            .and_then(|e| e.key)
    }
    fn focus(&mut self, k: &'static str) {
        self.0.update(move |_, tx| tx.focus(k, true));
        self.0.frame(DT);
    }
    fn press(&mut self, key: Key, shift: bool) {
        self.0.key(KeyEvent {
            key,
            mods: Mods {
                shift,
                ..Mods::default()
            },
        });
        self.0.frame(DT);
    }
    fn hit(&self, x: f32, y: f32, k: &str) -> bool {
        self.0
            .elements_at_with(x, y, rune::Pick::new().transparent(true))
            .iter()
            .any(|p| p.path().split('/').any(|s| s == k))
    }
    fn drag_x(&mut self, a: f32, b: f32) {
        self.0.pointer_move(a, 250.0);
        self.0.frame(DT);
        self.0.pointer_down(a, 250.0);
        self.0.frame(DT);
        self.0.pointer_move(b, 250.0);
        self.0.frame(DT);
        self.0.pointer_up(b, 250.0);
        self.0.frame(DT);
    }
    /// Drags `pin`'s row straight up or down to `y`, and gives back what the host heard.
    fn drag_pin(&mut self, pin: &str, y: f32) -> Vec<SidebarIntent> {
        let (x, from) = self.mid(&format!("places-pin-{pin}"));
        self.0.state.intents.clear();
        self.0.pointer_move(x, from);
        self.0.pointer_down(x, from);
        for step in [from + 9.0_f32.copysign(y - from), y] {
            self.0.pointer_move(x, step);
            self.0.frame(DT);
        }
        self.0.pointer_up(x, y);
        self.settle(40);
        std::mem::take(&mut self.0.state.intents)
    }
    fn start_drag(&mut self, verdict: PinVerdict, site: DropSite) {
        self.0.update(move |h, _| {
            h.sb.pin_check.local = verdict;
            h.sb.note_drag(&offer(DropActions::COPY, true, 1));
            h.sb.set_drop_hover(site, DropHover::Accepting);
        });
        self.settle(40);
    }
}

#[test]
fn dnd_rules_activation_row_drag_resize_grip_and_scrollbar() {
    let mut wait = PinCheck {
        unchecked: Unchecked::Wait,
        ..PinCheck::default()
    };
    let fo = offer(DropActions::COPY, false, 7);
    assert!(
        pin_action(
            &offer(DropActions::COPY | DropActions::MOVE, true, 1),
            PinVerdict::Unchecked
        ) == Some(DropAction::Copy)
            && !wait.shows(wait.verdict(&fo))
    );
    wait.foreign = Some((7, PinVerdict::Folders));
    assert!(wait.shows(wait.verdict(&fo)));

    // Activation (pointer, middle-click, eject, pending ignore, heading, keyboard) + row drag-reorder.
    let mut h = Host::new(Look::default());
    h.devices = vec![
        dev("usb").mounted(true).release(Release::Eject),
        dev("busy").mounted(true).pending(true),
    ];
    let mut r = Rig::new(h, (260.0, 500.0));
    let (hx, hy) = r.mid("places-place-home");
    r.click("places-place-home");
    r.0.button_down(hx, hy, PointerButton::Middle);
    r.0.button_up(hx, hy, PointerButton::Middle);
    r.0.frame(DT);
    r.click("places-device-busy");
    r.click("places-device-usb-eject");
    r.click("places-heading-devices");
    r.focus("places-place-home");
    r.press(Key::Enter, false);
    let home = ItemId::Place("home".into());
    assert_eq!(
        r.0.state.intents,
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
        ]
    );

    r.0.state.intents.clear();
    r.0.state.reorder = true;
    r.0.state.devices.clear();
    r.0.invalidate();
    r.settle(2);
    let (hx, hy) = r.mid("places-place-home");
    r.0.pointer_move(hx, hy);
    r.0.pointer_down(hx, hy);
    r.0.pointer_move(hx + 24.0, hy);
    r.0.frame(DT);
    r.0.pointer_move(360.0, hy);
    r.0.frame(DT);
    r.0.pointer_up(360.0, hy);
    r.0.frame(DT);
    assert!(
        r.0.state
            .intents
            .contains(&SidebarIntent::RowDragStart { item: home.clone() })
            && r.0.state.intents.last()
                == Some(&SidebarIntent::RowDragEnd {
                    item: home,
                    dropped_outside: Some([360.0, hy])
                })
            && !r
                .0
                .state
                .intents
                .iter()
                .any(|i| matches!(i, SidebarIntent::Open { .. }))
    );

    // Resize grip: drag, clamp, Escape cancel, double-click reset, confined, hidden omit.
    let mut r = Rig::new(
        Host {
            pins: Vec::new(),
            devices: Vec::new(),
            ..Host::new(Look::default())
        },
        (800.0, 500.0),
    );
    let def = r.0.state.sb.width.pane.default_width();
    r.0.pointer_move(def - 5.0, 250.0);
    r.0.frame(DT);
    assert_eq!(r.0.cursor(), Cursor::ResizeColumn);
    r.drag_x(def - 5.0, def + 35.0);
    assert_eq!(
        (r.0.state.sb.width.full_width(), r.0.state.bg_drags),
        (def + 40.0, 0)
    );
    r.drag_x(def + 37.0, def - 263.0);
    assert_eq!(r.0.state.sb.width.full_width(), MIN_WIDTH);
    r.0.pointer_move(MIN_WIDTH - 2.0, 250.0);
    r.0.pointer_down(MIN_WIDTH - 2.0, 250.0);
    r.0.frame(DT);
    r.0.pointer_move(MIN_WIDTH + 60.0, 250.0);
    r.0.frame(DT);
    r.press(Key::Escape, false);
    r.0.pointer_up(MIN_WIDTH + 60.0, 250.0);
    r.settle(40);
    assert_eq!(
        (r.0.state.sb.width.full_width(), r.0.state.sb.resizing),
        (MIN_WIDTH, false)
    );
    let rx = MIN_WIDTH - 3.0;
    r.0.pointer_move(rx, 250.0);
    r.0.pointer_down(rx, 250.0);
    r.0.pointer_up(rx, 250.0);
    r.0.frame(0.1);
    r.0.pointer_down(rx, 250.0);
    r.0.pointer_up(rx, 250.0);
    r.0.frame(DT);
    assert_eq!(r.0.state.sb.width.full_width(), def);
    r.0.state.confined = true;
    r.0.invalidate();
    r.settle(40);
    let e = r.0.state.sb.width.full_width();
    r.drag_x(e - 2.0, e + 38.0);
    r.drag_x(e + 2.0, e + 42.0);
    assert_eq!(
        (
            r.0.state.bg_drags,
            r.0.state.file_drags,
            r.0.state.sb.width.full_width()
        ),
        (1, 1, e)
    );
    r.drag_x(e - 0.5, e + 29.5);
    assert_eq!(r.0.state.sb.width.full_width(), e + 30.0);
    r.0.update(|h, _| h.sb.width.choose(Step::Hidden));
    r.settle(40);
    assert!(r.el("places-grip").is_none());

    // Overflow scrollbar: wheel, thumb drag, Rail/Hidden/Full transitions.
    let mut sh = Host::new(Look::default());
    sh.places = (0..6)
        .map(|i| Place::folder(format!("p{i}"), format!("P{i}"), IconName::Folder))
        .collect();
    sh.devices = (0..6)
        .map(|i| {
            dev(&format!("usb{i}"))
                .mounted(true)
                .release(Release::Eject)
        })
        .collect();
    let mut r = Rig::new(sh, (260.0, 220.0));
    assert!(r.0.state.sb.scroll_bar.overflows() && r.0.wake_deadline().is_none());
    let (lx, ly) = r.mid("places-place-p1");
    r.0.wheel(lx, ly, -80.0);
    r.settle(4);
    let y1 = r.0.state.sb.scroll_bar.pos().offset[1];
    let (tx, ty) = r.mid("thumb");
    r.0.pointer_move(tx, ty);
    r.0.pointer_down(tx, ty);
    r.0.frame(DT);
    r.0.pointer_move(tx, ty + 80.0);
    r.0.frame(DT);
    assert!(
        y1 > 0.0
            && r.0.state.sb.scroll_bar.is_dragging()
            && r.0.state.sb.scroll_bar.pos().offset[1] > y1
    );
    r.0.update(|h, _| h.sb.width.choose(Step::Rail));
    r.settle(40);
    assert!(!r.0.state.sb.scroll_bar.is_dragging());
    r.0.update(|h, _| h.sb.width.choose(Step::Hidden));
    assert!(!r.settle(40) && r.el("places-scrollbar").is_none());
    r.0.update(|h, _| h.sb.width.choose(Step::Full));
    assert!(!r.settle(120) && r.el("places-scrollbar").is_some());
}

#[test]
fn location_help_keeps_names_on_the_rail_and_leaves_places_alone() {
    let mut h = Host::new(Look::default());
    h.places = vec![Place::folder("home", "Home", IconName::Home).description("/home/me")];
    h.pins = vec![
        Pin::new("same", "/srv/work").description("/srv/work"),
        Pin::new("docs", "Docs").description("/srv/docs"),
        Pin::remote("share", "Work").description("smb://nas/work"),
    ];
    h.devices = vec![Device::new("usb", "Backup", IconName::Drive, "/media/usb")];
    let mut r = Rig::new(h, (460.0, 500.0));
    let rows = [
        ("places-pin-same", "/srv/work", "/srv/work"),
        ("places-pin-docs", "/srv/docs", "Docs — /srv/docs"),
        (
            "places-pin-share",
            "smb://nas/work",
            "Work — smb://nas/work",
        ),
        ("places-device-usb", "/media/usb", "Backup — /media/usb"),
    ];
    let hover = |r: &mut Rig, key: &str| {
        let (x, y) = r.mid(key);
        r.0.pointer_move(x, y);
        r.0.frame(DT);
        r.0.frame(r.0.help_delay + 0.1);
        r.0.help_tooltip().map(|(text, _)| text.to_owned())
    };
    for (key, path, _) in rows {
        assert_eq!(hover(&mut r, key).as_deref(), Some(path));
    }
    assert!(hover(&mut r, "places-place-home").is_none());

    r.0.update(|h, _| h.sb.width.choose(Step::Rail));
    r.settle(40);
    for (key, _, help) in rows {
        assert_eq!(hover(&mut r, key).as_deref(), Some(help));
    }
}

#[test]
fn dividers_focus_tenxer_pending_rail_and_zero_pins_drop_zone() {
    let mut h = Host::new(Look::default());
    h.pins.clear();
    h.current = Some(ItemId::Device("usb".into()));
    h.stops = true;
    h.releasing = "Writing data to the drive.";
    h.devices = vec![
        dev("vault")
            .divider_before(true)
            .mounted(false)
            .lock(LockState::Locked)
            .release(Release::Eject),
        Device::new("busy", "Slow USB", IconName::Drive, "/media/slow")
            .mounted(true)
            .release(Release::Eject)
            .pending(true),
        dev("usb")
            .divider_before(true)
            .mounted(true)
            .release(Release::Unmount),
    ];
    let mut r = Rig::new(h, (460.0, 500.0));
    let tree = r.0.accessibility_tree();
    let (_, row_n) = tree
        .nodes
        .iter()
        .find(|(_, n)| n.author_id() == Some("places-device-busy"))
        .unwrap();
    assert!(
        r.el("places-device-divider-vault").is_none()
            && r.el("places-device-divider-usb").is_some()
            && !r.el("places-device-busy").unwrap().focusable
            && r.el("places-device-busy-eject").is_none()
            && row_n.is_disabled()
            && row_n.description() == Some("Writing data to the drive.")
            && tree
                .nodes
                .iter()
                .any(|(_, n)| n.role() == rune::rune_a11y::Role::ProgressIndicator)
    );

    // Focus: Tab/Shift+Tab, arrows skipping pending, Enter, click keeps focus, tenxer, Rail omit.
    r.focus("places-device-vault");
    for (sh, want) in [
        (false, "places-device-vault-lock"),
        (false, "places-device-vault-eject"),
        (false, "after-control"),
        (true, "places-device-usb"),
    ] {
        r.press(Key::Tab, sh);
        assert_eq!(r.foc().as_deref(), Some(want));
    }
    r.focus("places-device-vault-lock");
    r.press(Key::Enter, false);
    r.0.update(|h, _| h.devices[0].lock = Some(LockState::Unlocked));
    r.settle(2);
    r.focus("places-device-vault-lock");
    r.press(Key::Enter, false);
    assert_eq!(
        r.0.state.intents,
        [
            SidebarIntent::Unlock("vault".into()),
            SidebarIntent::Lock("vault".into())
        ]
    );
    for (start, k, want) in [
        ("places-device-vault-lock", Key::Down, "places-device-usb"),
        ("places-device-usb-eject", Key::Up, "places-device-vault"),
        ("places-device-usb", Key::Home, "places-place-home"),
        ("places-place-home", Key::End, "places-device-usb"),
    ] {
        r.focus(start);
        r.press(k, false);
        assert_eq!(r.foc().as_deref(), Some(want));
    }
    r.focus("before-control");
    r.click("places-device-vault-lock");
    assert_eq!(r.foc().as_deref(), Some("before-control"));

    r.0.state.intents.clear();
    r.0.state.tenxer = true;
    r.0.invalidate();
    r.0.frame(DT);
    r.focus("places-device-vault");
    r.press(Key::Text("l".into()), false);
    r.press(Key::Text("j".into()), false);
    r.press(Key::Text("h".into()), false);
    assert!(
        r.foc().as_deref() == Some("places-device-usb")
            && r.0.state.intents
                == [
                    SidebarIntent::Open {
                        item: ItemId::Device("vault".into()),
                        via: Via::Keyboard
                    },
                    SidebarIntent::LeaveToFiles
                ]
    );

    r.0.update(|h, _| h.sb.width.choose(Step::Rail));
    r.settle(40);
    assert!(
        r.el("places-device-vault-lock").is_none()
            && r.el("places-device-busy").unwrap().help.as_deref()
                == Some("Slow USB — Writing data to the drive.")
    );
    r.focus("places-device-vault");
    r.press(Key::Tab, false);
    assert_eq!(r.foc().as_deref(), Some("after-control"));

    // Zero-pins empty drop zone fills blank space and respects devices below.
    let look = Look::default();
    let mut r = Rig::new(
        Host {
            pins: Vec::new(),
            devices: Vec::new(),
            ..Host::new(look.clone())
        },
        (420.0, 600.0),
    );
    assert!(r.el("places-section-pinned").is_none());
    r.start_drag(PinVerdict::Folders, DropSite::Background);
    let ([hx, hy, hw, hh], [_, sy, _, sh]) =
        (r.rect("places-heading-pinned"), r.rect("places-scroll"));
    assert!(
        !r.0.state.sb.scroll_bar.overflows()
            && r.hit(hx + hw / 2.0, sy + sh - 10.0, "places-band-0")
    );
    r.start_drag(PinVerdict::Folders, DropSite::Gap(Section::Pinned, 0));
    let [_, ly, _, lh] = r.rect("line");
    assert!(ly >= hy + hh && ly + lh <= hy + hh + strata_kit::slots::sidebar::gap_open(&look));
    r.0.update(|h, _| h.sb.end_drag());
    r.settle(40);
    assert!(r.el("places-section-pinned").is_none());
}

#[test]
fn overflowing_sidebar_wheels_to_a_device_whose_eject_stays_clickable() {
    let mut h = Host::new(Look::default());
    h.pins.clear();
    h.places = (0..6)
        .map(|i| Place::folder(format!("p{i}"), format!("Place {i}"), IconName::Folder))
        .collect();
    h.devices = (0..6)
        .map(|i| {
            dev(&format!("usb{i}"))
                .mounted(true)
                .release(Release::Eject)
        })
        .collect();
    let mut r = Rig::new(h, (260.0, 220.0));
    assert!(r.0.state.sb.scroll_bar.overflows() && r.0.wake_deadline().is_none());

    let (lx, ly) = r.mid("places-place-p1");
    r.0.wheel(lx, ly, -400.0);
    r.settle(8);
    r.click("places-device-usb0-eject");
    assert_eq!(r.0.state.intents, [SidebarIntent::Eject("usb0".into())]);
}

fn assert_sidebar_fill_on_step(r: &mut Rig, step: Step, want_fill: rune::Color, label: &str) {
    r.0.update(move |h, _| h.sb.width.choose(step));
    for frame in 0..20 {
        r.0.frame(DT);
        let el = r.el("places").expect("sidebar mounted");
        assert_eq!(el.fill, want_fill, "{label} {step:?} frame {frame} fill");
    }
}

#[test]
fn hidden_to_full_keeps_sidebar_fill_and_border_without_transparent_flash() {
    let transparent_look = Look::fallback(true).with_params(&LookParams {
        transparency: TransparencyParams {
            enabled: true,
            raised_percent: 10,
            ..TransparencyParams::default()
        },
        ..LookParams::default()
    });
    let cases = [
        ("dark opaque", Look::fallback(true), false),
        ("light opaque", Look::fallback(false), false),
        ("dark transparent", transparent_look, true),
    ];

    for (name, look, start_hidden) in cases {
        let want_fill = look.kit.c.bg_deep;
        let want_border = look.kit.c.border_base;
        let mut h = Host::new(look);
        if start_hidden {
            h.sb.width.choose(Step::Hidden);
        }
        let mut r = Rig::new(h, (460.0, 500.0));

        if !start_hidden {
            assert_sidebar_fill_on_step(&mut r, Step::Rail, want_fill, name);
            assert_sidebar_fill_on_step(&mut r, Step::Hidden, want_fill, name);
        }

        let hidden = r.el("places").expect("hidden sidebar mounted");
        assert_eq!(hidden.fill, want_fill, "{name} hidden fill");
        assert_eq!(hidden.border_color, None, "{name} hidden paints no border");
        assert!(
            r.el("places-scroll").is_none(),
            "{name} hidden unmounts scroll"
        );

        r.0.update(|h, _| h.sb.width.choose(Step::Full));
        for frame in 0..25 {
            r.0.frame(DT);
            let el = r.el("places").expect("reopened sidebar mounted");
            assert_eq!(el.fill, want_fill, "{name} Hidden->Full frame {frame} fill");
            assert_eq!(
                el.border_color,
                Some(want_border),
                "{name} Hidden->Full frame {frame} border"
            );
        }
    }
}

#[test]
fn selected_text_tokens_dress_only_the_open_locations_label() {
    let mut look = Look::fallback(true);
    let red = rune::Color::srgb(0xff0000);
    look.slots.sidebar.selected_text = Some(red);
    look.slots.sidebar.selected_weight = Some(700.0);
    let base = (look.kit.c.text_base, look.kit.ty.ui_compact.weight);
    let mut h = Host::new(look);
    h.devices = vec![dev("usb").mounted(true).release(Release::Eject)];
    h.current = Some(ItemId::Pin("docs".into()));
    let mut r = Rig::new(h, (360.0, 500.0));
    let label = |r: &Rig, text: &str| {
        let el = r.0.elements().into_iter();
        let mut labels = el.filter(|e| !e.exiting && e.key.as_deref() == Some("label"));
        let el = labels
            .find(|e| e.text.as_deref() == Some(text))
            .expect(text);
        (el.text_color.unwrap(), el.text_style.unwrap().weight)
    };
    assert_eq!(label(&r, "Docs"), (red, 700.0));
    assert_eq!(label(&r, "usb"), base);

    r.focus("places-device-usb-eject");
    r.settle(2);
    let tab_stop = r.0.state.sb.action_row.clone();
    assert_eq!(tab_stop, Some(ItemId::Device("usb".into())));
    assert_eq!(label(&r, "Docs"), (red, 700.0));
    assert_eq!(
        label(&r, "usb"),
        base,
        "the Tab stop is not the open location"
    );
}

#[test]
fn errored_remote_pin_renders_corner_error_chip_in_full_and_rail_modes() {
    let mut h = Host::new(Look::fallback(true));
    h.pins = vec![
        Pin::remote("ok-pin", "Healthy"),
        Pin::remote("bad-pin", "Broken").error(true),
    ];
    let mut r = Rig::new(h, (360.0, 500.0));
    let chip_count = |r: &Rig| {
        r.0.elements()
            .iter()
            .filter(|e| !e.exiting && e.key.as_deref() == Some(crate::thumbnails::ERROR_CHIP))
            .count()
    };
    assert_eq!(chip_count(&r), 1, "full sidebar shows one error chip");

    r.0.update(|h, _| h.sb.width.choose(Step::Rail));
    r.settle(40);
    assert_eq!(chip_count(&r), 1, "rail sidebar keeps the error chip");

    r.0.update(|h, _| h.pins[1].error = false);
    r.settle(4);
    assert_eq!(chip_count(&r), 0, "clearing error removes the chip");
}

/// PINNED's `docs`, then Work with `alpha` and the open `beta`, then the empty Later.
fn with_user_sections() -> Rig {
    let mut h = Host::new(Look::default());
    h.reorder = true;
    h.devices.clear();
    h.current = Some(ItemId::Pin("beta".into()));
    h.sections = vec![
        PinSection::new(
            7,
            "WORK",
            vec![Pin::new("alpha", "Alpha"), Pin::new("beta", "Beta")],
        )
        .name("Work"),
        PinSection::new(9, "LATER", Vec::new()).name("Later"),
    ];
    Rig::new(h, (260.0, 600.0))
}

#[test]
fn user_sections_list_in_order_ask_for_their_menu_and_fold_to_the_open_pin() {
    let mut r = with_user_sections();

    // The heading is named as typed, and the arrows walk the groups in draw order: an empty
    // section keeps its heading.
    assert_eq!(
        r.el("places-heading-custom-7").unwrap().label.as_deref(),
        Some("Work")
    );
    r.focus("places-place-home");
    for want in [
        "places-heading-pinned",
        "places-pin-docs",
        "places-heading-custom-7",
        "places-pin-alpha",
        "places-pin-beta",
        "places-heading-custom-9",
    ] {
        r.press(Key::Down, false);
        assert_eq!(r.foc().as_deref(), Some(want));
    }

    // A secondary press asks for the heading's menu; a press folds the section down to its
    // open pin, leaving PINNED alone.
    let (x, y) = r.mid("places-heading-custom-7");
    r.0.pointer_move(x, y);
    r.0.secondary_down(x, y);
    r.0.secondary_up(x, y);
    r.0.frame(DT);
    r.click("places-heading-custom-7");
    r.settle(4);
    let custom = Section::Custom(7);
    assert!(
        matches!(
            r.0.state.intents[..],
            [
                SidebarIntent::SectionMenu { section, .. },
                SidebarIntent::SectionToggled {
                    section: toggled,
                    collapsed: true
                }
            ] if section == custom && toggled == custom
        ),
        "{:?}",
        r.0.state.intents
    );
    let shown =
        |r: &Rig| ["alpha", "beta", "docs"].map(|p| r.el(&format!("places-pin-{p}")).is_some());
    assert_eq!(shown(&r), [false, true, true]);
    r.click("places-heading-custom-7");
    r.settle(4);
    assert_eq!(shown(&r), [true, true, true]);
    assert!(r.0.state.sb.custom_collapsed.is_empty());
}

#[test]
fn a_user_section_reorders_its_own_pins_and_opens_a_drop_gap_while_empty() {
    let mut r = with_user_sections();

    // A pin dragged past its neighbour moves within its own section.
    let ((ax, ay), (_, by)) = (r.mid("places-pin-alpha"), r.mid("places-pin-beta"));
    r.0.pointer_move(ax, ay);
    r.0.pointer_down(ax, ay);
    for y in [ay + 8.0, (ay + by) / 2.0, by + 6.0] {
        r.0.pointer_move(ax, y);
        r.0.frame(DT);
    }
    r.0.pointer_up(ax, by + 6.0);
    r.settle(4);
    assert!(
        r.0.state.intents.iter().any(|i| matches!(
            i,
            SidebarIntent::MovePin { section: Section::Custom(7), id, from: 0, to: 1, .. }
                if id == "alpha"
        )),
        "{:?}",
        r.0.state.intents
    );

    // A drag over the sidebar opens a drop gap under the empty section's heading.
    let gap = |r: &Rig| r.el("places-band-custom-9-0").is_some();
    assert!(!gap(&r));
    r.start_drag(PinVerdict::Folders, DropSite::Gap(Section::Custom(9), 0));
    assert!(gap(&r) && r.el("line").is_some());
    r.0.update(|h, _| h.sb.end_drag());
    r.settle(40);
    assert!(!gap(&r) && r.el("line").is_none());
}

#[test]
fn a_pin_dragged_out_of_its_section_lands_among_another_sections_pins() {
    let mut r = with_user_sections();
    let y = |r: &Rig, key: &str| r.mid(key).1;
    let gap = |section, index, before: Option<&str>, after: Option<&str>| Gap {
        section,
        index,
        before: before.map(str::to_owned),
        after: after.map(str::to_owned),
    };
    let (work, later) = (Section::Custom(7), Section::Custom(9));
    let between = (y(&r, "places-pin-alpha") + y(&r, "places-pin-beta")) / 2.0;
    let work_heading = y(&r, "places-heading-custom-7");

    // Over another section's rows the pin lands between them, over its heading before them,
    // and an empty section takes it under its heading.
    let cases = [
        ("docs", between, gap(work, 1, Some("alpha"), Some("beta"))),
        ("docs", work_heading, gap(work, 0, None, Some("alpha"))),
        (
            "alpha",
            y(&r, "places-heading-custom-9"),
            gap(later, 0, None, None),
        ),
        (
            "beta",
            y(&r, "places-heading-pinned"),
            gap(Section::Pinned, 0, None, Some("docs")),
        ),
    ];
    for (pin, to, want) in cases {
        let heard = r.drag_pin(pin, to);
        let item = ItemId::Pin(pin.into());
        let held_over = |i: &SidebarIntent| matches!(i, SidebarIntent::RowDragMove { across: Some(over), .. } if *over == want);
        let ended = SidebarIntent::RowDragEnd {
            item: item.clone(),
            dropped_outside: None,
        };
        let moved = SidebarIntent::MovePinAcross {
            item,
            gap: want.clone(),
        };
        assert!(
            heard.iter().any(held_over) && heard.ends_with(&[ended, moved]),
            "{pin}: {heard:?}"
        );
    }

    // Over its own heading the pin lands nowhere in the sidebar.
    let heard = r.drag_pin("alpha", work_heading);
    assert!(
        matches!(
            heard.last(),
            Some(SidebarIntent::RowDragEnd {
                dropped_outside: Some(_),
                ..
            })
        ),
        "{heard:?}"
    );

    // Folded, a section takes the pin after its last.
    r.click("places-heading-custom-7");
    r.settle(4);
    let heard = r.drag_pin("docs", y(&r, "places-heading-custom-7"));
    let item = ItemId::Pin("docs".into());
    let gap = gap(work, 2, Some("beta"), None);
    assert_eq!(
        heard.last(),
        Some(&SidebarIntent::MovePinAcross { item, gap }),
        "{heard:?}"
    );
}

#[test]
fn custom_section_visibility_collapse_state_and_keys() {
    let cases = [
        (CustomSection::new("a", "A").hide_when_empty(true), false),
        (
            CustomSection::new("a", "A")
                .hide_when_empty(true)
                .empty_text("Empty"),
            false,
        ),
        (
            CustomSection::new("a", "A")
                .hide_when_empty(true)
                .error_text("Daemon offline"),
            true,
        ),
        (
            CustomSection::new("a", "A")
                .hide_when_empty(true)
                .items(vec![CustomItem::new(
                    "node",
                    "Node",
                    RowIcon::Named("terminal".into()),
                )]),
            true,
        ),
        (CustomSection::new("a", "A").hide_when_empty(false), true),
    ];
    for (section, want_visible) in cases {
        assert_eq!(section.is_visible(), want_visible);
    }

    let mut state = SidebarState::default();
    let sec_a = "plug:net";
    let sec_b = "plug:other";
    assert!(!state.contributed_is_collapsed(sec_a));
    assert!(state.toggle_contributed(sec_a));
    assert!(state.contributed_is_collapsed(sec_a));
    assert!(!state.contributed_is_collapsed(sec_b));
    assert!(!state.toggle_contributed(sec_a));
    state.set_custom_collapsed("plug:net", true);
    assert!(state.contributed_is_collapsed(sec_a));

    let item = ItemId::Custom {
        section: "plug:net".into(),
        id: "srv-1".into(),
    };
    assert_eq!(item.id(), "srv-1");
    assert_eq!(item.key("places"), "places-custom-plug:net/srv-1");
}

fn sample_custom_sections(look: &Look) -> Vec<CustomSection> {
    let online = CustomItem::new("srv", "Server", RowIcon::Named("terminal".into()))
        .badge(CustomBadge::dot(look.kit.c.success.fg).text("SSH"))
        .description("100.64.0.1");
    let offline = CustomItem::new("off", "Laptop", RowIcon::Named("nonexistent-icon".into()))
        .disabled(true)
        .badge(CustomBadge::dot(look.kit.c.text_faint))
        .description("Offline");
    vec![
        CustomSection::new("plug:hidden", "HIDDEN").hide_when_empty(true),
        CustomSection::new("plug:net", "MESH")
            .hide_when_empty(true)
            .items(vec![online, offline]),
        CustomSection::new("plug:err", "STATUS")
            .hide_when_empty(true)
            .empty_text("No peers")
            .error_text("Daemon stopped"),
    ]
}

#[test]
fn custom_heading_emits_toggle_and_context_menu() {
    let look = Look::default();
    let work = PinSection::new(7, "Work", vec![Pin::new("alpha", "Alpha")]);
    let mut h = Host::new(look.clone());
    h.pins.clear();
    h.devices.clear();
    h.sections.push(work);
    h.custom_sections = sample_custom_sections(&look);
    let mut r = Rig::new(h, (260.0, 560.0));

    assert!(r.el("places-section-custom-plug:hidden").is_none());
    assert!(r.el("places-heading-custom-plug:net").is_some());
    assert!(r.el("places-custom-status-plug:err").is_some());
    assert!(r.0.state.sb.contributed_heading_box("plug:net").is_some());

    r.button_click("places-heading-custom-plug:net", PointerButton::Secondary);
    assert!(matches!(
        r.0.state.intents.as_slice(),
        [SidebarIntent::ContributedMenu {
            id,
            ..
        }] if id == "plug:net"
    ));
    r.0.state.intents.clear();

    r.click("places-heading-custom-plug:net");
    assert_eq!(
        r.0.state.intents,
        [SidebarIntent::ContributedToggled {
            id: "plug:net".into(),
            collapsed: true,
        }]
    );
    assert!(r.el("places-custom-plug:net/srv").is_none());
    assert!(r.el("places-pin-alpha").is_some());
    r.click("places-heading-custom-7");
    r.click("places-heading-custom-plug:net");
    assert!(r.el("places-custom-plug:net/srv").is_some());
    assert!(r.el("places-pin-alpha").is_none());
}

#[test]
fn custom_rows_handle_enabled_and_disabled_interactions_and_a11y() {
    let look = Look::default();
    let mut h = Host::new(look.clone());
    h.pins.clear();
    h.devices.clear();
    h.custom_sections = sample_custom_sections(&look);
    let mut r = Rig::new(h, (260.0, 560.0));

    let srv_key = "places-custom-plug:net/srv";
    let srv_item = ItemId::Custom {
        section: "plug:net".into(),
        id: "srv".into(),
    };
    let srv_el = r.el(srv_key).expect("enabled custom row");
    assert!(srv_el.focusable && srv_el.help.is_none());
    assert!(r.el("badge").is_some() && r.el("badge-dot").is_some() && r.el("badge-text").is_some());
    r.click(srv_key);
    r.button_click(srv_key, PointerButton::Middle);
    assert_eq!(
        r.0.state.intents,
        [
            SidebarIntent::Open {
                item: srv_item.clone(),
                via: Via::Pointer,
            },
            SidebarIntent::OpenInNewTab { item: srv_item },
        ]
    );
    r.0.state.intents.clear();

    let off_key = "places-custom-plug:net/off";
    let off_item = ItemId::Custom {
        section: "plug:net".into(),
        id: "off".into(),
    };
    let off_el = r.el(off_key).expect("disabled custom row");
    let tree = r.0.accessibility_tree();
    let (_, off_a11y) = tree
        .nodes
        .iter()
        .find(|(_, n)| n.author_id() == Some(off_key))
        .expect("disabled custom row a11y node");
    assert!(
        off_el.focusable
            && off_el.help.is_none()
            && off_a11y.is_disabled()
            && off_a11y.description() == Some("Offline")
            && r.0.state.sb.row_box(&off_item).is_some()
    );
    r.click(off_key);
    r.button_click(off_key, PointerButton::Middle);
    r.focus(off_key);
    r.press(Key::Enter, false);
    assert!(r.0.state.intents.is_empty());
    for open_menu in [
        (|r: &mut Rig| r.button_click("places-custom-plug:net/off", PointerButton::Secondary))
            as fn(&mut Rig),
        |r: &mut Rig| r.press(Key::ContextMenu, false),
    ] {
        open_menu(&mut r);
        assert!(matches!(
            r.0.state.intents.as_slice(),
            [SidebarIntent::ContextMenu { item: Some(item), .. }] if item == &off_item
        ));
        r.0.state.intents.clear();
    }
}

#[test]
fn custom_section_focus_order_tenxer_and_rail_tooltips() {
    let look = Look::default();
    let mut h = Host::new(look.clone());
    h.pins.clear();
    h.tenxer = true;
    h.devices = vec![dev("usb").mounted(true).release(Release::Eject)];
    h.custom_sections = sample_custom_sections(&look);
    let mut r = Rig::new(h, (260.0, 560.0));

    r.focus("places-device-usb-eject");
    for want in [
        "places-heading-custom-plug:net",
        "places-custom-plug:net/srv",
        "places-custom-plug:net/off",
    ] {
        r.press(Key::Down, false);
        assert_eq!(r.foc().as_deref(), Some(want));
    }
    r.focus("places-device-usb-eject");
    r.press(Key::End, false);
    assert_eq!(r.foc().as_deref(), Some("places-heading-custom-plug:err"));

    r.0.state.intents.clear();
    r.focus("places-custom-plug:net/off");
    r.press(Key::Text("l".into()), false);
    assert!(r.0.state.intents.is_empty());
    r.press(Key::Text("k".into()), false);
    // `tenxer_key` dispatches `Key::Up`/`Key::Down` via `Tx::send_key`, which drains on the next
    // frame when the test runtime has no `poll` hook.
    r.0.frame(DT);
    assert_eq!(r.foc().as_deref(), Some("places-custom-plug:net/srv"));
    r.focus("places-custom-plug:net/off");
    r.press(Key::Text("j".into()), false);
    r.0.frame(DT);
    assert_eq!(r.foc().as_deref(), Some("places-heading-custom-plug:err"));
    r.focus("places-custom-plug:net/off");
    r.press(Key::Text("h".into()), false);
    assert_eq!(r.0.state.intents, [SidebarIntent::LeaveToFiles]);

    r.0.update(|h, _| h.sb.width.choose(Step::Rail));
    r.settle(40);
    assert!(
        r.el("badge").is_none()
            && r.el("places-custom-status-plug:err").is_none()
            && r.el("places-custom-plug:net/srv").unwrap().help.as_deref() == Some("Server")
            && r.el("places-custom-plug:net/off").unwrap().help.as_deref()
                == Some("Laptop — Offline")
            && r.el("places-custom-plug:net/off").unwrap().focusable
    );
}

#[test]
fn visible_custom_section_prevents_empty_pins_from_filling_viewport() {
    let look = Look::default();
    let mut h = Host::new(look);
    h.pins.clear();
    h.devices.clear();
    h.custom_sections = vec![
        CustomSection::new("plug:empty", "EMPTY")
            .hide_when_empty(false)
            .empty_text("Nothing connected"),
    ];
    let mut r = Rig::new(h, (420.0, 600.0));
    assert!(r.el("places-custom-status-plug:empty").is_some());

    r.start_drag(PinVerdict::Folders, DropSite::Background);
    let [hx, hy, hw, _] = r.rect("places-heading-custom-plug:empty");
    let [_, sy, _, sh] = r.rect("places-scroll");
    let band = r.rect("places-band-0");
    assert!(
        band[1] + band[3] <= hy + 12.0 && !r.hit(hx + hw / 2.0, sy + sh - 10.0, "places-band-0"),
        "empty pin band {band:?} must not fill past custom heading y={hy}"
    );
}

#[test]
fn mounted_devices_render_usage_bars_with_semantic_thresholds_and_preserve_actions() {
    let look = Look::default();
    let mut h = Host::new(look.clone());
    h.pins.clear();
    h.devices = vec![
        Device::new("root", "Root", IconName::Drive, "/")
            .mounted(true)
            .usage(85, 100),
        Device::new("data", "Data", IconName::Drive, "/mnt/data")
            .mounted(true)
            .release(Release::Eject)
            .usage(40, 100),
        Device::new("full", "Full", IconName::Drive, "/mnt/full")
            .mounted(true)
            .usage(96, 100),
        Device::new("unmounted", "Phone", IconName::Drive, "/dev/bus/usb")
            .usage(50, 100)
            .mounted(false),
        Device::new("busy", "Busy", IconName::Drive, "/mnt/busy")
            .mounted(true)
            .usage(50, 100)
            .pending(true),
    ];
    let mut r = Rig::new(h, (360.0, 500.0));

    let fill_of = |r: &Rig, key: &str| r.el(&format!("{key}-usage-fill")).map(|n| n.fill);
    assert_eq!(
        fill_of(&r, "places-device-data"),
        Some(look.kit.c.border_active)
    );
    assert_eq!(
        fill_of(&r, "places-device-root"),
        Some(look.kit.c.warning.fg)
    );
    assert_eq!(
        fill_of(&r, "places-device-full"),
        Some(look.kit.c.danger.fg)
    );
    assert_eq!(fill_of(&r, "places-device-unmounted"), None);
    assert_eq!(fill_of(&r, "places-device-busy"), None);

    r.click("places-device-data-eject");
    r.click("places-device-root");
    assert_eq!(
        r.0.state.intents,
        [
            SidebarIntent::Eject("data".into()),
            SidebarIntent::Open {
                item: ItemId::Device("root".into()),
                via: Via::Pointer,
            },
        ]
    );

    r.0.update(|h, _| h.sb.width.choose(Step::Rail));
    r.settle(40);
    assert_eq!(fill_of(&r, "places-device-root"), None);
    assert_eq!(fill_of(&r, "places-device-data"), None);

    // Transitioning usage None -> Some keeps keyboard focus on inline device action buttons.
    r.0.update(|h, _| {
        h.sb.width.choose(Step::Full);
        h.devices[1].usage = None;
    });
    r.settle(40);
    r.focus("places-device-data-eject");
    assert_eq!(r.foc().as_deref(), Some("places-device-data-eject"));
    r.0.update(|h, _| {
        h.devices[1].usage = DeviceUsage::new(40, 100);
    });
    r.settle(2);
    assert_eq!(r.foc().as_deref(), Some("places-device-data-eject"));
    assert_eq!(
        fill_of(&r, "places-device-data"),
        Some(look.kit.c.border_active)
    );
}
