// SPDX-License-Identifier: MIT

use std::collections::BTreeSet;

use strata_desktop::settings::plugins::load_plugins_config;

use super::super::super::tests::{click, has_state};
use super::{TestPluginsEnv, has_label, is_mounted, mount_plugins, write_plugin};
use crate::{
    host::offscreen::Offscreen,
    test_support::{
        PATIENCE,
        view::{self, hosted_with},
    },
};

const MODULE: &str = "settings_dialog::plugins::tests::consent";
const SWITCH: &str = "settings-plugin-enabled-user.grows";

fn manifest(capabilities: &str) -> String {
    format!(
        r#"
api_version = 1
id = "user.grows"
name = "Grows"
version = "1.0.0"
kinds = ["preview"]
capabilities = [{capabilities}]
[preview]
extensions = ["grow"]
"#
    )
}

fn switched_on(host: &Offscreen) -> bool {
    let tree = host.tree();
    view::all(&tree, &|n| n["key"] == SWITCH)
        .first()
        .is_some_and(|switch| has_state(switch, "checked"))
}

fn shows(host: &Offscreen, label: &str) -> bool {
    has_label(&host.tree(), label)
}

fn saved_grant(env: &TestPluginsEnv) -> BTreeSet<String> {
    strata_core::storage::writer::settle();
    load_plugins_config(&env.cfg_path)
        .ok()
        .and_then(|saved| saved.plugins.get("user.grows").cloned())
        .map(|stored| stored.granted)
        .unwrap_or_default()
}

fn grant(permissions: &[&str]) -> BTreeSet<String> {
    permissions.iter().map(|&name| name.to_owned()).collect()
}

#[test]
fn a_user_plugin_stays_off_until_what_it_asks_for_is_allowed_in_settings() {
    hosted_with(
        MODULE,
        "list",
        String::new(),
        "a_user_plugin_stays_off_until_what_it_asks_for_is_allowed_in_settings",
        |mut host| {
            let env = mount_plugins(&mut host, |_bundled, _user| {});
            let user_dir = env.service.plugins_dir();
            write_plugin(
                &user_dir,
                "user.grows",
                &manifest(r#""timer""#),
                "return {}",
            );
            env.service.reload_all();
            env.service.settle_workers();

            click(&mut host, "header-settings");
            click(&mut host, "settings-nav-plugins");
            assert!(host.run_until(PATIENCE, |h| {
                is_mounted(h, "settings-plugin-row-user.grows")
            }));
            assert!(
                !switched_on(&host),
                "a plugin put in the folder runs nothing"
            );
            assert!(shows(&host, "timer"), "the switch shows what it allows");
            assert!(!shows(&host, "New permissions"));

            click(&mut host, SWITCH);
            assert!(host.run_until(PATIENCE, switched_on));
            assert!(host.run_until(PATIENCE, |_| saved_grant(&env) == grant(&["run", "timer"])));

            write_plugin(
                &user_dir,
                "user.grows",
                &manifest(r#""timer", "clipboard""#),
                "return {}",
            );
            env.service.reload_all();
            assert!(
                host.run_until(PATIENCE, |h| shows(h, "New permissions")),
                "a manifest that asks for more says so"
            );
            assert!(!switched_on(&host), "and waits to be turned on again");
            assert!(shows(&host, "clipboard"));

            click(&mut host, SWITCH);
            assert!(host.run_until(PATIENCE, switched_on));
            assert!(!shows(&host, "New permissions"));
            assert!(host.run_until(PATIENCE, |_| {
                saved_grant(&env) == grant(&["clipboard", "run", "timer"])
            }));
        },
    );
}
