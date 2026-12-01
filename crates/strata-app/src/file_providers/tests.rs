// SPDX-License-Identifier: MIT

use std::{
    collections::HashMap, fs, os::unix::fs::PermissionsExt, path::Path, rc::Rc, time::Instant,
};

use rune::{Key, KeyEvent, Mods, Pixels, Tx};
use strata_components::{
    context_menu::{ContextMenuState, Item, MenuIcon, MenuModel, MenuTarget, Section},
    contract::{EntryId, EntrySource, Point, Rect},
};
use strata_desktop::services::integration_catalog::Category;
use strata_fs::services::file_providers::{
    self as protocol, Decoration, Feedback, Manifest, MenuAction, OutcomeStatus, Placement,
    Registration, Reply,
};
use strata_kit::icons::IconName;

use super::{
    FileProviders, SHARED_HUB, category_icon,
    freshness::Freshness,
    hub::{
        Answer, Effect, Hub, Pending, Provider, TargetedEffect, activation_effect,
        activation_summary, disconnected_message,
    },
    menus::{
        OpenMenu, build_menu, build_sections_and_leaves, provider_icon, splice_provider_sections,
    },
    next_slot_id, shared_hub,
};

fn test_window(inbox: &crate::slots::Inbox<crate::App>) -> FileProviders {
    let slot_id = next_slot_id();
    let shared = shared_hub();
    shared
        .borrow_mut()
        .register_window(slot_id, inbox.later().downgrade());
    FileProviders {
        slot_id,
        shared,
        open_menu: OpenMenu::default(),
        presented: HashMap::new(),
        next_version: 0,
    }
}

fn dummy_provider(id: &str, name: &str) -> Provider {
    let registration = Registration {
        manifest: Manifest {
            version: 1,
            id: id.to_owned(),
            name: Some(name.to_owned()),
            icon: None,
            command: vec!["/bin/true".to_owned()],
            icons: Default::default(),
            category: None,
        },
        icons: Default::default(),
    };
    let mut provider = Provider::start(registration);
    provider.icons.insert("badge".to_owned(), Pixels::new());
    provider
}

fn action(
    id: &str,
    label: &str,
    context: Option<&str>,
    children: Option<Vec<MenuAction>>,
) -> MenuAction {
    MenuAction {
        id: id.to_owned(),
        label: label.to_owned(),
        icon: None,
        context: context.map(str::to_owned),
        children,
        placement: None,
    }
}

fn nested_fixture(token: &str) -> Vec<(usize, MenuAction)> {
    vec![
        (0, action("inspect", "Inspect test state", None, None)),
        (
            0,
            action(
                "availability",
                "Offline availability",
                None,
                Some(vec![
                    action("keep", "Keep test pin", Some(token), None),
                    action(
                        "details",
                        "Details",
                        None,
                        Some(vec![action("info", "Inspect nested state", None, None)]),
                    ),
                ]),
            ),
        ),
    ]
}

fn open_fixture_menu(providers: &[Provider]) -> (OpenMenu, ContextMenuState) {
    let key = (vec!["/work/todo.txt".to_owned()], false);
    let mut open_menu = OpenMenu::default();
    let sections = open_menu.begin(
        Some(key),
        build_sections_and_leaves(providers, nested_fixture("old-token")),
    );
    let mut model = MenuModel::new()
        .section(Section::new([Item::new("open", "Open")]))
        .section(Section::new([Item::new("cut", "Cut")]));
    splice_provider_sections(&mut model, 1, sections);
    let mut state = ContextMenuState::new();
    state.open(
        MenuTarget::Entry(EntryId::new(1)),
        Point::new(10.0, 10.0),
        model,
    );
    (open_menu, state)
}

#[test]
fn scoped_and_global_invalidations_gate_freshness_and_revisions() {
    let mut freshness = Freshness::default();
    let file_a = vec!["/work/sub/a.txt".to_owned()];
    let file_b = vec!["/other/b.txt".to_owned()];

    assert!(freshness.current(&file_a, 0));
    freshness.invalidate(Some(&["/work".to_owned()]), Some(3));
    assert!(!freshness.current(&file_a, 0));
    assert!(
        freshness.current(&file_b, 0),
        "unrelated roots remain current"
    );
    assert!(!freshness.accept(&file_a, Some(2)));
    assert!(freshness.accept(&file_a, Some(3)));
    assert!(freshness.accept(&file_b, None));

    let epoch = freshness.generation();
    freshness.invalidate(None, Some(5));
    assert!(!freshness.current(&file_b, epoch));
    assert!(!freshness.accept(&file_b, Some(4)));
    assert!(freshness.accept(&file_b, Some(5)));
}

#[test]
fn badges_sort_by_priority_descending_then_provider_id_ascending() {
    let inbox = crate::slots::Inbox::new();
    let mut state = test_window(&inbox);
    let mut example = dummy_provider("example", "Example Cloud");
    let mut beta = dummy_provider("beta", "beta");
    let path = "/work/todo.txt".to_owned();
    for (prov, prio) in [(&mut example, 0), (&mut beta, 2)] {
        prov.cache.insert(
            path.clone(),
            Answer {
                at: Instant::now(),
                generation: 0,
                value: Decoration {
                    path: path.clone(),
                    badge: Some("badge".to_owned()),
                    description: "Available offline".to_owned(),
                    priority: prio,
                },
            },
        );
    }
    state.shared.borrow_mut().hub.providers = vec![example, beta];

    let entry_id = EntryId::new(7);
    assert!(state.update_presentations(&[(entry_id, path.clone())]));
    let shown = state
        .presented
        .get(&entry_id)
        .expect("presented decoration");
    assert_eq!(
        shown.badge_key.as_ref().map(|(p, _)| p.as_str()),
        Some("beta"),
        "higher priority provider wins the drawn badge"
    );
    assert_eq!(
        shown.description,
        "beta: Available offline; example: Available offline"
    );
    let version = shown.version;
    assert!(!state.update_presentations(&[(entry_id, path)]));
    assert_eq!(state.presented[&entry_id].version, version);
}

#[test]
fn presented_skips_undecorated_rows_and_prunes_unseen_entries() {
    let inbox = crate::slots::Inbox::new();
    let mut state = test_window(&inbox);
    let mut provider = dummy_provider("example", "Example Cloud");
    let decorated_path = "/work/synced.txt".to_owned();
    provider.cache.insert(
        decorated_path.clone(),
        Answer {
            at: Instant::now(),
            generation: 0,
            value: Decoration {
                path: decorated_path.clone(),
                badge: Some("badge".to_owned()),
                description: "Synced".to_owned(),
                priority: 1,
            },
        },
    );
    state.shared.borrow_mut().hub.providers = vec![provider];

    let plain: Vec<(EntryId, String)> = (1..=100)
        .map(|n| (EntryId::new(n), format!("/work/plain-{n}")))
        .collect();
    assert!(!state.update_presentations(&plain));
    assert!(
        state.presented.is_empty(),
        "undecorated rows must not accumulate in presented"
    );

    let synced_id = EntryId::new(200);
    assert!(state.update_presentations(&[(synced_id, decorated_path)]));
    assert_eq!(state.presented.len(), 1);

    assert!(state.update_presentations(&plain));
    assert!(
        state.presented.is_empty(),
        "scrolled-away decorated rows must be pruned from presented"
    );
}

#[test]
fn open_menu_replaces_context_token_in_place_without_rebuilding() {
    let providers = vec![dummy_provider("example", "Example Cloud")];
    let (mut open_menu, mut menu_state) = open_fixture_menu(&providers);
    let built = build_sections_and_leaves(&providers, nested_fixture("new-token"));
    assert!(!open_menu.refresh(&mut menu_state, 1, built));
    let activated = open_menu
        .take_activation("provider:0:keep")
        .expect("leaf activation");
    assert_eq!(activated.context.as_deref(), Some("new-token"));
}

#[test]
fn open_menu_retains_nested_submenus_across_sibling_removal_and_renames() {
    let providers = vec![dummy_provider("example", "Example Cloud")];
    let (mut open_menu, mut menu_state) = open_fixture_menu(&providers);
    assert!(menu_state.open_submenu(&[2, 1]));

    let shifted_and_renamed = vec![(
        0,
        action(
            "availability",
            "Cloud availability",
            None,
            Some(vec![
                action("keep", "Keep test pin", Some("latest-token"), None),
                action(
                    "details",
                    "Updated details",
                    None,
                    Some(vec![action("info", "Inspect refreshed state", None, None)]),
                ),
            ]),
        ),
    )];
    let built = build_sections_and_leaves(&providers, shifted_and_renamed);
    assert!(open_menu.refresh(&mut menu_state, 1, built));
    assert_eq!(menu_state.submenu(), [1, 1]);
    assert_eq!(
        menu_state
            .model()
            .and_then(|m| m.item_at(&[1, 1, 0]))
            .map(|i| i.label.as_str()),
        Some("Inspect refreshed state")
    );
}

#[test]
fn partial_outcomes_and_disconnects_report_expected_feedback() {
    let mut partial = Reply {
        version: 1,
        id: Some(4),
        message: "One test pin accepted; another was rejected".to_owned(),
        outcome: Some(
            serde_json::from_value(serde_json::json!({
                "status": "partial",
                "accepted": 1,
                "total": 2,
                "job": "fixture-job-17"
            }))
            .expect("valid outcome"),
        ),
        feedback: Some(Feedback::Notice),
        ..Reply::default()
    };
    assert_eq!(partial.feedback(), Feedback::Dialog);
    assert_eq!(
        activation_summary("example", partial.clone()),
        "example: Partially accepted (1/2)\nJob: fixture-job-17\n\nOne test pin accepted; another was rejected"
    );

    partial.outcome.as_mut().expect("outcome").status = OutcomeStatus::Accepted;
    partial.outcome.as_mut().expect("outcome").accepted = Some(2);
    assert_eq!(
        activation_effect("example", "Example Cloud", partial),
        Some(Effect::Notice {
            heading: "Example Cloud".to_owned(),
            message: "One test pin accepted; another was rejected".to_owned(),
        })
    );
    assert_eq!(
        disconnected_message("example", true),
        "example: The provider disconnected before this action was sent."
    );

    let mut hub = Hub::new();
    hub.providers
        .push(dummy_provider("example", "Example Cloud"));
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
    assert_eq!(
        effects,
        vec![TargetedEffect {
            owner: 77,
            effect: Effect::Dialog(
                "example: The provider disconnected. The action may already have been accepted; check its state before retrying.".to_owned()
            ),
        }]
    );
    assert!(hub.pending.is_empty());
}

#[test]
fn reload_retires_providers_with_waiting_activations_and_clears_presentations() {
    crate::test_support::hosted(
        "file_providers::tests",
        "reload_retires_providers_with_waiting_activations_and_clears_presentations",
        |mut host| {
            let entry_id = EntryId::new(1);
            host.runtime().update(|app, _| {
                let owner = app.file_providers.slot_id;
                app.file_providers.presented.insert(
                    entry_id,
                    super::Presented {
                        version: 1,
                        badge_key: Some(("example".to_owned(), "badge".to_owned())),
                        badge: Some(Pixels::new()),
                        description: "example: Available offline".to_owned(),
                    },
                );
                {
                    let mut shared = app.file_providers.shared.borrow_mut();
                    shared
                        .hub
                        .providers
                        .push(dummy_provider("example", "Example Cloud"));
                    shared.hub.pending.insert(42, Pending::Activate(0, owner));
                }
                app.file_providers.ensure_started();
                let first_token = app
                    .file_providers
                    .shared
                    .borrow()
                    .timer
                    .clone()
                    .expect("initial timer armed");
                app.file_providers.shared.borrow_mut().stop_timer();
                assert!(!first_token.get(), "stopped timer token is cancelled");
                super::reload(app);
                let second_token = app
                    .file_providers
                    .shared
                    .borrow()
                    .timer
                    .clone()
                    .expect("reload rearms timer");
                assert!(second_token.get());
                assert!(!Rc::ptr_eq(&first_token, &second_token));
            });
            assert!(
                host.app()
                    .file_providers
                    .shared
                    .borrow()
                    .hub
                    .providers
                    .is_empty()
            );
            assert_eq!(
                host.app().file_providers.shared.borrow().hub.retiring.len(),
                1
            );
            assert_eq!(
                host.app().file_providers.presented[&entry_id].description,
                ""
            );
            assert!(
                host.app().file_providers.presented[&entry_id]
                    .badge
                    .is_none()
            );
        },
    );
}

#[test]
fn hub_is_shared_per_process_survives_sibling_close_and_tears_down_on_last_window() {
    let inbox_a = crate::slots::Inbox::new();
    let inbox_b = crate::slots::Inbox::new();
    let window_a = test_window(&inbox_a);
    let mut window_b = test_window(&inbox_b);

    assert!(
        Rc::ptr_eq(&window_a.shared, &window_b.shared),
        "multiple windows must share one process-wide file-provider hub"
    );

    let path = "/work/shared.txt".to_owned();
    let mut provider = dummy_provider("example", "Example Cloud");
    provider.cache.insert(
        path.clone(),
        Answer {
            at: Instant::now(),
            generation: 0,
            value: Decoration {
                path: path.clone(),
                badge: Some("badge".to_owned()),
                description: "Synced".to_owned(),
                priority: 1,
            },
        },
    );
    window_a.shared.borrow_mut().hub.providers.push(provider);
    window_a.ensure_started();
    let timer_token = window_a
        .shared
        .borrow()
        .timer
        .clone()
        .expect("shared timer armed");

    window_b.ensure_started();
    assert!(
        Rc::ptr_eq(
            &timer_token,
            window_b
                .shared
                .borrow()
                .timer
                .as_ref()
                .expect("timer still armed")
        ),
        "a second window must reuse the running shared hub timer"
    );
    assert!(
        window_b.update_presentations(&[(EntryId::new(10), path.clone())]),
        "second window reads decorations cached in the shared hub"
    );
    assert_eq!(
        window_b.presented[&EntryId::new(10)].description,
        "example: Synced"
    );

    // Closing window A while window B stays open keeps the hub, providers, and timer alive.
    drop(window_a);
    drop(inbox_a);
    assert!(
        timer_token.get(),
        "shared timer must stay active while another window remains open"
    );
    assert_eq!(
        window_b.shared.borrow().hub.providers.len(),
        1,
        "shared providers must survive closing one window"
    );
    assert!(
        SHARED_HUB.with(|cell| cell.borrow().upgrade().is_some()),
        "shared hub stays registered while a window holds it"
    );

    // Closing the last window cancels the timer and drops the process-wide hub cleanly.
    drop(window_b);
    drop(inbox_b);
    assert!(
        !timer_token.get(),
        "closing the last window must cancel the shared timer"
    );
    assert!(
        SHARED_HUB.with(|cell| cell.borrow().upgrade().is_none()),
        "shared hub must drop once the last window closes"
    );
}

#[test]
fn reload_clears_presentations_in_sibling_windows_and_activation_routes_to_owner() {
    crate::test_support::hosted(
        "file_providers::tests",
        "reload_clears_presentations_in_sibling_windows_and_activation_routes_to_owner",
        |mut host| {
            let sibling_inbox = crate::slots::Inbox::new();
            let sibling = test_window(&sibling_inbox);
            assert!(
                Rc::ptr_eq(&host.app().file_providers.shared, &sibling.shared),
                "sibling shares the hosted window's hub"
            );

            // Activation reply targets only its originating window.
            let owner_id = host.app().file_providers.slot_id;
            let sibling_id = sibling.slot_id;
            let live = host.app().file_providers.shared.borrow_mut().live_windows();
            super::dispatch_effects(
                vec![TargetedEffect {
                    owner: owner_id,
                    effect: Effect::Dialog("owner-only".to_owned()),
                }],
                &live,
            );
            assert!(
                sibling_inbox.is_empty(),
                "sibling window must not receive another window's activation feedback"
            );

            // Reload from the hosted window queues presentation clearing on the sibling window.
            host.runtime().update(|app, _| {
                super::reload(app);
            });
            assert!(
                !sibling_inbox.is_empty(),
                "reload must queue presentation clearing for open sibling windows"
            );

            // Activation feedback for a closed window is dropped rather than misrouted.
            drop(sibling);
            let live_after_close = host.app().file_providers.shared.borrow_mut().live_windows();
            assert_eq!(live_after_close.len(), 1);
            assert_eq!(live_after_close[0].0, owner_id);
            while host.turn() {}
            let owner_later = crate::shell::window_later(host.app()).downgrade();
            assert!(!owner_later.is_pending());
            super::dispatch_effects(
                vec![TargetedEffect {
                    owner: sibling_id,
                    effect: Effect::Dialog("closed-owner".to_owned()),
                }],
                &live_after_close,
            );
            assert!(
                !owner_later.is_pending(),
                "feedback for a closed window must not be misrouted to a surviving window"
            );
        },
    );
}

#[test]
fn provider_descriptions_appear_on_entry_accesskit_nodes_and_clear_on_withdrawal() {
    crate::test_support::hosted(
        "file_providers::tests",
        "provider_descriptions_appear_on_entry_accesskit_nodes_and_clear_on_withdrawal",
        |mut host| {
            let folder = crate::test_support::fixture();
            let todo_path = folder.path().join("todo.txt");
            let todo_loc = strata_core::model::Location::local(&todo_path);
            host.app()
                .open(strata_core::model::Location::local(folder.path()));
            assert!(host.run_until(crate::test_support::PATIENCE, |h| {
                h.app().columns.listing(0).is_some_and(|c| !c.is_empty())
            }));
            while host.turn() {}
            let entry_id = crate::shell::known_id(host.app(), &todo_loc).expect("todo.txt id");
            let todo_desc = |host: &mut crate::host::offscreen::Offscreen| {
                let tree = host.runtime().accessibility_tree();
                tree.nodes
                    .iter()
                    .find(|(_, n)| n.label() == Some("todo.txt"))
                    .and_then(|(_, n)| n.description().map(str::to_owned))
            };
            let base = todo_desc(&mut host).expect("base description");
            assert!(base.starts_with("File"), "unexpected base: {base}");

            host.runtime().update(|app, _| {
                app.file_providers.next_version += 1;
                let version = app.file_providers.next_version;
                app.file_providers.presented.insert(
                    entry_id,
                    super::Presented {
                        version,
                        badge_key: Some(("example".to_owned(), "badge".to_owned())),
                        badge: Some(Pixels::new()),
                        description: "example: Available offline".to_owned(),
                    },
                );
            });
            host.turn();
            assert_eq!(
                todo_desc(&mut host).as_deref(),
                Some(format!("{base}, example: Available offline").as_str())
            );

            host.runtime().update(|app, _| {
                app.file_providers.clear_all_presentations();
            });
            host.turn();
            assert_eq!(todo_desc(&mut host).as_deref(), Some(base.as_str()));
        },
    );
}

#[test]
fn hub_messages_localize_outcomes_and_disconnects_in_french() {
    crate::test_support::hosted_after(
        "file_providers::tests",
        "hub_messages_localize_outcomes_and_disconnects_in_french",
        || {
            let file = strata_core::storage::config_directory().join("settings.toml");
            std::fs::create_dir_all(file.parent().expect("settings dir")).expect("create dir");
            std::fs::write(file, "language = \"fr\"\n").expect("write settings");
        },
        |_host| {
            let empty = Reply::default();
            assert_eq!(
                activation_summary("cloud", empty.clone()),
                rust_i18n::t!(
                    "%{provider}: The provider did not report an outcome.",
                    locale = "fr",
                    provider = "cloud"
                )
            );

            let unknown = Reply {
                message: "details".to_owned(),
                outcome: Some(
                    serde_json::from_value(serde_json::json!({
                        "status": "unknown",
                        "accepted": 2,
                        "total": 5,
                        "job": "job-9"
                    }))
                    .expect("valid outcome"),
                ),
                ..empty
            };
            let summary = activation_summary("cloud", unknown);
            let fr_unknown = rust_i18n::t!("Outcome unknown", locale = "fr");
            let fr_job = rust_i18n::t!("Job: %{job}", locale = "fr", job = "job-9");
            assert!(summary.contains(fr_unknown.as_ref()), "{summary}");
            assert!(summary.contains(fr_job.as_ref()), "{summary}");
            assert!(summary.contains("2/5"), "{summary}");

            assert_eq!(
                disconnected_message("cloud", true),
                rust_i18n::t!(
                    "%{provider}: The provider disconnected before this action was sent.",
                    locale = "fr",
                    provider = "cloud"
                )
            );
            assert_eq!(
                disconnected_message("cloud", false),
                rust_i18n::t!(
                    "%{provider}: The provider disconnected. The action may already have been accepted; check its state before retrying.",
                    locale = "fr",
                    provider = "cloud"
                )
            );
        },
    );
}

fn assert_open_menu_cleared(providers: &mut FileProviders, context: &str) {
    assert!(providers.open_menu.key().is_none(), "{context}");
    assert!(
        providers
            .open_menu
            .take_activation("provider:0:keep")
            .is_none(),
        "{context}"
    );
}

#[test]
fn reload_before_first_poll_spawns_one_discovery_and_clears_open_menus_across_windows() {
    use std::sync::atomic::Ordering;

    crate::test_support::in_own_process(
        "file_providers::tests::reload_before_first_poll_spawns_one_discovery_and_clears_open_menus_across_windows",
        &[],
        || {
            let ui = crate::startup::UiThread::claim().expect("UI thread");
            let settings = crate::startup::load_settings();
            let mut app = crate::App::new(&ui, settings);
            let mut sibling = crate::App::new(&ui, crate::shell::share_settings(&app));

            let providers = vec![dummy_provider("example", "Example Cloud")];
            let key = (vec!["/work/todo.txt".to_owned()], false);
            for window in [&mut app, &mut sibling] {
                let built = build_sections_and_leaves(&providers, nested_fixture("tok"));
                window
                    .file_providers
                    .open_menu
                    .begin(Some(key.clone()), built);
                assert!(window.file_providers.open_menu.key().is_some());
            }

            assert!(!app.file_providers.shared.borrow().started);
            assert_eq!(super::hub::DISCOVERY_SPAWNS.load(Ordering::Relaxed), 0);

            super::reload(&mut app);
            let spawns = super::hub::DISCOVERY_SPAWNS.load(Ordering::Relaxed);
            assert_eq!(
                spawns, 1,
                "reload before first poll must spawn only one discovery thread"
            );
            assert!(app.file_providers.shared.borrow().started);
            assert_open_menu_cleared(&mut app.file_providers, "requesting window");

            let mut sibling_host =
                crate::host::offscreen::Offscreen::from_app(ui, sibling, (800.0, 600.0));
            while sibling_host.turn() {}
            assert_open_menu_cleared(&mut sibling_host.app_mut().file_providers, "sibling window");
            assert_eq!(
                super::hub::DISCOVERY_SPAWNS.load(Ordering::Relaxed),
                1,
                "subsequent poll must not spawn an extra discovery"
            );
        },
    );
}

const PYTHON_PROVIDER_SCRIPT: &str = r#"import json, sys
from pathlib import Path
pid, actions_raw, log_path = sys.argv[1], sys.argv[2], Path(sys.argv[3])
actions = json.loads(actions_raw)
for line in sys.stdin:
    req = json.loads(line)
    method = req.get("method")
    if method == "menu":
        reply = {"version": 1, "id": req["id"], "actions": actions}
    elif method == "activate":
        with log_path.open("a", encoding="utf-8") as fh:
            fh.write(f"{pid}:{req.get('action')}:{req.get('context')}\n")
        reply = {
            "version": 1,
            "id": req["id"],
            "outcome": {"status": "accepted"},
            "feedback": "notice",
            "message": "ok",
        }
    else:
        reply = {"version": 1, "id": req["id"], "decorations": []}
    sys.stdout.write(json.dumps(reply) + "\n")
    sys.stdout.flush()
"#;

struct ScriptProvider<'a> {
    id: &'a str,
    name: &'a str,
    actions: serde_json::Value,
    log_path: &'a Path,
}

fn install_script_provider(root: &Path, spec: ScriptProvider<'_>) {
    let dir = root.join(spec.id);
    fs::create_dir_all(&dir).expect("provider dir");
    let manifest = serde_json::json!({
        "version": 1,
        "id": spec.id,
        "name": spec.name,
        "command": [
            "/usr/bin/python3",
            "-u",
            "-c",
            PYTHON_PROVIDER_SCRIPT,
            spec.id,
            spec.actions.to_string(),
            spec.log_path.to_string_lossy(),
        ],
        "icons": {},
    });
    let manifest_path = dir.join("provider.json");
    fs::write(&manifest_path, manifest.to_string()).expect("write manifest");
    fs::set_permissions(&manifest_path, fs::Permissions::from_mode(0o600)).expect("chmod manifest");
}

fn two_offscreen_windows() -> (
    crate::host::offscreen::Offscreen,
    crate::host::offscreen::Offscreen,
) {
    let ui = crate::startup::UiThread::claim().expect("UI thread");
    let settings = crate::startup::load_settings();
    let app_a = crate::App::new(&ui, settings);
    let app_b = crate::App::new(&ui, crate::shell::share_settings(&app_a));
    (
        crate::host::offscreen::Offscreen::from_app(ui, app_a, (900.0, 650.0)),
        crate::host::offscreen::Offscreen::from_app(ui, app_b, (900.0, 650.0)),
    )
}

fn wait_for_providers(host: &mut crate::host::offscreen::Offscreen) {
    assert!(host.run_until(crate::test_support::PATIENCE, |h| {
        !h.app()
            .file_providers
            .shared
            .borrow()
            .hub
            .providers
            .is_empty()
    }));
    while host.turn() {}
}

fn provider_actions_in_menu(app: &crate::App) -> Vec<(String, String)> {
    let Some(model) = app.menu.state.model() else {
        return Vec::new();
    };
    model
        .sections
        .iter()
        .flat_map(|section| &section.items)
        .filter(|item| super::menus::is_provider_action(&item.action))
        .map(|item| (item.action.to_string(), item.label.clone()))
        .collect()
}

fn flat_item_index(app: &crate::App, action: &str) -> Option<usize> {
    app.menu
        .state
        .model()?
        .sections
        .iter()
        .flat_map(|section| &section.items)
        .position(|item| item.action.as_ref() == action)
}

fn open_fixture_folder_and_todo_id(
    host: &mut crate::host::offscreen::Offscreen,
    folder: &Path,
) -> EntryId {
    let todo_loc = strata_core::model::Location::local(folder.join("todo.txt"));
    host.app().open(strata_core::model::Location::local(folder));
    assert!(host.run_until(crate::test_support::PATIENCE, |h| {
        h.app().columns.listing(0).is_some_and(|c| !c.is_empty())
    }));
    while host.turn() {}
    crate::shell::known_id(host.app(), &todo_loc).expect("todo.txt id")
}

fn open_entry_menu(host: &mut crate::host::offscreen::Offscreen, entry_id: EntryId) {
    let request = crate::menus::Request {
        depth: 0,
        entry: Some(entry_id),
        anchor: Rect::new(10.0, 10.0, 0.0, 0.0),
    };
    host.runtime()
        .update(move |app: &mut crate::App, tx: &mut Tx| crate::menus::open(app, request, tx));
    while host.turn() {}
}

fn click_menu_element(host: &mut crate::host::offscreen::Offscreen, key: &str) {
    while host.turn() {}
    let [x, y, w, h] = host
        .runtime()
        .elements()
        .iter()
        .find(|el| !el.exiting && el.key.as_deref() == Some(key))
        .unwrap_or_else(|| panic!("menu element `{key}` not found"))
        .visible;
    let (cx, cy) = (x + w / 2.0, y + h / 2.0);
    host.runtime().pointer_move(cx, cy);
    host.runtime().pointer_down(cx, cy);
    host.turn();
    host.runtime().pointer_up(cx, cy);
    while host.turn() {}
}

fn press_escape(host: &mut crate::host::offscreen::Offscreen) {
    host.runtime().key(KeyEvent {
        key: Key::Escape,
        mods: Mods::default(),
    });
    while host.turn() {}
}

#[test]
fn reload_in_sibling_window_strips_stale_provider_items_and_repopulates_open_menu() {
    crate::test_support::in_own_process(
        "file_providers::tests::reload_in_sibling_window_strips_stale_provider_items_and_repopulates_open_menu",
        &[],
        || {
            let folder = crate::test_support::fixture();
            let log_path = folder.path().join("activations.log");
            let providers_root = protocol::config_root().expect("isolated providers root");
            install_script_provider(
                &providers_root,
                ScriptProvider {
                    id: "oldcloud",
                    name: "Old Cloud",
                    actions: serde_json::json!([
                        {"id": "old-act", "label": "Old Cloud Action", "context": "old-ctx"},
                        {
                            "id": "old-sub",
                            "label": "Old Submenu",
                            "children": [{"id": "old-leaf", "label": "Old Leaf"}],
                        },
                    ]),
                    log_path: &log_path,
                },
            );

            let (mut host_a, mut host_b) = two_offscreen_windows();
            let todo_id = open_fixture_folder_and_todo_id(&mut host_b, folder.path());
            open_entry_menu(&mut host_b, todo_id);
            assert!(
                host_b.run_until(crate::test_support::PATIENCE, |h| {
                    provider_actions_in_menu(h.app())
                        .iter()
                        .any(|(a, _)| a == "provider:0:old-act")
                }),
                "initial provider menu items must populate Window B's open context menu"
            );

            let sub_index =
                flat_item_index(host_b.app(), "provider:0:old-sub").expect("old-sub index");
            host_b
                .runtime()
                .update(move |app, _| assert!(app.menu.state.open_submenu(&[sub_index])));
            host_b.turn();
            assert_eq!(host_b.app().menu.state.submenu(), &[sub_index]);

            // Remove oldcloud and reload from Window A: Window B immediately drops stale items.
            fs::remove_dir_all(providers_root.join("oldcloud")).expect("remove oldcloud");
            host_a.runtime().update(|app, _| {
                let _ = super::reload(app);
            });
            host_b.turn();

            assert!(host_b.app().menu.state.is_open());
            assert!(host_b.app().file_providers.open_menu.key().is_some());
            assert!(provider_actions_in_menu(host_b.app()).is_empty());
            assert!(host_b.app().menu.state.submenu().is_empty());
            assert!(
                host_b
                    .app_mut()
                    .file_providers
                    .open_menu
                    .take_activation("provider:0:old-act")
                    .is_none()
            );

            // Install newcloud and reload from Window A: Window B's open menu repopulates.
            install_script_provider(
                &providers_root,
                ScriptProvider {
                    id: "newcloud",
                    name: "New Cloud",
                    actions: serde_json::json!([
                        {"id": "new-act", "label": "New Cloud Action", "context": "new-ctx"},
                    ]),
                    log_path: &log_path,
                },
            );
            host_a.runtime().update(|app, _| {
                let _ = super::reload(app);
            });
            assert!(host_b.run_until(crate::test_support::PATIENCE, |h| {
                provider_actions_in_menu(h.app())
                    == vec![(
                        "provider:0:new-act".to_owned(),
                        "New Cloud Action".to_owned(),
                    )]
            }));

            click_menu_element(&mut host_b, "menu-item-provider:0:new-act");
            assert!(!host_b.app().menu.state.is_open());
            assert!(host_b.app().file_providers.open_menu.key().is_none());
            assert!(host_b.run_until(crate::test_support::PATIENCE, |_| {
                fs::read_to_string(&log_path)
                    .is_ok_and(|text| text.contains("newcloud:new-act:new-ctx"))
            }));
        },
    );
}

#[test]
fn reload_returns_whether_calling_window_needs_redraw() {
    crate::test_support::in_own_process(
        "file_providers::tests::reload_returns_whether_calling_window_needs_redraw",
        &[],
        || {
            let folder = crate::test_support::fixture();
            let log_path = folder.path().join("activations.log");
            let providers_root = protocol::config_root().expect("isolated providers root");
            install_script_provider(
                &providers_root,
                ScriptProvider {
                    id: "oldcloud",
                    name: "Old Cloud",
                    actions: serde_json::json!([
                        {"id": "old-act", "label": "Old Cloud Action", "context": "old-ctx"},
                    ]),
                    log_path: &log_path,
                },
            );

            let ui = crate::startup::UiThread::claim().expect("UI thread");
            let app = crate::App::new(&ui, crate::startup::load_settings());
            let mut host = crate::host::offscreen::Offscreen::from_app(ui, app, (900.0, 650.0));
            let todo_id = open_fixture_folder_and_todo_id(&mut host, folder.path());
            open_entry_menu(&mut host, todo_id);
            assert!(host.run_until(crate::test_support::PATIENCE, |h| {
                provider_actions_in_menu(h.app())
                    .iter()
                    .any(|(a, _)| a == "provider:0:old-act")
            }));

            fs::remove_dir_all(providers_root.join("oldcloud")).expect("remove oldcloud");
            assert!(
                super::reload(host.app_mut()),
                "reload must report true when stripping provider sections from the calling window's open menu"
            );
            assert!(provider_actions_in_menu(host.app()).is_empty());
            assert!(
                !super::reload(host.app_mut()),
                "reload must report false when the calling window has no visible provider state to clear"
            );
        },
    );
}

#[test]
fn dismissing_open_menu_before_or_during_reload_clears_watcher_and_prevents_repopulation() {
    crate::test_support::in_own_process(
        "file_providers::tests::dismissing_open_menu_before_or_during_reload_clears_watcher_and_prevents_repopulation",
        &[],
        || {
            let folder = crate::test_support::fixture();
            let log_path = folder.path().join("activations.log");
            let providers_root = protocol::config_root().expect("isolated providers root");
            install_script_provider(
                &providers_root,
                ScriptProvider {
                    id: "newcloud",
                    name: "New Cloud",
                    actions: serde_json::json!([
                        {"id": "new-act", "label": "New Cloud Action", "context": "new-ctx"},
                    ]),
                    log_path: &log_path,
                },
            );

            let (mut host_a, mut host_b) = two_offscreen_windows();
            let todo_id = open_fixture_folder_and_todo_id(&mut host_b, folder.path());

            // Case 1: menu dismissed before reload clears open_menu immediately.
            open_entry_menu(&mut host_b, todo_id);
            assert!(host_b.app().file_providers.open_menu.key().is_some());
            press_escape(&mut host_b);
            assert!(!host_b.app().menu.state.is_open());
            assert!(host_b.app().file_providers.open_menu.key().is_none());
            host_a.runtime().update(|app, _| {
                let _ = super::reload(app);
            });
            wait_for_providers(&mut host_b);
            assert!(!host_b.app().menu.state.is_open());
            assert!(host_b.app().file_providers.open_menu.key().is_none());

            // Case 2: menu dismissed while reload is in flight is not repopulated after discovery.
            open_entry_menu(&mut host_b, todo_id);
            assert!(host_b.run_until(crate::test_support::PATIENCE, |h| {
                provider_actions_in_menu(h.app())
                    .iter()
                    .any(|(a, _)| a == "provider:0:new-act")
            }));
            host_a.runtime().update(|app, _| {
                let _ = super::reload(app);
            });
            host_b.turn();
            assert!(host_b.app().menu.state.is_open());
            press_escape(&mut host_b);
            assert!(!host_b.app().menu.state.is_open());
            assert!(host_b.app().file_providers.open_menu.key().is_none());
            wait_for_providers(&mut host_b);
            assert!(!host_b.app().menu.state.is_open());
            assert!(host_b.app().file_providers.open_menu.key().is_none());
        },
    );
}

fn png_bytes(rgba: [u8; 4]) -> Vec<u8> {
    let img = image::RgbaImage::from_pixel(4, 4, image::Rgba(rgba));
    let mut out = std::io::Cursor::new(Vec::new());
    img.write_to(&mut out, image::ImageFormat::Png)
        .expect("encode png");
    out.into_inner()
}

fn provider_with_manifest(
    id: &str,
    name: &str,
    icon: Option<&str>,
    category: Option<&str>,
    icons: &[(&str, [u8; 4])],
) -> Provider {
    let manifest_icons = icons
        .iter()
        .map(|(k, _)| ((*k).to_owned(), format!("{k}.png")))
        .collect();
    let decoded = icons
        .iter()
        .map(|(k, rgba)| ((*k).to_owned(), png_bytes(*rgba)))
        .collect();
    Provider::start(Registration {
        manifest: Manifest {
            version: 1,
            id: id.to_owned(),
            name: Some(name.to_owned()),
            icon: icon.map(str::to_owned),
            command: vec!["/bin/true".to_owned()],
            icons: manifest_icons,
            category: category.map(str::to_owned),
        },
        icons: decoded,
    })
}

fn action_with_icon(
    id: &str,
    label: &str,
    icon: Option<&str>,
    placement: Option<Placement>,
    children: Option<Vec<MenuAction>>,
) -> MenuAction {
    MenuAction {
        id: id.to_owned(),
        label: label.to_owned(),
        icon: icon.map(str::to_owned),
        context: None,
        children,
        placement,
    }
}

fn has_live_menu_descendant(
    host: &mut crate::host::offscreen::Offscreen,
    ancestor_key: &str,
    child_key: &str,
) -> bool {
    let segment = format!("/{ancestor_key}/");
    host.runtime().elements().iter().any(|el| {
        !el.exiting
            && el.key.as_deref() == Some(child_key)
            && (el.path.contains(&segment) || el.path.starts_with(&format!("{ancestor_key}/")))
    })
}

fn open_background_menu(host: &mut crate::host::offscreen::Offscreen) {
    let request = crate::menus::Request {
        depth: 0,
        entry: None,
        anchor: Rect::new(10.0, 10.0, 0.0, 0.0),
    };
    host.runtime()
        .update(move |app: &mut crate::App, tx: &mut Tx| crate::menus::open(app, request, tx));
    while host.turn() {}
}

#[test]
fn provider_menu_attaches_heading_action_and_submenu_png_icons_and_refreshes_on_change() {
    let mut providers = vec![
        provider_with_manifest(
            "mockcloud",
            "MockCloud Sync",
            Some("logo"),
            Some("cloud"),
            &[
                ("logo", [0x11, 0x55, 0xff, 0xff]),
                ("ok", [0x22, 0xcc, 0x44, 0xff]),
                ("sync", [0xee, 0x99, 0x11, 0xff]),
                ("sub", [0xaa, 0x33, 0xcc, 0xff]),
            ],
        ),
        provider_with_manifest("plain", "Plain Provider", None, Some("other"), &[]),
    ];
    assert_eq!(providers[0].category, Some(Category::Cloud));
    let logo_px = providers[0]
        .heading_icon
        .clone()
        .expect("manifest.icon decoded");
    let ok_px = providers[0].icons["ok"].clone();
    let sync_px = providers[0].icons["sync"].clone();
    let sub_px = providers[0].icons["sub"].clone();

    let result = vec![
        (
            0,
            action_with_icon("sync", "Sync Now", Some("ok"), None, None),
        ),
        (
            0,
            action_with_icon(
                "more",
                "More",
                Some("sub"),
                None,
                Some(vec![action_with_icon(
                    "deep",
                    "Deep Sync",
                    Some("sync"),
                    None,
                    None,
                )]),
            ),
        ),
        (
            0,
            action_with_icon("missing", "Missing", Some("nope"), None, None),
        ),
        (1, action_with_icon("plain-act", "Plain", None, None, None)),
    ];
    let (sections, _) = build_sections_and_leaves(&providers, result.clone());
    assert_eq!(sections.len(), 2);
    assert_eq!(sections[0].icon, Some(MenuIcon::Pixels(logo_px.clone())));
    assert_eq!(sections[0].items[0].icon, Some(MenuIcon::Pixels(ok_px)));
    assert_eq!(sections[0].items[1].icon, Some(MenuIcon::Pixels(sub_px)));
    assert_eq!(
        sections[0].items[1].submenu.as_ref().expect("submenu")[0].items[0].icon,
        Some(MenuIcon::Pixels(sync_px.clone()))
    );
    assert_eq!(sections[0].items[2].icon, None);
    assert_eq!(sections[1].icon, None);

    // OpenMenu::refresh skips unchanged icons, but rebuilds on action or heading icon changes.
    let key = (vec!["/work/todo.txt".to_owned()], false);
    let mut open_menu = OpenMenu::default();
    let initial = open_menu.begin(
        Some(key),
        build_sections_and_leaves(&providers, result.clone()),
    );
    let mut model = MenuModel::new().section(Section::new([Item::new("open", "Open")]));
    splice_provider_sections(&mut model, 1, initial);
    let mut menu_state = ContextMenuState::new();
    menu_state.open(
        MenuTarget::Entry(EntryId::new(1)),
        Point::new(0.0, 0.0),
        model,
    );

    assert!(
        !open_menu.refresh(
            &mut menu_state,
            1,
            build_sections_and_leaves(&providers, result.clone()),
        ),
        "identical icons must not rebuild the open menu"
    );

    let mut swapped_action = result.clone();
    swapped_action[0].1.icon = Some("sync".to_owned());
    assert!(
        open_menu.refresh(
            &mut menu_state,
            1,
            build_sections_and_leaves(&providers, swapped_action.clone()),
        ),
        "changing an action icon must refresh the open menu"
    );
    assert_eq!(
        menu_state.model().expect("model").sections[1].items[0].icon,
        Some(MenuIcon::Pixels(sync_px))
    );

    providers[0].heading_icon = None;
    assert!(
        open_menu.refresh(
            &mut menu_state,
            1,
            build_sections_and_leaves(&providers, swapped_action),
        ),
        "changing a provider heading icon must refresh the open menu"
    );
    assert_eq!(menu_state.model().expect("model").sections[1].icon, None);
}

#[test]
fn send_to_submenus_and_entries_use_manifest_icon_or_category_fallbacks() {
    let cases = [
        (Some("cloud"), Some(Category::Cloud), IconName::Cloud),
        (
            Some("devices"),
            Some(Category::Devices),
            IconName::Smartphone,
        ),
        (
            Some("version-control"),
            Some(Category::VersionControl),
            IconName::GitBranch,
        ),
        (Some("other"), Some(Category::Other), IconName::Blocks),
        (None, None, IconName::Blocks),
        (Some("future-kind"), None, IconName::Blocks),
    ];
    for (raw, expected_cat, expected_icon) in cases {
        let provider = provider_with_manifest("p", "Provider", None, raw, &[]);
        assert_eq!(provider.category, expected_cat, "category {raw:?}");
        assert_eq!(category_icon(provider.category), expected_icon);
        assert_eq!(provider_icon(&provider), MenuIcon::Named(expected_icon));

        let (sections, send_to, _) = build_menu(
            std::slice::from_ref(&provider),
            vec![(
                0,
                action_with_icon("phone", "Pixel", None, Some(Placement::SendTo), None),
            )],
            true,
        );
        assert!(sections.is_empty());
        assert_eq!(send_to.len(), 1);
        assert_eq!(
            send_to[0].icon,
            Some(MenuIcon::Named(expected_icon)),
            "Send to submenu fallback for category {raw:?}"
        );
    }

    // Manifest icon overrides category fallback on Send to… submenus and bare SendToEntry leaves,
    // while an explicit action icon wins on SendToEntry leaves.
    let branded = provider_with_manifest(
        "branded",
        "Branded Share",
        Some("logo"),
        Some("devices"),
        &[
            ("logo", [0x11, 0x22, 0x33, 0xff]),
            ("entry", [0xaa, 0xbb, 0xcc, 0xff]),
        ],
    );
    let logo_px = branded.heading_icon.clone().expect("logo");
    let entry_px = branded.icons["entry"].clone();

    let (_, send_to_sub, _) = build_menu(
        std::slice::from_ref(&branded),
        vec![(
            0,
            action_with_icon("dev", "Phone", None, Some(Placement::SendTo), None),
        )],
        true,
    );
    assert_eq!(send_to_sub[0].icon, Some(MenuIcon::Pixels(logo_px.clone())));

    let (_, send_to_bare_entry, _) = build_menu(
        std::slice::from_ref(&branded),
        vec![(
            0,
            action_with_icon("open", "Branded", None, Some(Placement::SendToEntry), None),
        )],
        true,
    );
    assert!(send_to_bare_entry[0].submenu.is_none());
    assert_eq!(send_to_bare_entry[0].icon, Some(MenuIcon::Pixels(logo_px)));

    let (_, send_to_icon_entry, _) = build_menu(
        std::slice::from_ref(&branded),
        vec![(
            0,
            action_with_icon(
                "open",
                "Branded",
                Some("entry"),
                Some(Placement::SendToEntry),
                None,
            ),
        )],
        true,
    );
    assert_eq!(send_to_icon_entry[0].icon, Some(MenuIcon::Pixels(entry_px)));

    // Without Send to…, SendTo actions degrade to inline sections with manifest heading icon only.
    let unbranded_devices =
        provider_with_manifest("kde", "KDE Connect", None, Some("devices"), &[]);
    let (fallback_sections, fallback_send_to, _) = build_menu(
        std::slice::from_ref(&unbranded_devices),
        vec![(
            0,
            action_with_icon("phone", "Pixel", None, Some(Placement::SendTo), None),
        )],
        false,
    );
    assert!(fallback_send_to.is_empty());
    assert_eq!(fallback_sections.len(), 1);
    assert_eq!(fallback_sections[0].icon, None);
    assert_eq!(fallback_sections[0].items[0].icon, None);
}

#[test]
fn offscreen_context_menu_renders_provider_heading_and_action_png_icons() {
    crate::test_support::in_own_process(
        "file_providers::tests::offscreen_context_menu_renders_provider_heading_and_action_png_icons",
        &[],
        || {
            let folder = crate::test_support::fixture();
            let log_path = folder.path().join("activations.log");
            let providers_root = protocol::config_root().expect("isolated providers root");
            let dir = providers_root.join("mockcloud");
            fs::create_dir_all(&dir).expect("provider dir");
            for (file, rgba) in [
                ("logo.png", [0x22, 0x88, 0xff, 0xff]),
                ("ok.png", [0x22, 0xcc, 0x66, 0xff]),
            ] {
                let path = dir.join(file);
                fs::write(&path, png_bytes(rgba)).expect("write png");
                fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).expect("chmod png");
            }
            let actions = serde_json::json!([
                {"id": "sync", "label": "Sync Now", "icon": "ok"},
                {"id": "plain", "label": "Plain Action"},
            ]);
            let manifest = serde_json::json!({
                "version": 1,
                "id": "mockcloud",
                "name": "MockCloud Sync",
                "icon": "logo",
                "category": "cloud",
                "command": [
                    "/usr/bin/python3",
                    "-u",
                    "-c",
                    PYTHON_PROVIDER_SCRIPT,
                    "mockcloud",
                    actions.to_string(),
                    log_path.to_string_lossy(),
                ],
                "icons": {"logo": "logo.png", "ok": "ok.png"},
            });
            let manifest_path = dir.join("provider.json");
            fs::write(&manifest_path, manifest.to_string()).expect("write manifest");
            fs::set_permissions(&manifest_path, fs::Permissions::from_mode(0o600))
                .expect("chmod manifest");

            let ui = crate::startup::UiThread::claim().expect("UI thread");
            let app = crate::App::new(&ui, crate::startup::load_settings());
            let mut host = crate::host::offscreen::Offscreen::from_app(ui, app, (900.0, 650.0));
            let todo_id = open_fixture_folder_and_todo_id(&mut host, folder.path());

            // Item context menu renders manifest heading icon and per-action PNG icon.
            open_entry_menu(&mut host, todo_id);
            assert!(host.run_until(crate::test_support::PATIENCE, |h| {
                provider_actions_in_menu(h.app())
                    .iter()
                    .any(|(a, _)| a == "provider:0:sync")
            }));
            while host.turn() {}
            assert!(
                has_live_menu_descendant(
                    &mut host,
                    "menu-label-section-MockCloud Sync",
                    "heading-icon"
                ),
                "item menu must render provider heading PNG icon"
            );
            assert!(
                has_live_menu_descendant(&mut host, "menu-item-provider:0:sync", "icon")
                    && !has_live_menu_descendant(
                        &mut host,
                        "menu-item-provider:0:sync",
                        "icon-spacer"
                    ),
                "item menu must render per-action PNG icon"
            );
            assert!(
                has_live_menu_descendant(&mut host, "menu-item-provider:0:plain", "icon-spacer"),
                "action without icon keeps aligned spacer"
            );

            // Background context menu also renders manifest heading icon and per-action PNG icon.
            press_escape(&mut host);
            open_background_menu(&mut host);
            assert!(host.run_until(crate::test_support::PATIENCE, |h| {
                provider_actions_in_menu(h.app())
                    .iter()
                    .any(|(a, _)| a == "provider:0:sync")
            }));
            while host.turn() {}
            assert!(
                has_live_menu_descendant(
                    &mut host,
                    "menu-label-section-MockCloud Sync",
                    "heading-icon"
                ),
                "background menu must render provider heading PNG icon"
            );
            assert!(
                has_live_menu_descendant(&mut host, "menu-item-provider:0:sync", "icon"),
                "background menu must render per-action PNG icon"
            );
        },
    );
}

const PYTHON_BADGE_PROVIDER_SCRIPT: &str = r#"import json, sys
for line in sys.stdin:
    req = json.loads(line)
    method = req.get("method")
    if method == "query":
        decs = [
            {"path": p, "badge": "ok", "description": "Synced offline", "priority": 1}
            for p in req.get("paths", [])
        ]
        reply = {"version": 1, "id": req["id"], "decorations": decs}
    else:
        reply = {"version": 1, "id": req["id"], "actions": []}
    sys.stdout.write(json.dumps(reply) + "\n")
    sys.stdout.flush()
"#;

fn install_badge_provider(root: &Path, id: &str) {
    let dir = root.join(id);
    fs::create_dir_all(&dir).expect("provider dir");
    let icon_path = dir.join("ok.png");
    fs::write(&icon_path, png_bytes([0x22, 0xcc, 0x66, 0xff])).expect("write ok.png");
    fs::set_permissions(&icon_path, fs::Permissions::from_mode(0o644)).expect("chmod ok.png");
    let manifest = serde_json::json!({
        "version": 1,
        "id": id,
        "name": "MockCloud",
        "command": ["/usr/bin/python3", "-u", "-c", PYTHON_BADGE_PROVIDER_SCRIPT],
        "icons": {"ok": "ok.png"},
    });
    let manifest_path = dir.join("provider.json");
    fs::write(&manifest_path, manifest.to_string()).expect("write manifest");
    fs::set_permissions(&manifest_path, fs::Permissions::from_mode(0o600)).expect("chmod manifest");
}

fn has_live_badge_for_row(host: &mut crate::host::offscreen::Offscreen, id: EntryId) -> bool {
    let row_key = strata_components::collection::element::row_key(id);
    has_live_menu_descendant(host, &row_key, strata_components::thumbnails::BADGE)
}

fn entry_a11y_description(host: &crate::host::offscreen::Offscreen, id: EntryId) -> Option<String> {
    let key = strata_components::collection::element::row_key(id);
    let tree = host.tree();
    crate::test_support::view::all(&tree, &|node| node["key"] == key)
        .into_iter()
        .next()
        .and_then(|node| node["description"].as_str().map(str::to_owned))
}

fn clear_provider_decorations(host: &mut crate::host::offscreen::Offscreen) {
    host.runtime().update(|app, _| {
        app.file_providers.clear_all_presentations();
        for provider in &mut app.file_providers.shared.borrow_mut().hub.providers {
            provider.cache.clear();
        }
    });
    while host.turn() {}
}

fn wait_for_entry_badge(
    host: &mut crate::host::offscreen::Offscreen,
    id: EntryId,
    name: &str,
    context: &str,
) {
    assert!(
        host.run_until(crate::test_support::PATIENCE, |h| {
            super::badge_pixels(h.app(), id).is_some()
                && super::badge_description(h.app(), id) == Some("mockcloud: Synced offline")
        }),
        "{context}: timed out waiting for provider decoration on {name}"
    );
    while host.turn() {}
    let desc = entry_a11y_description(host, id);
    assert!(
        desc.as_deref()
            .is_some_and(|d| d.contains("mockcloud: Synced offline")),
        "{context}: expected provider description on {name}, got {desc:?}"
    );
    assert!(
        has_live_badge_for_row(host, id),
        "{context}: expected rendered badge element on {name}"
    );
}

fn setup_filtered_badge_host(
    mode: &'static str,
) -> (
    tempfile::TempDir,
    Vec<strata_fs::services::SearchItem>,
    crate::host::offscreen::Offscreen,
) {
    let settings_file = strata_core::storage::config_directory().join("settings.toml");
    fs::create_dir_all(settings_file.parent().expect("settings dir")).expect("mkdir");
    fs::write(&settings_file, format!("browser_mode = \"{mode}\"\n")).expect("write settings");

    let providers_root = protocol::config_root().expect("isolated providers root");
    install_badge_provider(&providers_root, "mockcloud");

    let folder = tempfile::tempdir().expect("tempdir");
    let sub = folder.path().join("subfilter");
    let nested = sub.join("nested");
    fs::create_dir_all(&nested).expect("mkdir nested");
    let mut search_items = Vec::with_capacity(250);
    for i in 1..=250 {
        let path = sub.join(format!("item_{i:03}.txt"));
        fs::write(&path, "x").expect("write item");
        search_items.push(strata_fs::services::SearchItem::for_test(path, false));
    }
    fs::write(nested.join("item_nested.txt"), "x").expect("write nested item");

    let ui = crate::startup::UiThread::claim().expect("UI thread");
    let app = crate::App::new(&ui, crate::startup::load_settings());
    let mut host = crate::host::offscreen::Offscreen::from_app(ui, app, (900.0, 420.0));
    host.app().open(strata_core::model::Location::local(&sub));
    assert!(host.run_until(crate::test_support::PATIENCE, |h| {
        let pane = match mode {
            "icons" => &h.app().icons.single.pane,
            _ => &h.app().list.single.pane,
        };
        pane.listing().is_some_and(|l| l.len() >= 250)
    }));
    wait_for_providers(&mut host);
    clear_provider_decorations(&mut host);
    (folder, search_items, host)
}

fn assert_filtered_pane_badges_unselected_and_scrolled(
    mode: &'static str,
    view_key: &'static str,
    test_name: &'static str,
) {
    crate::test_support::in_own_process(test_name, &[], || {
        let (_folder, search_items, mut host) = setup_filtered_badge_host(mode);

        // Part 1: Ctrl+F filter with no row selected (focus stays in filter input).
        let ctrl = Mods {
            ctrl: true,
            ..Mods::default()
        };
        crate::test_support::view::press(&mut host, Key::Text("f".to_owned()), ctrl);
        for ch in "item_nested".chars() {
            crate::test_support::view::press(&mut host, Key::Text(ch.to_string()), Mods::default());
        }
        assert!(host.run_until(crate::test_support::PATIENCE, |h| {
            h.app().filter.pane.shows() && h.app().filter.pane.source().len() == 1
        }));
        while host.turn() {}
        assert!(
            host.app().filter.pane.collection().selection.is_empty(),
            "{mode}: no filtered row may be selected"
        );
        assert!(
            crate::test_support::view::field(&host).is_some_and(|(_, focused)| focused),
            "{mode}: focus must remain in the filter input"
        );
        let nested_id = host.app().filter.pane.source().id_at(0);
        wait_for_entry_badge(&mut host, nested_id, "item_nested.txt", mode);

        // Part 2: >200 filtered items scrolled past index 200, still with no row selected.
        clear_provider_decorations(&mut host);
        host.runtime().update(move |app, tx| {
            crate::filter::show_test_hits(app, "item", search_items, tx);
        });
        while host.turn() {}
        assert_eq!(host.app().filter.pane.source().len(), 250);
        assert!(host.app().filter.pane.collection().selection.is_empty());

        let first_id = host.app().filter.pane.source().id_at(0);
        let late_index = 230;
        let late_id = host.app().filter.pane.source().id_at(late_index);
        wait_for_entry_badge(&mut host, first_id, "item_001.txt", mode);
        assert!(
            super::badge_description(host.app(), late_id).is_none(),
            "{mode}: offscreen filtered row past 200 must not be presented before scrolling"
        );

        host.runtime().update(move |app, tx| {
            app.filter.pane.reveal_index(view_key, late_index, tx);
        });
        assert!(host.run_until(crate::test_support::PATIENCE, |h| {
            h.app()
                .filter
                .pane
                .collection()
                .visible_range()
                .contains(&late_index)
        }));
        while host.turn() {}
        let underlying_vis = match mode {
            "icons" => host.app().icons.single.pane.collection().visible_range(),
            _ => host.app().list.single.pane.collection().visible_range(),
        };
        assert!(
            !underlying_vis.contains(&late_index),
            "{mode}: underlying pane stayed unscrolled ({underlying_vis:?}) while filter pane scrolled"
        );
        assert!(
            host.app().filter.pane.collection().selection.is_empty(),
            "{mode}: scrolling filtered results must not require selecting a row"
        );
        wait_for_entry_badge(&mut host, late_id, "item_231.txt", mode);
    });
}

#[test]
fn visible_row_range_bounds_scrolled_and_stale_ranges() {
    let cap = protocol::PATH_LIMIT;
    assert_eq!(super::visible_row_range(0, 0..0), 0..0);
    assert_eq!(super::visible_row_range(5, 0..0), 0..5);
    assert_eq!(super::visible_row_range(cap + 50, 0..0), 0..cap);
    assert_eq!(super::visible_row_range(300, 210..235), 210..235);
    assert_eq!(super::visible_row_range(225, 210..260), 210..225);
    assert_eq!(super::visible_row_range(5, 210..235), 0..5);
}

#[test]
fn filtered_pane_badges_appear_unselected_and_past_200_in_list() {
    assert_filtered_pane_badges_unselected_and_scrolled(
        "list",
        crate::list::VIEW,
        "file_providers::tests::filtered_pane_badges_appear_unselected_and_past_200_in_list",
    );
}

#[test]
fn filtered_pane_badges_appear_unselected_and_past_200_in_icons() {
    assert_filtered_pane_badges_unselected_and_scrolled(
        "icons",
        crate::icons::VIEW,
        "file_providers::tests::filtered_pane_badges_appear_unselected_and_past_200_in_icons",
    );
}

fn menu_scroll_y(host: &crate::host::offscreen::Offscreen, key: &str) -> f64 {
    let tree = host.tree();
    crate::test_support::view::all(&tree, &|node| node["key"] == key)
        .into_iter()
        .next()
        .and_then(|node| node["scroll"].as_array()?.get(1)?.as_f64())
        .unwrap_or(0.0)
}

fn wheel_scroll_menu_down(host: &mut crate::host::offscreen::Offscreen, scroll_key: &str) {
    use rune::{GesturePhase, WheelEvent};

    while host.turn() {}
    let viewport = host
        .runtime()
        .elements()
        .into_iter()
        .find(|el| !el.exiting && el.key.as_deref() == Some(scroll_key))
        .unwrap_or_else(|| panic!("menu scroll viewport `{scroll_key}` not mounted"));
    let [x, y, w, h] = viewport.rect;
    let (cx, cy) = (x + w / 2.0, y + h / 2.0);
    host.runtime().wheel_event(
        WheelEvent::new(0.0, -120.0)
            .at(cx, cy)
            .phase(GesturePhase::Began),
    );
    host.runtime().wheel_event(
        WheelEvent::new(0.0, 0.0)
            .at(cx, cy)
            .phase(GesturePhase::Ended),
    );
    while host.turn() {}
}

fn live_menu_element(host: &mut crate::host::offscreen::Offscreen, key: &str) -> bool {
    host.runtime()
        .elements()
        .iter()
        .any(|el| !el.exiting && el.key.as_deref() == Some(key))
}

fn tall_items(prefix: &str, count: usize) -> Vec<Item> {
    (0..count)
        .map(|i| Item::new(format!("{prefix}-{i}"), format!("Entry {prefix} {i}")))
        .collect()
}

fn tall_provider_submenu_actions(
    leading: bool,
    label: &str,
    include_child: bool,
) -> Vec<(usize, MenuAction)> {
    let mut children: Vec<MenuAction> = (0..45)
        .map(|i| action(&format!("opt-{i}"), &format!("Option {i}"), None, None))
        .collect();
    if include_child {
        children.push(action(
            "details",
            "Details",
            None,
            Some(vec![action("info", "Inspect nested state", None, None)]),
        ));
    }
    let mut actions = Vec::new();
    if leading {
        actions.push((0, action("inspect", "Inspect", None, None)));
    }
    actions.push((0, action("availability", label, None, Some(children))));
    actions
}

fn submenu_thumb_center(host: &mut crate::host::offscreen::Offscreen, bar_key: &str) -> (f32, f32) {
    let segment = format!("/{bar_key}/");
    let thumb = host
        .runtime()
        .elements()
        .into_iter()
        .find(|el| !el.exiting && el.key.as_deref() == Some("thumb") && el.path.contains(&segment))
        .unwrap_or_else(|| panic!("scrollbar thumb under `{bar_key}` not mounted"));
    let [x, y, w, h] = thumb.rect;
    (x + w / 2.0, y + h / 2.0)
}

#[test]
fn open_menu_refresh_preserves_submenu_scroll_when_provider_sections_splice_before_and_after() {
    crate::test_support::hosted(
        "file_providers::tests",
        "open_menu_refresh_preserves_submenu_scroll_when_provider_sections_splice_before_and_after",
        |mut host| {
            let providers = vec![dummy_provider("example", "Example Cloud")];
            let key = (vec!["/work/todo.txt".to_owned()], false);
            let mut open_menu = OpenMenu::default();
            let initial =
                open_menu.begin(Some(key), build_sections_and_leaves(&providers, Vec::new()));
            let mut model = MenuModel::new()
                .section(Section::new([Item::submenu(
                    "leading-sub",
                    "Leading Submenu",
                    [Section::new(tall_items("lead", 45))],
                )]))
                .section(Section::new([Item::submenu(
                    "open-with",
                    "Open With…",
                    [Section::new(tall_items("app", 45))],
                )]));
            splice_provider_sections(&mut model, 1, initial);

            host.runtime().update(move |app, _| {
                app.menu.state.open(
                    MenuTarget::Entry(EntryId::new(1)),
                    Point::new(20.0, 20.0),
                    model,
                );
                assert!(app.menu.state.open_submenu(&[1]));
            });
            wheel_scroll_menu_down(&mut host, "menu-item-open-with-sub-scroll");
            let open_with_before = menu_scroll_y(&host, "menu-item-open-with-sub-scroll");
            assert!(open_with_before > 10.0, "got {open_with_before}");

            // Hold the submenu scrollbar thumb across a refresh splicing provider sections BEFORE
            // Open With…: both the scroll offset and the existing Bar handle stay intact.
            let (tx, ty) = submenu_thumb_center(&mut host, "menu-item-open-with-sub-scrollbar");
            host.runtime().pointer_move(tx, ty);
            host.runtime().pointer_down(tx, ty);
            host.turn();

            let arrived = build_sections_and_leaves(
                &providers,
                vec![
                    (0, action("sync", "Sync Now", None, None)),
                    (0, action("pin", "Pin Offline", None, None)),
                ],
            );
            host.runtime()
                .update(|app, _| assert!(open_menu.refresh(&mut app.menu.state, 1, arrived)));
            while host.turn() {}
            assert_eq!(host.app().menu.state.submenu(), &[3]);
            let open_with_after = menu_scroll_y(&host, "menu-item-open-with-sub-scroll");
            assert!(
                (open_with_after - open_with_before).abs() < 1.0,
                "Open With… scroll offset must survive provider splice before it: before={open_with_before} after={open_with_after}"
            );

            // Continuing the active thumb drag proves the submenu's Bar handle was not recreated.
            host.runtime().pointer_move(tx, ty + 40.0);
            host.turn();
            host.runtime().pointer_up(tx, ty + 40.0);
            while host.turn() {}
            let open_with_dragged = menu_scroll_y(&host, "menu-item-open-with-sub-scroll");
            assert!(
                open_with_dragged > open_with_after + 10.0,
                "active scrollbar thumb drag must keep working across refresh: after={open_with_after} dragged={open_with_dragged}"
            );

            // Splicing updated provider sections AFTER an open leading submenu preserves its scroll too.
            host.runtime()
                .update(|app, _| assert!(app.menu.state.open_submenu(&[0])));
            wheel_scroll_menu_down(&mut host, "menu-item-leading-sub-sub-scroll");
            let leading_before = menu_scroll_y(&host, "menu-item-leading-sub-sub-scroll");
            assert!(leading_before > 10.0, "got {leading_before}");

            let updated_after = build_sections_and_leaves(
                &providers,
                vec![(0, action("sync", "Sync Updated", None, None))],
            );
            host.runtime().update(|app, _| {
                assert!(open_menu.refresh(&mut app.menu.state, 1, updated_after));
            });
            while host.turn() {}
            assert_eq!(host.app().menu.state.submenu(), &[0]);
            let leading_after = menu_scroll_y(&host, "menu-item-leading-sub-sub-scroll");
            assert!(
                (leading_after - leading_before).abs() < 1.0,
                "leading submenu scroll offset must survive provider splice after it: before={leading_before} after={leading_after}"
            );
        },
    );
}

#[test]
fn open_menu_refresh_truncates_missing_child_preserving_parent_scroll_and_closes_removed_submenu() {
    crate::test_support::hosted(
        "file_providers::tests",
        "open_menu_refresh_truncates_missing_child_preserving_parent_scroll_and_closes_removed_submenu",
        |mut host| {
            let providers = vec![dummy_provider("example", "Example Cloud")];
            let key = (vec!["/work/todo.txt".to_owned()], false);
            let mut open_menu = OpenMenu::default();
            let initial = open_menu.begin(
                Some(key),
                build_sections_and_leaves(
                    &providers,
                    tall_provider_submenu_actions(true, "Offline availability", true),
                ),
            );
            let mut model = MenuModel::new().section(Section::new([Item::new("open", "Open")]));
            splice_provider_sections(&mut model, 1, initial);

            host.runtime().update(move |app, _| {
                app.menu.state.open(
                    MenuTarget::Entry(EntryId::new(1)),
                    Point::new(20.0, 20.0),
                    model,
                );
                assert!(app.menu.state.open_submenu(&[2]));
            });
            wheel_scroll_menu_down(&mut host, "menu-item-provider:0:availability-sub-scroll");
            let parent_before =
                menu_scroll_y(&host, "menu-item-provider:0:availability-sub-scroll");
            assert!(parent_before > 10.0, "got {parent_before}");

            host.runtime()
                .update(|app, _| assert!(app.menu.state.open_submenu(&[2, 45])));
            while host.turn() {}
            assert_eq!(host.app().menu.state.submenu(), &[2, 45]);
            assert!(live_menu_element(
                &mut host,
                "menu-item-provider:0:availability-sub-item-provider:0:details-sub-menu"
            ));

            // Drop leading sibling and missing nested child: parent shifts (2 -> 1) and keeps its scroll.
            let without_child = build_sections_and_leaves(
                &providers,
                tall_provider_submenu_actions(false, "Cloud availability", false),
            );
            host.runtime().update(|app, _| {
                assert!(open_menu.refresh(&mut app.menu.state, 1, without_child));
            });
            while host.turn() {}
            assert_eq!(host.app().menu.state.submenu(), &[1]);
            assert!(!live_menu_element(
                &mut host,
                "menu-item-provider:0:availability-sub-item-provider:0:details-sub-menu"
            ));
            let parent_after = menu_scroll_y(&host, "menu-item-provider:0:availability-sub-scroll");
            assert!(
                (parent_after - parent_before).abs() < 1.0,
                "parent provider submenu scroll must survive child removal: before={parent_before} after={parent_after}"
            );

            // Removing the open provider submenu completely closes it cleanly.
            let empty = build_sections_and_leaves(&providers, Vec::new());
            host.runtime()
                .update(|app, _| assert!(open_menu.refresh(&mut app.menu.state, 1, empty)));
            while host.turn() {}
            assert!(host.app().menu.state.submenu().is_empty());
            assert!(!live_menu_element(
                &mut host,
                "menu-item-provider:0:availability-sub-menu"
            ));
        },
    );
}
