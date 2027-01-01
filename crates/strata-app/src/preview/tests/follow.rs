// SPDX-License-Identifier: MIT

use rune::{Key, Mods};
use strata_core::model::{EntryKind, Location};
use strata_fs::services::{
    DocumentLayout, DocumentUnit, DocumentUnitKind, PreviewContent, SearchItem,
};

use super::*;
use crate::{
    filter,
    host::offscreen::Offscreen,
    preview::{entry_supports_quick_preview, session},
    shell,
    test_support::{PATIENCE, remote::remote_file_entry, send_key},
};

const PLACEHOLDER: &str = "No preview for this selection";

fn shows_placeholder(h: &Offscreen) -> bool {
    h.app().preview.current.is_none()
        && h.app().preview.reserves_empty_preview(h.app())
        && tree_has_name(&h.tree(), PLACEHOLDER)
}
fn previews(h: &Offscreen, loc: &Location) -> bool {
    h.app()
        .preview
        .current
        .as_ref()
        .is_some_and(|e| &e.location == loc)
}
/// Lands a pending follow of the focused row, and any filter search still scheduled.
fn follow_settled(h: &mut Offscreen) {
    assert!(h.run_until(PATIENCE, |h| {
        h.app().preview.focus_timer.borrow().is_none() && !filter::has_pending_search(h.app())
    }));
    while h.turn() {}
}
fn row_key(n: &serde_json::Value, name: &str) -> Option<String> {
    if n["role"] == "list-box-option" && n["name"] == name {
        return n["key"].as_str().map(str::to_owned);
    }
    n["children"]
        .as_array()?
        .iter()
        .find_map(|c| row_key(c, name))
}
fn click_row(h: &mut Offscreen, name: &str, secondary: bool) {
    let k = row_key(&h.tree(), name).unwrap();
    let (cx, cy) = element_center(h, &k);
    if secondary {
        h.runtime().pointer_move(cx, cy);
        secondary_click_at(h, cx, cy);
    } else {
        click_at(h, cx, cy);
    }
}

hosted_test!(
    preview_follows_views_columns_filters_and_context_clicks,
    |h| {
        let dir = listed(&mut h);
        disable_auto_preview(&mut h);
        let (todo, readme) = (
            Location::local(dir.path().join("todo.txt")),
            Location::local(dir.path().join("readme.md")),
        );
        let (report, notes) = (
            Location::local(dir.path().join("documents/report.md")),
            Location::local(dir.path().join("documents/notes.txt")),
        );

        assert!(
            h.app()
                .browser()
                .focused_entry()
                .is_some_and(|e| e.display_name == "archive")
        );
        switch_view(&mut h, "icons");
        run_cmd(&mut h, "preview-panel");
        assert!(shows_placeholder(&h));
        switch_view(&mut h, "columns");
        assert!(shows_placeholder(&h));

        select(&mut h, &todo);
        wait_for_code_preview(&mut h);
        click_row(&mut h, "archive", false);
        wait_until(&mut h, shows_placeholder);
        click_row(&mut h, "documents", false);
        wait_until(&mut h, |h| {
            h.app().browser().column_entry_counts(1).is_some()
        });
        let rl = report.clone();
        h.runtime().update(move |a, tx| {
            (shell::shown_view(a).unwrap().rows.select_only)(a, (1, shell::id_of(a, &rl)), tx)
        });
        while h.turn() {}
        wait_until(&mut h, |h| previews(h, &report));
        focus_view(&mut h);
        key(&mut h, Key::Left);
        wait_until(&mut h, |h| h.app().preview.current.is_none());
        assert!(!h.app().preview.reserves_empty_preview(h.app()));

        click_row(&mut h, "notes.txt", true);
        esc(&mut h);
        follow_settled(&mut h);
        assert!(h.app().preview.current.is_none(), "a context menu's target");
        click_row(&mut h, "notes.txt", false);
        wait_until(&mut h, |h| previews(h, &notes));
        key(&mut h, Key::Left);
        key(&mut h, Key::Down);
        wait_until(&mut h, |h| {
            h.app().preview.current.is_none()
                && h.app()
                    .browser()
                    .location_at(1)
                    .is_some_and(|l| l.display_name().ends_with("pictures"))
        });
        click_row(&mut h, "todo.txt", true);
        esc(&mut h);
        follow_settled(&mut h);
        assert!(!previews(&h, &todo), "a context menu's target");
        click_row(&mut h, "todo.txt", false);
        wait_until(&mut h, |h| previews(h, &todo));

        esc(&mut h);
        set_prefs(&mut h, |s| s.type_to_search = false);
        select(&mut h, &todo);
        focus_view(&mut h);
        press(&mut h, Key::Text("f".into()), CTRL);
        type_text(&mut h, "readme");
        wait_until(&mut h, |h| {
            crate::filter::targets::under_cursor(h.app()).is_none()
                && crate::filter::status(h.app()).is_none()
        });
        follow_settled(&mut h);
        key(&mut h, Key::Down);
        space(&mut h);
        wait_until(&mut h, |h| previews(h, &readme));
        esc(&mut h);
        wait_until(&mut h, |h| previews(h, &todo));
    }
);

hosted_test!(tab_hide_switch_close_idle_cache_and_spare_state, |h| {
    let dir = listed_with(
        &mut h,
        &[
            ("a-first.png", "a"),
            ("a-second.png", "b"),
            ("a-third.md", "c"),
        ],
    );
    disable_auto_preview(&mut h);
    let p = Recorded::default();
    install(&mut h, &p);
    let (todo_p, readme_p) = (dir.path().join("todo.txt"), dir.path().join("readme.md"));
    let todo = Location::local(&todo_p);
    let txt = |s: &str| PreviewContent::Text {
        content: s.into(),
        truncated: false,
    };

    select(&mut h, &todo);
    focus_view(&mut h);
    space(&mut h);
    p.wait_for(&mut h, 0);
    p.answer_as(0, "text/plain", txt("first"));
    wait_for_code_preview(&mut h);
    crate::preview::clear_idle_caches(h.app());
    assert!(p.clears() == 1 && matches!(h.app().preview.viewer, Viewer::Code(_)));

    let tab0 = shell::tabs::shown_tab(h.app());
    let other = Location::local(dir.path().join("documents"));
    h.runtime().update(move |a, tx| {
        shell::tabs::open(a, Some(other), 1, tx);
    });
    while h.turn() {}
    assert_eq!(p.evicted(), vec![todo_p.clone()]);

    let mut was_empty = false;
    h.runtime().update(|a, tx| {
        shell::tabs::show(a, tab0, tx);
        was_empty = a.preview.viewer.is_empty();
    });
    assert!(was_empty);
    p.wait_for(&mut h, 1);
    assert_eq!(p.request(1).entry.location, todo);
    p.answer_as(1, "text/plain", txt("reloaded"));
    wait_for_code_preview(&mut h);

    select(&mut h, &Location::local(&readme_p));
    p.wait_for(&mut h, 2);
    assert_eq!(p.evicted(), vec![todo_p.clone(), todo_p.clone()]);
    p.answer_as(2, "text/markdown", txt("readme"));
    wait_for_code_preview(&mut h);
    esc(&mut h);
    assert_eq!(p.evicted(), vec![todo_p.clone(), todo_p, readme_p]);

    // Quick move off Image and Document viewers lands late reports in spare state cleanly.
    for (kind, content, [from, to]) in [
        (
            "image",
            PreviewContent::Rasterized {
                png: png(64, 64),
                source_size: None,
            },
            ["a-first.png", "a-second.png"],
        ),
        (
            "document",
            PreviewContent::Rendered {
                document: DocumentLayout {
                    units: vec![DocumentUnit {
                        kind: DocumentUnitKind::Paragraph,
                        copy_text: "R".into(),
                        text: "R".into(),
                        spans: Vec::new(),
                        wrap: true,
                        first: true,
                        last: true,
                    }],
                },
                warnings: Vec::new(),
            },
            ["a-third.md", "a-first.png"],
        ),
    ] {
        let asked = p.count();
        select(&mut h, &Location::local(dir.path().join(from)));
        focus_view(&mut h);
        if !h.app().preview.drawer.is_open() {
            send_key(&mut h, text_key(" ", Mods::default()));
        }
        assert!(h.run_until(PATIENCE, |_| p.count() > asked));
        p.answer(p.count() - 1, content);
        let shows = |h: &Offscreen| {
            matches!(
                (&h.app().preview.viewer, kind),
                (Viewer::Image(_), "image") | (Viewer::Document(_), "document")
            )
        };
        while !shows(&h) {
            h.turn();
        }
        let next = (0..)
            .map_while(|i| h.app().browser().entry_at(0, i))
            .find(|e| e.display_name == to)
            .unwrap();
        h.runtime()
            .update(move |a, tx| session::show(a, next, None, tx));
        while h.turn() {}
        assert!(!shows(&h));
    }
});

fn mounted_row(h: &mut Offscreen, dir: &tempfile::TempDir, name: &str) -> [f32; 4] {
    let k = strata_components::collection::element::row_key(shell::id_of(
        h.app(),
        &Location::local(dir.path().join(name)),
    ));
    el_rect(h, &k)
}
fn hide_on_folder(h: &mut Offscreen, dir: &tempfile::TempDir) {
    select(h, &Location::local(dir.path().join("notes.txt")));
    focus_view(h);
    if !h.app().preview.enabled {
        space(h);
    }
    wait_for_code_preview(h);
    select(h, &Location::local(dir.path().join("folder")));
    wait_until(h, |h| !h.app().preview.drawer.is_open());
    assert!(h.app().preview.enabled);
}
fn drag_marquee(h: &mut Offscreen, x: f32, y0: f32, y1: f32, mods: Mods, escape: bool) {
    if mods != Mods::default() {
        h.modifiers(mods);
    }
    h.runtime().pointer_move(x, y0);
    h.runtime().pointer_down(x, y0);
    h.turn();
    h.runtime().pointer_move(x, y1);
    while h.turn() {}
    assert!(!h.app().preview.drawer.is_open());
    if escape {
        press(h, Key::Escape, mods);
    }
    h.runtime().pointer_up(x, y1);
    if mods != Mods::default() {
        h.modifiers(Mods::default());
    }
    while h.turn() {}
}

hosted_test!(
    marquee_release_shift_cancel_empty_click_and_untoggle_keep_closed_preview_closed,
    |h| {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("folder")).unwrap();
        for (n, b) in [
            ("data.csv", "a,b\n1,2\n"),
            ("notes.txt", "fox\n"),
            ("page.md", "# H\n"),
            ("third.txt", "3\n"),
        ] {
            std::fs::write(dir.path().join(n), b).unwrap();
        }
        h.app().open(Location::local(dir.path()));
        wait_until(&mut h, |h| {
            h.app()
                .browser()
                .column_entry_counts(0)
                .is_some_and(|c| c.total == 5)
        });
        disable_auto_preview(&mut h);
        let (notes_loc, page_loc) = (
            Location::local(dir.path().join("notes.txt")),
            Location::local(dir.path().join("page.md")),
        );

        for mode in ["list", "columns"] {
            switch_view(&mut h, mode);
            hide_on_folder(&mut h, &dir);
            let (third, page) = (
                mounted_row(&mut h, &dir, "third.txt"),
                mounted_row(&mut h, &dir, "page.md"),
            );
            let x = if mode == "list" {
                let vp = h.app().list.single.pane.collection().viewport();
                vp.x + vp.w - 30.0
            } else {
                third[0] + third[2] - 12.0
            };
            drag_marquee(
                &mut h,
                x,
                third[1] + third[3] + 60.0,
                page[1] + page[3] / 2.0,
                Mods::default(),
                false,
            );
            assert!(!h.app().preview.drawer.is_open() && h.app().preview.current.is_none());
            press(&mut h, Key::Up, SHIFT);
            let sel: Vec<_> = h
                .app()
                .browser()
                .selected_entries()
                .into_iter()
                .map(|e| e.display_name)
                .collect();
            assert_eq!(sel, vec!["notes.txt", "page.md", "third.txt"]);
            wait_until(&mut h, |h| previews(h, &notes_loc));
        }

        switch_view(&mut h, "list");
        hide_on_folder(&mut h, &dir);
        let vp = h.app().list.single.pane.collection().viewport();
        let (third, page) = (
            mounted_row(&mut h, &dir, "third.txt"),
            mounted_row(&mut h, &dir, "page.md"),
        );
        let (bx, by, py) = (
            vp.x + vp.w - 30.0,
            third[1] + third[3] + 60.0,
            page[1] + page[3] / 2.0,
        );

        drag_marquee(&mut h, bx, by, py, Mods::default(), false);
        click_at(&mut h, bx, by);
        assert!(
            h.app().browser().selected_entries().is_empty() && !h.app().preview.drawer.is_open()
        );

        drag_marquee(&mut h, bx, by, py, Mods::default(), false);
        drag_marquee(&mut h, bx, by, py, CTRL, true);
        assert!(!h.app().preview.drawer.is_open());
        drag_marquee(&mut h, bx, by, py, CTRL, false);
        assert!(
            h.app().browser().selected_entries().is_empty() && !h.app().preview.drawer.is_open()
        );

        let nr = mounted_row(&mut h, &dir, "notes.txt");
        click_at(&mut h, nr[0] + 24.0, nr[1] + nr[3] / 2.0);
        wait_until(&mut h, |h| previews(h, &notes_loc));

        let fr = mounted_row(&mut h, &dir, "folder");
        h.modifiers(CTRL);
        click_at(&mut h, fr[0] + 24.0, fr[1] + fr[3] / 2.0);
        h.modifiers(Mods::default());
        wait_until(&mut h, |h| !h.app().preview.drawer.is_open());

        // The band starts on an unselected row: a selected one would start a file drag.
        let (dr, nr) = (
            mounted_row(&mut h, &dir, "data.csv"),
            mounted_row(&mut h, &dir, "notes.txt"),
        );
        drag_marquee(
            &mut h,
            bx,
            dr[1] + dr[3] / 2.0,
            nr[1] + nr[3] / 2.0,
            SHIFT,
            false,
        );
        assert!(
            h.app()
                .browser()
                .focused_entry()
                .map(|e| e.display_name)
                .as_deref()
                == Some("notes.txt")
                && h.app().preview.current.is_none()
        );
        key(&mut h, Key::Down);
        wait_until(&mut h, |h| previews(h, &page_loc));
    }
);

fn assert_unselected_space_and_field_space(h: &mut Offscreen, notes: &Location, nested: &Location) {
    select(h, notes);
    focus_view(h);
    press(h, Key::Text("f".into()), CTRL);
    type_text(h, "nested-notes");
    wait_until(h, |h| {
        filter::targets::displayed_at(h.app(), 0).is_some_and(|e| {
            e.len() == 1 && e[0].location == *nested && !filter::has_pending_search(h.app())
        })
    });
    key(h, Key::Down);
    space(h);
    wait_until(h, |h| previews(h, nested));

    press(h, Key::Text(" ".into()), CTRL);
    assert!(filter::targets::selected(h.app()).is_some_and(|s| s.is_empty()));
    assert!(
        filter::targets::under_cursor(h.app()).is_some_and(|(_, e)| e.location == *nested)
            && h.app().preview.enabled
    );
    space(h);
    assert!(!h.app().preview.enabled);

    space(h);
    wait_until(h, |h| previews(h, nested));
    press(h, Key::Text(" ".into()), SHIFT);
    assert!(!h.app().preview.enabled);

    press(h, Key::Text("f".into()), CTRL);
    assert!(filter::targets::selected(h.app()).is_some_and(|s| s.is_empty()));
    assert!(filter::targets::under_cursor(h.app()).is_some_and(|(_, e)| e.location == *nested));
    assert_eq!(
        crate::test_support::view::field(h),
        Some(("nested-notes".into(), true))
    );
    space(h);
    assert_eq!(
        crate::test_support::view::field(h),
        Some(("nested-notes ".into(), true))
    );
    assert!(!h.app().preview.enabled);
    esc(h);
    wait_until(h, |h| !filter::is_open(h.app()));
}

fn assert_empty_hits_and_late_batch_race(
    h: &mut Offscreen,
    notes: &Location,
    nested: &Location,
    nested_path: &std::path::Path,
) {
    // Empty search results: Space closes an open preview and never previews the hidden listing.
    select(h, notes);
    focus_view(h);
    space(h);
    wait_until(h, |h| previews(h, notes));
    press(h, Key::Text("f".into()), CTRL);
    type_text(h, "zz-no-match");
    upd(h, |a, tx| {
        filter::show_test_hits(a, "zz-no-match", vec![], tx)
    });
    focus_view(h);
    space(h);
    assert!(!h.app().preview.enabled);
    space(h);
    assert!(!h.app().preview.enabled && h.app().preview.current.is_none());
    esc(h);
    wait_until(h, |h| !filter::is_open(h.app()));

    // Late-arriving batch for a newly edited query keeps a post-edit pick and allows Space close.
    focus_view(h);
    press(h, Key::Text("f".into()), CTRL);
    type_text(h, "nested-note");
    let hit = SearchItem::for_test(nested_path.to_path_buf(), false);
    let prefix = vec![hit.clone()];
    upd(h, move |a, tx| {
        filter::show_test_hits(a, "nested-note", prefix, tx)
    });
    ch(h, "s");
    key(h, Key::Down);
    space(h);
    wait_until(h, |h| previews(h, nested));
    upd(h, move |a, tx| {
        filter::show_test_hits(a, "nested-notes", vec![hit], tx)
    });
    assert!(
        filter::targets::selected(h.app())
            .is_some_and(|s| s.len() == 1 && s[0].location == *nested)
    );
    space(h);
    assert!(!h.app().preview.enabled);
    esc(h);
    wait_until(h, |h| !filter::is_open(h.app()));
}

hosted_test!(
    filtered_unselected_space_empty_hits_and_late_batch_race_across_views,
    |h| {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("folder")).unwrap();
        std::fs::write(dir.path().join("notes.txt"), "the quick brown fox\n").unwrap();
        let nested_path = dir.path().join("folder/nested-notes.txt");
        std::fs::write(&nested_path, "nested preview fixture\n").unwrap();
        h.app().open(Location::local(dir.path()));
        wait_until(&mut h, |h| {
            h.app()
                .browser()
                .column_entry_counts(0)
                .is_some_and(|c| c.total == 2)
        });
        disable_auto_preview(&mut h);
        set_prefs(&mut h, |s| {
            s.type_to_search = false;
            s.filter_include_subfolders = true;
        });
        let notes = Location::local(dir.path().join("notes.txt"));
        let nested = Location::local(&nested_path);

        for mode in ["columns", "list", "icons"] {
            switch_view(&mut h, mode);
            assert_unselected_space_and_field_space(&mut h, &notes, &nested);
            assert_empty_hits_and_late_batch_race(&mut h, &notes, &nested, &nested_path);
        }
    }
);

hosted_test!(list_keeps_the_drawer_on_files_nothing_can_render, |h| {
    let dir = listed_with(&mut h, &[("package.deb", "\x00\x01\x02")]);
    let package = Location::local(dir.path().join("package.deb"));
    let shows_card = |h: &Offscreen| {
        previews(h, &package)
            && h.app().preview.drawer.is_open()
            && matches!(h.app().preview.viewer, Viewer::Message { .. })
    };
    switch_view(&mut h, "list");

    let row = mounted_row(&mut h, &dir, "package.deb");
    click_at(&mut h, row[0] + row[2] / 2.0, row[1] + row[3] / 2.0);
    wait_until(&mut h, shows_card);

    select(&mut h, &Location::local(dir.path().join("todo.txt")));
    wait_for_code_preview(&mut h);
    select(&mut h, &package);
    assert!(h.app().preview.drawer.is_open());
    wait_until(&mut h, shows_card);
});

#[test]
fn local_files_always_preview_and_remote_files_only_when_readable() {
    let entry = |location: Location, name: &str, kind| {
        let mut entry = remote_file_entry(location, name);
        entry.kind = kind;
        entry
    };
    for (name, remote) in [
        ("photo.png", true),
        ("notes.txt", true),
        ("package.deb", false),
        ("paper.pdf", false),
        ("letter.docx", false),
        ("setup.exe", false),
    ] {
        let local = Location::local(format!("/files/{name}"));
        let shared = Location::uri(format!("sftp://server/files/{name}"));
        for (location, kind, expected) in [
            (local.clone(), EntryKind::File, true),
            (local.clone(), EntryKind::FileSymbolicLink, true),
            (local.clone(), EntryKind::SymbolicLink, false),
            (local, EntryKind::Other, false),
            (shared, EntryKind::File, remote),
        ] {
            let entry = entry(location, name, kind);
            assert_eq!(entry_supports_quick_preview(&entry), expected, "{entry:?}");
        }
    }
}
