// SPDX-License-Identifier: MIT

use strata_core::util::{DateDisplay, DateFormat, modified_date_for_seconds, set_date_format};

use super::LIST;
use crate::{
    host::offscreen::Offscreen,
    shell,
    test_support::{
        PATIENCE,
        view::{Shape, hosted_with, open},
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
    let delay = rt.help_delay;
    rt.frame(delay + 0.1);
    rt.help_tooltip()
        .map(|(text, bounds)| (text.to_owned(), bounds))
}

fn hover_rect(host: &mut Offscreen, rect: [f32; 4]) -> Option<String> {
    hover_rect_with_box(host, rect).map(|(text, _)| text)
}

fn find_rect(host: &Offscreen, pred: impl Fn(&rune::ElementInfo) -> bool) -> [f32; 4] {
    host.elements()
        .into_iter()
        .find(pred)
        .expect("mounted element")
        .rect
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
                h.elements().iter().any(|e| {
                    e.help
                        .as_deref()
                        .is_some_and(|tip| tip.starts_with("alpha.txt\n"))
                })
            }));

            let row_rect = find_rect(&host, |e| {
                e.help
                    .as_deref()
                    .is_some_and(|tip| tip.starts_with("alpha.txt\n"))
            });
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
                h.elements().iter().any(|e| {
                    e.help
                        .as_deref()
                        .is_some_and(|tip| tip.starts_with("beta.txt\n"))
                })
            }));

            let icon_rect = find_rect(&host, |e| {
                e.key.as_deref() == Some("icon")
                    && e.help
                        .as_deref()
                        .is_some_and(|tip| tip.starts_with("beta.txt\n"))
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
fn list_rows_include_date_when_modified_column_is_hidden() {
    hosted_with(
        MODULE,
        "list",
        "date_format = \"iso\"\nlist_hidden_columns = [\"modified\"]\n".to_owned(),
        "list_rows_include_date_when_modified_column_is_hidden",
        |mut host| {
            let folder = tempfile::tempdir().expect("tempdir");
            std::fs::write(folder.path().join("a.txt"), "short\n").expect("write");
            open(&mut host, LIST, folder.path());
            assert!(host.run_until(PATIENCE, |h| {
                h.elements().iter().any(|e| {
                    e.key.as_deref() == Some("cell-name")
                        && e.help
                            .as_deref()
                            .is_some_and(|tip| tip.starts_with("a.txt\n"))
                })
            }));

            let short_cell = find_rect(&host, |e| {
                e.key.as_deref() == Some("cell-name") && e.label.as_deref() == Some("a.txt")
            });
            let iso_tip = hover_rect(&mut host, short_cell).expect("iso tooltip");
            let mtime = host
                .app()
                .list
                .single
                .pane
                .listing()
                .and_then(|col| col.row_at(0))
                .and_then(|row| row.facts().modified)
                .expect("known modified timestamp");
            set_date_format(DateFormat::Iso8601);
            let expected_iso = format!(
                "a.txt\n{}",
                modified_date_for_seconds(mtime, DateDisplay::Preferred)
            );
            assert_eq!(iso_tip, expected_iso);

            set_live_date_format(&mut host, DateFormat::Long);
            let long_tip = hover_rect(&mut host, short_cell).expect("long tooltip");
            let expected_long = format!(
                "a.txt\n{}",
                modified_date_for_seconds(mtime, DateDisplay::Preferred)
            );
            assert_eq!(long_tip, expected_long);
            assert_ne!(long_tip, iso_tip);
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
                h.elements().iter().any(|e| {
                    e.help
                        .as_deref()
                        .is_some_and(|tip| tip.replace('\u{200B}', "").starts_with(UNBROKEN_240))
                })
            }));

            let find_target = |h: &Offscreen| {
                find_rect(h, |e| {
                    target_key.is_none_or(|k| e.key.as_deref() == Some(k))
                        && e.help.as_deref().is_some_and(|tip| {
                            tip.replace('\u{200B}', "").starts_with(UNBROKEN_240)
                        })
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
