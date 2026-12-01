// SPDX-License-Identifier: MIT

use std::{cell::Cell, rc::Rc};

use rune::clipboard::MemoryClipboard;
use rune::runtime::ElementInfo;
use rune::{
    Cx, El, Env, GesturePhase, Key, KeyEvent, Mods, Runtime, ScrollSpec, TextEdit, WheelEvent, col,
    el, row, text_input,
};
use strata_kit::icons::IconName;
use strata_kit::look::Look;

use super::*;
use crate::collection::element::{Ctx, Effect, Flow, KeyController, KeyInput};
use crate::collection::selection::{AnchorRule, Selection};
use crate::contract::{EntryId, EntryKind, ListEntry, ListSource, Point, Rect, UniformRows};
use crate::scroll::WheelHandoff;

const W: f32 = 600.0;
const H: f32 = 400.0;
const MARGIN: f32 = 8.0;

struct Host {
    look: Look,
    menu: ContextMenuState,
    fields: FieldMenuState<u8>,
    edit: TextEdit,
    secret: TextEdit,
    heard: Vec<String>,
    dismissed: u32,
    changed: u32,
    closed: u32,
    undo: bool,
    gone: bool,
    selected_all: bool,
    read_only: bool,
    own_paste: Option<Vec<String>>,
    menu_name: Option<&'static str>,
    menu_min_width: Option<f32>,
    menu_max_height: Option<f32>,
    custom_keys: bool,
    keeps_sel: bool,
    handoff: bool,
    scroll_scene: bool,
    side_y: Rc<Cell<f32>>,
    list_y: Rc<Cell<f32>>,
    repost_hits: Vec<u64>,
}

impl Host {
    fn new() -> Self {
        Self {
            look: Look::fallback(false),
            menu: ContextMenuState::new(),
            fields: FieldMenuState::new(),
            edit: TextEdit::new("hello world"),
            secret: TextEdit::new("hunter2").secure(),
            heard: Vec::new(),
            dismissed: 0,
            changed: 0,
            closed: 0,
            undo: false,
            gone: false,
            selected_all: false,
            read_only: false,
            own_paste: None,
            menu_name: Some("Notes.md"),
            menu_min_width: None,
            menu_max_height: None,
            custom_keys: false,
            keeps_sel: false,
            handoff: false,
            scroll_scene: false,
            side_y: Rc::default(),
            list_y: Rc::default(),
            repost_hits: Vec::new(),
        }
    }
}

fn menu(s: &Host, cx: &mut Cx<Host>) -> ContextMenu<Host> {
    let mut m = ContextMenu::new("m", |s: &Host| &s.menu, |s: &mut Host| &mut s.menu)
        .keeps_text_selection(s.keeps_sel)
        .on_intent(|s: &mut Host, intent, _| match intent {
            MenuIntent::Activate { target, action } => {
                s.heard
                    .push(format!("{action} {:?}", target.entry().map(EntryId::get)));
            }
        })
        .on_dismiss(|s: &mut Host, _| s.dismissed += 1);
    if let Some(n) = s.menu_name {
        m = m.name(n);
    }
    if let Some(w) = s.menu_min_width {
        m = m.min_width(w);
    }
    if let Some(h) = s.menu_max_height {
        m = m.max_height(h);
    }
    if s.handoff {
        let lr = cx.window_layout("list");
        m = m.wheel_handoff(WheelHandoff::new(
            lr,
            lr.map(|r| vec![("list".into(), r)]).unwrap_or_default(),
        ));
    }
    if s.custom_keys {
        m = m.before_keys(
            |s: &mut Host, ev: &KeyEvent, tx: &mut rune::Tx| match &ev.key {
                Key::Backspace => {
                    if s.menu.close().is_some() {
                        s.dismissed += 1;
                    }
                    true
                }
                Key::Text(t) if t == "j" => {
                    tx.send_key(KeyEvent {
                        key: Key::Down,
                        mods: Mods::default(),
                    });
                    true
                }
                Key::Text(t) if t == "k" => {
                    tx.send_key(KeyEvent {
                        key: Key::Up,
                        mods: Mods::default(),
                    });
                    true
                }
                _ => false,
            },
        );
    }
    m
}

fn edit_mut(s: &mut Host, f: u8) -> Option<&mut TextEdit> {
    match f {
        0 if !s.gone => Some(&mut s.edit),
        1 => Some(&mut s.secret),
        _ => None,
    }
}
fn edit(s: &Host, f: u8) -> Option<&TextEdit> {
    match f {
        0 if !s.gone => Some(&s.edit),
        1 => Some(&s.secret),
        _ => None,
    }
}

fn fields(s: &Host) -> FieldMenu<Host, u8> {
    let mut m = FieldMenu::new(
        "f",
        |s: &Host| &s.fields,
        |s: &mut Host| &mut s.fields,
        edit_mut,
        edit,
    )
    .undo(s.undo)
    .on_change(|s: &mut Host, _, _| s.changed += 1)
    .on_close(|s: &mut Host, _| s.closed += 1);
    if s.read_only {
        m = m.read_only();
    }
    if s.own_paste.is_some() {
        m = m.on_paste(|s: &mut Host, _, t: &str, _| {
            s.own_paste.get_or_insert_default().push(t.into())
        });
    }
    m
}

fn view(s: &Host, cx: &mut Cx<Host>) -> El {
    let ty = s.look.kit.ty.ui_compact;
    let mut layer = Vec::new();
    let a = menu(s, cx).build(s, &s.look, &mut layer);
    let b = fields(s).build(s, &s.look, &mut layer);
    if s.scroll_scene {
        let (sy, ly) = (s.side_y.clone(), s.list_y.clone());
        let side = col()
            .key("side")
            .size(180.0, H)
            .scroll(ScrollSpec {
                stick_bottom: false,
            })
            .on_scroll_offset(move |p| sy.set(p.offset[1]))
            .child(
                col().w_full().h(H * 4.0).child(
                    rune::text("selectable preview")
                        .key("prose")
                        .font(s.look.kit.ty.body)
                        .selectable(true),
                ),
            )
            .on_secondary_press(|s: &mut Host, p, _| {
                s.repost_hits.push(1);
                s.menu.open(
                    MenuTarget::Entry(EntryId::new(1)),
                    Point::new(p.x, p.y),
                    MenuModel::new().section(Section::new([Item::new("a", "A")])),
                );
            });
        let list = col()
            .key("list")
            .size(W - 180.0, H)
            .scroll(ScrollSpec {
                stick_bottom: false,
            })
            .on_scroll_offset(move |p| ly.set(p.offset[1]))
            .child(el().w_full().h(H * 4.0))
            .on_secondary_press(|s: &mut Host, p, _| {
                s.repost_hits.push(2);
                s.menu.open(
                    MenuTarget::Entry(EntryId::new(2)),
                    Point::new(p.x, p.y),
                    MenuModel::new().section(Section::new([Item::new("b", "B")])),
                );
            });
        return rune_kit::root(row().size(W, H).child(side).child(list).child(a), layer);
    }
    let opener = row()
        .key("opener")
        .role("button")
        .label("Opener")
        .size(80.0, 30.0)
        .focusable(true)
        .on_press(|_: &mut Host| {});
    let field = text_input(&s.edit, ty)
        .key("field")
        .label("Field")
        .single_line()
        .size(200.0, 24.0)
        .on_edit(|s: &mut Host| &mut s.edit)
        .on_secondary_press(fields(s).hook(0));
    let secret = text_input(&s.secret, ty)
        .key("secret")
        .label("Secret")
        .single_line()
        .size(200.0, 24.0)
        .on_edit(|s: &mut Host| &mut s.secret)
        .on_secondary_press(fields(s).hook(1));
    rune_kit::root(
        col()
            .gap(8.0)
            .child(opener)
            .child(field)
            .child(secret)
            .child(a)
            .child(b),
        layer,
    )
}

fn rt_scaled(w: f32, h: f32, scale: f32) -> Runtime<Host> {
    let mut rt = Runtime::new(Host::new(), view, (w, h), Env::new(false, scale));
    rt.poll = Some(|s, _, _| fields(s).check(s));
    rt.on_key = Some(|s, ev, _| {
        if ev.is_command('a') {
            s.selected_all = true;
            true
        } else {
            false
        }
    });
    rt.frame(0.0);
    rt.frame(1.0 / 60.0);
    rt
}
fn rt_sized(w: f32, h: f32) -> Runtime<Host> {
    rt_scaled(w, h, 1.0)
}
fn rt_default() -> Runtime<Host> {
    rt_sized(W, H)
}

fn step<S>(rt: &mut Runtime<S>) {
    for _ in 0..4 {
        rt.frame(1.0 / 60.0);
    }
}
fn press<S>(rt: &mut Runtime<S>, key: Key, mods: Mods) {
    rt.key(KeyEvent { key, mods });
    step(rt);
}
fn key<S>(rt: &mut Runtime<S>, k: Key) {
    press(rt, k, Mods::default());
}
fn live<S>(rt: &Runtime<S>, k: &str) -> Option<ElementInfo> {
    rt.elements()
        .into_iter()
        .find(|e| !e.exiting && e.key.as_deref() == Some(k))
}
fn focused<S>(rt: &Runtime<S>) -> Option<String> {
    rt.elements()
        .into_iter()
        .find(|e| e.focused && !e.exiting)
        .and_then(|e| e.key)
}
fn center<S>(rt: &Runtime<S>, k: &str) -> (f32, f32) {
    let [x, y, w, h] = live(rt, k).expect(k).rect;
    (x + w * 0.5, y + h * 0.5)
}
fn click_xy<S>(rt: &mut Runtime<S>, x: f32, y: f32) {
    rt.pointer_down(x, y);
    step(rt);
    rt.pointer_up(x, y);
    step(rt);
}
fn secondary_xy<S>(rt: &mut Runtime<S>, x: f32, y: f32) {
    rt.secondary_down(x, y);
    step(rt);
    rt.secondary_up(x, y);
    step(rt);
}
fn tap<S>(rt: &mut Runtime<S>, k: &str) {
    let (x, y) = center(rt, k);
    click_xy(rt, x, y);
}
fn secondary<S>(rt: &mut Runtime<S>, k: &str) {
    let (x, y) = center(rt, k);
    secondary_xy(rt, x, y);
}
fn move_to(rt: &mut Runtime<Host>, k: &str) {
    let (x, y) = center(rt, k);
    rt.pointer_move(x, y);
}
fn wheel_at<S>(rt: &mut Runtime<S>, x: f32, y: f32, dy: f32) {
    rt.wheel_event(WheelEvent::new(0.0, dy).at(x, y).phase(GesturePhase::Began));
    rt.wheel_event(
        WheelEvent::new(0.0, 0.0)
            .at(x, y)
            .phase(GesturePhase::Ended),
    );
    step(rt);
}

fn a11y_str<S>(rt: &Runtime<S>, key: &str, field: &str) -> Option<String> {
    let mut stack = vec![rt.accessibility_json()];
    while let Some(n) = stack.pop() {
        if n["key"] == key {
            return n[field].as_str().map(str::to_owned);
        }
        stack.extend(n["children"].as_array().into_iter().flatten().cloned());
    }
    None
}

fn scroll_y(rt: &Runtime<Host>, key: &str) -> f64 {
    let mut stack = vec![rt.accessibility_json()];
    while let Some(n) = stack.pop() {
        if n["key"] == key {
            return n["scroll"]
                .as_array()
                .and_then(|a| a.get(1)?.as_f64())
                .unwrap_or(0.0);
        }
        stack.extend(n["children"].as_array().into_iter().flatten().cloned());
    }
    0.0
}

fn assert_no_a11y_keys<S>(rt: &Runtime<S>, bad: &[&str]) {
    let mut stack = vec![rt.accessibility_json()];
    while let Some(n) = stack.pop() {
        if let Some(k) = n["key"].as_str() {
            assert!(!bad.contains(&k), "{k} leaked");
        }
        stack.extend(n["children"].as_array().into_iter().flatten().cloned());
    }
}

fn in_margins(r: [f32; 4], w: f32, h: f32) -> bool {
    r[0] >= MARGIN
        && r[0] + r[2] <= w - MARGIN + 0.5
        && r[1] >= MARGIN
        && r[1] + r[3] <= h - MARGIN + 0.5
}

fn model() -> MenuModel {
    MenuModel::new()
        .header_line("Notes.md")
        .header_line("~/Documents")
        .section(Section::new([
            Item::new("open", "Open").shortcut("Enter"),
            Item::new("with", "Open With…")
                .enabled(false)
                .description("Looking for apps…"),
        ]))
        .section(Section::new([]))
        .section(Section::new([
            Item::submenu(
                "send",
                "Send to",
                [Section::new([
                    Item::new("desktop", "Desktop"),
                    Item::new("mail", "Mail"),
                ])],
            ),
            Item::new("copy", "Copy").shortcut("Ctrl+C"),
        ]))
        .section(
            Section::new([
                Item::new("trash", "Move to Trash"),
                Item::new("delete", "Permanently delete").danger(true),
            ])
            .labelled("Remove"),
        )
}

fn nested(enabled: bool) -> MenuModel {
    MenuModel::new().section(Section::new([
        Item::new("open", "Open"),
        Item::submenu(
            "send",
            "Send to",
            [Section::new([
                Item::new("desktop", "Desktop"),
                Item::submenu(
                    "more",
                    "More",
                    [Section::new([
                        Item::new("x", "X").enabled(enabled),
                        Item::new("y", "Y").enabled(enabled),
                    ])],
                ),
                Item::new("mail", "Mail"),
            ])],
        ),
        Item::new("copy", "Copy"),
    ]))
}

fn open_at(rt: &mut Runtime<Host>, at: Point, m: MenuModel) {
    rt.update(|s, _| {
        s.heard.clear();
        s.menu.open(MenuTarget::Entry(EntryId::new(4)), at, m);
    });
    step(rt);
}

fn opened_with(m: MenuModel) -> Runtime<Host> {
    let mut rt = rt_default();
    key(&mut rt, Key::Tab);
    assert_eq!(focused(&rt).as_deref(), Some("opener"));
    open_at(&mut rt, Point::new(120.0, 60.0), m);
    rt
}

fn with_clip(text: Option<&str>) -> (Runtime<Host>, MemoryClipboard) {
    let mut rt = rt_default();
    let m = rune::clipboard::memory();
    if let Some(t) = text {
        m.set_text(t);
    }
    rt.use_clipboard(&m);
    (rt, m)
}

fn field_enabled(rt: &Runtime<Host>) -> Vec<(String, bool)> {
    let mut rows: Vec<_> = rt
        .elements()
        .into_iter()
        .filter(|e| !e.exiting && e.role == "menuitem" && e.path.contains("f-menu"))
        .collect();
    rows.sort_by(|a, b| a.rect[1].total_cmp(&b.rect[1]));
    rows.into_iter()
        .map(|e| (e.label.unwrap_or_default(), e.focusable))
        .collect()
}

fn flags(v: &[(&str, bool)]) -> Vec<(String, bool)> {
    v.iter().map(|(n, b)| (n.to_string(), *b)).collect()
}

#[test]
fn model_state_header_elision_and_icons_a11y() {
    let m = model();
    for (p, w) in [
        (&[0][..], Some("Open")),
        (&[2, 1], Some("Mail")),
        (&[5], Some("Permanently delete")),
        (&[6], None),
    ] {
        assert_eq!(m.item_at(p).map(|i| i.label.as_str()), w);
    }

    let rt = opened_with(model());
    let seps: Vec<_> = rt
        .elements()
        .into_iter()
        .filter(|e| !e.exiting && e.path.contains("m-menu"))
        .filter_map(|e| e.key.filter(|k| k.starts_with("m-sep-")))
        .collect();
    assert_eq!(
        seps,
        ["m-sep-header", "m-sep-section-send", "m-sep-section-Remove"]
    );
    assert_eq!(a11y_str(&rt, "m-menu", "description"), None);

    let checked = MenuModel::new().section(Section::new([
        Item::new("a", "Name").checked(false),
        Item::new("b", "Size").checked(true),
    ]));
    assert_eq!(focused(&opened_with(checked)).as_deref(), Some("m-item-b"));

    let long_name = format!("{}.md", "Quarterly report ".repeat(7));
    let mut lm = model();
    lm.header[0] = long_name.clone();
    let rt = opened_with(lm);
    let shown: Vec<_> = rt
        .elements()
        .into_iter()
        .filter(|e| !e.exiting && e.path.contains("m-menu"))
        .filter_map(|e| e.text)
        .collect();
    let cut = shown.iter().find(|t| t.contains('…')).unwrap();
    let (h, t) = cut.split_once('…').unwrap();
    assert!(cut.chars().count() == 30 && long_name.starts_with(h) && long_name.ends_with(t));
    assert_eq!(
        a11y_str(&rt, "m-menu", "description"),
        Some(format!("{long_name}\n~/Documents"))
    );

    // State scroll bar draining and anonymous submenu remapping.
    let mut st = ContextMenuState::new();
    st.open(
        MenuTarget::Background,
        Point::default(),
        MenuModel::new().section(Section::new([
            Item::submenu("", "First", [Section::new([Item::new("a", "A")])]),
            Item::submenu("", "Second", [Section::new([Item::new("b", "B")])]),
        ])),
    );
    assert!(st.open_submenu(&[1]));
    let (top_bar, sub_bar) = (st.scroll_bar(0), st.scroll_bar(1));
    st.update_model(MenuModel::new().section(Section::new([Item::submenu(
        "",
        "Second",
        [Section::new([Item::new("b", "B")])],
    )])));
    assert!(st.submenu() == [0] && sub_bar.same_handle(&st.scroll_bar(1)));
    st.update_model(MenuModel::new().section(Section::new([Item::new("plain", "Plain")])));
    assert!(
        st.submenu().is_empty()
            && st.scroll_bar_count() == 1
            && st.scroll_bar(0).same_handle(&top_bar)
    );
    assert!(st.close() == Some(MenuTarget::Background) && !st.is_open());

    let px = rune::Pixels::new();
    px.set(2, 2, [0x22, 0x88, 0xff, 0xff].repeat(4));
    let mut rt = opened_with(
        MenuModel::new().section(
            Section::new([
                Item::new("sync", "Sync Now")
                    .icon(px.clone())
                    .shortcut("Enter"),
                Item::new("with", "Open With…")
                    .icon(IconName::AppWindow)
                    .description("Looking…")
                    .enabled(false),
            ])
            .labelled("Cloud")
            .icon(px),
        ),
    );
    assert_no_a11y_keys(&rt, &["m-scrim", "heading-icon", "icon", "icon-spacer"]);
    assert_eq!(
        a11y_str(&rt, "m-item-sync", "name").as_deref(),
        Some("Sync Now")
    );
    assert_eq!(
        a11y_str(&rt, "m-item-sync", "shortcut").as_deref(),
        Some("Enter")
    );
    assert_eq!(
        a11y_str(&rt, "m-item-with", "description").as_deref(),
        Some("Looking…")
    );
    rt.update(|s, _| s.menu_name = None);
    step(&mut rt);
    open_at(
        &mut rt,
        Point::new(40.0, 40.0),
        MenuModel::new().section(Section::new([Item::new("open", "Open")])),
    );
    assert_eq!(live(&rt, "m-menu").unwrap().label.as_deref(), Some(""));
}

#[test]
fn keyboard_pointer_before_keys_and_outside_dismissal() {
    let mut rt = opened_with(model());
    assert!(
        focused(&rt).as_deref() == Some("m-item-open")
            && !live(&rt, "m-item-with").unwrap().focusable
    );
    for (k, want) in [
        (Key::Down, "m-item-send"),
        (Key::End, "m-item-delete"),
        (Key::Down, "m-item-open"),
        (Key::Up, "m-item-delete"),
        (Key::Home, "m-item-open"),
    ] {
        key(&mut rt, k);
        assert_eq!(focused(&rt).as_deref(), Some(want));
    }

    let ctrl = Mods {
        ctrl: true,
        cmd: true,
        ..Mods::default()
    };
    let shift = Mods {
        shift: true,
        ..Mods::default()
    };
    press(&mut rt, Key::Command('a'), ctrl);
    press(&mut rt, Key::Tab, ctrl);
    assert!(rt.state.menu.is_open() && !rt.state.selected_all);
    key(&mut rt, Key::Down);
    press(&mut rt, Key::Right, shift);
    press(&mut rt, Key::Enter, ctrl);
    assert!(rt.state.menu.submenu().is_empty());

    key(&mut rt, Key::Escape);
    assert!(
        !rt.state.menu.is_open()
            && rt.state.dismissed == 1
            && focused(&rt).as_deref() == Some("opener")
    );
    for act in [Key::Enter, Key::Text(" ".into())] {
        let mut rt = opened_with(model());
        key(&mut rt, Key::End);
        key(&mut rt, act);
        assert_eq!(rt.state.heard, ["delete Some(4)"]);
        assert!(
            !rt.state.menu.is_open()
                && rt.state.dismissed == 0
                && focused(&rt).as_deref() == Some("opener")
        );
    }

    let mut rt = opened_with(model());
    let (cx, cy) = center(&rt, "m-item-copy");
    rt.pointer_up(cx, cy);
    step(&mut rt);
    let (sx, sy) = center(&rt, "m-item-send");
    rt.secondary_down(sx, sy);
    rt.pointer_move(cx, cy);
    rt.secondary_up(cx, cy);
    step(&mut rt);
    assert!(rt.state.heard.is_empty() && rt.state.menu.is_open());
    tap(&mut rt, "m-item-copy");
    assert_eq!(rt.state.heard, ["copy Some(4)"]);

    for right in [false, true] {
        let mut rt = opened_with(model());
        if right {
            secondary_xy(&mut rt, W - 10.0, H - 10.0);
        } else {
            click_xy(&mut rt, W - 10.0, H - 10.0);
        }
        assert!(!rt.state.menu.is_open() && rt.state.dismissed == 1);
    }

    let mut rt = rt_default();
    rt.update(|s, _| s.custom_keys = true);
    step(&mut rt);
    key(&mut rt, Key::Tab);
    let items = || {
        MenuModel::new().section(Section::new([
            Item::new("a", "A"),
            Item::new("b", "B"),
            Item::new("c", "C"),
        ]))
    };
    open_at(&mut rt, Point::new(100.0, 60.0), items());
    for k in ["j", "j", "k"] {
        key(&mut rt, Key::Text(k.into()));
    }
    key(&mut rt, Key::Enter);
    assert!(rt.state.heard == ["b Some(4)"] && focused(&rt).as_deref() == Some("opener"));
    open_at(&mut rt, Point::new(100.0, 60.0), items());
    key(&mut rt, Key::Backspace);
    assert!(!rt.state.menu.is_open() && rt.state.dismissed == 1);
}

#[test]
fn submenu_keyboard_pointer_nested_and_live_updates() {
    for open_k in [Key::Right, Key::Enter, Key::Text(" ".into())] {
        let mut rt = opened_with(model());
        key(&mut rt, Key::Down);
        assert_eq!(live(&rt, "m-item-send").unwrap().expanded, Some(false));
        key(&mut rt, open_k);
        assert_eq!(rt.state.menu.submenu(), [2]);
        assert_eq!(live(&rt, "m-item-send").unwrap().expanded, Some(true));
        assert_eq!(
            focused(&rt).as_deref(),
            Some("m-item-send-sub-item-desktop")
        );
        key(&mut rt, Key::Left);
        assert!(
            rt.state.menu.submenu().is_empty() && focused(&rt).as_deref() == Some("m-item-send")
        );
    }

    let mut rt = opened_with(model());
    for k in [Key::Down, Key::Right, Key::Down, Key::Enter] {
        key(&mut rt, k);
    }
    assert!(rt.state.heard == ["mail Some(4)"] && focused(&rt).as_deref() == Some("opener"));

    let mut rt = opened_with(model());
    tap(&mut rt, "m-item-send");
    tap(&mut rt, "m-item-copy");
    assert_eq!(rt.state.heard, ["copy Some(4)"]);

    let mut rt = opened_with(nested(false));
    for k in [Key::Down, Key::Right, Key::Down, Key::Right] {
        key(&mut rt, k);
    }
    assert!(
        rt.state.menu.submenu() == [1, 1]
            && focused(&rt).as_deref() == Some("m-item-send-sub-item-more")
    );
    key(&mut rt, Key::Down);
    assert_eq!(focused(&rt).as_deref(), Some("m-item-send-sub-item-mail"));

    let mut rt = opened_with(nested(true));
    for k in [Key::Down, Key::Right, Key::Tab, Key::Right] {
        key(&mut rt, k);
    }
    assert_eq!(
        focused(&rt).as_deref(),
        Some("m-item-send-sub-item-more-sub-item-x")
    );
    key(&mut rt, Key::Left);
    assert_eq!(rt.state.menu.submenu(), [1]);

    // Live model updates preserve focus, submenu branch, scroll offset, unique dup keys, and drain removed/disabled branches.
    let mut rt = opened_with(model());
    key(&mut rt, Key::Down);
    key(&mut rt, Key::Right);
    rt.update(|s, _| {
        s.menu.update_model(
            MenuModel::new()
                .section(Section::new([
                    Item::new("pin", "Pin"),
                    Item::new("open", "Open"),
                ]))
                .section(Section::new([
                    Item::submenu(
                        "send",
                        "Send to",
                        [Section::new([
                            Item::new("phone", "Phone"),
                            Item::new("desktop", "Desktop"),
                        ])],
                    ),
                    Item::new("dup", "Dup A"),
                    Item::new("dup", "Dup B"),
                ])),
        )
    });
    step(&mut rt);
    assert!(
        rt.state.menu.submenu() == [2]
            && focused(&rt).as_deref() == Some("m-item-send-sub-item-desktop")
    );
    assert!(live(&rt, "m-item-dup").is_some() && live(&rt, "m-item-dup#2").is_some());

    let tall_sub = |with_child: bool| {
        let mut items: Vec<_> = (0..12)
            .map(|i| Item::new(format!("opt-{i}"), format!("App {i}")))
            .collect();
        if with_child {
            items.push(Item::submenu(
                "details",
                "Details",
                [Section::new([Item::new("info", "Inspect")])],
            ));
        }
        items
    };
    let mut rt = rt_sized(520.0, 160.0);
    open_at(
        &mut rt,
        Point::new(20.0, 20.0),
        MenuModel::new().section(Section::new([Item::submenu(
            "av",
            "Avail",
            [Section::new(tall_sub(true))],
        )])),
    );
    tap(&mut rt, "m-item-av");
    let (sx, sy) = center(&rt, "m-item-av-sub-scroll");
    wheel_at(&mut rt, sx, sy, -100.0);
    let y0 = scroll_y(&rt, "m-item-av-sub-scroll");
    assert!(y0 > 10.0);
    rt.update(|s, _| assert!(s.menu.open_submenu(&[0, 12])));
    step(&mut rt);
    let bar1 = rt.state.menu.scroll_bar(1);
    rt.update(|s, _| {
        s.menu.update_model(MenuModel::new().section(Section::new([
            Item::new("lead", "Lead"),
            Item::submenu("av", "Avail", [Section::new(tall_sub(false))]),
        ])))
    });
    step(&mut rt);
    assert!(
        rt.state.menu.submenu() == [1]
            && rt.state.menu.scroll_bar_count() == 2
            && bar1.same_handle(&rt.state.menu.scroll_bar(1))
    );
    assert!((scroll_y(&rt, "m-item-av-sub-scroll") - y0).abs() < 1.0);
    rt.update(|s, _| {
        s.menu.update_model(MenuModel::new().section(Section::new([
            Item::submenu("av", "Avail", [Section::new(tall_sub(false))]).enabled(false),
        ])))
    });
    step(&mut rt);
    assert!(rt.state.menu.submenu().is_empty() && rt.state.menu.scroll_bar_count() == 1);
}

#[test]
fn keyboard_anchor_chords_and_field_menu_lifecycle() {
    let src = ListSource::new(
        (1..=100)
            .map(|i| ListEntry::new(EntryId::new(i), format!("e{i}"), EntryKind::File, ""))
            .collect(),
    );
    let rows = UniformRows::new(100, 30.0, 300.0);
    let mut sel = Selection::new();
    let vis = Rect::new(0.0, 0.0, 300.0, 200.0);
    let win = Point::new(50.0, 100.0);

    let a = keyboard_anchor(&src, &sel, &rows, vis, win, AnchorEdge::Right);
    assert_eq!(
        (a.target, a.at, a.reveal),
        (None, Point::new(200.0, 200.0), None)
    );
    sel.select_only(&src, 2);
    assert_eq!(
        keyboard_anchor(&src, &sel, &rows, vis, win, AnchorEdge::Right).at,
        Point::new(350.0, 175.0)
    );
    assert_eq!(
        keyboard_anchor(&src, &sel, &rows, vis, win, AnchorEdge::Center).at,
        Point::new(200.0, 175.0)
    );
    sel.move_cursor(&src, 5, AnchorRule::Keep);
    assert_eq!(
        keyboard_anchor(&src, &sel, &rows, vis, win, AnchorEdge::Right).target,
        None
    );

    let scrolled = Rect::new(0.0, 600.0, 300.0, 200.0);
    for idx in [50, 2] {
        sel.select_only(&src, idx);
        assert_eq!(
            keyboard_anchor(
                &src,
                &sel,
                &rows,
                scrolled,
                Point::default(),
                AnchorEdge::Center
            )
            .reveal,
            Some(idx)
        );
    }

    let none = Mods::default();
    let shift = Mods {
        shift: true,
        ..none
    };
    let logo = Mods { logo: true, ..none };
    let ctrl = Mods {
        ctrl: true,
        cmd: true,
        ..none
    };
    for (k, mods, want) in [
        (Key::ContextMenu, none, Some(true)),
        (Key::ContextMenu, logo, Some(true)),
        (Key::Function(10), shift, Some(true)),
        (Key::ContextMenu, shift, Some(false)),
        (Key::ContextMenu, ctrl, Some(false)),
        (Key::Function(10), none, None),
    ] {
        assert_eq!(menu_chord(&KeyEvent { key: k, mods }), want);
    }

    let mut keys = MenuKeys::alone(AnchorEdge::Center);
    sel.select_only(&src, 1);
    let ev = KeyEvent {
        key: Key::ContextMenu,
        mods: none,
    };
    for (repeat, want) in [(false, 1), (true, 0)] {
        let mut inp = KeyInput::new(&ev);
        inp.repeat = repeat;
        let mut cx = Ctx::new(
            &src,
            &rows,
            Rect::new(0.0, 0.0, 300.0, 150.0),
            0.0,
            &mut sel,
        );
        keys.key(&inp, &mut cx);
        assert_eq!(
            cx.effects()
                .iter()
                .filter(|e| matches!(e, Effect::Intent(_)))
                .count(),
            want
        );
    }
    let bad = KeyEvent {
        key: Key::ContextMenu,
        mods: ctrl,
    };
    let mut cx = Ctx::new(
        &src,
        &rows,
        Rect::new(0.0, 0.0, 300.0, 150.0),
        0.0,
        &mut sel,
    );
    assert!(keys.key(&KeyInput::new(&bad), &mut cx) == Flow::Handled && cx.effects().is_empty());

    // Field menu: chords, Select All / Copy / Cut / Paste / Undo / Redo, on_paste, secure, read-only, gone, stale guards.
    for (k, mods, opens) in [
        (Key::ContextMenu, none, true),
        (Key::Function(10), shift, true),
        (Key::ContextMenu, ctrl, false),
    ] {
        let (mut rt, _) = with_clip(Some("x"));
        rt.update(|s, _| s.edit.focused = true);
        step(&mut rt);
        press(&mut rt, k, mods);
        assert_eq!(rt.state.fields.is_open(), opens);
    }

    let (mut rt, clip) = with_clip(None);
    rt.update(|s, _| s.edit.focused = true);
    step(&mut rt);
    secondary(&mut rt, "field");
    assert_eq!(
        field_enabled(&rt),
        flags(&[
            ("Cut", false),
            ("Copy", false),
            ("Paste", false),
            ("Delete", false),
            ("Select All", true)
        ])
    );
    tap(&mut rt, "f-item-select-all");
    assert!(
        rt.state.edit.range() == (0, 11)
            && rt.state.closed == 1
            && focused(&rt).as_deref() == Some("field")
    );
    secondary(&mut rt, "field");
    tap(&mut rt, "f-item-copy");
    assert!(
        clip.text().as_deref().map(String::as_str) == Some("hello world") && rt.state.changed == 0
    );
    secondary(&mut rt, "field");
    tap(&mut rt, "f-item-cut");
    assert!(rt.state.edit.text.is_empty() && rt.state.changed == 1);
    secondary(&mut rt, "field");
    assert_eq!(field_enabled(&rt)[4], ("Select All".into(), false));
    key(&mut rt, Key::Escape);
    assert!(!rt.state.fields.is_open() && focused(&rt).as_deref() == Some("field"));

    let (mut rt, _) = with_clip(Some("two\nlines\t!"));
    rt.update(|s, _| {
        s.edit.focused = true;
        s.edit.set_selection(0, 5);
    });
    step(&mut rt);
    secondary(&mut rt, "field");
    tap(&mut rt, "f-item-paste");
    assert_eq!(rt.state.edit.text, "twolines! world");

    let (mut rt, _) = with_clip(Some("pasted"));
    rt.update(|s, _| s.own_paste = Some(Vec::new()));
    step(&mut rt);
    secondary(&mut rt, "field");
    tap(&mut rt, "f-item-paste");
    assert_eq!(
        rt.state.own_paste.as_deref(),
        Some(&["pasted".to_owned()][..])
    );
    assert_eq!(rt.state.edit.text, "hello world");

    let (mut rt, _) = with_clip(Some("x"));
    rt.update(|s, _| {
        s.undo = true;
        s.edit.set_selection(0, 6);
        s.secret.set_selection(0, 7);
    });
    step(&mut rt);
    for (item, want) in [
        ("f-item-delete", "world"),
        ("f-item-undo", "hello world"),
        ("f-item-redo", "world"),
    ] {
        secondary(&mut rt, "field");
        tap(&mut rt, item);
        assert_eq!(rt.state.edit.text, want);
    }

    secondary(&mut rt, "secret");
    assert_eq!(
        field_enabled(&rt)[2..],
        flags(&[
            ("Cut", false),
            ("Copy", false),
            ("Paste", true),
            ("Delete", true),
            ("Select All", true)
        ])
    );
    key(&mut rt, Key::Escape);
    rt.update(|s, _| {
        s.undo = false;
        s.read_only = true;
        s.edit.set_selection(0, 5);
    });
    step(&mut rt);
    secondary(&mut rt, "field");
    assert_eq!(
        field_enabled(&rt),
        flags(&[
            ("Cut", false),
            ("Copy", true),
            ("Paste", false),
            ("Delete", false),
            ("Select All", true)
        ])
    );

    rt.update(|s, _| s.gone = true);
    step(&mut rt);
    assert!(!rt.state.fields.is_open());
    rt.update(|s, _| s.gone = false);
    step(&mut rt);
    assert!(live(&rt, "f-menu").is_none());

    let (mut rt, _) = with_clip(Some("pasted"));
    rt.update(|s, tx| fields(s).open(s, 7, Point::new(10.0, 10.0), tx));
    step(&mut rt);
    assert!(!rt.state.fields.is_open());

    secondary(&mut rt, "field");
    let (px, py) = center(&rt, "f-item-paste");
    rt.pointer_down(px, py);
    rt.frame(1.0 / 60.0);
    rt.pointer_up(px, py);
    rt.frame(1.0 / 60.0);
    rt.update(|s, _| s.edit = TextEdit::new("another"));
    step(&mut rt);
    assert_eq!(rt.state.edit.text, "another");

    let (mut rt, _) = with_clip(None);
    rt.update(|s, tx| {
        fields(s).open(s, 0, Point::new(10.0, 10.0), tx);
        s.fields.open(1, Point::new(10.0, 40.0));
    });
    step(&mut rt);
    assert_eq!(
        (rt.state.fields.field(), rt.state.fields.clipboard()),
        (Some(1), Clipboard::Unknown)
    );
}

#[test]
fn scrollbar_max_height_clamping_overlap_shield_and_hidpi_placement() {
    let history = |n: usize| {
        MenuModel::new()
            .header_line("BACK TO")
            .section(Section::new(
                (0..n).map(|i| Item::new(format!("b-{i}"), format!("dir-{i:02}"))),
            ))
    };
    let mut rt = rt_sized(1200.0, 760.0);
    rt.update(|s, _| s.menu_max_height = Some(400.0));
    step(&mut rt);
    open_at(&mut rt, Point::new(207.0, 66.0), history(20));
    let (mr, sep, bar) = (
        live(&rt, "m-menu").unwrap().rect,
        live(&rt, "m-sep-header").unwrap().rect,
        live(&rt, "m-scrollbar").unwrap(),
    );
    assert!(
        (mr[3] - 400.0).abs() < 1.0 && bar.opacity > 0.5 && bar.rect[1] >= sep[1] + sep[3] - 0.5
    );
    let hy = live(&rt, "m-header").unwrap().rect[1];
    tap(&mut rt, "m-header-0");
    assert!(rt.state.menu.is_open());
    let [bx, by, bw, bh] = bar.rect;
    rt.pointer_move(bx + bw / 2.0, by + bh * 0.85);
    click_xy(&mut rt, bx + bw / 2.0, by + bh * 0.85);
    assert!(
        rt.state.menu.is_open()
            && scroll_y(&rt, "m-scroll") > 10.0
            && (live(&rt, "m-header").unwrap().rect[1] - hy).abs() < 0.5
    );
    key(&mut rt, Key::End);
    key(&mut rt, Key::Enter);
    assert_eq!(rt.state.heard, ["b-19 Some(4)"]);

    open_at(&mut rt, Point::new(207.0, 66.0), history(3));
    assert_eq!(live(&rt, "m-scrollbar").unwrap().opacity, 0.0);
    let mut short = rt_sized(1200.0, 260.0);
    short.update(|s, _| s.menu_max_height = Some(400.0));
    step(&mut short);
    open_at(&mut short, Point::new(207.0, 66.0), history(20));
    assert!(in_margins(
        live(&short, "m-menu").unwrap().rect,
        1200.0,
        260.0
    ));

    let sub_model = || {
        MenuModel::new().section(Section::new([
            Item::new("open", "Open")
                .icon(IconName::FolderOpen)
                .shortcut("Enter"),
            Item::submenu(
                "open-in",
                "Open in…",
                [
                    Section::new([
                        Item::new("new-tab", "New Tab").shortcut("Ctrl+Enter"),
                        Item::new("dis", "Disabled").enabled(false),
                    ]),
                    Section::new([Item::new("new-window", "New Window").shortcut("Shift+Enter")]),
                ],
            )
            .icon(IconName::FolderOpen),
            Item::new("copy", "Copy").shortcut("Ctrl+C"),
            Item::new("trash", "Move to Trash").shortcut("Delete"),
        ]))
    };
    let mut wide = rt_scaled(1600.0 / 1.5, 760.0, 1.5);
    wide.update(|s, _| s.menu_min_width = Some(310.0));
    step(&mut wide);
    open_at(&mut wide, Point::new(1062.0, 680.0), sub_model());
    let wr = live(&wide, "m-menu").unwrap().rect;
    assert!(
        in_margins(wr, 1600.0 / 1.5, 760.0)
            && wr[0] >= 1600.0 / 1.5 - MARGIN - 312.0
            && wr[1] + wr[3] <= 681.0
    );
    tap(&mut wide, "m-item-open-in");
    let sr = live(&wide, "m-item-open-in-sub-menu").unwrap().rect;
    assert!(
        in_margins(sr, 1600.0 / 1.5, 760.0)
            && sr[0] + sr[2] <= live(&wide, "m-item-open-in").unwrap().rect[0] + 0.5
    );
    assert_no_a11y_keys(
        &wide,
        &[
            "m-point",
            "m-x-anchor",
            "m-edge",
            "m-shield",
            "m-item-open-in-sub-shield",
        ],
    );

    let mut narrow = rt_sized(420.0, 300.0);
    narrow.update(|s, _| s.menu_min_width = Some(310.0));
    step(&mut narrow);
    open_at(&mut narrow, Point::new(320.0, 90.0), sub_model());
    key(&mut narrow, Key::Down);
    key(&mut narrow, Key::Down);
    key(&mut narrow, Key::Right);
    let (pr, sr) = (
        live(&narrow, "m-menu").unwrap().rect,
        live(&narrow, "m-item-open-in-sub-menu").unwrap().rect,
    );
    assert!(in_margins(sr, 420.0, 300.0));
    assert!(sr[0] < pr[0] + pr[2] && sr[0] + sr[2] > pr[0] && sr[2] >= 120.0);
    for k in [
        "m-item-open-in-sub-item-dis",
        "m-item-open-in-sub-sep-section-new-window",
    ] {
        let r = live(&narrow, k).unwrap().rect;
        let x = (r[0].max(pr[0]) + (r[0] + r[2]).min(pr[0] + pr[2])) * 0.5;
        let y = r[1] + r[3] * 0.5;
        narrow.pointer_move(x, y);
        step(&mut narrow);
        click_xy(&mut narrow, x, y);
        secondary_xy(&mut narrow, x, y);
        assert!(
            narrow.state.heard.is_empty()
                && narrow.state.dismissed == 0
                && narrow.state.menu.submenu() == [1]
        );
    }
    tap(&mut narrow, "m-item-open-in-sub-item-new-window");
    assert_eq!(narrow.state.heard, ["new-window Some(4)"]);
}

#[test]
fn hover_submenu_timing_crossing_nested_and_stationary_pointer() {
    let hm = MenuModel::new().section(Section::new([
        Item::new("open", "Open"),
        Item::submenu(
            "open-in",
            "Open in…",
            [Section::new([
                Item::new("new-tab", "New Tab"),
                Item::new("new-window", "New Window"),
            ])],
        ),
        Item::submenu(
            "send",
            "Send to",
            [Section::new([
                Item::new("desktop", "Desktop"),
                Item::new("mail", "Mail"),
            ])],
        ),
        Item::submenu(
            "dis-sub",
            "Unavailable",
            [Section::new([Item::new("n", "N")])],
        )
        .enabled(false),
        Item::new("copy", "Copy"),
        Item::new("locked", "Locked").enabled(false),
    ]));
    let mut rt = opened_with(hm);

    move_to(&mut rt, "m-item-dis-sub");
    rt.frame(0.5);
    assert!(rt.state.menu.submenu().is_empty());
    move_to(&mut rt, "m-item-open-in");
    rt.frame(0.08);
    assert!(rt.state.menu.submenu().is_empty() && rt.wake_deadline().is_some());
    rt.pointer_move(550.0, 350.0);
    rt.frame(0.5);
    assert!(rt.state.menu.submenu().is_empty());

    move_to(&mut rt, "m-item-open-in");
    rt.frame(0.25);
    assert_eq!(rt.state.menu.submenu(), [1]);
    move_to(&mut rt, "m-item-send");
    rt.frame(0.08);
    assert_eq!(rt.state.menu.submenu(), [1]);
    rt.frame(0.2);
    assert!(rt.state.menu.submenu() == [2] && live(&rt, "m-item-open-in-sub-menu").is_none());

    move_to(&mut rt, "m-item-open-in");
    rt.frame(0.25);
    move_to(&mut rt, "m-item-copy");
    rt.frame(0.08);
    move_to(&mut rt, "m-item-open-in-sub-item-new-window");
    rt.frame(0.5);
    assert_eq!(rt.state.menu.submenu(), [1]);
    move_to(&mut rt, "m-item-locked");
    rt.frame(0.25);
    assert!(rt.state.menu.submenu().is_empty());

    move_to(&mut rt, "m-item-open-in");
    rt.frame(0.25);
    key(&mut rt, Key::Right);
    key(&mut rt, Key::Left);
    rt.frame(0.5);
    assert!(rt.state.menu.submenu().is_empty());
    tap(&mut rt, "m-item-open-in");
    assert_eq!(rt.state.menu.submenu(), [1]);
    tap(&mut rt, "m-item-open-in");
    rt.frame(0.5);
    assert!(rt.state.menu.submenu().is_empty() && rt.live_only_warnings().is_empty());

    let mut rt = opened_with(nested(true));
    for (k, want) in [
        ("m-item-send", &[1usize][..]),
        ("m-item-send-sub-item-more", &[1, 1]),
        ("m-item-send-sub-item-mail", &[1]),
        ("m-item-copy", &[]),
    ] {
        move_to(&mut rt, k);
        rt.frame(0.25);
        assert_eq!(rt.state.menu.submenu(), want);
    }
}

#[test]
fn keeps_text_selection_wheel_handoff_and_secondary_click_repost() {
    // 1. Non-modal keeps_text_selection preserves prose selection, traps F6/PageDown/End, and handles Shift+Escape & secondary click.
    let mut rt = rt_default();
    rt.update(|s, _| {
        s.scroll_scene = true;
        s.keeps_sel = true;
    });
    step(&mut rt);
    let open_sel = |rt: &mut Runtime<Host>, m: MenuModel| {
        rt.update(|s, tx| {
            s.menu
                .open(MenuTarget::Background, Point::new(40.0, 40.0), m);
            tx.focus("m-menu", false);
        });
        step(rt);
    };
    let tm = || {
        MenuModel::new().section(Section::new([
            Item::new("copy", "Copy"),
            Item::new("all", "Select All"),
        ]))
    };
    rt.update(|_, tx| tx.select_text("prose", 0..10));
    open_sel(&mut rt, tm());
    assert_eq!(rt.selected_text().as_deref(), Some("selectable"));
    press(&mut rt, Key::Function(6), Mods::default());
    rt.repeat_key(KeyEvent {
        key: Key::Escape,
        mods: Mods::default(),
    });
    step(&mut rt);
    assert!(rt.state.menu.is_open());
    press(
        &mut rt,
        Key::Escape,
        Mods {
            shift: true,
            ..Mods::default()
        },
    );
    assert!(!rt.state.menu.is_open() && rt.selected_text().as_deref() == Some("selectable"));

    open_sel(&mut rt, tm());
    secondary_xy(&mut rt, W - 10.0, H - 10.0);
    assert!(!rt.state.menu.is_open() && rt.selected_text().as_deref() == Some("selectable"));

    open_sel(&mut rt, tm());
    key(&mut rt, Key::Down);
    key(&mut rt, Key::Down);
    key(&mut rt, Key::Enter);
    assert_eq!(rt.state.heard, ["all None"]);

    open_sel(
        &mut rt,
        MenuModel::new().section(Section::new([Item::new("copy", "Copy").enabled(false)])),
    );
    key(&mut rt, Key::PageDown);
    key(&mut rt, Key::End);
    assert!(rt.state.side_y.get() == 0.0 && rt.state.menu.is_open());

    // 2. Wheel handoff & outside secondary-click repost.
    let mut rt = rt_default();
    rt.update(|s, _| {
        s.scroll_scene = true;
        s.handoff = true;
        s.menu_max_height = Some(140.0);
    });
    step(&mut rt);
    let open_hist = |rt: &mut Runtime<Host>| {
        let m = MenuModel::new().section(Section::new(
            (0..20).map(|i| Item::new(format!("e-{i}"), format!("E {i}"))),
        ));
        rt.update(|s, _| {
            s.menu
                .open(MenuTarget::Background, Point::new(200.0, 20.0), m)
        });
        step(rt);
    };
    open_hist(&mut rt);
    let y0 = live(&rt, "m-item-e-0").unwrap().rect[1];
    let mr = live(&rt, "m-menu").unwrap().visible;
    wheel_at(&mut rt, mr[0] + mr[2] / 2.0, mr[1] + mr[3] / 2.0, -120.0);
    assert!(
        rt.state.menu.is_open()
            && live(&rt, "m-item-e-0").unwrap().rect[1] < y0
            && rt.state.side_y.get() == 0.0
            && rt.state.list_y.get() == 0.0
    );

    wheel_at(&mut rt, 60.0, 200.0, -120.0);
    assert!(
        !rt.state.menu.is_open() && rt.state.side_y.get() == 0.0 && rt.state.list_y.get() == 0.0
    );

    open_hist(&mut rt);
    wheel_at(&mut rt, 450.0, 250.0, -120.0);
    assert!(
        !rt.state.menu.is_open() && rt.state.list_y.get() > 0.0 && rt.state.side_y.get() == 0.0
    );

    let before = rt.state.list_y.get();
    rt.update(|s, _| s.handoff = false);
    open_hist(&mut rt);
    wheel_at(&mut rt, 450.0, 250.0, -120.0);
    assert!(rt.state.menu.is_open() && rt.state.list_y.get() == before);

    rt.update(|s, _| {
        let _ = s.menu.close();
        s.dismissed = 0;
    });
    step(&mut rt);
    secondary_xy(&mut rt, 60.0, 200.0);
    assert!(rt.state.menu.is_open() && rt.state.repost_hits == [1]);
    secondary_xy(&mut rt, 450.0, 200.0);
    assert_eq!(rt.state.dismissed, 1);
    assert_eq!(rt.state.repost_hits, [1, 2]);
    assert_eq!(
        rt.state.menu.target().and_then(MenuTarget::entry),
        Some(EntryId::new(2))
    );
}
