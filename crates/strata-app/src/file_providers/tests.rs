// SPDX-License-Identifier: MIT

use std::{
    collections::HashMap, fs, os::unix::fs::PermissionsExt, path::Path, rc::Rc,
    sync::atomic::Ordering, time::Instant,
};

use rune::{GesturePhase, Key, KeyEvent, Mods, Pixels, WheelEvent};
use strata_components::{
    context_menu::{ContextMenuState, Item, MenuModel, MenuTarget, Section},
    contract::{EntryId, EntrySource, Point, Rect},
};
use strata_fs::services::file_providers::{
    self as protocol, Decoration, Feedback, Manifest, MenuAction, OutcomeStatus, Registration,
    Reply,
};

use super::{
    FileProviders, SHARED_HUB,
    freshness::Freshness,
    hub::{
        Answer, Effect, Hub, Pending, Provider, TargetedEffect, activation_effect,
        activation_summary, disconnected_message,
    },
    menus::{OpenMenu, build_sections_and_leaves, splice_provider_sections},
    next_slot_id, shared_hub,
};
use crate::{
    host::offscreen::Offscreen,
    test_support::{PATIENCE, fixture, hosted, in_own_process},
};

const PY_MENU: &str = r#"import json, sys
from pathlib import Path
pid, acts, log = sys.argv[1], json.loads(sys.argv[2]), Path(sys.argv[3])
for line in sys.stdin:
    r = json.loads(line); m = r.get("method")
    if m == "menu": rep = {"version": 1, "id": r["id"], "actions": acts}
    elif m == "activate":
        with log.open("a") as f: f.write(f"{pid}:{r.get('action')}:{r.get('context')}\n")
        rep = {"version": 1, "id": r["id"], "outcome": {"status": "accepted"}, "feedback": "notice", "message": "ok"}
    else: rep = {"version": 1, "id": r["id"], "decorations": []}
    print(json.dumps(rep), flush=True)
"#;

const PY_BADGE: &str = r#"import json, sys
for line in sys.stdin:
    r = json.loads(line)
    decs = [{"path": p, "badge": "ok", "description": "Synced offline", "priority": 1} for p in r.get("paths", [])] if r.get("method") == "query" else []
    print(json.dumps({"version": 1, "id": r["id"], "decorations": decs, "actions": []}), flush=True)
"#;

fn test_window(inbox: &crate::slots::Inbox<crate::App>) -> FileProviders {
    let (slot_id, shared) = (next_slot_id(), shared_hub());
    shared
        .borrow_mut()
        .register_window(slot_id, inbox.later().downgrade());
    FileProviders {
        slot_id,
        shared,
        open_menu: OpenMenu::default(),
        menu_wait: super::MENU_WAIT,
        presented: HashMap::new(),
        next_version: 0,
    }
}

fn png(rgba: [u8; 4]) -> Vec<u8> {
    let mut out = std::io::Cursor::new(Vec::new());
    image::RgbaImage::from_pixel(4, 4, image::Rgba(rgba))
        .write_to(&mut out, image::ImageFormat::Png)
        .unwrap();
    out.into_inner()
}

fn mk_prov(id: &str, name: &str) -> Provider {
    let mut p = Provider::start(Registration {
        manifest: Manifest {
            version: 1,
            id: id.into(),
            name: Some(name.into()),
            icon: None,
            command: vec!["/bin/true".into()],
            icons: Default::default(),
            category: None,
        },
        icons: Default::default(),
    });
    p.icons.insert("badge".into(), Pixels::new());
    p
}

fn act(id: &str, label: &str, ctx: Option<&str>, kids: Option<Vec<MenuAction>>) -> MenuAction {
    MenuAction {
        id: id.into(),
        label: label.into(),
        icon: None,
        context: ctx.map(str::to_owned),
        children: kids,
        placement: None,
    }
}

fn write_manifest(
    root: &Path,
    id: &str,
    name: &str,
    cmd: serde_json::Value,
    icons: &[(&str, [u8; 4])],
    heading: Option<&str>,
) {
    let dir = root.join(id);
    fs::create_dir_all(&dir).unwrap();
    let mut map = serde_json::Map::new();
    for (k, rgba) in icons {
        let p = dir.join(format!("{k}.png"));
        fs::write(&p, png(*rgba)).unwrap();
        fs::set_permissions(&p, fs::Permissions::from_mode(0o644)).unwrap();
        map.insert((*k).into(), serde_json::Value::String(format!("{k}.png")));
    }
    let mut m = serde_json::json!({"version": 1, "id": id, "name": name, "category": "cloud", "command": cmd, "icons": map});
    if let Some(h) = heading {
        m["icon"] = serde_json::Value::String(h.into());
    }
    let p = dir.join("provider.json");
    fs::write(&p, m.to_string()).unwrap();
    fs::set_permissions(&p, fs::Permissions::from_mode(0o600)).unwrap();
}

fn prov_actions(app: &crate::App) -> Vec<String> {
    app.menu
        .state
        .model()
        .into_iter()
        .flat_map(|m| &m.sections)
        .flat_map(|s| &s.items)
        .filter(|i| super::menus::is_provider_action(&i.action))
        .map(|i| i.action.to_string())
        .collect()
}

fn open_menu(h: &mut Offscreen, entry: Option<EntryId>) {
    h.runtime().update(move |app, tx| {
        crate::menus::open(
            app,
            crate::menus::Request {
                depth: 0,
                entry,
                anchor: Rect::new(10.0, 10.0, 0.0, 0.0),
            },
            tx,
        )
    });
    while h.turn() {}
}

fn has_desc(h: &mut Offscreen, parent: &str, child: &str) -> bool {
    let (seg, pre) = (format!("/{parent}/"), format!("{parent}/"));
    h.runtime().elements().iter().any(|e| {
        !e.exiting
            && e.key.as_deref() == Some(child)
            && (e.path.contains(&seg) || e.path.starts_with(&pre))
    })
}

fn el_rect(h: &mut Offscreen, key: &str, path_part: Option<&str>) -> [f32; 4] {
    h.runtime()
        .elements()
        .into_iter()
        .find(|e| {
            !e.exiting
                && e.key.as_deref() == Some(key)
                && path_part.is_none_or(|p| e.path.contains(p))
        })
        .unwrap()
        .rect
}
fn wait_act(h: &mut Offscreen, action: &str) {
    assert!(h.run_until(PATIENCE, |h| {
        prov_actions(h.app()).iter().any(|a| a == action)
    }));
    while h.turn() {}
}

#[test]
fn freshness_priority_pruning_visible_range_and_shared_hub_lifecycle() {
    let mut f = Freshness::default();
    let (a, b) = (vec!["/work/sub/a".into()], vec!["/other/b".into()]);
    assert!(f.current(&a, 0));
    f.invalidate(Some(&["/work".into()]), Some(3));
    assert!(
        !f.current(&a, 0) && f.current(&b, 0) && !f.accept(&a, Some(2)) && f.accept(&a, Some(3))
    );
    let ep = f.generation();
    f.invalidate(None, Some(5));
    assert!(!f.current(&b, ep) && !f.accept(&b, Some(4)) && f.accept(&b, Some(5)));

    let cap = protocol::PATH_LIMIT;
    for (len, vis, exp) in [
        (0, 0..0, 0..0),
        (cap + 50, 0..0, 0..cap),
        (225, 210..260, 210..225),
        (5, 210..235, 0..5),
    ] {
        assert_eq!(super::visible_row_range(len, vis), exp);
    }

    let (ia, ib) = (crate::slots::Inbox::new(), crate::slots::Inbox::new());
    let (mut wa, mut wb) = (test_window(&ia), test_window(&ib));
    assert!(Rc::ptr_eq(&wa.shared, &wb.shared));
    let path = "/work/todo.txt".to_owned();
    let put = |p: &mut Provider, prio: u8| {
        p.cache.insert(
            path.clone(),
            Answer {
                at: Instant::now(),
                generation: 0,
                value: Decoration {
                    path: path.clone(),
                    badge: Some("badge".into()),
                    description: "Offline".into(),
                    priority: prio,
                },
            },
        );
    };
    let (mut ex, mut beta) = (mk_prov("example", "Ex"), mk_prov("beta", "beta"));
    put(&mut ex, 0);
    put(&mut beta, 2);
    wa.shared.borrow_mut().hub.providers = vec![ex, beta];
    wa.ensure_started();
    let timer = wa.shared.borrow().timer.clone().unwrap();
    wb.ensure_started();
    assert!(Rc::ptr_eq(
        &timer,
        wb.shared.borrow().timer.as_ref().unwrap()
    ));

    let id = EntryId::new(7);
    assert!(wa.update_presentations(&[(id, path.clone())]));
    assert!(
        wa.presented[&id]
            .badge_key
            .as_ref()
            .map(|(p, _)| p.as_str())
            == Some("beta")
            && wa.presented[&id].description == "beta: Offline; example: Offline"
    );
    let ver = wa.presented[&id].version;
    assert!(!wa.update_presentations(&[(id, path.clone())]) && wa.presented[&id].version == ver);
    assert!(
        wb.update_presentations(&[(EntryId::new(99), path)])
            && wb.update_presentations(&[(EntryId::new(1), "/w/p".into())])
            && wb.presented.is_empty()
    );

    drop((wa, ia));
    assert!(timer.get() && SHARED_HUB.with(|c| c.borrow().upgrade().is_some()));
    drop((wb, ib));
    assert!(!timer.get() && SHARED_HUB.with(|c| c.borrow().upgrade().is_none()));
}

#[test]
fn open_menu_tokens_submenus_and_offline_feedback() {
    let provs = vec![mk_prov("ex", "Ex")];
    let nested = |tok: &str| {
        vec![(
            0,
            act(
                "av",
                "Off",
                None,
                Some(vec![act("keep", "Keep", Some(tok), None)]),
            ),
        )]
    };
    let mut om = OpenMenu::default();
    let secs = om.begin(
        Some((vec!["/w/a".into()], false)),
        build_sections_and_leaves(&provs, nested("old")),
    );
    let mut model = MenuModel::new()
        .section(Section::new([Item::new("open", "Open")]))
        .section(Section::new([Item::new("cut", "Cut")]));
    splice_provider_sections(&mut model, 1, secs);
    let mut st = ContextMenuState::new();
    st.open(
        MenuTarget::Entry(EntryId::new(1)),
        Point::new(10.0, 10.0),
        model,
    );
    assert!(!om.refresh(&mut st, 1, build_sections_and_leaves(&provs, nested("new"))));
    assert_eq!(
        om.take_activation("provider:0:keep")
            .unwrap()
            .context
            .as_deref(),
        Some("new")
    );

    let mut partial = Reply {
        version: 1, id: Some(4), message: "One pin ok".into(), feedback: Some(Feedback::Notice),
        outcome: Some(serde_json::from_value(serde_json::json!({"status": "partial", "accepted": 1, "total": 2, "job": "job-17"})).unwrap()),
        ..Reply::default()
    };
    assert!(
        partial.feedback() == Feedback::Dialog
            && activation_summary("ex", partial.clone())
                == "ex: Partially accepted (1/2)\nJob: job-17\n\nOne pin ok"
    );
    partial.outcome.as_mut().unwrap().status = OutcomeStatus::Accepted;
    assert_eq!(
        activation_effect("ex", "Ex", partial),
        Some(Effect::Notice {
            heading: "Ex".into(),
            message: "One pin ok".into()
        })
    );

    let mut hub = Hub::new();
    hub.providers.push(mk_prov("ex", "Ex"));
    hub.pending.insert(9, Pending::Activate(0, 77));
    let mut effects = Vec::new();
    hub.apply_update(
        0,
        protocol::Update::Offline {
            unsent: Vec::new(),
            in_flight: Some(9),
        },
        &mut effects,
    );
    assert!(hub.pending.is_empty() && effects.len() == 1 && effects[0].owner == 77);
    assert!(
        matches!(&effects[0].effect, Effect::Dialog(m) if m.contains("may already have been accepted"))
    );
}

#[test]
fn provider_discovery_reload_routing_a11y_icons_and_french_i18n() {
    in_own_process(
        "file_providers::tests::provider_discovery_reload_routing_a11y_icons_and_french_i18n",
        &[],
        || {
            let folder = fixture();
            let (log, root) = (
                folder.path().join("act.log"),
                protocol::config_root().unwrap(),
            );
            let py = |id: &str, acts: &str| {
                serde_json::json!([
                    "/usr/bin/python3",
                    "-u",
                    "-c",
                    PY_MENU,
                    id,
                    acts,
                    log.to_string_lossy()
                ])
            };
            write_manifest(
                &root,
                "oldcloud",
                "Old Cloud",
                py(
                    "oldcloud",
                    r#"[{"id":"old-act","label":"Old","icon":"ok","context":"c1"}]"#,
                ),
                &[("logo", [34, 136, 255, 255]), ("ok", [34, 204, 102, 255])],
                Some("logo"),
            );

            let ui = crate::startup::UiThread::claim().unwrap();
            let mut app_a = crate::App::new(&ui, crate::startup::load_settings());
            let app_b = crate::App::new(&ui, crate::shell::share_settings(&app_a));
            super::reload(&mut app_a);
            assert_eq!(super::hub::DISCOVERY_SPAWNS.load(Ordering::Relaxed), 1);

            let (mut ha, mut hb) = (
                Offscreen::from_app(ui, app_a, (900.0, 650.0)),
                Offscreen::from_app(ui, app_b, (900.0, 650.0)),
            );
            hb.app()
                .open(strata_core::model::Location::local(folder.path()));
            assert!(hb.run_until(PATIENCE, |h| {
                h.app().columns.listing(0).is_some_and(|c| !c.is_empty())
            }));
            while hb.turn() {}
            let todo_id = crate::shell::known_id(
                hb.app(),
                &strata_core::model::Location::local(folder.path().join("todo.txt")),
            )
            .unwrap();

            open_menu(&mut hb, Some(todo_id));
            wait_act(&mut hb, "provider:0:old-act");
            assert!(
                has_desc(&mut hb, "menu-label-section-Old Cloud", "heading-icon")
                    && has_desc(&mut hb, "menu-item-provider:0:old-act", "icon")
            );

            fs::remove_dir_all(root.join("oldcloud")).unwrap();
            ha.runtime().update(|app, _| {
                let _ = super::reload(app);
            });
            hb.turn();
            assert!(hb.app().menu.state.is_open() && prov_actions(hb.app()).is_empty());

            write_manifest(
                &root,
                "newcloud",
                "New",
                py(
                    "newcloud",
                    r#"[{"id":"new-act","label":"New","context":"c2"}]"#,
                ),
                &[],
                None,
            );
            ha.runtime().update(|app, _| {
                let _ = super::reload(app);
            });
            wait_act(&mut hb, "provider:0:new-act");

            let [x, y, w, h] = el_rect(&mut hb, "menu-item-provider:0:new-act", None);
            hb.runtime().pointer_move(x + w / 2.0, y + h / 2.0);
            hb.runtime().pointer_down(x + w / 2.0, y + h / 2.0);
            hb.turn();
            hb.runtime().pointer_up(x + w / 2.0, y + h / 2.0);
            while hb.turn() {}
            assert!(
                !hb.app().menu.state.is_open()
                    && hb.run_until(PATIENCE, |_| fs::read_to_string(&log)
                        .is_ok_and(|t| t.contains("newcloud:new-act:c2")))
            );

            // Dismissal during reload prevents repopulation.
            open_menu(&mut hb, Some(todo_id));
            wait_act(&mut hb, "provider:0:new-act");
            assert!(super::reload(hb.app_mut()) && prov_actions(hb.app()).is_empty());
            hb.runtime().key(KeyEvent::from(Key::Escape));
            while hb.turn() {}
            assert!(hb.run_until(PATIENCE, |h| {
                !h.app()
                    .file_providers
                    .shared
                    .borrow()
                    .hub
                    .providers
                    .is_empty()
            }));
            assert!(
                !hb.app().menu.state.is_open() && hb.app().file_providers.open_menu.key().is_none()
            );

            // AccessKit description + effect owner routing + French i18n.
            let todo_desc = |h: &mut Offscreen| {
                h.runtime()
                    .accessibility_tree()
                    .nodes
                    .iter()
                    .find(|(_, n)| n.label() == Some("todo.txt"))
                    .and_then(|(_, n)| n.description().map(str::to_owned))
            };
            let base = todo_desc(&mut hb).unwrap();
            hb.runtime().update(|app, _| {
                app.file_providers.next_version += 1;
                let version = app.file_providers.next_version;
                app.file_providers.presented.insert(
                    todo_id,
                    super::Presented {
                        version,
                        badge_key: Some(("ex".into(), "badge".into())),
                        badge: Some(Pixels::new()),
                        description: "ex: Offline".into(),
                    },
                );
            });
            let _ = hb.runtime().frame(0.0);
            assert_eq!(
                todo_desc(&mut hb).as_deref(),
                Some(format!("{base}, ex: Offline").as_str())
            );

            let sib_inbox = crate::slots::Inbox::new();
            let sib = test_window(&sib_inbox);
            let (owner_id, sib_id) = (hb.app().file_providers.slot_id, sib.slot_id);
            let live = hb.app().file_providers.shared.borrow_mut().live_windows();
            super::dispatch_effects(
                vec![TargetedEffect {
                    owner: owner_id,
                    effect: Effect::Dialog("x".into()),
                }],
                &live,
            );
            assert!(sib_inbox.is_empty());
            drop(sib);
            let live2 = hb.app().file_providers.shared.borrow_mut().live_windows();
            while hb.turn() {}
            let owner_later = crate::shell::window_later(hb.app()).downgrade();
            super::dispatch_effects(
                vec![TargetedEffect {
                    owner: sib_id,
                    effect: Effect::Dialog("gone".into()),
                }],
                &live2,
            );
            assert!(!owner_later.is_pending());

            rust_i18n::set_locale("fr");
            assert!(
                activation_summary("c", Reply::default())
                    == rust_i18n::t!(
                        "%{provider}: The provider did not report an outcome.",
                        locale = "fr",
                        provider = "c"
                    )
                    && disconnected_message("c", true)
                        == rust_i18n::t!(
                            "%{provider}: The provider disconnected before this action was sent.",
                            locale = "fr",
                            provider = "c"
                        )
                    && disconnected_message("c", false)
                        == rust_i18n::t!(
                            "%{provider}: The provider disconnected. The action may already have been accepted; check its state before retrying.",
                            locale = "fr",
                            provider = "c"
                        )
            );
        },
    );
}

#[test]
fn a_menu_waits_undrawn_only_for_a_provider_yet_to_answer() {
    in_own_process(
        "file_providers::tests::a_menu_waits_undrawn_only_for_a_provider_yet_to_answer",
        &[],
        || {
            let folder = fixture();
            let root = protocol::config_root().unwrap();
            let actions = r#"[{"id":"keep","label":"Keep"}]"#;
            let answering = serde_json::json!([
                "/usr/bin/python3",
                "-u",
                "-c",
                PY_MENU,
                "a",
                actions,
                "/dev/null"
            ]);
            let silent = serde_json::json!(["/bin/sleep", "600"]);

            let ui = crate::startup::UiThread::claim().unwrap();
            let app = crate::App::new(&ui, crate::startup::load_settings());
            let mut host = Offscreen::from_app(ui, app, (900.0, 650.0));
            host.app()
                .open(strata_core::model::Location::local(folder.path()));
            assert!(host.run_until(PATIENCE, |h| {
                h.app().columns.listing(0).is_some_and(|c| !c.is_empty())
            }));
            while host.turn() {}
            let todo = crate::shell::known_id(
                host.app(),
                &strata_core::model::Location::local(folder.path().join("todo.txt")),
            );
            let concealed_at_open = |h: &mut Offscreen, wait: std::time::Duration| {
                let mut concealed = false;
                h.runtime().update_if(|app, tx| {
                    app.file_providers.menu_wait = wait;
                    let anchor = Rect::new(10.0, 10.0, 0.0, 0.0);
                    let request = crate::menus::Request {
                        depth: 0,
                        entry: todo,
                        anchor,
                    };
                    crate::menus::open(app, request, tx);
                    concealed = app.menu.state.is_concealed();
                    true
                });
                concealed
            };
            let provider = |h: &mut Offscreen, command: serde_json::Value| {
                write_manifest(&root, "only", "Only", command, &[], None);
                super::reload(h.app_mut());
                assert!(h.run_until(PATIENCE, |h| {
                    let shared = h.app().file_providers.shared.borrow();
                    !shared.hub.providers.is_empty()
                }));
            };

            assert!(!concealed_at_open(&mut host, PATIENCE), "no providers");

            // A wait past the test's patience ends in time only through the answer.
            provider(&mut host, answering);
            assert!(concealed_at_open(&mut host, PATIENCE * 10));
            assert!(host.run_until(PATIENCE, |h| !h.app().menu.state.is_concealed()));
            assert_eq!(prov_actions(host.app()), ["provider:0:keep"]);
            assert!(!concealed_at_open(&mut host, PATIENCE), "answered before");

            provider(&mut host, silent);
            assert!(concealed_at_open(&mut host, super::MENU_WAIT));
            assert!(host.run_until(PATIENCE, |h| !h.app().menu.state.is_concealed()));
            assert!(host.app().menu.state.is_open() && prov_actions(host.app()).is_empty());

            assert!(concealed_at_open(&mut host, PATIENCE * 10));
            let first = crate::shell::tabs::shown_tab(host.app());
            let place = strata_core::model::Location::local(folder.path());
            host.runtime().update(move |app, tx| {
                crate::shell::tabs::open(app, Some(place), 1, tx);
                crate::shell::tabs::show(app, first, tx);
            });
            let menu = &host.app().menu.state;
            assert!(menu.is_open() && !menu.is_concealed(), "back in its tab");

            assert!(concealed_at_open(&mut host, PATIENCE * 10));
            host.runtime().key(KeyEvent::from(Key::Escape));
            while host.turn() {}
            assert!(!host.app().menu.state.is_open(), "Escape while undrawn");
        },
    );
}

#[test]
fn filtered_pane_badges_appear_unselected_and_past_200() {
    in_own_process(
        "file_providers::tests::filtered_pane_badges_appear_unselected_and_past_200",
        &[],
        || {
            let sf = strata_core::storage::config_directory().join("settings.toml");
            fs::create_dir_all(sf.parent().unwrap()).unwrap();
            fs::write(&sf, "browser_mode = \"icons\"\n").unwrap();
            write_manifest(
                &protocol::config_root().unwrap(),
                "mockcloud",
                "MC",
                serde_json::json!(["/usr/bin/python3", "-u", "-c", PY_BADGE]),
                &[("ok", [34, 204, 102, 255])],
                None,
            );
            let folder = tempfile::tempdir().unwrap();
            let hits: Vec<_> = (1..=250)
                .map(|i| {
                    let p = folder.path().join(format!("item_{i:03}.txt"));
                    fs::write(&p, "x").unwrap();
                    strata_fs::services::SearchItem::for_test(p, false)
                })
                .collect();

            let ui = crate::startup::UiThread::claim().unwrap();
            let mut host = Offscreen::from_app(
                ui,
                crate::App::new(&ui, crate::startup::load_settings()),
                (900.0, 420.0),
            );
            host.app()
                .open(strata_core::model::Location::local(folder.path()));
            assert!(host.run_until(PATIENCE, |h| {
                h.app()
                    .icons
                    .single
                    .pane
                    .listing()
                    .is_some_and(|l| l.len() >= 250)
                    && !h
                        .app()
                        .file_providers
                        .shared
                        .borrow()
                        .hub
                        .providers
                        .is_empty()
            }));

            crate::test_support::view::press(
                &mut host,
                Key::Text("f".into()),
                Mods {
                    ctrl: true,
                    ..Mods::default()
                },
            );
            host.runtime().update(|app, tx| {
                app.file_providers.clear_all_presentations();
                for p in &mut app.file_providers.shared.borrow_mut().hub.providers {
                    p.cache.clear();
                }
                crate::filter::show_test_hits(app, "item", hits, tx);
            });
            while host.turn() {}
            assert!(host.app().filter.pane.collection().selection.is_empty());

            let wait_badge = |h: &mut Offscreen, id: EntryId| {
                assert!(
                    h.run_until(PATIENCE, |h| super::badge_pixels(h.app(), id).is_some()
                        && super::badge_description(h.app(), id)
                            == Some("mockcloud: Synced offline"))
                );
                while h.turn() {}
                assert!(has_desc(
                    h,
                    &strata_components::collection::element::row_key(id),
                    strata_components::thumbnails::BADGE
                ));
            };
            let (fid, lid) = (
                host.app().filter.pane.source().id_at(0),
                host.app().filter.pane.source().id_at(230),
            );
            wait_badge(&mut host, fid);
            assert!(super::badge_description(host.app(), lid).is_none());

            host.runtime()
                .update(|app, tx| app.filter.pane.reveal_index(crate::icons::VIEW, 230, tx));
            assert!(host.run_until(PATIENCE, |h| {
                h.app()
                    .filter
                    .pane
                    .collection()
                    .visible_range()
                    .contains(&230)
            }));
            while host.turn() {}
            assert!(
                !host
                    .app()
                    .icons
                    .single
                    .pane
                    .collection()
                    .visible_range()
                    .contains(&230)
            );
            wait_badge(&mut host, lid);
        },
    );
}

#[test]
fn open_menu_refresh_preserves_submenu_scroll_drag_and_closes_removed_submenus() {
    hosted(
        "file_providers::tests",
        "open_menu_refresh_preserves_submenu_scroll_drag_and_closes_removed_submenus",
        |mut host| {
            let provs = vec![mk_prov("ex", "Ex")];
            let tall: Vec<_> = (0..45)
                .map(|i| Item::new(format!("a-{i}"), format!("E {i}")))
                .collect();
            let scroll_y = |h: &Offscreen, key: &str| {
                crate::test_support::view::all(&h.tree(), &|n| n["key"] == key)
                    .into_iter()
                    .next()
                    .and_then(|n| n["scroll"].as_array()?.get(1)?.as_f64())
                    .unwrap_or(0.0)
            };
            let refresh = |h: &mut Offscreen, om: &mut OpenMenu, acts: Vec<(usize, MenuAction)>| {
                let built = build_sections_and_leaves(&provs, acts);
                h.runtime()
                    .update(|app, _| assert!(om.refresh(&mut app.menu.state, 1, built)));
                while h.turn() {}
            };

            let mut om = OpenMenu::default();
            let init = om.begin(
                Some((vec!["/a".into()], false)),
                build_sections_and_leaves(&provs, Vec::new()),
            );
            let mut model = MenuModel::new()
                .section(Section::new([Item::new("open", "Open")]))
                .section(Section::new([Item::submenu(
                    "ow",
                    "OW",
                    [Section::new(tall)],
                )]));
            splice_provider_sections(&mut model, 1, init);
            host.runtime().update(move |app, _| {
                app.menu.state.open(
                    MenuTarget::Entry(EntryId::new(1)),
                    Point::new(20.0, 20.0),
                    model,
                );
                assert!(app.menu.state.open_submenu(&[1]));
            });
            while host.turn() {}
            let [x, y, w, bh] = el_rect(&mut host, "menu-item-ow-sub-scroll", None);
            for (dy, ph) in [(-120.0, GesturePhase::Began), (0.0, GesturePhase::Ended)] {
                host.runtime().wheel_event(
                    WheelEvent::new(0.0, dy)
                        .at(x + w / 2.0, y + bh / 2.0)
                        .phase(ph),
                );
            }
            while host.turn() {}
            let before = scroll_y(&host, "menu-item-ow-sub-scroll");
            assert!(before > 10.0);

            let [tx, ty, tw, th] =
                el_rect(&mut host, "thumb", Some("/menu-item-ow-sub-scrollbar/"));
            let (cx, cy) = (tx + tw / 2.0, ty + th / 2.0);
            host.runtime().pointer_move(cx, cy);
            host.runtime().pointer_down(cx, cy);
            host.turn();
            refresh(
                &mut host,
                &mut om,
                vec![
                    (0, act("i", "I", None, None)),
                    (
                        0,
                        act("av", "Av", None, Some(vec![act("o", "O", None, None)])),
                    ),
                ],
            );
            let after = scroll_y(&host, "menu-item-ow-sub-scroll");
            assert!(host.app().menu.state.submenu() == [3] && (after - before).abs() < 1.0);
            host.runtime().pointer_move(cx, cy + 40.0);
            host.turn();
            host.runtime().pointer_up(cx, cy + 40.0);
            while host.turn() {}
            assert!(scroll_y(&host, "menu-item-ow-sub-scroll") > after + 10.0);

            host.runtime()
                .update(|app, _| assert!(app.menu.state.open_submenu(&[2])));
            while host.turn() {}
            refresh(&mut host, &mut om, Vec::new());
            assert!(
                host.app().menu.state.submenu().is_empty()
                    && !host.runtime().elements().iter().any(|e| !e.exiting
                        && e.key.as_deref() == Some("menu-item-provider:0:av-sub-menu"))
            );
        },
    );
}
