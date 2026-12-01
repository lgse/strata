// SPDX-License-Identifier: MIT

use rune::{Color, Cx, El, Env, Key, KeyEvent, Mods, Runtime, TextEdit, col, row, text_input};
use rune_kit::{Button, Checkbox, Kit};
use strata_kit::icons::{self, IconName};
use strata_kit::look::{Look, LookParams};
use strata_kit::typography;

use super::keys::{Route, route};
use super::text::{attach_leading_bullets, korean_word_ranges};
use super::{
    ClosingShield, DialogShell, EntryIcon, Focus, Measure, StrataDialog, Tone, fit,
    keep_words_whole, limit_on_change, poll_standalone_closing_shields, remaining, text_area,
    trim_insertion, trim_to_fit,
};
use crate::contract::{EntryKind, OwnedGlyph};
use crate::thumbnails::GLYPH;

fn key(k: Key) -> KeyEvent {
    KeyEvent {
        key: k,
        mods: Mods::default(),
    }
}
fn look_sized(text_size: u16) -> Look {
    Look::fallback(false).with_params(&LookParams {
        text_size,
        animations: false,
        ..LookParams::default()
    })
}
fn start_rt<S: 'static>(state: S, view: fn(&S, &mut Cx<S>) -> El, vp: (f32, f32)) -> Runtime<S> {
    let mut rt = Runtime::new(state, view, vp, Env::new(false, 1.0));
    rt.frame(0.0);
    rt.frame(1.0 / 60.0);
    rt
}
fn find_el<S>(rt: &Runtime<S>, k: &str) -> rune::ElementInfo {
    rt.elements()
        .into_iter()
        .find(|e| !e.exiting && e.key.as_deref() == Some(k))
        .expect(k)
}
fn focused_key<S>(rt: &Runtime<S>) -> Option<String> {
    rt.elements()
        .into_iter()
        .find(|e| !e.exiting && e.focused)
        .and_then(|e| e.key)
}
fn a11y_disabled<S: 'static>(rt: &Runtime<S>, k: &str) -> bool {
    rt.accessibility_tree()
        .nodes
        .iter()
        .find(|(_, n)| n.author_id() == Some(k))
        .unwrap()
        .1
        .is_disabled()
}
fn click_xy<S>(rt: &mut Runtime<S>, x: f32, y: f32) {
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(1.0 / 60.0);
}
fn click_key<S>(rt: &mut Runtime<S>, k: &str) {
    let r = find_el(rt, k).visible;
    click_xy(rt, r[0] + r[2] * 0.5, r[1] + r[3] * 0.5);
    rt.frame(1.0 / 60.0);
}
fn send_key<S>(rt: &mut Runtime<S>, k: Key) {
    rt.key(key(k));
    rt.frame(1.0 / 60.0);
    rt.frame(1.0 / 60.0);
}

#[test]
fn route_text_limits_word_wrapping_and_text_area_return() {
    let f = ["d-skip", "d-secondary", "d-primary"]
        .map(String::from)
        .to_vec();
    let shifted = KeyEvent {
        key: Key::Enter,
        mods: Mods {
            shift: true,
            ..Mods::default()
        },
    };
    for (ev, rep, foc, want) in [
        (key(Key::Enter), false, Some("d-secondary"), Route::Press),
        (key(Key::Enter), false, None, Route::Pass),
        (key(Key::Enter), false, Some("d-dialog"), Route::Pass),
        (key(Key::Enter), true, Some("d-primary"), Route::Consume),
        (shifted, false, Some("d-secondary"), Route::Pass),
        (key(Key::Left), false, Some("d-skip"), Route::Consume),
        (key(Key::Right), false, Some("d-skip"), Route::Focus(1)),
        (key(Key::Left), false, Some("d-primary"), Route::Focus(1)),
        (key(Key::Right), false, Some("d-primary"), Route::Consume),
        (key(Key::Left), false, Some("name-field"), Route::Pass),
    ] {
        assert_eq!(route(&ev, rep, foc, "d-dialog", &f), want);
    }

    assert_eq!(remaining("ÉTÉ-2026", 11, Measure::Bytes), 1);
    assert_eq!(remaining("ÉTÉ-2026", 11, Measure::Chars), 3);
    assert_eq!(remaining("𝄞a", 4, Measure::Utf16), 1);
    assert_eq!(fit("aÉb", 2, Measure::Bytes), "a");
    assert_eq!(fit("aÉb", 3, Measure::Bytes), "aÉ");
    assert_eq!(fit("𝄞𝄞", 3, Measure::Utf16), "𝄞");

    for (init, caret, limit, unit, want) in [
        ("abÉÉÉcd", 8, 7, Measure::Bytes, "abÉcd"),
        ("abcde", 5, 3, Measure::Chars, "abc"),
    ] {
        let mut e = TextEdit::new(init);
        e.set_caret(caret);
        trim_insertion(&mut e, limit, unit);
        assert_eq!(e.text, want);
    }
    let mut e = TextEdit::new("ÉTÉ-2026ab");
    trim_to_fit(&mut e, 11, Measure::Bytes);
    assert_eq!(e.text, "ÉTÉ-2026a");

    let ko = "다음 중 하나를 설치하세요: readonly에 a b";
    let slices: Vec<_> = korean_word_ranges(ko).into_iter().map(|r| &ko[r]).collect();
    assert_eq!(slices, ["다음", "하나를", "설치하세요:", "readonly에"]);
    assert!(korean_word_ranges(&"가나다".repeat(5)).is_empty());
    let long = "переноса_строк.txt을(를) /home/user/fx/readonly에서: archive.tar.gz.";
    let lslices: Vec<_> = korean_word_ranges(long)
        .into_iter()
        .map(|r| &long[r])
        .collect();
    assert_eq!(lslices, ["t을(를)", "y에서:"]);
    assert_eq!(
        keep_words_whole("다음 중 하나를"),
        "다\u{2060}음 중 하\u{2060}나\u{2060}를"
    );
    assert_eq!(keep_words_whole("Delete 3 items?"), "Delete 3 items?");

    // Return in text_area inserts newline without submitting default_button and respects char limit.
    #[derive(Default)]
    struct Notes {
        notes: TextEdit,
        room: usize,
        submits: u32,
    }
    fn view(s: &Notes, _: &mut Cx<Notes>) -> El {
        let k = Kit::neutral(false);
        let ta = text_area(&s.notes, |s: &mut Notes| &mut s.notes)
            .label("Notes")
            .on_change(limit_on_change(
                |s: &mut Notes| &mut s.notes,
                |s: &Notes| (s.room, Measure::Chars),
            ))
            .build(&k)
            .key("notes");
        let ok = Button::new("OK")
            .on_press(|s: &mut Notes| s.submits += 1)
            .build(&k)
            .key("ok")
            .default_button();
        col().child(ta).child(ok)
    }
    for (room, keys, want) in [
        (
            10,
            vec![Key::Text("a".into()), Key::Enter, Key::Text("b".into())],
            "a\nb",
        ),
        (
            3,
            vec![Key::Text("abc".into()), Key::Enter, Key::Enter],
            "abc",
        ),
    ] {
        let mut notes = TextEdit::new("");
        notes.focused = true;
        let mut rt = start_rt(
            Notes {
                notes,
                room,
                submits: 0,
            },
            view,
            (400.0, 300.0),
        );
        for k in keys {
            send_key(&mut rt, k);
        }
        assert_eq!(rt.state.notes.text, want);
        assert_eq!(rt.state.submits, 0);
    }
}

#[test]
fn dialog_focus_closable_default_button_rings_chaining_and_directional_nav() {
    struct Case {
        open: bool,
        closable: bool,
        close_label: Option<&'static str>,
        tone: Tone,
        initial: Focus,
        ring: Option<bool>,
        default_btn: bool,
        secondary_enabled: bool,
        with_extra: bool,
        with_dir_body: bool,
        name: TextEdit,
        dismissed: u32,
        pressed: Vec<&'static str>,
    }
    impl Default for Case {
        fn default() -> Self {
            Self {
                open: true,
                closable: true,
                close_label: None,
                tone: Tone::Accent,
                initial: Focus::Close,
                ring: None,
                default_btn: true,
                secondary_enabled: true,
                with_extra: false,
                with_dir_body: false,
                name: TextEdit::new(""),
                dismissed: 0,
                pressed: Vec::new(),
            }
        }
    }
    fn view(s: &Case, _: &mut Cx<Case>) -> El {
        let look = look_sized(14);
        let mut layer = Vec::new();
        let mut d = StrataDialog::new("d", "Confirm?", |s: &mut Case| {
            s.dismissed += 1;
            s.open = false;
        })
        .open(s.open)
        .reduced_motion(true)
        .closable(s.closable)
        .tone(s.tone)
        .default_button(s.default_btn)
        .secondary("Cancel", |s: &mut Case| {
            s.pressed.push("secondary");
            s.secondary_enabled = false;
        })
        .secondary_enabled(s.secondary_enabled)
        .primary("OK", |s: &mut Case| s.pressed.push("primary"))
        .initial_focus(s.initial.clone());
        if let Some(l) = s.close_label {
            d = d.close_label(l);
        }
        if let Some(r) = s.ring {
            d = d.initial_focus_ring(r);
        }
        if s.with_extra {
            d = d.action("extra", "Other", |s: &mut Case| s.pressed.push("extra"));
        }
        if s.with_dir_body {
            let input = rune_kit::TextInput::new(&s.name)
                .label("Name")
                .on_edit(|s: &mut Case| &mut s.name)
                .build(&look.kit)
                .key("d-name")
                .w_full();
            let btns = row()
                .w_full()
                .justify_end()
                .gap(12.0)
                .child(
                    Button::new("Left")
                        .on_press(|_: &mut Case| {})
                        .build(&look.kit)
                        .key("body-left"),
                )
                .child(
                    Button::new("Right")
                        .on_press(|_: &mut Case| {})
                        .build(&look.kit)
                        .key("body-right"),
                );
            d = d.child(col().w_full().gap(12.0).child(input).child(btns));
        } else if s.name.focused {
            d = d.child(
                text_input(&s.name, look.kit.ty.ui)
                    .single_line()
                    .key("name")
                    .label("Name")
                    .on_edit(|s: &mut Case| &mut s.name),
            );
        }
        d.build(&look, &mut layer);
        rune_kit::root(
            col().child(Button::new("Open").build(&look.kit).key("opener")),
            layer,
        )
    }

    // 1. Closable & close_label.
    for (closable, close_label, want) in [
        (true, None, Some("")),
        (true, Some("Fermer"), Some("Fermer")),
        (false, None, None),
    ] {
        let mut rt = start_rt(
            Case {
                closable,
                close_label,
                ..Case::default()
            },
            view,
            (600.0, 400.0),
        );
        let got = rt
            .elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some("d-close"))
            .map(|e| e.label.unwrap_or_default());
        assert_eq!(got.as_deref(), want);
        send_key(&mut rt, Key::Escape);
        assert_eq!(rt.state.dismissed, 1);
    }

    // 2. default_button true vs false from a focused text field.
    for default_btn in [true, false] {
        let mut name = TextEdit::new("");
        name.focused = true;
        let mut rt = start_rt(
            Case {
                default_btn,
                name,
                ..Case::default()
            },
            view,
            (600.0, 400.0),
        );
        send_key(&mut rt, Key::Enter);
        assert_eq!(rt.state.pressed.len(), usize::from(default_btn));
    }

    // 3. Initial focus & Tab document order.
    for (initial, want) in [
        (
            Focus::Close,
            ["d-close", "d-extra", "d-secondary", "d-primary"],
        ),
        (
            Focus::Primary,
            ["d-primary", "d-close", "d-extra", "d-secondary"],
        ),
        (
            Focus::Action("extra".into()),
            ["d-extra", "d-secondary", "d-primary", "d-close"],
        ),
    ] {
        let mut rt = start_rt(
            Case {
                initial,
                with_extra: true,
                default_btn: false,
                ..Case::default()
            },
            view,
            (600.0, 400.0),
        );
        let mut seen = vec![focused_key(&rt).unwrap_or_default()];
        for _ in 0..3 {
            rt.key(key(Key::Tab));
            rt.frame(1.0 / 60.0);
            seen.push(focused_key(&rt).unwrap_or_default());
        }
        assert_eq!(seen, want);
    }

    // 4. Danger initial focus ring promotion, override, pointer skip, and reopen re-promotion.
    for (tone, initial, ring, k, vis) in [
        (Tone::Danger, Focus::Primary, None, "d-primary", true),
        (Tone::Danger, Focus::Close, None, "d-close", true),
        (Tone::Accent, Focus::Primary, None, "d-primary", false),
        (Tone::Accent, Focus::Primary, Some(true), "d-primary", true),
        (
            Tone::Danger,
            Focus::Primary,
            Some(false),
            "d-primary",
            false,
        ),
    ] {
        let mut rt = start_rt(
            Case {
                open: false,
                tone,
                initial,
                ring,
                ..Case::default()
            },
            view,
            (600.0, 400.0),
        );
        rt.update(|_, tx| tx.focus("opener", false));
        rt.frame(1.0 / 60.0);
        rt.update(|s, _| s.open = true);
        rt.frame(1.0 / 60.0);
        let el = find_el(&rt, k);
        assert!(el.focused && el.focus_visible == vis);
    }
    let mut rt = start_rt(
        Case {
            open: false,
            tone: Tone::Danger,
            initial: Focus::Primary,
            ..Case::default()
        },
        view,
        (600.0, 400.0),
    );
    rt.update(|_, tx| tx.focus("opener", false));
    rt.frame(1.0 / 60.0);
    rt.update(|s, _| s.open = true);
    rt.frame(1.0 / 60.0);
    rt.key(key(Key::Left));
    rt.frame(1.0 / 60.0);
    rt.update(|_, tx| tx.focus("d-primary", false));
    rt.frame(1.0 / 60.0);
    assert!(find_el(&rt, "d-primary").focused && !find_el(&rt, "d-primary").focus_visible);
    rt.update(|s, _| s.open = false);
    rt.frame(1.0 / 60.0);
    rt.update(|_, tx| tx.focus("opener", false));
    rt.frame(1.0 / 60.0);
    rt.update(|s, _| s.open = true);
    rt.frame(1.0 / 60.0);
    assert!(find_el(&rt, "d-primary").focus_visible);

    // 5. secondary_enabled disables button, skips in arrows & Focus::Secondary, and rescues focus on disable.
    let mut rt = start_rt(
        Case {
            secondary_enabled: false,
            with_extra: true,
            initial: Focus::Primary,
            ..Case::default()
        },
        view,
        (600.0, 400.0),
    );
    assert!(!find_el(&rt, "d-secondary").focusable && a11y_disabled(&rt, "d-secondary"));
    click_key(&mut rt, "d-secondary");
    assert!(rt.state.pressed.is_empty());
    rt.update(|_, tx| tx.focus("d-primary", true));
    rt.frame(1.0 / 60.0);
    rt.key(key(Key::Left));
    rt.frame(1.0 / 60.0);
    assert_eq!(focused_key(&rt).as_deref(), Some("d-extra"));
    rt.update(|s, _| {
        s.with_extra = false;
        s.secondary_enabled = true;
    });
    rt.frame(1.0 / 60.0);
    rt.update(|_, tx| tx.focus("d-primary", true));
    rt.frame(1.0 / 60.0);
    rt.key(key(Key::Left));
    rt.frame(1.0 / 60.0);
    assert_eq!(focused_key(&rt).as_deref(), Some("d-secondary"));
    send_key(&mut rt, Key::Enter);
    assert!(a11y_disabled(&rt, "d-secondary") && focused_key(&rt).as_deref() == Some("d-primary"));

    let rt2 = start_rt(
        Case {
            secondary_enabled: false,
            initial: Focus::Secondary,
            ..Case::default()
        },
        view,
        (600.0, 400.0),
    );
    assert_ne!(focused_key(&rt2).as_deref(), Some("d-secondary"));

    // 6. Directional focus moves across body & footer while preserving text arrows.
    let mut name = TextEdit::new("hello");
    name.set_caret(5);
    let mut rt = start_rt(
        Case {
            with_dir_body: true,
            initial: Focus::Primary,
            name,
            ..Case::default()
        },
        view,
        (600.0, 420.0),
    );
    assert_eq!(focused_key(&rt).as_deref(), Some("d-primary"));
    rt.key(key(Key::Up));
    rt.frame(1.0 / 60.0);
    assert!(matches!(
        focused_key(&rt).as_deref(),
        Some("body-left" | "body-right")
    ));
    rt.update(|_, tx| tx.focus("body-right", true));
    rt.frame(1.0 / 60.0);
    rt.key(key(Key::Left));
    rt.frame(1.0 / 60.0);
    assert_eq!(focused_key(&rt).as_deref(), Some("body-left"));
    rt.key(key(Key::Up));
    rt.frame(1.0 / 60.0);
    assert!(rt.state.name.focused);
    let caret = rt.state.name.focus;
    rt.key(key(Key::Left));
    rt.frame(1.0 / 60.0);
    assert!(rt.state.name.focused && rt.state.name.focus < caret);
    rt.key(key(Key::Down));
    rt.frame(1.0 / 60.0);
    assert!(rt.state.name.focused);
    rt.key(key(Key::Tab));
    rt.frame(1.0 / 60.0);
    assert_eq!(focused_key(&rt).as_deref(), Some("body-left"));
    rt.key(key(Key::Down));
    rt.frame(1.0 / 60.0);
    assert!(matches!(
        focused_key(&rt).as_deref(),
        Some("d-secondary" | "d-primary")
    ));

    // 7. primary_tx chains dialogs clearing focus ring and restores opener on Escape.
    #[derive(Default)]
    struct Chain {
        step: u8,
    }
    fn chain_view(s: &Chain, _: &mut Cx<Chain>) -> El {
        let look = look_sized(14);
        let mut layer = Vec::new();
        StrataDialog::new("d1", "First?", |s: &mut Chain| s.step = 0)
            .open(s.step == 1)
            .initial_focus(Focus::Primary)
            .primary_tx("Next", |s: &mut Chain, tx: &mut rune::Tx| {
                s.step = 2;
                tx.focus_when_shown("d2-primary", false);
            })
            .build(&look, &mut layer);
        StrataDialog::new("d2", "Second?", |s: &mut Chain| s.step = 0)
            .open(s.step == 2)
            .return_focus("opener")
            .initial_focus(Focus::Primary)
            .primary("Done", |s: &mut Chain| s.step = 0)
            .build(&look, &mut layer);
        rune_kit::root(
            col().child(Button::new("Open").build(&look.kit).key("opener")),
            layer,
        )
    }
    let mut rt = start_rt(Chain::default(), chain_view, (600.0, 400.0));
    rt.update(|_, tx| tx.focus("opener", true));
    rt.frame(1.0 / 60.0);
    rt.update(|s, _| s.step = 1);
    rt.frame(1.0 / 60.0);
    assert!(find_el(&rt, "d1-primary").focus_visible);
    send_key(&mut rt, Key::Enter);
    let sec = find_el(&rt, "d2-primary");
    assert!(sec.focused && !sec.focus_visible);
    rt.key(key(Key::Escape));
    rt.frame(1.0 / 60.0);
    assert!(find_el(&rt, "opener").focused);
}

#[test]
fn responsive_footer_flex_body_scrollbar_wrapping_title_clamp_and_entry_icon() {
    // 1. Responsive footer stacks when narrow, restores row when wide, and keeps action_accessible_label.
    const FULL_A11Y: &str = "Show “very_long_blocker_full.txt” in Folder";
    fn footer_view(_: &Vec<&'static str>, _: &mut Cx<Vec<&'static str>>) -> El {
        let look = look_sized(14);
        let mut layer = Vec::new();
        StrataDialog::new("d", "Delete?", |_: &mut Vec<&'static str>| {})
            .open(true)
            .width(super::MESSAGE_WIDTH)
            .icon(IconName::Trash)
            .tone(Tone::Danger)
            .action(
                "reveal",
                "Show “locked.txt” in Folder",
                |s: &mut Vec<&'static str>| s.push("reveal"),
            )
            .action_accessible_label("reveal", FULL_A11Y)
            .secondary("Cancel", |s: &mut Vec<&'static str>| s.push("secondary"))
            .primary("Delete", |s: &mut Vec<&'static str>| s.push("primary"))
            .initial_focus(Focus::Primary)
            .build(&look, &mut layer);
        rune_kit::root(col(), layer)
    }
    let mut rt = start_rt(Vec::new(), footer_view, (1200.0, 760.0));
    let (rev, sec, pri) = (
        find_el(&rt, "d-reveal"),
        find_el(&rt, "d-secondary"),
        find_el(&rt, "d-primary"),
    );
    assert_eq!(rev.label.as_deref(), Some(FULL_A11Y));
    assert!(
        (rev.rect[1] - sec.rect[1]).abs() <= 1.0
            && rev.rect[0] < sec.rect[0]
            && sec.rect[0] < pri.rect[0]
    );
    rt.set_viewport((360.0, 500.0), 1.0);
    rt.frame(1.0 / 60.0);
    rt.settle_all();
    rt.frame(1.0 / 60.0);
    let (rev, sec, pri) = (
        find_el(&rt, "d-reveal"),
        find_el(&rt, "d-secondary"),
        find_el(&rt, "d-primary"),
    );
    assert!(
        rev.rect[1] + rev.rect[3] <= sec.rect[1] + 0.5
            && sec.rect[1] + sec.rect[3] <= pri.rect[1] + 0.5
            && pri.focused
    );
    for k in ["d-reveal", "d-secondary", "d-primary"] {
        click_key(&mut rt, k);
    }
    assert_eq!(rt.state, ["reveal", "secondary", "primary"]);
    rt.set_viewport((1200.0, 760.0), 1.0);
    rt.frame(1.0 / 60.0);
    rt.settle_all();
    rt.frame(1.0 / 60.0);
    assert!((find_el(&rt, "d-reveal").rect[1] - find_el(&rt, "d-primary").rect[1]).abs() <= 1.0);

    // 2. Flex body shrinks inner scroller above footer.
    fn flex_view(_: &usize, _: &mut Cx<usize>) -> El {
        let look = look_sized(13);
        let rows = (0..30).map(|i| {
            rune::text(format!("item-{i:02}.txt"))
                .font(look.kit.ty.ui)
                .min_h(look.frame.control)
        });
        let list = col()
            .key("d-items")
            .w_full()
            .shrink()
            .min_h(48.0)
            .max_h(256.0)
            .scroll(rune::ScrollSpec {
                stick_bottom: false,
            })
            .child(col().w_full().children(rows));
        let mut layer = Vec::new();
        StrataDialog::new("d", "Delete 30 items?", |s: &mut usize| *s += 1)
            .open(true)
            .width(super::MESSAGE_WIDTH)
            .flex_body(true)
            .child(list)
            .message("Cannot be undone.")
            .secondary("Cancel", |s: &mut usize| *s += 1)
            .primary("Delete", |_: &mut usize| {})
            .build(&look, &mut layer);
        rune_kit::root(col(), layer)
    }
    let mut rt = start_rt(0usize, flex_view, (440.0, 340.0));
    let (body, items, cancel) = (
        find_el(&rt, "d-body"),
        find_el(&rt, "d-items"),
        find_el(&rt, "d-secondary"),
    );
    assert!(
        body.clips
            && items.clips
            && items.rect[3] < 256.0
            && body.rect[1] + body.rect[3] <= cancel.rect[1] + 0.5
    );
    click_key(&mut rt, "d-secondary");
    assert_eq!(rt.state, 1);

    // 3. Body scrollbar thumb drag, Tab scroll margin, resize show/hide, and reopen reset.
    fn scroll_view(&(open, pinned): &(bool, bool), _: &mut Cx<(bool, bool)>) -> El {
        let look = look_sized(14);
        let mut layer = Vec::new();
        StrataDialog::new("d", "Verify server identity", |s: &mut (bool, bool)| s.0 = false)
            .open(open)
            .subtitle("First connection")
            .icon(IconName::Warning)
            .tone(Tone::Danger)
            .width(super::MESSAGE_WIDTH)
            .message("The identity of the remote computer (192.0.2.10:2222) is unknown. This happens when you log in the first time. SHA256:abcdef0123456789abcdef0123456789.")
            .message("If the server did not provide a fingerprint, verify it outside Strata before continuing so no third party intercepts the connection.")
            .child(Checkbox::new(pinned).label("Pin").on_toggle(|s: &mut (bool, bool)| s.1 = !s.1).build(&look.kit).key("d-pin"))
            .secondary("Cancel", |s: &mut (bool, bool)| s.0 = false)
            .primary("Log In", |_: &mut (bool, bool)| {})
            .build(&look, &mut layer);
        rune_kit::root(col(), layer)
    }
    let mut rt = start_rt((true, false), scroll_view, (420.0, 290.0));
    let (sb, thumb) = (find_el(&rt, "d-body-scrollbar"), find_el(&rt, "thumb"));
    assert!(find_el(&rt, "d-pin").visible[3] < find_el(&rt, "d-pin").rect[3] - 0.5);
    assert!(sb.opacity > 0.99 && thumb.rect[3] < sb.rect[3]);
    let dx = sb.rect[0] + sb.rect[2] * 0.5;
    rt.pointer_move(dx, thumb.rect[1] + thumb.rect[3] * 0.5);
    rt.pointer_down(dx, thumb.rect[1] + thumb.rect[3] * 0.5);
    rt.frame(1.0 / 60.0);
    rt.pointer_move(dx, sb.rect[1] + sb.rect[3]);
    rt.frame(1.0 / 60.0);
    rt.pointer_up(dx, sb.rect[1] + sb.rect[3]);
    rt.frame(1.0 / 60.0);
    let (body, pin) = (find_el(&rt, "d-body"), find_el(&rt, "d-pin"));
    assert!(
        pin.visible[3] >= pin.rect[3] - 0.5
            && pin.rect[1] + pin.rect[3] < body.rect[1] + body.rect[3] - 0.5
    );
    click_key(&mut rt, "d-pin");
    assert!(rt.state.1 && find_el(&rt, "d-body-scrollbar").opacity > 0.99);

    let mut rt_tab = start_rt((true, false), scroll_view, (420.0, 290.0));
    for _ in 0..6 {
        send_key(&mut rt_tab, Key::Tab);
        if find_el(&rt_tab, "d-pin").focused {
            break;
        }
    }
    let (body, pin) = (find_el(&rt_tab, "d-body"), find_el(&rt_tab, "d-pin"));
    assert!(
        pin.focused
            && pin.visible[3] >= pin.rect[3] - 0.5
            && pin.rect[1] + pin.rect[3] < body.rect[1] + body.rect[3] - 0.5
    );

    let mut rt_res = start_rt((true, false), scroll_view, (800.0, 720.0));
    assert_eq!(find_el(&rt_res, "d-body-scrollbar").opacity, 0.0);
    rt_res.set_viewport((420.0, 290.0), 1.0);
    rt_res.frame(1.0 / 60.0);
    rt_res.frame(1.0 / 60.0);
    let sb = find_el(&rt_res, "d-body-scrollbar");
    assert!(sb.opacity > 0.99);
    let py0 = find_el(&rt_res, "d-pin").rect[1];
    rt_res.wheel(
        sb.rect[0] + sb.rect[2] * 0.5,
        sb.rect[1] + sb.rect[3] * 0.5,
        -400.0,
    );
    for _ in 0..10 {
        rt_res.frame(1.0 / 60.0);
    }
    assert!(find_el(&rt_res, "d-pin").rect[1] < py0);
    for open in [false, true] {
        rt_res.update(|s, _| s.0 = open);
        for _ in 0..20 {
            rt_res.frame(1.0 / 60.0);
        }
    }
    assert!(find_el(&rt_res, "d-pin").visible[3] < find_el(&rt_res, "d-pin").rect[3] - 0.5);

    // 4. Bulleted path wrap, 2-line title clamp preserving a11y name, and EntryIcon badge/emoji rendering.
    let look = look_sized(14);
    let long_title = format!("{}.txt", "super-long-name-".repeat(8));
    let msg = "Errors:\n\n• blk1/sub1/very_long_blocker_name_0123456789_abcdefghijklmnopqrstuvwxyz_end.txt: Denied";
    let rt = start_rt(
        (look.clone(), long_title.clone(), msg.to_owned()),
        |(look, title, msg), _| {
            let mut layer = Vec::new();
            StrataDialog::new("d", title.clone(), |_: &mut (Look, String, String)| {})
                .open(true)
                .title_elide_middle(true)
                .message(msg.clone())
                .primary("Close", |_: &mut (Look, String, String)| {})
                .build(look, &mut layer);
            rune_kit::root(col().w_full().h_full(), layer)
        },
        (360.0, 320.0),
    );
    let title_el = find_el(&rt, "d-title");
    assert!(
        title_el.rect[3] <= 2.0 * typography::line_of(look.ty.title) + 1.0 && title_el.text_cut
    );
    assert!(
        rt.accessibility_tree()
            .nodes
            .iter()
            .any(|(_, n)| n.label() == Some(long_title.as_str()))
    );
    let body = find_el(&rt, "d-body");
    let para = rt
        .elements()
        .into_iter()
        .find(|e| e.label.as_deref() == Some(msg))
        .unwrap();
    assert!(para.rect[0] + para.rect[2] <= body.rect[0] + body.rect[2] + 0.5);
    assert_eq!(
        attach_leading_bullets("Normal prose.".into()),
        "Normal prose."
    );

    let blue = Color {
        r: 0.22,
        g: 0.50,
        b: 0.90,
        a: 1.0,
    };
    let mut ilook = Look::fallback(false);
    ilook.icons = icons::catppuccin::MOCHA;
    let mut rt = start_rt(
        (
            ilook.clone(),
            EntryIcon::new(EntryKind::Folder, "strata-folder")
                .color(blue)
                .glyph(OwnedGlyph::Icon("strata-star".into())),
        ),
        |(look, icon), _| {
            let mut layer = Vec::new();
            StrataDialog::new("p", "Item", |_: &mut (Look, EntryIcon)| {})
                .open(true)
                .reduced_motion(true)
                .entry_icon(icon.clone())
                .build(look, &mut layer);
            rune_kit::root(col().w_full().h_full(), layer)
        },
        (600.0, 400.0),
    );
    let prefix = format!("{}/", find_el(&rt, GLYPH).path);
    let parts: Vec<_> = rt
        .elements()
        .into_iter()
        .filter(|e| !e.exiting && e.path.starts_with(&prefix))
        .collect();
    assert_eq!(
        (parts.len(), parts[0].text_color, parts[1].text_color),
        (2, Some(blue), Some(ilook.ink_on(blue)))
    );
    rt.update(|(_, icon), _| {
        *icon =
            EntryIcon::new(EntryKind::Folder, "strata-folder").glyph(OwnedGlyph::Emoji("❤".into()))
    });
    rt.frame(1.0 / 60.0);
    assert!(
        rt.elements()
            .iter()
            .any(|e| !e.exiting && e.text.as_deref() == Some("❤\u{fe0f}"))
    );
}

#[derive(Clone, Copy)]
enum ShieldMotion {
    Scale,
    FadeOnly,
    Instant,
}
#[derive(Clone, Copy)]
enum ShieldHost {
    Standalone,
    HostScope,
}

struct ShieldState {
    open: bool,
    second_instant: bool,
    animations: bool,
    reduced: bool,
    freeze: bool,
    motion: ShieldMotion,
    host: ShieldHost,
    shield: ClosingShield,
    dismissed: u32,
    primary: u32,
    second_primary: u32,
    under: u32,
    leaked: u32,
}

fn shield_rt(
    animations: bool,
    reduced: bool,
    motion: ShieldMotion,
    host: ShieldHost,
) -> Runtime<ShieldState> {
    fn view(s: &ShieldState, cx: &mut Cx<ShieldState>) -> El {
        if s.freeze {
            cx.time_scale(0.0);
        }
        let mut look = Look::fallback(false);
        look.animations = s.animations;
        let home = Button::new("Home")
            .on_press(|s: &mut ShieldState| s.under += 1)
            .build(&look.kit)
            .key("under-home")
            .size(120.0, 40.0)
            .on_secondary_press(|s: &mut ShieldState, _, _| s.leaked += 1)
            .on_middle_press(|s: &mut ShieldState, _| s.leaked += 1);
        let base = col()
            .size(800.0, 600.0)
            .gap(8.0)
            .padding(16.0)
            .on_wheel(|s: &mut ShieldState, _, _| {
                s.leaked += 1;
                true
            })
            .child(home)
            .child(
                Button::new("Opener")
                    .build(&look.kit)
                    .key("opener")
                    .size(120.0, 40.0),
            );
        let build_d = |layer: &mut Vec<El>, open: bool| {
            let sh = DialogShell::new("d", "Delete?", |s: &mut ShieldState| {
                s.dismissed += 1;
                s.open = false;
            })
            .open(open)
            .reduced_motion(s.reduced)
            .return_focus("opener")
            .width(260.0)
            .child(
                Button::new("Confirm")
                    .on_press(|s: &mut ShieldState| s.primary += 1)
                    .build(&look.kit)
                    .key("d-confirm"),
            );
            match s.motion {
                ShieldMotion::Scale => sh,
                ShieldMotion::FadeOnly => sh.fade_only(),
                ShieldMotion::Instant => sh.instant(),
            }
            .build(&look, layer);
        };
        let mut layer = Vec::new();
        match s.host {
            ShieldHost::Standalone => build_d(&mut layer, s.open),
            ShieldHost::HostScope => {
                let ((), shield) =
                    s.shield
                        .scope::<ShieldState, _>(look.animations && !s.reduced, || {
                            if s.open {
                                build_d(&mut layer, true);
                            }
                            if s.second_instant {
                                DialogShell::new("s", "Settings", |s: &mut ShieldState| {
                                    s.second_instant = false
                                })
                                .open(true)
                                .instant()
                                .width(260.0)
                                .child(
                                    Button::new("Apply")
                                        .on_press(|s: &mut ShieldState| s.second_primary += 1)
                                        .build(&look.kit)
                                        .key("s-apply"),
                                )
                                .build(&look, &mut layer);
                            }
                        });
                if let Some(sh) = shield {
                    layer.insert(0, sh);
                }
            }
        }
        rune_kit::root(base, layer).on_button(|s: &mut ShieldState, _, _| {
            s.leaked += 1;
            true
        })
    }
    let state = ShieldState {
        open: false,
        second_instant: false,
        animations,
        reduced,
        freeze: false,
        motion,
        host,
        shield: ClosingShield::default(),
        dismissed: 0,
        primary: 0,
        second_primary: 0,
        under: 0,
        leaked: 0,
    };
    let mut rt = Runtime::new(state, view, (800.0, 600.0), Env::new(false, 1.0));
    rt.poll = Some(|s: &mut ShieldState, clock, tx| match s.host {
        ShieldHost::Standalone => poll_standalone_closing_shields::<ShieldState>(clock, tx),
        ShieldHost::HostScope => s.shield.poll::<ShieldState>(clock, tx),
    });
    rt.frame(0.0);
    rt
}

fn has_shield(rt: &Runtime<ShieldState>, host: ShieldHost) -> bool {
    let want = match host {
        ShieldHost::Standalone => "d-closing-shield",
        ShieldHost::HostScope => super::CLOSING_SHIELD_KEY,
    };
    rt.elements().iter().any(|e| e.key.as_deref() == Some(want))
}

#[test]
fn closing_shield_swallows_events_skips_instant_reopens_supersedes_and_isolates_types() {
    let center = |rt: &Runtime<ShieldState>, k: &str| {
        let r = find_el(rt, k).rect;
        (r[0] + r[2] * 0.5, r[1] + r[3] * 0.5)
    };
    let open_settled = |rt: &mut Runtime<ShieldState>| {
        rt.update(|s, _| s.open = true);
        for _ in 0..20 {
            rt.frame(1.0 / 60.0);
        }
    };

    for motion in [ShieldMotion::Scale, ShieldMotion::FadeOnly] {
        for host in [ShieldHost::Standalone, ShieldHost::HostScope] {
            let mut rt = shield_rt(true, false, motion, host);
            assert!(!has_shield(&rt, host));
            rt.update(|_, tx| tx.focus("opener", true));
            rt.frame(1.0 / 60.0);
            let (hx, hy) = center(&rt, "under-home");
            open_settled(&mut rt);
            assert!(has_shield(&rt, host));
            click_xy(&mut rt, hx, hy);
            assert!(
                !rt.state.open
                    && rt.state.dismissed == 1
                    && focused_key(&rt).as_deref() == Some("opener")
            );
            rt.frame(0.02);
            click_xy(&mut rt, hx, hy);
            rt.secondary_down(hx, hy);
            rt.secondary_up(hx, hy);
            rt.button_down(hx, hy, rune::PointerButton::Middle);
            rt.button_up(hx, hy, rune::PointerButton::Middle);
            rt.button_down(hx, hy, rune::PointerButton::Back);
            rt.button_up(hx, hy, rune::PointerButton::Back);
            rt.wheel_event(rune::WheelEvent::new(0.0, -40.0).at(hx, hy));
            rt.frame(1.0 / 60.0);
            assert_eq!(rt.state.under + rt.state.leaked, 0);
            for _ in 0..30 {
                rt.frame(1.0 / 60.0);
            }
            assert!(!rt.animating && !has_shield(&rt, host) && rt.wake_deadline().is_none());
            click_xy(&mut rt, hx, hy);
            assert_eq!(rt.state.under, 1);
        }
    }

    for (anim, red, motion) in [
        (false, false, ShieldMotion::Scale),
        (true, true, ShieldMotion::Scale),
        (true, false, ShieldMotion::Instant),
    ] {
        let mut rt = shield_rt(anim, red, motion, ShieldHost::HostScope);
        let (hx, hy) = center(&rt, "under-home");
        rt.update(|s, _| s.open = true);
        rt.frame(1.0 / 60.0);
        assert!(!has_shield(&rt, ShieldHost::HostScope));
        click_xy(&mut rt, hx, hy);
        rt.frame(0.02);
        click_xy(&mut rt, hx, hy);
        assert_eq!((rt.state.dismissed, rt.state.under), (1, 1));
    }

    // Reopen mid-close, supersede with instant dialog, frozen deadline, and per-type isolation.
    let mut rt = shield_rt(true, false, ShieldMotion::Scale, ShieldHost::HostScope);
    let (hx, hy) = center(&rt, "under-home");
    open_settled(&mut rt);
    click_xy(&mut rt, hx, hy);
    rt.frame(0.02);
    rt.update(|s, _| s.open = true);
    rt.frame(1.0 / 60.0);
    let (cx, cy) = center(&rt, "d-confirm");
    click_xy(&mut rt, cx, cy);
    assert_eq!(rt.state.primary, 1);

    click_xy(&mut rt, hx, hy);
    rt.frame(0.02);
    rt.update(|s, _| s.second_instant = true);
    rt.frame(1.0 / 60.0);
    assert!(!has_shield(&rt, ShieldHost::HostScope));
    let (ax, ay) = center(&rt, "s-apply");
    click_xy(&mut rt, ax, ay);
    assert_eq!(rt.state.second_primary, 1);

    let mut frozen = shield_rt(true, false, ShieldMotion::Scale, ShieldHost::Standalone);
    let (hx, hy) = center(&frozen, "under-home");
    open_settled(&mut frozen);
    frozen.update(|s, _| s.freeze = true);
    frozen.frame(1.0 / 60.0);
    click_xy(&mut frozen, hx, hy);
    for _ in 0..22 {
        frozen.frame(1.0 / 60.0);
    }
    assert!(has_shield(&frozen, ShieldHost::Standalone) && frozen.wake_deadline().is_some());
    for _ in 0..85 {
        frozen.frame(1.0 / 60.0);
    }
    assert!(!has_shield(&frozen, ShieldHost::Standalone) && frozen.wake_deadline().is_none());

    struct Other;
    let mut primary = shield_rt(true, false, ShieldMotion::Scale, ShieldHost::Standalone);
    open_settled(&mut primary);
    click_xy(&mut primary, hx, hy);
    primary.frame(0.02);
    let mut other = Runtime::new(
        Other,
        |_, _| rune_kit::root(col(), Vec::new()),
        (400.0, 300.0),
        Env::new(false, 1.0),
    );
    other.poll = Some(|_, clock, tx| poll_standalone_closing_shields::<Other>(clock, tx));
    for _ in 0..35 {
        other.frame(1.0 / 60.0);
    }
    assert!(other.wake_deadline().is_none());
    click_xy(&mut primary, hx, hy);
    assert_eq!(primary.state.under, 0);
}
