// SPDX-License-Identifier: MIT

use std::{fs, os::unix::fs::PermissionsExt};

use strata_components::{
    context_menu::{Item, MenuModel},
    contract::{EntryId, Rect},
};
use strata_core::model::Location;
use strata_fs::services::file_providers as protocol;

use super::{Request, id_of, items};
use crate::{
    App,
    host::offscreen::Offscreen,
    removable::{
        RemovableDestination, clear_removable_for_test, offer_removable_destinations_for_test,
    },
    shell,
    test_support::{PATIENCE, fixture, in_own_process},
};

const PY_PROV: &str = r#"import json, sys
ap, lp = sys.argv[1], sys.argv[2]
for line in sys.stdin:
    r = json.loads(line); m, rid = r.get("method"), r.get("id")
    if m == "menu":
        with open(ap) as f: resp = {"version": 1, "id": rid, "actions": json.load(f)}
    elif m == "activate":
        with open(lp, "a") as f: f.write(json.dumps({"action": r.get("action")}) + "\n")
        resp = {"version": 1, "id": rid, "outcome": {"status": "accepted"}, "feedback": "notice", "message": "ok"}
    else: resp = {"version": 1, "id": rid, "decorations": []}
    print(json.dumps(resp), flush=True)
"#;

fn open_menu(h: &mut Offscreen, entry: Option<EntryId>) {
    h.runtime().update(move |app, tx| {
        crate::menus::open(
            app,
            Request {
                depth: 0,
                entry,
                anchor: Rect::new(20.0, 20.0, 0.0, 0.0),
            },
            tx,
        )
    });
    while h.turn() {}
}
fn send_to(m: &MenuModel) -> Option<&Item> {
    items(m).find(|i| &*i.action == "send-to")
}
fn st_secs(m: &MenuModel) -> Option<Vec<Vec<&str>>> {
    Some(
        send_to(m)?
            .submenu
            .as_ref()?
            .iter()
            .map(|s| s.items.iter().map(|i| i.label.as_str()).collect())
            .collect(),
    )
}
fn wait_st(h: &mut Offscreen, exp: &[&[&str]]) {
    let want: Vec<Vec<&str>> = exp.iter().map(|s| s.to_vec()).collect();
    assert!(h.run_until(
        PATIENCE,
        |h| h.app().menu.state.model().and_then(st_secs).as_ref() == Some(&want)
    ));
}

#[test]
fn send_to_live_devices_providers_activation_reload_and_background_fallback() {
    in_own_process(
        "menus::tests::send_to::send_to_live_devices_providers_activation_reload_and_background_fallback",
        &[],
        || {
            clear_removable_for_test();
            let (folder, drives) = (fixture(), tempfile::tempdir().unwrap());
            let (kingston, sandisk) = (
                drives.path().join("kingston"),
                drives.path().join("sandisk"),
            );
            fs::create_dir_all(kingston.join("Photos")).unwrap();
            fs::create_dir_all(&sandisk).unwrap();

            let ui = crate::startup::UiThread::claim().unwrap();
            let mut host = Offscreen::from_app(
                ui,
                App::new(&ui, crate::startup::load_settings()),
                (900.0, 650.0),
            );
            host.app().open(Location::local(folder.path()));
            assert!(host.run_until(PATIENCE, |h| {
                h.app()
                    .browser()
                    .column_entry_counts(0)
                    .is_some_and(|c| c.total >= 5)
            }));
            while host.turn() {}
            let todo = id_of(&host, folder.path(), "todo.txt");
            let dst = |id: &str, name: &str, p: &std::path::Path| RemovableDestination {
                id: id.into(),
                name: name.into(),
                root: p.to_path_buf(),
            };

            // 1. Live mount, recent folder validation, sort, unmount & hide, chooser hide.
            open_menu(&mut host, Some(todo));
            assert!(send_to(host.app().menu.state.model().unwrap()).is_none());
            host.runtime().update(|app, _| {
                shell::saved(app).change(|p| {
                    p.remember_send_to_destination(
                        "volume:kingston",
                        std::path::Path::new("Photos"),
                        None,
                    );
                    p.remember_send_to_destination(
                        "volume:kingston",
                        std::path::Path::new("Missing"),
                        None,
                    );
                })
            });
            while host.turn() {}

            let _g1 = offer_removable_destinations_for_test(vec![
                dst("volume:sandisk", "SanDisk", &sandisk),
                dst("volume:kingston", "Kingston", &kingston),
            ]);
            wait_st(&mut host, &[&["Kingston", "SanDisk"]]);
            host.runtime().update(|app, _| {
                let idx = items(app.menu.state.model().unwrap())
                    .position(|i| &*i.action == "send-to")
                    .unwrap();
                assert!(app.menu.state.open_submenu(&[idx, 0]));
            });
            assert!(host.run_until(PATIENCE, |h| {
                h.app()
                    .menu
                    .state
                    .model()
                    .and_then(send_to)
                    .is_some_and(|st| {
                        st.submenu.as_ref().unwrap()[0].items[0]
                            .submenu
                            .as_ref()
                            .unwrap()[0]
                            .items
                            .iter()
                            .map(|i| i.label.as_str())
                            .collect::<Vec<_>>()
                            == ["Drive root", "Photos (recent)"]
                    })
            }));

            let _g2 = offer_removable_destinations_for_test(vec![dst(
                "volume:sandisk",
                "SanDisk",
                &sandisk,
            )]);
            wait_st(&mut host, &[&["SanDisk"]]);
            assert_eq!(
                &*host
                    .app()
                    .menu
                    .state
                    .model()
                    .unwrap()
                    .item_at(host.app().menu.state.submenu())
                    .unwrap()
                    .action,
                "send-to"
            );
            host.app().browser().set_chooser_mode(true);
            open_menu(&mut host, Some(todo));
            assert!(host.app().menu.state.model().and_then(send_to).is_none());
            host.app().browser().set_chooser_mode(false);

            // 2. Providers merge, activate, live-reload, and degrade inline on background menu.
            let (root, kde_f, loc_f, log) = (
                protocol::config_root().unwrap(),
                folder.path().join("k.json"),
                folder.path().join("l.json"),
                folder.path().join("p.jsonl"),
            );
            fs::write(&kde_f, r#"[{"id":"phone","label":"Pixel 9","placement":"send-to"},{"id":"ping","label":"Ping"}]"#).unwrap();
            fs::write(
                &loc_f,
                r#"[{"id":"share","label":"LocalSend","placement":"send-to-entry"}]"#,
            )
            .unwrap();
            for (id, name, af) in [
                ("kdeconnect", "KDE Connect", &kde_f),
                ("localsend", "LocalSend", &loc_f),
            ] {
                let d = root.join(id);
                fs::create_dir_all(&d).unwrap();
                let p = d.join("provider.json");
                fs::write(&p, serde_json::json!({
                "version": 1, "id": id, "name": name, "category": "devices",
                "command": ["/usr/bin/python3", "-u", "-c", PY_PROV, af.to_string_lossy(), log.to_string_lossy()], "icons": {},
            }).to_string()).unwrap();
                fs::set_permissions(&p, fs::Permissions::from_mode(0o600)).unwrap();
            }
            host.runtime().update(|app, _| {
                crate::file_providers::reload(app);
            });
            open_menu(&mut host, Some(todo));
            wait_st(&mut host, &[&["SanDisk"], &["KDE Connect", "LocalSend"]]);

            let ls_act = {
                let m = host.app().menu.state.model().unwrap();
                assert!(
                    items(m).any(|i| i.label == "Ping")
                        && !items(m).any(|i| i.label == "Pixel 9" || i.label == "LocalSend")
                );
                let ps = &send_to(m).unwrap().submenu.as_ref().unwrap()[1].items;
                assert!(
                    ps[0].submenu.as_ref().unwrap()[0].items[0].label == "Pixel 9"
                        && ps[1].submenu.is_none()
                );
                ps[1].action.clone()
            };
            host.runtime().update(move |app, tx| {
                crate::file_providers::activate_menu_action(app, &ls_act, tx)
            });
            assert!(host.run_until(PATIENCE, |_| {
                fs::read_to_string(&log).is_ok_and(|t| t.contains("\"share\""))
            }));

            open_menu(&mut host, Some(todo));
            wait_st(&mut host, &[&["SanDisk"], &["KDE Connect", "LocalSend"]]);
            fs::write(&loc_f, "[]").unwrap();
            host.runtime().update(|app, _| {
                crate::file_providers::reload(app);
            });
            wait_st(&mut host, &[&["SanDisk"], &["KDE Connect"]]);

            open_menu(&mut host, None);
            assert!(host.run_until(PATIENCE, |h| {
                h.app()
                    .menu
                    .state
                    .model()
                    .is_some_and(|m| items(m).any(|i| i.label == "Pixel 9"))
            }));
            assert!(host.app().menu.state.model().and_then(send_to).is_none());
            crate::file_providers::shutdown();
        },
    );
}
