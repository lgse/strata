// SPDX-License-Identifier: MIT

use rune::{Cx, El, Env, Key, KeyEvent, Runtime, TextEdit, col, row, text_input};
use rune_kit::{Button, Checkbox, Kit};
use strata_kit::icons::IconName;
use strata_kit::look::{Look, LookParams};
use strata_kit::typography;

use super::keys::{Route, route};
use super::{
    ClosingShield, DialogShell, Focus, Measure, StrataDialog, Tone, limit_on_change,
    poll_standalone_closing_shields, text_area, trim_insertion,
};

const DT: f64 = 1.0 / 60.0;

fn look(text_size: u16) -> Look {
    Look::fallback(false).with_params(&LookParams {
        text_size,
        animations: false,
        ..Default::default()
    })
}
fn start<S: 'static>(state: S, view: fn(&S, &mut Cx<S>) -> El, vp: (f32, f32)) -> Runtime<S> {
    let mut rt = Runtime::new(state, view, vp, Env::new(false, 1.0));
    rt.frame(0.0);
    rt.frame(DT);
    rt
}
fn frames<S>(rt: &mut Runtime<S>, n: usize) {
    for _ in 0..n {
        rt.frame(DT);
    }
}
fn find<S>(rt: &Runtime<S>, k: &str) -> rune::ElementInfo {
    rt.elements()
        .into_iter()
        .find(|e| !e.exiting && e.key.as_deref() == Some(k))
        .expect(k)
}
fn foc<S>(rt: &Runtime<S>) -> Option<String> {
    rt.elements()
        .into_iter()
        .find(|e| !e.exiting && e.focused)
        .and_then(|e| e.key)
}
fn focus<S>(rt: &mut Runtime<S>, k: &'static str, vis: bool) {
    rt.update(move |_, tx| tx.focus(k, vis));
    rt.frame(DT);
}
fn click_xy<S>(rt: &mut Runtime<S>, x: f32, y: f32) {
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(DT);
}
fn send<S>(rt: &mut Runtime<S>, k: Key) {
    rt.key(KeyEvent::from(k));
    frames(rt, 2);
}

#[test]
fn route_limits_focus_directional_nav_and_responsive_body() {
    let f = ["d-skip", "d-secondary", "d-primary"]
        .map(String::from)
        .to_vec();
    for (ev, rep, fc, want) in [
        (
            KeyEvent::from(Key::Enter),
            false,
            Some("d-secondary"),
            Route::Press,
        ),
        (
            KeyEvent::from(Key::Enter),
            true,
            Some("d-primary"),
            Route::Consume,
        ),
        (
            KeyEvent::from(Key::Right),
            false,
            Some("d-skip"),
            Route::Focus(1),
        ),
    ] {
        assert_eq!(route(&ev, rep, fc, "d-dialog", &f), want);
    }

    let mut e = TextEdit::new("abÉÉÉcd");
    e.set_caret(8);
    trim_insertion(&mut e, 7, Measure::Bytes);
    assert_eq!(e.text, "abÉcd");

    let mut notes = TextEdit::new("");
    notes.focused = true;
    let mut rt = start(
        (notes, 0u32),
        |s: &(TextEdit, u32), _| {
            let k = Kit::neutral(false);
            let ta = text_area(&s.0, |s: &mut (TextEdit, u32)| &mut s.0)
                .label("Notes")
                .on_change(limit_on_change(
                    |s: &mut (TextEdit, u32)| &mut s.0,
                    |_| (4, Measure::Chars),
                ))
                .build(&k)
                .key("notes");
            col().child(ta).child(
                Button::new("OK")
                    .on_press(|s: &mut (TextEdit, u32)| s.1 += 1)
                    .build(&k)
                    .key("ok")
                    .default_button(),
            )
        },
        (400.0, 300.0),
    );
    for k in [
        Key::Text("a".into()),
        Key::Enter,
        Key::Text("bcde".into()),
        Key::Enter,
    ] {
        send(&mut rt, k);
    }
    assert_eq!((rt.state.0.text.as_str(), rt.state.1), ("a\nbc", 0));

    struct Case {
        open: bool,
        tone: Tone,
        initial: Focus,
        default_btn: bool,
        sec_on: bool,
        extra: bool,
        dir_body: bool,
        name: TextEdit,
        dismissed: u32,
        pressed: Vec<&'static str>,
    }
    impl Default for Case {
        fn default() -> Self {
            Self {
                open: true,
                tone: Tone::Accent,
                initial: Focus::Primary,
                default_btn: true,
                sec_on: true,
                extra: false,
                dir_body: false,
                name: TextEdit::new(""),
                dismissed: 0,
                pressed: Vec::new(),
            }
        }
    }
    fn view(s: &Case, _: &mut Cx<Case>) -> El {
        let lk = look(14);
        let mut layer = Vec::new();
        let mut d = StrataDialog::new("d", "Confirm?", |s: &mut Case| {
            s.dismissed += 1;
            s.open = false;
        })
        .open(s.open)
        .reduced_motion(true)
        .tone(s.tone)
        .initial_focus_ring(s.tone == Tone::Danger)
        .default_button(s.default_btn)
        .return_focus("opener")
        .secondary("Cancel", |s: &mut Case| {
            s.pressed.push("secondary");
            s.sec_on = false;
        })
        .secondary_enabled(s.sec_on)
        .primary("OK", |s: &mut Case| s.pressed.push("primary"))
        .initial_focus(s.initial.clone());
        if s.extra {
            d = d.action("extra", "Other", |s: &mut Case| s.pressed.push("extra"));
        }
        if s.dir_body {
            let inp = rune_kit::TextInput::new(&s.name)
                .label("Name")
                .on_edit(|s: &mut Case| &mut s.name)
                .build(&lk.kit)
                .key("d-name")
                .w_full();
            let btns = row()
                .w_full()
                .justify_end()
                .gap(12.0)
                .child(
                    Button::new("Left")
                        .on_press(|_: &mut Case| {})
                        .build(&lk.kit)
                        .key("body-left"),
                )
                .child(
                    Button::new("Right")
                        .on_press(|_: &mut Case| {})
                        .build(&lk.kit)
                        .key("body-right"),
                );
            d = d.child(col().w_full().gap(12.0).child(inp).child(btns));
        } else if s.name.focused {
            d = d.child(
                text_input(&s.name, lk.kit.ty.ui)
                    .single_line()
                    .key("name")
                    .label("Name")
                    .on_edit(|s: &mut Case| &mut s.name),
            );
        }
        d.build(&lk, &mut layer);
        rune_kit::root(
            col().child(Button::new("Open").build(&lk.kit).key("opener")),
            layer,
        )
    }

    // Escape focus return, default_button true/false, Tab chaining, Danger focus ring promotion & reopen.
    for (tone, vis) in [(Tone::Danger, true), (Tone::Accent, false)] {
        let mut rt = start(
            Case {
                open: false,
                tone,
                ..Default::default()
            },
            view,
            (600.0, 400.0),
        );
        focus(&mut rt, "opener", false);
        rt.update(|s, _| s.open = true);
        rt.frame(DT);
        assert!(find(&rt, "d-primary").focused && find(&rt, "d-primary").focus_visible == vis);
        if tone == Tone::Danger {
            send(&mut rt, Key::Left);
            focus(&mut rt, "d-primary", false);
            assert!(!find(&rt, "d-primary").focus_visible);
            send(&mut rt, Key::Escape);
            assert!(rt.state.dismissed == 1 && find(&rt, "opener").focused);
            focus(&mut rt, "opener", false);
            rt.update(|s, _| s.open = true);
            rt.frame(DT);
            assert!(find(&rt, "d-primary").focus_visible);
        }
    }
    for db in [true, false] {
        let mut name = TextEdit::new("");
        name.focused = true;
        let mut rt = start(
            Case {
                default_btn: db,
                name,
                ..Default::default()
            },
            view,
            (600.0, 400.0),
        );
        send(&mut rt, Key::Enter);
        assert_eq!(rt.state.pressed.len(), usize::from(db));
    }

    // secondary_enabled skips in arrows and rescues focus on disable.
    let mut rt = start(
        Case {
            sec_on: false,
            extra: true,
            ..Default::default()
        },
        view,
        (600.0, 400.0),
    );
    let disabled = |rt: &Runtime<Case>| {
        rt.accessibility_tree()
            .nodes
            .iter()
            .find(|(_, n)| n.author_id() == Some("d-secondary"))
            .unwrap()
            .1
            .is_disabled()
    };
    assert!(!find(&rt, "d-secondary").focusable && disabled(&rt));
    focus(&mut rt, "d-primary", true);
    send(&mut rt, Key::Left);
    assert_eq!(foc(&rt).as_deref(), Some("d-extra"));
    rt.update(|s, _| {
        s.extra = false;
        s.sec_on = true;
    });
    rt.frame(DT);
    focus(&mut rt, "d-primary", true);
    send(&mut rt, Key::Left);
    send(&mut rt, Key::Enter);
    assert!(disabled(&rt) && foc(&rt).as_deref() == Some("d-primary"));

    // Directional focus across body & footer while preserving text caret arrows.
    let mut name = TextEdit::new("hello");
    name.set_caret(5);
    let mut rt = start(
        Case {
            dir_body: true,
            name,
            ..Default::default()
        },
        view,
        (600.0, 420.0),
    );
    send(&mut rt, Key::Up);
    assert!(matches!(
        foc(&rt).as_deref(),
        Some("body-left" | "body-right")
    ));
    focus(&mut rt, "body-right", true);
    send(&mut rt, Key::Left);
    assert_eq!(foc(&rt).as_deref(), Some("body-left"));
    send(&mut rt, Key::Up);
    let caret = rt.state.name.focus;
    assert!(rt.state.name.focused);
    send(&mut rt, Key::Left);
    assert!(rt.state.name.focused && rt.state.name.focus < caret);
    send(&mut rt, Key::Down);
    assert!(rt.state.name.focused);
    send(&mut rt, Key::Tab);
    assert_eq!(foc(&rt).as_deref(), Some("body-left"));
    send(&mut rt, Key::Down);
    assert!(matches!(
        foc(&rt).as_deref(),
        Some("d-secondary" | "d-primary")
    ));

    // Responsive footer stack, title 2-line clamp + a11y label, body overflow scroll + Tab reveal.
    let long_title = format!("{}.txt", "super-long-name-".repeat(8));
    let lk = look(14);
    let mut rt = start(
        (true, false, long_title),
        |&(open, pinned, ref title): &(bool, bool, String), _| {
            let lk = look(14);
            let mut layer = Vec::new();
            StrataDialog::new("d", title.clone(), |s: &mut (bool, bool, String)| s.0 = false)
                .open(open)
                .title_elide_middle(true)
                .width(super::MESSAGE_WIDTH)
                .icon(IconName::Warning)
                .tone(Tone::Danger)
                .message("The identity of the remote computer (192.0.2.10:2222) is unknown. Verify the fingerprint outside Strata before continuing so no third party intercepts the connection.")
                .message("If the server did not provide a fingerprint, stop here and check with the administrator before trusting this host.")
                .child(Checkbox::new(pinned).label("Pin").on_toggle(|s: &mut (bool, bool, String)| s.1 = !s.1).build(&lk.kit).key("d-pin"))
                .action("reveal", "Show “locked.txt” in Folder", |_: &mut (bool, bool, String)| {})
                .action_accessible_label("reveal", "Show full in Folder")
                .secondary("Cancel", |s: &mut (bool, bool, String)| s.0 = false)
                .primary("Log In", |_: &mut (bool, bool, String)| {})
                .build(&lk, &mut layer);
            rune_kit::root(col(), layer)
        },
        (800.0, 720.0),
    );
    assert!(
        find(&rt, "d-reveal").label.as_deref() == Some("Show full in Folder")
            && find(&rt, "d-body-scrollbar").opacity == 0.0
    );
    rt.set_viewport((360.0, 290.0), 1.0);
    rt.frame(DT);
    rt.settle_all();
    frames(&mut rt, 3);
    let (rev, pri, title_el, sb) = (
        find(&rt, "d-reveal"),
        find(&rt, "d-primary"),
        find(&rt, "d-title"),
        find(&rt, "d-body-scrollbar"),
    );
    assert!(
        rev.rect[1] + rev.rect[3] <= pri.rect[1] + 0.5
            && title_el.text_cut
            && title_el.rect[3] <= 2.0 * typography::line_of(lk.ty.title) + 1.0
            && sb.opacity > 0.99
    );
    for _ in 0..6 {
        send(&mut rt, Key::Tab);
        if find(&rt, "d-pin").focused {
            break;
        }
    }
    let (body, pin) = (find(&rt, "d-body"), find(&rt, "d-pin"));
    assert!(
        pin.focused
            && pin.visible[3] >= pin.rect[3] - 0.5
            && pin.rect[1] + pin.rect[3] < body.rect[1] + body.rect[3] - 0.5
    );
}

#[test]
fn closing_shield_swallows_events_skips_instant_reopens_supersedes_and_isolates_types() {
    #[derive(Default)]
    struct S {
        open: bool,
        second: bool,
        anim: bool,
        instant: bool,
        freeze: bool,
        hosted: bool,
        shield: ClosingShield,
        dismissed: u32,
        primary: u32,
        under: u32,
        leaked: u32,
    }
    fn rt_for(anim: bool, instant: bool, hosted: bool) -> Runtime<S> {
        let mut rt = Runtime::new(
            S {
                anim,
                instant,
                hosted,
                ..Default::default()
            },
            |s: &S, cx: &mut Cx<S>| {
                if s.freeze {
                    cx.time_scale(0.0);
                }
                let mut lk = Look::fallback(false);
                lk.animations = s.anim;
                let home = Button::new("Home")
                    .on_press(|s: &mut S| s.under += 1)
                    .build(&lk.kit)
                    .key("under-home")
                    .size(120.0, 40.0)
                    .on_secondary_press(|s: &mut S, _, _| s.leaked += 1)
                    .on_middle_press(|s: &mut S, _| s.leaked += 1);
                let base = col()
                    .size(800.0, 600.0)
                    .gap(8.0)
                    .padding(16.0)
                    .on_wheel(|s: &mut S, _, _| {
                        s.leaked += 1;
                        true
                    })
                    .child(home)
                    .child(
                        Button::new("Opener")
                            .build(&lk.kit)
                            .key("opener")
                            .size(120.0, 40.0),
                    );
                let build_d = |layer: &mut Vec<El>, open: bool| {
                    let mut sh = DialogShell::new("d", "Delete?", |s: &mut S| {
                        s.dismissed += 1;
                        s.open = false;
                    })
                    .open(open)
                    .return_focus("opener")
                    .width(260.0)
                    .child(
                        Button::new("Confirm")
                            .on_press(|s: &mut S| s.primary += 1)
                            .build(&lk.kit)
                            .key("d-confirm"),
                    );
                    if s.instant {
                        sh = sh.instant();
                    }
                    sh.build(&lk, layer);
                };
                let mut layer = Vec::new();
                if s.hosted {
                    let shield_at = layer.len();
                    let ((), sh) = s.shield.scope::<S, _>(lk.animations, || {
                        if s.second {
                            DialogShell::new("s", "Settings", |s: &mut S| s.second = false)
                                .open(true)
                                .instant()
                                .width(260.0)
                                .child(
                                    Button::new("Apply")
                                        .on_press(|s: &mut S| s.primary += 10)
                                        .build(&lk.kit)
                                        .key("s-apply"),
                                )
                                .build(&lk, &mut layer);
                        }
                        if s.open {
                            build_d(&mut layer, true);
                        }
                    });
                    if let Some(sh) = sh {
                        let at = s.shield.insert_index(shield_at, layer.len());
                        layer.insert(at, sh);
                    }
                } else {
                    build_d(&mut layer, s.open);
                }
                rune_kit::root(base, layer).on_button(|s: &mut S, _, _| {
                    s.leaked += 1;
                    true
                })
            },
            (800.0, 600.0),
            Env::new(false, 1.0),
        );
        rt.poll = Some(|s: &mut S, clock, tx| {
            if s.hosted {
                s.shield.poll::<S>(clock, tx)
            } else {
                poll_standalone_closing_shields::<S>(clock, tx)
            }
        });
        rt.frame(0.0);
        rt
    }
    let has_sh = |rt: &Runtime<S>, hosted: bool| {
        let want = if hosted {
            super::CLOSING_SHIELD_KEY
        } else {
            "d-closing-shield"
        };
        rt.elements().iter().any(|e| e.key.as_deref() == Some(want))
    };
    let center = |rt: &Runtime<S>, k: &str| {
        let r = find(rt, k).rect;
        (r[0] + r[2] * 0.5, r[1] + r[3] * 0.5)
    };

    for hosted in [false, true] {
        let mut rt = rt_for(true, false, hosted);
        focus(&mut rt, "opener", true);
        let (hx, hy) = center(&rt, "under-home");
        rt.update(|s, _| s.open = true);
        frames(&mut rt, 20);
        assert!(has_sh(&rt, hosted));
        click_xy(&mut rt, hx, hy);
        assert!(!rt.state.open && rt.state.dismissed == 1 && foc(&rt).as_deref() == Some("opener"));
        rt.frame(0.02);
        click_xy(&mut rt, hx, hy);
        rt.secondary_down(hx, hy);
        rt.secondary_up(hx, hy);
        rt.button_down(hx, hy, rune::PointerButton::Middle);
        rt.button_up(hx, hy, rune::PointerButton::Middle);
        rt.wheel_event(rune::WheelEvent::new(0.0, -40.0).at(hx, hy));
        rt.frame(DT);
        assert_eq!(rt.state.under + rt.state.leaked, 0);
        frames(&mut rt, 30);
        assert!(!rt.animating && !has_sh(&rt, hosted) && rt.wake_deadline().is_none());
        click_xy(&mut rt, hx, hy);
        assert_eq!(rt.state.under, 1);
    }

    for (anim, instant) in [(false, false), (true, true)] {
        let mut rt = rt_for(anim, instant, true);
        let (hx, hy) = center(&rt, "under-home");
        rt.update(|s, _| s.open = true);
        rt.frame(DT);
        assert!(!has_sh(&rt, true));
        click_xy(&mut rt, hx, hy);
        rt.frame(0.02);
        click_xy(&mut rt, hx, hy);
        assert_eq!((rt.state.dismissed, rt.state.under), (1, 1));
    }

    // Reopen mid-close, supersede with instant dialog, frozen deadline, and per-type isolation.
    let mut rt = rt_for(true, false, true);
    let (hx, hy) = center(&rt, "under-home");
    rt.update(|s, _| s.open = true);
    frames(&mut rt, 20);
    click_xy(&mut rt, hx, hy);
    rt.frame(0.02);
    rt.update(|s, _| s.open = true);
    rt.frame(DT);
    let (cx, cy) = center(&rt, "d-confirm");
    click_xy(&mut rt, cx, cy);
    assert_eq!(rt.state.primary, 1);
    click_xy(&mut rt, hx, hy);
    rt.frame(0.02);
    rt.update(|s, _| s.second = true);
    rt.frame(DT);
    let (ax, ay) = center(&rt, "s-apply");
    click_xy(&mut rt, ax, ay);
    assert!(!has_sh(&rt, true) && rt.state.primary == 11);

    // Animated dialog stacked above an already-open instant dialog arms the shield above it,
    // blocks fall-through clicks until the fade settles, handles mid-fade reopen cleanly, and
    // disarms when the instant dialog closes and reopens mid-fade.
    rt.update(|s, _| s.open = true);
    frames(&mut rt, 20);
    assert!(has_sh(&rt, true) && rt.state.shield.is_above_instant());
    let (cx, cy) = center(&rt, "d-confirm");
    click_xy(&mut rt, cx, cy);
    assert_eq!(rt.state.primary, 12);
    click_xy(&mut rt, hx, hy);
    assert!(!rt.state.open && rt.state.second);
    rt.frame(0.02);
    assert!(has_sh(&rt, true) && rt.state.shield.is_above_instant());
    // An unrelated non-input commit mid-fade must not snap the instant-dialog cover to 0.0.
    rt.update(|_, _| {});
    rt.frame(DT);
    assert!(has_sh(&rt, true) && rt.state.shield.is_above_instant());
    click_xy(&mut rt, ax, ay);
    click_xy(&mut rt, hx, hy);
    assert!(rt.state.second && rt.state.primary == 12);

    // Reopen animated dialog mid-fade over Settings, confirm, dismiss again, then let fade settle.
    rt.update(|s, _| s.open = true);
    rt.frame(DT);
    click_xy(&mut rt, cx, cy);
    assert_eq!(rt.state.primary, 13);
    click_xy(&mut rt, hx, hy);
    rt.frame(0.02);
    click_xy(&mut rt, ax, ay);
    assert!(rt.state.second && rt.state.primary == 13);
    frames(&mut rt, 30);
    assert!(!has_sh(&rt, true) && !rt.state.shield.is_above_instant());
    click_xy(&mut rt, ax, ay);
    assert_eq!(rt.state.primary, 23);

    // Close both dialogs, then reopen the instant dialog mid-fade: shield disarms and outside click works.
    rt.update(|s, _| s.open = true);
    frames(&mut rt, 20);
    rt.update(|s, _| {
        s.open = false;
        s.second = false;
    });
    rt.frame(0.02);
    assert!(has_sh(&rt, true));
    rt.update(|s, _| s.second = true);
    rt.frame(DT);
    assert!(!has_sh(&rt, true) && !rt.state.shield.is_above_instant());
    click_xy(&mut rt, ax, ay);
    assert_eq!(rt.state.primary, 33);
    click_xy(&mut rt, hx, hy);
    assert!(!rt.state.second);

    let mut frozen = rt_for(true, false, false);
    frozen.update(|s, _| s.open = true);
    frames(&mut frozen, 20);
    frozen.update(|s, _| s.freeze = true);
    frozen.frame(DT);
    click_xy(&mut frozen, hx, hy);
    frames(&mut frozen, 22);
    assert!(has_sh(&frozen, false) && frozen.wake_deadline().is_some());
    frames(&mut frozen, 85);
    assert!(!has_sh(&frozen, false) && frozen.wake_deadline().is_none());

    struct Other;
    let mut primary = rt_for(true, false, false);
    primary.update(|s, _| s.open = true);
    frames(&mut primary, 20);
    click_xy(&mut primary, hx, hy);
    primary.frame(0.02);
    let mut other = Runtime::new(
        Other,
        |_, _| rune_kit::root(col(), Vec::new()),
        (400.0, 300.0),
        Env::new(false, 1.0),
    );
    other.poll = Some(|_, clock, tx| poll_standalone_closing_shields::<Other>(clock, tx));
    frames(&mut other, 35);
    assert!(other.wake_deadline().is_none());
    click_xy(&mut primary, hx, hy);
    assert_eq!(primary.state.under, 0);
}

#[test]
fn loading_spinner_aligns_with_header_close_button() {
    struct LoadingCase {
        title: &'static str,
        subtitle: Option<&'static str>,
        icon: bool,
        text_size: u16,
    }
    let cases = [
        LoadingCase {
            title: "Unlocking volume",
            subtitle: Some("31 GB Encrypted"),
            icon: true,
            text_size: 14,
        },
        LoadingCase {
            title: "Unlocking a very long encrypted external backup volume name",
            subtitle: Some("31 GB Encrypted"),
            icon: true,
            text_size: 14,
        },
        LoadingCase {
            title: "Unlocking volume",
            subtitle: Some("31 GB Encrypted"),
            icon: true,
            text_size: 20,
        },
        LoadingCase {
            title: "Working",
            subtitle: None,
            icon: false,
            text_size: 14,
        },
    ];
    for case in cases {
        let mut rt = start(
            case,
            |s: &LoadingCase, _| {
                let lk = look(s.text_size);
                let mut layer = Vec::new();
                let mut d = StrataDialog::new("unlock", s.title, |_: &mut LoadingCase| {})
                    .open(true)
                    .width(440.0)
                    .blocking(true)
                    .loading(Some(s.title.into()))
                    .message("Unlocking will continue in the background.")
                    .primary("Hide", |_: &mut LoadingCase| {})
                    .initial_focus(Focus::First)
                    .close_label("Close dialog");
                if let Some(sub) = s.subtitle {
                    d = d.subtitle(sub);
                }
                if s.icon {
                    d = d.icon(IconName::Lock);
                }
                d.build(&lk, &mut layer);
                rune_kit::root(col(), layer)
            },
            (720.0, 480.0),
        );
        frames(&mut rt, 3);
        let spinner = find(&rt, "unlock-loading").rect;
        let close = find(&rt, "unlock-close").rect;
        let spinner_cy = spinner[1] + spinner[3] * 0.5;
        let close_cy = close[1] + close[3] * 0.5;
        assert!(
            (spinner_cy - close_cy).abs() <= 0.5,
            "title={:?} text_size={}: spinner center y ({spinner_cy}) != close center y ({close_cy})",
            rt.state.title,
            rt.state.text_size,
        );
        assert!(
            spinner[0] + spinner[2] < close[0],
            "title={:?} text_size={}: spinner ({spinner:?}) overlaps close ({close:?})",
            rt.state.title,
            rt.state.text_size,
        );
        assert_eq!(foc(&rt).as_deref(), Some("unlock-primary"));
    }
}

#[derive(Clone, Copy)]
struct EntranceCase {
    animations: bool,
    reduced: bool,
    system_reduced: bool,
    instant: bool,
    expect_animated: bool,
}

struct EntranceState {
    open: bool,
    case: EntranceCase,
}

fn entrance_runtime(case: EntranceCase) -> Runtime<EntranceState> {
    let mut rt = Runtime::new(
        EntranceState { open: false, case },
        |s: &EntranceState, _| {
            let mut lk = Look::fallback(false);
            lk.animations = s.case.animations;
            let base = col().size(800.0, 600.0).child(
                Button::new("Open")
                    .on_press(|s: &mut EntranceState| s.open = true)
                    .build(&lk.kit)
                    .key("opener"),
            );
            let mut layer = Vec::new();
            let mut sh = DialogShell::new("d", "Dialog", |s: &mut EntranceState| s.open = false)
                .open(s.open)
                .return_focus("opener")
                .reduced_motion(s.case.reduced)
                .width(260.0)
                .child(
                    col()
                        .key("d-body")
                        .child(Button::new("Confirm").build(&lk.kit).key("d-confirm")),
                );
            if s.case.instant {
                sh = sh.instant();
            }
            sh.build(&lk, &mut layer);
            rune_kit::root(base, layer)
        },
        (800.0, 600.0),
        Env::new(case.system_reduced, 1.0),
    );
    rt.frame(0.0);
    rt.frame(DT);
    focus(&mut rt, "opener", false);
    rt
}

fn run_entrance_case(case: EntranceCase) {
    let mut rt = entrance_runtime(case);
    let keys = [
        super::BACKDROP_KEY,
        "d-layer",
        "d-dialog",
        "d-body",
        "d-confirm",
    ];
    for pass in [1u8, 2] {
        rt.key(KeyEvent::from(Key::Text(" ".into())));
        rt.frame(DT);
        if case.expect_animated {
            assert!(
                rt.animating && find(&rt, "d-layer").opacity < 0.5,
                "animated control should still fade in"
            );
            return;
        }
        assert!(
            !rt.animating,
            "pass {pass} anim={} reduced={} sys={} instant={}",
            case.animations, case.reduced, case.system_reduced, case.instant
        );
        for key in keys {
            let el = find(&rt, key);
            assert!(
                (el.opacity - 1.0).abs() < 1e-3,
                "pass {pass} {key} opacity={} anim={} reduced={} sys={} instant={}",
                el.opacity,
                case.animations,
                case.reduced,
                case.system_reduced,
                case.instant
            );
        }
        rt.key(KeyEvent::from(Key::Escape));
        rt.frame(DT);
        assert!(
            !rt.state.open
                && !rt.animating
                && rt
                    .elements()
                    .iter()
                    .all(|e| e.key.as_deref() != Some("d-dialog"))
        );
    }
}

#[test]
fn instant_and_reduced_motion_shells_mount_children_at_full_opacity() {
    let cases = [
        EntranceCase {
            animations: true,
            reduced: false,
            system_reduced: false,
            instant: true,
            expect_animated: false,
        },
        EntranceCase {
            animations: false,
            reduced: true,
            system_reduced: true,
            instant: true,
            expect_animated: false,
        },
        EntranceCase {
            animations: false,
            reduced: false,
            system_reduced: false,
            instant: false,
            expect_animated: false,
        },
        EntranceCase {
            animations: true,
            reduced: true,
            system_reduced: true,
            instant: false,
            expect_animated: false,
        },
        EntranceCase {
            animations: true,
            reduced: false,
            system_reduced: false,
            instant: false,
            expect_animated: true,
        },
    ];
    for case in cases {
        run_entrance_case(case);
    }
}
