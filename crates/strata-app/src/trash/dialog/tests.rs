// SPDX-License-Identifier: MIT

use std::path::Path;

use rune::{ElementInfo, Key, KeyEvent, Mods};
use strata_core::model::{FileEntry, Location};

use super::{Kind, LIST_MAX_HEIGHT, list_min_height};
use crate::{
    App,
    host::offscreen::Offscreen,
    test_support::{PATIENCE, hosted, send_key},
};

const MODULE: &str = "trash::dialog::tests";

const LONG_FILENAME: &str = "very_long_filename_0123456789_abcdefghijklmnopqrstuvwxyz_ABCDEFGHIJKLMNOPQRSTUVWXYZ_0123456789_extra_tail_segment.txt";
const PLURAL_WARNING: &str =
    "These items will be permanently deleted. This action cannot be undone.";
const SINGULAR_WARNING: &str =
    "This item will be permanently deleted. This action cannot be undone.";
const NO_TRASH_WARNING: &str = "This location doesn't support Trash.";

fn seed_many_items(root: &Path) {
    std::fs::create_dir_all(root.join("sub_folder")).expect("sub_folder");
    std::fs::write(root.join(LONG_FILENAME), "long\n").expect("long file");
    for index in 1..=25 {
        std::fs::write(
            root.join(format!("item_{index:02}.txt")),
            format!("item {index}\n"),
        )
        .expect("numbered file");
    }
}

fn open_folder(host: &mut Offscreen, path: &Path, expected_count: usize) {
    host.app().open(Location::local(path));
    let listed = host.run_until(PATIENCE, |host| {
        host.app()
            .browser()
            .column_entry_counts(0)
            .is_some_and(|counts| counts.total == expected_count)
    });
    assert!(listed, "folder listing reached {expected_count} entries");
    while host.turn() {}
}

fn key(host: &mut Offscreen, key: Key, mods: Mods) {
    send_key(host, KeyEvent { key, mods });
    while host.turn() {}
}

fn open_permanent_delete_all(host: &mut Offscreen) {
    let ctrl = Mods {
        ctrl: true,
        ..Mods::default()
    };
    let shift = Mods {
        shift: true,
        ..Mods::default()
    };
    key(host, Key::Text("a".into()), ctrl);
    key(host, Key::Delete, shift);
    wait_for_confirm_dialog(host, "delete-confirm-1-dialog");
}

fn set_viewport(host: &mut Offscreen, size: (f32, f32)) {
    host.runtime().set_viewport(size, 1.0);
    for _ in 0..4 {
        let _ = host.step_virtual(1.0 / 60.0);
    }
}

fn find_el(elements: &[ElementInfo], key: &str) -> ElementInfo {
    elements
        .iter()
        .find(|el| !el.exiting && el.key.as_deref() == Some(key))
        .cloned()
        .unwrap_or_else(|| panic!("expected element keyed {key:?}"))
}

fn find_labeled(elements: &[ElementInfo], label: &str) -> ElementInfo {
    elements
        .iter()
        .find(|el| !el.exiting && el.label.as_deref() == Some(label))
        .cloned()
        .unwrap_or_else(|| panic!("expected element labeled {label:?}"))
}

fn find_row_child(elements: &[ElementInfo], row_prefix: &str, child_key: &str) -> ElementInfo {
    elements
        .iter()
        .find(|el| {
            !el.exiting && el.key.as_deref() == Some(child_key) && el.path.starts_with(row_prefix)
        })
        .cloned()
        .unwrap_or_else(|| panic!("expected {child_key:?} under {row_prefix:?}"))
}

fn wait_for_confirm_dialog(host: &mut Offscreen, key: &str) {
    let shown = host.run_until(PATIENCE, |host| {
        host.runtime_ref()
            .elements()
            .iter()
            .any(|el| !el.exiting && el.key.as_deref() == Some(key))
    });
    assert!(shown, "confirmation dialog {key:?} opened");
    for _ in 0..4 {
        let _ = host.step_virtual(1.0 / 60.0);
    }
}

fn wait_for_dialog_closed(host: &mut Offscreen, key: &str) {
    let closed = host.run_until(PATIENCE, |host| {
        !host
            .runtime_ref()
            .elements()
            .iter()
            .any(|el| !el.exiting && el.key.as_deref() == Some(key))
    });
    assert!(closed, "confirmation dialog {key:?} closed");
}

fn assert_fully_visible_inside(el: &ElementInfo, bounds: [f32; 4], context: &str) {
    assert!(
        el.rect[2] > 0.0 && el.rect[3] > 0.0,
        "{context}: non-empty rect {:?}",
        el.rect
    );
    assert!(
        el.visible[2] >= el.rect[2] - 1.0 && el.visible[3] >= el.rect[3] - 1.0,
        "{context}: element clipped (visible {:?} vs rect {:?})",
        el.visible,
        el.rect
    );
    assert!(
        el.rect[0] >= bounds[0] - 0.5
            && el.rect[1] >= bounds[1] - 0.5
            && el.rect[0] + el.rect[2] <= bounds[0] + bounds[2] + 0.5
            && el.rect[1] + el.rect[3] <= bounds[1] + bounds[3] + 0.5,
        "{context}: element {:?} escapes bounds {:?}",
        el.rect,
        bounds
    );
}

fn assert_long_row_disjoint(elements: &[ElementInfo], size: (f32, f32)) {
    let dialog = find_el(elements, "delete-confirm-1-dialog");
    let items = find_el(elements, "delete-confirm-1-items");
    let name = elements
        .iter()
        .find(|el| {
            !el.exiting
                && el.key.as_deref() == Some("name")
                && el.text.as_deref() == Some(LONG_FILENAME)
        })
        .cloned()
        .expect("long filename row");
    let row_prefix = name.path.strip_suffix("/name").expect("row path prefix");
    let icon = find_row_child(elements, row_prefix, "icon");
    let size_el = find_row_child(elements, row_prefix, "size");

    assert!(
        name.truncate && name.text_cut,
        "viewport {size:?}: 120-char filename must truncate with ellipsis (truncate={}, text_cut={})",
        name.truncate,
        name.text_cut
    );
    assert!(
        icon.rect[0] + icon.rect[2] <= name.rect[0] + 0.5,
        "viewport {size:?}: icon {:?} overlaps name {:?}",
        icon.rect,
        name.rect
    );
    assert!(
        name.rect[0] + name.rect[2] <= size_el.rect[0] + 0.5,
        "viewport {size:?}: name {:?} overlaps size {:?}",
        name.rect,
        size_el.rect
    );
    assert!(
        size_el.rect[0] + size_el.rect[2] <= items.rect[0] + items.rect[2] + 0.5
            && size_el.rect[0] + size_el.rect[2] <= dialog.rect[0] + dialog.rect[2] + 0.5,
        "viewport {size:?}: size {:?} overflows list {:?} or dialog {:?}",
        size_el.rect,
        items.rect,
        dialog.rect
    );
    assert!(
        size_el.visible[2] >= size_el.rect[2] - 0.5,
        "viewport {size:?}: size label clipped ({:?} vs {:?})",
        size_el.visible,
        size_el.rect
    );
}

fn assert_bounded_list_and_visible_warning(host: &mut Offscreen, size: (f32, f32)) {
    set_viewport(host, size);
    let window_bounds = [0.0, 0.0, size.0, size.1];
    let elements = host.runtime().elements();
    let dialog = find_el(&elements, "delete-confirm-1-dialog");
    let items = find_el(&elements, "delete-confirm-1-items");
    let warning = find_labeled(&elements, PLURAL_WARNING);
    let cancel = find_el(&elements, "delete-confirm-1-secondary");
    let confirm = find_el(&elements, "delete-confirm-1-primary");

    assert!(
        items.clips && items.scroll_axes == [false, true],
        "viewport {size:?}: item list must be a vertical scroll viewport (clips={}, axes={:?})",
        items.clips,
        items.scroll_axes
    );
    assert!(
        items.rect[3] > 0.0 && items.rect[3] <= LIST_MAX_HEIGHT + 1.0,
        "viewport {size:?}: item list height {:.1} exceeds cap {LIST_MAX_HEIGHT}",
        items.rect[3]
    );
    assert!(
        warning.rect[1] >= items.rect[1] + items.rect[3] - 0.5,
        "viewport {size:?}: warning {:?} must sit below item list {:?}",
        warning.rect,
        items.rect
    );
    assert_fully_visible_inside(
        &warning,
        dialog.rect,
        &format!("viewport {size:?} warning in dialog"),
    );
    assert_fully_visible_inside(
        &warning,
        window_bounds,
        &format!("viewport {size:?} warning in window"),
    );
    assert!(
        cancel.rect[1] >= warning.rect[1] + warning.rect[3] - 0.5
            && confirm.rect[1] >= warning.rect[1] + warning.rect[3] - 0.5,
        "viewport {size:?}: buttons {:?} / {:?} overlap warning {:?}",
        cancel.rect,
        confirm.rect,
        warning.rect
    );
    assert_fully_visible_inside(&cancel, dialog.rect, &format!("viewport {size:?} cancel"));
    assert_fully_visible_inside(&confirm, dialog.rect, &format!("viewport {size:?} confirm"));

    // Wheel scrolling over the item list moves rows without hiding the warning.
    let last_before = find_el(&elements, "item-26").rect[1];
    let cx = items.rect[0] + items.rect[2] * 0.5;
    let cy = items.rect[1] + items.rect[3] * 0.5;
    host.runtime().pointer_move(cx, cy);
    host.runtime().wheel(cx, cy, -600.0);
    for _ in 0..8 {
        let _ = host.step_virtual(1.0 / 60.0);
    }
    let after = host.runtime().elements();
    let last_after = find_el(&after, "item-26").rect[1];
    assert!(
        last_after < last_before - 10.0,
        "viewport {size:?}: wheel scroll must move rows (before={last_before:.1}, after={last_after:.1})"
    );
    assert_fully_visible_inside(
        &find_labeled(&after, PLURAL_WARNING),
        dialog.rect,
        &format!("viewport {size:?} warning after list scroll"),
    );
}

#[test]
fn long_filename_truncates_before_size_without_overlap() {
    hosted(
        MODULE,
        "long_filename_truncates_before_size_without_overlap",
        |mut host| {
            let folder = tempfile::tempdir().expect("tempdir");
            seed_many_items(folder.path());
            open_folder(&mut host, folder.path(), 27);
            open_permanent_delete_all(&mut host);

            for size in [(1200.0, 760.0), (440.0, 420.0)] {
                set_viewport(&mut host, size);
                let elements = host.runtime().elements();
                assert_long_row_disjoint(&elements, size);
            }
        },
    );
}

#[test]
fn many_items_scroll_inside_bounded_list_and_keep_warning_and_buttons_visible() {
    hosted(
        MODULE,
        "many_items_scroll_inside_bounded_list_and_keep_warning_and_buttons_visible",
        |mut host| {
            let folder = tempfile::tempdir().expect("tempdir");
            seed_many_items(folder.path());
            open_folder(&mut host, folder.path(), 27);
            open_permanent_delete_all(&mut host);

            for size in [(1200.0, 760.0), (440.0, 420.0)] {
                assert_bounded_list_and_visible_warning(&mut host, size);
            }

            // Clicking Cancel at 440x420 dismisses the dialog without deleting files.
            let elements = host.runtime().elements();
            let cancel = find_el(&elements, "delete-confirm-1-secondary");
            let cx = cancel.visible[0] + cancel.visible[2] * 0.5;
            let cy = cancel.visible[1] + cancel.visible[3] * 0.5;
            host.runtime().pointer_move(cx, cy);
            host.runtime().pointer_down(cx, cy);
            let _ = host.step_virtual(1.0 / 60.0);
            host.runtime().pointer_up(cx, cy);
            wait_for_dialog_closed(&mut host, "delete-confirm-1-dialog");
            assert!(
                folder.path().join(LONG_FILENAME).exists(),
                "Cancel leaves files untouched"
            );
        },
    );
}

#[test]
fn single_item_stays_compact_and_trash_unavailable_keeps_all_warnings_visible() {
    hosted(
        MODULE,
        "single_item_stays_compact_and_trash_unavailable_keeps_all_warnings_visible",
        |mut host| {
            let folder = tempfile::tempdir().expect("tempdir");
            seed_many_items(folder.path());
            open_folder(&mut host, folder.path(), 27);

            let first = Location::local(folder.path().join("item_01.txt"));
            host.runtime().update(move |app: &mut App, tx| {
                let id = crate::shell::id_of(app, &first);
                let view = crate::shell::shown_view(app).expect("view");
                (view.rows.select_only)(app, (0, id), tx);
            });
            while host.turn() {}
            key(
                &mut host,
                Key::Delete,
                Mods {
                    shift: true,
                    ..Mods::default()
                },
            );
            wait_for_confirm_dialog(&mut host, "delete-confirm-1-dialog");
            set_viewport(&mut host, (1200.0, 760.0));

            let elements = host.runtime().elements();
            let dialog = find_el(&elements, "delete-confirm-1-dialog");
            let items = find_el(&elements, "delete-confirm-1-items");
            assert!(
                items.rect[3] > 0.0 && items.rect[3] < 80.0,
                "single-item list should stay compact, got height {:.1}",
                items.rect[3]
            );
            assert_fully_visible_inside(
                &find_labeled(&elements, SINGULAR_WARNING),
                dialog.rect,
                "single-item warning",
            );

            key(&mut host, Key::Escape, Mods::default());
            wait_for_dialog_closed(&mut host, "delete-confirm-1-dialog");

            // Multi-item TrashUnavailable at 440x420 keeps all warning paragraphs visible.
            host.runtime().update(|app: &mut App, _| {
                let entries = app
                    .browser
                    .with_column_entries(0, <[FileEntry]>::to_vec)
                    .unwrap_or_default();
                crate::trash::show(app, entries, Kind::TrashUnavailable);
            });
            wait_for_confirm_dialog(&mut host, "delete-confirm-2-dialog");
            set_viewport(&mut host, (440.0, 420.0));

            let elements = host.runtime().elements();
            let dialog = find_el(&elements, "delete-confirm-2-dialog");
            let items = find_el(&elements, "delete-confirm-2-items");
            assert!(
                items.rect[3] > 0.0 && items.rect[3] <= LIST_MAX_HEIGHT + 1.0,
                "TrashUnavailable item list stays bounded at 440x420, got {:.1}",
                items.rect[3]
            );
            for label in [NO_TRASH_WARNING, PLURAL_WARNING] {
                assert_fully_visible_inside(
                    &find_labeled(&elements, label),
                    dialog.rect,
                    &format!("TrashUnavailable warning {label:?} at 440x420"),
                );
            }
        },
    );
}

fn apply_text_size(host: &mut Offscreen, px: u32) {
    let size = strata_desktop::settings::TextSize::new(px);
    host.runtime().update(move |app: &mut App, _| {
        crate::shell::saved(app).change(|settings| settings.text_size = size);
    });
    while host.turn() {}
    for _ in 0..4 {
        let _ = host.step_virtual(1.0 / 60.0);
    }
}

#[test]
fn large_text_sizes_keep_item_list_visible_and_clip_body_above_buttons() {
    hosted(
        MODULE,
        "large_text_sizes_keep_item_list_visible_and_clip_body_above_buttons",
        |mut host| {
            let folder = tempfile::tempdir().expect("tempdir");
            seed_many_items(folder.path());
            open_folder(&mut host, folder.path(), 27);
            open_permanent_delete_all(&mut host);

            for (text_px, viewport) in [(48u32, (1200.0, 760.0)), (24u32, (440.0, 420.0))] {
                apply_text_size(&mut host, text_px);
                set_viewport(&mut host, viewport);

                let min_h = list_min_height(&host.app().look, true);
                let elements = host.runtime().elements();
                let dialog = find_el(&elements, "delete-confirm-1-dialog");
                let body = find_el(&elements, "delete-confirm-1-body");
                let items = find_el(&elements, "delete-confirm-1-items");
                let warning = find_labeled(&elements, PLURAL_WARNING);
                let cancel = find_el(&elements, "delete-confirm-1-secondary");
                let confirm = find_el(&elements, "delete-confirm-1-primary");

                assert!(
                    body.clips && body.scroll_axes == [false, true],
                    "text_size={text_px} vp={viewport:?}: body must clip and scroll overflow"
                );
                assert!(
                    items.rect[3] >= min_h - 0.5 && items.rect[3] <= LIST_MAX_HEIGHT + 0.5,
                    "text_size={text_px} vp={viewport:?}: item list height {:.1} collapsed below floor {min_h:.1}",
                    items.rect[3]
                );

                let footer_top = cancel.rect[1].min(confirm.rect[1]);
                assert!(
                    body.rect[1] + body.rect[3] <= footer_top + 0.5,
                    "text_size={text_px} vp={viewport:?}: body {:?} overlaps footer top {footer_top:.1}",
                    body.rect
                );
                if warning.visible[3] > 0.0 {
                    assert!(
                        warning.visible[1] + warning.visible[3] <= footer_top + 0.5,
                        "text_size={text_px} vp={viewport:?}: visible warning {:?} paints over footer top {footer_top:.1}",
                        warning.visible
                    );
                }

                assert_fully_visible_inside(
                    &cancel,
                    dialog.rect,
                    &format!("text_size={text_px} vp={viewport:?} cancel"),
                );
                assert_fully_visible_inside(
                    &confirm,
                    dialog.rect,
                    &format!("text_size={text_px} vp={viewport:?} confirm"),
                );
            }

            // Clicking Cancel at text_size=24 and 440x420 dismisses cleanly without deleting files.
            let elements = host.runtime().elements();
            let cancel = find_el(&elements, "delete-confirm-1-secondary");
            let cx = cancel.visible[0] + cancel.visible[2] * 0.5;
            let cy = cancel.visible[1] + cancel.visible[3] * 0.5;
            host.runtime().pointer_move(cx, cy);
            host.runtime().pointer_down(cx, cy);
            let _ = host.step_virtual(1.0 / 60.0);
            host.runtime().pointer_up(cx, cy);
            wait_for_dialog_closed(&mut host, "delete-confirm-1-dialog");
            assert!(
                folder.path().join(LONG_FILENAME).exists(),
                "Cancel at text_size=24 leaves files untouched"
            );
        },
    );
}
