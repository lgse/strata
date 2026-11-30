// SPDX-License-Identifier: MIT

use std::{cell::RefCell, rc::Rc};

use rune::{ElementInfo, Key, Mods};
use strata_core::i18n::tr;
use strata_desktop::{build_info::REPOSITORY, settings::TextSize};

use super::{
    ABOUT_LINK_ISSUE_KEY, ABOUT_LINK_LICENSE_KEY, ABOUT_LINK_SOURCE_KEY, ABOUT_LINK_WEBSITE_KEY,
    ABOUT_LOGO_ICON_KEY, ABOUT_LOGO_TILE_KEY,
};
use crate::{
    clipboard,
    host::offscreen::Offscreen,
    settings_dialog::{
        responsive::ResponsiveLayout,
        tests::{click, has_state, press},
    },
    shell,
    startup::{self, UiThread},
    test_support::{
        hosted, in_own_process,
        view::{self, idle},
    },
};

const MODULE: &str = "settings_dialog::pages::tests";

fn open_about(host: &mut Offscreen) {
    click(host, "header-settings");
    click(host, "settings-nav-about");
}

fn install_uri_recorder(host: &mut Offscreen) -> Rc<RefCell<Vec<String>>> {
    let opened = Rc::new(RefCell::new(Vec::new()));
    let hook_log = Rc::clone(&opened);
    host.app_mut().settings_dialog.updates.open_uri_hook = Some(Rc::new(move |uri| {
        hook_log.borrow_mut().push(uri.to_owned());
    }));
    opened
}

fn find_element(host: &Offscreen, key: &str) -> ElementInfo {
    host.elements()
        .into_iter()
        .find(|el| !el.exiting && el.key.as_deref() == Some(key))
        .unwrap_or_else(|| panic!("expected mounted element with key `{key}`"))
}

fn focus_key(host: &mut Offscreen, key: &str) {
    let owned = key.to_owned();
    host.runtime().update(move |_, tx| tx.focus(owned, true));
    idle(host);
}

fn switch_theme(host: &mut Offscreen, theme_id: &str) {
    let id = theme_id.to_owned();
    host.runtime().update(move |app, tx| {
        shell::saved(app).change(|s| {
            s.mode = "theme".to_owned();
            s.theme.clone_from(&id);
        });
        shell::follow_look_tx(app, tx);
    });
    idle(host);
}

#[test]
fn about_links_expose_link_role_and_open_uris_on_click_return_and_space() {
    hosted(
        MODULE,
        "about_links_expose_link_role_and_open_uris_on_click_return_and_space",
        |mut host| {
            let opened = install_uri_recorder(&mut host);
            open_about(&mut host);

            let expected = [
                (
                    ABOUT_LINK_WEBSITE_KEY,
                    tr("Website"),
                    None,
                    "https://stratafiles.io/".to_owned(),
                ),
                (
                    ABOUT_LINK_SOURCE_KEY,
                    tr("Source code"),
                    None,
                    REPOSITORY.to_owned(),
                ),
                (
                    ABOUT_LINK_ISSUE_KEY,
                    tr("Report an issue"),
                    None,
                    format!("{REPOSITORY}/issues/new/choose"),
                ),
                (
                    ABOUT_LINK_LICENSE_KEY,
                    tr("License"),
                    Some("MIT"),
                    format!("{REPOSITORY}/blob/main/LICENSE"),
                ),
            ];

            let tree = host.tree();
            for (key, name, desc, _) in &expected {
                let nodes = view::all(&tree, &|node| node["key"] == *key);
                assert_eq!(nodes.len(), 1, "link {key} present in accessibility tree");
                assert_eq!(nodes[0]["role"], "link", "link {key} exposes role=link");
                assert_eq!(view::text(nodes[0], "name"), *name);
                if let Some(detail) = desc {
                    assert_eq!(view::text(nodes[0], "description"), *detail);
                }
                let el = find_element(&host, key);
                assert!(el.focusable, "link {key} is focusable");
            }

            for (key, _, _, expected_uri) in &expected {
                // Pointer click.
                click(&mut host, key);
                assert_eq!(
                    opened.borrow().last().map(String::as_str),
                    Some(expected_uri.as_str()),
                    "clicking {key} opens {expected_uri}"
                );

                // Keyboard Return activation while focused.
                let before_return = opened.borrow().len();
                focus_key(&mut host, key);
                let focused_tree = host.tree();
                let focused_nodes = view::all(&focused_tree, &|n| n["key"] == *key);
                assert!(
                    has_state(focused_nodes[0], "focused"),
                    "{key} takes keyboard focus"
                );
                press(&mut host, Key::Enter, Mods::default());
                assert_eq!(
                    opened.borrow().len(),
                    before_return + 1,
                    "Return activates {key}"
                );
                assert_eq!(
                    opened.borrow().last().map(String::as_str),
                    Some(expected_uri.as_str()),
                    "Return on {key} opens {expected_uri}"
                );

                // Keyboard Space activation while focused.
                let before_space = opened.borrow().len();
                focus_key(&mut host, key);
                press(&mut host, Key::Text(" ".into()), Mods::default());
                assert_eq!(
                    opened.borrow().len(),
                    before_space + 1,
                    "Space activates {key}"
                );
                assert_eq!(
                    opened.borrow().last().map(String::as_str),
                    Some(expected_uri.as_str()),
                    "Space on {key} opens {expected_uri}"
                );
            }

            // Copy version info remains functional alongside the logo tile and links.
            click(&mut host, "settings-about-copy");
            assert!(
                clipboard::fallback_text(host.app())
                    .is_some_and(|text| text.contains("Strata") && text.contains("License: MIT")),
                "Copy version info writes formatted version details to clipboard"
            );
        },
    );
}

#[test]
fn about_logo_tile_renders_and_recolors_live_when_switching_themes() {
    hosted(
        MODULE,
        "about_logo_tile_renders_and_recolors_live_when_switching_themes",
        |mut host| {
            switch_theme(&mut host, "catppuccin-mocha");
            open_about(&mut host);

            let dark_text = host.app().look.kit.c.text_base;
            let dark_surface = host.app().look.kit.c.layer_01;
            let dark_border = host.app().look.kit.c.border_base;

            let dark_tile = find_element(&host, ABOUT_LOGO_TILE_KEY);
            let dark_icon = find_element(&host, ABOUT_LOGO_ICON_KEY);
            assert!(dark_tile.rect[2] > 0.0 && dark_tile.rect[3] > 0.0);
            assert!(dark_icon.rect[2] > 0.0 && dark_icon.rect[3] > 0.0);
            assert_eq!(dark_tile.fill, dark_surface);
            assert_eq!(dark_tile.border_color, Some(dark_border));
            assert_eq!(dark_icon.text_color, Some(dark_text));

            // Switch live to light theme while About stays open.
            switch_theme(&mut host, "catppuccin-latte");

            let light_text = host.app().look.kit.c.text_base;
            let light_surface = host.app().look.kit.c.layer_01;
            let light_border = host.app().look.kit.c.border_base;
            assert_ne!(
                light_text, dark_text,
                "light and dark themes use distinct text colors"
            );

            let light_tile = find_element(&host, ABOUT_LOGO_TILE_KEY);
            let light_icon = find_element(&host, ABOUT_LOGO_ICON_KEY);
            assert_eq!(light_tile.fill, light_surface);
            assert_eq!(light_tile.border_color, Some(light_border));
            assert_eq!(
                light_icon.text_color,
                Some(light_text),
                "Strata logo tint updates live to light theme text_base"
            );

            // Switch back to dark theme and confirm live recoloring reverts cleanly.
            switch_theme(&mut host, "catppuccin-mocha");
            let reverted_icon = find_element(&host, ABOUT_LOGO_ICON_KEY);
            assert_eq!(
                reverted_icon.text_color,
                Some(dark_text),
                "Strata logo tint reverts live to dark theme text_base"
            );
        },
    );
}

#[test]
fn about_links_and_logo_stay_usable_in_compact_layout_with_large_text() {
    in_own_process(
        &format!("{MODULE}::about_links_and_logo_stay_usable_in_compact_layout_with_large_text"),
        &[],
        || {
            let ui = UiThread::claim().expect("the UI thread");
            let mut host = Offscreen::sized(ui, startup::load_settings(), (640.0, 720.0));
            idle(&mut host);

            let opened = install_uri_recorder(&mut host);
            shell::saved(host.app_mut()).change(|s| s.text_size = TextSize::new(16));
            idle(&mut host);
            assert!(ResponsiveLayout::for_app(host.app()).compact_content);

            open_about(&mut host);

            let tile = find_element(&host, ABOUT_LOGO_TILE_KEY);
            assert!(tile.rect[2] > 0.0 && tile.rect[3] > 0.0);

            for key in [
                ABOUT_LINK_WEBSITE_KEY,
                ABOUT_LINK_SOURCE_KEY,
                ABOUT_LINK_ISSUE_KEY,
                ABOUT_LINK_LICENSE_KEY,
            ] {
                let link = find_element(&host, key);
                assert_eq!(link.role, "link");
                assert!(link.rect[2] > 0.0 && link.rect[3] > 0.0);
                assert!(!link.text_cut, "link {key} does not clip in compact layout");
            }

            click(&mut host, ABOUT_LINK_LICENSE_KEY);
            assert_eq!(
                opened.borrow().last().map(String::as_str),
                Some(format!("{REPOSITORY}/blob/main/LICENSE").as_str())
            );
        },
    );
}
