// SPDX-License-Identifier: MIT

use rune::{Key, KeyEvent, Mods, Tx};
use serde_json::Value;
use strata_components::{preview_drawer::DrawerRules, sidebar::Step};
use strata_core::model::Location;
use strata_desktop::settings::TextSize;

use super::RAIL_RELEASE_MARGIN;

use crate::{
    App,
    commands::{On, Outcome, run},
    host::offscreen::Offscreen,
    preview::viewer::Viewer,
    shell,
    test_support::{
        PATIENCE, fixture, hosted, send_key,
        view::{all, idle, text},
    },
};

const MODULE: &str = "preview::layout::tests";
const TOGGLE: &str = "header-sidebar-toggle";

fn ctrl_b(host: &mut Offscreen) {
    let ctrl = Mods {
        ctrl: true,
        ..Mods::default()
    };
    send_key(
        host,
        KeyEvent {
            key: Key::Command('b'),
            mods: ctrl,
        },
    );
    settle(host);
}

fn press(host: &mut Offscreen, key: Key) {
    send_key(
        host,
        KeyEvent {
            key,
            mods: Mods::default(),
        },
    );
    settle(host);
}

fn settle(host: &mut Offscreen) {
    idle(host);
    for _ in 0..4 {
        host.runtime().frame(1.0 / 60.0);
    }
    idle(host);
}

fn resize(host: &mut Offscreen, size: (f32, f32)) {
    host.runtime().set_viewport(size, 1.0);
    settle(host);
}

fn wait_for_sidebar(host: &mut Offscreen) {
    let started = host.run_until(PATIENCE, |host| host.app().sidebar.is_started());
    assert!(started, "the sidebar started");
    settle(host);
}

fn toggle_description(host: &Offscreen) -> String {
    let tree: Value = host.tree();
    let toggle = all(&tree, &|node| node["key"] == TOGGLE)
        .into_iter()
        .next()
        .expect("sidebar toggle button");
    text(toggle, "description")
}

#[test]
fn narrow_window_ctrl_b_reaches_full_and_cycles_all_three_steps() {
    hosted(
        MODULE,
        "narrow_window_ctrl_b_reaches_full_and_cycles_all_three_steps",
        |mut host| {
            wait_for_sidebar(&mut host);
            assert_eq!(host.app().sidebar.step(), Step::Full);
            assert!(!host.app().sidebar.is_auto_railed());

            resize(&mut host, (680.0, 600.0));
            assert_eq!(host.app().sidebar.step(), Step::Rail);
            assert!(host.app().sidebar.is_auto_railed());
            assert_eq!(toggle_description(&host), "Hide sidebar (Ctrl+B)");

            ctrl_b(&mut host);
            assert_eq!(host.app().sidebar.step(), Step::Hidden);
            assert!(!host.app().sidebar.is_auto_railed());
            assert_eq!(toggle_description(&host), "Show sidebar (Ctrl+B)");

            ctrl_b(&mut host);
            assert_eq!(host.app().sidebar.step(), Step::Full);
            assert!(!host.app().sidebar.is_auto_railed());
            assert_eq!(toggle_description(&host), "Compact sidebar (Ctrl+B)");

            // Subsequent layout frames in the same narrow window must not re-rail.
            resize(&mut host, (682.0, 600.0));
            assert_eq!(host.app().sidebar.step(), Step::Full);
            assert!(!host.app().sidebar.is_auto_railed());

            ctrl_b(&mut host);
            assert_eq!(host.app().sidebar.step(), Step::Rail);
            ctrl_b(&mut host);
            assert_eq!(host.app().sidebar.step(), Step::Hidden);
            ctrl_b(&mut host);
            assert_eq!(host.app().sidebar.step(), Step::Full);
        },
    );
}

#[test]
fn wide_to_narrow_auto_rails_and_widening_restores_full_unless_rail_was_chosen() {
    hosted(
        MODULE,
        "wide_to_narrow_auto_rails_and_widening_restores_full_unless_rail_was_chosen",
        |mut host| {
            wait_for_sidebar(&mut host);

            resize(&mut host, (680.0, 600.0));
            assert_eq!(host.app().sidebar.step(), Step::Rail);
            assert!(host.app().sidebar.is_auto_railed());

            resize(&mut host, (1440.0, 900.0));
            assert_eq!(host.app().sidebar.step(), Step::Full);
            assert!(!host.app().sidebar.is_auto_railed());

            // Override auto-rail to Full, widen back out, then narrow again: new edge re-rails.
            resize(&mut host, (680.0, 600.0));
            assert!(host.app().sidebar.is_auto_railed());
            ctrl_b(&mut host);
            ctrl_b(&mut host);
            assert_eq!(host.app().sidebar.step(), Step::Full);

            resize(&mut host, (1440.0, 900.0));
            assert_eq!(host.app().sidebar.step(), Step::Full);

            resize(&mut host, (680.0, 600.0));
            assert_eq!(host.app().sidebar.step(), Step::Rail);
            assert!(host.app().sidebar.is_auto_railed());

            // Explicitly choosing Rail keeps Rail when the window widens again.
            ctrl_b(&mut host);
            ctrl_b(&mut host);
            ctrl_b(&mut host);
            assert_eq!(host.app().sidebar.step(), Step::Rail);
            assert!(!host.app().sidebar.is_auto_railed());

            resize(&mut host, (1440.0, 900.0));
            assert_eq!(host.app().sidebar.step(), Step::Rail);
        },
    );
}

fn open_list_at(host: &mut Offscreen, path: &std::path::Path, size: (f32, f32)) {
    host.app().open(Location::local(path));
    let counted = |host: &Offscreen| host.app().browser().column_entry_counts(0).is_some();
    assert!(host.run_until(PATIENCE, counted), "the folder's listing");
    wait_for_sidebar(host);

    host.runtime().update(|app: &mut App, tx: &mut Tx| {
        shell::saved(app).change(|settings| settings.single_click_previews = false);
        shell::show_view(app, "list", tx);
    });
    settle(host);
    resize(host, size);
}

fn select_list_entry(host: &mut Offscreen, path: &std::path::Path) {
    let location = Location::local(path);
    host.runtime().update(move |app: &mut App, tx: &mut Tx| {
        let id = shell::id_of(app, &location);
        let view = shell::shown_view(app).expect("list view");
        (view.rows.select_only)(app, (0, id), tx);
        let key = shell::view_focus(app).expect("list focus").to_owned();
        tx.focus(key, true);
    });
    settle(host);
}

fn open_todo_preview(host: &mut Offscreen, folder: &std::path::Path) {
    select_list_entry(host, &folder.join("todo.txt"));
    press(host, Key::Text(" ".to_owned()));
    let loaded = host.run_until(PATIENCE, |host| {
        matches!(host.app().preview.viewer, Viewer::Code(_))
    });
    assert!(loaded, "todo.txt preview loads");
    settle(host);
}

#[test]
fn opening_preview_in_narrow_list_rails_once_and_allows_full_override() {
    hosted(
        MODULE,
        "opening_preview_in_narrow_list_rails_once_and_allows_full_override",
        |mut host| {
            let folder = fixture();
            open_list_at(&mut host, folder.path(), (640.0, 480.0));
            assert_eq!(host.app().sidebar.step(), Step::Full);
            assert!(!host.app().sidebar.is_auto_railed());

            open_todo_preview(&mut host, folder.path());

            assert_eq!(host.app().sidebar.step(), Step::Rail);
            assert!(host.app().sidebar.is_auto_railed());

            ctrl_b(&mut host);
            assert_eq!(host.app().sidebar.step(), Step::Hidden);
            ctrl_b(&mut host);
            assert_eq!(host.app().sidebar.step(), Step::Full);
            assert!(!host.app().sidebar.is_auto_railed());

            // Subsequent layout passes in the same narrow window must keep Full.
            resize(&mut host, (642.0, 480.0));
            assert_eq!(host.app().sidebar.step(), Step::Full);
            assert!(!host.app().sidebar.is_auto_railed());

            ctrl_b(&mut host);
            assert_eq!(host.app().sidebar.step(), Step::Rail);
            ctrl_b(&mut host);
            assert_eq!(host.app().sidebar.step(), Step::Hidden);
            ctrl_b(&mut host);
            assert_eq!(host.app().sidebar.step(), Step::Full);

            // Closing and reopening the preview triggers a fresh auto-rail edge;
            // closing while auto-railed restores Full.
            press(&mut host, Key::Escape);
            assert_eq!(host.app().sidebar.step(), Step::Full);

            press(&mut host, Key::Text(" ".to_owned()));
            settle(&mut host);
            assert_eq!(host.app().sidebar.step(), Step::Rail);
            assert!(host.app().sidebar.is_auto_railed());

            press(&mut host, Key::Escape);
            assert_eq!(host.app().sidebar.step(), Step::Full);
            assert!(!host.app().sidebar.is_auto_railed());
        },
    );
}

#[test]
fn rail_release_margin_applies_only_while_preview_is_present() {
    hosted(
        MODULE,
        "rail_release_margin_applies_only_while_preview_is_present",
        |mut host| {
            let folder = fixture();
            open_list_at(&mut host, folder.path(), (900.0, 480.0));
            open_todo_preview(&mut host, folder.path());

            let rules = &DrawerRules::STRATA;
            let full = host.app().sidebar.full_width();
            let demand = host.app().preview.drawer.demand(rules);
            let preview_threshold = full + rules.files_min + rules.line + demand;
            let no_preview_threshold = full + rules.files_min;

            // With preview open, auto-rail keeps the 24 px hysteresis band before releasing.
            resize(&mut host, (preview_threshold - 20.0, 480.0));
            assert_eq!(host.app().sidebar.step(), Step::Rail);
            assert!(host.app().sidebar.is_auto_railed());

            resize(&mut host, (preview_threshold + 10.0, 480.0));
            assert_eq!(host.app().sidebar.step(), Step::Rail);
            assert!(host.app().sidebar.is_auto_railed());

            resize(
                &mut host,
                (preview_threshold + RAIL_RELEASE_MARGIN + 4.0, 480.0),
            );
            assert_eq!(host.app().sidebar.step(), Step::Full);
            assert!(!host.app().sidebar.is_auto_railed());

            // Closing preview releases auto-rail immediately without requiring the 24 px margin.
            resize(&mut host, (no_preview_threshold + 10.0, 480.0));
            assert_eq!(host.app().sidebar.step(), Step::Rail);
            assert!(host.app().sidebar.is_auto_railed());

            press(&mut host, Key::Escape);
            assert_eq!(host.app().sidebar.step(), Step::Full);
            assert!(!host.app().sidebar.is_auto_railed());

            // Without preview, widening past files_min also releases without the 24 px margin.
            resize(&mut host, (no_preview_threshold - 20.0, 480.0));
            assert_eq!(host.app().sidebar.step(), Step::Rail);
            assert!(host.app().sidebar.is_auto_railed());

            resize(&mut host, (no_preview_threshold + 10.0, 480.0));
            assert_eq!(host.app().sidebar.step(), Step::Full);
            assert!(!host.app().sidebar.is_auto_railed());
        },
    );
}

#[test]
fn columns_auto_rail_uses_narrow_focused_width_capped_at_files_min() {
    hosted(
        MODULE,
        "columns_auto_rail_uses_narrow_focused_width_capped_at_files_min",
        |mut host| {
            let folder = columns_autofit_fixture();
            let root_name = folder
                .path()
                .file_name()
                .and_then(|n| n.to_str())
                .expect("root folder name")
                .to_owned();
            open_columns_at(&mut host, folder.path(), (1200.0, 760.0));

            host.runtime().update(|app: &mut App, tx: &mut Tx| {
                shell::saved(app).change(|settings| settings.text_size = TextSize::new(10));
                shell::follow_look_tx(app, tx);
            });
            settle(&mut host);

            open_alpha_preview(&mut host, folder.path());

            let rules = &DrawerRules::STRATA;
            let focused = crate::columns::view(host.app())
                .fit(host.app(), rules)
                .keep_focused;
            assert!(
                focused > 0.0 && focused < rules.files_min - 40.0,
                "expected small text size to narrow focused column below files_min ({}), got {focused:.1}",
                rules.files_min
            );

            let full = host.app().sidebar.full_width();
            let demand = host.app().preview.drawer.demand(rules);
            let narrow_threshold = full + focused + rules.line + demand;
            let floored_threshold = full + rules.files_min + rules.line + demand;
            let between = (narrow_threshold + floored_threshold) * 0.5;

            // Width between narrow_threshold and floored_threshold must not falsely auto-rail.
            resize(&mut host, (between, 760.0));
            assert_eq!(host.app().sidebar.step(), Step::Full);
            assert!(!host.app().sidebar.is_auto_railed());

            // Shrinking below the narrow focused-column threshold engages auto-rail.
            resize(&mut host, (narrow_threshold - 20.0, 760.0));
            assert_eq!(host.app().sidebar.step(), Step::Rail);
            assert!(host.app().sidebar.is_auto_railed());

            // A widened column at default text size still caps demand at files_min (300 px).
            host.runtime().update(|app: &mut App, tx: &mut Tx| {
                shell::saved(app).change(|settings| settings.text_size = TextSize::DEFAULT);
                shell::follow_look_tx(app, tx);
            });
            settle(&mut host);
            resize(&mut host, (1440.0, 760.0));
            assert_eq!(host.app().sidebar.step(), Step::Full);

            double_click_column_edge(&mut host, &root_name);
            let widened = crate::columns::view(host.app())
                .fit(host.app(), rules)
                .keep_focused;
            assert!(
                widened > rules.files_min + 150.0,
                "expected autofitted column wider than files_min + 150, got {widened:.1}"
            );

            let full = host.app().sidebar.full_width();
            let demand = host.app().preview.drawer.demand(rules);
            let capped_threshold = full + rules.files_min + rules.line + demand;
            let widened_threshold = full + widened + rules.line + demand;
            assert!(
                capped_threshold + 30.0 < widened_threshold,
                "precondition: test width must sit below widened column threshold"
            );

            resize(&mut host, (capped_threshold + 30.0, 760.0));
            assert_eq!(host.app().sidebar.step(), Step::Full);
            assert!(!host.app().sidebar.is_auto_railed());
        },
    );
}

fn element_by_key(host: &mut Offscreen, key: &str) -> rune::ElementInfo {
    host.runtime()
        .elements()
        .into_iter()
        .find(|el| !el.exiting && el.key.as_deref() == Some(key))
        .unwrap_or_else(|| panic!("missing element {key}"))
}

fn column_bounds(host: &Offscreen, name: &str) -> [f32; 4] {
    let tree = host.tree();
    let group = all(&tree, &|node| {
        node["description"] == "Columns view" && node["name"] == name
    });
    let bounds = &group
        .first()
        .unwrap_or_else(|| panic!("missing column group {name}"))["bounds"];
    #[expect(clippy::cast_possible_truncation, reason = "window points")]
    let at = |index: usize| bounds[index].as_f64().expect("a bound") as f32;
    [at(0), at(1), at(2), at(3)]
}

fn double_click_column_edge(host: &mut Offscreen, column_name: &str) {
    let [x, y, w, h] = column_bounds(host, column_name);
    let edge = (x + w - 3.0, y + h / 2.0);
    for _ in 0..2 {
        host.runtime().pointer_move(edge.0, edge.1);
        host.runtime().pointer_down(edge.0, edge.1);
        host.turn();
        host.runtime().pointer_up(edge.0, edge.1);
        host.turn();
    }
    settle(host);
}

fn columns_autofit_fixture() -> tempfile::TempDir {
    let folder = fixture();
    let long_name = format!("a_very_long_filename_{}_end.txt", "x".repeat(180));
    std::fs::write(folder.path().join(long_name), "long content\n").expect("long file");
    std::fs::write(folder.path().join("Alpha.csv"), "a,b\n1,2\n").expect("alpha csv");
    let tall = folder.path().join("tall");
    std::fs::create_dir(&tall).expect("tall dir");
    std::fs::write(tall.join("inner.txt"), "inside tall\n").expect("inner file");
    folder
}

fn open_columns_at(host: &mut Offscreen, path: &std::path::Path, size: (f32, f32)) {
    host.app().open(Location::local(path));
    let counted = |host: &Offscreen| host.app().browser().column_entry_counts(0).is_some();
    assert!(host.run_until(PATIENCE, counted), "root listing loads");
    wait_for_sidebar(host);
    host.runtime().update(|app: &mut App, _: &mut Tx| {
        shell::saved(app).change(|settings| settings.single_click_previews = false);
        let prefs = shell::preferences(app);
        app.columns.refresh_mirror_preferences(prefs);
    });
    resize(host, size);
}

fn select_root_entry(host: &mut Offscreen, path: &std::path::Path) {
    let location = Location::local(path);
    host.runtime().update(move |app: &mut App, tx: &mut Tx| {
        let id = shell::id_of(app, &location);
        let view = shell::shown_view(app).expect("columns view");
        (view.rows.select_only)(app, (0, id), tx);
        let key = shell::view_focus(app).expect("columns focus").to_owned();
        tx.focus(key, true);
    });
    settle(host);
}

fn assert_drawer_in_bounds(host: &mut Offscreen, viewport_width: f32, min_width: f32) {
    let drawer = element_by_key(host, "preview-drawer");
    let slot = element_by_key(host, "preview-slot");
    assert!(
        drawer.rect[2] >= min_width - 0.5,
        "preview-drawer width {:.1} fell below minimum {:.1}",
        drawer.rect[2],
        min_width
    );
    assert!(
        drawer.visible[2] >= min_width - 0.5,
        "preview-drawer visible width {:.1} was clipped below {:.1} (slot {:?}, drawer {:?})",
        drawer.visible[2],
        min_width,
        slot.rect,
        drawer.rect
    );
    assert!(
        drawer.rect[0] + drawer.rect[2] <= viewport_width + 0.5,
        "preview-drawer {:?} overflows viewport width {:.1}",
        drawer.rect,
        viewport_width
    );
}

fn open_alpha_preview(host: &mut Offscreen, folder: &std::path::Path) {
    select_root_entry(host, &folder.join("Alpha.csv"));
    press(host, Key::Text(" ".to_owned()));
    let loaded = host.run_until(PATIENCE, |h| {
        h.app().preview.drawer.is_open() && !h.app().preview.viewer.is_empty()
    });
    assert!(loaded, "Alpha.csv preview loads");
    settle(host);
}

#[test]
fn columns_autofit_with_reserved_preview_slot_stays_within_strip_and_keeps_preview_in_bounds() {
    hosted(
        MODULE,
        "columns_autofit_with_reserved_preview_slot_stays_within_strip_and_keeps_preview_in_bounds",
        |mut host| {
            let folder = columns_autofit_fixture();
            let root_name = folder
                .path()
                .file_name()
                .and_then(|n| n.to_str())
                .expect("root folder name")
                .to_owned();
            open_columns_at(&mut host, folder.path(), (1200.0, 760.0));

            // Click `tall` so the child column opens beside the reserved preview slot.
            let tall = Location::local(folder.path().join("tall"));
            host.runtime().update(move |app: &mut App, tx: &mut Tx| {
                let id = shell::id_of(app, &tall);
                let view = shell::shown_view(app).expect("columns view");
                (view.rows.activate)(app, (0, id), tx);
            });
            let opened_child = host.run_until(PATIENCE, |h| {
                h.app().browser().column_entry_counts(1).is_some()
            });
            assert!(opened_child, "tall child column loads");
            settle(&mut host);

            double_click_column_edge(&mut host, &root_name);

            let files = element_by_key(&mut host, "preview-files");
            let strip = element_by_key(&mut host, "columns-strip");
            let root_w = column_bounds(&host, &root_name)[2];
            assert!(
                root_w > 300.0 && root_w <= files.rect[2] + 0.5 && root_w <= strip.rect[2] + 0.5,
                "autofitted root column ({root_w:.1}) must stay within preview-files ({:.1}) and columns-strip ({:.1})",
                files.rect[2],
                strip.rect[2]
            );

            // Active `tall` child column stays visible inside `#columns-strip`.
            let tall_col = column_bounds(&host, "tall");
            assert!(
                tall_col[0] >= strip.rect[0] - 0.5
                    && tall_col[0] + tall_col[2] <= strip.rect[0] + strip.rect[2] + 0.5,
                "active tall column {tall_col:?} must stay visible inside columns-strip {:?}",
                strip.rect
            );

            // Selecting Alpha.csv and opening Preview keeps the drawer fully inside the window.
            open_alpha_preview(&mut host, folder.path());

            assert_drawer_in_bounds(&mut host, 1200.0, DrawerRules::STRATA.manual_min);
        },
    );
}

#[test]
fn columns_autofit_with_open_preview_keeps_drawer_intact() {
    hosted(
        MODULE,
        "columns_autofit_with_open_preview_keeps_drawer_intact",
        |mut host| {
            let folder = columns_autofit_fixture();
            let root_name = folder
                .path()
                .file_name()
                .and_then(|n| n.to_str())
                .expect("root folder name")
                .to_owned();
            open_columns_at(&mut host, folder.path(), (1200.0, 760.0));

            open_alpha_preview(&mut host, folder.path());

            double_click_column_edge(&mut host, &root_name);

            let files = element_by_key(&mut host, "preview-files");
            let root_bounds = column_bounds(&host, &root_name);
            assert!(
                root_bounds[2] > 300.0 && root_bounds[2] <= files.rect[2] + 0.5,
                "autofitted root column ({:.1}) must stay within preview-files ({:.1})",
                root_bounds[2],
                files.rect[2]
            );
            assert_drawer_in_bounds(&mut host, 1200.0, DrawerRules::STRATA.manual_min);
        },
    );
}

#[test]
fn opening_preview_after_widening_column_without_reservation_keeps_drawer_in_bounds() {
    hosted(
        MODULE,
        "opening_preview_after_widening_column_without_reservation_keeps_drawer_in_bounds",
        |mut host| {
            let folder = columns_autofit_fixture();
            let root_name = folder
                .path()
                .file_name()
                .and_then(|n| n.to_str())
                .expect("root folder name")
                .to_owned();
            open_columns_at(&mut host, folder.path(), (1200.0, 760.0));

            // Turn off Columns' reserved Preview slot so the column can widen to the full split.
            host.runtime().update(|app: &mut App, tx: &mut Tx| {
                assert_eq!(run(app, "preview-panel", On::Focus, tx), Outcome::Ran);
            });
            settle(&mut host);
            assert!(!host.app().preview.reserve_columns);

            double_click_column_edge(&mut host, &root_name);
            let widened = column_bounds(&host, &root_name)[2];
            assert!(
                widened > 850.0,
                "unreserved autofit should widen across the full split, got {widened:.1}"
            );

            // Opening Preview must narrow the column to fit and keep the drawer in bounds.
            open_alpha_preview(&mut host, folder.path());

            let files = element_by_key(&mut host, "preview-files");
            let narrowed = column_bounds(&host, &root_name)[2];
            assert!(
                narrowed <= files.rect[2] + 0.5,
                "opening preview must narrow root column ({narrowed:.1}) to preview-files ({:.1})",
                files.rect[2]
            );
            assert_drawer_in_bounds(&mut host, 1200.0, DrawerRules::STRATA.manual_min);
        },
    );
}

#[test]
fn shrinking_window_with_widened_column_keeps_open_preview_drawer_in_bounds() {
    hosted(
        MODULE,
        "shrinking_window_with_widened_column_keeps_open_preview_drawer_in_bounds",
        |mut host| {
            let folder = columns_autofit_fixture();
            let root_name = folder
                .path()
                .file_name()
                .and_then(|n| n.to_str())
                .expect("root folder name")
                .to_owned();
            open_columns_at(&mut host, folder.path(), (1440.0, 900.0));

            open_alpha_preview(&mut host, folder.path());

            double_click_column_edge(&mut host, &root_name);
            let widened = column_bounds(&host, &root_name)[2];
            assert!(
                widened > 800.0,
                "autofit in 1440 px window should widen past 800 px, got {widened:.1}"
            );

            resize(&mut host, (1000.0, 760.0));
            assert_drawer_in_bounds(&mut host, 1000.0, DrawerRules::STRATA.hide_below);
        },
    );
}

#[test]
fn narrow_split_with_large_manual_preview_still_caps_autofit_and_narrows_to_standard() {
    use strata_components::{
        columns::width as column_width,
        preview_drawer::{SPLIT_KEY, columns_reserved_width},
    };

    hosted(
        MODULE,
        "narrow_split_with_large_manual_preview_still_caps_autofit_and_narrows_to_standard",
        |mut host| {
            let folder = columns_autofit_fixture();
            let root_name = folder
                .path()
                .file_name()
                .and_then(|n| n.to_str())
                .expect("root folder name")
                .to_owned();
            open_columns_at(&mut host, folder.path(), (640.0, 600.0));

            // Raise the preview drawer's manual minimum so split_width <= reserved + held_back.
            host.runtime().update(|app: &mut App, _: &mut Tx| {
                app.preview
                    .drawer
                    .set_manual_width(&DrawerRules::STRATA, 500.0);
            });
            settle(&mut host);

            let standard = column_width::drawn(
                column_width::STANDARD,
                column_width::scale(&host.app().look),
            );
            let reserved = columns_reserved_width(
                &DrawerRules::STRATA,
                standard,
                host.app().preview.drawer.manual_width(),
            );
            let held_back = shell::sidebar_held_back(host.app());
            let split_w = element_by_key(&mut host, SPLIT_KEY).rect[2];
            assert!(
                split_w <= reserved + held_back,
                "precondition: split ({split_w:.1}) must not exceed reserved ({reserved:.1}) + held_back ({held_back:.1})"
            );

            // Autofit must remain capped at one standard column rather than becoming unbounded.
            double_click_column_edge(&mut host, &root_name);
            let autofitted = column_bounds(&host, &root_name)[2];
            assert!(
                (autofitted - standard).abs() <= 0.5,
                "autofit in tight split must clamp to standard width ({standard:.1}), got {autofitted:.1}"
            );

            // Widening without reservation in a wider viewport, then shrinking back into the tight
            // split and turning reservation on, must still narrow the column to standard width.
            resize(&mut host, (1200.0, 760.0));
            host.runtime().update(|app: &mut App, tx: &mut Tx| {
                assert_eq!(run(app, "preview-panel", On::Focus, tx), Outcome::Ran);
            });
            settle(&mut host);
            double_click_column_edge(&mut host, &root_name);
            let widened = column_bounds(&host, &root_name)[2];
            assert!(widened > 850.0, "expected widened column, got {widened:.1}");

            resize(&mut host, (640.0, 600.0));
            host.runtime().update(|app: &mut App, tx: &mut Tx| {
                assert_eq!(run(app, "preview-panel", On::Focus, tx), Outcome::Ran);
            });
            settle(&mut host);

            let narrowed = column_bounds(&host, &root_name)[2];
            assert!(
                (narrowed - standard).abs() <= 0.5,
                "narrow_to_cap in tight split must clamp widened column to standard ({standard:.1}), got {narrowed:.1}"
            );
        },
    );
}

#[test]
fn toggling_preview_panel_back_on_for_folder_narrows_column_without_clobbering_saved_width() {
    hosted(
        MODULE,
        "toggling_preview_panel_back_on_for_folder_narrows_column_without_clobbering_saved_width",
        |mut host| {
            let folder = columns_autofit_fixture();
            let root_name = folder
                .path()
                .file_name()
                .and_then(|n| n.to_str())
                .expect("root folder name")
                .to_owned();
            open_columns_at(&mut host, folder.path(), (1200.0, 760.0));

            // Turn off the reserved preview slot and widen the root column across the full split.
            host.runtime().update(|app: &mut App, tx: &mut Tx| {
                assert_eq!(run(app, "preview-panel", On::Focus, tx), Outcome::Ran);
            });
            settle(&mut host);
            assert!(!host.app().preview.reserve_columns);

            double_click_column_edge(&mut host, &root_name);
            let widened = column_bounds(&host, &root_name)[2];
            assert!(
                widened > 850.0,
                "unreserved autofit should widen across the split, got {widened:.1}"
            );
            let saved_before = shell::preferences(host.app()).browser_column_width;
            assert!(
                saved_before.is_some_and(|w| w > 850),
                "expected persisted browser_column_width > 850, got {saved_before:?}"
            );

            // Select the `tall` folder (non-previewable target) and toggle Preview panel back ON.
            select_root_entry(&mut host, &folder.path().join("tall"));
            host.runtime().update(|app: &mut App, tx: &mut Tx| {
                assert_eq!(run(app, "preview-panel", On::Focus, tx), Outcome::Ran);
            });
            settle(&mut host);

            assert!(host.app().preview.reserve_columns);
            let files = element_by_key(&mut host, "preview-files");
            let narrowed = column_bounds(&host, &root_name)[2];
            assert!(
                narrowed <= files.rect[2] + 0.5 && narrowed < widened - 100.0,
                "toggling preview-panel on for a folder must narrow root column ({narrowed:.1}) to preview-files ({:.1}) from {widened:.1}",
                files.rect[2]
            );
            assert_eq!(
                shell::preferences(host.app()).browser_column_width,
                saved_before,
                "narrowing open columns must not clobber persisted browser_column_width"
            );
        },
    );
}
