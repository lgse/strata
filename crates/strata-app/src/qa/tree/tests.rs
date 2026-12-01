// SPDX-License-Identifier: MIT

use std::collections::HashMap;

use serde_json::{Value, json};
use strata_components::contract::EntryId;
use strata_qa::{EntryPart, Mark, Orientation, Rect, Scroll};

use super::{Drawn, EntryParts, Seen, Shape, Snapshot};

const COLUMNS: Shape = Shape {
    name: "Columns",
    list: "list-box",
    entry: "list-box-option",
};
const LIST: Shape = Shape {
    name: "List",
    list: "list",
    entry: "list-item",
};

fn rect(x: f64) -> Rect {
    Rect {
        x,
        y: 40.0,
        width: 300.0,
        height: 26.0,
    }
}

fn all(snap: &Snapshot) -> impl Iterator<Item = &Seen> {
    (0..).map_while(|i| snap.at(i))
}

#[test]
fn entry_parts_merged_windows_menus_headers_announcer_and_pdf_recall() {
    let win = |name: &str| {
        json!({ "role": "window", "children": [
            { "role": "button", "key": "row-9", "name": "btn" },
            { "role": "list-box", "key": "col-1", "children": [{ "role": "list-box-option", "key": "row-1", "name": name }] },
        ] })
    };
    let drawn = |l, i| Drawn {
        view: Some(COLUMNS),
        lists: vec!["col-1".into()],
        parts: HashMap::from([
            (
                EntryId::new(1),
                EntryParts {
                    label: Some(l),
                    icon: Some(i),
                },
            ),
            (
                EntryId::new(9),
                EntryParts {
                    label: Some(rect(0.0)),
                    icon: None,
                },
            ),
        ]),
        ..Drawn::default()
    };
    let (l1, i1, l2, i2) = (rect(30.0), rect(4.0), rect(430.0), rect(404.0));
    let s1 = Snapshot::read_named("window", &win("first"), &drawn(l1, i1));
    assert!(all(&s1).all(|s| !matches!(s.role.as_str(), "label" | "image")));
    assert_eq!(
        s1.entry_part_frame(
            all(&s1)
                .find(|s| s.key.as_deref() == Some("row-9"))
                .unwrap()
                .node
                .as_ref()
                .unwrap(),
            EntryPart::Label
        ),
        None
    );

    let merged = s1.with_window_behind(&Snapshot::read_named(
        "window-2",
        &win("second"),
        &drawn(l2, i2),
    ));
    let node = |n: &str| {
        all(&merged)
            .find(|s| s.name == n)
            .unwrap()
            .node
            .as_ref()
            .unwrap()
    };
    let (n1, n2) = (node("first"), node("second"));
    assert_eq!(
        (
            merged.entry_part_frame(n1, EntryPart::Label),
            merged.entry_part_frame(n1, EntryPart::Icon),
            merged.entry_part_frame(n1, EntryPart::Metadata)
        ),
        (Some(l1), Some(i1), None)
    );
    assert_eq!(
        (
            merged.entry_part_frame(n2, EntryPart::Label),
            merged.entry_part_frame(n2, EntryPart::Icon)
        ),
        (Some(l2), Some(i2))
    );

    let tree = json!({ "role": "window", "children": [
        { "role": "group", "key": "kit-root", "children": [
            { "role": "menu", "key": "menu-menu", "name": "todo.txt", "states": ["modal"], "children": [
                { "role": "menu-item", "key": "menu-item1", "name": "Offline", "shortcut": "Ctrl+O" },
                { "role": "menu-item", "key": "menu-item2", "name": "Open With…", "description": "Loading…" },
            ] },
            { "role": "menu", "key": "menu-item1-sub-menu", "name": "Offline", "children": [
                { "role": "menu-item", "key": "menu-item1-sub-item0", "name": "Pin" },
            ] },
        ] },
        { "role": "list", "key": "list", "name": "folder", "children": [
            { "role": "group", "key": "list-headings", "children": [{ "role": "button", "key": "head-name", "name": "Name" }] },
            { "role": "group", "key": "rows", "children": [
                { "role": "list-item", "key": "head-8322", "name": "Folder" },
                { "role": "list-item", "key": "row-1", "name": "archive" },
                { "role": "heading", "key": "head-52759", "name": "Text" },
            ] },
        ] },
        { "role": "list-box", "key": "preview-archive", "children": [
            { "role": "list-box-option", "key": "row-42", "name": "top.txt", "description": "3 B" },
        ] },
        { "role": "status", "key": "clipboard-status", "name": "1 item copied", "states": ["live-polite"], "bounds": [0.0, 736.0, 200.0, 24.0] },
        { "role": "status", "name": "Copied\u{200b}", "states": ["live-assertive"], "bounds": [0.0, 0.0, 1.0, 1.0] },
    ] });
    let snap = Snapshot::read(
        &tree,
        &Drawn {
            view: Some(LIST),
            lists: vec!["list".into()],
            ..Drawn::default()
        },
    );
    let items: Vec<_> = snap
        .below(snap.at(1).unwrap().children[0])
        .into_iter()
        .filter_map(|i| snap.at(i))
        .filter(|s| s.role() == "menu item")
        .map(|s| (s.name.as_str(), s.description.as_str()))
        .collect();
    assert_eq!(
        items,
        [
            ("Offline", "Ctrl+O"),
            ("Pin", ""),
            ("Open With…", "Loading…")
        ]
    );
    assert_eq!(
        all(&snap)
            .filter(|s| s.mark == Some(Mark::Entry))
            .map(|s| s.name.as_str())
            .collect::<Vec<_>>(),
        ["archive"]
    );
    let arch = all(&snap)
        .find(|s| s.key.as_deref() == Some("row-42"))
        .unwrap();
    assert!(arch.mark.is_none() && arch.name == "top.txt" && arch.description == "3 B");
    assert_eq!(
        all(&snap)
            .filter(|s| s.role() == "status bar")
            .map(|s| s.name.as_str())
            .collect::<Vec<_>>(),
        ["1 item copied"]
    );

    let pdf = |list: &str, row: &str| json!({ "role": "window", "children": [{ "role": "group", "key": list, "children": [{ "role": "group", "key": row, "children": [{ "role": "image", "key": "text-area", "name": "PDF page text" }] }] }] });
    let recall = |a: Value, b: Value| -> Option<String> {
        let s1 = Snapshot::read(&a, &Drawn::default());
        let kept = s1.keep(
            all(&s1)
                .find(|s| s.name == "PDF page text")?
                .node
                .as_ref()?,
        );
        Snapshot::read(&b, &Drawn::default())
            .recall(&kept)
            .map(|n| n.0.to_string())
    };
    assert!(
        recall(
            pdf("preview-pdf-pages", "preview-pdf-z3-p0"),
            pdf("preview-pdf-pages", "preview-pdf-z4-p0")
        )
        .is_some_and(|n| n.contains("/preview-pdf-p0/"))
    );
    assert_eq!(
        recall(
            pdf("gallery-pages", "gallery-z3-p0"),
            pdf("gallery-pages", "gallery-z4-p0")
        ),
        None
    );
}

#[test]
fn scroll_offsets_and_active_descendant_focusability() {
    let down = &["scroll-up", "scroll-down", "set-scroll-offset"][..];
    let side = &[
        "scroll-up",
        "scroll-down",
        "scroll-left",
        "set-scroll-offset",
    ][..];
    let sc = |value, page, scrollable| Scroll {
        value,
        page,
        scrollable,
    };
    let check_scroll = |scroll: [f64; 3],
                        own: [f64; 4],
                        actions: &[&str],
                        content: [f64; 4],
                        h,
                        v,
                        bar| {
        let tree = json!({ "role": "window", "children": [{ "role": "scroll-view", "scroll": scroll, "bounds": own, "actions": actions, "children": [{ "role": "group", "bounds": content }] }] });
        let s = Snapshot::read(&tree, &Drawn::default())
            .at(1)
            .unwrap()
            .scroll
            .unwrap();
        assert_eq!(s.along(Orientation::Horizontal), h);
        assert_eq!(s.along(Orientation::Vertical), v);
        assert_eq!(s.bar(), bar);
    };
    check_scroll(
        [1401.0, 0.0, 0.0],
        [201.0, 36.0, 999.0, 724.0],
        side,
        [-1200.0, 36.0, 2400.0, 724.0],
        sc(1401.0, 999.0, true),
        sc(0.0, 724.0, false),
        Some(1401.0),
    );
    check_scroll(
        [0.0, 1397.0, 1397.0],
        [900.0, 77.0, 300.0, 683.0],
        down,
        [900.0, -1294.0, 300.0, 2054.0],
        sc(0.0, 300.0, false),
        sc(1397.0, 683.0, true),
        Some(1397.0),
    );
    check_scroll(
        [0.0, 0.0, 0.0],
        [0.0, 0.0, 400.0, 300.0],
        down,
        [0.0, 0.0, 900.0, 200.0],
        sc(0.0, 400.0, false),
        sc(0.0, 300.0, false),
        None,
    );

    for (on_strip, active, exp) in [
        (false, true, true),
        (true, true, true),
        (false, false, false),
    ] {
        let mut col = json!({ "role": "list-box", "key": "col-1", "children": [{ "role": "list-box-option", "key": "row-1", "name": "a" }, { "role": "label", "name": "b" }] });
        let mut strip = json!({ "role": "group", "key": "strip", "children": [] });
        let target = if on_strip { &mut strip } else { &mut col };
        target["actions"] = json!(["focus"]);
        if active {
            target["activeDescendant"] = json!("row-1");
        }
        strip["children"] = json!([col]);
        let tree = json!({ "role": "window", "children": [strip, { "role": "list-box-option", "key": "row-2", "name": "c" }] });
        let snap = Snapshot::read(
            &tree,
            &Drawn {
                view: Some(COLUMNS),
                lists: vec!["col-1".into()],
                ..Drawn::default()
            },
        );
        let flags: Vec<_> = ["a", "b", "c"]
            .map(|n| snap.is_focusable(all(&snap).find(|s| s.name == n).unwrap()))
            .into();
        assert_eq!(flags, [exp, false, false]);
    }
}
