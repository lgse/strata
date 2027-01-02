// SPDX-License-Identifier: MIT

use std::{
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
};

use rune::{Key, KeyEvent, Mods, Tx};
use serde_json::Value;
use strata_core::{i18n::Language, model::Location};
use strata_desktop::keys::{Binding, Key as DesktopKey, Map, bindings::ESCAPE};
use strata_preview::sandbox::MediaPreviewBackend;

use super::{COMPACT_SEARCH_KEY, COMPACT_SEARCH_POPOVER_KEY, PageId, SettingsDialog};

mod focus_return;
pub(super) use focus_return::assert_keyboard_stepped_aside;

use crate::{
    App,
    commands::Holds,
    error_dialog,
    host::offscreen::Offscreen,
    shell,
    slots::Part,
    startup::{self, UiThread},
    test_support::{
        PATIENCE, fixture, held, hosted, in_own_process, send_key,
        view::{self, Shape, hosted_with, idle, open},
    },
};

const LIST: Shape = Shape {
    described: "List view",
    list: "list",
    entry: "list-item",
};
const MODULE: &str = "settings_dialog::tests";

macro_rules! htest {
    ($n:ident, $f:ident) => {
        #[test]
        fn $n() {
            hosted(MODULE, stringify!($n), $f);
        }
    };
}

fn ctrl() -> Mods {
    Mods {
        ctrl: true,
        cmd: true,
        ..Mods::default()
    }
}
pub(crate) fn press(host: &mut Offscreen, key: Key, mods: Mods) {
    send_key(host, KeyEvent { key, mods });
    idle(host);
}
pub(super) fn click_at(host: &mut Offscreen, x: f32, y: f32) {
    let rt = host.runtime();
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    host.turn();
    host.runtime().pointer_up(x, y);
    idle(host);
}
pub(super) fn node_bounds(tree: &Value, key: &str) -> Option<[f32; 4]> {
    let b = &view::all(tree, &|n| n["key"] == key).first()?["bounds"];
    #[expect(clippy::cast_possible_truncation, reason = "window points")]
    Some([
        b[0].as_f64()? as f32,
        b[1].as_f64()? as f32,
        b[2].as_f64()? as f32,
        b[3].as_f64()? as f32,
    ])
}
/// Wheeling the page would close an open dropdown, which floats outside it.
fn scrolls_with_page(host: &Offscreen, key: &str) -> bool {
    host.elements().iter().any(|el| {
        !el.exiting && el.key.as_deref() == Some(key) && el.path.contains("/settings-page/")
    })
}
fn reveal_and_center(host: &mut Offscreen, key: &str) -> (f32, f32) {
    assert!(host.run_until(PATIENCE, |h| is_mounted(h, key)), "{key}");
    for _ in 0..48 {
        let tree = host.tree();
        let r = node_bounds(&tree, key).expect("node bounds");
        let pane = node_bounds(&tree, "settings-page").filter(|_| scrolls_with_page(host, key));
        let visible = pane.is_none_or(|[_, py, _, ph]| r[1] >= py && r[1] + r[3] <= py + ph);
        if r[2] > 0.0 && r[3] > 0.0 && visible {
            return (r[0] + r[2] / 2.0, r[1] + r[3] / 2.0);
        }
        let (wx, wy, dy) = pane.map_or((600.0, 380.0, -160.0), |[px, py, pw, ph]| {
            (
                px + pw - 8.0,
                py + ph / 2.0,
                if r[1] < py { 160.0 } else { -160.0 },
            )
        });
        host.runtime().wheel(wx, wy, dy);
        idle(host);
    }
    panic!("{key} never scrolled into settings-page viewport");
}
pub(crate) fn click(host: &mut Offscreen, key: &str) {
    let (x, y) = reveal_and_center(host, key);
    click_at(host, x, y);
}
fn click_chrome(host: &mut Offscreen, key: &str) {
    let r = node_bounds(&host.tree(), key).expect("chrome");
    click_at(host, r[0] + r[2] / 2.0, r[1] + r[3] / 2.0);
}
pub(super) fn has_state(node: &Value, state: &str) -> bool {
    node["states"]
        .as_array()
        .is_some_and(|s| s.iter().any(|h| h == state))
}
fn is_mounted(host: &Offscreen, key: &str) -> bool {
    host.elements()
        .iter()
        .any(|el| !el.exiting && el.key.as_deref() == Some(key))
}
fn node_disabled(tree: &Value, key: &str) -> bool {
    view::all(tree, &|n| n["key"] == key)
        .first()
        .is_some_and(|n| has_state(n, "disabled"))
}
pub(super) fn element_help(host: &Offscreen, key: &str) -> Option<String> {
    host.elements()
        .into_iter()
        .find(|el| !el.exiting && el.key.as_deref() == Some(key))
        .and_then(|el| el.help)
}
pub(super) fn resize_window(host: &mut Offscreen, size: (f32, f32)) {
    host.runtime().set_viewport(size, 1.0);
    host.runtime().frame(0.016);
    host.runtime().frame(0.016);
    idle(host);
}
pub(super) fn type_text(host: &mut Offscreen, query: &str) {
    for ch in query.chars() {
        press(host, Key::Text(ch.to_string()), Mods::default());
    }
    host.runtime().frame(0.2);
    idle(host);
}
fn upd(h: &mut Offscreen, f: impl FnOnce(&mut App, &mut Tx)) {
    h.runtime().update(f);
    idle(h);
}
fn focus_k(h: &mut Offscreen, key: &str) {
    let k = key.to_owned();
    upd(h, move |_, tx| tx.focus(k, true));
}
fn esc(h: &mut Offscreen) {
    press(h, Key::Escape, Mods::default());
}
fn type_number(host: &mut Offscreen, field_key: &str, text: &str, commit: Key) {
    let input_key = format!("{field_key}-input");
    let _ = reveal_and_center(host, &input_key);
    focus_k(host, &input_key);
    press(host, Key::Command('a'), ctrl());
    press(host, Key::Backspace, Mods::default());
    for ch in text.chars() {
        press(host, Key::Text(ch.to_string()), Mods::default());
    }
    press(host, commit, Mods::default());
}
fn cell_text(tree: &Value, suffix: &str) -> Option<String> {
    let nodes = view::all(tree, &|n| {
        n["key"].as_str().is_some_and(|k| k.ends_with(suffix))
    });
    let value = view::text(nodes.first()?, "name").to_owned();
    (!value.is_empty() && value != "—").then_some(value)
}
fn ctrl_comma(h: &mut Offscreen) {
    press(
        h,
        Key::Text(",".into()),
        Mods {
            ctrl: true,
            ..Mods::default()
        },
    );
}
fn step_n(h: &mut Offscreen, n: usize) {
    for _ in 0..n {
        let _ = h.step_virtual(1.0 / 60.0);
    }
}

htest!(
    settings_dialog_navigation_choices_compact_rail_and_confirmations,
    run_dialog_and_confirmations
);
fn run_dialog_and_confirmations(mut host: Offscreen) {
    upd(&mut host, |a, _| {
        let bs = vec![
            Binding::plain(DesktopKey::Escape),
            Binding::ctrl(DesktopKey::bracketleft),
        ];
        shell::saved(a).change(|s| s.keymap.set_bindings(Map::Default, ESCAPE, bs));
    });
    assert!(
        !host.app().settings_dialog.is_open() && SettingsDialog::keyboard(host.app()).is_none()
    );
    ctrl_comma(&mut host);
    assert!(
        host.app().settings_dialog.is_open()
            && SettingsDialog::keyboard(host.app()) == Some(Holds::Modal { field: false })
    );
    assert_eq!(
        host.runtime().presented_focus_key(),
        Some("settings-nav-general")
    );
    click_at(&mut host, 5.0, 5.0);
    assert!(!host.app().settings_dialog.is_open());

    click(&mut host, "header-settings");
    focus_k(&mut host, "settings-choice-date-format-toggle");
    press(&mut host, Key::Down, Mods::default());
    assert!(
        host.app().settings_dialog.open_choice == Some("date-format")
            && SettingsDialog::keyboard(host.app()) == Some(Holds::Popover)
    );
    press(&mut host, Key::Down, Mods::default());
    assert_eq!(
        host.runtime().presented_focus_key(),
        Some("settings-choice-date-format-opt-1")
    );
    press(&mut host, Key::Text("[".into()), ctrl());
    assert!(
        host.app().settings_dialog.open_choice.is_none() && host.app().settings_dialog.is_open()
    );

    resize_window(&mut host, (640.0, 480.0));
    assert!(is_mounted(&host, COMPACT_SEARCH_KEY) && !is_mounted(&host, "settings-search-field"));
    click_chrome(&mut host, COMPACT_SEARCH_KEY);
    let tree = host.tree();
    assert_eq!(
        view::all(&tree, &|n| n["key"] == COMPACT_SEARCH_POPOVER_KEY)[0]["role"],
        "dialog"
    );
    assert_eq!(
        SettingsDialog::keyboard(host.app()),
        Some(Holds::Modal { field: true })
    );
    type_text(&mut host, "Folder peeking");
    assert!(
        is_mounted(&host, "settings-switch-peeking")
            && !is_mounted(&host, "settings-switch-previews")
    );
    esc(&mut host);
    assert!(
        host.app().settings_dialog.search.text().is_empty()
            && is_mounted(&host, COMPACT_SEARCH_POPOVER_KEY)
    );
    esc(&mut host);
    assert!(
        !is_mounted(&host, COMPACT_SEARCH_POPOVER_KEY)
            && host.runtime().presented_focus_key() == Some(COMPACT_SEARCH_KEY)
    );
    click_chrome(&mut host, COMPACT_SEARCH_KEY);
    resize_window(&mut host, (1280.0, 800.0));
    assert!(
        is_mounted(&host, "settings-search-field")
            && !is_mounted(&host, COMPACT_SEARCH_POPOVER_KEY)
    );

    let has_key = |h: &Offscreen, k: &str| {
        h.runtime_ref()
            .elements()
            .iter()
            .any(|e| e.key.as_deref() == Some(k))
    };
    click(&mut host, "settings-nav-keyboard");
    click(&mut host, "settings-keymap-reset-all");
    assert_eq!(
        host.runtime().presented_focus_key(),
        Some("settings-keymap-reset-all-primary")
    );
    press(&mut host, Key::Left, Mods::default());
    assert_eq!(
        host.runtime().presented_focus_key(),
        Some("settings-keymap-reset-all-secondary")
    );
    press(&mut host, Key::Text("[".into()), ctrl());
    assert!(
        !is_mounted(&host, "settings-keymap-reset-all-dialog")
            && host.app().settings_dialog.is_open()
    );

    let nav = node_bounds(&host.tree(), "settings-nav-theme").unwrap();
    let (ax, ay) = (nav[0] + nav[2] * 0.5, nav[1] + nav[3] * 0.5);
    click(&mut host, "settings-keymap-reset-all");
    step_n(&mut host, 20);
    let step_click = |h: &mut Offscreen, x: f32, y: f32| {
        let rt = h.runtime();
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        let _ = h.step_virtual(1.0 / 60.0);
    };
    step_click(&mut host, ax, ay);
    let _ = host.step_virtual(0.02);
    assert!(has_key(&host, super::STACKED_CLOSING_SHIELD_KEY));
    step_click(&mut host, ax, ay);
    step_click(&mut host, 10.0, 10.0);
    assert!(
        host.app().settings_dialog.is_open() && host.app().settings_dialog.page == PageId::Keyboard
    );
    step_n(&mut host, 30);
    assert!(!has_key(&host, super::STACKED_CLOSING_SHIELD_KEY));
    step_click(&mut host, ax, ay);
    idle(&mut host);
    assert_eq!(host.app().settings_dialog.page, PageId::Appearance);

    focus_k(&mut host, "settings-nav-general");
    upd(&mut host, |a, tx| {
        let notice = crate::settings::PendingSaveNotice {
            title: "Settings can't be saved".into(),
            summary: "Temp".into(),
            message: "denied".into(),
        };
        assert!(super::deliver_save_notice(a, notice, |can| can, tx));
    });
    assert!(is_mounted(&host, strata_components::dialog::BACKDROP_KEY));
    let tree = host.tree();
    assert!(
        view::all(&tree, &|n| n["key"]
            .as_str()
            .is_some_and(|k| k.starts_with("settings-nav-")))
        .is_empty()
    );
    assert_eq!(
        host.runtime().presented_focus_key(),
        Some("settings-save-notice-primary")
    );
    esc(&mut host);
    assert!(
        !host.app().settings_dialog.notice.is_open()
            && host.runtime().presented_focus_key() == Some("settings-nav-general")
    );
}

#[test]
fn date_format_and_video_backend_sync_live_views() {
    let toml = "date_format = \"iso\"\nhardware_accelerated_video_previews = true\nvideo_preview_backend = \"vaapi\"\n";
    hosted_with(
        MODULE,
        "list",
        toml.into(),
        "date_format_and_video_backend_sync_live_views",
        run_live_sync,
    );
}

fn check_custom_date(host: &mut Offscreen) {
    click(host, "header-settings");
    click(host, "settings-choice-date-format-toggle");
    click(host, "settings-choice-date-format-opt-4");
    click(host, "settings-date-pattern");
    press(host, Key::Command('a'), ctrl());
    type_text(host, "%Y%");
    press(host, Key::Enter, Mods::default());
    assert_eq!(
        crate::shell::preferences(host.app()).custom_date_format,
        "%d.%m.%Y %H:%M"
    );
    assert!(node_disabled(&host.tree(), "settings-date-apply"));
    type_text(host, "m");
    assert_eq!(
        crate::shell::preferences(host.app()).custom_date_format,
        "%d.%m.%Y %H:%M"
    );
    click(host, "settings-date-apply");
    esc(host);
    assert!(host.run_until(PATIENCE, |h| {
        let current = cell_text(&h.tree(), "cell-modified");
        current
            .as_deref()
            .is_some_and(|s| s.len() == 6 && s.bytes().all(|b| b.is_ascii_digit()))
            && cell_text(&h.tree(), "preview-detail-1") == current
    }));
}

fn run_live_sync(mut host: Offscreen) {
    let folder = tempfile::tempdir().unwrap();
    std::fs::write(folder.path().join("note.txt"), "hello\n").unwrap();
    open(&mut host, LIST, folder.path());
    assert!(!host.app().list.is_relative_dates());
    assert!(host.run_until(PATIENCE, |h| {
        cell_text(&h.tree(), "cell-modified").is_some()
    }));

    press(&mut host, Key::Text(" ".into()), Mods::default());
    let iso = cell_text(&host.tree(), "cell-modified").unwrap();
    assert!(iso.contains('-'));

    click(&mut host, "header-settings");
    click(&mut host, "settings-choice-date-format-toggle");
    click(&mut host, "settings-choice-date-format-opt-0");
    esc(&mut host);
    assert!(host.run_until(PATIENCE, |h| {
        let cur = cell_text(&h.tree(), "cell-modified");
        cur.as_deref().is_some_and(|c| c != iso) && cell_text(&h.tree(), "preview-detail-1") == cur
    }));
    assert!(host.app().list.is_relative_dates());
    check_custom_date(&mut host);

    click(&mut host, "header-settings");
    let _ = reveal_and_center(&mut host, "settings-switch-video");
    let tree = host.tree();
    let sw = view::all(&tree, &|n| n["key"] == "settings-switch-video");
    if !sw.first().is_some_and(|n| has_state(n, "checked")) {
        assert_eq!(
            host.app().preview.media_backend(),
            MediaPreviewBackend::Software
        );
        return;
    }
    assert_eq!(
        host.app().preview.media_backend(),
        MediaPreviewBackend::VaApi
    );
    click(&mut host, "settings-choice-video-backend-toggle");
    click(&mut host, "settings-choice-video-backend-opt-2");
    assert_eq!(
        host.app().preview.media_backend(),
        MediaPreviewBackend::Vulkan
    );
    click(&mut host, "settings-switch-video");
    assert_eq!(
        host.app().preview.media_backend(),
        MediaPreviewBackend::Software
    );
}

htest!(
    appearance_transparency_scrollbar_and_font_weight_controls_update_look_focus_and_persist,
    run_appearance_controls
);
fn run_appearance_controls(mut host: Offscreen) {
    click(&mut host, "header-settings");
    type_number(
        &mut host,
        "settings-touchpad-scroll-speed-field",
        "480",
        Key::Enter,
    );
    idle(&mut host);
    let multiplier = host.runtime_ref().trackpad_scroll_multiplier();
    assert!((multiplier - 4.8).abs() < f32::EPSILON);

    type_number(&mut host, "settings-columns-width", "420", Key::Enter);
    assert_eq!(
        shell::preferences(host.app()).browser_column_width,
        Some(420)
    );

    click(&mut host, "settings-columns-width-ratio");
    press(&mut host, Key::Text("a".into()), ctrl());
    type_text(&mut host, "0, -1");
    press(&mut host, Key::Enter, Mods::default());
    assert!(
        is_mounted(&host, "settings-columns-width-ratio-error"),
        "invalid ratio shows inline validation message"
    );
    assert!(
        shell::preferences(host.app())
            .columns_width_ratio
            .is_default()
    );
    press(&mut host, Key::Text("a".into()), ctrl());
    type_text(&mut host, "0.5,1,2");
    press(&mut host, Key::Enter, Mods::default());
    assert!(!is_mounted(&host, "settings-columns-width-ratio-error"));
    assert_eq!(
        shell::preferences(host.app())
            .columns_width_ratio
            .as_slice(),
        &[0.5, 1.0, 2.0]
    );
    click(&mut host, "settings-nav-theme");
    let subs = [
        "settings-background-transparency",
        "settings-raised-transparency",
        "settings-switch-frosted-glass",
        "settings-unfocused-transparency",
    ];
    let _ = reveal_and_center(&mut host, "settings-switch-transparency");
    assert!(subs.iter().all(|k| node_disabled(&host.tree(), k)));

    click(&mut host, "settings-switch-transparency");
    assert!(
        host.app().look.transparency.enabled
            && shell::requested_window_backdrop(host.app()) == rune::WindowBackdrop::None
    );
    host.runtime()
        .set_window_backdrop_supported(rune::WindowBackdrop::Blur, true);
    idle(&mut host);
    assert!(
        shell::requested_window_backdrop(host.app()) == rune::WindowBackdrop::Blur
            && subs.iter().all(|k| !node_disabled(&host.tree(), k))
    );

    let orig = shell::transparency(host.app()).background_transparency;
    for (val, commit, want) in [("999", Key::Enter, orig), ("30", Key::Tab, 30)] {
        type_number(
            &mut host,
            "settings-background-transparency-field",
            val,
            commit,
        );
        assert_eq!(
            shell::transparency(host.app()).background_transparency,
            want
        );
    }

    type_number(
        &mut host,
        "settings-unfocused-transparency-field",
        "1.5",
        Key::Enter,
    );
    for (active, alpha) in [(false, 0.55_f32), (true, 0.70)] {
        host.runtime().window_focus(active);
        idle(&mut host);
        assert!((host.app().look.kit.c.bg_base.a - alpha).abs() < 1e-4);
    }

    type_number(
        &mut host,
        "settings-scrollbar-hover-width-field",
        "14",
        Key::Tab,
    );
    assert_eq!(
        strata_kit::slots::scroll::hover_width(&host.app().look),
        Some(14.0)
    );
    click(&mut host, "settings-switch-scrollbar-expand-on-hover");
    assert!(
        strata_kit::slots::scroll::hover_width(&host.app().look).is_none()
            && node_disabled(&host.tree(), "settings-scrollbar-hover-width")
    );

    let regular = host.app().look.kit.ty.ui.weight;
    click(&mut host, "settings-choice-font-weight-toggle");
    click(&mut host, "settings-choice-font-weight-opt-4");
    assert_eq!(host.app().look.kit.ty.ui.weight, regular + 300.0);

    click(&mut host, "settings-choice-file-icon-colors-toggle");
    click(&mut host, "settings-choice-file-icon-colors-opt-2");
    assert!(host.app().look.category_icons && host.app().look.icons.name == "lucide");

    strata_core::storage::writer::flush_at_exit();
    let raw = std::fs::read_to_string(strata_desktop::settings::settings_path()).unwrap();
    let p = strata_desktop::settings::parse_preferences(&raw).unwrap();
    assert!(!p.scrollbar_expand_on_hover && p.scrollbar_hover_width.get() == 14);
    assert_eq!(p.touchpad_scroll_speed.percent(), 480);
    assert_eq!(p.browser_column_width, Some(420));
    assert_eq!(p.columns_width_ratio.as_slice(), &[0.5, 1.0, 2.0]);
    assert_eq!(
        p.interface_font_weight,
        strata_desktop::settings::FontWeight::BOLD
    );
    assert_eq!(
        p.file_icon_colors,
        strata_desktop::settings::FileIconColors::Category
    );
}

#[test]
fn language_restart_now_respects_sibling_close_guard_and_closes_all_windows() {
    let path = format!(
        "{MODULE}::language_restart_now_respects_sibling_close_guard_and_closes_all_windows"
    );
    in_own_process(&path, &[], run_language_restart);
}
fn run_language_restart() {
    let folder = fixture();
    let ui = UiThread::claim().unwrap();
    let mut first = Offscreen::new(ui, startup::load_settings());
    let mut second = Offscreen::new(ui, shell::share_settings(first.app()));
    for h in [&mut first, &mut second] {
        h.app().open(Location::local(folder.path()));
        assert!(h.run_until(PATIENCE, |h| {
            h.app()
                .browser()
                .with_column_entries(0, |e| e.iter().any(|x| x.display_name == "todo.txt"))
                .unwrap_or(false)
        }));
    }
    let spawns = Arc::new(AtomicUsize::new(0));
    let hs = Arc::clone(&spawns);
    first.app_mut().settings_dialog.restart_hook = Some(Rc::new(move || {
        hs.fetch_add(1, Ordering::SeqCst);
        true
    }));

    click(&mut first, "header-settings");
    upd(&mut first, |a, _| {
        shell::saved(a).change(|s| s.language = Language::French)
    });
    assert!(shell::language_restart_required(first.app()));

    second
        .runtime()
        .update(|a, _| held::busy(&a.browser, "todo.txt"));
    click(&mut first, "settings-language-restart");
    assert!(
        spawns.load(Ordering::SeqCst) == 0
            && !shell::close_requested(first.app())
            && error_dialog::shown_details(first.app()).is_some()
    );

    esc(&mut first);
    drop(second);
    let mut sibling = Offscreen::new(ui, shell::share_settings(first.app()));
    sibling.app().open(Location::local(folder.path()));
    assert!(sibling.run_until(PATIENCE, |h| h.app().sidebar.is_started()));

    click(&mut first, "settings-language-restart");
    assert!(spawns.load(Ordering::SeqCst) == 1 && shell::close_requested(first.app()));
    assert!(sibling.run_until(PATIENCE, |h| shell::close_requested(h.app())));
}

#[test]
fn settings_and_reduced_motion_dialogs_open_at_full_opacity() {
    hosted_with(
        MODULE,
        "list",
        "reduce_motion = false\n".into(),
        "settings_and_reduced_motion_dialogs_open_at_full_opacity",
        run_instant_open_opacity,
    );
}
fn assert_full_opacity(host: &Offscreen, keys: &[&str], context: &str) {
    let elements = host.elements();
    for &key in keys {
        let el = elements
            .iter()
            .find(|e| !e.exiting && e.key.as_deref() == Some(key))
            .unwrap_or_else(|| panic!("{context}: missing mounted element {key}"));
        assert!(
            el.opacity >= 0.999,
            "{context}: {key} opacity was {} instead of 1.0",
            el.opacity
        );
    }
}
fn run_instant_open_opacity(mut host: Offscreen) {
    let settings_keys = [
        strata_components::dialog::BACKDROP_KEY,
        "settings-layer",
        "settings-dialog",
        "settings-body",
        "settings-nav-general",
    ];
    host.runtime().set_system_reduced_motion(false);
    idle(&mut host);
    assert!(host.app().look.animations);

    let ctrl_comma_ev = || KeyEvent {
        key: Key::Text(",".into()),
        mods: Mods {
            ctrl: true,
            ..Mods::default()
        },
    };
    for pass in [1u8, 2] {
        send_key(&mut host, ctrl_comma_ev());
        let _ = host.step_virtual(1.0 / 60.0);
        assert_full_opacity(&host, &settings_keys, &format!("settings open pass {pass}"));

        send_key(&mut host, KeyEvent::from(Key::Escape));
        let _ = host.step_virtual(1.0 / 60.0);
        assert!(
            !host.app().settings_dialog.is_open()
                && host
                    .elements()
                    .iter()
                    .all(|e| e.key.as_deref() != Some("settings-dialog"))
        );
    }

    host.runtime().set_system_reduced_motion(true);
    idle(&mut host);
    assert!(!host.app().look.animations);
    send_key(&mut host, KeyEvent::from(Key::Function(1)));
    let _ = host.step_virtual(1.0 / 60.0);
    assert_full_opacity(
        &host,
        &[
            strata_components::dialog::BACKDROP_KEY,
            "shortcuts-layer",
            "shortcuts-dialog",
        ],
        "shortcuts dialog under reduced motion",
    );
    send_key(&mut host, KeyEvent::from(Key::Escape));
    let _ = host.step_virtual(1.0 / 60.0);
    assert!(
        host.elements()
            .iter()
            .all(|e| e.key.as_deref() != Some("shortcuts-dialog"))
    );
}
