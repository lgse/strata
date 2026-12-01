// SPDX-License-Identifier: MIT

use std::{
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
};

use rune::{Key, Mods, Tx};
use serde_json::Value;
use strata_components::{
    contract::dnd::DropHover,
    sidebar::{DropSite, ItemId, PinVerdict, Step},
};
use strata_core::model::Location;
use strata_desktop::services::{BuildKind, InstallRequest, ReleaseMetadata, UpdateMethod};
use strata_fs::adapters::bookmarks;

use crate::{
    App,
    host::offscreen::Offscreen,
    test_support::{
        PATIENCE, fixture, folder_of, hosted, hosted_after,
        view::{all, browser_holds, idle, press, shift, text},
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
        .unwrap_or_else(|| panic!("missing `{key}`"))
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
    host.app().open(Location::local(path));
    assert!(host.run_until(PATIENCE, |h| {
        h.app().browser().active_location() == Some(Location::local(path))
            && h.app().browser().column_entry_counts(0).is_some()
    }));
    idle(host);
}
pub(crate) fn hide_all_places(app: &mut App) {
    crate::shell::saved(app).change(|s| {
        s.sidebar_show_home = false;
        s.sidebar_show_trash = false;
        s.sidebar_show_network = false;
        s.sidebar_show_recent = false;
        s.sidebar_show_desktop = false;
        s.sidebar_show_documents = false;
        s.sidebar_show_downloads = false;
        s.sidebar_show_music = false;
        s.sidebar_show_pictures = false;
        s.sidebar_show_videos = false;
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

fn act<T>(host: &mut Offscreen, f: impl FnOnce(&mut App, &mut Tx) -> T) -> T {
    let mut out = None;
    host.runtime().update(|a, tx| out = Some(f(a, tx)));
    idle(host);
    out.unwrap()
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
fn drag(host: &mut Offscreen, from: (f32, f32), to: (f32, f32), release: bool) {
    host.runtime().pointer_move(from.0, from.1);
    host.turn();
    host.runtime().pointer_down(from.0, from.1);
    host.turn();
    for s in 1..=10 {
        let k = s as f32 / 10.0;
        host.runtime()
            .pointer_move(from.0 + (to.0 - from.0) * k, from.1 + (to.1 - from.1) * k);
        host.turn();
    }
    if release {
        host.runtime().pointer_up(to.0, to.1);
        host.turn();
    }
    idle(host);
}
fn press_until(host: &mut Offscreen, key: Key, wanted: &str, times: usize) -> bool {
    for _ in 0..times {
        if focused(&host.tree()).as_deref() == Some(wanted) {
            return true;
        }
        press(host, key.clone(), Mods::default());
        host.run_until(PATIENCE, |h| focused(&h.tree()).is_some());
        idle(host);
    }
    focused(&host.tree()).as_deref() == Some(wanted)
}
fn write_bm(content: String) {
    glib::MainContext::default().spawn_local(async move {
        bookmarks::update(move |_| Some(content.clone().into_bytes()))
            .await
            .unwrap();
    });
}

#[test]
fn places_menu_model_drag_reorder_activation_and_sibling_hide() {
    use super::{
        menu::{self, EMPTY_TRASH, OPEN_IN_TAB, PROPERTIES, UNPIN},
        places::{Navigation, Row},
        trash::Contents,
    };
    let trash = Row {
        item: ItemId::Place("trash".into()),
        location: Location::uri("trash:///"),
        navigation: Navigation::Direct,
    };
    assert_eq!(
        menu::rows(&trash, Contents::Unknown, true),
        vec![vec![UNPIN, PROPERTIES]]
    );
    assert_eq!(
        menu::rows(&trash, Contents::NonEmpty, false),
        vec![
            vec![OPEN_IN_TAB],
            vec![UNPIN, PROPERTIES],
            vec![EMPTY_TRASH]
        ]
    );
    assert!(menu::model(&trash, Contents::NonEmpty, false).sections[2].items[0].danger);

    hosted_after(
        MODULE,
        "places_menu_model_drag_reorder_activation_and_sibling_hide",
        || {
            std::fs::write(home().join("a.txt"), "a").unwrap();
            let trash = strata_core::storage::config_directory().join("seeded-trash");
            std::fs::create_dir_all(&trash).unwrap();
            std::fs::write(trash.join("old.txt"), "old").unwrap();
            crate::trash::empty::use_test_root(&trash);
        },
        |mut host| {
            wait_key(&mut host, "sidebar-place-network");
            let [x, y, w, h] = bounds_of(&mut host, "sidebar-place-home");
            let mid = (x + w / 2.0, y + h / 2.0);
            // Press held across relist opens nothing; drag below Trash persists reordered places.
            host.runtime().pointer_move(mid.0, mid.1);
            host.runtime().pointer_down(mid.0, mid.1);
            host.turn();
            act(&mut host, |a, tx| super::relist(a, Some(tx)));
            host.runtime().pointer_up(mid.0, mid.1);
            idle(&mut host);
            assert_eq!(host.app().browser().active_location(), None);

            let [_, ty, _, th] = bounds_of(&mut host, "sidebar-place-trash");
            drag(&mut host, mid, (mid.0, ty + th + 1.0), true);
            assert!(host.run_until(PATIENCE, |_| {
                saved_table()
                    .get("sidebar_order")
                    .and_then(toml::Value::as_array)
                    .is_some_and(|a| {
                        a.iter()
                            .filter_map(toml::Value::as_str)
                            .take(3)
                            .eq(["trash", "home", "network"])
                    })
            }));

            // Pointer click leaves selection empty; keyboard Enter selects first entry.
            let folder = fixture();
            open_local(&mut host, folder.path());
            click_key(&mut host, "sidebar-place-home", false);
            assert!(
                host.run_until(PATIENCE, |h| h.app().browser().active_location()
                    == Some(Location::local(home())))
            );
            assert!(browser_holds(&host).0.is_empty());

            open_local(&mut host, folder.path());
            for k in [Key::Down, Key::Left, Key::Down, Key::Enter] {
                press(&mut host, k, Mods::default());
            }
            assert!(host.run_until(PATIENCE, |h| browser_holds(h).0 == ["a.txt"]));

            // Connect dialog Escape restores focus; sibling hide closes menu; Unpin clears current.
            click_key(&mut host, "sidebar-place-network", true);
            click_key(&mut host, "sidebar-menu-item-connect-to-server", false);
            press(&mut host, Key::Escape, Mods::default());
            assert_eq!(
                focused(&host.tree()).as_deref(),
                Some("sidebar-place-network")
            );

            click_key(&mut host, "sidebar-place-home", true);
            let mut sibling = crate::shell::share_settings(host.app());
            sibling.change(|s| s.sidebar_expanded = false);
            assert!(
                host.run_until(PATIENCE, |h| h.app().sidebar.state.width.shown()
                    == Step::Hidden
                    && !h.app().sidebar.menu.is_open())
            );
            sibling.change(|s| s.sidebar_expanded = true);
            assert!(
                host.run_until(PATIENCE, |h| h.app().sidebar.state.width.shown()
                    == Step::Full)
            );
            click_key(&mut host, "sidebar-place-home", true);
            click_key(&mut host, "sidebar-menu-item-unpin", false);
            assert!(host.run_until(PATIENCE, |h| {
                h.app().sidebar.current.is_none()
                    && keyed(&h.tree(), "sidebar-place-home").is_none()
                    && std::fs::read_to_string(settings_file())
                        .is_ok_and(|s| s.contains("sidebar_show_home = false"))
            }));
        },
    );
}

#[test]
fn keyboard_navigation_header_roundtrip_width_toggle_and_scoped_arrows() {
    hosted(
        MODULE,
        "keyboard_navigation_header_roundtrip_width_toggle_and_scoped_arrows",
        |mut host| {
            let folder = folder_of(&["a.txt", "b.txt"]);
            open_local(&mut host, folder.path());
            wait_key(&mut host, "sidebar-place-trash");
            let view = crate::shell::view_focus(host.app()).unwrap();
            let logo = Mods {
                logo: true,
                ..Mods::default()
            };

            press(&mut host, Key::Down, Mods::default());
            press(&mut host, Key::Left, Mods::default());
            assert_eq!(focused(&host.tree()).as_deref(), Some("sidebar-place-home"));
            press(&mut host, Key::Text("j".into()), Mods::default());
            assert_eq!(
                focused(&host.tree()).as_deref(),
                Some("sidebar-place-trash")
            );
            press(&mut host, Key::Text("k".into()), Mods::default());
            press(&mut host, Key::Up, shift());
            assert_eq!(focused(&host.tree()).as_deref(), Some("sidebar-place-home"));
            press(&mut host, Key::Up, logo);
            assert_eq!(focused(&host.tree()).as_deref(), Some(TOGGLE));
            let last = crate::shell::header_last(host.app());
            assert!(press_until(&mut host, Key::Right, &last, 16));
            press(&mut host, Key::Down, Mods::default());
            assert_eq!(focused(&host.tree()).as_deref(), Some("sidebar-place-home"));
            press(&mut host, Key::Text("l".into()), Mods::default());
            assert_eq!(focused(&host.tree()).as_deref(), Some(view));

            let saved_w = || {
                let t = saved_table();
                let b = |k, d| t.get(k).and_then(toml::Value::as_bool).unwrap_or(d);
                (b("sidebar_expanded", true), b("sidebar_compact", false))
            };
            click_key(&mut host, TOGGLE, false);
            assert!(
                host.run_until(PATIENCE, |_| saved_w() == (true, true))
                    && host.app().sidebar.state.width.shown() == Step::Rail
            );
            act(&mut host, |_, tx| tx.focus("sidebar-place-home", true));
            press(&mut host, Key::Command('b'), ctrl());
            assert!(
                host.run_until(PATIENCE, |_| saved_w() == (false, true))
                    && host.app().sidebar.state.width.shown() == Step::Hidden
            );
            assert!(host.run_until(PATIENCE, |h| focused(&h.tree()).as_deref() == Some(view)));
            act(&mut host, |_, tx| tx.focus(TOGGLE, true));
            press(&mut host, Key::Down, Mods::default());
            assert_eq!(focused(&host.tree()).as_deref(), Some(view));
            click_key(&mut host, TOGGLE, false);
            assert!(host.run_until(PATIENCE, |_| saved_w() == (true, false)));

            press(&mut host, Key::Text("\\".into()), ctrl());
            for (d, vk) in [
                ("1", crate::columns::VIEW),
                ("2", crate::icons::VIEW),
                ("3", crate::list::VIEW),
            ] {
                press(&mut host, Key::Text(d.into()), ctrl());
                assert!(
                    host.run_until(PATIENCE, |h| crate::shell::view_focus(h.app()) == Some(vk))
                );
                act(&mut host, move |_, tx| tx.focus(vk, true));
                press(&mut host, Key::Home, Mods::default());
                press(&mut host, Key::Left, Mods::default());
                assert_eq!(focused(&host.tree()).as_deref(), Some(vk));
            }
            press(&mut host, Key::Text("\\".into()), ctrl());
            press(&mut host, Key::Left, Mods::default());
            assert_eq!(focused(&host.tree()).as_deref(), Some("sidebar-place-home"));
        },
    );
}

#[test]
fn persisted_collapsed_rail_french_headings_and_remembered_header_return() {
    hosted_after(
        MODULE,
        "persisted_collapsed_rail_french_headings_and_remembered_header_return",
        || {
            std::fs::create_dir_all(home().join("work")).unwrap();
            let f = settings_file();
            std::fs::create_dir_all(f.parent().unwrap()).unwrap();
            std::fs::write(f, "mode = \"theme\"\ntheme = \"azure-glow\"\nlanguage = \"fr\"\nsidebar_pinned_collapsed = true\nsidebar_compact = true\n").unwrap();
            seed_pins(&format!(
                "{}{}",
                pin_line(&home(), "Home again"),
                pin_line(&home().join("work"), "Work")
            ));
        },
        |mut host| {
            let work_key = super::pin_key(&Location::local(home().join("work")));
            let heading = wait_key(&mut host, "sidebar-heading-pinned");
            assert!(
                host.app().sidebar.state.pinned_collapsed
                    && host.app().sidebar.state.width.chosen() == Step::Rail
            );
            assert_eq!(
                text(&heading, "name"),
                rust_i18n::t!("PINNED", locale = "fr").as_ref()
            );
            assert_eq!(
                text(&heading, "description"),
                rust_i18n::t!("counts.items.one", locale = "fr", count = 1).as_ref()
            );
            assert_eq!(
                text(keyed(&host.tree(), "sidebar-list").unwrap(), "name"),
                ""
            );

            open_local(&mut host, &home().join("work"));
            let ek = work_key.clone();
            act(&mut host, move |app, _| app.sidebar.header_entry = Some(ek));
            for back in [work_key.as_str(), "sidebar-place-home"] {
                assert!(press_until(&mut host, Key::Tab, TOGGLE, 8));
                press(&mut host, Key::Down, Mods::default());
                assert!(host.run_until(PATIENCE, |h| focused(&h.tree()).as_deref() == Some(back)));
            }
            click_key(&mut host, "sidebar-heading-pinned", false);
            assert!(host.run_until(PATIENCE, |_| {
                std::fs::read_to_string(settings_file())
                    .is_ok_and(|s| s.contains("sidebar_pinned_collapsed = false"))
            }));
        },
    );
}

#[test]
fn pins_stable_focus_drag_reorder_external_reorder_relist_unpin_and_save_error() {
    struct RestorePerms(PathBuf);
    impl Drop for RestorePerms {
        fn drop(&mut self) {
            let _ = std::fs::set_permissions(&self.0, std::fs::Permissions::from_mode(0o755));
        }
    }

    hosted_after(
        MODULE,
        "pins_stable_focus_drag_reorder_external_reorder_relist_unpin_and_save_error",
        || {
            for n in ["documents", "archive", "projects", "extra"] {
                std::fs::create_dir_all(home().join(n)).unwrap();
            }
            seed_pins(
                &["documents", "archive", "projects"]
                    .iter()
                    .map(|n| pin_line(&home().join(n), n))
                    .collect::<String>(),
            );
        },
        |mut host| {
            let key_of = |n: &str| super::pin_key(&Location::local(home().join(n)));
            let (dk, ak, pk) = (key_of("documents"), key_of("archive"), key_of("projects"));
            let names = |h: &Offscreen| {
                h.app()
                    .sidebar
                    .listed
                    .pins
                    .iter()
                    .map(|p| p.label.clone())
                    .collect::<Vec<_>>()
            };
            let drag_pin = |h: &mut Offscreen, src: &str, dst: &str, after: bool| {
                let ([sx, sy, sw, sh], [_, ty, _, th]) = (bounds_of(h, src), bounds_of(h, dst));
                drag(
                    h,
                    (sx + sw / 2.0, sy + sh / 2.0),
                    (
                        sx + sw / 2.0,
                        if after { ty + th + 1.0 } else { ty + th * 0.1 },
                    ),
                    true,
                );
            };

            open_local(&mut host, &home().join("documents"));
            wait_key(&mut host, &dk);
            press(&mut host, Key::Down, Mods::default());
            press(&mut host, Key::Left, Mods::default());
            assert_eq!(focused(&host.tree()).as_deref(), Some(dk.as_str()));

            drag_pin(&mut host, &ak, &dk, false);
            assert!(host.run_until(PATIENCE, |h| names(h)
                == ["archive", "documents", "projects"]));
            assert_eq!(focused(&host.tree()).as_deref(), Some(ak.as_str()));
            press(&mut host, Key::Enter, Mods::default());
            assert!(
                host.run_until(PATIENCE, |h| h.app().browser().active_location()
                    == Some(Location::local(home().join("archive"))))
            );
            let ak_f = ak.clone();
            act(&mut host, move |_, tx| tx.focus(ak_f, true));

            write_bm(
                ["projects", "documents", "archive"]
                    .iter()
                    .map(|n| pin_line(&home().join(n), n))
                    .collect(),
            );
            assert!(host.run_until(PATIENCE, |h| names(h)
                == ["projects", "documents", "archive"]));
            assert_eq!(focused(&host.tree()).as_deref(), Some(ak.as_str()));

            let dir = bm_file().parent().unwrap().to_path_buf();
            std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o555)).unwrap();
            let restore = RestorePerms(dir);
            drag_pin(&mut host, &pk, &ak, true);
            assert!(host.run_until(PATIENCE, |h| {
                !all(&h.tree(), &|n| {
                    text(n, "role") == "dialog"
                        && text(n, "name") == "Unable to update pinned folders"
                })
                .is_empty()
            }));
            press(&mut host, Key::Escape, Mods::default());
            assert_eq!(names(&host), ["projects", "documents", "archive"]);
            drop(restore);

            // Context-menu Unpin still targets its original pin after an external relist.
            click_key(&mut host, &ak, true);
            write_bm(
                ["extra", "projects", "documents", "archive"]
                    .iter()
                    .map(|n| pin_line(&home().join(n), n))
                    .collect(),
            );
            assert!(host.run_until(PATIENCE, |h| h.app().sidebar.listed.pins.len() == 4));
            click_key(&mut host, "sidebar-menu-item-unpin", false);
            assert!(host.run_until(PATIENCE, |_| {
                std::fs::read_to_string(bm_file())
                    .is_ok_and(|s| !s.contains("/archive ") && s.contains("/extra "))
            }));
        },
    );
}

#[test]
fn zero_pins_blank_space_plain_file_device_drop_and_update_notice() {
    hosted(
        MODULE,
        "zero_pins_blank_space_plain_file_device_drop_and_update_notice",
        |mut host| {
            let dir = fixture();
            let root = dir.path();
            let usb_root = home().join("media-usb");
            std::fs::create_dir_all(&usb_root).unwrap();
            open_local(&mut host, root);
            wait_key(&mut host, "sidebar-place-home");
            assert!(keyed(&host.tree(), "sidebar-heading-pinned").is_none());

            let entry_mid = |h: &mut Offscreen, name: &str| {
                let [x, y, w, h] = h
                    .runtime()
                    .elements()
                    .iter()
                    .find(|e| !e.exiting && e.text.as_deref() == Some(name))
                    .unwrap()
                    .visible;
                (x + w.min(24.0) / 2.0, y + h / 2.0)
            };
            let [px, py, pw, ph] = bounds_of(&mut host, "sidebar-places");
            let blank = (px + pw / 2.0, py + ph + 80.0);

            let file_pt = entry_mid(&mut host, "todo.txt");
            drag(&mut host, file_pt, blank, false);
            assert_eq!(
                host.app().sidebar.drop_over(),
                Some(&(DropSite::Gap(0), DropHover::Rejecting))
            );
            assert_eq!(host.app().sidebar.state.gap_verdict(), PinVerdict::Refused);
            host.runtime().pointer_up(blank.0, blank.1);
            idle(&mut host);
            assert!(host.app().sidebar.visible_pins().is_empty() && root.join("todo.txt").exists());

            let dpt = entry_mid(&mut host, "documents");
            drag(&mut host, dpt, blank, true);
            assert!(host.run_until(PATIENCE, |h| h.app().sidebar.visible_pins()
                == vec![Location::local(root.join("documents"))]));
            write_bm(String::new());
            assert!(host.run_until(PATIENCE, |h| h.app().sidebar.visible_pins().is_empty()));

            let usb_seed = usb_root.clone();
            act(&mut host, move |app, _| {
                super::devices::seed_menu_devices_for_test(
                    app,
                    vec![(
                        "USB",
                        super::devices::DeviceMenuInfo {
                            id: "usb".into(),
                            root: Some(Location::local(&usb_seed)),
                            lock: None,
                            release: None,
                            can_mount: false,
                            can_format: false,
                            can_label: false,
                            has_properties: true,
                            network: false,
                            can_disconnect: false,
                            pending: false,
                        },
                    )],
                );
            });
            let dpt = entry_mid(&mut host, "documents");
            drag(&mut host, dpt, (px + pw / 2.0, py + ph + 20.0), false);
            let [dx, dy, dw, dh] = bounds_of(&mut host, "sidebar-device-usb");
            host.runtime().pointer_move(dx + dw / 2.0, dy + dh / 2.0);
            host.turn();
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
            assert!(
                host.run_until(PATIENCE, |_| usb_root.join("documents").is_dir())
                    && host.app().sidebar.visible_pins().is_empty()
            );

            super::update_notice::seed_for_test(Some(crate::settings_dialog::AvailableUpdate {
                release: ReleaseMetadata {
                    version: "9.5.0".into(),
                    url: "https://example.invalid".into(),
                    notes: String::new(),
                    note_blocks: Vec::new(),
                    kind: BuildKind::Stable,
                    tag: "v9.5.0".into(),
                    published_at: None,
                    commit: None,
                },
                install: InstallRequest {
                    tag: "v9.5.0".into(),
                    asset_name: "a.tar.gz".into(),
                    advertised_url: "https://example.invalid/a.tar.gz".into(),
                },
                method: UpdateMethod::InPlace,
            }));
            act(&mut host, |a, _| a.sidebar.state.width.choose(Step::Full));
            let [_, fy, _, fh] = bounds_of(&mut host, super::update_notice::KEY);
            act(&mut host, |a, _| a.sidebar.state.width.choose(Step::Rail));
            let [_, ry, _, rh] = bounds_of(&mut host, super::update_notice::KEY);
            assert_eq!((ry, rh), (fy, fh));
        },
    );
}
