// SPDX-License-Identifier: MIT

use std::path::{Path, PathBuf};

use rune::{Key, Mods, Tx};
use serde_json::Value;
use strata_components::{
    contract::dnd::DropHover,
    sidebar::{DropSite, ItemId, PinVerdict, Section, Step},
};
use strata_core::model::Location;
use strata_desktop::services::{BuildKind, InstallRequest, ReleaseMetadata, UpdateMethod};
use strata_fs::adapters::bookmarks;

use crate::{
    App,
    host::offscreen::Offscreen,
    settings_dialog::AvailableUpdate,
    test_support::{
        PATIENCE, fixture, hosted, hosted_after,
        view::{all, idle, press, text},
    },
};

const MODULE: &str = "sidebar::tests";
const TOGGLE: &str = "header-sidebar-toggle";

pub(crate) fn home() -> PathBuf {
    PathBuf::from(std::env::var_os("HOME").expect("HOME"))
}
pub(crate) fn bm_file() -> PathBuf {
    bookmarks::pinned_places_path()
}
pub(crate) fn pin_line(path: &Path, name: &str) -> String {
    format!("file://{} {name}\n", path.display())
}
pub(crate) fn seed_pins(pins: &str) {
    let f = bm_file();
    std::fs::create_dir_all(f.parent().unwrap()).unwrap();
    std::fs::write(f, pins).unwrap();
}
pub(crate) fn keyed<'a>(tree: &'a Value, key: &str) -> Option<&'a Value> {
    all(tree, &|n| n["key"] == key).into_iter().next()
}
pub(crate) fn wait_key(host: &mut Offscreen, key: &str) -> Value {
    assert!(
        host.run_until(PATIENCE, |h| keyed(&h.tree(), key).is_some()),
        "missing `{key}`"
    );
    keyed(&host.tree(), key).unwrap().clone()
}
/// The names of the open sidebar menu's rows, an open submenu's included.
pub(crate) fn menu_names(host: &Offscreen) -> Vec<String> {
    all(&host.tree(), &|n| {
        text(n, "role").starts_with("menu-item") && text(n, "key").starts_with("sidebar-menu")
    })
    .iter()
    .map(|r| text(r, "name"))
    .collect()
}
pub(crate) fn focused(tree: &Value) -> Option<String> {
    all(tree, &|n| {
        n["states"]
            .as_array()
            .is_some_and(|s| s.iter().any(|st| st == "focused"))
    })
    .first()
    .map(|n| text(n, "key"))
}
pub(crate) fn bounds_of(host: &mut Offscreen, key: &str) -> [f32; 4] {
    host.runtime()
        .elements()
        .iter()
        .find(|e| !e.exiting && e.key.as_deref() == Some(key))
        .unwrap()
        .visible
}
pub(crate) fn click_key(host: &mut Offscreen, key: &str, secondary: bool) {
    let [x, y, w, h] = bounds_of(host, key);
    let (cx, cy) = (x + w / 2.0, y + h / 2.0);
    let rt = host.runtime();
    rt.pointer_move(cx, cy);
    if secondary {
        rt.secondary_down(cx, cy);
        rt.secondary_up(cx, cy);
    } else {
        rt.pointer_down(cx, cy);
        rt.pointer_up(cx, cy);
    }
    idle(host);
}
pub(crate) fn open_local(host: &mut Offscreen, path: &Path) {
    let loc = Location::local(path);
    host.app().open(loc.clone());
    wait(host, |h| {
        let b = h.app().browser();
        b.pending_navigation_generation().is_none()
            && b.active_location() == Some(loc.clone())
            && b.column_entry_counts(0).is_some()
    });
    idle(host);
}
pub(crate) fn hide_all_places(app: &mut App) {
    crate::shell::saved(app).change(|s| {
        (
            s.sidebar_show_home,
            s.sidebar_show_trash,
            s.sidebar_show_network,
            s.sidebar_show_recent,
        ) = (false, false, false, false);
        (
            s.sidebar_show_desktop,
            s.sidebar_show_documents,
            s.sidebar_show_downloads,
        ) = (false, false, false);
        (
            s.sidebar_show_music,
            s.sidebar_show_pictures,
            s.sidebar_show_videos,
        ) = (false, false, false);
    });
    super::relist_if_started(app);
}
pub(crate) fn new_chooser(
    ui: crate::startup::UiThread,
    settings: crate::settings::Saved,
    dir: &Path,
    size: (f32, f32),
    on_done: Box<dyn FnOnce(Result<crate::portal::SelectedResult, crate::portal::PortalError>)>,
) -> Offscreen {
    let req = crate::portal::ChooserRequest {
        token: "t".into(),
        title: "Open".into(),
        accept_label: "Open".into(),
        modal: true,
        parent: None,
        parent_size_hint: None,
        initial_directory: dir.to_path_buf(),
        kind: crate::portal::ChooserKind::Open {
            multiple: false,
            directory: false,
        },
        filters: vec![],
        current_filter: None,
        choices: vec![],
    };
    let app = App::new_chooser(
        &ui,
        settings,
        (
            req,
            crate::chooser::source::ChooserFileSource::new(None),
            None,
            on_done,
        ),
    );
    let mut host = Offscreen::from_app(ui, app, size);
    open_local(&mut host, dir);
    host
}

pub(crate) fn act<T>(h: &mut Offscreen, f: impl FnOnce(&mut App, &mut Tx) -> T) -> T {
    let mut out = None;
    h.runtime().update(|a, tx| out = Some(f(a, tx)));
    idle(h);
    out.unwrap()
}
fn wait(h: &mut Offscreen, f: impl Fn(&Offscreen) -> bool) {
    assert!(h.run_until(PATIENCE, f));
}
fn key(h: &mut Offscreen, k: Key) {
    press(h, k, Mods::default());
}
fn settings_file() -> PathBuf {
    strata_core::storage::config_directory().join("settings.toml")
}
fn saved_table() -> toml::Table {
    toml::from_str(&std::fs::read_to_string(settings_file()).unwrap_or_default())
        .unwrap_or_default()
}
fn ctrl() -> Mods {
    Mods {
        ctrl: true,
        ..Mods::default()
    }
}
pub(crate) fn drag(h: &mut Offscreen, from: (f32, f32), to: (f32, f32), release: bool) {
    h.runtime().pointer_move(from.0, from.1);
    h.turn();
    h.runtime().pointer_down(from.0, from.1);
    h.turn();
    for s in 1..=10 {
        let k = s as f32 / 10.0;
        h.runtime()
            .pointer_move(from.0 + (to.0 - from.0) * k, from.1 + (to.1 - from.1) * k);
        h.turn();
    }
    if release {
        h.runtime().pointer_up(to.0, to.1);
        h.turn();
    }
    idle(h);
}
fn press_until(h: &mut Offscreen, k: Key, wanted: &str, times: usize) -> bool {
    for _ in 0..times {
        if focused(&h.tree()).as_deref() == Some(wanted) {
            return true;
        }
        key(h, k.clone());
        h.run_until(PATIENCE, |h| focused(&h.tree()).is_some());
        idle(h);
    }
    focused(&h.tree()).as_deref() == Some(wanted)
}
fn write_bm(content: String) {
    glib::MainContext::default().spawn_local(async move {
        bookmarks::update(move |_| Some(content.clone().into_bytes()))
            .await
            .unwrap();
    });
}
fn pin_lines(names: &[&str]) -> String {
    names.iter().map(|n| pin_line(&home().join(n), n)).collect()
}

#[test]
fn keyboard_nav_width_toggle_places_reorder_sibling_hide_and_drops() {
    hosted(
        MODULE,
        "keyboard_nav_width_toggle_places_reorder_sibling_hide_and_drops",
        run_nav_places_and_drops,
    );
}
fn run_nav_places_and_drops(mut host: Offscreen) {
    let folder = fixture();
    let root = folder.path();
    open_local(&mut host, root);
    wait_key(&mut host, "sidebar-place-network");
    let view = crate::shell::view_focus(host.app()).unwrap();

    key(&mut host, Key::Down);
    key(&mut host, Key::Left);
    assert_eq!(focused(&host.tree()).as_deref(), Some("sidebar-place-home"));
    press(
        &mut host,
        Key::Up,
        Mods {
            logo: true,
            ..Mods::default()
        },
    );
    assert_eq!(focused(&host.tree()).as_deref(), Some(TOGGLE));
    let last = crate::shell::header_last(host.app());
    assert!(press_until(&mut host, Key::Right, &last, 16));
    key(&mut host, Key::Down);
    assert_eq!(focused(&host.tree()).as_deref(), Some("sidebar-place-home"));
    key(&mut host, Key::Text("l".into()));
    assert_eq!(focused(&host.tree()).as_deref(), Some(view));

    let saved_w = || {
        let t = saved_table();
        let b = |k, d| t.get(k).and_then(toml::Value::as_bool).unwrap_or(d);
        (b("sidebar_expanded", true), b("sidebar_compact", false))
    };
    click_key(&mut host, TOGGLE, false);
    wait(&mut host, |h| {
        saved_w() == (true, true) && h.app().sidebar.state.width.shown() == Step::Rail
    });
    act(&mut host, |_, tx| tx.focus("sidebar-place-home", true));
    press(&mut host, Key::Command('b'), ctrl());
    wait(&mut host, |h| {
        saved_w() == (false, true)
            && h.app().sidebar.state.width.shown() == Step::Hidden
            && focused(&h.tree()).as_deref() == Some(view)
    });
    click_key(&mut host, TOGGLE, false);
    wait(&mut host, |_| saved_w() == (true, false));

    press(&mut host, Key::Text("\\".into()), ctrl());
    for (d, vk) in [("1", crate::columns::VIEW), ("3", crate::list::VIEW)] {
        press(&mut host, Key::Text(d.into()), ctrl());
        wait(&mut host, |h| crate::shell::view_focus(h.app()) == Some(vk));
        act(&mut host, move |_, tx| tx.focus(vk, true));
        key(&mut host, Key::Home);
        key(&mut host, Key::Left);
        assert_eq!(focused(&host.tree()).as_deref(), Some(vk));
    }
    press(&mut host, Key::Text("\\".into()), ctrl());
    press(&mut host, Key::Text("1".into()), ctrl());
    wait(&mut host, |h| {
        crate::shell::view_focus(h.app()) == Some(crate::columns::VIEW)
    });
    key(&mut host, Key::Left);
    assert_eq!(focused(&host.tree()).as_deref(), Some("sidebar-place-home"));

    click_key(&mut host, "sidebar-place-home", true);
    let mut sibling = crate::shell::share_settings(host.app());
    sibling.change(|s| s.sidebar_expanded = false);
    wait(&mut host, |h| {
        h.app().sidebar.state.width.shown() == Step::Hidden && !h.app().sidebar.menu.is_open()
    });
    idle(&mut host);
    sibling.change(|s| s.sidebar_expanded = true);
    wait(&mut host, |h| {
        h.app().sidebar.state.width.shown() == Step::Full
    });
    idle(&mut host);
    click_key(&mut host, "sidebar-place-home", true);
    click_key(&mut host, "sidebar-menu-item-unpin", false);
    wait(&mut host, |h| {
        h.app().sidebar.current.is_none()
            && keyed(&h.tree(), "sidebar-place-home").is_none()
            && std::fs::read_to_string(settings_file())
                .is_ok_and(|s| s.contains("sidebar_show_home = false"))
    });
    idle(&mut host);

    assert!(keyed(&host.tree(), "sidebar-heading-pinned").is_none());
    let entry_mid = |h: &mut Offscreen, name: &str| {
        let [x, y, w, hh] = h
            .runtime()
            .elements()
            .iter()
            .find(|e| !e.exiting && e.text.as_deref() == Some(name))
            .unwrap()
            .visible;
        (x + w.min(24.0) / 2.0, y + hh / 2.0)
    };
    let [px, py, pw, ph] = bounds_of(&mut host, "sidebar-places");
    let blank = (px + pw / 2.0, py + ph + 80.0);

    let file_pt = entry_mid(&mut host, "todo.txt");
    drag(&mut host, file_pt, blank, false);
    assert_eq!(
        host.app().sidebar.drop_over(),
        Some(&(DropSite::Gap(Section::Pinned, 0), DropHover::Rejecting)),
    );
    assert_eq!(host.app().sidebar.state.gap_verdict(), PinVerdict::Refused);
    host.runtime().pointer_up(blank.0, blank.1);
    idle(&mut host);
    assert!(crate::sidebar::visible_pins(host.app()).is_empty() && root.join("todo.txt").exists());

    let usb_root = home().join("media-usb");
    std::fs::create_dir_all(&usb_root).unwrap();
    let usb_seed = usb_root.clone();
    act(&mut host, move |app, _| {
        let info = super::devices::DeviceMenuInfo {
            id: "usb".into(),
            root: Some(Location::local(&usb_seed)),
            lock: None,
            release: None,
            can_mount: false,
            can_format: false,
            can_label: false,
            can_hide: false,
            has_properties: true,
            network: false,
            can_disconnect: false,
            pending: false,
        };
        super::devices::seed_menu_devices_for_test(app, vec![("USB", info)]);
    });
    let dpt = entry_mid(&mut host, "documents");
    drag(&mut host, dpt, (px + pw / 2.0, py + ph + 20.0), false);
    let [dx, dy, dw, dh] = bounds_of(&mut host, "sidebar-device-usb");
    host.runtime().pointer_move(dx + dw / 2.0, dy + dh / 2.0);
    idle(&mut host);
    assert_eq!(
        host.app().sidebar.drop_over(),
        Some(&(
            DropSite::Item(ItemId::Device("usb".into())),
            DropHover::Accepting
        ))
    );
    host.runtime().pointer_up(dx + dw / 2.0, dy + dh / 2.0);
    idle(&mut host);
    wait(&mut host, |_| usb_root.join("documents").is_dir());
    assert!(crate::sidebar::visible_pins(host.app()).is_empty());
}

#[test]
fn persisted_collapsed_rail_french_headings_update_notice_and_header_return() {
    hosted_after(
        MODULE,
        "persisted_collapsed_rail_french_headings_update_notice_and_header_return",
        || {
            std::fs::create_dir_all(home().join("work")).unwrap();
            let f = settings_file();
            std::fs::create_dir_all(f.parent().unwrap()).unwrap();
            let cfg = "mode = \"theme\"\ntheme = \"azure-glow\"\nlanguage = \"fr\"\nsidebar_pinned_collapsed = true\nsidebar_compact = true\n";
            std::fs::write(f, cfg).unwrap();
            seed_pins(&format!(
                "{}{}",
                pin_line(&home(), "Home again"),
                pin_line(&home().join("work"), "Work")
            ));
        },
        run_collapsed_rail_and_header_return,
    );
}
fn run_collapsed_rail_and_header_return(mut host: Offscreen) {
    let work_key = super::pin_key(&Location::local(home().join("work")));
    let heading = wait_key(&mut host, "sidebar-heading-pinned");
    assert!(
        host.app().sidebar.state.pinned_collapsed
            && host.app().sidebar.state.width.chosen() == Step::Rail
    );
    assert_eq!(
        text(&heading, "name"),
        rust_i18n::t!("PINNED", locale = "fr")
    );
    assert_eq!(
        text(&heading, "description"),
        rust_i18n::t!("counts.items.one", locale = "fr", count = 1)
    );
    assert_eq!(
        text(keyed(&host.tree(), "sidebar-list").unwrap(), "name"),
        ""
    );

    super::update_notice::seed_for_test(Some(AvailableUpdate {
        release: ReleaseMetadata {
            version: "9.0.0".into(),
            url: "https://example.test".into(),
            notes: String::new(),
            note_blocks: Vec::new(),
            kind: BuildKind::Stable,
            tag: "v9.0.0".into(),
            published_at: None,
            commit: None,
        },
        install: InstallRequest {
            tag: "v9.0.0".into(),
            asset_name: "a.tar.gz".into(),
            advertised_url: "https://ex/a".into(),
        },
        method: UpdateMethod::InPlace,
    }));
    idle(&mut host);
    assert!(keyed(&host.tree(), super::update_notice::KEY).is_some());
    super::update_notice::seed_for_test(None);

    open_local(&mut host, &home().join("work"));
    let ek = work_key.clone();
    act(&mut host, move |app, _| app.sidebar.header_entry = Some(ek));
    for back in [work_key.as_str(), "sidebar-place-home"] {
        assert!(press_until(&mut host, Key::Tab, TOGGLE, 8));
        key(&mut host, Key::Down);
        wait(&mut host, |h| focused(&h.tree()).as_deref() == Some(back));
    }
    click_key(&mut host, "sidebar-heading-pinned", false);
    wait(&mut host, |_| {
        std::fs::read_to_string(settings_file())
            .is_ok_and(|s| s.contains("sidebar_pinned_collapsed = false"))
    });
}

#[test]
fn pins_stable_focus_across_drag_and_external_reorder() {
    hosted_after(
        MODULE,
        "pins_stable_focus_across_drag_and_external_reorder",
        || {
            for n in ["documents", "archive", "projects"] {
                std::fs::create_dir_all(home().join(n)).unwrap();
            }
            seed_pins(&pin_lines(&["documents", "archive", "projects"]));
        },
        run_pins_reorder,
    );
}
fn run_pins_reorder(mut host: Offscreen) {
    let key_of = |n: &str| super::pin_key(&Location::local(home().join(n)));
    let (dk, ak) = (key_of("documents"), key_of("archive"));
    let names = |h: &Offscreen| {
        h.app()
            .sidebar
            .listed
            .pins
            .iter()
            .map(|p| p.label.clone())
            .collect::<Vec<_>>()
    };

    open_local(&mut host, &home().join("documents"));
    wait_key(&mut host, &dk);
    key(&mut host, Key::Down);
    key(&mut host, Key::Left);
    assert_eq!(focused(&host.tree()).as_deref(), Some(dk.as_str()));

    let [sx, sy, sw, sh] = bounds_of(&mut host, &ak);
    let [_, ty, _, th] = bounds_of(&mut host, &dk);
    drag(
        &mut host,
        (sx + sw / 2.0, sy + sh / 2.0),
        (sx + sw / 2.0, ty + th * 0.1),
        true,
    );
    wait(&mut host, |h| {
        names(h) == ["archive", "documents", "projects"]
    });
    assert_eq!(focused(&host.tree()).as_deref(), Some(ak.as_str()));

    write_bm(pin_lines(&["projects", "documents", "archive"]));
    wait(&mut host, |h| {
        names(h) == ["projects", "documents", "archive"]
    });
    assert_eq!(focused(&host.tree()).as_deref(), Some(ak.as_str()));
}

fn press_heading(host: &mut Offscreen, key: &str) {
    let bounds = keyed(&host.tree(), key).expect("the heading")["bounds"].clone();
    let side = |index: usize| bounds[index].as_f64().expect("a bound") as f32;
    let at = (side(0) + side(2) / 2.0, side(1) + side(3) / 2.0);
    host.runtime().pointer_move(at.0, at.1);
    host.runtime().pointer_down(at.0, at.1);
    host.runtime().pointer_up(at.0, at.1);
    host.step_virtual(0.0);
}

#[test]
fn a_section_closes_and_opens_at_once() {
    hosted_after(
        MODULE,
        "a_section_closes_and_opens_at_once",
        || {
            std::fs::create_dir_all(home().join("work")).unwrap();
            seed_pins(&pin_line(&home().join("work"), "Work"));
        },
        |mut host| {
            let pin = super::pin_key(&Location::local(home().join("work")));
            wait_key(&mut host, &pin);
            for collapsed in [true, false] {
                press_heading(&mut host, "sidebar-heading-pinned");
                assert_eq!(host.app().sidebar.state.pinned_collapsed, collapsed);
                let leaving: Vec<_> = host
                    .runtime_ref()
                    .elements()
                    .into_iter()
                    .filter(|element| element.exiting)
                    .filter_map(|element| element.key.clone())
                    .collect();
                assert!(leaving.is_empty(), "still leaving: {leaving:?}");
                assert_eq!(keyed(&host.tree(), &pin).is_some(), !collapsed);
            }
        },
    );
}
