// SPDX-License-Identifier: MIT

use super::super::super::tests::click;
use super::{is_mounted, mount_plugins};
use crate::test_support::{PATIENCE, view::hosted_with};

const MODULE: &str = "settings_dialog::plugins::tests::discovery";
const NONE_INSTALLED: &str = "settings-plugins-empty";

#[test]
fn the_list_says_none_are_installed_only_once_every_worker_has_looked() {
    hosted_with(
        MODULE,
        "list",
        String::new(),
        "the_list_says_none_are_installed_only_once_every_worker_has_looked",
        |mut host| {
            let env = mount_plugins(&mut host, |_bundled, _user| {});
            env.service.set_discovered_for_test(false);

            click(&mut host, "header-settings");
            click(&mut host, "settings-nav-plugins");
            assert!(
                !is_mounted(&host, NONE_INSTALLED),
                "a list that is not known yet is not an empty one"
            );

            // No plugin means no plugin event either: the page finds out by itself.
            env.service.set_discovered_for_test(true);
            assert!(host.run_until(PATIENCE, |h| is_mounted(h, NONE_INSTALLED)));
        },
    );
}
