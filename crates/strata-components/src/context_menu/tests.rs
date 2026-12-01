// SPDX-License-Identifier: MIT

use rune::clipboard::MemoryClipboard;
use rune::runtime::ElementInfo;
use rune::{Cx, El, Env, Key, KeyEvent, Mods, Runtime, TextEdit, col, row, text_input};
use strata_kit::look::Look;

use super::*;
use crate::collection::selection::{AnchorRule, Selection};
use crate::contract::{EntryId, EntryKind, ListEntry, ListSource, Point, Rect, UniformRows};

const W: f32 = 600.0;
const H: f32 = 400.0;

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
    /// Field 0 has gone (its entry was deleted mid-rename, say).
    gone: bool,
    /// The window's Ctrl+A ran: the view's Select All, as Strata binds it.
    selected_all: bool,
    /// The field menu is for read-only fields.
    read_only: bool,
    /// The field menu pastes through the host's own paste: what it got.
    own_paste: Option<Vec<String>>,
    /// Optional minimum width floor passed to `ContextMenu::min_width`.
    menu_min_width: Option<f32>,
    /// Optional height cap passed to `ContextMenu::max_height`.
    menu_max_height: Option<f32>,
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
            menu_min_width: None,
            menu_max_height: None,
        }
    }
}

fn menu(s: &Host) -> ContextMenu<Host> {
    let mut m = ContextMenu::new("m", |s: &Host| &s.menu, |s: &mut Host| &mut s.menu)
        .name("Notes.md")
        .on_intent(|s: &mut Host, intent, _| match intent {
            MenuIntent::Activate { target, action } => s
                .heard
                .push(format!("{action} {:?}", target.entry().map(EntryId::get))),
        })
        .on_dismiss(|s: &mut Host, _| s.dismissed += 1);
    if let Some(min_w) = s.menu_min_width {
        m = m.min_width(min_w);
    }
    if let Some(max_h) = s.menu_max_height {
        m = m.max_height(max_h);
    }
    m
}

fn edit_mut(s: &mut Host, f: u8) -> Option<&mut TextEdit> {
    match f {
        0 if s.gone => None,
        0 => Some(&mut s.edit),
        1 => Some(&mut s.secret),
        _ => None,
    }
}

fn edit(s: &Host, f: u8) -> Option<&TextEdit> {
    match f {
        0 if s.gone => None,
        0 => Some(&s.edit),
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
        m = m.on_paste(|s: &mut Host, _, text: &str, _| {
            s.own_paste.get_or_insert_default().push(text.to_owned())
        });
    }
    m
}

fn view(s: &Host, _: &mut Cx<Host>) -> El {
    let ty = s.look.kit.ty.ui_compact;
    let mut layer = Vec::new();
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
        .w(200.0)
        .h(24.0)
        .on_edit(|s: &mut Host| &mut s.edit)
        .on_secondary_press(fields(s).hook(0));
    let secret = text_input(&s.secret, ty)
        .key("secret")
        .label("Secret")
        .single_line()
        .w(200.0)
        .h(24.0)
        .on_edit(|s: &mut Host| &mut s.secret)
        .on_secondary_press(fields(s).hook(1));
    let a = menu(s).build(s, &s.look, &mut layer);
    let b = fields(s).build(s, &s.look, &mut layer);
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

/// The host's poll: a field menu whose field went closes.
fn poll(s: &mut Host, _: f64, _: &mut rune::Tx) -> bool {
    fields(s).check(s)
}

/// The window's keys: Ctrl+A selects everything in the view, as Strata's binding does.
fn app_key(s: &mut Host, ev: &KeyEvent, _: &mut rune::Tx) -> bool {
    if ev.is_command('a') {
        s.selected_all = true;
        return true;
    }
    false
}

fn runtime_scaled(w: f32, h: f32, scale: f32) -> Runtime<Host> {
    let mut rt = Runtime::new(Host::new(), view, (w, h), Env::new(false, scale));
    rt.poll = Some(poll);
    rt.on_key = Some(app_key);
    rt.frame(0.0);
    rt.frame(1.0 / 60.0);
    rt
}

fn runtime_sized(w: f32, h: f32) -> Runtime<Host> {
    runtime_scaled(w, h, 1.0)
}

fn runtime() -> Runtime<Host> {
    runtime_sized(W, H)
}

fn step(rt: &mut Runtime<Host>) {
    for _ in 0..4 {
        rt.frame(1.0 / 60.0);
    }
}

fn press(rt: &mut Runtime<Host>, key: Key, mods: Mods) {
    rt.key(KeyEvent { key, mods });
    step(rt);
}

fn key(rt: &mut Runtime<Host>, k: Key) {
    press(rt, k, Mods::default());
}

fn live(rt: &Runtime<Host>, key: &str) -> Option<ElementInfo> {
    rt.elements()
        .into_iter()
        .find(|e| !e.exiting && e.key.as_deref() == Some(key))
}

fn focused(rt: &Runtime<Host>) -> Option<String> {
    rt.elements()
        .into_iter()
        .find(|e| e.focused && !e.exiting)
        .and_then(|e| e.key)
}

fn tap(rt: &mut Runtime<Host>, key: &str) {
    let [x, y, w, h] = live(rt, key).unwrap_or_else(|| panic!("no {key}")).rect;
    let (x, y) = (x + w / 2.0, y + h / 2.0);
    rt.pointer_down(x, y);
    step(rt);
    rt.pointer_up(x, y);
    step(rt);
}

fn secondary(rt: &mut Runtime<Host>, key: &str) {
    let [x, y, w, h] = live(rt, key).unwrap_or_else(|| panic!("no {key}")).rect;
    let (x, y) = (x + w / 2.0, y + h / 2.0);
    rt.secondary_down(x, y);
    step(rt);
    rt.secondary_up(x, y);
    step(rt);
}

fn model() -> MenuModel {
    MenuModel::new()
        .header_line("Notes.md")
        .header_line("~/Documents")
        .section(Section::new([
            Item::new("open", "Open").shortcut("Enter"),
            Item::new("with", "Open With…")
                .enabled(false)
                .description("Looking for compatible applications…"),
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

/// The opener has the keyboard, then the menu opens over entry 4.
fn opened() -> Runtime<Host> {
    let mut rt = runtime();
    key(&mut rt, Key::Tab);
    assert_eq!(focused(&rt).as_deref(), Some("opener"));
    rt.update(|s, _| {
        s.menu.open(
            MenuTarget::Entry(EntryId::new(4)),
            Point::new(120.0, 60.0),
            model(),
        )
    });
    step(&mut rt);
    rt
}

// --- The model ---

#[test]
fn item_at_counts_visible_items_across_sections_and_into_submenus() {
    let m = model();
    let label = |p: &[usize]| m.item_at(p).map(|i| i.label.as_str());
    assert_eq!(label(&[0]), Some("Open"));
    assert_eq!(
        label(&[2]),
        Some("Send to"),
        "the empty section counts nothing"
    );
    assert_eq!(label(&[2, 1]), Some("Mail"));
    assert_eq!(label(&[5]), Some("Permanently delete"));
    assert_eq!(label(&[6]), None);
    assert_eq!(label(&[0, 0]), None, "Open has no submenu");
}

#[test]
fn an_empty_section_draws_no_separator_or_label() {
    let rt = opened();
    let separators: Vec<String> = rt
        .elements()
        .into_iter()
        .filter(|e| !e.exiting && e.path.contains("m-menu"))
        .filter_map(|e| e.key.filter(|k| k.starts_with("m-sep-")))
        .collect();
    assert_eq!(
        separators,
        ["m-sep-header", "m-sep-section-send", "m-sep-section-Remove"],
        "after the header, then between the three non-empty sections"
    );
}

// --- State ---

#[test]
fn a_model_update_keeps_a_submenu_that_is_still_there() {
    let mut st = ContextMenuState::new();
    st.open(MenuTarget::Background, Point::default(), model());
    assert!(st.open_submenu(&[2]));
    assert!(!st.open_submenu(&[0]), "Open has no submenu");
    st.update_model(model());
    assert_eq!(st.submenu(), [2]);
    st.update_model(MenuModel::new().section(Section::new([Item::new("a", "A")])));
    assert!(st.submenu().is_empty(), "the submenu's row went");
    assert_eq!(st.close(), Some(MenuTarget::Background));
    assert!(!st.is_open());
}

// --- Opening, focus and choosing ---

#[test]
fn the_menu_opens_with_the_keyboard_on_its_first_action_and_is_named() {
    // browser/context-menu: "A menu opens with keyboard focus on its first visible action".
    let rt = opened();
    assert_eq!(focused(&rt).as_deref(), Some("m-item-open"));
    let surface = live(&rt, "m-menu").expect("the menu");
    assert_eq!(
        (surface.role, surface.label.as_deref()),
        ("menu", Some("Notes.md"))
    );
    assert!(
        !live(&rt, "m-item-with").unwrap().focusable,
        "Open With… is insensitive"
    );
}

/// The accessible description of the node keyed `key`, from the tree assistive technology reads.
fn description(rt: &Runtime<Host>, key: &str) -> Option<String> {
    let mut stack = vec![rt.accessibility_json()];
    while let Some(node) = stack.pop() {
        if node["key"] == key {
            return node["description"].as_str().map(str::to_owned);
        }
        if let Some(children) = node["children"].as_array() {
            stack.extend(children.iter().cloned());
        }
    }
    None
}

#[test]
fn a_long_header_line_is_shortened_in_the_middle_and_heard_whole() {
    let name = format!("{}.md", "Quarterly report ".repeat(7));
    let mut rt = opened();
    rt.update(|s, _| {
        s.menu.open(
            MenuTarget::Entry(EntryId::new(4)),
            Point::new(120.0, 60.0),
            model_with_header(&name),
        )
    });
    step(&mut rt);
    let shown: Vec<String> = rt
        .elements()
        .into_iter()
        .filter(|e| !e.exiting && e.path.contains("m-menu"))
        .filter_map(|e| e.text)
        .collect();
    assert!(!shown.contains(&name), "the name is not drawn whole");
    let cut = shown
        .iter()
        .find(|t| t.contains('…'))
        .unwrap_or_else(|| panic!("a shortened header line in {shown:?}"));
    assert_eq!(cut.chars().count(), 30, "GTK's 30 characters: {cut}");
    let (head, tail) = cut.split_once('…').unwrap();
    assert!(
        name.starts_with(head) && name.ends_with(tail),
        "cut in the middle, keeping the extension: {cut}"
    );
    assert!(
        shown.iter().any(|t| t == "~/Documents"),
        "a short line stays"
    );
    assert_eq!(
        description(&rt, "m-menu"),
        Some(format!("{name}\n~/Documents"))
    );
}

#[test]
fn a_header_drawn_whole_adds_no_description() {
    let rt = opened();
    assert_eq!(description(&rt, "m-menu"), None);
}

fn model_with_header(first: &str) -> MenuModel {
    let mut m = model();
    m.header[0] = first.to_owned();
    m
}

#[test]
fn up_and_down_skip_insensitive_rows_and_wrap_home_and_end_jump() {
    let mut rt = opened();
    key(&mut rt, Key::Down);
    assert_eq!(
        focused(&rt).as_deref(),
        Some("m-item-send"),
        "past Open With…"
    );
    key(&mut rt, Key::End);
    assert_eq!(focused(&rt).as_deref(), Some("m-item-delete"));
    key(&mut rt, Key::Down);
    assert_eq!(
        focused(&rt).as_deref(),
        Some("m-item-open"),
        "wraps to the top"
    );
    key(&mut rt, Key::Up);
    assert_eq!(
        focused(&rt).as_deref(),
        Some("m-item-delete"),
        "wraps to the bottom"
    );
    key(&mut rt, Key::Home);
    assert_eq!(focused(&rt).as_deref(), Some("m-item-open"));
}

#[test]
fn enter_and_space_run_the_focused_action_close_the_menu_and_return_focus() {
    // browser/context-menu: "Enter or Space activates the focused action and closes the menu."
    for activate in [Key::Enter, Key::Text(" ".into())] {
        let mut rt = opened();
        key(&mut rt, Key::End);
        key(&mut rt, activate);
        assert_eq!(rt.state.heard, ["delete Some(4)"]);
        assert!(!rt.state.menu.is_open());
        assert_eq!(rt.state.dismissed, 0, "a choice isn't a dismissal");
        assert_eq!(focused(&rt).as_deref(), Some("opener"));
    }
}

#[test]
fn escape_closes_the_menu_and_returns_focus_to_what_opened_it() {
    let mut rt = opened();
    key(&mut rt, Key::Down);
    key(&mut rt, Key::Escape);
    assert!(!rt.state.menu.is_open());
    assert_eq!((rt.state.dismissed, rt.state.heard.len()), (1, 0));
    assert_eq!(focused(&rt).as_deref(), Some("opener"));
}

#[test]
fn ctrl_a_leaves_the_menu_open() {
    // browser/context-menu: "Ctrl+A while a menu is open leaves the menu open."
    let mut rt = opened();
    press(
        &mut rt,
        Key::Command('a'),
        Mods {
            cmd: true,
            ctrl: true,
            ..Mods::default()
        },
    );
    assert!(rt.state.menu.is_open());
    assert_eq!(focused(&rt).as_deref(), Some("m-item-open"));
    assert!(
        !rt.state.selected_all,
        "the window's Select All didn't run under the menu"
    );
}

#[test]
fn a_press_outside_dismisses_the_menu() {
    let mut rt = opened();
    rt.pointer_down(W - 10.0, H - 10.0);
    step(&mut rt);
    rt.pointer_up(W - 10.0, H - 10.0);
    step(&mut rt);
    assert!(!rt.state.menu.is_open());
    assert_eq!(rt.state.dismissed, 1);
}

#[test]
fn a_click_on_a_row_runs_it() {
    let mut rt = opened();
    tap(&mut rt, "m-item-copy");
    assert_eq!(rt.state.heard, ["copy Some(4)"]);
}

#[test]
fn a_release_without_a_press_on_a_row_runs_nothing() {
    let mut rt = opened();
    let [x, y, w, h] = live(&rt, "m-item-copy").unwrap().rect;
    rt.pointer_up(x + w / 2.0, y + h / 2.0);
    step(&mut rt);
    let [sx, sy, sw, sh] = live(&rt, "m-item-send").unwrap().rect;
    rt.secondary_down(sx + sw / 2.0, sy + sh / 2.0);
    step(&mut rt);
    rt.pointer_move(x + w / 2.0, y + h / 2.0);
    step(&mut rt);
    rt.secondary_up(x + w / 2.0, y + h / 2.0);
    step(&mut rt);
    assert!(rt.state.heard.is_empty());
    assert!(rt.state.menu.is_open());
    // "After that, a full click on a menu row runs it."
    tap(&mut rt, "m-item-copy");
    assert_eq!(rt.state.heard, ["copy Some(4)"]);
}

// --- Submenus ---

#[test]
fn right_opens_a_submenu_with_its_first_action_focused_and_left_returns_to_its_row() {
    for open in [Key::Right, Key::Enter, Key::Text(" ".into())] {
        let mut rt = opened();
        key(&mut rt, Key::Down);
        assert_eq!(focused(&rt).as_deref(), Some("m-item-send"));
        assert_eq!(live(&rt, "m-item-send").unwrap().expanded, Some(false));
        key(&mut rt, open.clone());
        assert_eq!(rt.state.menu.submenu(), [2], "{open:?}");
        assert_eq!(live(&rt, "m-item-send").unwrap().expanded, Some(true));
        assert_eq!(
            focused(&rt).as_deref(),
            Some("m-item-send-sub-item-desktop"),
            "{open:?}"
        );
        key(&mut rt, Key::Down);
        assert_eq!(focused(&rt).as_deref(), Some("m-item-send-sub-item-mail"));
        key(&mut rt, Key::Left);
        assert!(rt.state.menu.submenu().is_empty());
        assert!(rt.state.menu.is_open(), "only the submenu closed");
        assert_eq!(focused(&rt).as_deref(), Some("m-item-send"));
        key(&mut rt, Key::Down);
        assert_eq!(
            focused(&rt).as_deref(),
            Some("m-item-copy"),
            "Down moves in the parent"
        );
    }
}

#[test]
fn enter_in_a_submenu_runs_its_action_and_escape_closes_the_whole_menu() {
    let mut rt = opened();
    key(&mut rt, Key::Down);
    key(&mut rt, Key::Right);
    key(&mut rt, Key::Down);
    key(&mut rt, Key::Enter);
    assert_eq!(rt.state.heard, ["mail Some(4)"]);
    assert!(!rt.state.menu.is_open());
    assert_eq!(focused(&rt).as_deref(), Some("opener"));

    let mut rt = opened();
    key(&mut rt, Key::Down);
    key(&mut rt, Key::Right);
    key(&mut rt, Key::Escape);
    assert!(!rt.state.menu.is_open());
    assert_eq!(rt.state.dismissed, 1);
    assert_eq!(focused(&rt).as_deref(), Some("opener"));
}

#[test]
fn a_click_opens_a_submenu_and_leaves_the_parents_rows_clickable() {
    let mut rt = opened();
    tap(&mut rt, "m-item-send");
    assert_eq!(rt.state.menu.submenu(), [2]);
    assert!(live(&rt, "m-item-send-sub-item-desktop").is_some());
    tap(&mut rt, "m-item-copy");
    assert_eq!(
        rt.state.heard,
        ["copy Some(4)"],
        "the parent's Copy still runs"
    );

    let mut rt = opened();
    tap(&mut rt, "m-item-send");
    tap(&mut rt, "m-item-send-sub-item-desktop");
    assert_eq!(rt.state.heard, ["desktop Some(4)"]);
}

#[test]
fn layer_order_is_runekits() {
    let mut rt = opened();
    key(&mut rt, Key::Down);
    key(&mut rt, Key::Right);
    let look = Look::fallback(false);
    let top = live(&rt, "m-menu").unwrap();
    let sub = live(&rt, "m-item-send-sub-menu").unwrap();
    assert_eq!(top.label.as_deref(), Some("Notes.md"));
    assert_eq!(
        sub.label.as_deref(),
        Some("Send to"),
        "a submenu takes its row's name"
    );
    assert_eq!((top.radius, sub.radius), (look.round(9.0), look.round(9.0)));
}

// --- The keyboard anchor ---

fn listing(n: u64) -> ListSource {
    ListSource::new(
        (1..=n)
            .map(|i| ListEntry::new(EntryId::new(i), format!("e{i}"), EntryKind::File, ""))
            .collect(),
    )
}

#[test]
fn the_keyboard_anchor_is_the_selected_cursors_edge_else_the_panes_centre() {
    let src = listing(20);
    let rows = UniformRows::new(20, 30.0, 300.0);
    let visible = Rect::new(0.0, 0.0, 300.0, 200.0);
    let window = Point::new(50.0, 100.0);
    let mut sel = Selection::new();
    let anchor = |sel: &Selection, edge| keyboard_anchor(&src, sel, &rows, visible, window, edge);

    let a = anchor(&sel, AnchorEdge::Right);
    assert_eq!(
        (a.target, a.at, a.reveal),
        (None, Point::new(200.0, 200.0), None)
    );

    sel.select_only(&src, 2);
    let a = anchor(&sel, AnchorEdge::Right);
    assert_eq!(a.target, Some(EntryId::new(3)));
    assert_eq!(
        a.at,
        Point::new(350.0, 175.0),
        "right edge, centred on row 2"
    );
    let a = anchor(&sel, AnchorEdge::Center);
    assert_eq!(a.at, Point::new(200.0, 175.0));

    // The cursor moved on, off the selection: the background menu.
    sel.move_cursor(&src, 5, AnchorRule::Keep);
    assert_eq!(anchor(&sel, AnchorEdge::Right).target, None);
}

#[test]
fn a_cursor_out_of_view_is_revealed_and_the_menu_opens_where_it_lands() {
    let src = listing(100);
    let rows = UniformRows::new(100, 30.0, 300.0);
    let visible = Rect::new(0.0, 600.0, 300.0, 200.0);
    let window = Point::new(0.0, 0.0);
    let mut sel = Selection::new();
    sel.select_only(&src, 50);
    let a = keyboard_anchor(&src, &sel, &rows, visible, window, AnchorEdge::Center);
    assert_eq!(a.reveal, Some(50));
    assert_eq!(a.at.y, 200.0 - 15.0, "at the bottom edge it scrolls to");
    sel.select_only(&src, 2);
    let a = keyboard_anchor(&src, &sel, &rows, visible, window, AnchorEdge::Center);
    assert_eq!((a.reveal, a.at.y), (Some(2), 15.0), "at the top edge");
}

#[test]
fn menu_and_shift_f10_open_with_or_without_super_and_other_chords_open_nothing() {
    let ev = |key, m: Mods| KeyEvent { key, mods: m };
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
    let alt = Mods { alt: true, ..none };
    let f10 = Key::Function(10);
    let menu = Key::ContextMenu;
    for (k, m, want) in [
        (menu.clone(), none, Some(true)),
        (menu.clone(), logo, Some(true)),
        (f10.clone(), shift, Some(true)),
        (
            f10.clone(),
            Mods {
                logo: true,
                ..shift
            },
            Some(true),
        ),
        (menu.clone(), shift, Some(false)),
        (menu.clone(), ctrl, Some(false)),
        (menu.clone(), alt, Some(false)),
        (
            f10.clone(),
            Mods {
                ctrl: true,
                cmd: true,
                ..shift
            },
            Some(false),
        ),
        (f10.clone(), none, None),
        (Key::Enter, none, None),
    ] {
        assert_eq!(menu_chord(&ev(k.clone(), m)), want, "{k:?} {m:?}");
    }
}

// --- The text-field menu ---

fn with_clipboard(text: Option<&str>) -> (Runtime<Host>, MemoryClipboard) {
    let mut rt = runtime();
    let m = rune::clipboard::memory();
    if let Some(t) = text {
        m.set_text(t);
    }
    rt.use_clipboard(&m);
    (rt, m)
}

fn enabled(rt: &Runtime<Host>) -> Vec<(String, bool)> {
    let mut rows: Vec<ElementInfo> = rt
        .elements()
        .into_iter()
        .filter(|e| !e.exiting && e.role == "menuitem" && e.path.contains("f-menu"))
        .collect();
    rows.sort_by(|a, b| a.rect[1].total_cmp(&b.rect[1]));
    rows.into_iter()
        .map(|e| (e.label.unwrap_or_default(), e.focusable))
        .collect()
}

fn names(v: &[(&str, bool)]) -> Vec<(String, bool)> {
    v.iter().map(|(n, b)| (n.to_string(), *b)).collect()
}

#[test]
fn a_right_click_on_a_field_opens_the_text_menu_with_nothing_selected() {
    let (mut rt, _) = with_clipboard(Some("pasted"));
    secondary(&mut rt, "field");
    assert_eq!(rt.state.fields.field(), Some(0));
    assert_eq!(rt.state.fields.clipboard(), Clipboard::Text);
    let surface = live(&rt, "f-menu").expect("the field menu");
    assert_eq!(surface.label.as_deref(), Some("Text editing"));
    assert_eq!(surface.radius, rt.state.look.round(9.0));
    assert_eq!(
        enabled(&rt),
        names(&[
            ("Cut", false),
            ("Copy", false),
            ("Paste", true),
            ("Delete", false),
            ("Select All", true),
        ])
    );
}

#[test]
fn menu_and_shift_f10_in_a_focused_field_open_its_text_menu() {
    for (k, m) in [
        (Key::ContextMenu, Mods::default()),
        (
            Key::Function(10),
            Mods {
                shift: true,
                ..Mods::default()
            },
        ),
    ] {
        let (mut rt, _) = with_clipboard(Some("x"));
        rt.update(|s, _| s.edit.focused = true);
        step(&mut rt);
        assert_eq!(focused(&rt).as_deref(), Some("field"));
        press(&mut rt, k, m);
        assert_eq!(rt.state.fields.field(), Some(0));
        // Nothing is selected, so Cut and Copy are insensitive: Paste is the first action.
        assert_eq!(
            focused(&rt).as_deref(),
            Some("f-item-paste"),
            "the menu has the keyboard"
        );
    }
}

#[test]
fn select_all_then_copy_and_cut_write_the_clipboard_and_the_keyboard_returns() {
    let (mut rt, m) = with_clipboard(None);
    rt.update(|s, _| s.edit.focused = true);
    step(&mut rt);
    secondary(&mut rt, "field");
    tap(&mut rt, "f-item-select-all");
    assert_eq!(rt.state.edit.range(), (0, 11));
    assert_eq!(focused(&rt).as_deref(), Some("field"), "back on the field");
    assert_eq!(rt.state.closed, 1);

    secondary(&mut rt, "field");
    assert_eq!(
        rt.state.edit.range(),
        (0, 11),
        "the menu keeps the selection"
    );
    tap(&mut rt, "f-item-copy");
    assert_eq!(m.text().as_deref().map(String::as_str), Some("hello world"));
    assert_eq!(rt.state.changed, 0, "a copy changes nothing");

    secondary(&mut rt, "field");
    tap(&mut rt, "f-item-cut");
    assert_eq!(rt.state.edit.text, "");
    assert_eq!(rt.state.changed, 1);
}

#[test]
fn paste_pastes_the_clipboards_text_on_one_line() {
    let (mut rt, _) = with_clipboard(Some("two\nlines\t!"));
    rt.update(|s, _| {
        s.edit.focused = true;
        s.edit.set_selection(0, 5);
    });
    step(&mut rt);
    secondary(&mut rt, "field");
    tap(&mut rt, "f-item-paste");
    step(&mut rt);
    assert_eq!(rt.state.edit.text, "twolines! world");
    assert_eq!(rt.state.changed, 1);
}

#[test]
fn paste_is_insensitive_once_the_clipboard_reads_empty() {
    let (mut rt, _) = with_clipboard(None);
    secondary(&mut rt, "field");
    assert_eq!(rt.state.fields.clipboard(), Clipboard::Empty);
    assert_eq!(enabled(&rt)[2], ("Paste".to_owned(), false));
}

#[test]
fn delete_removes_the_selection_and_a_secure_fields_text_is_never_copied() {
    let (mut rt, _) = with_clipboard(Some("x"));
    rt.update(|s, _| s.edit.set_selection(0, 6));
    step(&mut rt);
    secondary(&mut rt, "field");
    tap(&mut rt, "f-item-delete");
    assert_eq!(rt.state.edit.text, "world");

    rt.update(|s, _| s.secret.set_selection(0, 7));
    step(&mut rt);
    secondary(&mut rt, "secret");
    assert_eq!(
        enabled(&rt),
        names(&[
            ("Cut", false),
            ("Copy", false),
            ("Paste", true),
            ("Delete", true),
            ("Select All", true),
        ])
    );
}

#[test]
fn undo_and_redo_show_only_when_asked_and_follow_the_history() {
    let (mut rt, _) = with_clipboard(Some("x"));
    rt.update(|s, _| {
        s.undo = true;
        s.edit.set_selection(0, 6);
    });
    step(&mut rt);
    secondary(&mut rt, "field");
    assert_eq!(
        enabled(&rt)[..2],
        names(&[("Undo", false), ("Redo", false)])
    );
    tap(&mut rt, "f-item-delete");
    assert_eq!(rt.state.edit.text, "world");
    secondary(&mut rt, "field");
    assert_eq!(enabled(&rt)[..2], names(&[("Undo", true), ("Redo", false)]));
    tap(&mut rt, "f-item-undo");
    assert_eq!(rt.state.edit.text, "hello world");
    secondary(&mut rt, "field");
    assert_eq!(enabled(&rt)[..2], names(&[("Undo", false), ("Redo", true)]));
    tap(&mut rt, "f-item-redo");
    assert_eq!(rt.state.edit.text, "world");
}

#[test]
fn escape_closes_the_field_menu_and_gives_the_field_the_keyboard_back() {
    let (mut rt, _) = with_clipboard(Some("x"));
    rt.update(|s, _| s.edit.focused = true);
    step(&mut rt);
    secondary(&mut rt, "field");
    key(&mut rt, Key::Escape);
    assert!(!rt.state.fields.is_open());
    assert_eq!(rt.state.closed, 1);
    assert_eq!(focused(&rt).as_deref(), Some("field"));
}

#[test]
fn a_menu_whose_field_went_closes_on_the_hosts_poll_and_stays_closed() {
    let (mut rt, _) = with_clipboard(Some("x"));
    secondary(&mut rt, "field");
    assert!(rt.state.fields.is_open());
    rt.update(|s, _| s.gone = true);
    step(&mut rt);
    assert!(!rt.state.fields.is_open(), "the menu closed with its field");
    assert_eq!(rt.state.closed, 1, "on_close heard it: C5's menu_closed");
    // The same field again (the next rename with the same `F`): no stale menu comes back.
    rt.update(|s, _| s.gone = false);
    step(&mut rt);
    assert!(live(&rt, "f-menu").is_none());
}

#[test]
fn a_menu_for_a_field_that_isnt_there_doesnt_open() {
    let (mut rt, _) = with_clipboard(Some("x"));
    rt.update(|s, tx| fields(s).open(s, 7, Point::new(10.0, 10.0), tx));
    step(&mut rt);
    assert!(!rt.state.fields.is_open());
    assert_eq!(rt.state.closed, 0, "nothing opened, so nothing closed");
}

#[test]
fn with_a_keyboard_opened_submenu_a_parent_row_still_runs_on_a_click() {
    let mut rt = opened();
    key(&mut rt, Key::Down);
    key(&mut rt, Key::Right);
    assert_eq!(
        focused(&rt).as_deref(),
        Some("m-item-send-sub-item-desktop")
    );
    tap(&mut rt, "m-item-copy");
    assert_eq!(rt.state.heard, ["copy Some(4)"], "the parent's Copy runs");
    assert!(!rt.state.menu.is_open());
}

#[test]
fn with_a_keyboard_opened_submenu_a_press_outside_both_closes_the_whole_menu() {
    let mut rt = opened();
    key(&mut rt, Key::Down);
    key(&mut rt, Key::Right);
    rt.pointer_down(W - 10.0, H - 10.0);
    step(&mut rt);
    rt.pointer_up(W - 10.0, H - 10.0);
    step(&mut rt);
    assert!(!rt.state.menu.is_open(), "the whole menu closed");
    assert_eq!(rt.state.dismissed, 1);
}

#[test]
fn an_empty_fields_menu_has_select_all_insensitive() {
    let (mut rt, _) = with_clipboard(None);
    rt.update(|s, _| s.edit = TextEdit::new(""));
    step(&mut rt);
    secondary(&mut rt, "field");
    assert_eq!(enabled(&rt)[4], ("Select All".to_owned(), false));
}

#[test]
fn paste_into_a_field_rune_never_edited_keeps_one_line() {
    let (mut rt, _) = with_clipboard(Some("two\nlines"));
    secondary(&mut rt, "field");
    tap(&mut rt, "f-item-paste");
    step(&mut rt);
    assert_eq!(rt.state.edit.text, "hello worldtwolines");
}

#[test]
fn a_held_menu_key_opens_one_menu() {
    use crate::collection::element::{Ctx, Effect, KeyController, KeyInput};
    let src = listing(5);
    let rows = UniformRows::new(5, 30.0, 300.0);
    let mut sel = Selection::new();
    sel.select_only(&src, 1);
    let mut keys = MenuKeys::alone(AnchorEdge::Center);
    let ev = KeyEvent {
        key: Key::ContextMenu,
        mods: Mods::default(),
    };
    let asks = |repeat: bool, keys: &mut MenuKeys, sel: &mut Selection| {
        let mut input = KeyInput::new(&ev);
        input.repeat = repeat;
        let mut cx = Ctx::new(&src, &rows, Rect::new(0.0, 0.0, 300.0, 150.0), 0.0, sel);
        keys.key(&input, &mut cx);
        cx.effects()
            .iter()
            .filter(|e| matches!(e, Effect::Intent(_)))
            .count()
    };
    assert_eq!(asks(false, &mut keys, &mut sel), 1);
    assert_eq!(
        asks(true, &mut keys, &mut sel),
        0,
        "a repeat asks for nothing"
    );
}

#[test]
fn a_paste_lands_only_in_the_edit_it_was_asked_for() {
    // The field changed (a new rename in the same slot, say) while the clipboard read was out.
    let (mut rt, _) = with_clipboard(Some("pasted"));
    secondary(&mut rt, "field");
    let [x, y, w, h] = live(&rt, "f-item-paste").unwrap().rect;
    rt.pointer_down(x + w / 2.0, y + h / 2.0);
    rt.frame(1.0 / 60.0);
    rt.pointer_up(x + w / 2.0, y + h / 2.0);
    rt.frame(1.0 / 60.0);
    rt.update(|s, _| s.edit = TextEdit::new("another name"));
    step(&mut rt);
    assert_eq!(rt.state.edit.text, "another name");
}

#[test]
fn chords_in_a_field_follow_runes_rule_shift_menu_opens_super_menu_doesnt() {
    for (mods, opens) in [
        (
            Mods {
                shift: true,
                ..Mods::default()
            },
            true,
        ),
        (
            Mods {
                logo: true,
                ..Mods::default()
            },
            false,
        ),
        (
            Mods {
                ctrl: true,
                cmd: true,
                ..Mods::default()
            },
            false,
        ),
    ] {
        let (mut rt, _) = with_clipboard(Some("x"));
        rt.update(|s, _| s.edit.focused = true);
        step(&mut rt);
        press(&mut rt, Key::ContextMenu, mods);
        assert_eq!(rt.state.fields.is_open(), opens, "{mods:?}");
    }
}

#[test]
fn the_collections_menu_chords_that_open_nothing_stop_at_menu_keys() {
    use crate::collection::element::{Ctx, Flow, KeyController, KeyInput};
    let src = listing(5);
    let rows = UniformRows::new(5, 30.0, 300.0);
    let mut sel = Selection::new();
    sel.select_only(&src, 1);
    let mut keys = MenuKeys::alone(AnchorEdge::Center);
    for (key, mods) in [
        (
            Key::ContextMenu,
            Mods {
                shift: true,
                ..Mods::default()
            },
        ),
        (
            Key::ContextMenu,
            Mods {
                ctrl: true,
                cmd: true,
                ..Mods::default()
            },
        ),
        (
            Key::Function(10),
            Mods {
                shift: true,
                ctrl: true,
                cmd: true,
                ..Mods::default()
            },
        ),
    ] {
        let ev = KeyEvent {
            key: key.clone(),
            mods,
        };
        let input = KeyInput::new(&ev);
        let mut cx = Ctx::new(
            &src,
            &rows,
            Rect::new(0.0, 0.0, 300.0, 150.0),
            0.0,
            &mut sel,
        );
        assert_eq!(keys.key(&input, &mut cx), Flow::Handled, "{key:?} {mods:?}");
        assert!(cx.effects().is_empty(), "and opens nothing");
    }
}

#[test]
fn a_model_update_that_replaces_a_row_in_place_keeps_the_keyboard_on_its_action() {
    let mut rt = opened();
    key(&mut rt, Key::Down);
    assert_eq!(focused(&rt).as_deref(), Some("m-item-send"));
    rt.update(|s, _| {
        let mut m = model();
        m.sections[0].items[1] = Item::new("with", "Open With…");
        s.menu.update_model(m);
    });
    step(&mut rt);
    let row = live(&rt, "m-item-send").unwrap();
    assert_eq!((row.focused, row.label.as_deref()), (true, Some("Send to")));
    assert!(
        live(&rt, "m-item-with").unwrap().focusable,
        "Open With… is sensitive now"
    );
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

fn opened_with(m: MenuModel) -> Runtime<Host> {
    let mut rt = runtime();
    key(&mut rt, Key::Tab);
    rt.update(|s, _| {
        s.menu.open(
            MenuTarget::Entry(EntryId::new(4)),
            Point::new(60.0, 40.0),
            m,
        )
    });
    step(&mut rt);
    rt
}

#[test]
fn right_on_a_submenu_with_no_sensitive_row_opens_it_and_keeps_the_keyboard_on_its_row() {
    let mut rt = opened_with(nested(false));
    key(&mut rt, Key::Down);
    key(&mut rt, Key::Right);
    key(&mut rt, Key::Down);
    assert_eq!(
        focused(&rt).as_deref(),
        Some("m-item-send-sub-item-more"),
        "on More"
    );
    key(&mut rt, Key::Right);
    assert_eq!(
        rt.state.menu.submenu(),
        [1, 1],
        "More's rows show, insensitive"
    );
    assert_eq!(
        focused(&rt).as_deref(),
        Some("m-item-send-sub-item-more"),
        "the keyboard stays on More"
    );
    key(&mut rt, Key::Down);
    assert_eq!(
        focused(&rt).as_deref(),
        Some("m-item-send-sub-item-mail"),
        "and moves on to Mail"
    );
}

#[test]
fn right_on_a_nested_submenu_with_sensitive_rows_moves_into_it() {
    let mut rt = opened_with(nested(true));
    key(&mut rt, Key::Down);
    key(&mut rt, Key::Right);
    key(&mut rt, Key::Down);
    key(&mut rt, Key::Right);
    assert_eq!(
        focused(&rt).as_deref(),
        Some("m-item-send-sub-item-more-sub-item-x")
    );
    key(&mut rt, Key::Left);
    assert_eq!(focused(&rt).as_deref(), Some("m-item-send-sub-item-more"));
    assert_eq!(rt.state.menu.submenu(), [1]);
}

#[test]
fn tab_inside_a_keyboard_opened_submenu_moves_as_down() {
    // The Tab the keys sent to enter the submenu is Rune's; the next is the menu's Down again.
    let mut rt = opened_with(nested(true));
    key(&mut rt, Key::Down);
    key(&mut rt, Key::Right);
    assert_eq!(
        focused(&rt).as_deref(),
        Some("m-item-send-sub-item-desktop")
    );
    key(&mut rt, Key::Tab);
    assert_eq!(focused(&rt).as_deref(), Some("m-item-send-sub-item-more"));
    key(&mut rt, Key::Tab);
    assert_eq!(focused(&rt).as_deref(), Some("m-item-send-sub-item-mail"));
}

#[test]
fn ctrl_tab_and_modified_arrows_leave_the_menu_alone() {
    let ctrl = Mods {
        ctrl: true,
        cmd: true,
        ..Mods::default()
    };
    let shift = Mods {
        shift: true,
        ..Mods::default()
    };
    let mut rt = opened_with(nested(true));
    press(&mut rt, Key::Tab, ctrl);
    assert_eq!(
        focused(&rt).as_deref(),
        Some("m-item-open"),
        "Ctrl+Tab isn't a Down"
    );
    key(&mut rt, Key::Down);
    press(&mut rt, Key::Right, shift);
    press(&mut rt, Key::Enter, ctrl);
    assert!(
        rt.state.menu.submenu().is_empty(),
        "Shift+Right and Ctrl+Enter open nothing"
    );
    assert_eq!(focused(&rt).as_deref(), Some("m-item-send"));
}

#[test]
fn a_hosts_own_paste_gets_the_text_instead_of_the_field() {
    let (mut rt, _) = with_clipboard(Some("pasted"));
    rt.update(|s, _| s.own_paste = Some(Vec::new()));
    step(&mut rt);
    secondary(&mut rt, "field");
    tap(&mut rt, "f-item-paste");
    step(&mut rt);
    assert_eq!(
        rt.state.own_paste.as_deref(),
        Some(&["pasted".to_owned()][..])
    );
    assert_eq!(
        rt.state.edit.text, "hello world",
        "the field itself is untouched"
    );
    assert_eq!(rt.state.changed, 0, "on_change is the host's to call");
}

#[test]
fn a_read_only_fields_menu_only_copies_and_selects() {
    let (mut rt, _) = with_clipboard(Some("x"));
    rt.update(|s, _| {
        s.read_only = true;
        s.edit.set_selection(0, 5);
    });
    step(&mut rt);
    secondary(&mut rt, "field");
    assert_eq!(
        enabled(&rt),
        names(&[
            ("Cut", false),
            ("Copy", true),
            ("Paste", false),
            ("Delete", false),
            ("Select All", true),
        ])
    );
}

#[test]
fn a_clipboard_read_for_an_earlier_menu_is_dropped() {
    let (mut rt, _) = with_clipboard(None);
    rt.update(|s, tx| {
        fields(s).open(s, 0, Point::new(10.0, 10.0), tx);
        s.fields.open(1, Point::new(10.0, 40.0));
    });
    step(&mut rt);
    assert_eq!(rt.state.fields.field(), Some(1));
    assert_eq!(rt.state.fields.clipboard(), Clipboard::Unknown);
}

#[test]
fn a_right_click_outside_an_open_menu_dismisses_it() {
    let mut rt = opened();
    rt.secondary_down(W - 10.0, H - 10.0);
    step(&mut rt);
    rt.secondary_up(W - 10.0, H - 10.0);
    step(&mut rt);
    assert!(!rt.state.menu.is_open());
    assert_eq!(rt.state.dismissed, 1);
}

#[test]
fn a_checked_row_takes_the_menus_first_focus() {
    let m = MenuModel::new().section(Section::new([
        Item::new("a", "Name").checked(false),
        Item::new("b", "Size").checked(true),
        Item::new("c", "Date").checked(false),
    ]));
    let rt = opened_with(m);
    assert_eq!(focused(&rt).as_deref(), Some("m-item-b"));
}

fn scroll_y(rt: &Runtime<Host>, key: &str) -> f64 {
    let mut stack = vec![rt.accessibility_json()];
    while let Some(node) = stack.pop() {
        if node["key"] == key
            && let Some(arr) = node["scroll"].as_array()
            && let Some(y) = arr.get(1).and_then(|v| v.as_f64())
        {
            return y;
        }
        if let Some(children) = node["children"].as_array() {
            stack.extend(children.iter().cloned());
        }
    }
    0.0
}

#[test]
fn a_scrolling_menu_shows_its_c24_scrollbar_and_scrolls_on_trough_press() {
    let items: Vec<Item> = (0..24)
        .map(|i| Item::new(format!("act-{i}"), format!("Action {i}")).shortcut("Ctrl+K"))
        .collect();
    let mut rt = opened_with(MenuModel::new().section(Section::new(items)));
    let bar = live(&rt, "m-scrollbar").expect("C24 scrollbar mounted");
    assert!(
        bar.opacity > 0.5,
        "overflowing menu shows its C24 scrollbar: opacity={}",
        bar.opacity
    );
    let scroll_before = scroll_y(&rt, "m-scroll");

    // Press the lower half of the trough to warp-scroll the menu without dismissing it.
    let [x, y, w, h] = bar.rect;
    let (cx, cy) = (x + w / 2.0, y + h * 0.85);
    rt.pointer_move(cx, cy);
    rt.pointer_down(cx, cy);
    step(&mut rt);
    rt.pointer_up(cx, cy);
    step(&mut rt);

    assert!(rt.state.menu.is_open(), "scrollbar press keeps menu open");
    let scroll_after = scroll_y(&rt, "m-scroll");
    assert!(
        scroll_after > scroll_before + 10.0,
        "trough press scrolls viewport: before={scroll_before} after={scroll_after}"
    );
    tap(&mut rt, "m-item-act-23");
    assert!(!rt.state.menu.is_open());
    assert_eq!(rt.state.heard, ["act-23 Some(4)"]);
}

#[test]
fn a_short_menu_keeps_its_c24_scrollbar_hidden() {
    let m = MenuModel::new().section(Section::new([
        Item::new("open", "Open").shortcut("Enter"),
        Item::new("copy", "Copy").shortcut("Ctrl+C"),
    ]));
    let rt = opened_with(m);
    let bar = live(&rt, "m-scrollbar").expect("C24 scrollbar mounted");
    assert_eq!(bar.opacity, 0.0, "non-overflowing menu hides its scrollbar");
}

#[test]
fn items_with_icons_and_danger_invoke_actions_and_keep_clean_accessibility() {
    use strata_kit::icons::IconName;

    let m = MenuModel::new().section(Section::new([
        Item::new("open", "Open")
            .icon(IconName::Open)
            .shortcut("Enter"),
        Item::new("with", "Open With…")
            .icon(IconName::AppWindow)
            .description("Looking for apps…")
            .enabled(false),
        Item::new("delete", "Permanently delete")
            .icon(IconName::CircleX)
            .shortcut("Shift+Delete")
            .danger(true),
    ]));
    let mut rt = opened_with(m);

    // Collect menu-item nodes from the AccessKit tree: icons and the scrim stay hidden.
    let mut items = Vec::new();
    let mut scrim_exposed = false;
    let mut stack = vec![rt.accessibility_json()];
    while let Some(node) = stack.pop() {
        if node["key"] == "m-scrim" {
            scrim_exposed = true;
        }
        if node["role"] == "menu-item" {
            items.push(node.clone());
        }
        if let Some(children) = node["children"].as_array() {
            stack.extend(children.iter().cloned());
        }
    }
    assert!(
        !scrim_exposed,
        "menu scrim must keep role(\"none\") out of the AccessKit tree"
    );
    assert_eq!(items.len(), 3, "three menu-item nodes in a11y tree");
    let by_key = |k: &str| {
        items
            .iter()
            .find(|n| n["key"] == k)
            .unwrap_or_else(|| panic!("missing a11y node {k}"))
    };
    assert_eq!(by_key("m-item-open")["name"], "Open");
    assert_eq!(by_key("m-item-open")["shortcut"], "Enter");
    assert!(
        by_key("m-item-open")["children"]
            .as_array()
            .is_none_or(Vec::is_empty)
    );
    assert_eq!(by_key("m-item-with")["description"], "Looking for apps…");
    assert_eq!(by_key("m-item-delete")["name"], "Permanently delete");
    assert_eq!(by_key("m-item-delete")["shortcut"], "Shift+Delete");

    tap(&mut rt, "m-item-delete");
    assert!(!rt.state.menu.is_open());
    assert_eq!(rt.state.heard, ["delete Some(4)"]);
}

#[test]
fn stale_submenu_scroll_bars_are_drained_on_sibling_switch_and_model_truncation() {
    let sub_a = Section::new([Item::submenu(
        "nested",
        "Nested",
        [Section::new([Item::new("leaf", "Leaf")])],
    )]);
    let sub_b = Section::new([Item::new("other", "Other")]);
    let initial = MenuModel::new().section(Section::new([
        Item::submenu("a", "Sub A", [sub_a]),
        Item::submenu("b", "Sub B", [sub_b]),
    ]));
    let mut st = ContextMenuState::new();
    st.open(MenuTarget::Background, Point::default(), initial);
    assert!(st.open_submenu(&[0, 0]));
    let top_bar = st.scroll_bar(0);
    let _sub1_bar = st.scroll_bar(1);
    let _sub2_bar = st.scroll_bar(2);
    assert_eq!(st.scroll_bar_count(), 3);

    assert!(st.open_submenu(&[1]));
    assert_eq!(st.scroll_bar_count(), 1);
    let _sibling_bar = st.scroll_bar(1);
    assert_eq!(st.scroll_bar_count(), 2);

    // Replacing the model without the open submenu truncates `submenu` to 0 and drains its bar.
    st.update_model(MenuModel::new().section(Section::new([Item::new("plain", "Plain")])));
    assert!(st.submenu().is_empty());
    assert_eq!(st.scroll_bar_count(), 1);
    // Top-level bar stays the same instance until the menu closes.
    assert!(st.scroll_bar(0).same_handle(&top_bar));
}

#[test]
fn keeps_text_selection_menu_preserves_selection_and_handles_keys_and_scrim() {
    struct SelectHost {
        look: Look,
        menu: ContextMenuState,
        heard: Vec<String>,
        dismissed: u32,
    }

    fn select_view(s: &SelectHost, _: &mut Cx<SelectHost>) -> El {
        let mut layer = Vec::new();
        let prose = rune::text("selectable preview text")
            .key("prose")
            .font(s.look.kit.ty.body)
            .selectable(true);
        let menu = ContextMenu::new(
            "m",
            |s: &SelectHost| &s.menu,
            |s: &mut SelectHost| &mut s.menu,
        )
        .keeps_text_selection(true)
        .on_intent(|s: &mut SelectHost, intent, _| match intent {
            MenuIntent::Activate { action, .. } => s.heard.push(action.to_string()),
        })
        .on_dismiss(|s: &mut SelectHost, _| s.dismissed += 1)
        .build(s, &s.look, &mut layer);
        rune_kit::root(col().size(W, H).child(prose).child(menu), layer)
    }

    let mut rt = Runtime::new(
        SelectHost {
            look: Look::fallback(false),
            menu: ContextMenuState::new(),
            heard: Vec::new(),
            dismissed: 0,
        },
        select_view,
        (W, H),
        Env::new(false, 1.0),
    );
    rt.frame(0.0);
    rt.frame(1.0 / 60.0);

    let text_model = || {
        MenuModel::new().section(Section::new([
            Item::new("copy", "Copy"),
            Item::new("select-all", "Select All"),
        ]))
    };

    // Select a range inside `prose`, then open the non-modal `keeps_text_selection` menu.
    rt.update(|s, tx| {
        tx.select_text("prose", 0..10);
        s.menu
            .open(MenuTarget::Background, Point::new(40.0, 40.0), text_model());
        tx.focus("m-menu", false);
    });
    for _ in 0..4 {
        rt.frame(1.0 / 60.0);
    }
    assert!(rt.state.menu.is_open());
    assert_eq!(rt.selected_text().as_deref(), Some("selectable"));

    // Escape closes the non-modal menu while keeping the underlying selection intact.
    rt.key(KeyEvent {
        key: Key::Escape,
        mods: Mods::default(),
    });
    for _ in 0..4 {
        rt.frame(1.0 / 60.0);
    }
    assert!(!rt.state.menu.is_open());
    assert_eq!(rt.state.dismissed, 1);
    assert_eq!(rt.selected_text().as_deref(), Some("selectable"));

    // Reopen, then secondary-click outside on the scrim: dismisses while keeping selection.
    rt.update(|s, tx| {
        s.menu
            .open(MenuTarget::Background, Point::new(40.0, 40.0), text_model());
        tx.focus("m-menu", false);
    });
    for _ in 0..4 {
        rt.frame(1.0 / 60.0);
    }
    rt.secondary_down(W - 10.0, H - 10.0);
    for _ in 0..4 {
        rt.frame(1.0 / 60.0);
    }
    rt.secondary_up(W - 10.0, H - 10.0);
    for _ in 0..4 {
        rt.frame(1.0 / 60.0);
    }
    assert!(!rt.state.menu.is_open());
    assert_eq!(rt.state.dismissed, 2);
    assert_eq!(rt.selected_text().as_deref(), Some("selectable"));

    // Reopen, navigate with Down and activate Select All with Enter.
    rt.update(|s, tx| {
        s.menu
            .open(MenuTarget::Background, Point::new(40.0, 40.0), text_model());
        tx.focus("m-menu", false);
    });
    for _ in 0..4 {
        rt.frame(1.0 / 60.0);
    }
    rt.key(KeyEvent {
        key: Key::Down,
        mods: Mods::default(),
    });
    for _ in 0..4 {
        rt.frame(1.0 / 60.0);
    }
    rt.key(KeyEvent {
        key: Key::Down,
        mods: Mods::default(),
    });
    for _ in 0..4 {
        rt.frame(1.0 / 60.0);
    }
    rt.key(KeyEvent {
        key: Key::Enter,
        mods: Mods::default(),
    });
    for _ in 0..4 {
        rt.frame(1.0 / 60.0);
    }
    assert!(!rt.state.menu.is_open());
    assert_eq!(rt.state.heard, ["select-all"]);
}

#[test]
fn keeps_text_selection_menu_traps_f6_shift_escape_and_disabled_page_scroll() {
    use std::{cell::Cell, rc::Rc};

    struct TrapHost {
        look: Look,
        menu: ContextMenuState,
        scroll_y: Rc<Cell<f32>>,
        dismissed: u32,
    }

    fn trap_view(s: &TrapHost, _: &mut Cx<TrapHost>) -> El {
        let mut layer = Vec::new();
        let scroll_y = s.scroll_y.clone();
        let scroller = col()
            .key("bg-scroll")
            .role("main")
            .size(W, H)
            .scroll(rune::ScrollSpec {
                stick_bottom: false,
            })
            .on_scroll_offset(move |pos| scroll_y.set(pos.offset[1]))
            .child(
                col().w_full().h(H * 4.0).child(
                    row()
                        .key("other-control")
                        .role("button")
                        .label("Other")
                        .size(80.0, 30.0)
                        .focusable(true)
                        .on_press(|_: &mut TrapHost| {}),
                ),
            );
        let side = col()
            .key("side-landmark")
            .role("navigation")
            .label("Nav")
            .child(
                row()
                    .key("nav-button")
                    .role("button")
                    .label("Nav")
                    .size(80.0, 30.0)
                    .focusable(true)
                    .on_press(|_: &mut TrapHost| {}),
            );
        let menu = ContextMenu::new("m", |s: &TrapHost| &s.menu, |s: &mut TrapHost| &mut s.menu)
            .keeps_text_selection(true)
            .on_dismiss(|s: &mut TrapHost, _| s.dismissed += 1)
            .build(s, &s.look, &mut layer);
        rune_kit::root(
            col().size(W, H).child(side).child(scroller).child(menu),
            layer,
        )
    }

    let scroll_y = Rc::new(Cell::new(0.0));
    let mut rt = Runtime::new(
        TrapHost {
            look: Look::fallback(false),
            menu: ContextMenuState::new(),
            scroll_y: scroll_y.clone(),
            dismissed: 0,
        },
        trap_view,
        (W, H),
        Env::new(false, 1.0),
    );
    let tick = |rt: &mut Runtime<TrapHost>| {
        for _ in 0..4 {
            rt.frame(1.0 / 60.0);
        }
    };
    rt.frame(0.0);
    tick(&mut rt);

    let enabled_model = MenuModel::new().section(Section::new([Item::new("copy", "Copy")]));
    rt.update(|s, tx| {
        s.menu.open(
            MenuTarget::Background,
            Point::new(40.0, 40.0),
            enabled_model,
        );
        tx.focus("m-menu", false);
    });
    tick(&mut rt);

    let shift = Mods {
        shift: true,
        ..Mods::default()
    };
    for mods in [Mods::default(), shift] {
        rt.key(KeyEvent {
            key: Key::Function(6),
            mods,
        });
        tick(&mut rt);
        let focused_key = rt
            .elements()
            .into_iter()
            .find(|e| e.focused && !e.exiting)
            .and_then(|e| e.key);
        assert_eq!(focused_key.as_deref(), Some("m-item-copy"));
        assert!(rt.state.menu.is_open());
    }

    rt.repeat_key(KeyEvent {
        key: Key::Escape,
        mods: Mods::default(),
    });
    tick(&mut rt);
    assert!(
        rt.state.menu.is_open(),
        "key-repeat Escape must not dismiss"
    );

    rt.key(KeyEvent {
        key: Key::Escape,
        mods: shift,
    });
    tick(&mut rt);
    assert!(!rt.state.menu.is_open(), "Shift+Escape dismisses menu");
    assert_eq!(rt.state.dismissed, 1);

    let disabled_model = MenuModel::new().section(Section::new([
        Item::new("copy", "Copy").enabled(false),
        Item::new("select-all", "Select All").enabled(false),
    ]));
    rt.update(|s, tx| {
        s.menu.open(
            MenuTarget::Background,
            Point::new(40.0, 40.0),
            disabled_model,
        );
        tx.focus("m-menu", false);
    });
    tick(&mut rt);
    for k in [Key::PageDown, Key::End, Key::PageUp, Key::Home] {
        rt.key(KeyEvent {
            key: k,
            mods: Mods::default(),
        });
        tick(&mut rt);
    }
    assert_eq!(
        scroll_y.get(),
        0.0,
        "all-disabled non-modal menu must swallow PageDown/End/PageUp/Home"
    );
    assert!(rt.state.menu.is_open());
}

#[test]
fn stable_row_keys_preserve_focus_and_open_submenus_across_insertions_and_reorders() {
    let mut rt = opened();
    // Move keyboard focus to "Send to" and open its submenu, focusing "Desktop".
    key(&mut rt, Key::Down);
    assert_eq!(focused(&rt).as_deref(), Some("m-item-send"));
    key(&mut rt, Key::Right);
    assert_eq!(
        focused(&rt).as_deref(),
        Some("m-item-send-sub-item-desktop")
    );

    // Insert a new section above "Send to", add a new item inside the submenu before "Desktop",
    // and reorder "Copy" ahead of "Send to".
    rt.update(|s, _| {
        let updated = MenuModel::new()
            .header_line("Notes.md")
            .section(Section::new([
                Item::new("pin", "Pin"),
                Item::new("open", "Open"),
            ]))
            .section(Section::new([
                Item::new("copy", "Copy"),
                Item::submenu(
                    "send",
                    "Send to",
                    [Section::new([
                        Item::new("phone", "Phone"),
                        Item::new("desktop", "Desktop"),
                        Item::new("mail", "Mail"),
                    ])],
                ),
            ]))
            .section(
                Section::new([
                    Item::new("dup", "Duplicate A"),
                    Item::new("dup", "Duplicate B"),
                ])
                .labelled("Extra"),
            );
        s.menu.update_model(updated);
    });
    step(&mut rt);

    assert_eq!(
        rt.state.menu.submenu(),
        [3],
        "open submenu index tracks the moved Send to branch"
    );
    assert_eq!(
        focused(&rt).as_deref(),
        Some("m-item-send-sub-item-desktop"),
        "focus stays on Desktop across parent and submenu insertions/reorders"
    );
    assert!(live(&rt, "m-item-send-sub-menu").is_some());
    assert!(live(&rt, "m-item-dup").is_some());
    assert!(
        live(&rt, "m-item-dup#2").is_some(),
        "duplicate action IDs receive collision-free stable keys"
    );

    // Activating the still-focused Desktop row invokes "desktop", not the newly inserted item.
    key(&mut rt, Key::Enter);
    assert_eq!(rt.state.heard, ["desktop Some(4)"]);
}

#[test]
fn context_menu_without_explicit_name_emits_no_hardcoded_english() {
    struct Minimal {
        look: Look,
        menu: ContextMenuState,
    }
    fn view(s: &Minimal, _: &mut Cx<Minimal>) -> El {
        let mut layer = Vec::new();
        let menu = ContextMenu::new(
            "plain",
            |s: &Minimal| &s.menu,
            |s: &mut Minimal| &mut s.menu,
        )
        .build(s, &s.look, &mut layer);
        rune_kit::root(col().size(W, H).child(menu), layer)
    }
    let mut rt = Runtime::new(
        Minimal {
            look: Look::fallback(false),
            menu: ContextMenuState::new(),
        },
        view,
        (W, H),
        Env::new(false, 1.0),
    );
    rt.update(|s, _| {
        s.menu.open(
            MenuTarget::Background,
            Point::new(40.0, 40.0),
            MenuModel::new().section(Section::new([Item::new("open", "Open")])),
        );
    });
    for _ in 0..4 {
        rt.frame(1.0 / 60.0);
    }
    let surface = rt
        .elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some("plain-menu") && !e.exiting)
        .expect("menu surface");
    assert_eq!(surface.label.as_deref(), Some(""));
}

// --- Window-clamped vertical and horizontal placement ---

fn tall_model() -> MenuModel {
    let items = |prefix: &str, count: usize| {
        (0..count)
            .map(|i| Item::new(format!("{prefix}-{i}"), format!("Action {prefix} {i}")))
            .collect::<Vec<_>>()
    };
    MenuModel::new()
        .header_line("alpha-folder")
        .header_line("~/Documents")
        .section(Section::new([
            Item::new("new-folder", "New Folder").shortcut("Ctrl+Shift+N"),
            Item::new("new-file", "New File"),
        ]))
        .section(Section::new([
            Item::new("open", "Open").shortcut("Enter"),
            Item::new("open-with", "Open With…"),
            Item::submenu(
                "open-in",
                "Open in…",
                [Section::new([
                    Item::new("new-tab", "New Tab").shortcut("Ctrl+Enter"),
                    Item::new("new-window", "New Window").shortcut("Shift+Enter"),
                ])],
            ),
            Item::new("terminal", "Open in Terminal"),
        ]))
        .section(Section::new(items("edit", 5)))
        .section(Section::new(items("transfer", 4)))
        .section(Section::new(items("inspect", 4)))
        .section(Section::new([
            Item::new("trash", "Move to Trash").shortcut("Delete"),
            Item::new("delete", "Permanently delete")
                .shortcut("Shift+Delete")
                .danger(true),
        ]))
}

fn open_at(rt: &mut Runtime<Host>, at: Point, model: MenuModel) {
    rt.update(|s, _| {
        s.heard.clear();
        s.menu.open(MenuTarget::Entry(EntryId::new(4)), at, model);
    });
    step(rt);
}

fn live_in(rt: &Runtime<Host>, key: &str, ancestor: &str) -> Option<ElementInfo> {
    rt.elements()
        .into_iter()
        .find(|e| !e.exiting && e.key.as_deref() == Some(key) && e.path.contains(ancestor))
}

fn content_height(rt: &Runtime<Host>, prefix: &str) -> f32 {
    let menu_key = format!("{prefix}-menu");
    let header_h = live_in(rt, &format!("{prefix}-header"), &menu_key).map_or(0.0, |h| h.rect[3]);
    let rows = live_in(rt, "rows", &menu_key).expect("menu rows");
    header_h + rows.rect[3]
}

#[test]
fn tall_menu_slides_vertically_whole_inside_window_without_scrolling() {
    const WIN_W: f32 = 1200.0;
    const WIN_H: f32 = 760.0;
    const MARGIN: f32 = 8.0;

    let mut rt = runtime_sized(WIN_W, WIN_H);
    rt.update(|s, _| s.menu_min_width = Some(310.0));
    step(&mut rt);

    // Tall ~678 px menu fits inside 760 - 16 = 744 px, but fits neither below nor above
    // at y = 111, 371, or 579: it must slide vertically and show whole with zero scrolling.
    for at in [
        Point::new(700.0, 111.0),
        Point::new(500.0, 371.0),
        Point::new(500.0, 579.0),
    ] {
        open_at(&mut rt, at, tall_model());
        let menu = live(&rt, "m-menu").expect("menu surface");
        let full_h = content_height(&rt, "m");
        let bar = live(&rt, "m-scrollbar").expect("scrollbar");

        assert!(
            full_h > 640.0 && full_h <= WIN_H - 2.0 * MARGIN,
            "fixture height should be in the 641..=744 range, got {full_h}"
        );
        assert!(
            (menu.rect[3] - full_h).abs() < 0.5,
            "at {at:?}: menu must show whole (menu_h={} vs content_h={full_h})",
            menu.rect[3],
        );
        assert!(
            menu.rect[1] >= MARGIN && menu.rect[1] + menu.rect[3] <= WIN_H - MARGIN + 0.5,
            "at {at:?}: menu must stay within vertical margins, got rect={:?}",
            menu.rect
        );
        assert!(
            menu.rect[0] >= MARGIN && menu.rect[0] + menu.rect[2] <= WIN_W - MARGIN + 0.5,
            "at {at:?}: menu must stay within horizontal margins, got rect={:?}",
            menu.rect
        );
        assert_eq!(
            bar.opacity, 0.0,
            "at {at:?}: unclipped menu must keep scrollbar hidden"
        );

        // The last row (previously hidden behind a scrollbar) is directly clickable.
        tap(&mut rt, "m-item-delete");
        assert_eq!(rt.state.heard, ["delete Some(4)"]);
        assert!(!rt.state.menu.is_open());
    }

    // A shorter menu still opens below when it fits below and flips above when only above fits.
    let medium = || {
        MenuModel::new().section(Section::new(
            (0..10).map(|i| Item::new(format!("row-{i}"), format!("Row {i}"))),
        ))
    };
    open_at(&mut rt, Point::new(400.0, 111.0), medium());
    let below = live(&rt, "m-menu").expect("below menu").rect;
    assert!(
        (below[1] - 111.0).abs() < 0.5,
        "menu that fits below opens at click y=111, got {below:?}"
    );
    open_at(&mut rt, Point::new(400.0, 620.0), medium());
    let above = live(&rt, "m-menu").expect("above menu").rect;
    assert!(
        (above[1] + above[3] - 620.0).abs() < 0.5 && above[1] >= MARGIN,
        "menu that fits only above flips above click y=620, got {above:?}"
    );
}

#[test]
fn menu_near_right_edge_and_narrow_window_slides_horizontally_without_crushing_width() {
    const MARGIN: f32 = 8.0;
    const MIN_W: f32 = 310.0;

    for (win_w, win_h, at) in [
        (1200.0, 760.0, Point::new(1150.0, 371.0)),
        (500.0, 760.0, Point::new(250.0, 371.0)),
    ] {
        let mut rt = runtime_sized(win_w, win_h);
        rt.update(|s, _| s.menu_min_width = Some(MIN_W));
        step(&mut rt);

        open_at(&mut rt, at, tall_model());
        let menu = live(&rt, "m-menu").expect("menu surface");
        let full_h = content_height(&rt, "m");
        let bar = live(&rt, "m-scrollbar").expect("scrollbar");

        assert!(
            menu.rect[2] >= MIN_W - 0.5,
            "in {win_w}x{win_h} at {at:?}: menu width must not be crushed below {MIN_W}, got {}",
            menu.rect[2]
        );
        assert!(
            menu.rect[0] >= MARGIN && menu.rect[0] + menu.rect[2] <= win_w - MARGIN + 0.5,
            "in {win_w}x{win_h} at {at:?}: menu must stay within horizontal margins, got {:?}",
            menu.rect
        );
        assert!(
            (menu.rect[3] - full_h).abs() < 0.5,
            "in {win_w}x{win_h} at {at:?}: menu must show whole vertically ({} vs {full_h})",
            menu.rect[3],
        );
        assert!(
            menu.rect[1] >= MARGIN && menu.rect[1] + menu.rect[3] <= win_h - MARGIN + 0.5,
            "in {win_w}x{win_h} at {at:?}: menu must stay within vertical margins, got {:?}",
            menu.rect
        );
        assert_eq!(bar.opacity, 0.0);

        tap(&mut rt, "m-item-delete");
        assert_eq!(rt.state.heard, ["delete Some(4)"]);
    }

    // Window narrower than the menu itself clamps width cleanly inside the 8 px margins.
    let mut narrow = runtime_sized(250.0, 760.0);
    narrow.update(|s, _| s.menu_min_width = Some(MIN_W));
    step(&mut narrow);
    open_at(&mut narrow, Point::new(125.0, 371.0), tall_model());
    let clamped = live(&narrow, "m-menu").expect("clamped menu").rect;
    assert!(
        clamped[0] >= MARGIN && clamped[0] + clamped[2] <= 250.0 - MARGIN + 0.5,
        "ultra-narrow window clamps menu inside margins, got {clamped:?}"
    );
}

#[test]
fn menu_taller_than_window_clamps_to_margins_scrolls_and_activates_last_item() {
    const WIN_W: f32 = 1200.0;
    const WIN_H: f32 = 400.0;
    const MARGIN: f32 = 8.0;

    let mut rt = runtime_sized(WIN_W, WIN_H);
    rt.update(|s, _| s.menu_min_width = Some(310.0));
    step(&mut rt);

    open_at(&mut rt, Point::new(500.0, 200.0), tall_model());
    let menu = live(&rt, "m-menu").expect("menu surface");
    let bar = live(&rt, "m-scrollbar").expect("scrollbar");

    assert!(
        (menu.rect[3] - (WIN_H - 2.0 * MARGIN)).abs() < 1.0,
        "overflowing menu clamps to window_h - 16 ({}), got {}",
        WIN_H - 2.0 * MARGIN,
        menu.rect[3]
    );
    assert!(
        menu.rect[1] >= MARGIN && menu.rect[1] + menu.rect[3] <= WIN_H - MARGIN + 0.5,
        "overflowing menu stays within vertical margins, got {:?}",
        menu.rect
    );
    assert!(
        bar.opacity > 0.5,
        "overflowing menu shows scrollbar, opacity={}",
        bar.opacity
    );

    let [bx, by, bw, bh] = bar.rect;
    let (cx, cy) = (bx + bw / 2.0, by + bh * 0.9);
    rt.pointer_move(cx, cy);
    rt.pointer_down(cx, cy);
    step(&mut rt);
    rt.pointer_up(cx, cy);
    step(&mut rt);

    assert!(
        scroll_y(&rt, "m-scroll") > 10.0,
        "scrollbar scrolls tall menu"
    );
    tap(&mut rt, "m-item-delete");
    assert_eq!(rt.state.heard, ["delete Some(4)"]);
    assert!(!rt.state.menu.is_open());
}

#[test]
fn vertically_slid_menu_keeps_submenu_interaction_and_hides_anchor_nodes_from_a11y() {
    let mut rt = runtime_sized(1200.0, 760.0);
    rt.update(|s, _| s.menu_min_width = Some(310.0));
    step(&mut rt);

    open_at(&mut rt, Point::new(400.0, 371.0), tall_model());

    // Internal point-anchor helper nodes must stay out of the AccessKit tree.
    let mut stack = vec![rt.accessibility_json()];
    while let Some(node) = stack.pop() {
        let key = node["key"].as_str();
        assert!(
            !matches!(key, Some("m-point" | "m-x-anchor" | "m-edge")),
            "internal anchor helper {key:?} leaked into accessibility tree"
        );
        if let Some(children) = node["children"].as_array() {
            stack.extend(children.iter().cloned());
        }
    }

    tap(&mut rt, "m-item-open-in");
    let sub = live(&rt, "m-item-open-in-sub-menu").expect("submenu opens beside slid menu");
    assert!(
        sub.rect[0] >= 8.0 && sub.rect[1] >= 8.0 && sub.rect[1] + sub.rect[3] <= 752.5,
        "submenu stays inside window margins, got {:?}",
        sub.rect
    );
    tap(&mut rt, "m-item-open-in-sub-item-new-window");
    assert_eq!(rt.state.heard, ["new-window Some(4)"]);
    assert!(!rt.state.menu.is_open());
}

#[test]
fn fractional_scale_right_edge_menu_does_not_double_flip_left() {
    const MARGIN: f32 = 8.0;
    const MIN_W: f32 = 310.0;
    const WIN_H: f32 = 760.0;

    for (scale, win_w, at_x) in [
        (1.5, 1600.0 / 1.5, 1062.0),
        (1.25, 1500.0 / 1.25, 1196.0),
        (1.333, 1600.0 / 1.333, 1196.0),
        (1.75, 1600.0 / 1.75, 910.0),
    ] {
        let mut rt = runtime_scaled(win_w, WIN_H, scale);
        rt.update(|s, _| s.menu_min_width = Some(MIN_W));
        step(&mut rt);

        open_at(&mut rt, Point::new(at_x, 371.0), tall_model());
        let menu = live(&rt, "m-menu").expect("menu surface");
        let full_h = content_height(&rt, "m");
        let bar = live(&rt, "m-scrollbar").expect("scrollbar");

        let expected_right_anchor_min_x = win_w - MARGIN - MIN_W - 2.0;
        assert!(
            menu.rect[0] >= expected_right_anchor_min_x,
            "scale {scale} ({win_w:.2}x{WIN_H}): right-edge menu double-flipped left to x={} (expected >= {expected_right_anchor_min_x:.2}, rect={:?})",
            menu.rect[0],
            menu.rect
        );
        assert!(
            menu.rect[2] >= MIN_W - 0.5,
            "scale {scale}: menu width must stay at least {MIN_W}, got {}",
            menu.rect[2]
        );
        assert!(
            menu.rect[0] >= MARGIN && menu.rect[0] + menu.rect[2] <= win_w - MARGIN + 0.5,
            "scale {scale}: menu must stay inside horizontal margins, got {:?}",
            menu.rect
        );
        assert!(
            (menu.rect[3] - full_h).abs() < 0.5,
            "scale {scale}: menu must show whole vertically ({} vs {full_h})",
            menu.rect[3],
        );
        assert!(
            menu.rect[1] >= MARGIN && menu.rect[1] + menu.rect[3] <= WIN_H - MARGIN + 0.5,
            "scale {scale}: menu must stay inside vertical margins, got {:?}",
            menu.rect
        );
        assert_eq!(bar.opacity, 0.0);

        tap(&mut rt, "m-item-delete");
        assert_eq!(rt.state.heard, ["delete Some(4)"]);
    }
}

#[test]
fn extreme_corner_and_retargeted_opens_land_on_first_frame() {
    const WIN_W: f32 = 1200.0;
    const WIN_H: f32 = 760.0;
    const MARGIN: f32 = 8.0;
    const MIN_W: f32 = 310.0;

    let mut rt = runtime_sized(WIN_W, WIN_H);
    rt.update(|s, _| s.menu_min_width = Some(MIN_W));
    rt.frame(1.0 / 60.0);

    for at in [Point::new(2.0, 2.0), Point::new(WIN_W - 2.0, WIN_H - 2.0)] {
        rt.update(|s, _| {
            s.menu
                .open(MenuTarget::Entry(EntryId::new(4)), at, tall_model());
        });
        // Assert immediate single-frame placement without waiting multiple frames.
        rt.frame(1.0 / 60.0);

        let menu = live(&rt, "m-menu").expect("menu surface on frame 1");
        let full_h = content_height(&rt, "m");
        assert!(
            menu.rect[2] >= MIN_W - 0.5,
            "at {at:?} frame 1: full width preserved, got {:?}",
            menu.rect
        );
        assert!(
            (menu.rect[3] - full_h).abs() < 0.5,
            "at {at:?} frame 1: full height shown ({} vs {full_h})",
            menu.rect[3],
        );
        assert!(
            menu.rect[0] >= MARGIN && menu.rect[0] + menu.rect[2] <= WIN_W - MARGIN + 0.5,
            "at {at:?} frame 1: stays inside horizontal margins, got {:?}",
            menu.rect
        );
        assert!(
            menu.rect[1] >= MARGIN && menu.rect[1] + menu.rect[3] <= WIN_H - MARGIN + 0.5,
            "at {at:?} frame 1: stays inside vertical margins, got {:?}",
            menu.rect
        );
    }

    // Immediate retarget from bottom-right corner to mid-window lands at the new point on frame 1.
    let medium = MenuModel::new().section(Section::new(
        (0..10).map(|i| Item::new(format!("row-{i}"), format!("Row {i}"))),
    ));
    rt.update(|s, _| {
        s.menu.open(
            MenuTarget::Entry(EntryId::new(4)),
            Point::new(400.0, 111.0),
            medium,
        );
    });
    rt.frame(1.0 / 60.0);

    let retargeted = live(&rt, "m-menu")
        .expect("retargeted menu on frame 1")
        .rect;
    assert!(
        (retargeted[0] - 400.0).abs() < 0.5 && (retargeted[1] - 111.0).abs() < 0.5,
        "retargeted menu must land immediately at (400, 111) on frame 1, got {retargeted:?}"
    );
}

// --- Submenu placement in narrow, wide, short, nested, and scaled windows ---

fn narrow_submenu_model() -> MenuModel {
    use strata_kit::icons::IconName;

    MenuModel::new()
        .header_line("alpha-folder")
        .section(Section::new([
            Item::new("open", "Open")
                .icon(IconName::FolderOpen)
                .shortcut("Enter"),
            Item::submenu(
                "open-in",
                "Open in…",
                [Section::new([
                    Item::new("new-tab", "New Tab")
                        .icon(IconName::Plus)
                        .shortcut("Ctrl+Enter"),
                    Item::new("new-window", "New Window")
                        .icon(IconName::FolderOpen)
                        .shortcut("Shift+Enter"),
                ])],
            )
            .icon(IconName::FolderOpen),
            Item::new("copy", "Copy")
                .icon(IconName::Copy)
                .shortcut("Ctrl+C"),
            Item::new("rename", "Rename…")
                .icon(IconName::Check)
                .shortcut("F2"),
            Item::new("trash", "Move to Trash")
                .icon(IconName::Trash)
                .shortcut("Delete"),
        ]))
}

fn nested_submenu_model(leaf_label: &str) -> MenuModel {
    use strata_kit::icons::IconName;

    MenuModel::new().section(Section::new([
        Item::new("open", "Open").icon(IconName::FolderOpen),
        Item::submenu(
            "open-in",
            "Open in…",
            [Section::new([
                Item::new("new-tab", "New Tab")
                    .icon(IconName::Plus)
                    .shortcut("Ctrl+Enter"),
                Item::submenu(
                    "more",
                    "More Targets…",
                    [Section::new([
                        Item::new("deep-first", leaf_label)
                            .icon(IconName::FolderOpen)
                            .shortcut("Ctrl+Shift+Enter"),
                        Item::new("deep-second", "Secondary Target").icon(IconName::FolderOpen),
                    ])],
                )
                .icon(IconName::FolderOpen),
            ])],
        )
        .icon(IconName::FolderOpen),
    ]))
}

fn assert_no_internal_anchor_keys_in_a11y(rt: &Runtime<Host>, disallowed: &[&str]) {
    let mut stack = vec![rt.accessibility_json()];
    while let Some(node) = stack.pop() {
        let key = node["key"].as_str();
        assert!(
            key.is_none_or(|k| !disallowed.contains(&k)),
            "internal anchor helper {key:?} leaked into accessibility tree"
        );
        if let Some(children) = node["children"].as_array() {
            stack.extend(children.iter().cloned());
        }
    }
}

#[test]
fn narrow_window_submenu_preserves_width_overlaps_parent_and_activates_items() {
    const WIN_W: f32 = 420.0;
    const WIN_H: f32 = 300.0;
    const MARGIN: f32 = 8.0;
    const PARENT_W: f32 = 310.0;

    let mut rt = runtime_sized(WIN_W, WIN_H);
    rt.update(|s, _| s.menu_min_width = Some(PARENT_W));
    step(&mut rt);

    // Open parent menu where neither right (~68 px) nor left (~42 px) fits the ~212 px submenu.
    open_at(&mut rt, Point::new(320.0, 111.0), narrow_submenu_model());
    let parent = live(&rt, "m-menu").expect("parent menu");
    assert!(
        parent.rect[2] >= PARENT_W - 0.5,
        "parent menu width should stay >= {PARENT_W}, got {:?}",
        parent.rect
    );

    // Open the submenu and verify immediate single-frame placement without horizontal crushing.
    let expected_sub_w = {
        let model = narrow_submenu_model();
        let sub_sections = model.item_at(&[1]).unwrap().submenu.as_deref().unwrap();
        view::width(&rt.state.look, &[], sub_sections)
    };
    assert!(
        expected_sub_w >= 200.0,
        "fixture submenu should match the ~212 px real submenu, got {expected_sub_w}"
    );
    rt.update(|s, _| {
        assert!(s.menu.open_submenu(&[1]));
    });
    rt.frame(1.0 / 60.0);

    let sub = live(&rt, "m-item-open-in-sub-menu").expect("submenu on frame 1");
    assert!(
        (sub.rect[2] - expected_sub_w).abs() < 0.5,
        "narrow-window submenu must preserve full width ({expected_sub_w}), got {:?}",
        sub.rect
    );
    assert!(
        sub.rect[0] >= MARGIN && sub.rect[0] + sub.rect[2] <= WIN_W - MARGIN + 0.5,
        "submenu must stay within horizontal margins [8, 412], got {:?}",
        sub.rect
    );
    assert!(
        sub.rect[1] >= MARGIN && sub.rect[1] + sub.rect[3] <= WIN_H - MARGIN + 0.5,
        "submenu must stay within vertical margins [8, 292], got {:?}",
        sub.rect
    );
    assert!(
        sub.rect[0] < parent.rect[0] + parent.rect[2],
        "submenu must overlap parent menu when neither side has room (parent={:?}, sub={:?})",
        parent.rect,
        sub.rect
    );

    // Submenu labels must have positive readable width (not collapsed to 0 px).
    for item_key in [
        "m-item-open-in-sub-item-new-tab",
        "m-item-open-in-sub-item-new-window",
    ] {
        let label = live_in(&rt, "label", item_key).expect("submenu row label");
        assert!(
            label.rect[2] > 30.0,
            "{item_key} label must stay readable, got {:?}",
            label.rect
        );
    }

    assert_no_internal_anchor_keys_in_a11y(
        &rt,
        &[
            "m-item-open-in-sub-side",
            "m-item-open-in-sub-x-anchor",
            "m-item-open-in-sub-edge",
        ],
    );

    // Clicking inside the region where the submenu overlaps the parent menu activates the submenu item.
    for (item_key, expected) in [
        ("m-item-open-in-sub-item-new-tab", "new-tab Some(4)"),
        ("m-item-open-in-sub-item-new-window", "new-window Some(4)"),
    ] {
        open_at(&mut rt, Point::new(320.0, 111.0), narrow_submenu_model());
        tap(&mut rt, "m-item-open-in");
        let row = live(&rt, item_key).expect("submenu item");
        let parent_rect = live(&rt, "m-menu").expect("parent menu").rect;
        // Pick an x coordinate strictly inside the horizontal overlap between parent and submenu.
        let overlap_left = row.rect[0].max(parent_rect[0]);
        let overlap_right = (row.rect[0] + row.rect[2]).min(parent_rect[0] + parent_rect[2]);
        assert!(
            overlap_right - overlap_left > 20.0,
            "expected meaningful overlap between parent and submenu"
        );
        let click_x = (overlap_left + overlap_right) * 0.5;
        let click_y = row.rect[1] + row.rect[3] * 0.5;
        rt.pointer_down(click_x, click_y);
        step(&mut rt);
        rt.pointer_up(click_x, click_y);
        step(&mut rt);
        assert_eq!(rt.state.heard, [expected]);
        assert!(!rt.state.menu.is_open());
    }
}

#[test]
fn wide_window_submenu_opens_right_and_flips_left_near_right_edge_without_overlap() {
    const WIN_W: f32 = 1200.0;
    const WIN_H: f32 = 760.0;
    const MARGIN: f32 = 8.0;
    const PARENT_W: f32 = 310.0;

    let mut rt = runtime_sized(WIN_W, WIN_H);
    rt.update(|s, _| s.menu_min_width = Some(PARENT_W));
    step(&mut rt);

    // Plenty of room on the right: submenu opens to the right of the parent without overlapping.
    open_at(&mut rt, Point::new(200.0, 150.0), narrow_submenu_model());
    tap(&mut rt, "m-item-open-in");
    let parent_row = live(&rt, "m-item-open-in").expect("parent row");
    let sub_right = live(&rt, "m-item-open-in-sub-menu").expect("right submenu");
    assert!(
        sub_right.rect[0] >= parent_row.rect[0] + parent_row.rect[2] - 0.5,
        "submenu must open to the right without overlapping parent row (row={:?}, sub={:?})",
        parent_row.rect,
        sub_right.rect
    );
    assert!(sub_right.rect[2] >= 200.0);
    assert!(sub_right.rect[0] + sub_right.rect[2] <= WIN_W - MARGIN + 0.5);
    tap(&mut rt, "m-item-open-in-sub-item-new-tab");
    assert_eq!(rt.state.heard, ["new-tab Some(4)"]);

    // Near the right edge: right does not fit, left fits — submenu flips cleanly to the left.
    open_at(&mut rt, Point::new(1150.0, 150.0), narrow_submenu_model());
    tap(&mut rt, "m-item-open-in");
    let parent_row = live(&rt, "m-item-open-in").expect("right-edge parent row");
    let sub_left = live(&rt, "m-item-open-in-sub-menu").expect("left-flipped submenu");
    assert!(
        sub_left.rect[0] + sub_left.rect[2] <= parent_row.rect[0] + 0.5,
        "right-edge submenu must flip cleanly to the left without overlapping (row={:?}, sub={:?})",
        parent_row.rect,
        sub_left.rect
    );
    assert!(sub_left.rect[0] >= MARGIN);
    assert!(sub_left.rect[2] >= 200.0);
    tap(&mut rt, "m-item-open-in-sub-item-new-window");
    assert_eq!(rt.state.heard, ["new-window Some(4)"]);
}

#[test]
fn ultra_narrow_and_short_windows_clamp_submenu_to_margins_and_scroll() {
    const MARGIN: f32 = 8.0;

    // Ultra-narrow window (200x300) where submenu width (~212) exceeds window_w - 16 (184).
    let mut ultra = runtime_sized(200.0, 300.0);
    ultra.update(|s, _| s.menu_min_width = Some(310.0));
    step(&mut ultra);

    open_at(&mut ultra, Point::new(100.0, 80.0), narrow_submenu_model());
    tap(&mut ultra, "m-item-open-in");
    let sub = live(&ultra, "m-item-open-in-sub-menu").expect("ultra-narrow submenu");
    assert!(
        sub.rect[0] >= MARGIN && sub.rect[0] + sub.rect[2] <= 200.0 - MARGIN + 0.5,
        "ultra-narrow submenu must clamp inside [8, 192], got {:?}",
        sub.rect
    );
    assert!(
        sub.rect[2] >= 180.0,
        "ultra-narrow submenu should use full inner span (~183 px), got {:?}",
        sub.rect
    );
    let label = live_in(&ultra, "label", "m-item-open-in-sub-item-new-tab").expect("label");
    assert!(
        label.rect[2] > 20.0,
        "label remains visible in 200 px window"
    );
    tap(&mut ultra, "m-item-open-in-sub-item-new-window");
    assert_eq!(ultra.state.heard, ["new-window Some(4)"]);

    // Short narrow window (420x120) where submenu height exceeds window_h - 16 (104):
    // keeps full readable width while clamping height and scrolling to its last item.
    let tall_sub_model = MenuModel::new().section(Section::new([Item::submenu(
        "many",
        "Many Actions…",
        [Section::new((0..8).map(|i| {
            Item::new(format!("sub-{i}"), format!("Submenu Action {i}")).shortcut("Ctrl+Enter")
        }))],
    )]));
    let mut short = runtime_sized(420.0, 120.0);
    short.update(|s, _| s.menu_min_width = Some(310.0));
    step(&mut short);

    open_at(&mut short, Point::new(320.0, 40.0), tall_sub_model);
    tap(&mut short, "m-item-many");
    let sub = live(&short, "m-item-many-sub-menu").expect("short-window submenu");
    let bar = live(&short, "m-item-many-sub-scrollbar").expect("submenu scrollbar");
    assert!(
        sub.rect[2] >= 200.0,
        "short narrow submenu must keep readable width, got {:?}",
        sub.rect
    );
    assert!(
        sub.rect[0] >= MARGIN && sub.rect[0] + sub.rect[2] <= 420.0 - MARGIN + 0.5,
        "short narrow submenu must stay within horizontal margins, got {:?}",
        sub.rect
    );
    assert!(
        sub.rect[1] >= MARGIN && sub.rect[1] + sub.rect[3] <= 120.0 - MARGIN + 0.5,
        "short narrow submenu must clamp within vertical margins [8, 112], got {:?}",
        sub.rect
    );
    assert!(
        bar.opacity > 0.5,
        "overflowing submenu must show scrollbar, opacity={}",
        bar.opacity
    );

    let [bx, by, bw, bh] = bar.rect;
    let (cx, cy) = (bx + bw / 2.0, by + bh * 0.9);
    short.pointer_move(cx, cy);
    short.pointer_down(cx, cy);
    step(&mut short);
    short.pointer_up(cx, cy);
    step(&mut short);
    assert!(
        scroll_y(&short, "m-item-many-sub-scroll") > 10.0,
        "submenu scrollbar scrolls overflowing items"
    );
    tap(&mut short, "m-item-many-sub-item-sub-7");
    assert_eq!(short.state.heard, ["sub-7 Some(4)"]);
}

#[test]
fn narrow_window_nested_submenus_preserve_width_and_activate_deep_items() {
    const WIN_W: f32 = 420.0;
    const WIN_H: f32 = 300.0;
    const MARGIN: f32 = 8.0;

    // Test both a moderately wide level-2 submenu and a very wide one that fits on neither side of level 1.
    for leaf_label in ["Target", "Open in Long Named Secondary Destination"] {
        let mut rt = runtime_sized(WIN_W, WIN_H);
        rt.update(|s, _| s.menu_min_width = Some(310.0));
        step(&mut rt);

        open_at(
            &mut rt,
            Point::new(320.0, 90.0),
            nested_submenu_model(leaf_label),
        );
        let expected = {
            let model = nested_submenu_model(leaf_label);
            let s1 = model.item_at(&[1]).unwrap().submenu.as_deref().unwrap();
            let s2 = model.item_at(&[1, 1]).unwrap().submenu.as_deref().unwrap();
            (
                view::width(&rt.state.look, &[], s1),
                view::width(&rt.state.look, &[], s2),
            )
        };
        tap(&mut rt, "m-item-open-in");
        tap(&mut rt, "m-item-open-in-sub-item-more");

        let sub1 = live(&rt, "m-item-open-in-sub-menu").expect("level 1 submenu");
        let sub2 = live(&rt, "m-item-open-in-sub-item-more-sub-menu").expect("level 2 submenu");

        for (name, rect, want_w) in [
            ("level 1", sub1.rect, expected.0),
            ("level 2", sub2.rect, expected.1),
        ] {
            assert!(
                (rect[2] - want_w).abs() < 0.5,
                "{leaf_label}: {name} submenu must preserve full width ({want_w}), got {rect:?}"
            );
            assert!(
                rect[0] >= MARGIN && rect[0] + rect[2] <= WIN_W - MARGIN + 0.5,
                "{leaf_label}: {name} submenu must stay inside horizontal margins, got {rect:?}"
            );
            assert!(
                rect[1] >= MARGIN && rect[1] + rect[3] <= WIN_H - MARGIN + 0.5,
                "{leaf_label}: {name} submenu must stay inside vertical margins, got {rect:?}"
            );
        }

        assert_no_internal_anchor_keys_in_a11y(
            &rt,
            &[
                "m-item-open-in-sub-side",
                "m-item-open-in-sub-x-anchor",
                "m-item-open-in-sub-edge",
                "m-item-open-in-sub-item-more-sub-side",
                "m-item-open-in-sub-item-more-sub-x-anchor",
                "m-item-open-in-sub-item-more-sub-edge",
            ],
        );

        tap(&mut rt, "m-item-open-in-sub-item-more-sub-item-deep-first");
        assert_eq!(rt.state.heard, ["deep-first Some(4)"]);
        assert!(!rt.state.menu.is_open());
    }
}

#[test]
fn fractional_scale_narrow_and_right_edge_submenus_stay_clamped_and_unflattened() {
    const MARGIN: f32 = 8.0;
    const PARENT_W: f32 = 310.0;

    for scale in [1.25, 1.333, 1.5, 1.75] {
        // Narrow window at fractional HiDPI scale: submenu keeps full width inside [8, 412].
        let mut narrow = runtime_scaled(420.0, 300.0, scale);
        narrow.update(|s, _| s.menu_min_width = Some(PARENT_W));
        step(&mut narrow);

        open_at(
            &mut narrow,
            Point::new(320.0, 111.0),
            narrow_submenu_model(),
        );
        tap(&mut narrow, "m-item-open-in");
        let sub = live(&narrow, "m-item-open-in-sub-menu").expect("scaled narrow submenu");
        assert!(
            sub.rect[2] >= 200.0,
            "scale {scale}: narrow submenu width must stay >= 200 px, got {:?}",
            sub.rect
        );
        assert!(
            sub.rect[0] >= MARGIN && sub.rect[0] + sub.rect[2] <= 420.0 - MARGIN + 0.5,
            "scale {scale}: narrow submenu must stay inside horizontal margins, got {:?}",
            sub.rect
        );
        assert!(
            sub.rect[1] >= MARGIN && sub.rect[1] + sub.rect[3] <= 300.0 - MARGIN + 0.5,
            "scale {scale}: narrow submenu must stay inside vertical margins, got {:?}",
            sub.rect
        );
        tap(&mut narrow, "m-item-open-in-sub-item-new-tab");
        assert_eq!(narrow.state.heard, ["new-tab Some(4)"]);

        // Wide window right edge at fractional HiDPI scale: submenu flips left cleanly without double-flip.
        let win_w = 1600.0 / scale;
        let mut wide = runtime_scaled(win_w, 760.0, scale);
        wide.update(|s, _| s.menu_min_width = Some(PARENT_W));
        step(&mut wide);

        open_at(
            &mut wide,
            Point::new(win_w - 4.0, 200.0),
            narrow_submenu_model(),
        );
        tap(&mut wide, "m-item-open-in");
        let parent_row = live(&wide, "m-item-open-in").expect("scaled parent row");
        let sub_left = live(&wide, "m-item-open-in-sub-menu").expect("scaled flipped submenu");
        assert!(
            sub_left.rect[2] >= 200.0,
            "scale {scale}: right-edge submenu must keep full width, got {:?}",
            sub_left.rect
        );
        assert!(
            sub_left.rect[0] >= MARGIN
                && sub_left.rect[0] + sub_left.rect[2] <= parent_row.rect[0] + 0.5,
            "scale {scale}: right-edge submenu must flip cleanly left (row={:?}, sub={:?})",
            parent_row.rect,
            sub_left.rect
        );
        tap(&mut wide, "m-item-open-in-sub-item-new-window");
        assert_eq!(wide.state.heard, ["new-window Some(4)"]);
    }
}

#[test]
fn overlapping_submenu_blocks_hover_and_click_passthrough_to_occluded_parent_rows() {
    use strata_kit::icons::IconName;

    let model = MenuModel::new().section(Section::new([
        Item::new("open", "Open")
            .icon(IconName::FolderOpen)
            .shortcut("Enter"),
        Item::submenu(
            "open-in",
            "Open in…",
            [
                Section::new([
                    Item::new("new-tab", "New Tab")
                        .icon(IconName::Plus)
                        .shortcut("Ctrl+Enter"),
                    Item::new("unavailable", "Open in Split")
                        .icon(IconName::FolderOpen)
                        .shortcut("Ctrl+Shift+Enter")
                        .enabled(false),
                ]),
                Section::new([Item::new("new-window", "New Window")
                    .icon(IconName::FolderOpen)
                    .shortcut("Shift+Enter")]),
            ],
        )
        .icon(IconName::FolderOpen),
        Item::new("copy", "Copy")
            .icon(IconName::Copy)
            .shortcut("Ctrl+C"),
        Item::new("rename", "Rename…")
            .icon(IconName::Check)
            .shortcut("F2"),
        Item::new("trash", "Move to Trash")
            .icon(IconName::Trash)
            .shortcut("Delete"),
    ]));

    let mut rt = runtime_sized(420.0, 300.0);
    rt.update(|s, _| s.menu_min_width = Some(310.0));
    step(&mut rt);

    key(&mut rt, Key::Tab);
    open_at(&mut rt, Point::new(320.0, 90.0), model);
    // Open the submenu via keyboard so focus rests on its first enabled item.
    assert_eq!(focused(&rt).as_deref(), Some("m-item-open"));
    key(&mut rt, Key::Down);
    assert_eq!(focused(&rt).as_deref(), Some("m-item-open-in"));
    key(&mut rt, Key::Right);
    assert_eq!(rt.state.menu.submenu(), [1]);
    assert_eq!(
        focused(&rt).as_deref(),
        Some("m-item-open-in-sub-item-new-tab")
    );

    let parent_rows: Vec<[f32; 4]> = [
        "m-item-open-in",
        "m-item-copy",
        "m-item-rename",
        "m-item-trash",
    ]
    .into_iter()
    .map(|k| {
        live(&rt, k)
            .unwrap_or_else(|| panic!("missing parent row {k}"))
            .rect
    })
    .collect();
    let sub_rect = live(&rt, "m-item-open-in-sub-menu").expect("submenu").rect;
    let disabled_rect = live(&rt, "m-item-open-in-sub-item-unavailable")
        .expect("disabled submenu item")
        .rect;
    let sep_rect = live(&rt, "m-item-open-in-sub-sep-section-new-window")
        .expect("submenu separator")
        .rect;

    let overlap_point_in = |r: [f32; 4], label: &str| -> (f32, f32) {
        let y = r[1] + r[3] * 0.5;
        let occluded = parent_rows
            .iter()
            .find(|p| y >= p[1] && y <= p[1] + p[3])
            .unwrap_or_else(|| panic!("{label} (rect={r:?}) must vertically overlap a parent row"));
        let left = r[0].max(occluded[0]);
        let right = (r[0] + r[2]).min(occluded[0] + occluded[2]);
        assert!(
            right - left > 10.0,
            "{label} (rect={r:?}) must horizontally overlap occluded parent row {occluded:?}"
        );
        ((left + right) * 0.5, y)
    };

    let disabled_pt = overlap_point_in(disabled_rect, "disabled submenu item");
    let sep_pt = overlap_point_in(sep_rect, "submenu separator");
    // Left border / list padding of the submenu directly over an occluded parent row.
    let pad_y = disabled_rect[1] + disabled_rect[3] * 0.5;
    let pad_pt = (sub_rect[0] + 1.0, pad_y);
    assert!(
        parent_rows.iter().any(|p| {
            pad_pt.0 >= p[0]
                && pad_pt.0 <= p[0] + p[2]
                && pad_pt.1 >= p[1]
                && pad_pt.1 <= p[1] + p[3]
        }),
        "submenu padding point {pad_pt:?} must lie over an occluded parent row"
    );

    for (label, (x, y)) in [
        ("disabled submenu item", disabled_pt),
        ("submenu separator", sep_pt),
        ("submenu frame padding", pad_pt),
    ] {
        rt.pointer_move(x, y);
        step(&mut rt);
        assert_eq!(
            focused(&rt).as_deref(),
            Some("m-item-open-in-sub-item-new-tab"),
            "hovering {label} at ({x:.1}, {y:.1}) must not focus an occluded parent row"
        );

        rt.pointer_down(x, y);
        step(&mut rt);
        rt.pointer_up(x, y);
        step(&mut rt);
        assert!(
            rt.state.heard.is_empty(),
            "clicking {label} at ({x:.1}, {y:.1}) must not activate an occluded parent row, heard={:?}",
            rt.state.heard
        );
        assert_eq!(rt.state.dismissed, 0, "clicking {label} must not dismiss");
        assert!(rt.state.menu.is_open(), "clicking {label} keeps menu open");
        assert_eq!(
            rt.state.menu.submenu(),
            [1],
            "clicking {label} keeps submenu open"
        );
        assert_eq!(
            focused(&rt).as_deref(),
            Some("m-item-open-in-sub-item-new-tab"),
            "clicking {label} preserves submenu focus"
        );
    }

    // Secondary click on the disabled submenu item also does not activate or dismiss.
    rt.secondary_down(disabled_pt.0, disabled_pt.1);
    step(&mut rt);
    rt.secondary_up(disabled_pt.0, disabled_pt.1);
    step(&mut rt);
    assert!(rt.state.heard.is_empty());
    assert_eq!(rt.state.dismissed, 0);
    assert!(rt.state.menu.is_open());
    assert_eq!(rt.state.menu.submenu(), [1]);

    // Internal shield nodes must stay out of AccessKit.
    assert_no_internal_anchor_keys_in_a11y(&rt, &["m-shield", "m-item-open-in-sub-shield"]);

    // Enabled submenu items remain directly clickable after blocked interactions.
    tap(&mut rt, "m-item-open-in-sub-item-new-window");
    assert_eq!(rt.state.heard, ["new-window Some(4)"]);
    assert!(!rt.state.menu.is_open());
}

fn solid_pixels(rgba: [u8; 4]) -> rune::Pixels {
    let px = rune::Pixels::new();
    px.set(2, 2, rgba.repeat(4));
    px
}

fn has_live_descendant(rt: &Runtime<Host>, ancestor_key: &str, child_key: &str) -> bool {
    let segment = format!("/{ancestor_key}/");
    rt.elements().iter().any(|el| {
        !el.exiting
            && el.key.as_deref() == Some(child_key)
            && (el.path.contains(&segment) || el.path.starts_with(&format!("{ancestor_key}/")))
    })
}

#[test]
fn section_heading_and_item_pixel_icons_render_with_clean_accessibility() {
    use strata_kit::icons::IconName;

    let heading_px = solid_pixels([0x22, 0x88, 0xff, 0xff]);
    let action_px = solid_pixels([0x22, 0xcc, 0x66, 0xff]);
    let sub_px = solid_pixels([0xee, 0xaa, 0x22, 0xff]);

    let m = MenuModel::new()
        .section(
            Section::new([
                Item::new("sync", "Sync Now").icon(action_px),
                Item::submenu(
                    "more",
                    "More Options",
                    [Section::new([
                        Item::new("child", "Cloud Child").icon(IconName::Cloud)
                    ])],
                )
                .icon(sub_px),
                Item::new("plain", "Plain Action"),
            ])
            .labelled("MockCloud Sync")
            .icon(heading_px),
        )
        .section(Section::new([Item::new("other", "Other Action")]).labelled("Plain Provider"));
    let mut rt = opened_with(m);

    assert!(
        has_live_descendant(&rt, "m-label-section-MockCloud Sync", "heading-icon"),
        "section with heading icon must render heading-icon"
    );
    assert!(
        !has_live_descendant(&rt, "m-label-section-Plain Provider", "heading-icon"),
        "section without heading icon must not render heading-icon"
    );
    assert!(
        has_live_descendant(&rt, "m-item-sync", "icon")
            && !has_live_descendant(&rt, "m-item-sync", "icon-spacer"),
        "leaf item with pixel icon must render icon instead of icon-spacer"
    );
    assert!(
        has_live_descendant(&rt, "m-item-more", "icon")
            && !has_live_descendant(&rt, "m-item-more", "icon-spacer"),
        "submenu item with pixel icon must render icon instead of icon-spacer"
    );
    assert!(
        has_live_descendant(&rt, "m-item-plain", "icon-spacer")
            && !has_live_descendant(&rt, "m-item-plain", "icon"),
        "item without icon in a menu with icons must keep icon-spacer alignment"
    );

    // Heading and row icons stay hidden from AccessKit; section label and row names stay clean.
    assert_no_internal_anchor_keys_in_a11y(&rt, &["heading-icon", "icon", "icon-spacer"]);
    let mut stack = vec![rt.accessibility_json()];
    let mut heading_node = None;
    let mut sync_node = None;
    while let Some(node) = stack.pop() {
        if node["key"] == "m-label-section-MockCloud Sync" {
            heading_node = Some(node.clone());
        }
        if node["key"] == "m-item-sync" {
            sync_node = Some(node.clone());
        }
        if let Some(children) = node["children"].as_array() {
            stack.extend(children.iter().cloned());
        }
    }
    let heading_node = heading_node.expect("section heading in AccessKit");
    let heading_children = heading_node["children"]
        .as_array()
        .map_or(0, std::vec::Vec::len);
    assert!(
        heading_children <= 1,
        "heading icon must stay a11y_hidden so AccessKit sees only the heading text: {heading_node}"
    );
    let sync_node = sync_node.expect("sync menu item in AccessKit");
    assert_eq!(sync_node["name"], "Sync Now");

    tap(&mut rt, "m-item-sync");
    assert_eq!(rt.state.heard, ["sync Some(4)"]);
    assert!(!rt.state.menu.is_open());
}

#[test]
fn menu_icon_equality_and_heading_width_track_icon_changes() {
    use strata_kit::icons::IconName;

    let px_a = solid_pixels([0x10, 0x20, 0x30, 0xff]);
    let px_b = solid_pixels([0x40, 0x50, 0x60, 0xff]);

    assert_eq!(
        MenuIcon::Pixels(px_a.clone()),
        MenuIcon::Pixels(px_a.clone())
    );
    assert_ne!(
        MenuIcon::Pixels(px_a.clone()),
        MenuIcon::Pixels(px_b.clone())
    );
    assert_ne!(
        MenuIcon::Named(IconName::Cloud),
        MenuIcon::Pixels(px_a.clone())
    );
    assert_ne!(
        MenuIcon::Named(IconName::Cloud),
        MenuIcon::Named(IconName::Smartphone)
    );

    let plain_section =
        Section::new([Item::new("a", "A")]).labelled("Very Long Cloud Provider Heading");
    let icon_section_a = plain_section.clone().icon(px_a.clone());
    let icon_section_b = plain_section.clone().icon(px_b);
    assert_ne!(plain_section, icon_section_a);
    assert_ne!(icon_section_a, icon_section_b);
    assert_eq!(icon_section_a, plain_section.clone().icon(px_a));

    let look = Look::fallback(false);
    let plain_w = MenuModel::new().section(plain_section).width(&look);
    let icon_w = MenuModel::new().section(icon_section_a).width(&look);
    assert!(
        icon_w > plain_w,
        "heading icon must reserve extra width for long section labels ({icon_w} <= {plain_w})"
    );
}

#[test]
fn before_keys_intercepts_custom_navigation_and_dismiss_while_preserving_menu_keys() {
    struct HookHost {
        look: Look,
        menu: ContextMenuState,
        heard: Vec<String>,
        dismissed: u32,
    }

    fn hook_view(s: &HookHost, _: &mut Cx<HookHost>) -> El {
        let mut layer = Vec::new();
        let m = ContextMenu::new("m", |s: &HookHost| &s.menu, |s: &mut HookHost| &mut s.menu)
            .name("Hooked")
            .before_keys(
                |s: &mut HookHost, ev: &KeyEvent, tx: &mut rune::Tx| match &ev.key {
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
            )
            .on_intent(|s: &mut HookHost, intent, _| match intent {
                MenuIntent::Activate { action, .. } => s.heard.push(action.to_string()),
            })
            .on_dismiss(|s: &mut HookHost, _| s.dismissed += 1)
            .build(s, &s.look, &mut layer);
        col()
            .w_full()
            .h_full()
            .child(
                row()
                    .key("opener")
                    .label("Opener")
                    .size(40.0, 20.0)
                    .focusable(true)
                    .on_press(|_: &mut HookHost| {}),
            )
            .child(m)
            .children(layer)
    }

    let mut rt = Runtime::new(
        HookHost {
            look: Look::fallback(false),
            menu: ContextMenuState::new(),
            heard: Vec::new(),
            dismissed: 0,
        },
        hook_view,
        (W, H),
        Env::default(),
    );
    rt.update(|_, tx| tx.focus("opener", true));
    rt.frame(1.0 / 60.0);

    let open_menu = |rt: &mut Runtime<HookHost>| {
        rt.update(|s, _| {
            s.menu.open(
                MenuTarget::Background,
                Point::new(100.0, 60.0),
                MenuModel::new().section(Section::new([
                    Item::new("first", "First"),
                    Item::new("second", "Second"),
                    Item::new("third", "Third"),
                ])),
            );
        });
        rt.frame(1.0 / 60.0);
        rt.frame(1.0 / 60.0);
    };

    let focused_key = |rt: &Runtime<HookHost>| {
        rt.elements()
            .into_iter()
            .find(|e| e.focused && !e.exiting)
            .and_then(|e| e.key)
    };

    let send = |rt: &mut Runtime<HookHost>, key: Key| {
        rt.key(KeyEvent {
            key,
            mods: Mods::default(),
        });
        for _ in 0..4 {
            rt.frame(1.0 / 60.0);
        }
    };

    // Custom keys move focus through items and Enter still activates the focused item.
    open_menu(&mut rt);
    assert_eq!(focused_key(&rt).as_deref(), Some("m-item-first"));
    send(&mut rt, Key::Text("j".into()));
    assert_eq!(focused_key(&rt).as_deref(), Some("m-item-second"));
    send(&mut rt, Key::Text("j".into()));
    assert_eq!(focused_key(&rt).as_deref(), Some("m-item-third"));
    send(&mut rt, Key::Text("k".into()));
    assert_eq!(focused_key(&rt).as_deref(), Some("m-item-second"));
    send(&mut rt, Key::Enter);
    assert!(!rt.state.menu.is_open());
    assert_eq!(rt.state.heard, ["second"]);
    assert_eq!(focused_key(&rt).as_deref(), Some("opener"));

    // Custom Backspace dismisses the menu and returns focus to the opener.
    open_menu(&mut rt);
    send(&mut rt, Key::Backspace);
    assert!(!rt.state.menu.is_open());
    assert_eq!(rt.state.dismissed, 1);
    assert_eq!(focused_key(&rt).as_deref(), Some("opener"));
}

fn back_history_fixture(count: usize) -> MenuModel {
    let items = (0..count).map(|i| {
        Item::new(format!("back-{i}"), format!("dir-{i:02}"))
            .description(format!("~/workspace/dir-{i:02}"))
    });
    MenuModel::new()
        .header_line("BACK TO")
        .section(Section::new(items))
}

fn assert_header_pinned_above_scrollbar(rt: &Runtime<Host>) {
    let sep = live(rt, "m-sep-header").expect("header divider");
    let scroll = live(rt, "m-scroll").expect("scroll viewport");
    let bar = live(rt, "m-scrollbar").expect("scrollbar");
    let sep_bottom = sep.rect[1] + sep.rect[3];
    assert!(
        bar.opacity > 0.5,
        "overflowing menu shows scrollbar: opacity={}",
        bar.opacity
    );
    assert!(
        scroll.rect[1] >= sep_bottom - 0.5,
        "scroll viewport top ({}) must start below header divider bottom ({sep_bottom})",
        scroll.rect[1]
    );
    assert!(
        bar.rect[1] >= sep_bottom - 0.5,
        "scrollbar top ({}) must start below header divider bottom ({sep_bottom})",
        bar.rect[1]
    );
}

#[test]
fn max_height_caps_menu_pins_header_above_scrollbar_and_shrinks_short_lists() {
    const CAP: f32 = 400.0;
    let mut rt = runtime_sized(1200.0, 760.0);
    rt.update(|s, _| s.menu_max_height = Some(CAP));
    step(&mut rt);

    open_at(&mut rt, Point::new(207.0, 66.0), back_history_fixture(20));
    let menu = live(&rt, "m-menu").expect("capped menu");
    let header_before = live(&rt, "m-header").expect("pinned header").rect;
    assert!(
        menu.rect[3] <= CAP + 0.5 && menu.rect[3] >= CAP - 1.0,
        "20-item menu should clamp to {CAP} px cap, got {}",
        menu.rect[3]
    );
    assert_header_pinned_above_scrollbar(&rt);

    // Pressing on the pinned header keeps the menu open instead of dismissing it.
    tap(&mut rt, "m-header-0");
    assert!(rt.state.menu.is_open(), "header press keeps menu open");

    // End scrolls down to the last entry while the pinned header stays stationary.
    key(&mut rt, Key::End);
    assert_eq!(focused(&rt).as_deref(), Some("m-item-back-19"));
    assert!(
        scroll_y(&rt, "m-scroll") > 10.0,
        "End scrolls overflowing list: scroll_y={}",
        scroll_y(&rt, "m-scroll")
    );
    let header_after = live(&rt, "m-header").expect("header after scroll").rect;
    assert!(
        (header_after[1] - header_before[1]).abs() < 0.5,
        "header Y must stay pinned on scroll ({} vs {})",
        header_before[1],
        header_after[1]
    );
    key(&mut rt, Key::Enter);
    assert!(!rt.state.menu.is_open());
    assert_eq!(rt.state.heard, ["back-19 Some(4)"]);

    // Short list shrinks to content height rather than forcing 400 px of empty space.
    open_at(&mut rt, Point::new(207.0, 66.0), back_history_fixture(3));
    let short_menu = live(&rt, "m-menu").expect("short menu");
    let short_bar = live(&rt, "m-scrollbar").expect("short scrollbar");
    let expected_h = content_height(&rt, "m");
    assert!(
        expected_h < 250.0 && (short_menu.rect[3] - expected_h).abs() < 0.5,
        "short list shrinks to content ({} vs {expected_h})",
        short_menu.rect[3]
    );
    assert_eq!(
        short_bar.opacity, 0.0,
        "short list hides scrollbar under max_height"
    );
}

#[test]
fn max_height_still_clamps_to_short_window_margins_and_reaches_last_item() {
    const WIN_H: f32 = 280.0;
    const MARGIN: f32 = 8.0;

    let mut rt = runtime_sized(1200.0, WIN_H);
    rt.update(|s, _| s.menu_max_height = Some(400.0));
    step(&mut rt);

    open_at(&mut rt, Point::new(207.0, 66.0), back_history_fixture(20));
    let menu = live(&rt, "m-menu").expect("window-clamped menu");
    assert!(
        menu.rect[3] <= WIN_H - 2.0 * MARGIN + 0.5,
        "short window clamps below 400 px cap: height={}",
        menu.rect[3]
    );
    assert!(
        menu.rect[1] >= MARGIN && menu.rect[1] + menu.rect[3] <= WIN_H - MARGIN + 0.5,
        "menu must stay within vertical window margins: rect={:?}",
        menu.rect
    );
    assert_header_pinned_above_scrollbar(&rt);

    key(&mut rt, Key::End);
    assert_eq!(focused(&rt).as_deref(), Some("m-item-back-19"));
    key(&mut rt, Key::Enter);
    assert!(!rt.state.menu.is_open());
    assert_eq!(rt.state.heard, ["back-19 Some(4)"]);
}

fn center(rt: &Runtime<Host>, key: &str) -> (f32, f32) {
    let [x, y, w, h] = live(rt, key)
        .unwrap_or_else(|| panic!("no live element {key}"))
        .rect;
    (x + w * 0.5, y + h * 0.5)
}

fn move_to(rt: &mut Runtime<Host>, key: &str) {
    let (x, y) = center(rt, key);
    rt.pointer_move(x, y);
}

fn hover_submenu_model() -> MenuModel {
    MenuModel::new().section(Section::new([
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
            "disabled-sub",
            "Unavailable…",
            [Section::new([Item::new("never", "Never")])],
        )
        .enabled(false),
        Item::new("copy", "Copy"),
        Item::new("locked", "Locked").enabled(false),
    ]))
}

#[test]
fn hovering_a_submenu_row_opens_after_delay_cancels_on_early_leave_and_switches_siblings() {
    let mut rt = opened_with(hover_submenu_model());

    // Passing briefly over a submenu row and leaving before the delay expires opens nothing.
    move_to(&mut rt, "m-item-open-in");
    rt.frame(0.08);
    assert!(rt.state.menu.submenu().is_empty(), "not yet due at 80 ms");
    assert!(
        rt.wake_deadline().is_some(),
        "pending hover delay schedules a wake"
    );
    rt.pointer_move(550.0, 350.0);
    rt.frame(0.5);
    assert!(
        rt.state.menu.submenu().is_empty(),
        "leaving before delay cancels pending open"
    );

    // Moving onto Open in… and advancing virtual time in a single step_ms-style frame opens it.
    move_to(&mut rt, "m-item-open-in");
    rt.frame(0.5);
    assert_eq!(rt.state.menu.submenu(), [1]);
    assert!(live(&rt, "m-item-open-in-sub-item-new-tab").is_some());
    assert!(live(&rt, "m-item-open-in-sub-item-new-window").is_some());

    // Moving onto a different submenu row switches cleanly after the hover delay.
    move_to(&mut rt, "m-item-send");
    rt.frame(0.08);
    assert_eq!(
        rt.state.menu.submenu(),
        [1],
        "brief crossing over sibling submenu keeps Open in… open"
    );
    rt.frame(0.2);
    assert_eq!(rt.state.menu.submenu(), [2]);
    assert!(live(&rt, "m-item-send-sub-item-desktop").is_some());
    assert!(live(&rt, "m-item-open-in-sub-menu").is_none());
    assert!(rt.live_only_warnings().is_empty());
}

#[test]
fn diagonal_move_into_submenu_keeps_it_open_while_resting_on_sibling_or_disabled_row_closes_it() {
    let mut rt = opened_with(hover_submenu_model());

    // Hovering a disabled submenu row never opens it.
    move_to(&mut rt, "m-item-disabled-sub");
    rt.frame(0.5);
    assert!(
        rt.state.menu.submenu().is_empty(),
        "disabled submenu row must never open on hover"
    );

    // Open Open in… by hover, then move diagonally across Copy and into the open submenu panel.
    move_to(&mut rt, "m-item-open-in");
    rt.frame(0.25);
    assert_eq!(rt.state.menu.submenu(), [1]);
    move_to(&mut rt, "m-item-copy");
    rt.frame(0.08);
    assert_eq!(
        rt.state.menu.submenu(),
        [1],
        "brief diagonal pass over Copy preserves the open submenu"
    );
    move_to(&mut rt, "m-item-open-in-sub-item-new-window");
    rt.frame(0.5);
    assert_eq!(
        rt.state.menu.submenu(),
        [1],
        "entering the open submenu cancels the pending sibling close"
    );

    // Resting on a sibling leaf row closes the open submenu.
    move_to(&mut rt, "m-item-copy");
    rt.frame(0.25);
    assert!(
        rt.state.menu.submenu().is_empty(),
        "resting on Copy closes the submenu"
    );

    // Resting on a disabled sibling row also closes an open submenu without opening anything.
    move_to(&mut rt, "m-item-open-in");
    rt.frame(0.25);
    assert_eq!(rt.state.menu.submenu(), [1]);
    move_to(&mut rt, "m-item-locked");
    rt.frame(0.25);
    assert!(
        rt.state.menu.submenu().is_empty(),
        "resting on a disabled sibling closes the open submenu"
    );
    assert!(rt.live_only_warnings().is_empty());
}

#[test]
fn keyboard_navigation_and_click_toggle_are_never_disrupted_by_stationary_pointer() {
    let mut rt = opened_with(hover_submenu_model());

    // 1. Keyboard Left closing a hover-opened submenu keeps it closed under a stationary pointer.
    move_to(&mut rt, "m-item-open-in");
    rt.frame(0.25);
    assert_eq!(rt.state.menu.submenu(), [1]);
    key(&mut rt, Key::Right);
    assert_eq!(
        focused(&rt).as_deref(),
        Some("m-item-open-in-sub-item-new-tab")
    );
    key(&mut rt, Key::Left);
    assert!(rt.state.menu.submenu().is_empty());
    rt.frame(0.5);
    assert!(
        rt.state.menu.submenu().is_empty(),
        "stationary pointer over Open in… must not reopen after Left"
    );

    // 2. Pending hover-open is also suppressed if keyboard Right+Left happens before delay elapses.
    move_to(&mut rt, "m-item-copy");
    rt.frame(0.02);
    move_to(&mut rt, "m-item-open-in");
    rt.frame(0.05);
    assert!(rt.state.menu.submenu().is_empty());
    key(&mut rt, Key::Right);
    assert_eq!(rt.state.menu.submenu(), [1]);
    key(&mut rt, Key::Left);
    assert!(rt.state.menu.submenu().is_empty());
    rt.frame(0.5);
    assert!(
        rt.state.menu.submenu().is_empty(),
        "pending Open in… hover must not reopen after Left while pointer stays still"
    );

    // 3. Pending sibling hover is suppressed once keyboard takes over, and clears on pointer move.
    move_to(&mut rt, "m-item-copy");
    rt.frame(0.05);
    key(&mut rt, Key::Up);
    key(&mut rt, Key::Up);
    key(&mut rt, Key::Right);
    assert_eq!(rt.state.menu.submenu(), [1]);
    assert_eq!(
        focused(&rt).as_deref(),
        Some("m-item-open-in-sub-item-new-tab")
    );
    rt.frame(0.5);
    assert_eq!(
        rt.state.menu.submenu(),
        [1],
        "pending Copy hover must not close keyboard-opened submenu while pointer is still"
    );

    // Moving the pointer to another row re-enables hover even inside a single coarse frame.
    move_to(&mut rt, "m-item-send");
    rt.frame(0.5);
    assert_eq!(rt.state.menu.submenu(), [2]);

    // 4. Clicking opens immediately before the hover delay and toggles closed cleanly.
    move_to(&mut rt, "m-item-open-in");
    rt.frame(0.02);
    tap(&mut rt, "m-item-open-in");
    assert_eq!(rt.state.menu.submenu(), [1], "click opens immediately");
    tap(&mut rt, "m-item-open-in");
    assert!(
        rt.state.menu.submenu().is_empty(),
        "second click toggles closed"
    );
    rt.frame(0.5);
    assert!(
        rt.state.menu.submenu().is_empty(),
        "stationary pointer after click-close does not reopen"
    );
    assert!(rt.live_only_warnings().is_empty());
}

#[test]
fn hover_opens_and_closes_nested_submenus_at_each_depth() {
    let mut rt = opened_with(nested(true));

    // Depth 0 -> Depth 1 -> Depth 2 by hover.
    move_to(&mut rt, "m-item-send");
    rt.frame(0.25);
    assert_eq!(rt.state.menu.submenu(), [1]);
    move_to(&mut rt, "m-item-send-sub-item-more");
    rt.frame(0.25);
    assert_eq!(rt.state.menu.submenu(), [1, 1]);
    assert!(live(&rt, "m-item-send-sub-item-more-sub-item-x").is_some());

    // Brief diagonal crossing over depth-1 sibling Mail into depth-2 panel keeps depth 2 open.
    move_to(&mut rt, "m-item-send-sub-item-mail");
    rt.frame(0.08);
    assert_eq!(rt.state.menu.submenu(), [1, 1]);
    move_to(&mut rt, "m-item-send-sub-item-more-sub-item-y");
    rt.frame(0.5);
    assert_eq!(rt.state.menu.submenu(), [1, 1]);

    // Resting on depth-1 sibling Mail closes only depth 2, keeping depth 1 open.
    move_to(&mut rt, "m-item-send-sub-item-mail");
    rt.frame(0.25);
    assert_eq!(rt.state.menu.submenu(), [1]);
    assert!(live(&rt, "m-item-send-sub-item-more-sub-menu").is_none());

    // Resting on depth-0 sibling Copy closes depth 1.
    move_to(&mut rt, "m-item-copy");
    rt.frame(0.25);
    assert!(rt.state.menu.submenu().is_empty());
    assert!(rt.live_only_warnings().is_empty());
}

#[test]
fn wheel_handoff_scrolls_only_handoff_viewports_while_plain_context_menu_stays_open() {
    use std::cell::Cell;
    use std::rc::Rc;

    use rune::{GesturePhase, ScrollSpec, WheelEvent, el};

    use crate::scroll::WheelHandoff;

    struct WheelHost {
        look: Look,
        menu: ContextMenuState,
        handoff: bool,
        dismissed: u32,
        sidebar_y: Rc<Cell<f32>>,
        listing_y: Rc<Cell<f32>>,
    }

    fn wheel_view(s: &WheelHost, cx: &mut Cx<WheelHost>) -> El {
        let mut layer = Vec::new();
        let sidebar_y = s.sidebar_y.clone();
        let listing_y = s.listing_y.clone();
        let sidebar = col()
            .key("sidebar-scroll")
            .w(180.0)
            .h(H)
            .scroll(ScrollSpec {
                stick_bottom: false,
            })
            .on_scroll_offset(move |pos| sidebar_y.set(pos.offset[1]))
            .child(el().w_full().h(H * 4.0));
        let listing = col()
            .key("listing-scroll")
            .w(W - 180.0)
            .h(H)
            .scroll(ScrollSpec {
                stick_bottom: false,
            })
            .on_scroll_offset(move |pos| listing_y.set(pos.offset[1]))
            .child(el().w_full().h(H * 4.0));
        let mut menu = ContextMenu::new(
            "m",
            |s: &WheelHost| &s.menu,
            |s: &mut WheelHost| &mut s.menu,
        )
        .name("History")
        .max_height(140.0)
        .on_dismiss(|s: &mut WheelHost, _| s.dismissed += 1);
        if s.handoff {
            let listing_rect = cx.window_layout("listing-scroll");
            let viewports = listing_rect
                .map(|rect| vec![("listing-scroll".to_owned(), rect)])
                .unwrap_or_default();
            menu = menu.wheel_handoff(WheelHandoff::new(listing_rect, viewports));
        }
        let trigger = menu.build(s, &s.look, &mut layer);
        rune_kit::root(
            row()
                .size(W, H)
                .child(sidebar)
                .child(listing)
                .child(trigger),
            layer,
        )
    }

    let sidebar_y = Rc::new(Cell::new(0.0));
    let listing_y = Rc::new(Cell::new(0.0));
    let mut rt = Runtime::new(
        WheelHost {
            look: Look::fallback(false),
            menu: ContextMenuState::new(),
            handoff: true,
            dismissed: 0,
            sidebar_y: sidebar_y.clone(),
            listing_y: listing_y.clone(),
        },
        wheel_view,
        (W, H),
        Env::new(false, 1.0),
    );
    let tick = |rt: &mut Runtime<WheelHost>| {
        for _ in 0..4 {
            rt.frame(1.0 / 60.0);
        }
    };
    let wheel_down = |rt: &mut Runtime<WheelHost>, x: f32, y: f32| {
        rt.wheel_event(
            WheelEvent::new(0.0, -120.0)
                .at(x, y)
                .phase(GesturePhase::Began),
        );
        rt.wheel_event(
            WheelEvent::new(0.0, 0.0)
                .at(x, y)
                .phase(GesturePhase::Ended),
        );
        tick(rt);
    };
    let tall_model = || {
        MenuModel::new().section(Section::new(
            (0..20).map(|i| Item::new(format!("entry-{i}"), format!("Entry {i}"))),
        ))
    };

    rt.frame(0.0);
    tick(&mut rt);

    // 1. Wheel inside the overflowing handoff menu scrolls the menu without closing it.
    rt.update(|s, tx| {
        s.menu.open(
            MenuTarget::Background,
            Point::new(200.0, 20.0),
            tall_model(),
        );
        tx.focus("m-item-entry-0", false);
    });
    tick(&mut rt);
    let item0_before = rt
        .elements()
        .into_iter()
        .find(|e| !e.exiting && e.key.as_deref() == Some("m-item-entry-0"))
        .expect("entry 0")
        .rect[1];
    let menu_rect = rt
        .elements()
        .into_iter()
        .find(|e| !e.exiting && e.key.as_deref() == Some("m-menu"))
        .expect("menu surface")
        .visible;
    wheel_down(
        &mut rt,
        menu_rect[0] + menu_rect[2] / 2.0,
        menu_rect[1] + menu_rect[3] / 2.0,
    );
    assert!(rt.state.menu.is_open(), "wheel inside menu keeps it open");
    let item0_after = rt
        .elements()
        .into_iter()
        .find(|e| !e.exiting && e.key.as_deref() == Some("m-item-entry-0"))
        .expect("entry 0 after scroll")
        .rect[1];
    assert!(
        item0_after < item0_before,
        "wheel inside menu scrolls its items ({item0_before} -> {item0_after})"
    );
    assert_eq!(sidebar_y.get(), 0.0, "sidebar does not scroll");
    assert_eq!(listing_y.get(), 0.0, "listing does not scroll");

    // 2. Wheel outside over the scrollable sidebar closes the menu without scrolling the sidebar.
    wheel_down(&mut rt, 60.0, 200.0);
    assert!(!rt.state.menu.is_open(), "wheel over sidebar closes menu");
    assert_eq!(rt.state.dismissed, 1);
    assert_eq!(
        sidebar_y.get(),
        0.0,
        "wheel over sidebar does not scroll it"
    );
    assert_eq!(
        listing_y.get(),
        0.0,
        "wheel over sidebar does not scroll listing"
    );

    // 3. Wheel outside over the listing closes the menu and forwards the tick to the listing.
    rt.update(|s, tx| {
        s.menu.open(
            MenuTarget::Background,
            Point::new(200.0, 20.0),
            tall_model(),
        );
        tx.focus("m-item-entry-0", false);
    });
    tick(&mut rt);
    wheel_down(&mut rt, 450.0, 250.0);
    assert!(!rt.state.menu.is_open(), "wheel over listing closes menu");
    assert_eq!(rt.state.dismissed, 2);
    assert!(
        listing_y.get() > 0.0,
        "wheel over listing forwards and scrolls listing: {}",
        listing_y.get()
    );
    assert_eq!(sidebar_y.get(), 0.0, "sidebar remains unmoved");

    // 4. Without wheel_handoff, a standard context menu stays open and blocks outside wheels.
    let listing_before = listing_y.get();
    rt.update(|s, _| {
        s.handoff = false;
        s.menu.open(
            MenuTarget::Background,
            Point::new(200.0, 20.0),
            tall_model(),
        );
    });
    tick(&mut rt);
    wheel_down(&mut rt, 450.0, 250.0);
    assert!(
        rt.state.menu.is_open(),
        "standard context menu without wheel_handoff stays open on outside wheel"
    );
    assert_eq!(
        listing_y.get(),
        listing_before,
        "standard context menu blocks outside wheel scrolling"
    );
}

fn wheel_scroll_down(rt: &mut Runtime<Host>, scroll_key: &str) {
    use rune::{GesturePhase, WheelEvent};

    let viewport =
        live(rt, scroll_key).unwrap_or_else(|| panic!("scroll viewport {scroll_key} not mounted"));
    let [x, y, w, h] = viewport.rect;
    let (cx, cy) = (x + w / 2.0, y + h / 2.0);
    rt.wheel_event(
        WheelEvent::new(0.0, -100.0)
            .at(cx, cy)
            .phase(GesturePhase::Began),
    );
    rt.wheel_event(
        WheelEvent::new(0.0, 0.0)
            .at(cx, cy)
            .phase(GesturePhase::Ended),
    );
    step(rt);
}

fn tall_submenu_items(prefix: &str, count: usize, child: Option<Item>) -> Vec<Item> {
    let mut items: Vec<Item> = (0..count)
        .map(|i| Item::new(format!("{prefix}-{i}"), format!("App {prefix} {i}")))
        .collect();
    if let Some(child) = child {
        items.push(child);
    }
    items
}

#[test]
fn update_model_preserves_submenu_scroll_offset_and_bar_across_section_shifts() {
    let initial = MenuModel::new()
        .section(Section::new([Item::new("open", "Open")]))
        .section(Section::new([Item::submenu(
            "open-with",
            "Open With…",
            [Section::new(tall_submenu_items("app", 12, None))],
        )]));
    let mut rt = runtime_sized(480.0, 160.0);
    open_at(&mut rt, Point::new(20.0, 20.0), initial);
    tap(&mut rt, "m-item-open-with");
    assert_eq!(rt.state.menu.submenu(), [1]);

    wheel_scroll_down(&mut rt, "m-item-open-with-sub-scroll");
    let offset_before = scroll_y(&rt, "m-item-open-with-sub-scroll");
    assert!(
        offset_before > 10.0,
        "submenu must scroll before model update, got {offset_before}"
    );
    let bar_before = rt.state.menu.scroll_bar(1);

    // Insert a provider section before Open With… (shifting its index 1 -> 3) and update its items.
    let updated = MenuModel::new()
        .section(Section::new([Item::new("open", "Open")]))
        .section(
            Section::new([
                Item::new("provider:0:sync", "Sync Now"),
                Item::new("provider:0:pin", "Pin Offline"),
            ])
            .labelled("Cloud"),
        )
        .section(Section::new([Item::submenu(
            "open-with",
            "Open With…",
            [Section::new(tall_submenu_items("app", 13, None))],
        )]));
    rt.update(|s, _| s.menu.update_model(updated));
    step(&mut rt);

    assert_eq!(
        rt.state.menu.submenu(),
        [3],
        "open submenu index tracks section insertion before it"
    );
    assert!(
        bar_before.same_handle(&rt.state.menu.scroll_bar(1)),
        "surviving submenu must keep its existing scroll Bar handle"
    );
    let offset_after = scroll_y(&rt, "m-item-open-with-sub-scroll");
    assert!(
        (offset_after - offset_before).abs() < 1.0,
        "submenu scroll offset must be preserved across model update: before={offset_before} after={offset_after}"
    );

    // Disabling an open submenu closes it cleanly and drains its scroll bar.
    let disabled = MenuModel::new().section(Section::new([Item::submenu(
        "open-with",
        "Open With…",
        [Section::new(tall_submenu_items("app", 13, None))],
    )
    .enabled(false)]));
    rt.update(|s, _| s.menu.update_model(disabled));
    step(&mut rt);
    assert!(rt.state.menu.submenu().is_empty());
    assert_eq!(rt.state.menu.scroll_bar_count(), 1);
    assert!(live(&rt, "m-item-open-with-sub-menu").is_none());
}

#[test]
fn update_model_truncates_only_missing_child_preserving_parent_submenu_scroll() {
    let child = Item::submenu(
        "details",
        "Details",
        [Section::new([Item::new("info", "Inspect")])],
    );
    let initial = MenuModel::new().section(Section::new([Item::submenu(
        "availability",
        "Offline availability",
        [Section::new(tall_submenu_items("opt", 12, Some(child)))],
    )]));
    let mut rt = runtime_sized(520.0, 160.0);
    open_at(&mut rt, Point::new(20.0, 20.0), initial);
    tap(&mut rt, "m-item-availability");
    wheel_scroll_down(&mut rt, "m-item-availability-sub-scroll");
    let parent_offset_before = scroll_y(&rt, "m-item-availability-sub-scroll");
    assert!(parent_offset_before > 10.0);

    rt.update(|s, _| assert!(s.menu.open_submenu(&[0, 12])));
    step(&mut rt);
    assert_eq!(rt.state.menu.submenu(), [0, 12]);
    assert_eq!(rt.state.menu.scroll_bar_count(), 3);
    let parent_bar = rt.state.menu.scroll_bar(1);

    // Shift parent down by inserting a leading item and drop only the nested child branch.
    let updated = MenuModel::new().section(Section::new([
        Item::new("lead", "Leading"),
        Item::submenu(
            "availability",
            "Cloud availability",
            [Section::new(tall_submenu_items("opt", 12, None))],
        ),
    ]));
    rt.update(|s, _| s.menu.update_model(updated));
    step(&mut rt);

    assert_eq!(
        rt.state.menu.submenu(),
        [1],
        "only the missing deep child truncates while the parent submenu stays open"
    );
    assert_eq!(
        rt.state.menu.scroll_bar_count(),
        2,
        "only the removed child scroll bar is drained"
    );
    assert!(parent_bar.same_handle(&rt.state.menu.scroll_bar(1)));
    let parent_offset_after = scroll_y(&rt, "m-item-availability-sub-scroll");
    assert!(
        (parent_offset_after - parent_offset_before).abs() < 1.0,
        "parent submenu scroll offset stays intact: before={parent_offset_before} after={parent_offset_after}"
    );
    assert!(live(&rt, "m-item-availability-sub-item-details-sub-menu").is_none());
}

#[test]
fn update_model_remaps_anonymous_submenus_by_label_without_crossing_bars() {
    let initial = MenuModel::new().section(Section::new([
        Item::submenu("", "First", [Section::new([Item::new("a", "A")])]),
        Item::submenu("", "Second", [Section::new([Item::new("b", "B")])]),
    ]));
    let mut st = ContextMenuState::new();
    st.open(MenuTarget::Background, Point::default(), initial);
    assert!(st.open_submenu(&[1]));
    let second_bar = st.scroll_bar(1);

    // Removing "First" keeps "Second" open with its original scroll bar handle.
    let kept = MenuModel::new().section(Section::new([Item::submenu(
        "",
        "Second",
        [Section::new([Item::new("b", "B")])],
    )]));
    st.update_model(kept);
    assert_eq!(st.submenu(), [0]);
    assert!(second_bar.same_handle(&st.scroll_bar(1)));

    // Replacing "Second" with a differently labelled anonymous submenu closes it cleanly.
    let replaced = MenuModel::new().section(Section::new([Item::submenu(
        "",
        "Third",
        [Section::new([Item::new("c", "C")])],
    )]));
    st.update_model(replaced);
    assert!(st.submenu().is_empty());
    assert_eq!(st.scroll_bar_count(), 1);
}

#[test]
fn outside_secondary_click_dismisses_and_reposts_to_another_target() {
    struct RetargetHost {
        look: Look,
        menu: ContextMenuState,
        opened_for: Vec<u64>,
        dismissed: u32,
    }
    fn open_for(s: &mut RetargetHost, id: u64, at: Point) {
        s.opened_for.push(id);
        let model =
            MenuModel::new().section(Section::new([Item::new("open", format!("Open {id}"))]));
        s.menu.open(MenuTarget::Entry(EntryId::new(id)), at, model);
    }
    fn view(s: &RetargetHost, _: &mut Cx<RetargetHost>) -> El {
        let mut layer = Vec::new();
        let anchor = ContextMenu::new(
            "m",
            |s: &RetargetHost| &s.menu,
            |s: &mut RetargetHost| &mut s.menu,
        )
        .name("Target")
        .on_dismiss(|s: &mut RetargetHost, _| s.dismissed += 1)
        .build(s, &s.look, &mut layer);
        let root = col()
            .w_full()
            .h_full()
            .gap(16.0)
            .padding(20.0)
            .child(anchor)
            .child(
                rune::el()
                    .key("target-1")
                    .size(120.0, 32.0)
                    .on_secondary_press(|s: &mut RetargetHost, p, _| {
                        open_for(s, 1, Point::new(p.x, p.y));
                    }),
            )
            .child(
                rune::el()
                    .key("target-2")
                    .size(120.0, 32.0)
                    .on_secondary_press(|s: &mut RetargetHost, p, _| {
                        open_for(s, 2, Point::new(p.x, p.y));
                    }),
            );
        rune_kit::root(root, layer)
    }

    let mut rt = Runtime::new(
        RetargetHost {
            look: Look::fallback(false),
            menu: ContextMenuState::new(),
            opened_for: Vec::new(),
            dismissed: 0,
        },
        view,
        (W, H),
        Env::new(true, 1.0),
    );
    rt.frame(0.0);

    let click_secondary = |rt: &mut Runtime<RetargetHost>, key: &str| {
        let [x, y, w, h] = rt
            .elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some(key))
            .expect("target element")
            .rect;
        let (cx, cy) = (x + w / 2.0, y + h / 2.0);
        rt.secondary_down(cx, cy);
        rt.frame(1.0 / 60.0);
        rt.secondary_up(cx, cy);
        rt.frame(1.0 / 60.0);
    };

    click_secondary(&mut rt, "target-1");
    assert_eq!(rt.state.opened_for, [1]);
    assert!(rt.state.menu.is_open());

    // A single secondary click on target-2 dismisses target-1's menu and opens target-2's.
    click_secondary(&mut rt, "target-2");
    assert_eq!(rt.state.dismissed, 1);
    assert_eq!(rt.state.opened_for, [1, 2]);
    assert_eq!(
        rt.state.menu.target().and_then(MenuTarget::entry),
        Some(EntryId::new(2))
    );
}
