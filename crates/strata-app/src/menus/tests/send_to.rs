// SPDX-License-Identifier: MIT

use std::{fs, os::unix::fs::PermissionsExt, path::PathBuf};

use rune::Tx;
use strata_components::{
    context_menu::{Item, MenuIcon, MenuModel},
    contract::{EntryId, Rect},
};
use strata_core::model::Location;
use strata_fs::services::file_providers as protocol;
use strata_kit::icons::IconName;

use super::{Request, id_of, items, listed};
use crate::{
    App,
    host::offscreen::Offscreen,
    removable::{
        RemovableDestination, clear_removable_for_test, offer_removable_destinations_for_test,
    },
    shell,
    test_support::{PATIENCE, fixture, hosted, in_own_process},
};

const MODULE: &str = "menus::tests::send_to";

fn open_menu(host: &mut Offscreen, entry: Option<EntryId>) {
    let request = Request {
        depth: 0,
        entry,
        anchor: Rect::new(20.0, 20.0, 0.0, 0.0),
    };
    host.runtime()
        .update(move |app: &mut App, tx: &mut Tx| crate::menus::open(app, request, tx));
    while host.turn() {}
}

fn send_to_item(model: &MenuModel) -> Option<&Item> {
    items(model).find(|item| &*item.action == "send-to")
}

fn send_to_section_labels(model: &MenuModel) -> Option<Vec<Vec<&str>>> {
    let send_to = send_to_item(model)?;
    let sections = send_to.submenu.as_ref()?;
    Some(
        sections
            .iter()
            .map(|section| {
                section
                    .items
                    .iter()
                    .map(|item| item.label.as_str())
                    .collect()
            })
            .collect(),
    )
}

#[test]
fn send_to_appears_for_single_and_multi_selection_and_updates_live_while_open() {
    hosted(
        MODULE,
        "send_to_appears_for_single_and_multi_selection_and_updates_live_while_open",
        |mut host| {
            clear_removable_for_test();
            let folder = fixture();
            listed(&mut host, folder.path(), 5);
            let todo = id_of(&host, folder.path(), "todo.txt");

            // With no removable devices or providers, Send to… is hidden.
            open_menu(&mut host, Some(todo));
            assert!(
                send_to_item(host.app().menu.state.model().expect("open menu")).is_none(),
                "Send to… must stay hidden when there are no destinations"
            );

            // Offer a writable removable drive with a remembered recent folder while open.
            let drives = tempfile::tempdir().expect("drives temp");
            let kingston = drives.path().join("kingston");
            let sandisk = drives.path().join("sandisk");
            fs::create_dir_all(kingston.join("Photos")).expect("kingston/Photos");
            fs::create_dir_all(&sandisk).expect("sandisk");

            host.runtime().update(|app: &mut App, _| {
                shell::saved(app).change(|prefs| {
                    prefs.remember_send_to_destination(
                        "volume:kingston",
                        std::path::Path::new("Photos"),
                        None,
                    );
                    prefs.remember_send_to_destination(
                        "volume:kingston",
                        std::path::Path::new("Missing"),
                        None,
                    );
                });
            });
            while host.turn() {}

            let _guard = offer_removable_destinations_for_test(vec![RemovableDestination {
                id: "volume:kingston".into(),
                name: "Kingston".into(),
                root: kingston.clone(),
            }]);

            assert!(
                host.run_until(PATIENCE, |h| {
                    h.app().menu.state.model().and_then(send_to_section_labels)
                        == Some(vec![vec!["Kingston"]])
                }),
                "Send to… appears live in the open menu when a writable drive mounts"
            );

            // Open Send to… -> Kingston submenu and wait for Photos (recent) to appear while open.
            host.runtime().update(|app: &mut App, _| {
                let model = app.menu.state.model().expect("open menu");
                let send_to_idx = items(model)
                    .position(|item| &*item.action == "send-to")
                    .expect("send-to index");
                assert!(app.menu.state.open_submenu(&[send_to_idx, 0]));
            });
            while host.turn() {}

            assert!(
                host.run_until(PATIENCE, |h| {
                    let Some(model) = h.app().menu.state.model() else {
                        return false;
                    };
                    let Some(send_to) = send_to_item(model) else {
                        return false;
                    };
                    let device = &send_to.submenu.as_ref().expect("sections")[0].items[0];
                    let sections = device.submenu.as_ref().expect("device submenu");
                    sections[0]
                        .items
                        .iter()
                        .any(|i| i.label == "Photos (recent)")
                }),
                "validated recent folder appears live inside open device submenu"
            );

            // Adding a second drive keeps Kingston's submenu open and sorts alphabetically.
            let _guard2 = offer_removable_destinations_for_test(vec![
                RemovableDestination {
                    id: "volume:sandisk".into(),
                    name: "SanDisk".into(),
                    root: sandisk.clone(),
                },
                RemovableDestination {
                    id: "volume:kingston".into(),
                    name: "Kingston".into(),
                    root: kingston.clone(),
                },
            ]);
            assert!(
                host.run_until(PATIENCE, |h| {
                    h.app().menu.state.model().and_then(send_to_section_labels)
                        == Some(vec![vec!["Kingston", "SanDisk"]])
                }),
                "second drive joins live in sorted order"
            );
            {
                let state = &host.app().menu.state;
                let model = state.model().expect("open menu");
                let open_item = model.item_at(state.submenu()).expect("submenu still open");
                assert_eq!(
                    open_item.label, "Kingston",
                    "adding another drive keeps the open device submenu intact"
                );
                let send_to = send_to_item(model).expect("Send to…");
                assert_eq!(send_to.icon, Some(MenuIcon::Named(IconName::Send)));
                let kingston_item = &send_to.submenu.as_ref().expect("sections")[0].items[0];
                assert_eq!(kingston_item.icon, Some(MenuIcon::Named(IconName::Drive)));
                let device_sections = kingston_item.submenu.as_ref().expect("device sections");
                let root_labels: Vec<&str> = device_sections[0]
                    .items
                    .iter()
                    .map(|i| i.label.as_str())
                    .collect();
                let choose_labels: Vec<&str> = device_sections[1]
                    .items
                    .iter()
                    .map(|i| i.label.as_str())
                    .collect();
                assert_eq!(root_labels, ["Drive root", "Photos (recent)"]);
                assert_eq!(choose_labels, ["Choose folder…"]);
            }

            // Removing Kingston closes the Kingston branch while keeping Send to… open on SanDisk.
            let _guard3 = offer_removable_destinations_for_test(vec![RemovableDestination {
                id: "volume:sandisk".into(),
                name: "SanDisk".into(),
                root: sandisk.clone(),
            }]);
            assert!(
                host.run_until(PATIENCE, |h| {
                    h.app().menu.state.model().and_then(send_to_section_labels)
                        == Some(vec![vec!["SanDisk"]])
                }),
                "unmounted drive leaves Send to…"
            );
            {
                let state = &host.app().menu.state;
                let model = state.model().expect("open menu");
                let open_item = model.item_at(state.submenu()).expect("Send to… stays open");
                assert_eq!(&*open_item.action, "send-to");
            }

            // Removing the last drive hides Send to… completely.
            let _guard4 = offer_removable_destinations_for_test(Vec::new());
            assert!(
                host.run_until(PATIENCE, |h| {
                    h.app().menu.state.model().and_then(send_to_item).is_none()
                }),
                "removing the last destination hides Send to…"
            );

            // Multi-selection item menu also shows Send to…, while background and chooser menus do not.
            let _guard5 = offer_removable_destinations_for_test(vec![RemovableDestination {
                id: "volume:sandisk".into(),
                name: "SanDisk".into(),
                root: sandisk,
            }]);
            assert!(host.run_until(PATIENCE, |_| {
                !crate::removable::removable_destinations().is_empty()
            }));

            let names = ["readme.md".to_owned(), "todo.txt".to_owned()];
            assert!(host.app().browser().select_entries_by_name_at(0, &names));
            while host.turn() {}
            open_menu(&mut host, Some(todo));
            assert_eq!(
                host.app()
                    .menu
                    .state
                    .model()
                    .and_then(send_to_section_labels),
                Some(vec![vec!["SanDisk"]]),
                "multi-selection item menu offers Send to…"
            );

            open_menu(&mut host, None);
            assert!(
                host.app()
                    .menu
                    .state
                    .model()
                    .and_then(send_to_item)
                    .is_none(),
                "background folder menu must omit Send to…"
            );

            host.app().browser().set_chooser_mode(true);
            open_menu(&mut host, Some(todo));
            assert!(
                host.app()
                    .menu
                    .state
                    .model()
                    .and_then(send_to_item)
                    .is_none(),
                "chooser entry menu must omit Send to…"
            );
            host.app().browser().set_chooser_mode(false);
        },
    );
}

const PROVIDER_SCRIPT: &str = r#"
import json, sys

actions_path, log_path = sys.argv[1], sys.argv[2]

for line in sys.stdin:
    req = json.loads(line)
    method = req.get("method")
    rid = req.get("id")
    if method == "menu":
        with open(actions_path, "r", encoding="utf-8") as f:
            actions = json.load(f)
        resp = {"version": 1, "id": rid, "actions": actions}
    elif method == "activate":
        with open(log_path, "a", encoding="utf-8") as f:
            f.write(json.dumps({"action": req.get("action"), "context": req.get("context")}) + "\n")
        resp = {
            "version": 1,
            "id": rid,
            "outcome": {"status": "accepted"},
            "feedback": "notice",
            "message": "ok",
        }
    else:
        resp = {"version": 1, "id": rid, "decorations": []}
    print(json.dumps(resp), flush=True)
"#;

#[test]
fn send_to_merges_devices_and_providers_and_falls_back_inline_on_background_menu() {
    in_own_process(
        "menus::tests::send_to::send_to_merges_devices_and_providers_and_falls_back_inline_on_background_menu",
        &[],
        || {
            clear_removable_for_test();
            let folder = fixture();
            let drives = tempfile::tempdir().expect("drives temp");
            let usb = drives.path().join("usb");
            fs::create_dir(&usb).expect("usb dir");

            let providers_root = protocol::config_root().expect("isolated providers root");
            let kde_dir = providers_root.join("kdeconnect");
            let local_dir = providers_root.join("localsend");
            fs::create_dir_all(&kde_dir).expect("kde dir");
            fs::create_dir_all(&local_dir).expect("localsend dir");

            let kde_actions = folder.path().join("kde_actions.json");
            let local_actions = folder.path().join("local_actions.json");
            let log_path = folder.path().join("provider_log.jsonl");

            fs::write(
                &kde_actions,
                serde_json::json!([
                    {"id": "phone", "label": "Pixel 9", "placement": "send-to", "context": "dev-1"},
                    {"id": "ping", "label": "Ping Devices"}
                ])
                .to_string(),
            )
            .expect("kde actions");
            fs::write(
                &local_actions,
                serde_json::json!([
                    {"id": "share", "label": "LocalSend", "placement": "send-to-entry", "context": "ls-1"}
                ])
                .to_string(),
            )
            .expect("localsend actions");

            for (dir, id, name, actions_file) in [
                (&kde_dir, "kdeconnect", "KDE Connect", &kde_actions),
                (&local_dir, "localsend", "LocalSend", &local_actions),
            ] {
                let manifest = serde_json::json!({
                    "version": 1,
                    "id": id,
                    "name": name,
                    "category": "devices",
                    "command": [
                        "/usr/bin/python3",
                        "-u",
                        "-c",
                        PROVIDER_SCRIPT,
                        actions_file.to_string_lossy(),
                        log_path.to_string_lossy(),
                    ],
                    "icons": {},
                });
                let path = dir.join("provider.json");
                fs::write(&path, manifest.to_string()).expect("manifest");
                fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).expect("chmod");
            }

            let ui = crate::startup::UiThread::claim().expect("UI thread");
            let app = App::new(&ui, crate::startup::load_settings());
            let mut host = Offscreen::from_app(ui, app, (900.0, 650.0));
            host.app().open(Location::local(folder.path()));
            assert!(host.run_until(PATIENCE, |h| {
                h.app()
                    .browser()
                    .column_entry_counts(0)
                    .is_some_and(|c| c.total >= 5)
            }));
            while host.turn() {}

            let _guard = offer_removable_destinations_for_test(vec![RemovableDestination {
                id: "volume:usb".into(),
                name: "USB Stick".into(),
                root: usb,
            }]);
            assert!(host.run_until(PATIENCE, |_| {
                !crate::removable::removable_destinations().is_empty()
            }));

            let todo = id_of(&host, folder.path(), "todo.txt");
            open_menu(&mut host, Some(todo));

            assert!(
                host.run_until(PATIENCE, |h| {
                    h.app().menu.state.model().and_then(send_to_section_labels)
                        == Some(vec![vec!["USB Stick"], vec!["KDE Connect", "LocalSend"]])
                }),
                "Send to… merges removable drives in section 0 and providers in section 1: {:?}",
                host.app()
                    .menu
                    .state
                    .model()
                    .and_then(send_to_section_labels)
            );

            // Verify ordinary KDE Connect action stayed inline, KDE Connect SendTo is a submenu,
            // and LocalSend SendToEntry is a direct leaf inside Send to….
            {
                let model = host.app().menu.state.model().expect("open menu");
                let top_labels: Vec<&str> = items(model).map(|i| i.label.as_str()).collect();
                assert!(
                    top_labels.contains(&"Ping Devices"),
                    "ordinary provider action remains inline: {top_labels:?}"
                );
                assert!(
                    !top_labels.contains(&"Pixel 9") && !top_labels.contains(&"LocalSend"),
                    "send-to provider actions must not leak into top-level sections: {top_labels:?}"
                );
                let send_to = send_to_item(model).expect("Send to…");
                let provider_section = &send_to.submenu.as_ref().expect("sections")[1];
                let kde = &provider_section.items[0];
                let ls = &provider_section.items[1];
                assert!(kde.submenu.is_some(), "Placement::SendTo builds a submenu");
                assert_eq!(
                    kde.submenu.as_ref().expect("kde sub")[0].items[0].label,
                    "Pixel 9"
                );
                assert!(
                    ls.submenu.is_none(),
                    "single-leaf Placement::SendToEntry renders directly as a leaf"
                );
                assert_eq!(ls.label, "LocalSend");
            }

            // Activate LocalSend directly from Send to… and verify provider received activation.
            let localsend_action = {
                let model = host.app().menu.state.model().expect("open menu");
                let send_to = send_to_item(model).expect("Send to…");
                send_to.submenu.as_ref().expect("sections")[1].items[1]
                    .action
                    .clone()
            };
            host.runtime().update(move |app: &mut App, tx: &mut Tx| {
                crate::file_providers::activate_menu_action(app, &localsend_action, tx);
            });
            assert!(
                host.run_until(PATIENCE, |_| {
                    fs::read_to_string(&log_path)
                        .is_ok_and(|text| text.contains("\"action\": \"share\""))
                }),
                "activating SendToEntry leaf dispatches to the provider"
            );

            // Live provider reload while the item menu is open strips stale provider entries
            // and repopulates Send to… with updated actions while preserving the removable drive.
            open_menu(&mut host, Some(todo));
            assert!(host.run_until(PATIENCE, |h| {
                h.app().menu.state.model().and_then(send_to_section_labels)
                    == Some(vec![vec!["USB Stick"], vec!["KDE Connect", "LocalSend"]])
            }));
            fs::write(&local_actions, serde_json::json!([]).to_string()).expect("clear localsend");
            host.runtime().update(|app: &mut App, _| {
                crate::file_providers::reload(app);
            });
            assert!(
                host.run_until(PATIENCE, |h| {
                    h.app().menu.state.model().and_then(send_to_section_labels)
                        == Some(vec![vec!["USB Stick"], vec!["KDE Connect"]])
                }),
                "live provider reload removes withdrawn SendToEntry while keeping drive and KDE Connect"
            );

            // Background menu omits Send to… and degrades provider send-to actions inline.
            open_menu(&mut host, None);
            assert!(
                host.run_until(PATIENCE, |h| {
                    h.app().menu.state.model().is_some_and(|model| {
                        let top: Vec<&str> = items(model).map(|i| i.label.as_str()).collect();
                        top.contains(&"Pixel 9")
                    })
                }),
                "background menu degrades SendTo provider actions inline"
            );
            assert!(
                host.app()
                    .menu
                    .state
                    .model()
                    .and_then(send_to_item)
                    .is_none(),
                "background menu has no Send to… submenu"
            );

            crate::file_providers::shutdown();
            let _ = PathBuf::from(&log_path);
        },
    );
}
