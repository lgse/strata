// SPDX-License-Identifier: MIT

use std::{cell::RefCell, ffi::OsString, rc::Rc};

use rune::{Key, KeyEvent, Mods, Tx};
use strata_components::{contract::EntrySource, footer::FilterCounts};
use strata_core::model::{EntryKind, FileEntry, Location, MetadataValue, SortDirection};
use strata_fs::app::BrowserEvent;

use super::super::{Where, footer_counts, is_open, marks, shows_in_place, status};
use crate::{
    App,
    host::offscreen::Offscreen,
    icons::Icons,
    list::List,
    single::listing_marks,
    test_support::{
        PATIENCE,
        remote::{RemoteFileSource, remote_directory_entry, remote_file_entry},
        view::{all, hosted_in_with_source, hosted_on_with_source_and_settings, idle, press, text},
    },
};

const MODULE: &str = "filter::tests::in_place";

fn trash_entry(uri: &str, display_name: &str) -> FileEntry {
    FileEntry {
        location: Location::uri(uri),
        thumbnail_path: None,
        native_name: OsString::from(uri.rsplit('/').next().unwrap_or(display_name)),
        display_name: display_name.to_owned(),
        kind: EntryKind::File,
        size: MetadataValue::Unavailable,
        modified_unix_seconds: MetadataValue::Unavailable,
        created_unix_seconds: MetadataValue::Unavailable,
        recent_unix_seconds: MetadataValue::Unavailable,
        recent_uri: None,
        mode: MetadataValue::Unavailable,
        image_dimensions: MetadataValue::Unavailable,
        child_count: MetadataValue::Unavailable,
        duration_seconds: MetadataValue::Unavailable,
        listable: MetadataValue::Unavailable,
        is_hidden: false,
    }
}

fn ctrl() -> Mods {
    Mods {
        ctrl: true,
        ..Mods::default()
    }
}

fn type_text(host: &mut Offscreen, input: &str) {
    for ch in input.chars() {
        press(host, Key::Text(ch.to_string()), Mods::default());
    }
}

fn replace_filter_text(host: &mut Offscreen, input: &str) {
    let existing = host.app().filter.state.text().chars().count();
    for _ in 0..existing {
        press(host, Key::Backspace, Mods::default());
    }
    type_text(host, input);
}

fn shown_names(app: &App, place: Where, depth: usize) -> Vec<String> {
    let Some((source, _)) = place.shown_with_selection(app, depth) else {
        return Vec::new();
    };
    (0..source.len())
        .map(|i| source.entry(i).name.to_owned())
        .collect()
}

fn open_non_local(host: &mut Offscreen, place: Where, uri: &str, expected: usize) {
    host.app().open(Location::uri(uri));
    let listed = host.run_until(PATIENCE, |h| {
        place.listed(h.app(), 0)
            && place
                .listing(h.app(), 0)
                .is_some_and(|listing| listing.len() == expected)
    });
    assert!(listed, "{place:?}: `{uri}` did not list {expected} entries");
    idle(host);
}

fn focus_view(host: &mut Offscreen, place: Where) {
    host.runtime().update(|_: &mut App, tx: &mut Tx| {
        tx.focus(place.view_key(), true);
    });
    idle(host);
}

fn focused_key(host: &mut Offscreen) -> Option<String> {
    let mut focused = None;
    host.runtime()
        .update(|_: &mut App, tx: &mut Tx| focused = tx.focused().map(str::to_owned));
    focused
}

fn status_texts(host: &mut Offscreen) -> Vec<String> {
    let tree = host.tree();
    all(&tree, &|node| node["key"] == "filter-status")
        .into_iter()
        .map(|node| text(node, "name"))
        .collect()
}

fn view_enter_target(
    app: &App,
    place: Where,
    depth: usize,
    id: strata_components::contract::EntryId,
) -> bool {
    match place {
        Where::Columns => crate::columns::row_marks(app, depth, id).enter_target,
        Where::Icons => listing_marks::<Icons>(app, id).enter_target,
        Where::List => listing_marks::<List>(app, id).enter_target,
    }
}

fn trash_source() -> RemoteFileSource {
    let source = RemoteFileSource::new();
    source.mark_mounted("trash:///");
    source.set_listing(
        "trash:///",
        vec![
            trash_entry("trash:///opaque-01", "Annual Budget.pdf"),
            trash_entry("trash:///opaque-02", "Meeting Notes.md"),
            trash_entry("trash:///opaque-03", "notes_draft.txt"),
            trash_entry("trash:///opaque-04", "Project Report.txt"),
        ],
    );
    source
}

fn assert_trash_filter_narrows_in_place(mode: &'static str, place: Where, name: &str) {
    let source = trash_source();
    hosted_in_with_source(
        (MODULE, name),
        mode,
        move || Rc::new(source),
        |mut host| {
            open_non_local(&mut host, place, "trash:///", 4);
            focus_view(&mut host, place);

            press(&mut host, Key::Text("f".to_owned()), ctrl());
            assert!(is_open(host.app()), "{mode}: Ctrl+F should open filter");

            // Substring matching against Trash display names (not raw URIs).
            type_text(&mut host, "note");
            assert!(shows_in_place(host.app(), 0));
            assert_eq!(
                shown_names(host.app(), place, 0),
                vec!["Meeting Notes.md", "notes_draft.txt"],
                "{mode}: substring filter should match display names in order"
            );
            assert_eq!(
                footer_counts(host.app()),
                Some(FilterCounts {
                    files: 2,
                    folders: 0,
                    displayed: true,
                }),
                "{mode}: footer counts should reflect narrowed in-place matches"
            );

            // Multi-word matching.
            replace_filter_text(&mut host, "meeting md");
            assert_eq!(
                shown_names(host.app(), place, 0),
                vec!["Meeting Notes.md"],
                "{mode}: multi-word filter should match all words (field={:?})",
                host.app().filter.state.text()
            );

            // Wildcard `*` matching.
            replace_filter_text(&mut host, "*report*");
            assert_eq!(
                shown_names(host.app(), place, 0),
                vec!["Project Report.txt"],
                "{mode}: wildcard filter should match"
            );

            // 4+-character typo tolerance.
            replace_filter_text(&mut host, "repoxt");
            assert_eq!(
                shown_names(host.app(), place, 0),
                vec!["Project Report.txt"],
                "{mode}: typo-tolerant filter should match within one edit"
            );

            // Zero matches shows "No matching files".
            replace_filter_text(&mut host, "zzzz");
            assert!(shown_names(host.app(), place, 0).is_empty());
            assert_eq!(
                footer_counts(host.app()),
                Some(FilterCounts {
                    files: 0,
                    folders: 0,
                    displayed: true,
                }),
                "{mode}: footer counts should report zero matches when empty"
            );
            assert_eq!(
                status(host.app()).as_deref(),
                Some("No matching files"),
                "{mode}: empty in-place filter should report No matching files"
            );
            assert_eq!(
                status_texts(&mut host),
                vec!["No matching files"],
                "{mode}: No matching files should render in the view"
            );

            // Escape from the field closes and restores all 4 entries.
            press(&mut host, Key::Escape, Mods::default());
            assert!(!is_open(host.app()));
            assert!(!shows_in_place(host.app(), 0));
            assert_eq!(footer_counts(host.app()), None);
            assert_eq!(status(host.app()), None);
            assert_eq!(
                shown_names(host.app(), place, 0),
                vec![
                    "Annual Budget.pdf",
                    "Meeting Notes.md",
                    "notes_draft.txt",
                    "Project Report.txt",
                ],
                "{mode}: closing filter should restore all entries"
            );
        },
    );
}

#[test]
fn trash_filter_narrows_in_place_in_columns() {
    assert_trash_filter_narrows_in_place(
        "columns",
        Where::Columns,
        "trash_filter_narrows_in_place_in_columns",
    );
}

#[test]
fn trash_filter_narrows_in_place_in_icons() {
    assert_trash_filter_narrows_in_place(
        "icons",
        Where::Icons,
        "trash_filter_narrows_in_place_in_icons",
    );
}

#[test]
fn trash_filter_narrows_in_place_in_list() {
    assert_trash_filter_narrows_in_place(
        "list",
        Where::List,
        "trash_filter_narrows_in_place_in_list",
    );
}

fn assert_recent_enter_target_and_escape_from_rows(mode: &'static str, place: Where, name: &str) {
    let source = RemoteFileSource::new();
    source.mark_mounted("recent:///");
    source.set_listing(
        "recent:///",
        vec![
            remote_file_entry(Location::uri("recent:///alpha_notes.md"), "alpha_notes.md"),
            remote_file_entry(Location::uri("recent:///beta_notes.md"), "beta_notes.md"),
            remote_file_entry(Location::uri("recent:///zebra.png"), "zebra.png"),
        ],
    );
    hosted_in_with_source(
        (MODULE, name),
        mode,
        move || Rc::new(source),
        |mut host| {
            open_non_local(&mut host, place, "recent:///", 3);
            focus_view(&mut host, place);

            let opened: Rc<RefCell<Vec<Location>>> = Rc::default();
            let sink = Rc::clone(&opened);
            host.app().browser().observe(move |event| {
                if let BrowserEvent::OpenRequested { location } = event {
                    sink.borrow_mut().push(location.clone());
                }
            });

            // Select beta_notes.md (index 1) before filtering.
            host.app().browser().select(0, 1);
            idle(&mut host);

            press(&mut host, Key::Text("f".to_owned()), ctrl());
            type_text(&mut host, "notes");

            assert_eq!(
                shown_names(host.app(), place, 0),
                vec!["alpha_notes.md", "beta_notes.md"],
            );

            // In-place filtering keeps beta_notes.md selected while outlining the top match for Enter.
            let (alpha_id, beta_id) = {
                let (src, sel) = place
                    .shown_with_selection(host.app(), 0)
                    .expect("shown listing");
                let alpha = src.id_at(0);
                let beta = src.id_at(1);
                assert!(
                    sel.is_selected_at(src, 1),
                    "{mode}: matching selected row should remain selected in place"
                );
                (alpha, beta)
            };
            assert!(
                marks(host.app(), 0, alpha_id).enter_target,
                "{mode}: top in-place match should be the Enter target"
            );
            assert!(
                view_enter_target(host.app(), place, 0, alpha_id),
                "{mode}: view row marks should draw Enter target on top in-place match"
            );
            assert!(!marks(host.app(), 0, beta_id).enter_target);

            // Down moves focus from the filter field into the filtered listing and picks top row.
            press(&mut host, Key::Down, Mods::default());
            assert_eq!(
                focused_key(&mut host).as_deref(),
                Some(place.view_key()),
                "{mode}: Down should focus the filtered listing"
            );
            assert!(
                !marks(host.app(), 0, alpha_id).enter_target,
                "{mode}: outline should clear once focus moves to results"
            );

            // Escape while focused on the filtered listing dismisses the filter and restores all rows.
            press(&mut host, Key::Escape, Mods::default());
            assert!(
                !is_open(host.app()),
                "{mode}: Escape from focused filtered row should dismiss the filter"
            );
            assert_eq!(
                shown_names(host.app(), place, 0),
                vec!["alpha_notes.md", "beta_notes.md", "zebra.png"],
                "{mode}: Escape from focused filtered row should restore all entries"
            );

            // Re-open Ctrl+F, narrow to "notes", and press Enter from the field to activate the outlined top match.
            press(&mut host, Key::Text("f".to_owned()), ctrl());
            type_text(&mut host, "notes");
            assert!(marks(host.app(), 0, alpha_id).enter_target);
            press(&mut host, Key::Enter, Mods::default());
            assert_eq!(
                *opened.borrow(),
                vec![Location::uri("recent:///alpha_notes.md")],
                "{mode}: Enter from filter field should activate the Enter target"
            );
        },
    );
}

#[test]
fn recent_enter_target_and_escape_from_rows_in_columns() {
    assert_recent_enter_target_and_escape_from_rows(
        "columns",
        Where::Columns,
        "recent_enter_target_and_escape_from_rows_in_columns",
    );
}

#[test]
fn recent_enter_target_and_escape_from_rows_in_icons() {
    assert_recent_enter_target_and_escape_from_rows(
        "icons",
        Where::Icons,
        "recent_enter_target_and_escape_from_rows_in_icons",
    );
}

#[test]
fn recent_enter_target_and_escape_from_rows_in_list() {
    assert_recent_enter_target_and_escape_from_rows(
        "list",
        Where::List,
        "recent_enter_target_and_escape_from_rows_in_list",
    );
}

fn assert_remote_updates_and_sorting_reapply_filter(mode: &'static str, place: Where, name: &str) {
    let source = RemoteFileSource::new();
    source.mark_mounted("sftp://server/share");
    source.set_listing(
        "sftp://server/share",
        vec![
            remote_file_entry(
                Location::uri("sftp://server/share/alpha_log.txt"),
                "alpha_log.txt",
            ),
            remote_file_entry(
                Location::uri("sftp://server/share/gamma_log.txt"),
                "gamma_log.txt",
            ),
            remote_file_entry(Location::uri("sftp://server/share/readme.md"), "readme.md"),
        ],
    );
    let updater = source.clone();
    hosted_in_with_source(
        (MODULE, name),
        mode,
        move || Rc::new(source),
        |mut host| {
            open_non_local(&mut host, place, "sftp://server/share", 3);
            focus_view(&mut host, place);

            press(&mut host, Key::Text("f".to_owned()), ctrl());
            type_text(&mut host, "log");
            assert_eq!(
                shown_names(host.app(), place, 0),
                vec!["alpha_log.txt", "gamma_log.txt"],
            );

            // Underlying remote directory updates while Ctrl+F stays open.
            updater.set_listing(
                "sftp://server/share",
                vec![
                    remote_file_entry(
                        Location::uri("sftp://server/share/alpha_log.txt"),
                        "alpha_log.txt",
                    ),
                    remote_file_entry(
                        Location::uri("sftp://server/share/beta_log.txt"),
                        "beta_log.txt",
                    ),
                    remote_file_entry(Location::uri("sftp://server/share/other.bin"), "other.bin"),
                ],
            );
            host.app().browser().refresh_all();
            let updated = host.run_until(PATIENCE, |h| {
                shown_names(h.app(), place, 0) == vec!["alpha_log.txt", "beta_log.txt"]
            });
            assert!(
                updated,
                "{mode}: underlying column refresh should re-apply active in-place filter, got {:?}",
                shown_names(host.app(), place, 0)
            );

            // Reversing sort order while Ctrl+F stays open preserves the filter in new sort order.
            host.app()
                .browser()
                .set_sort_direction(0, SortDirection::Descending);
            let sorted = host.run_until(PATIENCE, |h| {
                shown_names(h.app(), place, 0) == vec!["beta_log.txt", "alpha_log.txt"]
            });
            assert!(
                sorted,
                "{mode}: sorting should re-apply active in-place filter in the new order, got {:?}",
                shown_names(host.app(), place, 0)
            );

            // Closing restores all updated entries in the current sort order.
            press(&mut host, Key::Escape, Mods::default());
            assert_eq!(
                shown_names(host.app(), place, 0),
                vec!["other.bin", "beta_log.txt", "alpha_log.txt"],
            );
        },
    );
}

#[test]
fn remote_updates_and_sorting_reapply_filter_in_columns() {
    assert_remote_updates_and_sorting_reapply_filter(
        "columns",
        Where::Columns,
        "remote_updates_and_sorting_reapply_filter_in_columns",
    );
}

#[test]
fn remote_updates_and_sorting_reapply_filter_in_icons() {
    assert_remote_updates_and_sorting_reapply_filter(
        "icons",
        Where::Icons,
        "remote_updates_and_sorting_reapply_filter_in_icons",
    );
}

#[test]
fn remote_updates_and_sorting_reapply_filter_in_list() {
    assert_remote_updates_and_sorting_reapply_filter(
        "list",
        Where::List,
        "remote_updates_and_sorting_reapply_filter_in_list",
    );
}

#[test]
fn multi_column_non_local_filter_only_narrows_targeted_column() {
    let source = RemoteFileSource::new();
    source.mark_mounted("sftp://server/share");
    source.mark_mounted("sftp://server/share/docs");
    source.set_listing(
        "sftp://server/share",
        vec![
            remote_directory_entry("sftp://server/share/docs", "docs"),
            remote_file_entry(Location::uri("sftp://server/share/alpha.txt"), "alpha.txt"),
            remote_file_entry(Location::uri("sftp://server/share/beta.txt"), "beta.txt"),
        ],
    );
    source.set_listing(
        "sftp://server/share/docs",
        vec![
            remote_file_entry(
                Location::uri("sftp://server/share/docs/archive.zip"),
                "archive.zip",
            ),
            remote_file_entry(
                Location::uri("sftp://server/share/docs/notes.md"),
                "notes.md",
            ),
            remote_file_entry(Location::uri("sftp://server/share/docs/spec.md"), "spec.md"),
        ],
    );
    hosted_in_with_source(
        (
            MODULE,
            "multi_column_non_local_filter_only_narrows_targeted_column",
        ),
        "columns",
        move || Rc::new(source),
        |mut host| {
            open_non_local(&mut host, Where::Columns, "sftp://server/share", 3);
            host.app()
                .browser()
                .descend(0, Location::uri("sftp://server/share/docs"));
            let opened = host.run_until(PATIENCE, |h| {
                Where::Columns.listed(h.app(), 1)
                    && shown_names(h.app(), Where::Columns, 1).len() == 3
            });
            assert!(opened, "child remote column did not open");
            host.app().browser().set_active_column(1);
            idle(&mut host);
            focus_view(&mut host, Where::Columns);

            press(&mut host, Key::Text("f".to_owned()), ctrl());
            type_text(&mut host, "spec");

            assert_eq!(
                shown_names(host.app(), Where::Columns, 1),
                vec!["spec.md"],
                "column 1 should narrow to matching row"
            );
            assert_eq!(
                shown_names(host.app(), Where::Columns, 0),
                vec!["docs", "alpha.txt", "beta.txt"],
                "column 0 must remain untouched while filtering column 1"
            );

            // Clearing/closing restores column 1 without touching column 0.
            press(&mut host, Key::Escape, Mods::default());
            assert_eq!(
                shown_names(host.app(), Where::Columns, 1),
                vec!["archive.zip", "notes.md", "spec.md"],
            );
            assert_eq!(
                shown_names(host.app(), Where::Columns, 0),
                vec!["docs", "alpha.txt", "beta.txt"],
            );
        },
    );
}

fn assert_tenxer_f_filter_on_non_local(mode: &'static str, place: Where, name: &str) {
    let source = RemoteFileSource::new();
    source.mark_mounted("sftp://server/share");
    source.set_listing(
        "sftp://server/share",
        vec![
            remote_file_entry(
                Location::uri("sftp://server/share/alpha_log.txt"),
                "alpha_log.txt",
            ),
            remote_file_entry(
                Location::uri("sftp://server/share/beta_log.txt"),
                "beta_log.txt",
            ),
            remote_file_entry(Location::uri("sftp://server/share/readme.md"), "readme.md"),
        ],
    );
    hosted_on_with_source_and_settings(
        (MODULE, name),
        mode,
        "tenxer_mode = true\n".to_owned(),
        move || Rc::new(source),
        |mut host| {
            open_non_local(&mut host, place, "sftp://server/share", 3);
            focus_view(&mut host, place);

            press(&mut host, Key::Text("f".to_owned()), Mods::default());
            for ch in "log".chars() {
                host.runtime().key(KeyEvent {
                    key: Key::Text(ch.to_string()),
                    mods: Mods::default(),
                });
            }
            idle(&mut host);

            assert!(shows_in_place(host.app(), 0));
            assert_eq!(
                shown_names(host.app(), place, 0),
                vec!["alpha_log.txt", "beta_log.txt"],
                "{mode}: 10xer `f` should narrow non-local listing in place"
            );

            press(&mut host, Key::Enter, Mods::default());
            assert_eq!(
                focused_key(&mut host).as_deref(),
                Some(place.view_key()),
                "{mode}: committing 10xer `f` should return focus to view"
            );

            // Visual range Escape order: first Escape ends the visual range while keeping the `f` filter.
            press(&mut host, Key::Text("v".to_owned()), Mods::default());
            press(&mut host, Key::Escape, Mods::default());
            assert!(
                is_open(host.app()) && shows_in_place(host.app(), 0),
                "{mode}: first Escape in 10xer should end visual range before dismissing in-place `f` filter"
            );
            assert_eq!(
                shown_names(host.app(), place, 0),
                vec!["alpha_log.txt", "beta_log.txt"],
            );

            press(&mut host, Key::Escape, Mods::default());
            assert!(!is_open(host.app()));
            assert_eq!(
                shown_names(host.app(), place, 0),
                vec!["alpha_log.txt", "beta_log.txt", "readme.md"],
                "{mode}: second Escape in 10xer should clear non-local `f` filter"
            );
        },
    );
}

#[test]
fn tenxer_f_filter_on_non_local_in_columns() {
    assert_tenxer_f_filter_on_non_local(
        "columns",
        Where::Columns,
        "tenxer_f_filter_on_non_local_in_columns",
    );
}

#[test]
fn tenxer_f_filter_on_non_local_in_icons() {
    assert_tenxer_f_filter_on_non_local(
        "icons",
        Where::Icons,
        "tenxer_f_filter_on_non_local_in_icons",
    );
}

#[test]
fn tenxer_f_filter_on_non_local_in_list() {
    assert_tenxer_f_filter_on_non_local(
        "list",
        Where::List,
        "tenxer_f_filter_on_non_local_in_list",
    );
}

fn assert_space_preview_and_select_all_on_in_place_rows(
    mode: &'static str,
    place: Where,
    name: &str,
) {
    let source = RemoteFileSource::new();
    source.mark_mounted("sftp://server/share");
    source.set_listing(
        "sftp://server/share",
        vec![
            remote_file_entry(
                Location::uri("sftp://server/share/alpha_log.txt"),
                "alpha_log.txt",
            ),
            remote_file_entry(
                Location::uri("sftp://server/share/beta_log.txt"),
                "beta_log.txt",
            ),
            remote_file_entry(Location::uri("sftp://server/share/readme.md"), "readme.md"),
        ],
    );
    hosted_in_with_source(
        (MODULE, name),
        mode,
        move || Rc::new(source),
        |mut host| {
            open_non_local(&mut host, place, "sftp://server/share", 3);
            focus_view(&mut host, place);

            press(&mut host, Key::Text("f".to_owned()), ctrl());
            type_text(&mut host, "log");
            assert_eq!(
                shown_names(host.app(), place, 0),
                vec!["alpha_log.txt", "beta_log.txt"],
            );

            // Move focus onto the filtered row and trigger Space quick preview.
            press(&mut host, Key::Down, Mods::default());
            assert_eq!(focused_key(&mut host).as_deref(), Some(place.view_key()));
            press(&mut host, Key::Text(" ".to_owned()), Mods::default());
            assert!(
                crate::preview::is_open(host.app()),
                "{mode}: Space on a focused in-place filtered row should open quick preview"
            );
            press(&mut host, Key::Text(" ".to_owned()), Mods::default());
            assert!(
                !crate::preview::is_open(host.app()),
                "{mode}: Space again should close quick preview"
            );

            // Select All must select ONLY the visible matching rows in Browser, never filtered-out rows.
            host.runtime().update(|app: &mut App, tx: &mut Tx| {
                let _ = crate::commands::run(app, "select-all", crate::commands::On::Column(0), tx);
            });
            idle(&mut host);
            let mut selected: Vec<String> = host
                .app()
                .browser()
                .selected_entries()
                .into_iter()
                .map(|entry| entry.display_name)
                .collect();
            selected.sort();
            assert_eq!(
                selected,
                vec!["alpha_log.txt", "beta_log.txt"],
                "{mode}: select-all on an in-place filtered view must not select filtered-out entries"
            );
        },
    );
}

#[test]
fn space_preview_and_select_all_on_in_place_rows_in_columns() {
    assert_space_preview_and_select_all_on_in_place_rows(
        "columns",
        Where::Columns,
        "space_preview_and_select_all_on_in_place_rows_in_columns",
    );
}

#[test]
fn space_preview_and_select_all_on_in_place_rows_in_icons() {
    assert_space_preview_and_select_all_on_in_place_rows(
        "icons",
        Where::Icons,
        "space_preview_and_select_all_on_in_place_rows_in_icons",
    );
}

#[test]
fn space_preview_and_select_all_on_in_place_rows_in_list() {
    assert_space_preview_and_select_all_on_in_place_rows(
        "list",
        Where::List,
        "space_preview_and_select_all_on_in_place_rows_in_list",
    );
}
