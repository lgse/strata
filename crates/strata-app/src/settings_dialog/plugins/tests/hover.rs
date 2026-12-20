// SPDX-License-Identifier: MIT

use rune::Color;

use super::super::super::tests::click;
use super::super::list::{header_key, trigger_key};
use super::{is_mounted, mount_drawer_plugins};
use crate::{
    host::offscreen::Offscreen,
    test_support::{PATIENCE, hosted, view::idle},
};

const MODULE: &str = "settings_dialog::plugins::tests::hover";
const ID: &str = "alpha.first";
const AWAY: &str = "settings-nav-plugins";

fn hover(host: &mut Offscreen, key: &str) {
    let r = host
        .elements()
        .into_iter()
        .find(|el| !el.exiting && el.key.as_deref() == Some(key))
        .unwrap_or_else(|| panic!("{key} is mounted"))
        .rect;
    host.runtime()
        .pointer_move(r[0] + r[2] / 2.0, r[1] + r[3] / 2.0);
    idle(host);
}

fn header_fill(host: &Offscreen) -> Option<Color> {
    let key = header_key(ID);
    host.elements()
        .into_iter()
        .find(|el| !el.exiting && el.key.as_deref() == Some(key.as_str()))
        .expect("plugin header")
        .effective_fill
}

fn assert_every_part_lights_the_header(host: &mut Offscreen, state: &str) {
    hover(host, AWAY);
    let rest = header_fill(host);
    for part in [
        trigger_key(ID),
        format!("settings-plugin-enabled-{ID}"),
        format!("settings-plugin-reload-{ID}"),
    ] {
        hover(host, &part);
        assert_ne!(header_fill(host), rest, "{state} row, pointer on {part}");
        hover(host, AWAY);
        assert_eq!(header_fill(host), rest, "{state} row, pointer left {part}");
    }
}

#[test]
fn the_pointer_anywhere_on_a_plugin_row_lights_its_whole_header() {
    hosted(
        MODULE,
        "the_pointer_anywhere_on_a_plugin_row_lights_its_whole_header",
        |mut host| {
            let _env = mount_drawer_plugins(&mut host);
            click(&mut host, "header-settings");
            click(&mut host, AWAY);
            assert!(host.run_until(PATIENCE, |h| is_mounted(h, &header_key(ID))));

            assert_every_part_lights_the_header(&mut host, "closed");
            click(&mut host, &trigger_key(ID));
            assert_every_part_lights_the_header(&mut host, "open");
        },
    );
}
