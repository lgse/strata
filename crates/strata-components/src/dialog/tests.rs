// SPDX-License-Identifier: MIT

use rune::{Cx, El, Env, Key, KeyEvent, Mods, Runtime, TextEdit, col, text_input};
use rune_kit::{Button, Checkbox, Kit};
use strata_kit::icons::IconName;
use strata_kit::look::{Look, LookParams};
use strata_kit::typography;

use super::keys::{Route, route};
use super::text::{attach_leading_bullets, korean_word_ranges};
use super::{
    Measure, fit, keep_words_whole, limit_on_change, remaining, text_area, trim_insertion,
    trim_to_fit,
};

fn key(k: Key) -> KeyEvent {
    KeyEvent {
        key: k,
        mods: Mods::default(),
    }
}

fn footer() -> Vec<String> {
    ["d-skip", "d-secondary", "d-primary"]
        .map(String::from)
        .to_vec()
}

#[test]
fn enter_presses_the_focused_control_and_leaves_the_rest_to_the_default_button() {
    let f = footer();
    let enter = key(Key::Enter);
    assert_eq!(
        route(&enter, false, Some("d-secondary"), "d-dialog", &f),
        Route::Press,
        "Enter on Cancel presses Cancel"
    );
    assert_eq!(
        route(&enter, false, Some("remember"), "d-dialog", &f),
        Route::Press,
        "Enter on a body checkbox toggles it"
    );
    assert_eq!(route(&enter, false, None, "d-dialog", &f), Route::Pass);
    assert_eq!(
        route(&enter, false, Some("d-dialog"), "d-dialog", &f),
        Route::Pass
    );
    assert_eq!(
        route(&enter, true, Some("d-primary"), "d-dialog", &f),
        Route::Consume,
        "a held Return presses once"
    );
    let shifted = KeyEvent {
        key: Key::Enter,
        mods: Mods {
            shift: true,
            ..Mods::default()
        },
    };
    assert_eq!(
        route(&shifted, false, Some("d-secondary"), "d-dialog", &f),
        Route::Pass
    );
}

#[test]
fn left_and_right_move_along_the_footer_and_stop_at_its_ends() {
    let f = footer();
    let at = |k: Key, focused: &str| route(&key(k), false, Some(focused), "d-dialog", &f);
    assert_eq!(at(Key::Left, "d-skip"), Route::Consume);
    assert_eq!(at(Key::Right, "d-skip"), Route::Focus(1));
    assert_eq!(at(Key::Left, "d-primary"), Route::Focus(1));
    assert_eq!(at(Key::Right, "d-primary"), Route::Consume);
    assert_eq!(
        at(Key::Left, "name-field"),
        Route::Pass,
        "arrows off the footer stay Rune's"
    );
}

/// A dialog's multi-line field, limited to `room` characters, beside a default button.
#[derive(Default)]
struct Notes {
    notes: TextEdit,
    room: usize,
    submits: u32,
}

fn notes_view(s: &Notes, _cx: &mut Cx<Notes>) -> El {
    let k = Kit::neutral(false);
    col()
        .child(
            text_area(&s.notes, |s: &mut Notes| &mut s.notes)
                .label("Notes")
                .on_change(limit_on_change(
                    |s: &mut Notes| &mut s.notes,
                    |s: &Notes| (s.room, Measure::Chars),
                ))
                .build(&k)
                .key("notes"),
        )
        .child(
            Button::new("OK")
                .on_press(|s: &mut Notes| s.submits += 1)
                .build(&k)
                .key("ok")
                .default_button(),
        )
}

fn type_notes(room: usize, keys: &[Key]) -> Notes {
    let mut notes = TextEdit::new("");
    notes.focused = true;
    let state = Notes {
        notes,
        room,
        submits: 0,
    };
    let mut rt = Runtime::new(state, notes_view, (400.0, 300.0), Env::new(false, 1.0));
    rt.frame(0.0);
    for k in keys {
        rt.key(key(k.clone()));
        // A sent key lands on the next frame.
        rt.frame(1.0 / 60.0);
        rt.frame(1.0 / 60.0);
    }
    let Runtime { state, .. } = rt;
    state
}

#[test]
fn return_in_a_dialog_text_area_types_a_newline_through_the_field() {
    let s = type_notes(
        10,
        &[Key::Text("a".into()), Key::Enter, Key::Text("b".into())],
    );
    assert_eq!(s.notes.text, "a\nb");
    assert_eq!(s.submits, 0, "Return doesn't press the default button");

    // The newline goes through the field's on_change, so its limit holds.
    let s = type_notes(3, &[Key::Text("abc".into()), Key::Enter, Key::Enter]);
    assert_eq!(s.notes.text, "abc");
    assert_eq!(s.submits, 0);
}

#[test]
fn a_limit_counts_in_its_unit_and_cuts_on_a_whole_character() {
    assert_eq!(remaining("ÉTÉ-2026", 11, Measure::Bytes), 1);
    assert_eq!(remaining("ÉTÉ-2026", 11, Measure::Chars), 3);
    assert_eq!(remaining("𝄞a", 4, Measure::Utf16), 1);
    assert_eq!(fit("aÉb", 2, Measure::Bytes), "a", "É doesn't split");
    assert_eq!(fit("aÉb", 3, Measure::Bytes), "aÉ");
    assert_eq!(fit("𝄞𝄞", 3, Measure::Utf16), "𝄞");
    assert_eq!(fit("abc", 9, Measure::Chars), "abc");
}

#[test]
fn an_insertion_keeps_its_longest_leading_part_that_fits() {
    // "ab|cd" with "ÉÉÉ" pasted at the caret, under a 7-byte limit: one É fits.
    let mut e = TextEdit::new("abÉÉÉcd");
    e.set_caret(8);
    trim_insertion(&mut e, 7, Measure::Bytes);
    assert_eq!(e.text, "abÉcd");

    let mut e = TextEdit::new("abcde");
    e.set_caret(5);
    trim_insertion(&mut e, 3, Measure::Chars);
    assert_eq!(
        e.text, "abc",
        "a limit lowered below the text cuts it to fit"
    );

    let mut e = TextEdit::new("ÉTÉ-2026ab");
    trim_to_fit(&mut e, 11, Measure::Bytes);
    assert_eq!(
        e.text, "ÉTÉ-2026a",
        "switching the unit to bytes cuts the tail"
    );

    let mut e = TextEdit::new("hi");
    e.set_caret(2);
    trim_insertion(&mut e, 5, Measure::Chars);
    assert_eq!(e.text, "hi");
}

#[test]
fn short_korean_words_are_kept_whole_and_long_runs_stay_breakable() {
    let text = "다음 중 하나를 설치하세요: readonly에 a b";
    let words: Vec<&str> = korean_word_ranges(text)
        .into_iter()
        .map(|r| &text[r])
        .collect();
    assert_eq!(words, ["다음", "하나를", "설치하세요:", "readonly에"]);
    assert!(korean_word_ranges(&"가나다".repeat(5)).is_empty());
    assert!(korean_word_ranges("Cannot create “readonly”").is_empty());

    let long = "переноса_строк.txt을(를) /home/user/fx/readonly에서: archive.tar.gz.";
    let words: Vec<&str> = korean_word_ranges(long)
        .into_iter()
        .map(|r| &long[r])
        .collect();
    assert_eq!(words, ["t을(를)", "y에서:"]);

    let joined = keep_words_whole("다음 중 하나를");
    assert_eq!(joined, "다\u{2060}음 중 하\u{2060}나\u{2060}를");
    assert_eq!(joined.replace('\u{2060}', ""), "다음 중 하나를");
    assert_eq!(keep_words_whole("Delete 3 items?"), "Delete 3 items?");
}

#[derive(Default)]
struct Closable {
    closable: bool,
    dismissed: u32,
}

fn closable_view(s: &Closable, _cx: &mut Cx<Closable>) -> El {
    let look = strata_kit::look::Look::fallback(false);
    let mut layer = Vec::new();
    super::StrataDialog::new("d", "Copying items", |s: &mut Closable| s.dismissed += 1)
        .open(true)
        .closable(s.closable)
        .secondary("Cancel", |_: &mut Closable| {})
        .build(&look, &mut layer);
    rune_kit::root(col(), layer)
}

#[test]
fn a_dialog_that_is_not_closable_has_no_close_button_and_escape_still_dismisses_it() {
    for closable in [true, false] {
        let state = Closable {
            closable,
            dismissed: 0,
        };
        let mut rt = Runtime::new(state, closable_view, (600.0, 400.0), Env::new(false, 1.0));
        rt.frame(0.0);
        rt.frame(0.3);
        let keys: Vec<String> = rt.elements().into_iter().filter_map(|e| e.key).collect();
        assert_eq!(
            keys.iter().any(|k| k == "d-close"),
            closable,
            "closable({closable})"
        );
        assert!(keys.iter().any(|k| k == "d-secondary"));
        rt.key(key(Key::Escape));
        rt.frame(1.0 / 60.0);
        assert_eq!(
            rt.state.dismissed, 1,
            "Escape dismisses, closable({closable})"
        );
    }
}

/// A form whose single-line field has focus, over a primary that is or isn't the default button.
struct Form {
    name: TextEdit,
    default_button: bool,
    pressed: u32,
}

fn form_view(s: &Form, _cx: &mut Cx<Form>) -> El {
    let look = strata_kit::look::Look::fallback(false);
    let mut layer = Vec::new();
    super::StrataDialog::new("d", "Trust this host?", |_: &mut Form| {})
        .open(true)
        .child(
            text_input(&s.name, look.kit.ty.ui)
                .single_line()
                .key("name")
                .label("Name")
                .on_edit(|s: &mut Form| &mut s.name),
        )
        .secondary("Cancel", |_: &mut Form| {})
        .primary("Log In Anyway", |s: &mut Form| s.pressed += 1)
        .default_button(s.default_button)
        .build(&look, &mut layer);
    rune_kit::root(col(), layer)
}

#[test]
fn enter_in_a_field_presses_the_primary_only_while_it_is_the_default_button() {
    for default_button in [true, false] {
        let mut name = TextEdit::new("");
        name.focused = true;
        let state = Form {
            name,
            default_button,
            pressed: 0,
        };
        let mut rt = Runtime::new(state, form_view, (600.0, 400.0), Env::new(false, 1.0));
        rt.frame(0.0);
        rt.frame(0.3);
        assert!(rt.state.name.focused, "the field has the keyboard");
        rt.key(key(Key::Enter));
        rt.frame(1.0 / 60.0);
        rt.frame(1.0 / 60.0);
        assert_eq!(
            rt.state.pressed,
            u32::from(default_button),
            "default_button({default_button})"
        );
    }
}

#[derive(Default)]
struct Commit {
    dismissed: u32,
    pressed: Vec<&'static str>,
    initial: Option<super::Focus>,
}

fn commit_view(s: &Commit, _cx: &mut Cx<Commit>) -> El {
    let look = strata_kit::look::Look::fallback(false);
    let mut layer = Vec::new();
    super::StrataDialog::new("d", "Trust this host?", |s: &mut Commit| s.dismissed += 1)
        .open(true)
        .message("The identity sent is SHA256:abc.")
        .action("other", "Log In Once", |s: &mut Commit| {
            s.pressed.push("other")
        })
        .primary("Log In Anyway", |s: &mut Commit| s.pressed.push("primary"))
        .default_button(false)
        .initial_focus(s.initial.clone().unwrap_or(super::Focus::Close))
        .build(&look, &mut layer);
    rune_kit::root(col(), layer)
}

#[test]
fn a_dialog_opening_on_close_dismisses_on_enter_and_tabs_on_in_document_order() {
    let focused = |rt: &Runtime<Commit>| {
        rt.elements()
            .into_iter()
            .find(|e| e.focused)
            .and_then(|e| e.key)
    };
    let open = || {
        let mut rt = Runtime::new(
            Commit::default(),
            commit_view,
            (600.0, 400.0),
            Env::new(false, 1.0),
        );
        rt.frame(0.0);
        rt.frame(0.3);
        rt
    };
    let mut rt = open();
    assert_eq!(focused(&rt).as_deref(), Some("d-close"));
    rt.key(key(Key::Enter));
    rt.frame(1.0 / 60.0);
    rt.frame(1.0 / 60.0);
    assert_eq!(rt.state.dismissed, 1, "Enter on close dismisses");
    assert!(rt.state.pressed.is_empty(), "{:?}", rt.state.pressed);

    let mut rt = open();
    let mut cycle = Vec::new();
    for _ in 0..3 {
        rt.key(key(Key::Tab));
        rt.frame(1.0 / 60.0);
        cycle.extend(focused(&rt));
    }
    assert_eq!(cycle, ["d-other", "d-primary", "d-close"]);
}

#[test]
fn the_initial_button_opens_focused_and_tab_keeps_document_order() {
    let focused = |rt: &Runtime<Commit>| {
        rt.elements()
            .into_iter()
            .find(|e| e.focused)
            .and_then(|e| e.key)
    };
    for (initial, want) in [
        (
            super::Focus::Primary,
            ["d-primary", "d-close", "d-other", "d-primary"],
        ),
        (
            super::Focus::Action("other".into()),
            ["d-other", "d-primary", "d-close", "d-other"],
        ),
    ] {
        let state = Commit {
            initial: Some(initial.clone()),
            ..Commit::default()
        };
        let mut rt = Runtime::new(state, commit_view, (600.0, 400.0), Env::new(false, 1.0));
        rt.frame(0.0);
        rt.frame(0.3);
        let mut seen = vec![focused(&rt).unwrap_or_default()];
        for _ in 0..3 {
            rt.key(key(Key::Tab));
            rt.frame(1.0 / 60.0);
            seen.push(focused(&rt).unwrap_or_default());
        }
        assert_eq!(seen, want, "{initial:?}");
    }
}

#[test]
fn primary_tx_can_chain_a_dialog_with_the_focus_ring_cleared() {
    #[derive(Default)]
    struct Chain {
        step: u8,
    }

    fn chain_view(s: &Chain, _cx: &mut Cx<Chain>) -> El {
        let mut look = strata_kit::look::Look::fallback(false);
        look.animations = false;
        let mut layer = Vec::new();
        super::StrataDialog::new("d1", "First?", |s: &mut Chain| s.step = 0)
            .open(s.step == 1)
            .initial_focus(super::Focus::Primary)
            .primary_tx("Next", |s: &mut Chain, tx: &mut rune::Tx| {
                s.step = 2;
                tx.focus_when_shown("d2-primary", false);
            })
            .build(&look, &mut layer);
        super::StrataDialog::new("d2", "Second?", |s: &mut Chain| s.step = 0)
            .open(s.step == 2)
            .return_focus("opener")
            .initial_focus(super::Focus::Primary)
            .primary("Done", |s: &mut Chain| s.step = 0)
            .build(&look, &mut layer);
        let opener = Button::new("Open").build(&look.kit).key("opener");
        rune_kit::root(col().child(opener), layer)
    }

    let mut rt = Runtime::new(
        Chain { step: 0 },
        chain_view,
        (600.0, 400.0),
        Env::new(false, 1.0),
    );
    rt.frame(0.0);
    rt.update(|_, tx| tx.focus("opener", true));
    rt.frame(1.0 / 60.0);
    rt.update(|s, _| s.step = 1);
    rt.frame(1.0 / 60.0);

    let button = |rt: &Runtime<Chain>, k: &str| {
        rt.elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some(k))
            .expect("button mounted")
    };
    assert!(button(&rt, "d1-primary").focus_visible);

    rt.key(key(Key::Enter));
    rt.frame(1.0 / 60.0);
    rt.frame(1.0 / 60.0);
    let second = button(&rt, "d2-primary");
    assert!(second.focused, "chained primary has focus");
    assert!(!second.focus_visible, "ring=false cleared focus_visible");

    rt.key(key(Key::Escape));
    rt.frame(1.0 / 60.0);
    assert!(
        button(&rt, "opener").focused,
        "return_focus restores opener"
    );
}

#[test]
fn close_label_defaults_empty_and_uses_supplied_text() {
    struct LabelCase {
        close_label: Option<&'static str>,
    }

    fn view(s: &LabelCase, _cx: &mut Cx<LabelCase>) -> El {
        let look = strata_kit::look::Look::fallback(false);
        let mut layer = Vec::new();
        let mut dialog = super::StrataDialog::new("d", "Title", |_: &mut LabelCase| {}).open(true);
        if let Some(label) = s.close_label {
            dialog = dialog.close_label(label);
        }
        dialog.build(&look, &mut layer);
        rune_kit::root(col(), layer)
    }

    for (supplied, expected) in [
        (None, ""),
        (
            Some("Fermer la boîte de dialogue"),
            "Fermer la boîte de dialogue",
        ),
    ] {
        let mut rt = Runtime::new(
            LabelCase {
                close_label: supplied,
            },
            view,
            (600.0, 400.0),
            Env::new(false, 1.0),
        );
        rt.frame(0.0);
        rt.frame(0.3);
        let close = rt
            .elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some("d-close"))
            .expect("close button mounted");
        assert_eq!(close.label.as_deref().unwrap_or(""), expected);
    }
}

struct RingCase {
    open: bool,
    tone: super::Tone,
    initial: super::Focus,
    ring_override: Option<bool>,
}

fn ring_view(s: &RingCase, _cx: &mut Cx<RingCase>) -> El {
    let mut look = strata_kit::look::Look::fallback(false);
    look.animations = false;
    let mut layer = Vec::new();
    let mut dialog = super::StrataDialog::new("d", "Confirm?", |s: &mut RingCase| {
        s.open = false;
    })
    .open(s.open)
    .tone(s.tone)
    .secondary("Cancel", |s: &mut RingCase| s.open = false)
    .primary("Delete", |s: &mut RingCase| s.open = false)
    .initial_focus(s.initial.clone());
    if let Some(show) = s.ring_override {
        dialog = dialog.initial_focus_ring(show);
    }
    dialog.build(&look, &mut layer);
    let opener = Button::new("Open").build(&look.kit).key("opener");
    rune_kit::root(col().child(opener), layer)
}

fn find_ring_el(rt: &Runtime<RingCase>, key_name: &str) -> rune::ElementInfo {
    rt.elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some(key_name))
        .unwrap_or_else(|| panic!("expected element {key_name}"))
}

fn open_from_pointer(
    tone: super::Tone,
    initial: super::Focus,
    ring_override: Option<bool>,
) -> Runtime<RingCase> {
    let mut rt = Runtime::new(
        RingCase {
            open: false,
            tone,
            initial,
            ring_override,
        },
        ring_view,
        (600.0, 400.0),
        Env::new(false, 1.0),
    );
    rt.frame(0.0);
    // Pointer modality before opening (e.g. clicked a file, then pressed Shift+Delete).
    rt.update(|_, tx| tx.focus("opener", false));
    rt.frame(1.0 / 60.0);
    assert!(!find_ring_el(&rt, "opener").focus_visible);
    rt.update(|s, _| s.open = true);
    rt.frame(1.0 / 60.0);
    rt
}

#[test]
fn initial_focus_ring_shows_on_danger_and_opted_in_dialogs_from_pointer_modality() {
    for (tone, initial, ring_override, key_name, want_visible) in [
        (
            super::Tone::Danger,
            super::Focus::Primary,
            None,
            "d-primary",
            true,
        ),
        (
            super::Tone::Danger,
            super::Focus::Secondary,
            None,
            "d-secondary",
            true,
        ),
        (
            super::Tone::Danger,
            super::Focus::Close,
            None,
            "d-close",
            true,
        ),
        (
            super::Tone::Accent,
            super::Focus::Primary,
            None,
            "d-primary",
            false,
        ),
        (
            super::Tone::Accent,
            super::Focus::Primary,
            Some(true),
            "d-primary",
            true,
        ),
        (
            super::Tone::Danger,
            super::Focus::Primary,
            Some(false),
            "d-primary",
            false,
        ),
    ] {
        let mut rt = open_from_pointer(tone, initial.clone(), ring_override);
        let initial_el = find_ring_el(&rt, key_name);
        assert!(
            initial_el.focused,
            "{tone:?} {initial:?} {ring_override:?}: {key_name} focused"
        );
        assert_eq!(
            initial_el.focus_visible, want_visible,
            "{tone:?} {initial:?} {ring_override:?}: {key_name} focus_visible"
        );

        if initial == super::Focus::Primary && want_visible {
            rt.key(key(Key::Left));
            rt.frame(1.0 / 60.0);
            let secondary = find_ring_el(&rt, "d-secondary");
            let primary = find_ring_el(&rt, "d-primary");
            assert!(secondary.focused && secondary.focus_visible);
            assert!(!primary.focused && !primary.focus_visible);
        }
    }
}

#[test]
fn initial_focus_ring_skips_later_pointer_focus_and_repromotes_on_reopen() {
    let mut rt = open_from_pointer(super::Tone::Danger, super::Focus::Primary, None);
    let primary = find_ring_el(&rt, "d-primary");
    assert!(primary.focused && primary.focus_visible);

    // Move focus off primary, then return to primary under pointer modality: no ring.
    rt.key(key(Key::Left));
    rt.frame(1.0 / 60.0);
    assert!(find_ring_el(&rt, "d-secondary").focused);

    rt.update(|_, tx| tx.focus("d-primary", false));
    rt.frame(1.0 / 60.0);
    let primary = find_ring_el(&rt, "d-primary");
    assert!(primary.focused);
    assert!(
        !primary.focus_visible,
        "later pointer focus on the initial button must not show a keyboard ring"
    );

    // Close and reopen the same dialog key under pointer modality: mount promotes again.
    rt.update(|s, _| s.open = false);
    rt.frame(1.0 / 60.0);
    rt.update(|_, tx| tx.focus("opener", false));
    rt.frame(1.0 / 60.0);
    assert!(!find_ring_el(&rt, "opener").focus_visible);

    rt.update(|s, _| s.open = true);
    rt.frame(1.0 / 60.0);
    let primary = find_ring_el(&rt, "d-primary");
    assert!(
        primary.focused && primary.focus_visible,
        "reopening the same dialog key must promote focus_visible again"
    );
}

struct ScaleState {
    look: Look,
    primary_label: &'static str,
    secondary_label: &'static str,
    extra_label: Option<&'static str>,
    pressed: Vec<&'static str>,
}

fn scale_view(s: &ScaleState, _cx: &mut Cx<ScaleState>) -> El {
    let mut layer = Vec::new();
    let mut dialog =
        super::StrataDialog::new("d", "Permanently delete 1 item?", |_: &mut ScaleState| {})
            .open(true)
            .close_label("Close")
            .width(super::MESSAGE_WIDTH)
            .icon(IconName::Trash)
            .tone(super::Tone::Danger)
            .subtitle("1 item · 12 B will be permanently deleted")
            .secondary(s.secondary_label, |s: &mut ScaleState| {
                s.pressed.push("secondary");
            })
            .primary(s.primary_label, |s: &mut ScaleState| {
                s.pressed.push("primary");
            })
            .initial_focus(super::Focus::Primary);
    if let Some(extra) = s.extra_label {
        dialog = dialog.action("reveal", extra, |s: &mut ScaleState| {
            s.pressed.push("reveal");
        });
    }
    dialog.build(&s.look, &mut layer);
    rune_kit::root(col(), layer)
}

fn find_scale_el(rt: &Runtime<ScaleState>, key_name: &str) -> rune::ElementInfo {
    rt.elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some(key_name))
        .unwrap_or_else(|| panic!("expected element {key_name}"))
}

fn click_el_center(rt: &mut Runtime<ScaleState>, key_name: &str) {
    let info = find_scale_el(rt, key_name);
    let cx = info.rect[0] + info.rect[2] * 0.5;
    let cy = info.rect[1] + info.rect[3] * 0.5;
    rt.pointer_move(cx, cy);
    rt.pointer_down(cx, cy);
    rt.pointer_up(cx, cy);
    rt.frame(1.0 / 60.0);
    rt.frame(1.0 / 60.0);
}

fn assert_header_icon_bezel(
    rt: &Runtime<ScaleState>,
    look: &Look,
    dialog: &rune::ElementInfo,
    title: &rune::ElementInfo,
    label: &str,
) {
    let expected_bezel = super::action::icon_box_side(look);
    assert!(
        expected_bezel >= look.icon_size.lg + 2.0 * look.space.md - 0.5
            && expected_bezel >= super::ICON_BOX,
        "{label}: bezel {expected_bezel} must enclose icon {}",
        look.icon_size.lg
    );
    let title_offset = title.rect[0] - dialog.rect[0];
    assert!(
        title_offset >= look.space.xl + expected_bezel + look.space.lg - 1.0,
        "{label}: title x offset {title_offset:.1} collides with bezel {expected_bezel:.1}"
    );
    let bezel = rt
        .instances
        .iter()
        .find(|inst| {
            (inst.rect[2] - expected_bezel).abs() <= 1.5
                && (inst.rect[3] - expected_bezel).abs() <= 1.5
                && inst.rect[0] >= dialog.rect[0]
                && inst.rect[0] + inst.rect[2] <= title.rect[0] + 0.5
        })
        .unwrap_or_else(|| {
            panic!(
                "{label}: expected rendered icon bezel of size {expected_bezel:.1} left of title {:?} in dialog {:?}",
                title.rect, dialog.rect
            )
        });
    let icon_inside_bezel = rt.instances.iter().any(|inst| {
        (inst.rect[2] - look.icon_size.lg).abs() <= 1.5
            && (inst.rect[3] - look.icon_size.lg).abs() <= 1.5
            && inst.rect[0] >= bezel.rect[0]
            && inst.rect[1] >= bezel.rect[1]
            && inst.rect[0] + inst.rect[2] <= bezel.rect[0] + bezel.rect[2] + 0.5
            && inst.rect[1] + inst.rect[3] <= bezel.rect[1] + bezel.rect[3] + 0.5
    });
    assert!(
        icon_inside_bezel,
        "{label}: scaled icon ({}) must sit inside bezel {:?}",
        look.icon_size.lg, bezel.rect
    );
}

fn assert_buttons_contained_and_disjoint(
    buttons: &[(&str, rune::ElementInfo)],
    dialog: &rune::ElementInfo,
    look: &Look,
    label: &str,
) {
    let font_size = look.kit.ty.ui_medium.size;
    let line_height = typography::line_of(look.kit.ty.ui_medium);
    for (name, btn) in buttons {
        assert!(
            btn.rect[0] >= dialog.rect[0] - 0.5
                && btn.rect[0] + btn.rect[2] <= dialog.rect[0] + dialog.rect[2] + 0.5,
            "{label}: {name} ({:?}) overflows dialog ({:?})",
            btn.rect,
            dialog.rect
        );
        assert!(
            btn.rect[3] >= font_size && btn.rect[3] >= line_height,
            "{label}: {name} height {:.1} smaller than font {font_size:.1} / line {line_height:.1}",
            btn.rect[3]
        );
        assert!(
            btn.visible[2] >= btn.rect[2] - 1.0 && btn.visible[3] >= btn.rect[3] - 1.0,
            "{label}: {name} clipped: visible {:?} vs rect {:?}",
            btn.visible,
            btn.rect
        );
    }
    for i in 0..buttons.len() {
        for j in (i + 1)..buttons.len() {
            let (na, a) = &buttons[i];
            let (nb, b) = &buttons[j];
            let horiz_sep = a.rect[0] + a.rect[2] <= b.rect[0] + 0.5
                || b.rect[0] + b.rect[2] <= a.rect[0] + 0.5;
            let vert_sep = a.rect[1] + a.rect[3] + look.space.md - 0.5 <= b.rect[1]
                || b.rect[1] + b.rect[3] + look.space.md - 0.5 <= a.rect[1];
            assert!(
                horiz_sep || vert_sep,
                "{label}: {na} ({:?}) overlaps {nb} ({:?})",
                a.rect,
                b.rect
            );
        }
    }
}

fn verify_dialog_scale_case(
    look: &Look,
    viewport: (f32, f32),
    extra_label: Option<&'static str>,
    label: &str,
) -> f32 {
    let state = ScaleState {
        look: look.clone(),
        primary_label: "Permanently delete 1 item",
        secondary_label: "Cancel",
        extra_label,
        pressed: Vec::new(),
    };
    let mut rt = Runtime::new(state, scale_view, viewport, Env::new(false, 1.0));
    rt.frame(0.0);
    rt.frame(1.0 / 60.0);

    let dialog = find_scale_el(&rt, "d-dialog");
    let title = find_scale_el(&rt, "d-title");
    assert_header_icon_bezel(&rt, look, &dialog, &title, label);

    let mut buttons = vec![
        ("d-secondary", find_scale_el(&rt, "d-secondary")),
        ("d-primary", find_scale_el(&rt, "d-primary")),
    ];
    if extra_label.is_some() {
        buttons.push(("d-reveal", find_scale_el(&rt, "d-reveal")));
    }
    assert_buttons_contained_and_disjoint(&buttons, &dialog, look, label);
    let short_h = buttons[0].1.rect[3];

    click_el_center(&mut rt, "d-secondary");
    click_el_center(&mut rt, "d-primary");
    if extra_label.is_some() {
        click_el_center(&mut rt, "d-reveal");
        assert_eq!(rt.state.pressed, ["secondary", "primary", "reveal"]);
    } else {
        assert_eq!(rt.state.pressed, ["secondary", "primary"]);
    }

    rt.state.pressed.clear();
    rt.update(|_, tx| tx.focus("d-primary", true));
    rt.frame(1.0 / 60.0);
    rt.key(key(Key::Left));
    rt.frame(1.0 / 60.0);
    rt.key(key(Key::Enter));
    rt.frame(1.0 / 60.0);
    rt.frame(1.0 / 60.0);
    assert_eq!(
        rt.state.pressed,
        ["secondary"],
        "{label}: keyboard Left+Enter activates secondary"
    );
    short_h
}

#[test]
fn dialog_buttons_and_header_icon_scale_and_stay_contained_across_text_sizes() {
    let extra_long =
        "Show \"very_long_filename_without_any_spaces_1234567890_report.txt\" in Folder";
    let mut prev_short_height = 0.0f32;

    for text_size in [13u16, 14, 24, 32, 48] {
        let look = Look::fallback(false).with_params(&LookParams {
            text_size,
            animations: false,
            ..LookParams::default()
        });
        for (viewport, extra_label) in [
            ((1200.0, 900.0), None),
            ((1200.0, 900.0), Some(extra_long)),
            ((420.0, 900.0), Some(extra_long)),
        ] {
            let label = format!("text_size={text_size} vp={viewport:?}");
            let short_h = verify_dialog_scale_case(&look, viewport, extra_label, &label);
            if extra_label.is_none() && viewport.0 > 1000.0 {
                assert!(
                    short_h > prev_short_height,
                    "{label}: button height {short_h:.1} should grow past {prev_short_height:.1}"
                );
                prev_short_height = short_h;
            }
        }
    }
}

#[test]
fn flex_body_shrinks_inner_scroll_list_and_clips_overflow_at_large_text_sizes() {
    const WARNING: &str = "These items will be permanently deleted. This action cannot be undone.";

    struct FlexCase {
        look: Look,
        min_list_h: f32,
        cancelled: usize,
    }

    let view = |s: &FlexCase, _cx: &mut Cx<FlexCase>| {
        let look = &s.look;
        let rows = (0..30).map(|i| {
            rune::text(format!("item-{i:02}.txt"))
                .font(look.kit.ty.ui)
                .color(look.kit.c.text_base)
                .min_h(look.frame.control)
        });
        let list = col()
            .key("d-items")
            .w_full()
            .shrink()
            .min_h(s.min_list_h)
            .max_h(256.0)
            .scroll(rune::ScrollSpec {
                stick_bottom: false,
            })
            .child(col().w_full().py(look.space.md).children(rows));
        let mut layer = Vec::new();
        super::StrataDialog::new("d", "Permanently delete 30 items?", |s: &mut FlexCase| {
            s.cancelled += 1;
        })
        .open(true)
        .close_label("Close")
        .width(super::MESSAGE_WIDTH)
        .tone(super::Tone::Danger)
        .flex_body(true)
        .child(list)
        .message(WARNING)
        .secondary("Cancel", |s: &mut FlexCase| {
            s.cancelled += 1;
        })
        .primary("Delete", |_: &mut FlexCase| {})
        .build(look, &mut layer);
        rune_kit::root(col(), layer)
    };

    for (text_size, viewport, require_unclipped_warning) in [
        (13u16, (440.0, 420.0), true),
        (24u16, (440.0, 420.0), false),
        (48u16, (1200.0, 760.0), false),
    ] {
        let look = Look::fallback(false).with_params(&LookParams {
            text_size,
            animations: false,
            ..LookParams::default()
        });
        let row_h = look
            .frame
            .control
            .max(look.icon_size.md)
            .max(typography::line_of(look.kit.ty.ui));
        let min_list_h = (row_h + 2.0 * look.space.md).min(256.0);
        let state = FlexCase {
            look: look.clone(),
            min_list_h,
            cancelled: 0,
        };
        let mut rt = Runtime::new(state, view, viewport, Env::new(false, 1.0));
        rt.frame(0.0);
        rt.frame(1.0 / 60.0);

        let elements = rt.elements();
        let find = |k: &str| {
            elements
                .iter()
                .find(|el| el.key.as_deref() == Some(k))
                .unwrap_or_else(|| panic!("text_size={text_size} vp={viewport:?}: missing {k}"))
                .clone()
        };
        let dialog = find("d-dialog");
        let body = find("d-body");
        let scrollbar = find("d-body-scrollbar");
        let items = find("d-items");
        let cancel = find("d-secondary");
        let confirm = find("d-primary");
        let warning = elements
            .iter()
            .find(|el| el.label.as_deref() == Some(WARNING))
            .expect("warning message")
            .clone();

        assert!(
            body.clips && body.scroll_axes == [false, true],
            "text_size={text_size} vp={viewport:?}: flex_body must still clip and scroll overflow"
        );
        assert!(items.clips && items.scroll_axes == [false, true]);
        assert!(
            items.rect[3] >= min_list_h - 0.5 && items.rect[3] <= 256.0 + 0.5,
            "text_size={text_size} vp={viewport:?}: list height {:.1} outside [{min_list_h:.1}, 256.0]",
            items.rect[3]
        );
        if require_unclipped_warning {
            assert!(
                items.rect[3] < 256.0,
                "normal 440x420 should shrink list below 256 px, got {:.1}",
                items.rect[3]
            );
            assert!(
                warning.visible[3] >= warning.rect[3] - 1.0,
                "normal 440x420 warning clipped: visible={:?} rect={:?}",
                warning.visible,
                warning.rect
            );
        }
        let body_overflows = warning.visible[3] < warning.rect[3] - 0.5;
        assert_eq!(
            scrollbar.opacity > 0.99 && scrollbar.rect[3] > 0.0,
            body_overflows,
            "text_size={text_size} vp={viewport:?}: scrollbar visibility (opacity={} rect={:?}) must match body overflow ({body_overflows})",
            scrollbar.opacity,
            scrollbar.rect
        );

        // Body clips above footer buttons so warning text never paints over them.
        let footer_top = cancel.rect[1].min(confirm.rect[1]);
        assert!(
            body.rect[1] + body.rect[3] <= footer_top + 0.5,
            "text_size={text_size} vp={viewport:?}: body {:?} overlaps footer top {footer_top:.1}",
            body.rect
        );
        if warning.visible[3] > 0.0 {
            assert!(
                warning.visible[1] + warning.visible[3] <= footer_top + 0.5,
                "text_size={text_size} vp={viewport:?}: visible warning {:?} paints over footer top {footer_top:.1}",
                warning.visible
            );
        }

        // Footer buttons stay inside the dialog, unclipped, and clickable.
        for (name, btn) in [("cancel", &cancel), ("confirm", &confirm)] {
            assert!(
                btn.visible[2] >= btn.rect[2] - 1.0
                    && btn.visible[3] >= btn.rect[3] - 1.0
                    && btn.rect[1] + btn.rect[3] <= dialog.rect[1] + dialog.rect[3] + 0.5,
                "text_size={text_size} vp={viewport:?}: {name} {:?} clipped or outside dialog {:?}",
                btn.rect,
                dialog.rect
            );
        }
        let cx = cancel.visible[0] + cancel.visible[2] * 0.5;
        let cy = cancel.visible[1] + cancel.visible[3] * 0.5;
        rt.pointer_move(cx, cy);
        rt.pointer_down(cx, cy);
        rt.pointer_up(cx, cy);
        rt.frame(1.0 / 60.0);
        rt.frame(1.0 / 60.0);
        assert_eq!(
            rt.state.cancelled, 1,
            "text_size={text_size} vp={viewport:?}: Cancel button must remain clickable"
        );
    }
}

#[test]
fn message_paragraphs_wrap_long_bulleted_paths_without_orphaning_bullets_or_overflowing() {
    let message = "2 items could not be deleted. The remaining items were processed.\n\n\
• blk1/sub1/very_long_blocker_name_0123456789_abcdefghijklmnopqrstuvwxyz_0123456789_abcdefghijklmnopqrstuvwxyz_end.txt: Permission denied\n\n\
• very_long_slashless_blocker_name_0123456789_abcdefghijklmnopqrstuvwxyz_0123456789_abcdefghijklmnopqrstuvwxyz_end.txt: Permission denied\n\n\
• blk2/sub2/second_blocker.txt: Permission denied";

    struct MsgState {
        look: Look,
        message: String,
    }

    let view = |s: &MsgState, _cx: &mut Cx<MsgState>| {
        let mut layer = Vec::new();
        super::StrataDialog::new("d", "Completed with errors", |_: &mut MsgState| {})
            .open(true)
            .close_label("Close")
            .width(super::MESSAGE_WIDTH)
            .tone(super::Tone::Danger)
            .subtitle("Some items could not be processed")
            .message(s.message.clone())
            .secondary(
                "Show “very_long_blocker…qrstuvwxyz_end.txt” in Folder",
                |_: &mut MsgState| {},
            )
            .primary("Close", |_: &mut MsgState| {})
            .build(&s.look, &mut layer);
        rune_kit::root(col(), layer)
    };

    let look = Look::fallback(false).with_params(&LookParams {
        animations: false,
        ..LookParams::default()
    });
    let mut text_sys =
        rune::text::TextSystem::new(strata_kit::fonts::FONTS, strata_kit::fonts::FAMILIES);

    for viewport in [(1200.0, 760.0), (460.0, 420.0)] {
        let mut rt = Runtime::new(
            MsgState {
                look: look.clone(),
                message: message.to_owned(),
            },
            view,
            viewport,
            Env::new(false, 1.0),
        );
        rt.frame(0.0);
        rt.frame(1.0 / 60.0);

        let elements = rt.elements();
        let dialog = elements
            .iter()
            .find(|el| el.key.as_deref() == Some("d-dialog"))
            .expect("dialog");
        let body = elements
            .iter()
            .find(|el| el.key.as_deref() == Some("d-body"))
            .expect("body");
        let para = elements
            .iter()
            .find(|el| el.label.as_deref() == Some(message))
            .expect("message paragraph");
        let [text_w, _] = para.text_size.expect("laid-out text size");

        assert!(
            para.rect[0] >= body.rect[0] - 0.5
                && para.rect[0] + para.rect[2] <= body.rect[0] + body.rect[2] + 0.5
                && para.rect[0] + para.rect[2] <= dialog.rect[0] + dialog.rect[2] + 0.5,
            "vp={viewport:?}: paragraph {:?} overflows body {:?} or dialog {:?}",
            para.rect,
            body.rect,
            dialog.rect
        );
        assert!(
            text_w <= para.rect[2] + 0.5,
            "vp={viewport:?}: laid-out text width {text_w:.1} overflows paragraph width {:.1}",
            para.rect[2]
        );
        assert!(
            para.visible[2] >= para.rect[2] - 1.0,
            "vp={viewport:?}: paragraph horizontally clipped: visible {:?} vs rect {:?}",
            para.visible,
            para.rect
        );

        let displayed = para.text.as_deref().expect("paragraph displayed text");
        let layout = text_sys.layout_rich_with(
            displayed,
            &[],
            look.kit.ty.ui,
            1.0,
            Some(para.rect[2]),
            rune::text::RichLayoutOptions::new().wrap_anywhere(),
        );
        let visual_lines: Vec<&str> = layout
            .lines()
            .map(|line| displayed[line.text_range()].trim_end_matches(['\r', '\n']))
            .collect();
        let bullet_lines: Vec<&&str> = visual_lines
            .iter()
            .filter(|line| line.starts_with('•'))
            .collect();
        assert_eq!(
            bullet_lines.len(),
            3,
            "vp={viewport:?}: expected 3 bullet items in {visual_lines:?}"
        );
        for line in &bullet_lines {
            let after_bullet = line
                .strip_prefix('•')
                .unwrap_or("")
                .trim_matches(|c: char| c.is_whitespace());
            assert!(
                !after_bullet.is_empty(),
                "vp={viewport:?}: bullet orphaned on its own line in {visual_lines:?}"
            );
        }
    }

    // Normal prose without bullets is untouched by attach_leading_bullets and breaks at spaces.
    let prose = "These items will be permanently deleted. This action cannot be undone.";
    assert_eq!(attach_leading_bullets(prose.to_owned()), prose);
    let plain = text_sys.layout_rich_with(
        prose,
        &[],
        look.kit.ty.ui,
        1.0,
        Some(240.0),
        rune::text::RichLayoutOptions::default(),
    );
    let anywhere = text_sys.layout_rich_with(
        prose,
        &[],
        look.kit.ty.ui,
        1.0,
        Some(240.0),
        rune::text::RichLayoutOptions::new().wrap_anywhere(),
    );
    let plain_ranges: Vec<_> = plain.lines().map(|line| line.text_range()).collect();
    let anywhere_ranges: Vec<_> = anywhere.lines().map(|line| line.text_range()).collect();
    assert_eq!(
        plain_ranges, anywhere_ranges,
        "wrap_anywhere must preserve normal word-boundary wrapping"
    );
}

struct BodyScrollState {
    look: Look,
    open: bool,
    paragraphs: Vec<&'static str>,
    pinned: bool,
}

fn body_scroll_view(s: &BodyScrollState, _cx: &mut Cx<BodyScrollState>) -> El {
    let mut layer = Vec::new();
    let mut dialog =
        super::StrataDialog::new("d", "Verify server identity", |s: &mut BodyScrollState| {
            s.open = false;
        })
        .open(s.open)
        .close_label("Close")
        .subtitle("First connection to this host")
        .icon(IconName::Warning)
        .tone(super::Tone::Danger)
        .width(super::MESSAGE_WIDTH);
    for p in &s.paragraphs {
        dialog = dialog.message(*p);
    }
    dialog
        .child(
            Checkbox::new(s.pinned)
                .label("Pin to sidebar")
                .on_toggle(|s: &mut BodyScrollState| s.pinned = !s.pinned)
                .build(&s.look.kit)
                .key("d-pin"),
        )
        .secondary("Cancel", |s: &mut BodyScrollState| s.open = false)
        .primary("Log In Anyway", |_: &mut BodyScrollState| {})
        .build(&s.look, &mut layer);
    rune_kit::root(col(), layer)
}

fn find_scroll_el(rt: &Runtime<BodyScrollState>, key_name: &str) -> rune::ElementInfo {
    rt.elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some(key_name))
        .unwrap_or_else(|| panic!("expected element {key_name}"))
}

fn find_body_thumb(rt: &Runtime<BodyScrollState>) -> rune::ElementInfo {
    rt.elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some("thumb"))
        .expect("expected body scrollbar thumb")
}

#[test]
fn overflowing_dialog_body_renders_visible_scrollbar_and_scrolls_to_bottom_content() {
    const LONG_WARNING: &str = "The identity of the remote computer (192.0.2.10:2222) is unknown. \
        This happens when you log in to a computer the first time. \
        The identity sent by the remote computer is SHA256:abcdef0123456789abcdef0123456789.";
    const SECOND_WARNING: &str = "If the server did not provide a fingerprint, verify it outside \
        Strata before continuing so you can be sure no third party is intercepting the connection.";

    for (text_size, paragraphs) in [
        (14u16, vec![LONG_WARNING, SECOND_WARNING]),
        (
            24u16,
            vec![
                "The sftp:// backend isn't installed. Install your distribution's gvfs SFTP package.",
            ],
        ),
    ] {
        let look = Look::fallback(false).with_params(&LookParams {
            text_size,
            animations: false,
            ..LookParams::default()
        });
        let state = BodyScrollState {
            look,
            open: true,
            paragraphs,
            pinned: false,
        };
        let mut rt = Runtime::new(
            state,
            body_scroll_view,
            (420.0, 360.0),
            Env::new(false, 1.0),
        );
        rt.frame(0.0);
        rt.frame(1.0 / 60.0);

        let scrollbar = find_scroll_el(&rt, "d-body-scrollbar");
        let thumb = find_body_thumb(&rt);
        let pin_before = find_scroll_el(&rt, "d-pin");

        assert!(
            pin_before.visible[3] < pin_before.rect[3] - 0.5,
            "text_size={text_size}: bottom checkbox should start clipped below the fold: visible={:?} rect={:?}",
            pin_before.visible,
            pin_before.rect
        );
        assert!(
            scrollbar.opacity > 0.99 && scrollbar.rect[3] > 0.0,
            "text_size={text_size}: overflowing body must render visible scrollbar: opacity={} rect={:?}",
            scrollbar.opacity,
            scrollbar.rect
        );
        assert!(
            thumb.rect[2] > 0.0 && thumb.rect[3] > 0.0 && thumb.rect[3] < scrollbar.rect[3],
            "text_size={text_size}: thumb {:?} must fit proportionally inside track {:?}",
            thumb.rect,
            scrollbar.rect
        );

        // Drag the scrollbar thumb to the bottom of the track to reveal the checkbox.
        let drag_x = scrollbar.rect[0] + scrollbar.rect[2] * 0.5;
        let drag_start_y = thumb.rect[1] + thumb.rect[3] * 0.5;
        let drag_end_y = scrollbar.rect[1] + scrollbar.rect[3];
        rt.pointer_move(drag_x, drag_start_y);
        rt.pointer_down(drag_x, drag_start_y);
        rt.frame(1.0 / 60.0);
        rt.pointer_move(drag_x, drag_end_y);
        rt.frame(1.0 / 60.0);
        rt.pointer_up(drag_x, drag_end_y);
        rt.frame(1.0 / 60.0);

        let body_after = find_scroll_el(&rt, "d-body");
        let pin_after = find_scroll_el(&rt, "d-pin");
        let thumb_after = find_body_thumb(&rt);
        assert!(
            thumb_after.rect[1] > thumb.rect[1],
            "text_size={text_size}: dragging scrollbar down must move thumb downward ({:.1} -> {:.1})",
            thumb.rect[1],
            thumb_after.rect[1]
        );
        assert!(
            pin_after.visible[3] >= pin_after.rect[3] - 0.5,
            "text_size={text_size}: scrolling to bottom must reveal checkbox cleanly: visible={:?} rect={:?}",
            pin_after.visible,
            pin_after.rect
        );
        assert!(
            pin_after.rect[1] + pin_after.rect[3] < body_after.rect[1] + body_after.rect[3] - 0.5,
            "text_size={text_size}: bottom padding must keep checkbox clear of clip edge: pin={:?} body={:?}",
            pin_after.rect,
            body_after.rect
        );

        // Clicking the revealed checkbox triggers a full view rebuild; the scrollbar stays visible and scrolled.
        let cx = pin_after.visible[0] + pin_after.visible[2] * 0.5;
        let cy = pin_after.visible[1] + pin_after.visible[3] * 0.5;
        rt.pointer_move(cx, cy);
        rt.pointer_down(cx, cy);
        rt.pointer_up(cx, cy);
        rt.frame(1.0 / 60.0);
        rt.frame(1.0 / 60.0);

        assert!(
            rt.state.pinned,
            "text_size={text_size}: revealed bottom checkbox must be clickable"
        );
        let scrollbar_after_rebuild = find_scroll_el(&rt, "d-body-scrollbar");
        assert!(
            scrollbar_after_rebuild.opacity > 0.99 && scrollbar_after_rebuild.rect[3] > 0.0,
            "text_size={text_size}: scrollbar must remain visible across view rebuilds"
        );
        let pin_after_rebuild = find_scroll_el(&rt, "d-pin");
        assert!(
            pin_after_rebuild.visible[3] >= pin_after_rebuild.rect[3] - 0.5,
            "text_size={text_size}: scroll position must survive state rebuilds"
        );
    }
}

#[test]
fn tabbing_to_clipped_dialog_body_control_scrolls_it_into_view_with_margin() {
    const LONG_WARNING: &str = "The identity of the remote computer (192.0.2.10:2222) is unknown. \
        This happens when you log in to a computer the first time. \
        The identity sent by the remote computer is SHA256:abcdef0123456789abcdef0123456789.";
    const SECOND_WARNING: &str = "If the server did not provide a fingerprint, verify it outside \
        Strata before continuing so you can be sure no third party is intercepting the connection.";

    for (text_size, paragraphs) in [
        (14u16, vec![LONG_WARNING, SECOND_WARNING]),
        (
            24u16,
            vec![
                "The sftp:// backend isn't installed. Install your distribution's gvfs SFTP package.",
            ],
        ),
    ] {
        let mut rt = Runtime::new(
            BodyScrollState {
                look: Look::fallback(false).with_params(&LookParams {
                    text_size,
                    animations: false,
                    ..LookParams::default()
                }),
                open: true,
                paragraphs,
                pinned: false,
            },
            body_scroll_view,
            (420.0, 360.0),
            Env::new(false, 1.0),
        );
        rt.frame(0.0);
        rt.frame(1.0 / 60.0);

        let pin_before = find_scroll_el(&rt, "d-pin");
        assert!(
            pin_before.visible[3] < pin_before.rect[3] - 0.5,
            "text_size={text_size}: fresh dialog should start with d-pin clipped"
        );
        for _ in 0..6 {
            rt.key(KeyEvent {
                key: Key::Tab,
                mods: Mods::default(),
            });
            rt.frame(1.0 / 60.0);
            rt.frame(1.0 / 60.0);
            if find_scroll_el(&rt, "d-pin").focused {
                break;
            }
        }
        let body = find_scroll_el(&rt, "d-body");
        let pin = find_scroll_el(&rt, "d-pin");
        assert!(
            pin.focused,
            "text_size={text_size}: Tab should reach the clipped body checkbox"
        );
        assert!(
            pin.visible[3] >= pin.rect[3] - 0.5,
            "text_size={text_size}: Tabbing to d-pin must reveal it completely: visible={:?} rect={:?}",
            pin.visible,
            pin.rect
        );
        assert!(
            pin.rect[1] + pin.rect[3] < body.rect[1] + body.rect[3] - 0.5,
            "text_size={text_size}: Tab scroll margin must keep d-pin clear of the bottom clip edge: pin={:?} body={:?}",
            pin.rect,
            body.rect
        );
    }
}

#[test]
fn fitting_dialog_body_hides_scrollbar_and_tracks_resize_and_reopen() {
    let look = Look::fallback(false).with_params(&LookParams {
        text_size: 14,
        animations: false,
        ..LookParams::default()
    });
    let state = BodyScrollState {
        look,
        open: true,
        paragraphs: vec![
            "The identity of the remote computer (192.0.2.10:2222) is unknown. \
             This happens when you log in to a computer the first time. \
             The identity sent by the remote computer is SHA256:abcdef0123456789abcdef0123456789.",
            "If the server did not provide a fingerprint, verify it outside Strata before \
             continuing so you can be sure no third party is intercepting the connection.",
        ],
        pinned: false,
    };
    let mut rt = Runtime::new(
        state,
        body_scroll_view,
        (800.0, 720.0),
        Env::new(false, 1.0),
    );
    rt.frame(0.0);
    rt.frame(1.0 / 60.0);

    // Tall viewport: content fits completely, so no scrollbar renders.
    let pin = find_scroll_el(&rt, "d-pin");
    let scrollbar = find_scroll_el(&rt, "d-body-scrollbar");
    assert!(
        pin.visible[3] >= pin.rect[3] - 0.5,
        "fitting dialog should show all body controls without scrolling"
    );
    assert!(
        scrollbar.opacity == 0.0 && scrollbar.rect[3] == 0.0,
        "fitting dialog must not render a visible scrollbar: opacity={} rect={:?}",
        scrollbar.opacity,
        scrollbar.rect
    );

    // Shrink viewport so the body overflows: scrollbar appears and wheel over it scrolls the body.
    rt.set_viewport((420.0, 360.0), 1.0);
    rt.frame(1.0 / 60.0);
    rt.frame(1.0 / 60.0);

    let scrollbar = find_scroll_el(&rt, "d-body-scrollbar");
    assert!(
        scrollbar.opacity > 0.99 && scrollbar.rect[3] > 0.0,
        "shrinking viewport into overflow must reveal scrollbar: opacity={} rect={:?}",
        scrollbar.opacity,
        scrollbar.rect
    );
    let pin_y_before = find_scroll_el(&rt, "d-pin").rect[1];
    let sx = scrollbar.rect[0] + scrollbar.rect[2] * 0.5;
    let sy = scrollbar.rect[1] + scrollbar.rect[3] * 0.5;
    rt.wheel(sx, sy, -400.0);
    for _ in 0..10 {
        rt.frame(1.0 / 60.0);
    }
    let pin_after_wheel = find_scroll_el(&rt, "d-pin");
    assert!(
        pin_after_wheel.rect[1] < pin_y_before,
        "wheel over the scrollbar must scroll the dialog body downward"
    );

    // Grow viewport back so content fits again: scrollbar disappears.
    rt.set_viewport((800.0, 720.0), 1.0);
    rt.frame(1.0 / 60.0);
    rt.frame(1.0 / 60.0);
    let scrollbar = find_scroll_el(&rt, "d-body-scrollbar");
    assert!(
        scrollbar.opacity == 0.0 && scrollbar.rect[3] == 0.0,
        "returning to a fitting viewport must hide the scrollbar: opacity={} rect={:?}",
        scrollbar.opacity,
        scrollbar.rect
    );

    // Close and reopen in a short viewport: fresh scrollbar mounts cleanly at top and scrolls.
    rt.set_viewport((420.0, 360.0), 1.0);
    rt.update(|s, _| s.open = false);
    for _ in 0..20 {
        rt.frame(1.0 / 60.0);
    }
    rt.update(|s, _| s.open = true);
    for _ in 0..20 {
        rt.frame(1.0 / 60.0);
    }

    let scrollbar = find_scroll_el(&rt, "d-body-scrollbar");
    let pin_reopened = find_scroll_el(&rt, "d-pin");
    assert!(
        pin_reopened.visible[3] < pin_reopened.rect[3] - 0.5,
        "reopened dialog should start at the top with bottom control clipped"
    );
    assert!(
        scrollbar.opacity > 0.99 && scrollbar.rect[3] > 0.0,
        "reopened overflowing dialog must show scrollbar cleanly: opacity={} rect={:?}",
        scrollbar.opacity,
        scrollbar.rect
    );
    let sx = scrollbar.rect[0] + scrollbar.rect[2] * 0.5;
    let sy = scrollbar.rect[1] + scrollbar.rect[3] * 0.5;
    rt.wheel(sx, sy, -400.0);
    for _ in 0..10 {
        rt.frame(1.0 / 60.0);
    }
    assert!(
        find_scroll_el(&rt, "d-pin").rect[1] < pin_reopened.rect[1],
        "reopened dialog scrollbar must remain interactive"
    );
}

#[test]
fn narrow_dialog_footer_stacks_full_width_and_restores_horizontal_on_wide_viewport() {
    const FULL_REVEAL: &str =
        "Show “very_long_blocker_name_0123456789_full_accessible.txt” in Folder";
    const SHORT_REVEAL: &str = "Show “locked.txt” in Folder";

    struct StackCase {
        look: Look,
        pressed: Vec<&'static str>,
    }

    let view = |s: &StackCase, _cx: &mut Cx<StackCase>| {
        let mut layer = Vec::new();
        super::StrataDialog::new("d", "Completed with errors", |_: &mut StackCase| {})
            .open(true)
            .close_label("Close")
            .width(super::MESSAGE_WIDTH)
            .tone(super::Tone::Danger)
            .action("reveal", SHORT_REVEAL, |s: &mut StackCase| {
                s.pressed.push("reveal");
            })
            .action_accessible_label("reveal", FULL_REVEAL)
            .secondary("Done", |s: &mut StackCase| s.pressed.push("done"))
            .primary("Delete Permanently", |s: &mut StackCase| {
                s.pressed.push("retry");
            })
            .initial_focus(super::Focus::Primary)
            .build(&s.look, &mut layer);
        rune_kit::root(col(), layer)
    };

    let look = Look::fallback(false).with_params(&LookParams {
        animations: false,
        ..LookParams::default()
    });
    let mut rt = Runtime::new(
        StackCase {
            look: look.clone(),
            pressed: Vec::new(),
        },
        view,
        (1200.0, 760.0),
        Env::new(false, 1.0),
    );
    rt.frame(0.0);
    rt.frame(1.0 / 60.0);

    let find = |rt: &Runtime<StackCase>, k: &str| {
        rt.elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some(k))
            .unwrap_or_else(|| panic!("missing {k}"))
    };

    // Wide viewport: horizontal [Reveal, Done, Retry] with full accessible name on Reveal.
    let dialog = find(&rt, "d-dialog");
    let reveal = find(&rt, "d-reveal");
    let done = find(&rt, "d-secondary");
    let retry = find(&rt, "d-primary");
    assert_eq!(reveal.label.as_deref(), Some(FULL_REVEAL));
    assert!(
        rt.elements()
            .iter()
            .any(|el| el.text.as_deref() == Some(SHORT_REVEAL)),
        "drawn button label must remain the shortened text"
    );
    assert!(
        (reveal.rect[1] - done.rect[1]).abs() <= 1.0
            && (done.rect[1] - retry.rect[1]).abs() <= 1.0
            && reveal.rect[0] + reveal.rect[2] <= done.rect[0] + 0.5
            && done.rect[0] + done.rect[2] <= retry.rect[0] + 0.5,
        "wide footer must lay out horizontally: reveal={:?} done={:?} retry={:?}",
        reveal.rect,
        done.rect,
        retry.rect
    );
    assert!(
        done.rect[2] < dialog.rect[2] * 0.5,
        "wide footer buttons should stay natural width, not full width"
    );

    // Narrow viewport: buttons exceed footer width and stack vertically full-width in order.
    rt.set_viewport((360.0, 500.0), 1.0);
    rt.frame(1.0 / 60.0);
    rt.frame(1.0 / 60.0);
    rt.settle_all();
    rt.frame(1.0 / 60.0);

    let dialog = find(&rt, "d-dialog");
    let reveal = find(&rt, "d-reveal");
    let done = find(&rt, "d-secondary");
    let retry = find(&rt, "d-primary");
    let expected_w = dialog.rect[2] - 2.0 * look.space.xl;
    for (name, btn) in [("reveal", &reveal), ("done", &done), ("retry", &retry)] {
        assert!(
            (btn.rect[2] - expected_w).abs() <= 1.5,
            "narrow {name} width {:.1} must match full footer inner width {expected_w:.1}",
            btn.rect[2]
        );
        assert!(
            btn.rect[0] >= dialog.rect[0] - 0.5
                && btn.rect[0] + btn.rect[2] <= dialog.rect[0] + dialog.rect[2] + 0.5,
            "narrow {name} {:?} overflows dialog {:?}",
            btn.rect,
            dialog.rect
        );
    }
    assert!(
        reveal.rect[1] + reveal.rect[3] + look.space.md - 0.5 <= done.rect[1]
            && done.rect[1] + done.rect[3] + look.space.md - 0.5 <= retry.rect[1],
        "narrow footer must stack [Reveal, Done, Retry] top-to-bottom: {:?} {:?} {:?}",
        reveal.rect,
        done.rect,
        retry.rect
    );
    assert!(retry.focused, "primary button keeps focus when stacked");

    for k in ["d-reveal", "d-secondary", "d-primary"] {
        let info = find(&rt, k);
        let cx = info.rect[0] + info.rect[2] * 0.5;
        let cy = info.rect[1] + info.rect[3] * 0.5;
        rt.pointer_move(cx, cy);
        rt.pointer_down(cx, cy);
        rt.pointer_up(cx, cy);
        rt.frame(1.0 / 60.0);
    }
    assert_eq!(rt.state.pressed, ["reveal", "done", "retry"]);

    // Returning to a wide viewport restores the horizontal footer row.
    rt.set_viewport((1200.0, 760.0), 1.0);
    rt.frame(1.0 / 60.0);
    rt.frame(1.0 / 60.0);
    rt.settle_all();
    rt.frame(1.0 / 60.0);
    let reveal = find(&rt, "d-reveal");
    let done = find(&rt, "d-secondary");
    let retry = find(&rt, "d-primary");
    assert!(
        (reveal.rect[1] - done.rect[1]).abs() <= 1.0
            && (done.rect[1] - retry.rect[1]).abs() <= 1.0
            && reveal.rect[0] < done.rect[0]
            && done.rect[0] < retry.rect[0],
        "wide viewport must restore horizontal layout: {:?} {:?} {:?}",
        reveal.rect,
        done.rect,
        retry.rect
    );
}

#[test]
fn instant_dialog_shell_opens_and_closes_without_transition_while_animations_are_on() {
    struct MotionCase {
        open: bool,
        instant: bool,
    }

    fn view(s: &MotionCase, _cx: &mut Cx<MotionCase>) -> El {
        let mut look = Look::fallback(false);
        look.animations = true;
        let mut layer = Vec::new();
        let mut shell = super::DialogShell::new("m", "Motion", |s: &mut MotionCase| s.open = false)
            .open(s.open)
            .child(Button::new("OK").build(&look.kit).key("m-ok"));
        shell = if s.instant {
            shell.instant()
        } else {
            shell.fade_only()
        };
        shell.build(&look, &mut layer);
        rune_kit::root(col(), layer)
    }

    let run = |instant: bool| {
        let mut rt = Runtime::new(
            MotionCase {
                open: false,
                instant,
            },
            view,
            (600.0, 400.0),
            Env::new(false, 1.0),
        );
        rt.frame(0.0);
        rt.update(|s, _| s.open = true);
        rt.frame(1.0 / 60.0);
        let open_opacity = rt
            .elements()
            .into_iter()
            .find(|e| !e.exiting && e.key.as_deref() == Some("m-layer"))
            .expect("dialog layer mounted on first open frame")
            .layer_opacity;
        rt.frame(0.5);
        rt.update(|s, _| s.open = false);
        rt.frame(1.0 / 60.0);
        let still_exiting = rt.elements().iter().any(|e| {
            e.exiting && matches!(e.key.as_deref(), Some("m-layer" | super::BACKDROP_KEY))
        });
        (open_opacity, still_exiting)
    };

    let (instant_opacity, instant_exiting) = run(true);
    assert!(
        (instant_opacity - 1.0).abs() < 1e-4,
        "instant shell opens immediately at full opacity, got {instant_opacity}"
    );
    assert!(
        !instant_exiting,
        "instant shell closes immediately with no exiting transition"
    );

    let (fade_opacity, fade_exiting) = run(false);
    assert!(
        fade_opacity < 0.99 || fade_exiting,
        "fade_only shell plays an animated transition while look.animations is true (opacity={fade_opacity}, exiting={fade_exiting})"
    );
}

#[derive(Clone, Copy, Debug)]
enum ShieldMotion {
    Scale,
    FadeOnly,
    Instant,
}

#[derive(Clone, Copy, Debug)]
enum ShieldHost {
    Standalone,
    HostScope,
}

struct ShieldState {
    open: bool,
    second_instant_open: bool,
    animations: bool,
    reduced_motion: bool,
    freeze_motion: bool,
    motion: ShieldMotion,
    host: ShieldHost,
    shield: super::ClosingShield,
    dismissed: u32,
    primary_presses: u32,
    second_primary_presses: u32,
    underlying_presses: u32,
    underlying_secondary: u32,
    underlying_middle: u32,
    root_buttons: u32,
    underlying_wheels: u32,
}

impl ShieldState {
    fn new(animations: bool, reduced_motion: bool, motion: ShieldMotion, host: ShieldHost) -> Self {
        Self {
            open: false,
            second_instant_open: false,
            animations,
            reduced_motion,
            freeze_motion: false,
            motion,
            host,
            shield: super::ClosingShield::default(),
            dismissed: 0,
            primary_presses: 0,
            second_primary_presses: 0,
            underlying_presses: 0,
            underlying_secondary: 0,
            underlying_middle: 0,
            root_buttons: 0,
            underlying_wheels: 0,
        }
    }
}

fn shield_runtime(
    animations: bool,
    reduced_motion: bool,
    motion: ShieldMotion,
    host: ShieldHost,
) -> Runtime<ShieldState> {
    let mut rt = Runtime::new(
        ShieldState::new(animations, reduced_motion, motion, host),
        shield_view,
        (800.0, 600.0),
        Env::new(false, 1.0),
    );
    rt.poll = Some(
        |s: &mut ShieldState, clock: f64, tx: &mut rune::Tx| match s.host {
            ShieldHost::Standalone => {
                super::poll_standalone_closing_shields::<ShieldState>(clock, tx)
            }
            ShieldHost::HostScope => s.shield.poll::<ShieldState>(clock, tx),
        },
    );
    rt
}

fn shield_key_for(host: ShieldHost) -> &'static str {
    match host {
        ShieldHost::Standalone => "d-closing-shield",
        ShieldHost::HostScope => super::CLOSING_SHIELD_KEY,
    }
}

fn has_closing_shield(rt: &Runtime<ShieldState>, host: ShieldHost) -> bool {
    let wanted = shield_key_for(host);
    rt.elements()
        .iter()
        .any(|e| e.key.as_deref() == Some(wanted))
}

fn shield_view(s: &ShieldState, cx: &mut Cx<ShieldState>) -> El {
    if s.freeze_motion {
        cx.time_scale(0.0);
    }
    let mut look = Look::fallback(false);
    look.animations = s.animations;
    let kit = &look.kit;

    let underlying = Button::new("Home")
        .on_press(|s: &mut ShieldState| s.underlying_presses += 1)
        .build(kit)
        .key("under-home")
        .size(120.0, 40.0)
        .on_secondary_press(|s: &mut ShieldState, _, _| s.underlying_secondary += 1)
        .on_middle_press(|s: &mut ShieldState, _| s.underlying_middle += 1);
    let opener = Button::new("Opener")
        .build(kit)
        .key("opener")
        .size(120.0, 40.0);
    let base = col()
        .w_full()
        .h_full()
        .gap(8.0)
        .padding(16.0)
        .on_wheel(|s: &mut ShieldState, _, _| {
            s.underlying_wheels += 1;
            true
        })
        .child(underlying)
        .child(opener);

    let build_primary_dialog = |layer: &mut Vec<El>, open: bool| {
        let mut shell = super::DialogShell::new("d", "Delete?", |s: &mut ShieldState| {
            s.dismissed += 1;
            s.open = false;
        })
        .open(open)
        .reduced_motion(s.reduced_motion)
        .return_focus("opener")
        .width(260.0)
        .child(
            Button::new("Confirm")
                .on_press(|s: &mut ShieldState| s.primary_presses += 1)
                .build(kit)
                .key("d-confirm"),
        );
        shell = match s.motion {
            ShieldMotion::Scale => shell,
            ShieldMotion::FadeOnly => shell.fade_only(),
            ShieldMotion::Instant => shell.instant(),
        };
        shell.build(&look, layer);
    };

    let mut layer = Vec::new();
    match s.host {
        ShieldHost::Standalone => {
            build_primary_dialog(&mut layer, s.open);
        }
        ShieldHost::HostScope => {
            let animate = look.animations && !s.reduced_motion;
            let ((), shield) = s.shield.scope::<ShieldState, _>(animate, || {
                // Early-return caller pattern: closed dialogs do not build a shell at all.
                if s.open {
                    build_primary_dialog(&mut layer, true);
                }
                if s.second_instant_open {
                    super::DialogShell::new("s", "Settings", |s: &mut ShieldState| {
                        s.second_instant_open = false;
                    })
                    .open(true)
                    .instant()
                    .width(260.0)
                    .child(
                        Button::new("Apply")
                            .on_press(|s: &mut ShieldState| s.second_primary_presses += 1)
                            .build(kit)
                            .key("s-apply"),
                    )
                    .build(&look, &mut layer);
                }
            });
            if let Some(shield) = shield {
                layer.insert(0, shield);
            }
        }
    }

    rune_kit::root(base, layer).on_button(|s: &mut ShieldState, _, _| {
        s.root_buttons += 1;
        true
    })
}

fn shield_center(rt: &Runtime<ShieldState>, key_name: &str) -> (f32, f32) {
    let info = rt
        .elements()
        .into_iter()
        .find(|e| !e.exiting && e.key.as_deref() == Some(key_name))
        .unwrap_or_else(|| panic!("expected element {key_name}"));
    (
        info.rect[0] + info.rect[2] * 0.5,
        info.rect[1] + info.rect[3] * 0.5,
    )
}

fn shield_focused(rt: &Runtime<ShieldState>, key_name: &str) -> bool {
    rt.elements()
        .into_iter()
        .any(|e| !e.exiting && e.key.as_deref() == Some(key_name) && e.focused)
}

fn click_point(rt: &mut Runtime<ShieldState>, x: f32, y: f32) {
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(1.0 / 60.0);
}

#[test]
fn animated_dialog_closing_shield_swallows_pointer_and_wheel_until_exit_finishes() {
    for motion in [ShieldMotion::Scale, ShieldMotion::FadeOnly] {
        for host in [ShieldHost::Standalone, ShieldHost::HostScope] {
            let mut rt = shield_runtime(true, false, motion, host);
            rt.frame(0.0);
            assert!(
                !has_closing_shield(&rt, host),
                "{motion:?}/{host:?}: no closing shield may mount at startup before a dialog opens"
            );
            rt.update(|_, tx| tx.focus("opener", true));
            rt.frame(1.0 / 60.0);
            assert!(shield_focused(&rt, "opener"));

            let (hx, hy) = shield_center(&rt, "under-home");
            rt.update(|s, _| s.open = true);
            for _ in 0..20 {
                rt.frame(1.0 / 60.0);
            }
            assert!(
                has_closing_shield(&rt, host),
                "{motion:?}/{host:?}: shield arms while animated dialog is open"
            );

            // First backdrop click over the underlying button dismisses the dialog and starts exit.
            click_point(&mut rt, hx, hy);
            assert_eq!(rt.state.dismissed, 1, "{motion:?}/{host:?}");
            assert!(!rt.state.open, "{motion:?}/{host:?}");
            assert_eq!(rt.state.underlying_presses, 0, "{motion:?}/{host:?}");
            assert!(
                shield_focused(&rt, "opener"),
                "{motion:?}/{host:?}: closing shield must not block focus restoration"
            );

            // 20 ms into the exit transition: the shield is mounted and swallows primary,
            // secondary, middle, extra button, and wheel events without blurring focus.
            rt.frame(0.02);
            assert!(
                has_closing_shield(&rt, host),
                "{motion:?}/{host:?}: shield remains mounted while exit transition fades"
            );
            click_point(&mut rt, hx, hy);
            assert_eq!(
                rt.state.dismissed, 1,
                "{motion:?}/{host:?}: second backdrop click must not re-fire on_dismiss"
            );
            assert_eq!(
                rt.state.underlying_presses, 0,
                "{motion:?}/{host:?}: second backdrop click must not leak to underlying button"
            );
            assert!(
                shield_focused(&rt, "opener"),
                "{motion:?}/{host:?}: clicking the closing shield must preserve restored focus"
            );

            rt.secondary_down(hx, hy);
            rt.secondary_up(hx, hy);
            rt.frame(1.0 / 60.0);
            assert_eq!(
                rt.state.underlying_secondary, 0,
                "{motion:?}/{host:?}: secondary click during close must not leak"
            );

            rt.button_down(hx, hy, rune::PointerButton::Middle);
            rt.button_up(hx, hy, rune::PointerButton::Middle);
            rt.button_down(hx, hy, rune::PointerButton::Back);
            rt.button_up(hx, hy, rune::PointerButton::Back);
            rt.frame(1.0 / 60.0);
            assert_eq!(
                rt.state.underlying_middle, 0,
                "{motion:?}/{host:?}: middle click during close must not leak"
            );
            assert_eq!(
                rt.state.root_buttons, 0,
                "{motion:?}/{host:?}: extra mouse buttons during close must not bubble to root"
            );

            rt.wheel_event(rune::WheelEvent::new(0.0, -40.0).at(hx, hy));
            rt.frame(1.0 / 60.0);
            assert_eq!(
                rt.state.underlying_wheels, 0,
                "{motion:?}/{host:?}: wheel during close must not leak to underlying view"
            );

            // Advance past the exit transition with zero extra user input: the shield settles,
            // unmounts cleanly from elements(), schedules no further wakes, and clicks reach
            // the underlying button again.
            for _ in 0..30 {
                rt.frame(1.0 / 60.0);
            }
            assert!(
                !rt.animating,
                "{motion:?}/{host:?}: close transition and shield must finish animating"
            );
            assert!(
                !has_closing_shield(&rt, host),
                "{motion:?}/{host:?}: closing shield must unmount once exit fade settles"
            );
            assert!(
                rt.wake_deadline().is_none(),
                "{motion:?}/{host:?}: settled closing shield must not keep waking the loop"
            );
            click_point(&mut rt, hx, hy);
            assert_eq!(
                rt.state.underlying_presses, 1,
                "{motion:?}/{host:?}: underlying button must respond once close animation finishes"
            );
        }
    }
}

#[test]
fn instant_and_disabled_animation_dialogs_mount_no_closing_shield() {
    for (animations, reduced_motion, motion) in [
        (false, false, ShieldMotion::Scale),
        (true, true, ShieldMotion::Scale),
        (true, false, ShieldMotion::Instant),
    ] {
        for host in [ShieldHost::Standalone, ShieldHost::HostScope] {
            let mut rt = shield_runtime(animations, reduced_motion, motion, host);
            rt.frame(0.0);
            assert!(
                !has_closing_shield(&rt, host),
                "anim={animations} reduced={reduced_motion} {motion:?}/{host:?}: no shield at startup"
            );
            let (hx, hy) = shield_center(&rt, "under-home");
            rt.update(|s, _| s.open = true);
            rt.frame(1.0 / 60.0);
            assert!(
                !has_closing_shield(&rt, host),
                "anim={animations} reduced={reduced_motion} {motion:?}/{host:?}: no shield while open"
            );

            click_point(&mut rt, hx, hy);
            assert_eq!(
                rt.state.dismissed, 1,
                "anim={animations} reduced={reduced_motion} {motion:?}/{host:?}"
            );
            assert_eq!(rt.state.underlying_presses, 0);
            assert!(
                !has_closing_shield(&rt, host),
                "anim={animations} reduced={reduced_motion} {motion:?}/{host:?}: no shield after close"
            );

            rt.frame(0.02);
            click_point(&mut rt, hx, hy);
            assert_eq!(
                rt.state.underlying_presses, 1,
                "anim={animations} reduced={reduced_motion} {motion:?}/{host:?}: second click must reach underlying button immediately when no exit animation runs"
            );
        }
    }
}

#[test]
fn reopening_or_replacing_dialog_mid_close_supersedes_closing_shield_cleanly() {
    // Re-opening the same animated dialog mid-close keeps the dialog interactive immediately
    // and shields again on the subsequent close.
    for host in [ShieldHost::Standalone, ShieldHost::HostScope] {
        let mut rt = shield_runtime(true, false, ShieldMotion::Scale, host);
        rt.frame(0.0);
        let (hx, hy) = shield_center(&rt, "under-home");
        rt.update(|s, _| s.open = true);
        for _ in 0..20 {
            rt.frame(1.0 / 60.0);
        }

        click_point(&mut rt, hx, hy);
        assert!(!rt.state.open);
        rt.frame(0.02);

        rt.update(|s, _| s.open = true);
        rt.frame(1.0 / 60.0);
        let (cx, cy) = shield_center(&rt, "d-confirm");
        click_point(&mut rt, cx, cy);
        assert_eq!(
            rt.state.primary_presses, 1,
            "{host:?}: reopened dialog controls must work immediately mid-close"
        );

        // Dismiss again and confirm the closing shield still blocks leaks during the new exit.
        click_point(&mut rt, hx, hy);
        rt.frame(0.02);
        click_point(&mut rt, hx, hy);
        assert_eq!(
            rt.state.underlying_presses, 0,
            "{host:?}: re-closing must shield underlying clicks again"
        );
        for _ in 0..30 {
            rt.frame(1.0 / 60.0);
        }
        assert!(
            !has_closing_shield(&rt, host),
            "{host:?}: closing shield unmounts after second close settles"
        );
    }

    // Opening an instant dialog mid-close of an animated dialog cancels the old shield so
    // closing the instant dialog immediately exposes underlying controls.
    let mut rt = shield_runtime(true, false, ShieldMotion::Scale, ShieldHost::HostScope);
    rt.frame(0.0);
    let (hx, hy) = shield_center(&rt, "under-home");
    rt.update(|s, _| s.open = true);
    for _ in 0..20 {
        rt.frame(1.0 / 60.0);
    }

    click_point(&mut rt, hx, hy);
    rt.frame(0.02);
    rt.update(|s, _| s.second_instant_open = true);
    rt.frame(1.0 / 60.0);
    assert!(
        !has_closing_shield(&rt, ShieldHost::HostScope),
        "opening an instant dialog mid-close disarms the previous closing shield"
    );

    let (ax, ay) = shield_center(&rt, "s-apply");
    click_point(&mut rt, ax, ay);
    assert_eq!(rt.state.second_primary_presses, 1);

    // Dismiss the instant dialog and click 20 ms later: no stale shield from the earlier dialog.
    click_point(&mut rt, hx, hy);
    assert!(!rt.state.second_instant_open);
    rt.frame(0.02);
    click_point(&mut rt, hx, hy);
    assert_eq!(
        rt.state.underlying_presses, 1,
        "closing an instant dialog opened mid-close must not inherit the earlier animated dialog's shield"
    );
}

#[test]
fn closed_standalone_dialogs_mount_no_closing_shields() {
    struct Multi {
        open_index: Option<usize>,
    }

    let view = |s: &Multi, _cx: &mut Cx<Multi>| {
        let mut look = Look::fallback(false);
        look.animations = true;
        let mut layer = Vec::new();
        for idx in 0..5 {
            super::StrataDialog::new(
                format!("m-{idx}"),
                format!("Dialog {idx}"),
                |s: &mut Multi| s.open_index = None,
            )
            .open(s.open_index == Some(idx))
            .primary("OK", |s: &mut Multi| s.open_index = None)
            .build(&look, &mut layer);
        }
        rune_kit::root(col().w_full().h_full(), layer)
    };

    let mut rt = Runtime::new(
        Multi { open_index: None },
        view,
        (600.0, 400.0),
        Env::new(false, 1.0),
    );
    rt.poll = Some(|_, clock, tx| super::poll_standalone_closing_shields::<Multi>(clock, tx));
    rt.frame(0.0);

    let count_shields = |rt: &Runtime<Multi>| {
        rt.elements()
            .iter()
            .filter(|e| {
                e.key
                    .as_deref()
                    .is_some_and(|k| k.ends_with("-closing-shield"))
            })
            .count()
    };
    assert_eq!(
        count_shields(&rt),
        0,
        "closed standalone dialogs must emit zero closing shields at startup"
    );

    rt.update(|s, _| s.open_index = Some(2));
    rt.frame(1.0 / 60.0);
    assert_eq!(
        count_shields(&rt),
        1,
        "only the opened standalone dialog mounts a closing shield"
    );

    rt.update(|s, _| s.open_index = None);
    for _ in 0..30 {
        rt.frame(1.0 / 60.0);
    }
    assert_eq!(
        count_shields(&rt),
        0,
        "standalone closing shield unmounts once its exit fade finishes"
    );
}

#[test]
fn frozen_animation_closing_shield_disarms_at_safety_deadline_without_infinite_wakes() {
    for host in [ShieldHost::Standalone, ShieldHost::HostScope] {
        let mut rt = shield_runtime(true, false, ShieldMotion::Scale, host);
        rt.frame(0.0);
        let (hx, hy) = shield_center(&rt, "under-home");

        rt.update(|s, _| s.open = true);
        for _ in 0..20 {
            rt.frame(1.0 / 60.0);
        }

        // Freeze animation springs (simulating a hidden/covered/minimized/frozen window where
        // presented opacity stays at 1.0 > 0.001) before dismissing the dialog.
        rt.update(|s, _| s.freeze_motion = true);
        rt.frame(1.0 / 60.0);
        click_point(&mut rt, hx, hy);
        assert!(!rt.state.open, "{host:?}: backdrop click dismisses dialog");

        // Past the initial 0.31 s check delay, opacity is still frozen at 1.0 so the shield is
        // still closing and waiting on a bounded retry wake.
        for _ in 0..22 {
            rt.frame(1.0 / 60.0);
        }
        assert!(
            has_closing_shield(&rt, host),
            "{host:?}: shield remains mounted while opacity is frozen before safety deadline"
        );
        assert!(
            rt.wake_deadline().is_some(),
            "{host:?}: shield schedules a retry wake before safety deadline"
        );

        // Once the 1.5 s safety deadline elapses, the shield disarms cleanly, unmounts from
        // elements(), stops scheduling wakes, and exposes underlying controls again.
        for _ in 0..85 {
            rt.frame(1.0 / 60.0);
        }
        assert!(
            !has_closing_shield(&rt, host),
            "{host:?}: frozen closing shield must disarm and unmount once safety deadline expires"
        );
        assert!(
            rt.wake_deadline().is_none(),
            "{host:?}: disarmed closing shield must not reschedule wake_after indefinitely"
        );
        click_point(&mut rt, hx, hy);
        assert_eq!(
            rt.state.underlying_presses, 1,
            "{host:?}: underlying button must respond once frozen shield disarms"
        );
    }
}

#[test]
fn standalone_shield_poll_ignores_other_state_types_on_same_thread() {
    struct OtherState;

    let mut primary = shield_runtime(true, false, ShieldMotion::Scale, ShieldHost::Standalone);
    primary.frame(0.0);
    let (hx, hy) = shield_center(&primary, "under-home");
    primary.update(|s, _| s.open = true);
    for _ in 0..20 {
        primary.frame(1.0 / 60.0);
    }
    click_point(&mut primary, hx, hy);
    primary.frame(0.02);
    assert!(
        has_closing_shield(&primary, ShieldHost::Standalone),
        "primary standalone shield is actively closing"
    );

    // A second runtime with a different state type polling standalone shields on the same thread
    // must neither inherit stray wakes nor disarm the first runtime's closing shield.
    let mut other = Runtime::new(
        OtherState,
        |_, _| rune_kit::root(col().w_full().h_full(), Vec::new()),
        (400.0, 300.0),
        Env::new(false, 1.0),
    );
    other.poll =
        Some(|_, clock, tx| super::poll_standalone_closing_shields::<OtherState>(clock, tx));
    other.frame(0.0);
    for _ in 0..35 {
        other.frame(1.0 / 60.0);
    }
    assert!(
        other.wake_deadline().is_none(),
        "unrelated state type must not receive stray closing-shield wakes"
    );

    // Primary runtime's shield must still be armed and swallowing clicks mid-close.
    click_point(&mut primary, hx, hy);
    assert_eq!(
        primary.state.underlying_presses, 0,
        "polling an unrelated state type must not disarm another runtime's closing shield"
    );

    // Advancing the primary runtime settles and unmounts its own shield cleanly.
    for _ in 0..30 {
        primary.frame(1.0 / 60.0);
    }
    assert!(
        !has_closing_shield(&primary, ShieldHost::Standalone),
        "primary runtime unmounts its own shield once settled"
    );
}

#[test]
fn entry_icon_renders_custom_color_folder_badge_emoji_and_catalog_icons_in_header() {
    use crate::contract::{EntryKind, OwnedGlyph};
    use crate::dialog::{EntryIcon, StrataDialog};
    use crate::thumbnails::GLYPH;
    use rune::Color;
    use strata_kit::icons;

    struct HeaderHost {
        look: Look,
        entry_icon: EntryIcon,
    }

    fn header_view(s: &HeaderHost, _cx: &mut Cx<HeaderHost>) -> El {
        let mut layer = Vec::new();
        StrataDialog::new("props", "Item", |_: &mut HeaderHost| {})
            .open(true)
            .reduced_motion(true)
            .close_label("Close")
            .entry_icon(s.entry_icon.clone())
            .build(&s.look, &mut layer);
        rune_kit::root(col().w_full().h_full(), layer)
    }

    let custom_red = Color {
        r: 0.86,
        g: 0.24,
        b: 0.24,
        a: 1.0,
    };
    let custom_blue = Color {
        r: 0.22,
        g: 0.50,
        b: 0.90,
        a: 1.0,
    };
    let mut look = Look::fallback(false);
    look.icons = icons::catppuccin::MOCHA;

    // 1. Folder with custom color only tints the folder icon in the header box.
    let mut rt = Runtime::new(
        HeaderHost {
            look: look.clone(),
            entry_icon: EntryIcon::new(EntryKind::Folder, "strata-folder").color(custom_red),
        },
        header_view,
        (600.0, 400.0),
        Env::new(false, 1.0),
    );
    rt.frame(0.0);
    let glyph = rt
        .elements()
        .into_iter()
        .find(|e| !e.exiting && e.key.as_deref() == Some(GLYPH))
        .expect("header glyph");
    assert_eq!(
        glyph.text_color,
        Some(custom_red),
        "folder header icon uses custom tint color"
    );

    // 2. Folder with custom bundled icon renders filled folder + badge mark.
    rt.update(|s, _| {
        s.entry_icon = EntryIcon::new(EntryKind::Folder, "strata-folder")
            .color(custom_blue)
            .glyph(OwnedGlyph::Icon("strata-star".into()));
    });
    rt.frame(1.0 / 60.0);
    let elements = rt.elements();
    let badge_root = elements
        .iter()
        .find(|e| !e.exiting && e.key.as_deref() == Some(GLYPH))
        .expect("folder badge root");
    let badge_prefix = format!("{}/", badge_root.path);
    let badge_parts: Vec<_> = elements
        .iter()
        .filter(|e| !e.exiting && e.path.starts_with(&badge_prefix))
        .collect();
    assert_eq!(
        badge_parts.len(),
        2,
        "folder header with custom icon renders filled folder + badge mark"
    );
    assert_eq!(
        badge_parts[0].text_color,
        Some(custom_blue),
        "folder header badge base uses custom color"
    );
    assert_eq!(
        badge_parts[1].text_color,
        Some(look.ink_on(custom_blue)),
        "folder header badge mark uses contrasting ink"
    );

    // 3. Folder with custom emoji renders qualified emoji text inside the folder badge.
    rt.update(|s, _| {
        s.entry_icon = EntryIcon::new(EntryKind::Folder, "strata-folder")
            .color(custom_red)
            .glyph(OwnedGlyph::Emoji("❤".into()));
    });
    rt.frame(1.0 / 60.0);
    assert!(
        rt.elements()
            .iter()
            .any(|e| !e.exiting && e.text.as_deref() == Some("❤\u{fe0f}")),
        "folder header with custom emoji renders qualified emoji text"
    );

    // 4. File with custom emoji renders emoji text cleanly inside the header icon box.
    rt.update(|s, _| {
        s.entry_icon = EntryIcon::new(EntryKind::File, "strata-file-text")
            .glyph(OwnedGlyph::Emoji("🚀".into()));
    });
    rt.frame(1.0 / 60.0);
    assert!(
        rt.elements()
            .iter()
            .any(|e| !e.exiting && e.text.as_deref() == Some("🚀")),
        "file header with custom emoji renders emoji text"
    );

    // 5. Uncustomized Catppuccin file icon resolves in both Brand palette and Theme colors.
    for icon_set in [icons::catppuccin::MOCHA, icons::lucide::SET] {
        rt.update(|s, _| {
            s.look.icons = icon_set;
            s.entry_icon = EntryIcon::new(EntryKind::File, "strata-ctp-rust");
        });
        rt.frame(1.0 / 60.0);
        assert!(
            rt.elements()
                .iter()
                .any(|e| !e.exiting && e.key.as_deref() == Some(GLYPH)),
            "Catppuccin file icon mounts header glyph under {}",
            icon_set.name
        );
    }
}

#[test]
fn long_title_clamps_to_two_lines_keeps_body_room_and_preserves_accessible_name() {
    struct TitleCase {
        title: String,
        elide_middle: bool,
    }

    let view = |s: &TitleCase, _cx: &mut Cx<TitleCase>| {
        let look = Look::fallback(false).with_params(&LookParams {
            animations: false,
            ..LookParams::default()
        });
        let mut layer = Vec::new();
        super::StrataDialog::new("d", s.title.clone(), |_: &mut TitleCase| {})
            .open(true)
            .title_elide_middle(s.elide_middle)
            .subtitle("Plain text document")
            .icon(IconName::Info)
            .close_label("Close")
            .message("Row 1\nRow 2\nRow 3\nRow 4\nRow 5\nRow 6\nRow 7\nRow 8")
            .action("open", "Open", |_: &mut TitleCase| {})
            .action("rename", "Rename", |_: &mut TitleCase| {})
            .action("copy", "Copy path", |_: &mut TitleCase| {})
            .build(&look, &mut layer);
        rune_kit::root(col().w_full().h_full(), layer)
    };

    let look = Look::fallback(false);
    let max_title_h = 2.0 * typography::line_of(look.ty.title) + 1.0;
    let long_hyphenated = "super-long-filename-that-should-wrap-or-truncate-cleanly-across-columns-list-icons-and-properties-dialog-0123456789-abcdefghijklmnopqrstuvwxyz-end.txt";
    let long_unbroken = format!("{}.txt", "a".repeat(120));

    for (title, elide_middle, expect_cut) in [
        (long_hyphenated.to_owned(), true, true),
        (long_unbroken, true, true),
        (long_hyphenated.to_owned(), false, true),
        ("Permanently delete 1 item?".to_owned(), false, false),
    ] {
        let mut rt = Runtime::new(
            TitleCase {
                title: title.clone(),
                elide_middle,
            },
            view,
            (360.0, 320.0),
            Env::new(false, 1.0),
        );
        rt.frame(0.0);
        rt.frame(1.0 / 60.0);

        let elements = rt.elements();
        let find = |k: &str| {
            elements
                .iter()
                .find(|e| !e.exiting && e.key.as_deref() == Some(k))
                .unwrap_or_else(|| panic!("missing {k}"))
        };
        let dialog = find("d-dialog");
        let title_el = find("d-title");
        let body = find("d-body");
        let header_h = body.rect[1] - dialog.rect[1];

        assert!(
            title_el.rect[3] <= max_title_h,
            "title height {:.1} exceeded two-line cap {max_title_h:.1} for {title:?}",
            title_el.rect[3]
        );
        assert!(
            title_el.rect[0] + title_el.rect[2] <= dialog.rect[0] + dialog.rect[2] + 0.5,
            "title {:?} overflowed dialog {:?}",
            title_el.rect,
            dialog.rect
        );
        assert_eq!(
            title_el.text_cut, expect_cut,
            "unexpected text_cut for {title:?} (elide_middle={elide_middle})"
        );
        assert!(
            body.rect[3] >= 120.0 && body.rect[3] > header_h,
            "body height {:.1} was crushed by header height {:.1} for {title:?}",
            body.rect[3],
            header_h
        );
        assert_eq!(
            dialog.label.as_deref(),
            Some(title.as_str()),
            "dialog accessible name must preserve full title {title:?}"
        );
        assert!(
            rt.accessibility_tree()
                .nodes
                .iter()
                .any(|(_, node)| node.label() == Some(title.as_str())),
            "accessibility tree must expose full unclipped title {title:?}"
        );
    }
}

struct SecondaryCase {
    secondary_enabled: bool,
    with_extra: bool,
    initial: super::Focus,
    pressed: Vec<&'static str>,
}

fn secondary_case_view(s: &SecondaryCase, _cx: &mut Cx<SecondaryCase>) -> El {
    let look = Look::fallback(false);
    let mut layer = Vec::new();
    let mut dialog = super::StrataDialog::new("d", "Customize", |_: &mut SecondaryCase| {})
        .open(true)
        .reduced_motion(true)
        .secondary("Clear", |s: &mut SecondaryCase| {
            s.pressed.push("secondary");
            s.secondary_enabled = false;
        })
        .secondary_enabled(s.secondary_enabled)
        .primary("Done", |s: &mut SecondaryCase| s.pressed.push("primary"))
        .initial_focus(s.initial.clone());
    if s.with_extra {
        dialog = dialog.action("extra", "Reset", |s: &mut SecondaryCase| {
            s.pressed.push("extra");
        });
    }
    dialog.build(&look, &mut layer);
    rune_kit::root(col(), layer)
}

fn a11y_disabled<S: 'static>(rt: &Runtime<S>, key: &str) -> bool {
    rt.accessibility_tree()
        .nodes
        .iter()
        .find(|(_, node)| node.author_id() == Some(key))
        .unwrap_or_else(|| panic!("missing a11y node for {key}"))
        .1
        .is_disabled()
}

fn focused_dialog_key<S: 'static>(rt: &Runtime<S>) -> Option<String> {
    rt.elements()
        .into_iter()
        .find(|el| !el.exiting && el.focused)
        .and_then(|el| el.key)
}

#[test]
fn secondary_enabled_gates_disabled_state_footer_arrows_and_focus_rescue() {
    let mut rt = Runtime::new(
        SecondaryCase {
            secondary_enabled: false,
            with_extra: true,
            initial: super::Focus::Primary,
            pressed: Vec::new(),
        },
        secondary_case_view,
        (600.0, 400.0),
        Env::new(false, 1.0),
    );
    rt.frame(0.0);
    rt.frame(1.0 / 60.0);

    let secondary = rt
        .elements()
        .into_iter()
        .find(|el| !el.exiting && el.key.as_deref() == Some("d-secondary"))
        .expect("secondary button mounted");
    assert!(!secondary.focusable, "disabled secondary is not focusable");
    assert!(a11y_disabled(&rt, "d-secondary"));
    assert_eq!(focused_dialog_key(&rt).as_deref(), Some("d-primary"));

    // Clicking disabled secondary does not invoke its handler.
    let [x, y, w, h] = secondary.visible;
    rt.pointer_move(x + w / 2.0, y + h / 2.0);
    rt.pointer_down(x + w / 2.0, y + h / 2.0);
    rt.pointer_up(x + w / 2.0, y + h / 2.0);
    rt.frame(1.0 / 60.0);
    assert!(rt.state.pressed.is_empty());

    // Footer Left/Right arrows skip disabled secondary between extra action and primary.
    rt.update(|_, tx| tx.focus("d-primary", true));
    rt.frame(1.0 / 60.0);
    rt.key(key(Key::Left));
    rt.frame(1.0 / 60.0);
    assert_eq!(focused_dialog_key(&rt).as_deref(), Some("d-extra"));
    rt.key(key(Key::Right));
    rt.frame(1.0 / 60.0);
    assert_eq!(focused_dialog_key(&rt).as_deref(), Some("d-primary"));

    // Enabling secondary lets Left focus it; pressing it disables it and rescues focus to primary.
    rt.update(|s, _| {
        s.with_extra = false;
        s.secondary_enabled = true;
    });
    rt.frame(1.0 / 60.0);
    assert!(!a11y_disabled(&rt, "d-secondary"));

    rt.key(key(Key::Left));
    rt.frame(1.0 / 60.0);
    assert_eq!(focused_dialog_key(&rt).as_deref(), Some("d-secondary"));
    rt.key(key(Key::Enter));
    rt.frame(1.0 / 60.0);
    rt.frame(1.0 / 60.0);
    assert_eq!(rt.state.pressed, ["secondary"]);
    assert!(a11y_disabled(&rt, "d-secondary"));
    assert_eq!(
        focused_dialog_key(&rt).as_deref(),
        Some("d-primary"),
        "disabling the focused secondary button rescues focus to primary"
    );

    // Left from primary with disabled secondary as the only sibling stays on primary.
    rt.key(key(Key::Left));
    rt.frame(1.0 / 60.0);
    assert_eq!(focused_dialog_key(&rt).as_deref(), Some("d-primary"));
}

#[test]
fn initial_focus_secondary_skips_disabled_secondary_button() {
    let mut rt = Runtime::new(
        SecondaryCase {
            secondary_enabled: false,
            with_extra: false,
            initial: super::Focus::Secondary,
            pressed: Vec::new(),
        },
        secondary_case_view,
        (600.0, 400.0),
        Env::new(false, 1.0),
    );
    rt.frame(0.0);
    rt.frame(1.0 / 60.0);
    assert_ne!(
        focused_dialog_key(&rt).as_deref(),
        Some("d-secondary"),
        "disabled secondary must not take initial focus"
    );
    assert!(a11y_disabled(&rt, "d-secondary"));
}

#[test]
fn directional_focus_moves_vertically_and_horizontally_while_keeping_tab_and_text_arrows() {
    struct DirCase {
        name: rune::TextEdit,
    }
    fn view(s: &DirCase, _cx: &mut Cx<DirCase>) -> El {
        let look = Look::fallback(false);
        let mut layer = Vec::new();
        let body = col()
            .w_full()
            .gap(12.0)
            .child(
                rune_kit::TextInput::new(&s.name)
                    .label("Name")
                    .on_edit(|s: &mut DirCase| &mut s.name)
                    .build(&look.kit)
                    .key("d-name")
                    .w_full(),
            )
            .child(
                rune::row()
                    .w_full()
                    .justify_end()
                    .gap(12.0)
                    .child(
                        rune_kit::Button::new("Left")
                            .on_press(|_: &mut DirCase| {})
                            .build(&look.kit)
                            .key("body-left"),
                    )
                    .child(
                        rune_kit::Button::new("Right")
                            .on_press(|_: &mut DirCase| {})
                            .build(&look.kit)
                            .key("body-right"),
                    ),
            );
        super::StrataDialog::new("d", "Options", |_: &mut DirCase| {})
            .open(true)
            .reduced_motion(true)
            .close_label("Close")
            .child(body)
            .secondary("Cancel", |_: &mut DirCase| {})
            .primary("Apply", |_: &mut DirCase| {})
            .initial_focus(super::Focus::Primary)
            .build(&look, &mut layer);
        rune_kit::root(col(), layer)
    }

    let mut name = rune::TextEdit::new("hello");
    name.set_caret(5);
    let mut rt = Runtime::new(DirCase { name }, view, (600.0, 420.0), Env::new(false, 1.0));
    rt.frame(0.0);
    rt.frame(1.0 / 60.0);
    assert_eq!(focused_dialog_key(&rt).as_deref(), Some("d-primary"));

    // Up from footer primary moves geometrically into the body row.
    rt.key(key(Key::Up));
    rt.frame(1.0 / 60.0);
    let above_primary = focused_dialog_key(&rt);
    assert!(
        matches!(above_primary.as_deref(), Some("body-left" | "body-right")),
        "Up from footer should reach body row, got {above_primary:?}"
    );

    // Horizontal arrows move across body buttons.
    rt.update(|_, tx| tx.focus("body-right", true));
    rt.frame(1.0 / 60.0);
    rt.key(key(Key::Left));
    rt.frame(1.0 / 60.0);
    assert_eq!(focused_dialog_key(&rt).as_deref(), Some("body-left"));
    rt.key(key(Key::Right));
    rt.frame(1.0 / 60.0);
    assert_eq!(focused_dialog_key(&rt).as_deref(), Some("body-right"));

    // Up from body row moves to the text input, where arrows stay inside the text field.
    rt.key(key(Key::Up));
    rt.frame(1.0 / 60.0);
    assert!(
        rt.state.name.focused,
        "Up from body row should focus text input; focused={:?}",
        focused_dialog_key(&rt)
    );
    let caret_before = rt.state.name.focus;
    rt.key(key(Key::Left));
    rt.frame(1.0 / 60.0);
    assert!(rt.state.name.focused);
    assert!(rt.state.name.focus < caret_before);
    rt.key(key(Key::Down));
    rt.frame(1.0 / 60.0);
    assert!(
        rt.state.name.focused,
        "text input must keep Down arrow instead of jumping focus out"
    );

    // Tab leaves the text input to the body row, Down returns to the footer, and Tab visits all.
    rt.key(key(Key::Tab));
    rt.frame(1.0 / 60.0);
    assert_eq!(focused_dialog_key(&rt).as_deref(), Some("body-left"));
    rt.key(key(Key::Down));
    rt.frame(1.0 / 60.0);
    assert!(
        matches!(
            focused_dialog_key(&rt).as_deref(),
            Some("d-secondary" | "d-primary")
        ),
        "Down from body row should reach footer, got {:?}",
        focused_dialog_key(&rt)
    );
    let mut visited = Vec::new();
    let mut visited_name = false;
    for _ in 0..10 {
        if rt.state.name.focused {
            visited_name = true;
        }
        if let Some(k) = focused_dialog_key(&rt) {
            visited.push(k);
        }
        rt.key(key(Key::Tab));
        rt.frame(1.0 / 60.0);
    }
    assert!(visited_name, "Tab must still reach the text input");
    for expected in ["body-left", "body-right", "d-secondary", "d-primary"] {
        assert!(
            visited.iter().any(|k| k == expected),
            "Tab must still reach {expected}; visited={visited:?}"
        );
    }
}
