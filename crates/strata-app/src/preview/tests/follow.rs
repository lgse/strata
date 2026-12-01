// SPDX-License-Identifier: MIT

use rune::{Key, Mods, Tx};
use strata_core::model::Location;

use super::{
    disable_auto_preview, focus_view, listed, press, select, space, switch_view, tree_has_name,
    wait_for_code_preview,
};
use crate::{
    App,
    commands::{On, Outcome, run},
    host::offscreen::Offscreen,
    test_support::{PATIENCE, hosted},
};

const MODULE: &str = "preview::tests::follow";
const PLACEHOLDER: &str = "No preview for this selection";

fn ctrl() -> Mods {
    Mods {
        ctrl: true,
        ..Mods::default()
    }
}

fn shows_placeholder(host: &Offscreen) -> bool {
    host.app().preview.current.is_none()
        && host.app().preview.reserves_empty_preview(host.app())
        && tree_has_name(&host.tree(), PLACEHOLDER)
}

fn previews(host: &Offscreen, location: &Location) -> bool {
    host.app()
        .preview
        .current
        .as_ref()
        .is_some_and(|entry| &entry.location == location)
}

fn row_key(node: &serde_json::Value, name: &str) -> Option<String> {
    if node["role"] == "list-box-option" && node["name"] == name {
        return node["key"].as_str().map(str::to_owned);
    }
    node["children"]
        .as_array()?
        .iter()
        .find_map(|child| row_key(child, name))
}

fn row_centre(host: &mut Offscreen, name: &str) -> (f32, f32) {
    let key = row_key(&host.tree(), name).expect("the row is in the tree");
    let elements = host.runtime().elements();
    let row = elements
        .iter()
        .find(|el| !el.exiting && el.key.as_deref() == Some(key.as_str()))
        .expect("the row is mounted");
    let [x, y, w, h] = row.visible;
    (x + w / 2.0, y + h / 2.0)
}

/// Which button a click presses.
#[derive(Clone, Copy)]
enum Button {
    Primary,
    Secondary,
}

fn click_row(host: &mut Offscreen, name: &str, button: Button) {
    let (x, y) = row_centre(host, name);
    host.runtime().pointer_move(x, y);
    match button {
        Button::Primary => host.runtime().pointer_down(x, y),
        Button::Secondary => host.runtime().secondary_down(x, y),
    }
    host.turn();
    match button {
        Button::Primary => host.runtime().pointer_up(x, y),
        Button::Secondary => host.runtime().secondary_up(x, y),
    }
    while host.turn() {}
}

#[test]
fn a_view_switch_keeps_the_placeholder_of_an_enabled_preview() {
    hosted(
        MODULE,
        "a_view_switch_keeps_the_placeholder_of_an_enabled_preview",
        |mut host| {
            let _folder = listed(&mut host);
            disable_auto_preview(&mut host);
            assert!(
                host.app()
                    .browser()
                    .focused_entry()
                    .is_some_and(|entry| entry.display_name == "archive"),
                "the launch selects the first folder"
            );

            switch_view(&mut host, "icons");
            host.runtime().update(|app: &mut App, tx: &mut Tx| {
                assert_eq!(run(app, "preview-panel", On::Focus, tx), Outcome::Ran);
            });
            while host.turn() {}
            assert!(
                shows_placeholder(&host),
                "Icons shows the folder's placeholder"
            );

            switch_view(&mut host, "columns");
            assert!(shows_placeholder(&host), "Columns keeps it");
        },
    );
}

#[test]
fn clicking_a_folder_in_columns_keeps_the_slot_for_the_placeholder() {
    hosted(
        MODULE,
        "clicking_a_folder_in_columns_keeps_the_slot_for_the_placeholder",
        |mut host| {
            let folder = listed(&mut host);
            disable_auto_preview(&mut host);
            let todo = Location::local(folder.path().join("todo.txt"));

            select(&mut host, &todo);
            focus_view(&mut host);
            space(&mut host);
            wait_for_code_preview(&mut host);

            click_row(&mut host, "archive", Button::Primary);
            let shown = host.run_until(PATIENCE, shows_placeholder);
            assert!(shown, "the opened folder's placeholder");
        },
    );
}

#[test]
fn left_into_the_parent_column_follows_its_open_folder() {
    hosted(
        MODULE,
        "left_into_the_parent_column_follows_its_open_folder",
        |mut host| {
            let folder = listed(&mut host);
            disable_auto_preview(&mut host);
            let report = Location::local(folder.path().join("documents/report.md"));

            click_row(&mut host, "documents", Button::Primary);
            let opened = host.run_until(PATIENCE, |host| {
                host.app().browser().column_entry_counts(1).is_some()
            });
            assert!(opened, "the documents column");
            while host.turn() {}
            let shown = report.clone();
            host.runtime().update(move |app: &mut App, tx: &mut Tx| {
                let id = crate::shell::id_of(app, &shown);
                let view = crate::shell::shown_view(app).expect("a view");
                (view.rows.select_only)(app, (1, id), tx);
            });
            while host.turn() {}
            focus_view(&mut host);
            space(&mut host);
            let loaded = host.run_until(PATIENCE, |host| previews(host, &report));
            assert!(loaded, "the report's preview");

            press(&mut host, Key::Left, Mods::default());
            let followed = host.run_until(PATIENCE, |host| host.app().preview.current.is_none());
            assert!(followed, "the preview follows the parent's folder");
            assert!(!host.app().preview.reserves_empty_preview(host.app()));
        },
    );
}

#[test]
fn closing_a_filter_previews_the_restored_cursor() {
    hosted(
        MODULE,
        "closing_a_filter_previews_the_restored_cursor",
        |mut host| {
            let folder = listed(&mut host);
            disable_auto_preview(&mut host);
            host.runtime().update(|app: &mut App, _: &mut Tx| {
                crate::shell::saved(app).change(|settings| settings.type_to_search = false);
            });
            let todo = Location::local(folder.path().join("todo.txt"));
            let readme = Location::local(folder.path().join("readme.md"));

            select(&mut host, &todo);
            focus_view(&mut host);
            press(&mut host, Key::Text("f".to_owned()), ctrl());
            for ch in "readme".chars() {
                press(&mut host, Key::Text(ch.to_string()), Mods::default());
            }
            let found = host.run_until(PATIENCE, |host| {
                crate::filter::targets::under_cursor(host.app()).is_none()
                    && crate::filter::status(host.app()).is_none()
            });
            assert!(found, "the filter's result");
            host.wait(std::time::Duration::from_millis(300));
            press(&mut host, Key::Down, Mods::default());
            space(&mut host);
            let hit = host.run_until(PATIENCE, |host| previews(host, &readme));
            assert!(hit, "the result's preview");

            press(&mut host, Key::Escape, Mods::default());
            let followed = host.run_until(PATIENCE, |host| previews(host, &todo));
            assert!(followed, "the restored cursor's preview");
        },
    );
}

#[test]
fn a_context_menu_on_a_child_column_file_previews_it() {
    hosted(
        MODULE,
        "a_context_menu_on_a_child_column_file_previews_it",
        |mut host| {
            let folder = listed(&mut host);
            disable_auto_preview(&mut host);
            let todo = Location::local(folder.path().join("todo.txt"));
            let documents = Location::local(folder.path().join("documents"));
            let notes = Location::local(folder.path().join("documents/notes.txt"));

            select(&mut host, &todo);
            focus_view(&mut host);
            space(&mut host);
            wait_for_code_preview(&mut host);
            select(&mut host, &documents);
            let lent = host.run_until(PATIENCE, |host| {
                host.app().preview.current.is_none()
                    && host.app().browser().column_entry_counts(1).is_some()
            });
            assert!(lent, "the documents column has the slot");
            while host.turn() {}

            click_row(&mut host, "notes.txt", Button::Secondary);
            let followed = host.run_until(PATIENCE, |host| previews(host, &notes));
            assert!(followed, "the right-clicked file's preview");
            press(&mut host, Key::Escape, Mods::default());

            // The parent column's file, with the next folder's column open beside it.
            press(&mut host, Key::Left, Mods::default());
            press(&mut host, Key::Down, Mods::default());
            let lent = host.run_until(PATIENCE, |host| {
                host.app().preview.current.is_none()
                    && host
                        .app()
                        .browser()
                        .location_at(1)
                        .is_some_and(|at| at.display_name().ends_with("pictures"))
            });
            assert!(lent, "the pictures column has the slot");
            while host.turn() {}
            click_row(&mut host, "todo.txt", Button::Secondary);
            let followed = host.run_until(PATIENCE, |host| previews(host, &todo));
            assert!(followed, "the parent column's right-clicked file's preview");
        },
    );
}

#[test]
fn hiding_a_tab_releases_its_preview_viewer_and_showing_it_reloads() {
    hosted(
        MODULE,
        "hiding_a_tab_releases_its_preview_viewer_and_showing_it_reloads",
        |mut host| {
            let folder = listed(&mut host);
            disable_auto_preview(&mut host);
            let provider = super::provider::Recorded::default();
            super::provider::install(&mut host, &provider);

            let todo_path = folder.path().join("todo.txt");
            let todo = Location::local(&todo_path);
            select(&mut host, &todo);
            focus_view(&mut host);
            space(&mut host);
            provider.wait_for(&mut host, 0);
            provider.answer_as(
                0,
                "text/plain",
                strata_fs::services::PreviewContent::Text {
                    content: "first load".into(),
                    truncated: false,
                },
            );
            wait_for_code_preview(&mut host);

            let first_tab = crate::shell::tabs::shown_tab(host.app());
            let other_dir = Location::local(folder.path().join("documents"));
            host.runtime().update(move |app: &mut App, tx: &mut Tx| {
                crate::shell::tabs::open(app, Some(other_dir), 1, tx);
            });
            while host.turn() {}
            assert_eq!(
                provider.evicted(),
                vec![todo_path.clone()],
                "hiding a tab evicts its current preview from the cache"
            );

            let mut viewer_empty_on_return = false;
            host.runtime().update(|app: &mut App, tx: &mut Tx| {
                crate::shell::tabs::show(app, first_tab, tx);
                viewer_empty_on_return = app.preview.viewer.is_empty();
            });
            assert!(
                viewer_empty_on_return,
                "parked tab dropped its viewer before being shown again"
            );
            provider.wait_for(&mut host, 1);
            assert_eq!(provider.request(1).entry.location, todo);
            provider.answer_as(
                1,
                "text/plain",
                strata_fs::services::PreviewContent::Text {
                    content: "reloaded".into(),
                    truncated: false,
                },
            );
            wait_for_code_preview(&mut host);
        },
    );
}

#[test]
fn switching_closing_and_resting_evict_preview_caches_without_dropping_visible_viewer() {
    hosted(
        MODULE,
        "switching_closing_and_resting_evict_preview_caches_without_dropping_visible_viewer",
        |mut host| {
            let folder = listed(&mut host);
            disable_auto_preview(&mut host);
            let provider = super::provider::Recorded::default();
            super::provider::install(&mut host, &provider);

            let todo_path = folder.path().join("todo.txt");
            let readme_path = folder.path().join("readme.md");
            select(&mut host, &Location::local(&todo_path));
            focus_view(&mut host);
            space(&mut host);
            provider.wait_for(&mut host, 0);
            provider.answer_as(
                0,
                "text/plain",
                strata_fs::services::PreviewContent::Text {
                    content: "todo".into(),
                    truncated: false,
                },
            );
            wait_for_code_preview(&mut host);

            // Resting clears idle caches without disturbing the visible viewer.
            crate::preview::clear_idle_caches(host.app());
            assert_eq!(provider.clears(), 1);
            assert!(matches!(host.app().preview.viewer, super::Viewer::Code(_)));

            // Switching to another file evicts the outgoing file.
            select(&mut host, &Location::local(&readme_path));
            provider.wait_for(&mut host, 1);
            assert_eq!(provider.evicted(), vec![todo_path.clone()]);
            provider.answer_as(
                1,
                "text/markdown",
                strata_fs::services::PreviewContent::Text {
                    content: "readme".into(),
                    truncated: false,
                },
            );
            wait_for_code_preview(&mut host);

            // Closing the preview evicts the active file.
            press(&mut host, Key::Escape, Mods::default());
            assert_eq!(provider.evicted(), vec![todo_path, readme_path]);
        },
    );
}

fn marquee_fixture(host: &mut Offscreen) -> tempfile::TempDir {
    let folder = tempfile::tempdir().expect("tempdir");
    std::fs::create_dir(folder.path().join("folder")).expect("folder");
    for (name, body) in [
        ("data.csv", "name,value\nalpha,1\n"),
        ("notes.txt", "the quick brown fox\n"),
        ("page.md", "# Heading\n"),
        ("third.txt", "third preview fixture\n"),
    ] {
        std::fs::write(folder.path().join(name), body).expect("write fixture");
    }
    host.app().open(Location::local(folder.path()));
    let listed = host.run_until(PATIENCE, |host| {
        host.app()
            .browser()
            .column_entry_counts(0)
            .is_some_and(|counts| counts.total == 5)
    });
    assert!(listed, "fixture entries listed");
    while host.turn() {}
    disable_auto_preview(host);
    folder
}

fn mounted_row_rect(host: &mut Offscreen, folder: &tempfile::TempDir, name: &str) -> [f32; 4] {
    let id = crate::shell::id_of(host.app(), &Location::local(folder.path().join(name)));
    let key = strata_components::collection::element::row_key(id);
    host.runtime()
        .elements()
        .into_iter()
        .find(|el| !el.exiting && el.key.as_deref() == Some(key.as_str()))
        .unwrap_or_else(|| panic!("{name} row is mounted"))
        .visible
}

fn enable_then_hide_preview_on_folder(host: &mut Offscreen, folder: &tempfile::TempDir) {
    let notes = Location::local(folder.path().join("notes.txt"));
    select(host, &notes);
    focus_view(host);
    space(host);
    wait_for_code_preview(host);
    assert!(host.app().preview.drawer.is_open());

    let folder_loc = Location::local(folder.path().join("folder"));
    select(host, &folder_loc);
    assert!(
        host.run_until(PATIENCE, |host| !host.app().preview.drawer.is_open()),
        "moving onto folder hides the enabled preview"
    );
    assert!(host.app().preview.enabled);
    while host.turn() {}
}

#[test]
fn marquee_release_updates_anchor_and_keeps_closed_preview_closed() {
    hosted(
        MODULE,
        "marquee_release_updates_anchor_and_keeps_closed_preview_closed",
        |mut host| {
            let folder = marquee_fixture(&mut host);
            switch_view(&mut host, "list");
            enable_then_hide_preview_on_folder(&mut host, &folder);

            // Drag a marquee upward from blank space below third.txt across third.txt and page.md.
            let vp = host.app().list.single.pane.collection().viewport();
            let third = mounted_row_rect(&mut host, &folder, "third.txt");
            let page = mounted_row_rect(&mut host, &folder, "page.md");
            let start_x = vp.x + vp.w - 30.0;
            let start_y = third[1] + third[3] + 60.0;
            let end_y = page[1] + page[3] / 2.0;
            host.runtime().pointer_move(start_x, start_y);
            host.runtime().pointer_down(start_x, start_y);
            host.turn();
            host.runtime().pointer_move(start_x, end_y);
            while host.turn() {}
            assert!(
                !host.app().preview.drawer.is_open(),
                "held marquee must not open a hidden enabled preview"
            );
            host.runtime().pointer_up(start_x, end_y);
            while host.turn() {}

            assert!(
                !host.app().preview.drawer.is_open(),
                "releasing a marquee must not open a closed preview (#1122)"
            );
            assert!(host.app().preview.current.is_none());

            // Subsequent Shift+Up extends from the marquee's top boundary (page.md -> notes.txt)
            // rather than jumping back to the stale pre-marquee anchor (folder).
            press(
                &mut host,
                Key::Up,
                Mods {
                    shift: true,
                    ..Mods::default()
                },
            );
            let selected: Vec<String> = host
                .app()
                .browser()
                .selected_entries()
                .into_iter()
                .map(|entry| entry.display_name)
                .collect();
            assert_eq!(selected, vec!["notes.txt", "page.md", "third.txt"]);

            // Keyboard focus resumes the still-enabled preview.
            let notes = Location::local(folder.path().join("notes.txt"));
            assert!(
                host.run_until(PATIENCE, |host| previews(host, &notes)),
                "keyboard navigation resumes preview after marquee"
            );
        },
    );
}

#[test]
fn columns_marquee_release_updates_anchor_and_keeps_closed_preview_closed() {
    hosted(
        MODULE,
        "columns_marquee_release_updates_anchor_and_keeps_closed_preview_closed",
        |mut host| {
            let folder = marquee_fixture(&mut host);
            switch_view(&mut host, "columns");
            enable_then_hide_preview_on_folder(&mut host, &folder);

            // Drag a marquee upward in column 0 across third.txt and page.md and release.
            let third = mounted_row_rect(&mut host, &folder, "third.txt");
            let page = mounted_row_rect(&mut host, &folder, "page.md");
            let start_x = third[0] + third[2] - 12.0;
            let start_y = third[1] + third[3] + 60.0;
            let end_y = page[1] + page[3] / 2.0;
            host.runtime().pointer_move(start_x, start_y);
            host.runtime().pointer_down(start_x, start_y);
            host.turn();
            host.runtime().pointer_move(start_x, end_y);
            while host.turn() {}
            assert!(
                !host.app().preview.drawer.is_open(),
                "held marquee in Columns must not open a hidden enabled preview"
            );
            host.runtime().pointer_up(start_x, end_y);
            while host.turn() {}

            assert!(
                !host.app().preview.drawer.is_open(),
                "releasing a marquee in Columns must not open a closed preview (#1122)"
            );
            assert!(host.app().preview.current.is_none());

            // Subsequent Shift+Up extends from page.md -> notes.txt and resumes preview.
            press(
                &mut host,
                Key::Up,
                Mods {
                    shift: true,
                    ..Mods::default()
                },
            );
            let selected: Vec<String> = host
                .app()
                .browser()
                .selected_entries()
                .into_iter()
                .map(|entry| entry.display_name)
                .collect();
            assert_eq!(selected, vec!["notes.txt", "page.md", "third.txt"]);

            let notes = Location::local(folder.path().join("notes.txt"));
            assert!(
                host.run_until(PATIENCE, |host| previews(host, &notes)),
                "keyboard navigation in Columns resumes preview after marquee"
            );
        },
    );
}

#[test]
fn shift_marquee_over_selected_pair_keeps_closed_preview_closed_and_followup_resumes() {
    hosted(
        MODULE,
        "shift_marquee_over_selected_pair_keeps_closed_preview_closed_and_followup_resumes",
        |mut host| {
            let folder = marquee_fixture(&mut host);
            switch_view(&mut host, "list");

            // Enable preview on notes.txt, then Ctrl+click folder so [folder, notes.txt] are both
            // selected with cursor on folder and the enabled preview hidden.
            let notes = Location::local(folder.path().join("notes.txt"));
            select(&mut host, &notes);
            focus_view(&mut host);
            space(&mut host);
            wait_for_code_preview(&mut host);
            assert!(host.app().preview.drawer.is_open());

            let folder_rect = mounted_row_rect(&mut host, &folder, "folder");
            let (fx, fy) = (folder_rect[0] + 24.0, folder_rect[1] + folder_rect[3] / 2.0);
            host.modifiers(ctrl());
            host.runtime().pointer_move(fx, fy);
            host.runtime().pointer_down(fx, fy);
            host.turn();
            host.runtime().pointer_up(fx, fy);
            host.modifiers(Mods::default());
            assert!(
                host.run_until(PATIENCE, |host| !host.app().preview.drawer.is_open()),
                "Ctrl+clicking folder hides the enabled preview while keeping both selected"
            );
            while host.turn() {}

            // Shift+marquee across already-selected [folder, notes.txt] with NO intermediate poll:
            // begin_band(Add) and band() return Changed::NONE; only end_band moves cursor to notes.txt.
            let vp = host.app().list.single.pane.collection().viewport();
            let notes_rect = mounted_row_rect(&mut host, &folder, "notes.txt");
            let drag_x = vp.x + vp.w - 30.0;
            let start_y = folder_rect[1] + folder_rect[3] / 2.0;
            let end_y = notes_rect[1] + notes_rect[3] / 2.0;
            host.modifiers(Mods {
                shift: true,
                ..Mods::default()
            });
            host.runtime().pointer_move(drag_x, start_y);
            host.runtime().pointer_down(drag_x, start_y);
            host.runtime().pointer_move(drag_x, end_y);
            host.runtime().pointer_up(drag_x, end_y);
            host.modifiers(Mods::default());
            while host.turn() {}

            assert_eq!(
                host.app()
                    .browser()
                    .focused_entry()
                    .map(|entry| entry.display_name),
                Some("notes.txt".to_owned()),
                "end_band aligned cursor onto notes.txt"
            );
            assert!(
                !host.app().preview.drawer.is_open(),
                "no-intermediate-poll Shift+marquee release must not reopen a closed preview"
            );
            assert!(host.app().preview.current.is_none());

            // Immediate follow-up Down arrow resumes the enabled preview on page.md.
            press(&mut host, Key::Down, Mods::default());
            let page = Location::local(folder.path().join("page.md"));
            assert!(
                host.run_until(PATIENCE, |host| previews(host, &page)),
                "immediate follow-up arrow navigation resumes the enabled preview"
            );
        },
    );
}

#[test]
fn post_marquee_empty_click_cancel_and_ctrl_untoggle_keep_closed_preview_closed() {
    hosted(
        MODULE,
        "post_marquee_empty_click_cancel_and_ctrl_untoggle_keep_closed_preview_closed",
        |mut host| {
            let folder = marquee_fixture(&mut host);
            switch_view(&mut host, "list");
            enable_then_hide_preview_on_folder(&mut host, &folder);

            let vp = host.app().list.single.pane.collection().viewport();
            let third = mounted_row_rect(&mut host, &folder, "third.txt");
            let page = mounted_row_rect(&mut host, &folder, "page.md");
            let blank_x = vp.x + vp.w - 30.0;
            let blank_y = third[1] + third[3] + 60.0;
            let page_y = page[1] + page[3] / 2.0;

            // 1. Marquee-select page.md and third.txt: cursor lands on page.md, preview stays closed.
            host.runtime().pointer_move(blank_x, blank_y);
            host.runtime().pointer_down(blank_x, blank_y);
            host.turn();
            host.runtime().pointer_move(blank_x, page_y);
            while host.turn() {}
            host.runtime().pointer_up(blank_x, page_y);
            while host.turn() {}
            assert!(!host.app().preview.drawer.is_open());
            assert!(host.app().preview.current.is_none());

            // 2. Clicking blank space clears selection while keeping cursor on page.md: preview must stay closed.
            host.runtime().pointer_move(blank_x, blank_y);
            host.runtime().pointer_down(blank_x, blank_y);
            host.turn();
            host.runtime().pointer_up(blank_x, blank_y);
            while host.turn() {}
            assert!(host.app().browser().selected_entries().is_empty());
            assert!(
                !host.app().preview.drawer.is_open(),
                "clicking empty space after a marquee must not reopen a closed preview"
            );

            // 3. Starting a second marquee across page.md and third.txt keeps preview closed.
            host.runtime().pointer_down(blank_x, blank_y);
            host.turn();
            host.runtime().pointer_move(blank_x, page_y);
            while host.turn() {}
            host.runtime().pointer_up(blank_x, page_y);
            while host.turn() {}
            assert!(!host.app().preview.drawer.is_open());

            // 4. Cancelling a Ctrl+marquee with Escape restores selection and keeps preview closed.
            host.modifiers(ctrl());
            host.runtime().pointer_move(blank_x, blank_y);
            host.runtime().pointer_down(blank_x, blank_y);
            host.turn();
            host.runtime().pointer_move(blank_x, page_y);
            while host.turn() {}
            press(&mut host, Key::Escape, ctrl());
            host.runtime().pointer_up(blank_x, page_y);
            host.modifiers(Mods::default());
            while host.turn() {}
            assert!(
                !host.app().preview.drawer.is_open(),
                "cancelling a Ctrl+marquee with Escape must not reopen a closed preview"
            );

            // 5. Untoggling every selected entry with Ctrl+marquee keeps preview closed.
            host.modifiers(ctrl());
            host.runtime().pointer_move(blank_x, blank_y);
            host.runtime().pointer_down(blank_x, blank_y);
            host.turn();
            host.runtime().pointer_move(blank_x, page_y);
            while host.turn() {}
            host.runtime().pointer_up(blank_x, page_y);
            host.modifiers(Mods::default());
            while host.turn() {}
            assert!(host.app().browser().selected_entries().is_empty());
            assert!(
                !host.app().preview.drawer.is_open(),
                "Ctrl+marquee untoggling all entries must not reopen a closed preview"
            );

            // 6. Clicking an entry explicitly resumes the still-enabled preview.
            let notes = mounted_row_rect(&mut host, &folder, "notes.txt");
            let (nx, ny) = (notes[0] + 24.0, notes[1] + notes[3] / 2.0);
            host.runtime().pointer_move(nx, ny);
            host.runtime().pointer_down(nx, ny);
            host.turn();
            host.runtime().pointer_up(nx, ny);
            while host.turn() {}
            let notes_loc = Location::local(folder.path().join("notes.txt"));
            assert!(
                host.run_until(PATIENCE, |host| previews(host, &notes_loc)),
                "clicking an entry after marquee/empty-click/cancel/untoggle resumes preview"
            );
        },
    );
}
