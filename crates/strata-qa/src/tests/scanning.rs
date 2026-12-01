// SPDX-License-Identifier: MIT

use super::{
    super::{Backend as _, Mark, States, scan},
    fake::{Fake, Node, WINDOW, drawn},
};

#[test]
fn scan_orders_panes_entries_focus_overlays_and_nested_dialogs() {
    let mut fake = Fake::new();
    let (docs_pane, documents) = fake.add_pane("documents", "Columns", 200.0);
    let (_, home) = fake.add_pane("home", "Columns", 0.0);
    fake.add_entry(documents, "b.txt", [200.0, 70.0], false);
    let a = fake.add_entry(documents, "a.txt", [200.0, 40.0], true);
    fake.add_entry(home, "right", [100.0, 40.0], false);
    fake.add_entry(home, "below", [0.0, 70.0], false);
    fake.add_entry(home, "left", [0.0, 40.0], true);
    fake.add(
        home,
        Node {
            mark: Some(Mark::Entry),
            role: "list item",
            name: "offscreen",
            ..Node::default()
        },
    );
    let hidden = fake.add(
        WINDOW,
        Node {
            hidden: true,
            ..drawn("panel", "", [0.0, 0.0, 800.0, 600.0])
        },
    );
    fake.add(
        hidden,
        drawn("dialog", "HiddenDlg", [100.0, 100.0, 300.0, 200.0]),
    );
    fake.add(
        WINDOW,
        Node {
            mark: Some(Mark::Pane("Columns")),
            role: "grouping",
            name: "undrawn",
            ..Node::default()
        },
    );
    fake.add_window(drawn("frame", "Copy to", [8000.0, 0.0, 600.0, 400.0]));
    fake.add_window(Node {
        role: "frame",
        name: "Hidden",
        ..Node::default()
    });

    let scene = scan(&fake, &WINDOW);
    let obs = &scene.observation;
    let pane_names: Vec<_> = obs.panes.iter().map(|p| p.name.as_str()).collect();
    assert_eq!(pane_names, ["home", "documents"]);
    assert!(
        obs.entry_names(Some("home")) == ["left", "right", "below"]
            && obs.entry_names(None) == ["a.txt", "b.txt"]
    );
    assert_eq!(obs.all_selected(), ["left", "a.txt"]);
    assert_eq!(
        (obs.view_mode(), obs.window_width, obs.dialog.as_deref()),
        (Some("Columns"), Some(800), None)
    );
    assert_eq!(
        scene.entry("below", Some("home")).map(|n| fake.name(n)),
        Some("below".into())
    );
    assert!(obs.app_state().toplevels == ["Copy to"] && !obs.app_state().window_focused);

    fake.focus = Some(a);
    let obs = scan(&fake, &WINDOW).observation;
    assert_eq!(
        (
            obs.focused_entry.as_deref(),
            obs.focused_pane_name(),
            obs.directory(),
            obs.app_state().window_focused
        ),
        (Some("a.txt"), Some("documents"), Some("documents"), true)
    );
    fake.focus = Some(docs_pane);
    let obs = scan(&fake, &WINDOW).observation;
    assert_eq!(
        (obs.focused_entry.as_deref(), obs.focused_pane_name()),
        (None, Some("documents"))
    );

    let menu = fake.add(WINDOW, drawn("menu", "", [10.0, 10.0, 100.0, 90.0]));
    fake.add(menu, drawn("menu item", "Open", [10.0, 10.0, 100.0, 30.0]));
    let preview = fake.add(
        WINDOW,
        drawn("grouping", "Preview", [600.0, 0.0, 200.0, 600.0]),
    );
    fake.add(
        preview,
        Node {
            text: Some("12 KB"),
            ..drawn("label", "", [600.0, 40.0, 200.0, 20.0])
        },
    );
    fake.add(
        WINDOW,
        drawn("panel", "Folder peek", [300.0, 300.0, 200.0, 200.0]),
    );
    let palette = fake.add(
        WINDOW,
        drawn("dialog", "Search", [200.0, 100.0, 400.0, 300.0]),
    );
    let pal_list = fake.add(
        palette,
        drawn("list", "Search results", [200.0, 160.0, 400.0, 200.0]),
    );
    fake.add(
        pal_list,
        drawn("list item", "/u/notes.txt", [200.0, 160.0, 400.0, 30.0]),
    );
    let filter = fake.add(
        WINDOW,
        Node {
            field: true,
            text: Some("todo"),
            states: States {
                editable: true,
                ..States::default()
            },
            ..drawn("text", "Filter", [0.0, 0.0, 200.0, 30.0])
        },
    );
    fake.focus = Some(filter);
    let obs = scan(&fake, &WINDOW).observation;
    assert_eq!(
        (
            obs.dialog.as_deref(),
            obs.menu,
            obs.preview,
            obs.peek,
            obs.results
        ),
        (
            Some("Search"),
            Some(vec!["Open".into()]),
            Some(vec!["Preview".into(), "12 KB".into()]),
            true,
            None
        )
    );
    assert_eq!(
        obs.field
            .as_ref()
            .map(|f| (f.name.as_str(), f.text.as_str())),
        Some(("Filter", "todo"))
    );

    let results = fake.add(
        WINDOW,
        drawn("table", "Search results", [0.0, 40.0, 600.0, 500.0]),
    );
    fake.add(
        results,
        drawn("table cell", "todo.txt", [0.0, 40.0, 600.0, 30.0]),
    );
    assert_eq!(
        scan(&fake, &WINDOW).observation.results,
        Some(vec!["todo.txt".into()])
    );

    for (nests, want) in [(true, "Over"), (false, "Settings")] {
        let mut fake = Fake::new();
        fake.nests_dialogs = nests;
        let settings = fake.add(
            WINDOW,
            drawn("dialog", "Settings", [0.0, 0.0, 800.0, 600.0]),
        );
        fake.add(
            settings,
            drawn("dialog", "Under", [100.0, 100.0, 400.0, 200.0]),
        );
        fake.add(
            settings,
            drawn("dialog", "Over", [120.0, 120.0, 400.0, 200.0]),
        );
        assert_eq!(
            scan(&fake, &WINDOW).observation.dialog.as_deref(),
            Some(want)
        );
    }
}
