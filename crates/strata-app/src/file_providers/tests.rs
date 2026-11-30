// SPDX-License-Identifier: MIT

use std::{
    collections::HashMap, fs, os::unix::fs::PermissionsExt, path::Path, rc::Rc, time::Instant,
};

use rune::{Key, KeyEvent, Mods, Pixels, Tx};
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
