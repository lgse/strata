// SPDX-License-Identifier: MIT

use std::cell::RefCell;
use std::fs;
use std::path::Path;
use std::rc::Rc;

use strata_plugin_ir::PluginHealth;

use super::super::tests::{file_entry, pump_until, write_plugin};
use super::super::{PluginChange, PluginService};
use crate::test_support::PATIENCE;

fn on_ui_thread(test: &str, body: impl FnOnce()) {
    crate::test_support::in_own_process(&format!("plugins::workers::tests::{test}"), &[], || {
        let _ui = crate::startup::UiThread::claim().expect("claim ui");
        body();
    });
}

fn write_preview_plugin(root: &Path, id: &str, extension: &str, script: &str) {
    let manifest = format!(
        r#"
api_version = 1
id = "{id}"
name = "{id}"
version = "1.0.0"
kinds = ["preview"]
[preview]
extensions = ["{extension}"]
"#
    );
    write_plugin(root, id, &manifest, script);
}

fn write_annotations_plugin(root: &Path, id: &str, script: &str) {
    let manifest = format!(
        r#"
api_version = 2
id = "{id}"
name = "{id}"
version = "1.0.0"
kinds = ["annotations"]
[annotations]
priority = 50
"#
    );
    write_plugin(root, id, &manifest, script);
}

fn write_sidebar_plugin(root: &Path, id: &str, script: &str) {
    let manifest = format!(
        r#"
api_version = 3
id = "{id}"
name = "{id}"
version = "1.0.0"
kinds = ["sidebar"]
[sidebar]
priority = 40
[[sidebar.sections]]
id = "nodes"
title = "NODES"
"#
    );
    write_plugin(root, id, &manifest, script);
}

fn health_of(service: &PluginService, id: &str) -> Option<PluginHealth> {
    service
        .descriptors()
        .iter()
        .find(|desc| desc.manifest.id == id)
        .map(|desc| desc.health.clone())
}

fn heard_changes(service: &PluginService) -> (Rc<RefCell<Vec<PluginChange>>>, impl Drop) {
    let heard = Rc::new(RefCell::new(Vec::new()));
    let sink = Rc::clone(&heard);
    let guard = service.observe(Rc::new(move |change| sink.borrow_mut().push(change)));
    (heard, guard)
}

#[test]
fn starting_does_not_wait_for_an_entry_script_that_never_returns() {
    on_ui_thread(
        "starting_does_not_wait_for_an_entry_script_that_never_returns",
        || {
            let tmp = tempfile::tempdir().expect("tempdir");
            let user_dir = tmp.path().join("plugins");
            write_preview_plugin(&user_dir, "acme.a-loop", "loop", "while true do end");
            write_preview_plugin(&user_dir, "acme.b-fine", "fine", "return {}");
            let sample = tmp.path().join("sample.fine");
            fs::write(&sample, "body").expect("write sample");
            let sample = file_entry(&sample);
            let mime = Some("application/octet-stream");

            let service =
                PluginService::start_for_test(user_dir, tmp.path().join("plugins.toml"), true);
            // The preview worker publishes once, after every plugin, and the looping script
            // holds it for its whole load budget: a plugin listed here was loaded by the call.
            assert!(
                service.descriptors().is_empty(),
                "starting the service discovered plugins itself"
            );
            assert!(
                !service.discovered(),
                "an empty list is not yet the answer while a worker is still looking"
            );
            assert_eq!(
                service.candidates_for(&sample, mime),
                (Vec::new(), Vec::new())
            );

            let (heard, _observer) = heard_changes(&service);
            assert!(
                pump_until(PATIENCE, || heard
                    .borrow()
                    .contains(&PluginChange::ReloadedAll)),
                "the preview worker never announced its first discovery"
            );
            assert!(
                matches!(
                    health_of(&service, "acme.a-loop"),
                    Some(PluginHealth::Error { .. })
                ),
                "the looping plugin is listed with its failure: {:?}",
                health_of(&service, "acme.a-loop")
            );
            assert_eq!(
                health_of(&service, "acme.b-fine"),
                Some(PluginHealth::Active)
            );
            assert_eq!(
                service.candidates_for(&sample, mime),
                (Vec::new(), vec!["acme.b-fine".to_owned()])
            );
            assert!(
                pump_until(PATIENCE, || service.discovered()),
                "the workers with no plugin of their kind never published"
            );
        },
    );
}

#[test]
fn a_service_with_no_plugins_says_so_once_every_worker_has_looked() {
    on_ui_thread(
        "a_service_with_no_plugins_says_so_once_every_worker_has_looked",
        || {
            let tmp = tempfile::tempdir().expect("tempdir");
            let service = PluginService::start_for_test(
                tmp.path().join("plugins"),
                tmp.path().join("plugins.toml"),
                true,
            );
            assert!(pump_until(PATIENCE, || service.discovered()));
            assert!(service.descriptors().is_empty());
        },
    );
}

const FAILING: [&str; 3] = ["acme.preview-boom", "acme.rows-boom", "acme.side-boom"];

fn failed_with_boom(service: &PluginService, id: &str) -> bool {
    matches!(
        health_of(service, id),
        Some(PluginHealth::Error { message, .. }) if message.contains("boom")
    )
}

fn assert_listed_but_never_run(service: &PluginService, when: &str) {
    service.settle_workers();
    for id in FAILING {
        assert_eq!(
            health_of(service, id),
            Some(PluginHealth::Disabled),
            "{id} {when}"
        );
    }
}

#[test]
fn plugins_switched_off_run_no_entry_script_until_switched_on() {
    on_ui_thread(
        "plugins_switched_off_run_no_entry_script_until_switched_on",
        || {
            let tmp = tempfile::tempdir().expect("tempdir");
            let user_dir = tmp.path().join("plugins");
            let script = r#"error("boom")"#;
            write_preview_plugin(&user_dir, FAILING[0], "boom", script);
            write_annotations_plugin(&user_dir, FAILING[1], script);
            write_sidebar_plugin(&user_dir, FAILING[2], script);

            let service =
                PluginService::start_for_test(user_dir, tmp.path().join("plugins.toml"), false);
            assert_listed_but_never_run(&service, "after the first discovery");

            service.reload_all();
            for id in FAILING {
                service.reload_plugin(id);
                service.set_enabled(id, false);
                service.set_enabled(id, true);
            }
            assert_listed_but_never_run(&service, "after reloads and a per-plugin toggle");

            let (heard, _observer) = heard_changes(&service);
            service.set_globally_enabled(true);
            assert!(
                pump_until(PATIENCE, || FAILING
                    .iter()
                    .all(|id| failed_with_boom(&service, id))),
                "switching plugins on ran every entry script: {:?}",
                service.descriptors()
            );
            service.settle_workers();
            let heard = heard.borrow();
            assert!(heard.contains(&PluginChange::ReloadedAll), "{heard:?}");
            for id in &FAILING[1..] {
                let told = PluginChange::HealthChanged {
                    plugin_id: (*id).to_owned(),
                };
                assert!(heard.contains(&told), "{id} was not announced: {heard:?}");
            }
            drop(heard);

            service.set_globally_enabled(false);
            assert_listed_but_never_run(&service, "after switching plugins off again");
        },
    );
}
