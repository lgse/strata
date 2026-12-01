// SPDX-License-Identifier: MIT

use rune::{Key, Mods, WheelEvent};
use strata_core::util::{DateDisplay, DateFormat, modified_date_for_seconds, set_date_format};

use super::LIST;
use crate::{
    host::offscreen::Offscreen,
    shell,
    test_support::{
        PATIENCE,
        view::{Shape, hosted_with, idle, open, press},
    },
};

const MODULE: &str = "list::tests::tooltips";
const LONG_NAME: &str =
    "extremely-long-filename-that-will-certainly-truncate-in-the-list-name-column.txt";

const COLUMNS: Shape = Shape {
    described: "Columns view",
    list: "list-box",
    entry: "list-box-option",
};

const ICONS: Shape = Shape {
    described: "Icons view",
    list: "grid",
    entry: "grid-cell",
};

fn hover_rect_with_box(host: &mut Offscreen, rect: [f32; 4]) -> Option<(String, [f32; 4])> {
    let rt = host.runtime();
    rt.pointer_move(rect[0] + rect[2] * 0.5, rect[1] + rect[3] * 0.5);
    rt.frame(1.0 / 60.0);
    let delay = rt
        .help_delay
        .max(strata_components::tooltip::ENTRY_DELAY_SECS);
    rt.frame(delay + 0.1);
    rt.help_tooltip()
        .map(|(text, bounds)| (text.to_owned(), bounds))
}

fn hover_rect(host: &mut Offscreen, rect: [f32; 4]) -> Option<String> {
    hover_rect_with_box(host, rect).map(|(text, _)| text)
}

fn wait_stationary(host: &mut Offscreen) {
    let wait = host
        .runtime_ref()
        .help_delay
        .max(strata_components::tooltip::ENTRY_DELAY_SECS)
        + 0.15;
    let _ = host.step_virtual(1.0 / 60.0);
    let _ = host.step_virtual(wait);
}

fn find_rect(host: &Offscreen, pred: impl Fn(&rune::ElementInfo) -> bool) -> [f32; 4] {
    host.elements()
        .into_iter()
        .find(pred)
        .expect("mounted element")
        .rect
}

fn has_modified_for_mode(host: &Offscreen, mode: &str) -> bool {
    let listing = match mode {
        "columns" => host.app().columns.listing(0),
        "icons" => host.app().icons.single.pane.listing(),
        "list" => host.app().list.single.pane.listing(),
        _ => None,
    };
    listing
        .and_then(|col| col.row_at(0))
        .and_then(|row| row.facts().modified)
        .is_some()
}

fn set_live_date_format(host: &mut Offscreen, format: DateFormat) {
    let mut tx = rune::Tx::default();
    shell::saved(host.app_mut()).change(|s| s.date_format = format.as_str().to_owned());
    shell::sync_live_preferences(host.app_mut(), &mut tx);
    let _ = host.turn();
    host.runtime().frame(1.0 / 60.0);
}

#[test]
fn columns_rows_show_name_and_modified_date_tooltip_and_update_on_date_format_change() {
    hosted_with(
        MODULE,
        "columns",
        "date_format = \"iso\"\n".to_owned(),
        "columns_rows_show_name_and_modified_date_tooltip_and_update_on_date_format_change",
        |mut host| {
            let folder = tempfile::tempdir().expect("tempdir");
            std::fs::write(folder.path().join("alpha.txt"), "hello\n").expect("write");
            open(&mut host, COLUMNS, folder.path());
            assert!(host.run_until(PATIENCE, |h| {
                has_modified_for_mode(h, "columns")
                    && h.elements()
                        .iter()
                        .any(|e| e.label.as_deref() == Some("alpha.txt"))
            }));

            let row_rect = find_rect(&host, |e| e.label.as_deref() == Some("alpha.txt"));
            let iso_tip = hover_rect(&mut host, row_rect).expect("iso tooltip");
            let mtime = host
                .app()
                .columns
                .listing(0)
                .and_then(|col| col.row_at(0))
                .and_then(|row| row.facts().modified)
                .expect("known modified timestamp");
            set_date_format(DateFormat::Iso8601);
            let expected_iso = format!(
                "alpha.txt\n{}",
                modified_date_for_seconds(mtime, DateDisplay::Preferred)
            );
            assert_eq!(iso_tip, expected_iso);

            set_live_date_format(&mut host, DateFormat::Long);
            let long_tip = hover_rect(&mut host, row_rect).expect("long tooltip");
            let expected_long = format!(
                "alpha.txt\n{}",
                modified_date_for_seconds(mtime, DateDisplay::Preferred)
            );
            assert_eq!(long_tip, expected_long);
            assert_ne!(long_tip, iso_tip);
        },
    );
}

#[test]
fn icons_tiles_show_name_and_modified_date_tooltip_and_update_on_date_format_change() {
    hosted_with(
        MODULE,
        "icons",
        "date_format = \"iso\"\n".to_owned(),
        "icons_tiles_show_name_and_modified_date_tooltip_and_update_on_date_format_change",
        |mut host| {
            let folder = tempfile::tempdir().expect("tempdir");
            std::fs::write(folder.path().join("beta.txt"), "hello\n").expect("write");
            open(&mut host, ICONS, folder.path());
            assert!(host.run_until(PATIENCE, |h| {
                has_modified_for_mode(h, "icons")
                    && h.elements()
                        .iter()
                        .any(|e| e.key.as_deref() == Some("icon") && e.path.contains("/row-"))
            }));

            let icon_rect = find_rect(&host, |e| {
                e.key.as_deref() == Some("icon") && e.path.contains("/row-")
            });
            let iso_tip = hover_rect(&mut host, icon_rect).expect("iso tooltip");
            let mtime = host
                .app()
                .icons
                .single
                .pane
                .listing()
                .and_then(|col| col.row_at(0))
                .and_then(|row| row.facts().modified)
                .expect("known modified timestamp");
            set_date_format(DateFormat::Iso8601);
            let expected_iso = format!(
                "beta.txt\n{}",
                modified_date_for_seconds(mtime, DateDisplay::Preferred)
            );
            assert_eq!(iso_tip, expected_iso);

            set_live_date_format(&mut host, DateFormat::Long);
            let long_tip = hover_rect(&mut host, icon_rect).expect("long tooltip");
            let expected_long = format!(
                "beta.txt\n{}",
                modified_date_for_seconds(mtime, DateDisplay::Preferred)
            );
            assert_eq!(long_tip, expected_long);
            assert_ne!(long_tip, iso_tip);
        },
    );
}

#[test]
fn list_rows_omit_date_when_modified_column_is_visible() {
    hosted_with(
        MODULE,
        "list",
        "date_format = \"iso\"\nbrowser_list_columns = { name = 160, mode = 160, size = 90, type = 120, modified = 150 }\n"
            .to_owned(),
        "list_rows_omit_date_when_modified_column_is_visible",
        |mut host| {
            let folder = tempfile::tempdir().expect("tempdir");
            std::fs::write(folder.path().join("a.txt"), "short\n").expect("write");
            std::fs::write(folder.path().join(LONG_NAME), "long\n").expect("write");
            open(&mut host, LIST, folder.path());
            assert!(host.run_until(PATIENCE, |h| {
                h.app()
                    .list
                    .single
                    .pane
                    .listing()
                    .and_then(|col| col.row_at(0))
                    .and_then(|row| row.facts().modified)
                    .is_some()
            }));

            let short_cell = find_rect(&host, |e| {
                e.key.as_deref() == Some("cell-name") && e.label.as_deref() == Some("a.txt")
            });
            let long_cell = find_rect(&host, |e| {
                e.key.as_deref() == Some("cell-name") && e.label.as_deref() == Some(LONG_NAME)
            });
            assert_eq!(
                hover_rect(&mut host, short_cell),
                None,
                "short name needs no tooltip when Modified column is visible"
            );
            assert_eq!(
                hover_rect(&mut host, long_cell).as_deref(),
                Some(LONG_NAME),
                "truncated name shows full name without date when Modified column is visible"
            );
        },
    );
}

#[test]
fn list_rows_omit_date_when_modified_column_is_hidden() {
    hosted_with(
        MODULE,
        "list",
        "date_format = \"iso\"\nlist_hidden_columns = [\"modified\"]\nbrowser_list_columns = { name = 160, mode = 160, size = 90, type = 120, modified = 150 }\n"
            .to_owned(),
        "list_rows_omit_date_when_modified_column_is_hidden",
        |mut host| {
            let folder = tempfile::tempdir().expect("tempdir");
            std::fs::write(folder.path().join("a.txt"), "short\n").expect("write");
            std::fs::write(folder.path().join(LONG_NAME), "long\n").expect("write");
            open(&mut host, LIST, folder.path());
            assert!(host.run_until(PATIENCE, |h| {
                let Some(listing) = h.app().list.single.pane.listing() else {
                    return false;
                };
                (0..2).all(|i| {
                    listing
                        .row_at(i)
                        .and_then(|row| row.facts().modified)
                        .is_some()
                }) && h.elements().iter().any(|e| {
                    e.key.as_deref() == Some("cell-name") && e.label.as_deref() == Some("a.txt")
                }) && h.elements().iter().any(|e| {
                    e.key.as_deref() == Some("cell-name") && e.label.as_deref() == Some(LONG_NAME)
                })
            }));

            let short_cell = find_rect(&host, |e| {
                e.key.as_deref() == Some("cell-name") && e.label.as_deref() == Some("a.txt")
            });
            let long_cell = find_rect(&host, |e| {
                e.key.as_deref() == Some("cell-name") && e.label.as_deref() == Some(LONG_NAME)
            });
            assert_eq!(
                hover_rect(&mut host, short_cell),
                None,
                "short name must show no tooltip even when Modified column is hidden"
            );
            assert_eq!(
                hover_rect(&mut host, long_cell).as_deref(),
                Some(LONG_NAME),
                "truncated name must show only full filename without date when Modified column is hidden"
            );

            set_live_date_format(&mut host, DateFormat::Long);
            assert_eq!(
                hover_rect(&mut host, short_cell),
                None,
                "date format change must not introduce a tooltip on short names when Modified column is hidden"
            );
            assert_eq!(
                hover_rect(&mut host, long_cell).as_deref(),
                Some(LONG_NAME),
                "date format change must not append a date to truncated List tooltips when Modified column is hidden"
            );
        },
    );
}

const UNBROKEN_240: &str = "zzzz_extremely_long_240_char_filename_with_many_underscore_segments_and_numbers_0123456789_0123456789_0123456789_0123456789_0123456789_0123456789_0123456789_0123456789_0123456789_0123456789_0123456789_0123456789_0123456789_0123456789_END.txt";

fn assert_a11y_node_has_no_zwsp(host: &Offscreen, expected_label: &str) {
    let tree = host.runtime_ref().accessibility_tree();
    let (_, row) = tree
        .nodes
        .iter()
        .find(|(_, node)| node.label() == Some(expected_label))
        .expect("entry a11y node with clean filename label");
    assert!(
        row.description().is_none_or(|d| !d.contains('\u{200B}')),
        "entry a11y description must not contain ZWSP: {:?}",
        row.description()
    );
}

fn assert_long_unbroken_tooltip_wraps_and_clamps(
    mode: &'static str,
    shape: Shape,
    target_key: Option<&'static str>,
    test_name: &str,
) {
    hosted_with(
        MODULE,
        mode,
        "date_format = \"iso\"\n".to_owned(),
        test_name,
        |mut host| {
            let folder = tempfile::tempdir().expect("tempdir");
            std::fs::write(folder.path().join(UNBROKEN_240), "l\n").expect("write long");
            open(&mut host, shape, folder.path());

            let rt = host.runtime();
            rt.set_viewport((1200.0, 760.0), 1.0);
            for _ in 0..4 {
                rt.frame(1.0 / 60.0);
            }

            assert!(host.run_until(PATIENCE, |h| {
                has_modified_for_mode(h, mode)
                    && h.elements().iter().any(|e| match target_key {
                        Some("icon") => {
                            e.key.as_deref() == Some("icon") && e.path.contains("/row-")
                        }
                        Some(k) => {
                            e.key.as_deref() == Some(k) && e.label.as_deref() == Some(UNBROKEN_240)
                        }
                        None => e.label.as_deref() == Some(UNBROKEN_240),
                    })
            }));

            let find_target = |h: &Offscreen| {
                find_rect(h, |e| match target_key {
                    Some("icon") => e.key.as_deref() == Some("icon") && e.path.contains("/row-"),
                    Some(k) => {
                        e.key.as_deref() == Some(k) && e.label.as_deref() == Some(UNBROKEN_240)
                    }
                    None => e.label.as_deref() == Some(UNBROKEN_240),
                })
            };

            let rect_wide = find_target(&host);
            let (shown_wide, box_wide) =
                hover_rect_with_box(&mut host, rect_wide).expect("wide tooltip");
            let clean_wide = shown_wide.replace('\u{200B}', "");
            assert!(
                clean_wide.starts_with(UNBROKEN_240) && clean_wide.contains("_END.txt"),
                "{mode}: tooltip lost filename suffix: {clean_wide:?}"
            );
            assert!(
                box_wide[0] >= 4.0 && box_wide[0] + box_wide[2] <= 1200.0 - 4.0 + 0.5,
                "{mode}: tooltip escaped 1200px viewport: {box_wide:?}"
            );
            assert!(
                box_wide[2] <= 440.0 + 1.0,
                "{mode}: tooltip exceeded bounded max width: {box_wide:?}"
            );
            assert!(
                box_wide[3] > 60.0,
                "{mode}: 240-char tooltip should wrap onto multiple lines: {box_wide:?}"
            );
            assert_a11y_node_has_no_zwsp(&host, UNBROKEN_240);

            // Narrow 400x300 window clamps tooltip inside [4.0, 396.0].
            let rt = host.runtime();
            rt.pointer_move(0.0, 0.0);
            rt.set_viewport((400.0, 300.0), 1.0);
            for _ in 0..4 {
                rt.frame(1.0 / 60.0);
            }

            let rect_narrow = find_target(&host);
            let (shown_narrow, box_narrow) =
                hover_rect_with_box(&mut host, rect_narrow).expect("narrow tooltip");
            assert!(
                shown_narrow.replace('\u{200B}', "").contains("_END.txt"),
                "{mode}: narrow tooltip lost _END.txt: {shown_narrow:?}"
            );
            assert!(
                box_narrow[0] >= 4.0 && box_narrow[0] + box_narrow[2] <= 400.0 - 4.0 + 0.5,
                "{mode}: narrow tooltip escaped 400px viewport: {box_narrow:?}"
            );
        },
    );
}

#[test]
fn icons_long_unbroken_filename_tooltip_wraps_and_clamps_to_viewport() {
    assert_long_unbroken_tooltip_wraps_and_clamps(
        "icons",
        ICONS,
        Some("icon"),
        "icons_long_unbroken_filename_tooltip_wraps_and_clamps_to_viewport",
    );
}

#[test]
fn list_long_unbroken_filename_tooltip_wraps_and_clamps_to_viewport() {
    assert_long_unbroken_tooltip_wraps_and_clamps(
        "list",
        LIST,
        Some("cell-name"),
        "list_long_unbroken_filename_tooltip_wraps_and_clamps_to_viewport",
    );
}

#[test]
fn columns_long_unbroken_filename_tooltip_wraps_and_clamps_to_viewport() {
    assert_long_unbroken_tooltip_wraps_and_clamps(
        "columns",
        COLUMNS,
        None,
        "columns_long_unbroken_filename_tooltip_wraps_and_clamps_to_viewport",
    );
}

fn find_visible_entry_rect(host: &Offscreen, mode: &str, name: &str) -> [f32; 4] {
    match mode {
        "icons" => {
            let row_path = host
                .elements()
                .into_iter()
                .find(|e| e.label.as_deref() == Some(name))
                .expect("mounted tile row")
                .path;
            let prefix = format!("{row_path}/");
            find_rect(host, |e| {
                e.key.as_deref() == Some("icon") && e.path.starts_with(&prefix)
            })
        }
        "list" => find_rect(host, |e| {
            e.key.as_deref() == Some("cell-name") && e.label.as_deref() == Some(name)
        }),
        _ => find_rect(host, |e| e.label.as_deref() == Some(name)),
    }
}

fn first_visible_in_viewport(host: &Offscreen, mode: &str) -> [f32; 4] {
    let predicate = |e: &rune::ElementInfo| match mode {
        "icons" => e.key.as_deref() == Some("icon") && e.path.contains("/row-"),
        "list" => e.key.as_deref() == Some("cell-name"),
        _ => false,
    };
    host.elements()
        .into_iter()
        .find(|e| predicate(e) && e.visible[2] > 10.0 && e.visible[3] > 10.0)
        .expect("visible entry in viewport")
        .visible
}

fn has_visible_modified_for_mode(host: &Offscreen, mode: &str) -> bool {
    let pane = match mode {
        "icons" => &host.app().icons.single.pane,
        "list" => &host.app().list.single.pane,
        _ => return false,
    };
    let Some(listing) = pane.listing() else {
        return false;
    };
    let vis = pane.collection().visible_range();
    !vis.is_empty()
        && vis.clone().all(|i| {
            listing
                .row_at(i)
                .and_then(|row| row.facts().modified)
                .is_some()
        })
}

fn rect_contains(rect: [f32; 4], x: f32, y: f32) -> bool {
    rect[2] > 0.0
        && rect[3] > 0.0
        && x >= rect[0]
        && x <= rect[0] + rect[2]
        && y >= rect[1]
        && y <= rect[1] + rect[3]
}

fn entry_at_point(host: &Offscreen, mode: &str, x: f32, y: f32) -> Option<String> {
    host.elements()
        .into_iter()
        .find(|e| {
            let matches_kind = match mode {
                "list" => e.key.as_deref() == Some("cell-name"),
                _ => e.key.as_deref().is_some_and(|k| k.starts_with("row-")),
            };
            matches_kind && rect_contains(e.visible, x, y)
        })
        .and_then(|e| e.label)
}

fn click_rect(host: &mut Offscreen, rect: [f32; 4]) {
    let (x, y) = (rect[0] + rect[2] * 0.5, rect[1] + rect[3] * 0.5);
    let rt = host.runtime();
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    idle(host);
}

#[test]
fn columns_keyboard_left_with_stationary_pointer_suppresses_tooltips_until_pointer_moves() {
    hosted_with(
        MODULE,
        "columns",
        "date_format = \"iso\"\n".to_owned(),
        "columns_keyboard_left_with_stationary_pointer_suppresses_tooltips_until_pointer_moves",
        |mut host| {
            let root = tempfile::tempdir().expect("tempdir");
            let l1 = root.path().join("level-1");
            let l2 = l1.join("level-2");
            let l3 = l2.join("level-3");
            let l4 = l3.join("level-4");
            std::fs::create_dir_all(&l4).expect("nested dirs");
            std::fs::write(l4.join("leaf.txt"), "leaf\n").expect("write leaf");
            for (dir, label) in [
                (root.path(), "root-pad.txt"),
                (l1.as_path(), "l1-pad.txt"),
                (l2.as_path(), "l2-pad.txt"),
                (l3.as_path(), "l3-pad.txt"),
            ] {
                std::fs::write(dir.join(label), "pad\n").expect("write pad");
            }

            open(&mut host, COLUMNS, root.path());
            let rt = host.runtime();
            rt.set_viewport((760.0, 500.0), 1.0);
            idle(&mut host);

            // Drill down 4 levels via keyboard so 5 columns are open and strip overflows.
            for expected_cols in 2..=5 {
                press(&mut host, Key::Right, Mods::default());
                assert!(host.run_until(PATIENCE, |h| {
                    h.app().columns.open_count() >= expected_cols
                        && h.app()
                            .columns
                            .listing(expected_cols - 1)
                            .and_then(|c| c.row_at(0))
                            .and_then(|r| r.facts().modified)
                            .is_some()
                }));
                idle(&mut host);
            }

            // Hover a visible row in the strip and verify its tooltip opens normally.
            let target_rect = find_rect(&host, |e| {
                e.key.as_deref().is_some_and(|k| k.starts_with("row-"))
                    && e.label.as_deref() == Some("leaf.txt")
                    && e.visible[2] > 0.0
                    && e.visible[3] > 0.0
            });
            let (px, py) = (
                target_rect[0] + target_rect[2] * 0.5,
                target_rect[1] + target_rect[3] * 0.5,
            );
            let shown = hover_rect(&mut host, target_rect).expect("initial columns tooltip");
            assert!(shown.starts_with("leaf.txt\n"), "got {shown:?}");

            // Press Left 3 times without moving the pointer; strip glides beneath stationary cursor.
            for _ in 0..3 {
                press(&mut host, Key::Left, Mods::default());
            }
            wait_stationary(&mut host);
            let under_after = entry_at_point(&host, "columns", px, py);
            assert!(
                under_after.is_some() && under_after.as_deref() != Some("leaf.txt"),
                "expected a different column row under stationary pointer ({px}, {py}), got {under_after:?}"
            );
            assert_eq!(
                host.runtime_ref().help_tooltip(),
                None,
                "stationary pointer must not trigger tooltip after Columns Left navigation"
            );

            // Accessible name stays intact while hover tooltips are suppressed.
            let tree = host.runtime_ref().accessibility_tree();
            assert!(
                tree.nodes
                    .iter()
                    .any(|(_, node)| node.label() == Some("level-2")),
                "a11y row label must remain intact while hover tooltips are suppressed"
            );

            // Recovery: moving the pointer onto a visible entry restores its tooltip.
            let recovery_rect = host
                .elements()
                .into_iter()
                .find(|e| {
                    e.key.as_deref().is_some_and(|k| k.starts_with("row-"))
                        && e.label.as_deref() == Some("level-2")
                        && e.visible[2] > 0.0
                        && e.visible[3] > 0.0
                })
                .expect("mounted visible level-2 row")
                .visible;
            let recovered =
                hover_rect(&mut host, recovery_rect).expect("tooltip recovers on pointer move");
            assert!(recovered.starts_with("level-2\n"), "got {recovered:?}");
        },
    );
}

const LIST_TRUNCATED_COLS: &str =
    "browser_list_columns = { name = 160, mode = 160, size = 90, type = 120, modified = 150 }\n";

fn assert_entry_tooltip_for_mode(mode: &str, name: &str, shown: &str) {
    if mode == "list" {
        assert_eq!(shown, name, "list tooltip must show full name without date");
    } else {
        let prefix = format!("{name}\n");
        assert!(shown.starts_with(&prefix), "got {shown:?}");
    }
}

fn assert_dir_entry_suppresses_tooltips(
    mode: &'static str,
    shape: Shape,
    extra: &'static str,
    test_name: &str,
) {
    let (dir_name, inside_name) = if mode == "list" {
        (
            "alpha-dir-with-a-long-name-that-truncates-in-list-name-column",
            "inside-file-with-a-long-name-that-truncates-in-list-name-column.txt",
        )
    } else {
        ("alpha-dir", "inside.txt")
    };
    hosted_with(
        MODULE,
        mode,
        format!("date_format = \"iso\"\n{extra}"),
        test_name,
        |mut host| {
            let root = tempfile::tempdir().expect("tempdir");
            let sub = root.path().join(dir_name);
            std::fs::create_dir(&sub).expect("mkdir");
            std::fs::write(sub.join(inside_name), "inside\n").expect("write inside");
            std::fs::write(root.path().join("readme.txt"), "root\n").expect("write readme");

            open(&mut host, shape, root.path());
            assert!(host.run_until(PATIENCE, |h| has_modified_for_mode(h, mode)));

            let dir_rect = find_visible_entry_rect(&host, mode, dir_name);
            let (px, py) = (
                dir_rect[0] + dir_rect[2] * 0.5,
                dir_rect[1] + dir_rect[3] * 0.5,
            );
            let initial = hover_rect(&mut host, dir_rect).expect("initial folder tooltip");
            assert_entry_tooltip_for_mode(mode, dir_name, &initial);

            // Select the folder while leaving the pointer stationary over the first entry slot.
            click_rect(&mut host, dir_rect);
            press(&mut host, Key::Enter, Mods::default());
            assert!(host.run_until(PATIENCE, |h| {
                has_modified_for_mode(h, mode)
                    && h.elements()
                        .iter()
                        .any(|e| e.label.as_deref() == Some(inside_name))
            }));
            wait_stationary(&mut host);
            assert_eq!(
                entry_at_point(&host, mode, px, py).as_deref(),
                Some(inside_name),
                "{mode}: {inside_name} should sit directly under stationary pointer"
            );
            assert_eq!(
                host.runtime_ref().help_tooltip(),
                None,
                "{mode}: Return directory entry must not pop tooltip under stationary pointer"
            );

            // Leave directory via Alt+Up without moving pointer.
            press(
                &mut host,
                Key::Up,
                Mods {
                    alt: true,
                    ..Mods::default()
                },
            );
            assert!(host.run_until(PATIENCE, |h| {
                has_modified_for_mode(h, mode)
                    && h.elements()
                        .iter()
                        .any(|e| e.label.as_deref() == Some(dir_name))
            }));
            wait_stationary(&mut host);
            assert_eq!(
                entry_at_point(&host, mode, px, py).as_deref(),
                Some(dir_name),
                "{mode}: {dir_name} should sit directly under stationary pointer after Alt+Up"
            );
            assert_eq!(
                host.runtime_ref().help_tooltip(),
                None,
                "{mode}: Alt+Up parent navigation must not pop tooltip under stationary pointer"
            );

            // Recovery: moving the pointer onto an entry shows its tooltip again.
            let recovered_rect = find_visible_entry_rect(&host, mode, dir_name);
            let recovered =
                hover_rect(&mut host, recovered_rect).expect("tooltip recovers after dir nav");
            assert_entry_tooltip_for_mode(mode, dir_name, &recovered);
        },
    );
}

#[test]
fn icons_directory_entry_and_parent_nav_suppress_tooltips_until_pointer_moves() {
    assert_dir_entry_suppresses_tooltips(
        "icons",
        ICONS,
        "",
        "icons_directory_entry_and_parent_nav_suppress_tooltips_until_pointer_moves",
    );
}

#[test]
fn list_directory_entry_and_parent_nav_suppress_tooltips_until_pointer_moves() {
    assert_dir_entry_suppresses_tooltips(
        "list",
        LIST,
        LIST_TRUNCATED_COLS,
        "list_directory_entry_and_parent_nav_suppress_tooltips_until_pointer_moves",
    );
}

fn assert_scroll_suppresses_tooltips(
    mode: &'static str,
    shape: Shape,
    extra: &'static str,
    test_name: &str,
) {
    let item_name = |i: usize| {
        if mode == "list" {
            format!("item-{i:02}-long-name-that-truncates-in-the-list-name-column.txt")
        } else {
            format!("item-{i:02}.txt")
        }
    };
    let top_item = item_name(2);
    hosted_with(
        MODULE,
        mode,
        format!("date_format = \"iso\"\n{extra}"),
        test_name,
        |mut host| {
            let folder = tempfile::tempdir().expect("tempdir");
            for i in 0..70 {
                std::fs::write(folder.path().join(item_name(i)), "x\n").expect("write item");
            }
            open(&mut host, shape, folder.path());
            assert!(host.run_until(PATIENCE, |h| has_modified_for_mode(h, mode)));

            let top_rect = find_visible_entry_rect(&host, mode, &top_item);
            // Stay near the leading edge so opening the preview drawer on click keeps the
            // stationary pointer over the Name column rather than over the drawer.
            let (top_x, top_y) = (
                top_rect[0] + (top_rect[2] * 0.5).min(60.0),
                top_rect[1] + top_rect[3] * 0.35,
            );
            let rt = host.runtime();
            rt.pointer_move(top_x, top_y);
            rt.frame(1.0 / 60.0);
            let delay = rt
                .help_delay
                .max(strata_components::tooltip::ENTRY_DELAY_SECS);
            rt.frame(delay + 0.1);
            let initial = rt
                .help_tooltip()
                .map(|(text, _)| text.to_owned())
                .expect("initial top tooltip");
            assert_entry_tooltip_for_mode(mode, &top_item, &initial);

            // Focus the collection and press End without moving the pointer.
            let rt = host.runtime();
            rt.pointer_down(top_x, top_y);
            rt.pointer_up(top_x, top_y);
            idle(&mut host);
            press(&mut host, Key::End, Mods::default());
            assert!(host.run_until(PATIENCE, |h| has_visible_modified_for_mode(h, mode)));
            wait_stationary(&mut host);
            let under_after_end = entry_at_point(&host, mode, top_x, top_y);
            assert!(
                under_after_end.is_some() && under_after_end.as_deref() != Some(top_item.as_str()),
                "{mode}: a different scrolled entry must sit under stationary pointer, got {under_after_end:?}"
            );
            assert_eq!(
                host.runtime_ref().help_tooltip(),
                None,
                "{mode}: End keyboard scroll must not pop tooltip under stationary pointer"
            );

            // Recovery after End: move pointer onto a currently visible entry.
            let bottom_rect = first_visible_in_viewport(&host, mode);
            let recovered =
                hover_rect(&mut host, bottom_rect).expect("tooltip recovers after End scroll");
            if mode == "list" {
                assert!(
                    recovered.starts_with("item-") && !recovered.contains('\n'),
                    "got {recovered:?}"
                );
            } else {
                assert!(recovered.contains('\n'), "got {recovered:?}");
            }

            // Wheel scroll upward without moving the pointer.
            let (px, py) = (
                bottom_rect[0] + bottom_rect[2] * 0.5,
                bottom_rect[1] + bottom_rect[3] * 0.5,
            );
            let before_wheel = entry_at_point(&host, mode, px, py);
            host.runtime()
                .wheel_event(WheelEvent::new(0.0, 240.0).at(px, py));
            idle(&mut host);
            assert!(host.run_until(PATIENCE, |h| has_visible_modified_for_mode(h, mode)));
            wait_stationary(&mut host);
            let after_wheel = entry_at_point(&host, mode, px, py);
            assert!(
                after_wheel.is_some() && after_wheel != before_wheel,
                "{mode}: wheel scroll must bring a different entry under stationary pointer (before={before_wheel:?}, after={after_wheel:?})"
            );
            assert_eq!(
                host.runtime_ref().help_tooltip(),
                None,
                "{mode}: wheel scroll must not pop tooltip under stationary pointer"
            );

            // Recovery after wheel scroll: moving pointer onto a visible entry restores tooltips.
            let after_wheel_rect = first_visible_in_viewport(&host, mode);
            let recovered_wheel = hover_rect(&mut host, after_wheel_rect)
                .expect("tooltip recovers after wheel scroll");
            if mode == "list" {
                assert!(
                    recovered_wheel.starts_with("item-") && !recovered_wheel.contains('\n'),
                    "got {recovered_wheel:?}"
                );
            } else {
                assert!(recovered_wheel.contains('\n'), "got {recovered_wheel:?}");
            }
        },
    );
}

#[test]
fn icons_keyboard_end_and_wheel_scroll_suppress_tooltips_until_pointer_moves() {
    assert_scroll_suppresses_tooltips(
        "icons",
        ICONS,
        "",
        "icons_keyboard_end_and_wheel_scroll_suppress_tooltips_until_pointer_moves",
    );
}

#[test]
fn list_keyboard_end_and_wheel_scroll_suppress_tooltips_until_pointer_moves() {
    assert_scroll_suppresses_tooltips(
        "list",
        LIST,
        LIST_TRUNCATED_COLS,
        "list_keyboard_end_and_wheel_scroll_suppress_tooltips_until_pointer_moves",
    );
}
