// SPDX-License-Identifier: MIT

use rune::{Cx, El, Env, Key, KeyEvent, Mods, Runtime, el, row};
use strata_kit::look::Look;

use super::{LIST_KEY, ShelfDrawer, ShelfIntent, ShelfRow, ShelfState};
use crate::contract::{EntryId, EntryKind, ListEntry};

const DT: f64 = 1.0 / 60.0;
const PHOTOS: u64 = 1;
const NOTES: u64 = 2;
const TODO: u64 = 3;

struct Host {
    shelf: ShelfState,
    look: Look,
    /// Whether the host has somewhere to copy to, and to move to.
    allows: (bool, bool),
    heard: Vec<String>,
}

fn shelf_row(id: u64, name: &str, kind: EntryKind) -> ShelfRow {
    ShelfRow {
        entry: ListEntry::new(EntryId::new(id), name, kind, ""),
        origin: "~/Documents".into(),
        detail: "1.2 kB".into(),
        described: "~/Documents, 1.2 kB".into(),
    }
}

fn three_rows() -> Vec<ShelfRow> {
    vec![
        shelf_row(PHOTOS, "Photos", EntryKind::Folder),
        shelf_row(NOTES, "notes.txt", EntryKind::File),
        shelf_row(TODO, "todo.md", EntryKind::File),
    ]
}

fn ids(ids: &[EntryId]) -> Vec<u64> {
    ids.iter().map(|id| id.get()).collect()
}

fn said(intent: &ShelfIntent) -> String {
    match intent {
        ShelfIntent::Reveal(id) => format!("reveal {}", id.get()),
        ShelfIntent::TakeOut(taken) => format!("take out {:?}", ids(taken)),
        ShelfIntent::BeginDrag(dragged, _) => format!("drag {:?}", ids(dragged)),
        ShelfIntent::Close => "close".into(),
        ShelfIntent::Empty => "empty".into(),
        ShelfIntent::CopyHere => "copy here".into(),
        ShelfIntent::MoveHere => "move here".into(),
        ShelfIntent::Leave => "leave".into(),
        ShelfIntent::Dropped(_) => "dropped".into(),
    }
}

fn view(s: &Host, _: &mut Cx<Host>) -> El {
    let drawer = ShelfDrawer::new(
        |s: &Host| &s.shelf,
        |s: &mut Host| &mut s.shelf,
        |s: &Host| &s.look,
    )
    .transfers(s.allows.0, s.allows.1)
    .on_intent(|s: &mut Host, intent, _| s.heard.push(said(&intent)));
    row()
        .size(720.0, 420.0)
        .child(el().grow(1.0).h_full())
        .child(drawer.build(s))
}

fn mount(rows: Vec<ShelfRow>, allows: (bool, bool)) -> Runtime<Host> {
    let mut shelf = ShelfState::new();
    shelf.set_open(true);
    shelf.set_rows(rows);
    let host = Host {
        shelf,
        look: Look::fallback(false),
        allows,
        heard: Vec::new(),
    };
    let mut rt = Runtime::new(host, view, (720.0, 420.0), Env::new(false, 1.0));
    frames(&mut rt, 5);
    rt
}

fn frames(rt: &mut Runtime<Host>, n: usize) {
    for _ in 0..n {
        rt.frame(DT);
    }
}

fn press(rt: &mut Runtime<Host>, key: Key, mods: Mods) {
    rt.key(KeyEvent { key, mods });
    frames(rt, 3);
}

fn centre(rt: &Runtime<Host>, finds: impl Fn(&rune::ElementInfo) -> bool) -> (f32, f32) {
    let [x, y, w, h] = rt
        .elements()
        .into_iter()
        .find(|element| finds(element))
        .expect("the element is drawn")
        .rect;
    (x + w / 2.0, y + h / 2.0)
}

fn click(rt: &mut Runtime<Host>, (x, y): (f32, f32)) {
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.frame(DT);
    rt.pointer_up(x, y);
    frames(rt, 3);
}

fn click_row(rt: &mut Runtime<Host>, name: &str) {
    let at = centre(rt, |element| element.label.as_deref() == Some(name));
    click(rt, at);
}

fn click_key(rt: &mut Runtime<Host>, key: &str) {
    let at = centre(rt, |element| element.key.as_deref() == Some(key));
    click(rt, at);
}

fn drag_row(rt: &mut Runtime<Host>, name: &str) {
    let (x, y) = centre(rt, |element| element.label.as_deref() == Some(name));
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.frame(DT);
    for travel in [30.0, 60.0] {
        rt.pointer_move(x - travel, y);
        rt.frame(DT);
    }
    rt.pointer_up(x - 60.0, y);
    frames(rt, 3);
}

fn shift() -> Mods {
    Mods {
        shift: true,
        ..Mods::default()
    }
}

#[test]
fn a_click_selects_and_the_keyboard_reveals_leaves_and_takes_out() {
    let mut rt = mount(three_rows(), (true, true));

    // A click on a folder only selects it: opening it would leave the folder being browsed.
    click_row(&mut rt, "Photos");
    assert_eq!(rt.state.heard, Vec::<String>::new());
    assert_eq!(ids(&rt.state.shelf.selected()), [PHOTOS]);

    press(&mut rt, Key::Enter, Mods::default());
    assert_eq!(rt.state.heard, ["reveal 1"]);

    press(&mut rt, Key::Down, shift());
    click_key(&mut rt, "shelf-take-out");
    assert_eq!(rt.state.heard, ["reveal 1", "take out [1, 2]"]);

    click_row(&mut rt, "todo.md");
    press(&mut rt, Key::Left, Mods::default());
    assert_eq!(rt.state.heard.last().map(String::as_str), Some("leave"));

    click_key(&mut rt, "shelf-empty");
    click_key(&mut rt, "shelf-close");
    assert_eq!(rt.state.heard[3..], ["empty", "close"]);
}

#[test]
fn a_drag_carries_the_selection_the_pressed_row_is_part_of() {
    let mut rt = mount(three_rows(), (true, true));
    click_row(&mut rt, "Photos");
    press(&mut rt, Key::Down, shift());

    drag_row(&mut rt, "notes.txt");
    assert_eq!(rt.state.heard, ["drag [1, 2]"]);

    // A row outside the selection is dragged alone and becomes the selection.
    drag_row(&mut rt, "todo.md");
    assert_eq!(rt.state.heard, ["drag [1, 2]", "drag [3]"]);
    assert_eq!(ids(&rt.state.shelf.selected()), [TODO]);
}

#[test]
fn copy_and_move_run_only_where_the_host_has_somewhere_to_put_the_items() {
    for (rows, allows, heard) in [
        (three_rows(), (true, true), vec!["copy here", "move here"]),
        (three_rows(), (true, false), vec!["copy here"]),
        (three_rows(), (false, true), vec!["move here"]),
        (three_rows(), (false, false), vec![]),
        (Vec::new(), (true, true), vec![]),
    ] {
        let mut rt = mount(rows, allows);
        click_key(&mut rt, "shelf-copy-here");
        click_key(&mut rt, "shelf-move-here");
        assert_eq!(rt.state.heard, heard, "allows {allows:?}");
    }
}

#[test]
fn rows_that_leave_hand_the_cursor_on_and_keep_what_stays_selected() {
    let mut shelf = ShelfState::new();
    shelf.set_rows(three_rows());
    assert_eq!(shelf.targets(), Vec::<EntryId>::new());

    // The keyboard arriving puts the cursor on the first row, and a command acts on it.
    shelf.enter();
    assert_eq!(ids(&shelf.targets()), [PHOTOS]);

    // The cursor's row leaves: its neighbour has the cursor, so the next command has a row.
    shelf.set_rows(three_rows().into_iter().skip(1).collect());
    assert_eq!(shelf.cursor().map(|id| id.get()), Some(NOTES));

    // A second arrival keeps the cursor where it is.
    shelf.enter();
    assert_eq!(ids(&shelf.targets()), [NOTES]);
    assert!(!shelf.collapse_selection());
}

#[test]
fn escape_narrows_several_selected_rows_to_the_cursors() {
    let mut rt = mount(three_rows(), (true, true));
    click_row(&mut rt, "Photos");
    press(&mut rt, Key::Down, shift());
    press(&mut rt, Key::Down, shift());
    assert_eq!(ids(&rt.state.shelf.selected()), [PHOTOS, NOTES, TODO]);

    assert!(rt.state.shelf.collapse_selection());
    assert_eq!(ids(&rt.state.shelf.selected()), [TODO]);
    assert_eq!(rt.state.shelf.cursor().map(|id| id.get()), Some(TODO));
    // One row is nothing to narrow: the host's Escape closes the drawer instead.
    assert!(!rt.state.shelf.collapse_selection());
}

#[test]
fn the_list_takes_the_keyboard_and_reads_each_row_with_where_it_is() {
    let mut rt = mount(three_rows(), (true, true));
    click_row(&mut rt, "notes.txt");
    let focused: Vec<_> = rt
        .elements()
        .into_iter()
        .filter(|element| element.focused)
        .filter_map(|element| element.key)
        .collect();
    assert_eq!(focused, [LIST_KEY]);
    assert!(rt.state.shelf.focus_within());

    let mut described = Vec::new();
    let mut stack = vec![rt.accessibility_json()];
    while let Some(node) = stack.pop() {
        if node["role"] == "list-box-option" {
            described.push((
                node["name"].as_str().unwrap_or_default().to_owned(),
                node["description"].as_str().unwrap_or_default().to_owned(),
            ));
        }
        if let Some(children) = node["children"].as_array() {
            stack.extend(children.iter().cloned());
        }
    }
    described.sort();
    let expected: Vec<_> = ["Photos", "notes.txt", "todo.md"]
        .map(|name| (name.to_owned(), "~/Documents, 1.2 kB".to_owned()))
        .into();
    assert_eq!(described, expected);

    // With nothing listed there is no list to focus, only the hint.
    let rt = mount(Vec::new(), (true, true));
    let keys: Vec<_> = rt
        .elements()
        .into_iter()
        .filter_map(|element| element.key)
        .collect();
    assert!(keys.iter().any(|key| key == "shelf-hint"));
    assert!(!keys.iter().any(|key| key == LIST_KEY));
}

#[test]
fn a_relisted_drag_resolves_the_pressed_id_or_cancels() {
    for (remove, expected) in [(0, vec!["drag [2]"]), (1, vec![]), (2, vec!["drag [2]"])] {
        let mut rt = mount(three_rows(), (true, true));
        let (x, y) = centre(&rt, |e| e.label.as_deref() == Some("notes.txt"));
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        rt.frame(DT);
        rt.update(|host, _| {
            host.shelf.set_rows({
                let mut rows = three_rows();
                rows.remove(remove);
                rows
            })
        });
        frames(&mut rt, 4);
        for travel in [30.0, 60.0] {
            rt.pointer_move(x - travel, y);
            rt.frame(DT);
        }
        rt.pointer_up(x - 60.0, y);
        frames(&mut rt, 3);
        assert_eq!(rt.state.heard, expected);
    }
}

#[test]
fn release_after_a_relist_does_not_select_the_successor() {
    let mut rt = mount(three_rows(), (true, true));
    click_row(&mut rt, "Photos");
    let (x, y) = centre(&rt, |e| e.label.as_deref() == Some("notes.txt"));
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.frame(DT);
    rt.update(|host, _| {
        let mut rows = three_rows();
        rows.remove(1);
        host.shelf.set_rows(rows);
    });
    frames(&mut rt, 4);
    rt.pointer_up(x, y);
    frames(&mut rt, 3);
    assert_eq!(ids(&rt.state.shelf.selected()), [PHOTOS]);
    assert!(rt.state.heard.is_empty());
}
