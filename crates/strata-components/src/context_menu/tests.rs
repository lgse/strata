// SPDX-License-Identifier: MIT

use std::{cell::Cell, rc::Rc};

use rune::runtime::ElementInfo;
use rune::{
    Cx, El, Env, GesturePhase, Key, KeyEvent, Mods, Runtime, ScrollSpec, TextEdit, WheelEvent, col,
    el, row, text_input,
};
use strata_kit::icons::IconName;
use strata_kit::look::Look;

use super::*;
use crate::contract::{EntryId, Point};
use crate::scroll::WheelHandoff;

const W: f32 = 600.0;
const H: f32 = 400.0;
const MARGIN: f32 = 8.0;
fn mods(ctrl: bool, shift: bool) -> Mods {
    Mods {
        ctrl,
        cmd: ctrl,
        shift,
        ..Mods::default()
    }
}

#[derive(Default)]
struct Opts {
    heard: Vec<String>,
    dismissed: u32,
    undo: bool,
    gone: bool,
    read_only: bool,
    own_paste: Option<Vec<String>>,
    min_w: Option<f32>,
    max_h: Option<f32>,
    keeps_sel: bool,
    handoff: bool,
    scroll_scene: bool,
    side_y: Rc<Cell<f32>>,
    list_y: Rc<Cell<f32>>,
    repost_hits: Vec<u64>,
}

struct Host {
    look: Look,
    menu: ContextMenuState,
    fields: FieldMenuState<u8>,
    edit: TextEdit,
    secret: TextEdit,
    o: Opts,
}
impl Host {
    fn new() -> Self {
        Self {
            look: Look::fallback(false),
            menu: ContextMenuState::new(),
            fields: FieldMenuState::new(),
            edit: TextEdit::new("hello world"),
            secret: TextEdit::new("hunter2").secure(),
            o: Opts::default(),
        }
    }
}

fn mm(items: impl IntoIterator<Item = Item>) -> MenuModel {
    MenuModel::new().section(Section::new(items))
}
fn sub(id: &str, label: &str, items: impl IntoIterator<Item = Item>) -> Item {
    Item::submenu(id, label, [Section::new(items)])
}

fn menu(s: &Host, cx: &mut Cx<Host>) -> ContextMenu<Host> {
    let mut m = ContextMenu::new("m", |s: &Host| &s.menu, |s: &mut Host| &mut s.menu)
        .name("Notes.md")
        .keeps_text_selection(s.o.keeps_sel)
        .on_intent(|s: &mut Host, MenuIntent::Activate { target, action }, _| {
            s.o.heard
                .push(format!("{action} {:?}", target.entry().map(EntryId::get)))
        })
        .on_dismiss(|s: &mut Host, _| s.o.dismissed += 1);
    if let Some(w) = s.o.min_w {
        m = m.min_width(w);
    }
    if let Some(h) = s.o.max_h {
        m = m.max_height(h);
    }
    if s.o.handoff {
        let lr = cx.window_layout("list");
        m = m.wheel_handoff(WheelHandoff::new(
            lr,
            lr.map(|r| vec![("list".into(), r)]).unwrap_or_default(),
        ));
    }
    m
}

fn fields(s: &Host) -> FieldMenu<Host, u8> {
    let mut m = FieldMenu::new(
        "f",
        |s: &Host| &s.fields,
        |s: &mut Host| &mut s.fields,
        |s: &mut Host, f| match f {
            0 if !s.o.gone => Some(&mut s.edit),
            1 => Some(&mut s.secret),
            _ => None,
        },
        |s: &Host, f| match f {
            0 if !s.o.gone => Some(&s.edit),
            1 => Some(&s.secret),
            _ => None,
        },
    )
    .undo(s.o.undo);
    if s.o.read_only {
        m = m.read_only();
    }
    if s.o.own_paste.is_some() {
        m = m.on_paste(|s: &mut Host, _, t: &str, _| {
            s.o.own_paste.get_or_insert_default().push(t.into())
        });
    }
    m
}

fn view(s: &Host, cx: &mut Cx<Host>) -> El {
    let mut layer = Vec::new();
    let (a, b) = (
        menu(s, cx).build(s, &s.look, &mut layer),
        fields(s).build(s, &s.look, &mut layer),
    );
    if s.o.scroll_scene {
        let pane = |k, w, id, act: &'static str, y: Rc<Cell<f32>>, body: El| {
            col()
                .key(k)
                .size(w, H)
                .scroll(ScrollSpec {
                    stick_bottom: false,
                })
                .on_scroll_offset(move |p| y.set(p.offset[1]))
                .child(body)
                .on_secondary_press(move |s: &mut Host, p, _| {
                    s.o.repost_hits.push(id);
                    s.menu.open(
                        MenuTarget::Entry(EntryId::new(id)),
                        Point::new(p.x, p.y),
                        mm([Item::new(act, act)]),
                    );
                })
        };
        let prose = col().w_full().h(H * 4.0).child(
            rune::text("selectable preview")
                .key("prose")
                .font(s.look.kit.ty.body)
                .selectable(true),
        );
        return rune_kit::root(
            row()
                .size(W, H)
                .child(pane("side", 180.0, 1, "a", s.o.side_y.clone(), prose))
                .child(pane(
                    "list",
                    W - 180.0,
                    2,
                    "b",
                    s.o.list_y.clone(),
                    el().w_full().h(H * 4.0),
                ))
                .child(a),
            layer,
        );
    }
    let ty = s.look.kit.ty.ui_compact;
    let opener = row()
        .key("opener")
        .role("button")
        .label("Opener")
        .size(80.0, 30.0)
        .focusable(true)
        .on_press(|_: &mut Host| {});
    let f0 = text_input(&s.edit, ty)
        .key("field")
        .label("Field")
        .single_line()
        .size(200.0, 24.0)
        .on_edit(|s: &mut Host| &mut s.edit)
        .on_secondary_press(fields(s).hook(0));
    let f1 = text_input(&s.secret, ty)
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
            .child(f0)
            .child(f1)
            .child(a)
            .child(b),
        layer,
    )
}

fn rt_scaled(w: f32, h: f32, scale: f32) -> Runtime<Host> {
    let mut rt = Runtime::new(Host::new(), view, (w, h), Env::new(false, scale));
    rt.poll = Some(|s, _, _| fields(s).check(s));
    rt.frame(0.0);
    rt.frame(1.0 / 60.0);
    rt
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
fn wheel_at<S>(rt: &mut Runtime<S>, x: f32, y: f32, dy: f32) {
    rt.wheel_event(WheelEvent::new(0.0, dy).at(x, y).phase(GesturePhase::Began));
    rt.wheel_event(
        WheelEvent::new(0.0, 0.0)
            .at(x, y)
            .phase(GesturePhase::Ended),
    );
    step(rt);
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
fn in_margins(r: [f32; 4], w: f32, h: f32) -> bool {
    r[0] >= MARGIN
        && r[0] + r[2] <= w - MARGIN + 0.5
        && r[1] >= MARGIN
        && r[1] + r[3] <= h - MARGIN + 0.5
}

fn model() -> MenuModel {
    MenuModel::new()
        .header_line("Notes.md")
        .section(Section::new([
            Item::new("open", "Open").shortcut("Enter"),
            Item::new("with", "Open With…").enabled(false),
        ]))
        .section(Section::new([]))
        .section(Section::new([
            sub(
                "send",
                "Send to",
                [Item::new("desktop", "Desktop"), Item::new("mail", "Mail")],
            ),
            Item::new("copy", "Copy").shortcut("Ctrl+C"),
        ]))
        .section(Section::new([Item::new("delete", "Delete").danger(true)]).labelled("Remove"))
}
fn open_at(rt: &mut Runtime<Host>, at: Point, m: MenuModel) {
    rt.update(|s, _| {
        s.o.heard.clear();
        s.menu.open(MenuTarget::Entry(EntryId::new(4)), at, m);
    });
    step(rt);
}
fn opened_with(m: MenuModel) -> Runtime<Host> {
    let mut rt = rt_scaled(W, H, 1.0);
    key(&mut rt, Key::Tab);
    open_at(&mut rt, Point::new(120.0, 60.0), m);
    rt
}

#[test]
fn model_keyboard_submenus_and_live_refresh() {
    let mut rt = opened_with(model());
    let seps: Vec<_> = rt
        .elements()
        .into_iter()
        .filter(|e| !e.exiting && e.path.contains("m-menu"))
        .filter_map(|e| e.key.filter(|k| k.starts_with("m-sep-")))
        .collect();
    assert!(
        seps == ["m-sep-header", "m-sep-section-send", "m-sep-section-Remove"]
            && focused(&rt).as_deref() == Some("m-item-open")
            && !live(&rt, "m-item-with").unwrap().focusable
    );
    for (k, want) in [
        (Key::Down, "m-item-send"),
        (Key::End, "m-item-delete"),
        (Key::Down, "m-item-open"),
    ] {
        key(&mut rt, k);
        assert_eq!(focused(&rt).as_deref(), Some(want));
    }
    key(&mut rt, Key::Escape);
    assert!(
        !rt.state.menu.is_open()
            && rt.state.o.dismissed == 1
            && focused(&rt).as_deref() == Some("opener")
    );

    open_at(&mut rt, Point::new(120.0, 60.0), model());
    let ((cx, cy), (sx, sy)) = (center(&rt, "m-item-copy"), center(&rt, "m-item-send"));
    rt.secondary_down(sx, sy);
    rt.pointer_move(cx, cy);
    rt.secondary_up(cx, cy);
    step(&mut rt);
    assert!(rt.state.o.heard.is_empty() && rt.state.menu.is_open());
    tap(&mut rt, "m-item-copy");
    assert_eq!(rt.state.o.heard, ["copy Some(4)"]);

    // Submenus, live model refresh, and anonymous submenu remapping.
    let mut rt = opened_with(model());
    key(&mut rt, Key::Down);
    key(&mut rt, Key::Right);
    assert!(
        rt.state.menu.submenu() == [2]
            && live(&rt, "m-item-send").unwrap().expanded == Some(true)
            && focused(&rt).as_deref() == Some("m-item-send-sub-item-desktop")
    );
    key(&mut rt, Key::Left);
    assert!(rt.state.menu.submenu().is_empty() && focused(&rt).as_deref() == Some("m-item-send"));
    for k in [Key::Enter, Key::Down, Key::Enter] {
        key(&mut rt, k);
    }
    assert!(rt.state.o.heard == ["mail Some(4)"] && focused(&rt).as_deref() == Some("opener"));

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
                    sub(
                        "send",
                        "Send to",
                        [Item::new("phone", "Phone"), Item::new("desktop", "Desktop")],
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
            && live(&rt, "m-item-dup").is_some()
            && live(&rt, "m-item-dup#2").is_some()
    );

    let tall = |child: bool| {
        let mut items: Vec<_> = (0..12)
            .map(|i| Item::new(format!("opt-{i}"), format!("App {i}")))
            .collect();
        if child {
            items.push(sub("details", "Details", [Item::new("info", "Inspect")]));
        }
        items
    };
    let mut rt = rt_scaled(520.0, 160.0, 1.0);
    open_at(
        &mut rt,
        Point::new(20.0, 20.0),
        mm([sub("av", "Avail", tall(true))]),
    );
    tap(&mut rt, "m-item-av");
    let (sx, sy) = center(&rt, "m-item-av-sub-scroll");
    wheel_at(&mut rt, sx, sy, -100.0);
    let y0 = scroll_y(&rt, "m-item-av-sub-scroll");
    rt.update(|s, _| assert!(s.menu.open_submenu(&[0, 12])));
    step(&mut rt);
    let bar1 = rt.state.menu.scroll_bar(1);
    rt.update(|s, _| {
        s.menu.update_model(mm([
            Item::new("lead", "Lead"),
            sub("av", "Avail", tall(false)),
        ]))
    });
    step(&mut rt);
    assert!(
        y0 > 10.0
            && rt.state.menu.submenu() == [1]
            && rt.state.menu.scroll_bar_count() == 2
            && bar1.same_handle(&rt.state.menu.scroll_bar(1))
            && (scroll_y(&rt, "m-item-av-sub-scroll") - y0).abs() < 1.0
    );
    rt.update(|s, _| {
        s.menu
            .update_model(mm([sub("av", "Avail", tall(false)).enabled(false)]))
    });
    step(&mut rt);
    assert!(rt.state.menu.submenu().is_empty() && rt.state.menu.scroll_bar_count() == 1);

    // Anonymous ("") submenu remapping and scroll-bar draining.
    let mut st = ContextMenuState::new();
    let s2 = || sub("", "Second", [Item::new("b", "B")]);
    st.open(
        MenuTarget::Background,
        Point::default(),
        mm([sub("", "First", [Item::new("a", "A")]), s2()]),
    );
    assert!(st.open_submenu(&[1]));
    let (top_bar, sub_bar) = (st.scroll_bar(0), st.scroll_bar(1));
    st.update_model(mm([s2()]));
    assert!(st.submenu() == [0] && sub_bar.same_handle(&st.scroll_bar(1)));
    st.update_model(mm([Item::new("plain", "Plain")]));
    assert!(
        st.submenu().is_empty()
            && st.scroll_bar_count() == 1
            && st.scroll_bar(0).same_handle(&top_bar)
    );
}

#[test]
fn a_concealed_menu_takes_keys_and_fits_rows_added_before_it_shows() {
    let drawn = |rt: &Runtime<Host>| live(rt, "m-menu").unwrap().layer_opacity > 0.0;
    let mut rt = rt_scaled(W, H, 1.0);
    key(&mut rt, Key::Tab);
    rt.update(|s, _| {
        let at = Point::new(120.0, 60.0);
        s.menu
            .open(MenuTarget::Background, at, mm([Item::new("copy", "Copy")]));
        s.menu.conceal();
    });
    step(&mut rt);
    assert!(!drawn(&rt) && focused(&rt).as_deref() == Some("m-item-copy"));

    let wide = mm([
        Item::new("copy", "Copy"),
        Item::new("late", "A row whose label is wider than the menu was"),
    ]);
    let look = Look::fallback(false);
    let width = wide.width(&look);
    rt.update(move |s, _| {
        s.menu.update_model(wide);
        assert!(s.menu.reveal() && !s.menu.reveal());
    });
    step(&mut rt);
    assert!(drawn(&rt) && (live(&rt, "m-menu").unwrap().rect[2] - width).abs() < 1.0);

    rt.update(|s, _| s.menu.conceal());
    step(&mut rt);
    key(&mut rt, Key::Escape);
    assert!(!rt.state.menu.is_open() && rt.state.o.dismissed == 1);
}

#[test]
fn field_menu_clamping_hover_submenus_handoff_and_repost() {
    // Field menu: Shift+F10, Select All, Cut/Paste/on_paste, Undo/Redo, secure, read_only, gone.
    let mut rt = rt_scaled(W, H, 1.0);
    let clip = rune::clipboard::memory();
    rt.use_clipboard(&clip);
    let flags = |rt: &Runtime<Host>| {
        let mut rows: Vec<_> = rt
            .elements()
            .into_iter()
            .filter(|e| !e.exiting && e.role == "menuitem" && e.path.contains("f-menu"))
            .collect();
        rows.sort_by(|a, b| a.rect[1].total_cmp(&b.rect[1]));
        rows.into_iter().map(|e| e.focusable).collect::<Vec<_>>()
    };
    let sec = |rt: &mut Runtime<Host>, k: &str| {
        let (x, y) = center(rt, k);
        secondary_xy(rt, x, y);
    };
    rt.update(|s, _| s.edit.focused = true);
    step(&mut rt);
    press(&mut rt, Key::Function(10), mods(false, true));
    assert!(rt.state.fields.is_open() && flags(&rt) == [false, false, false, false, true]);
    tap(&mut rt, "f-item-select-all");
    assert!(rt.state.edit.range() == (0, 11) && focused(&rt).as_deref() == Some("field"));
    sec(&mut rt, "field");
    tap(&mut rt, "f-item-cut");
    assert!(
        rt.state.edit.text.is_empty()
            && clip.text().as_deref().map(String::as_str) == Some("hello world")
    );
    clip.set_text("two\nlines\t!");
    sec(&mut rt, "field");
    tap(&mut rt, "f-item-paste");
    assert_eq!(rt.state.edit.text, "two lines\t!");
    rt.update(|s, _| s.o.own_paste = Some(Vec::new()));
    step(&mut rt);
    sec(&mut rt, "field");
    tap(&mut rt, "f-item-paste");
    assert_eq!(
        rt.state.o.own_paste.as_deref(),
        Some(&["two\nlines\t!".to_owned()][..])
    );

    rt.update(|s, _| {
        s.o.own_paste = None;
        s.o.undo = true;
        s.edit = TextEdit::new("hello world");
        s.edit.set_selection(0, 6);
        s.secret.set_selection(0, 7);
    });
    step(&mut rt);
    for (item, want) in [
        ("f-item-delete", "world"),
        ("f-item-undo", "hello world"),
        ("f-item-redo", "world"),
    ] {
        sec(&mut rt, "field");
        tap(&mut rt, item);
        assert_eq!(rt.state.edit.text, want);
    }
    sec(&mut rt, "secret");
    assert_eq!(flags(&rt)[2..], [false, false, true, true, true]);
    key(&mut rt, Key::Escape);
    rt.update(|s, _| {
        s.o.undo = false;
        s.o.read_only = true;
        s.edit.set_selection(0, 5);
    });
    step(&mut rt);
    sec(&mut rt, "field");
    assert_eq!(flags(&rt), [false, true, false, false, true]);
    rt.update(|s, _| s.o.gone = true);
    step(&mut rt);
    assert!(!rt.state.fields.is_open());

    // Clamping + HiDPI submenu flip + hover submenu timing.
    let mut wide = rt_scaled(1600.0 / 1.5, 760.0, 1.5);
    wide.update(|s, _| s.o.min_w = Some(310.0));
    step(&mut wide);
    open_at(
        &mut wide,
        Point::new(1062.0, 680.0),
        mm([
            Item::new("open", "Open").icon(IconName::FolderOpen),
            sub("open-in", "Open in…", [Item::new("new-tab", "New Tab")]),
            sub("dis", "Off", [Item::new("n", "N")]).enabled(false),
            Item::new("copy", "Copy"),
        ]),
    );
    let mv = |rt: &mut Runtime<Host>, k: &str| {
        let (x, y) = center(rt, k);
        rt.pointer_move(x, y);
    };
    mv(&mut wide, "m-item-dis");
    wide.frame(0.5);
    assert!(wide.state.menu.submenu().is_empty());
    mv(&mut wide, "m-item-open-in");
    wide.frame(0.08);
    assert!(wide.state.menu.submenu().is_empty() && wide.wake_deadline().is_some());
    wide.frame(0.2);
    let sr = live(&wide, "m-item-open-in-sub-menu").unwrap().rect;
    assert!(
        wide.state.menu.submenu() == [1]
            && in_margins(sr, 1600.0 / 1.5, 760.0)
            && sr[0] + sr[2] <= live(&wide, "m-item-open-in").unwrap().rect[0] + 0.5
    );
    mv(&mut wide, "m-item-copy");
    wide.frame(0.25);
    assert!(wide.state.menu.submenu().is_empty());

    // Hover-opened submenu can be closed from keyboard with Left or vertical navigation.
    mv(&mut wide, "m-item-open-in");
    wide.frame(0.25);
    assert_eq!(wide.state.menu.submenu(), &[1]);
    key(&mut wide, Key::Left);
    assert!(wide.state.menu.is_open() && wide.state.menu.submenu().is_empty());

    mv(&mut wide, "m-item-open");
    wide.frame(0.05);
    mv(&mut wide, "m-item-open-in");
    wide.frame(0.25);
    assert_eq!(wide.state.menu.submenu(), &[1]);
    key(&mut wide, Key::Down);
    assert!(
        wide.state.menu.is_open()
            && wide.state.menu.submenu().is_empty()
            && focused(&wide).is_some()
    );

    // Keeps text selection, wheel handoff, and outside secondary-click repost.
    let mut rt = rt_scaled(W, H, 1.0);
    rt.update(|s, _| {
        s.o.scroll_scene = true;
        s.o.keeps_sel = true;
    });
    step(&mut rt);
    rt.update(|s, tx| {
        tx.select_text("prose", 0..10);
        s.menu.open(
            MenuTarget::Background,
            Point::new(40.0, 40.0),
            mm([Item::new("copy", "Copy")]),
        );
        tx.focus("m-menu", false);
    });
    step(&mut rt);
    assert_eq!(rt.selected_text().as_deref(), Some("selectable"));
    press(&mut rt, Key::Escape, mods(false, true));
    assert!(!rt.state.menu.is_open() && rt.selected_text().as_deref() == Some("selectable"));

    rt.update(|s, _| {
        s.o.keeps_sel = false;
        s.o.handoff = true;
        s.o.max_h = Some(140.0);
    });
    let open_hist = |rt: &mut Runtime<Host>| {
        let m = mm((0..20).map(|i| Item::new(format!("e-{i}"), format!("E {i}"))));
        rt.update(|s, _| {
            s.menu
                .open(MenuTarget::Background, Point::new(200.0, 20.0), m)
        });
        step(rt);
    };
    open_hist(&mut rt);
    let (y0, mr) = (
        live(&rt, "m-item-e-0").unwrap().rect[1],
        live(&rt, "m-menu").unwrap().visible,
    );
    wheel_at(&mut rt, mr[0] + mr[2] / 2.0, mr[1] + mr[3] / 2.0, -120.0);
    assert!(
        rt.state.menu.is_open()
            && live(&rt, "m-item-e-0").unwrap().rect[1] < y0
            && rt.state.o.list_y.get() == 0.0
    );
    wheel_at(&mut rt, 60.0, 200.0, -120.0);
    assert!(!rt.state.menu.is_open() && rt.state.o.side_y.get() == 0.0);
    open_hist(&mut rt);
    wheel_at(&mut rt, 450.0, 250.0, -120.0);
    assert!(
        !rt.state.menu.is_open() && rt.state.o.list_y.get() > 0.0 && rt.state.o.side_y.get() == 0.0
    );

    rt.update(|s, _| {
        s.o.handoff = false;
        let _ = s.menu.close();
        s.o.dismissed = 0;
    });
    step(&mut rt);
    secondary_xy(&mut rt, 60.0, 200.0);
    assert!(rt.state.menu.is_open() && rt.state.o.repost_hits == [1]);
    secondary_xy(&mut rt, 450.0, 200.0);
    assert!(
        rt.state.o.dismissed == 1
            && rt.state.o.repost_hits == [1, 2]
            && rt.state.menu.target().and_then(MenuTarget::entry) == Some(EntryId::new(2))
    );
}
