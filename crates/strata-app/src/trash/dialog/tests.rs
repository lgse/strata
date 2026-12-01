// SPDX-License-Identifier: MIT

use rune::{ElementInfo, Key, Mods};
use strata_core::model::Location;

use super::LIST_MAX_HEIGHT;
use crate::{
    App,
    host::offscreen::Offscreen,
    test_support::{PATIENCE, hosted},
    trash::tests::{key, open_dir, shift},
};

const MODULE: &str = "trash::dialog::tests";
const LONG_FILENAME: &str = "very_long_filename_0123456789_abcdefghijklmnopqrstuvwxyz_ABCDEFGHIJKLMNOPQRSTUVWXYZ_0123456789_extra_tail_segment.txt";

fn find_el(host: &Offscreen, key: &str) -> ElementInfo {
    host.runtime_ref()
        .elements()
        .into_iter()
        .find(|el| !el.exiting && el.key.as_deref() == Some(key))
        .unwrap_or_else(|| panic!("expected {key:?}"))
}

fn has_el(host: &Offscreen, key: &str) -> bool {
    host.runtime_ref()
        .elements()
        .iter()
        .any(|el| !el.exiting && el.key.as_deref() == Some(key))
}

fn wait_el(host: &mut Offscreen, key: &str, open: bool) {
    assert!(host.run_until(PATIENCE, |h| has_el(h, key) == open));
    for _ in 0..4 {
        let _ = host.step_virtual(1.0 / 60.0);
    }
}

fn open_perm_all(host: &mut Offscreen, g: u64) {
    key(
        host,
        Key::Text("a".into()),
        Mods {
            ctrl: true,
            ..Mods::default()
        },
    );
    key(host, Key::Delete, shift());
    wait_el(host, &format!("delete-confirm-{g}-dialog"), true);
}

fn click_xy(host: &mut Offscreen, x: f32, y: f32) {
    host.runtime().pointer_move(x, y);
    host.runtime().pointer_down(x, y);
    host.runtime().pointer_up(x, y);
    let _ = host.step_virtual(1.0 / 60.0);
}

#[test]
fn multi_item_tenxer_confirm_and_closing_shield() {
    hosted(
        MODULE,
        "multi_item_tenxer_confirm_and_closing_shield",
        run_dialog_tests,
    );
}

fn run_dialog_tests(mut host: Offscreen) {
    let folder = tempfile::tempdir().expect("tempdir");
    std::fs::create_dir_all(folder.path().join("sub_folder")).expect("sub");
    std::fs::write(folder.path().join(LONG_FILENAME), "long\n").expect("long");
    for i in 1..=25 {
        std::fs::write(folder.path().join(format!("item_{i:02}.txt")), "x").expect("item");
    }
    let fixture = Location::local(folder.path());
    open_dir(&mut host, folder.path(), 27);
    host.runtime().set_viewport((1200.0, 760.0), 1.0);
    for _ in 0..4 {
        let _ = host.step_virtual(1.0 / 60.0);
    }

    // 1. Multi-item confirmation bounds scrollable list and dismisses on Cancel.
    open_perm_all(&mut host, 1);
    let dialog = find_el(&host, "delete-confirm-1-dialog");
    let list = find_el(&host, "delete-confirm-1-items");
    let cancel = find_el(&host, "delete-confirm-1-secondary");
    assert!(
        dialog.rect[3] < 760.0 && list.rect[3] <= LIST_MAX_HEIGHT + 24.0 && cancel.visible[2] > 0.0
    );
    click_xy(
        &mut host,
        cancel.visible[0] + cancel.visible[2] * 0.5,
        cancel.visible[1] + cancel.visible[3] * 0.5,
    );
    wait_el(&mut host, "delete-confirm-1-dialog", false);
    assert!(
        folder.path().join("item_01.txt").exists() && folder.path().join(LONG_FILENAME).exists()
    );

    // 2. 10xer `d` opens Trash confirmation with bounded list and dismisses on Escape.
    host.runtime()
        .update(|app: &mut App, _| crate::shell::saved(app).change(|s| s.tenxer_mode = true));
    while host.turn() {}
    key(&mut host, Key::Text("d".into()), Mods::default());
    wait_el(&mut host, "delete-confirm-2-dialog", true);
    let els = host.runtime_ref().elements();
    assert!(
        els.iter()
            .any(|e| !e.exiting && e.text.as_deref() == Some("Move 27 items to Trash?"))
    );
    assert!(els.iter().any(
        |e| !e.exiting && e.text.as_deref() == Some("These items can be restored from Trash.")
    ));
    assert!(find_el(&host, "delete-confirm-2-items").rect[3] <= LIST_MAX_HEIGHT + 24.0);
    key(&mut host, Key::Escape, Mods::default());
    wait_el(&mut host, "delete-confirm-2-dialog", false);
    for _ in 0..30 {
        let _ = host.step_virtual(1.0 / 60.0);
    }
    host.runtime()
        .update(|app: &mut App, _| crate::shell::saved(app).change(|s| s.tenxer_mode = false));
    while host.turn() {}

    // 3. Animated close swallows rapid backdrop click; settles then allows navigation; reduced motion mounts no shield.
    let shield_key = strata_components::dialog::CLOSING_SHIELD_KEY;
    let has_shield = |h: &Offscreen| {
        h.runtime_ref()
            .elements()
            .iter()
            .any(|e| e.key.as_deref() == Some(shield_key))
    };
    assert!(host.app().look.animations && !has_shield(&host));
    let home = find_el(&host, "sidebar-place-home");
    let (hx, hy) = (
        home.rect[0] + home.rect[2] * 0.5,
        home.rect[1] + home.rect[3] * 0.5,
    );

    open_perm_all(&mut host, 3);
    for _ in 0..20 {
        let _ = host.step_virtual(1.0 / 60.0);
    }
    assert!(has_shield(&host));
    click_xy(&mut host, hx, hy);
    assert!(
        !host.app().trash.open && host.app().browser().active_location().as_ref() == Some(&fixture)
    );
    let _ = host.step_virtual(0.02);
    assert!(has_shield(&host));
    click_xy(&mut host, hx, hy);
    while host.turn() {}
    assert_eq!(
        host.app().browser().active_location().as_ref(),
        Some(&fixture)
    );

    for _ in 0..30 {
        let _ = host.step_virtual(1.0 / 60.0);
    }
    assert!(!has_shield(&host));
    click_xy(&mut host, hx, hy);
    assert!(
        host.run_until(PATIENCE, |h| h.app().browser().active_location().as_ref()
            != Some(&fixture))
    );

    open_dir(&mut host, folder.path(), 27);
    host.runtime().set_system_reduced_motion(true);
    let _ = host.step_virtual(1.0 / 60.0);
    open_perm_all(&mut host, 4);
    assert!(!has_shield(&host));
    click_xy(&mut host, hx, hy);
    assert!(!host.app().trash.open && !has_shield(&host));
    let _ = host.step_virtual(0.02);
    click_xy(&mut host, hx, hy);
    assert!(
        host.run_until(PATIENCE, |h| h.app().browser().active_location().as_ref()
            != Some(&fixture))
    );
}
