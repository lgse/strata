// SPDX-License-Identifier: MIT

use super::super::super::tests::click;
use super::super::fields::field_state_key;
use super::{mount_plugins, open_drawer, write_plugin};
use crate::{host::offscreen::Offscreen, test_support::view::hosted_with};

const MODULE: &str = "settings_dialog::plugins::tests::units";

fn manifest(id: &str) -> String {
    format!(
        r#"
api_version = 1
id = "{id}"
name = "Pager"
version = "1.0.0"
kinds = ["preview"]
[preview]
extensions = ["pgr"]
[defaults]
page = 20
[[settings_schema]]
key = "page"
label = "Page"
type = "int"
min = 1
max = 1000000
unit = "rows"
"#
    )
}

fn shown_unit(host: &Offscreen, id: &str) -> Option<String> {
    let key = field_state_key(id, "page");
    let page = &host.app().settings_dialog.plugins;
    page.number_fields
        .get(&key)
        .map(|field| field.unit().to_owned())
        .or_else(|| {
            let slider = page.slider_fields.get(&key)?;
            Some(slider.field().unit().to_owned())
        })
}

#[test]
fn a_bundled_plugin_shows_its_unit_in_the_interface_language() {
    hosted_with(
        MODULE,
        "list",
        String::new(),
        "a_bundled_plugin_shows_its_unit_in_the_interface_language",
        |mut host| {
            let _env = mount_plugins(&mut host, |bundled, user| {
                write_plugin(
                    bundled,
                    "strata.pager",
                    &manifest("strata.pager"),
                    "return {}",
                );
                write_plugin(user, "user.pager", &manifest("user.pager"), "return {}");
            });
            rust_i18n::set_locale("fr");

            open_drawer(&mut host, "strata.pager");
            assert_eq!(
                shown_unit(&host, "strata.pager").as_deref(),
                Some(" lignes")
            );

            click(&mut host, "settings-plugin-select-user.pager");
            assert_eq!(
                shown_unit(&host, "user.pager").as_deref(),
                Some(" rows"),
                "a user plugin's own text is shown as written"
            );
        },
    );
}
