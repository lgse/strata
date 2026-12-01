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
        tests::{click, has_state, press, resize_window},
    },
    shell,
    test_support::{
        hosted,
        view::{self, idle},
    },
};

const MODULE: &str = "settings_dialog::pages::tests";

fn find_element(host: &Offscreen, key: &str) -> ElementInfo {
    host.elements()
        .into_iter()
        .find(|el| !el.exiting && el.key.as_deref() == Some(key))
        .unwrap_or_else(|| panic!("expected mounted element with key `{key}`"))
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
fn about_links_copy_live_theme_recolor_and_compact_layout() {
    hosted(
        MODULE,
        "about_links_copy_live_theme_recolor_and_compact_layout",
        |mut host| {
            let opened = Rc::new(RefCell::new(Vec::new()));
            let hook_log = Rc::clone(&opened);
            host.app_mut().settings_dialog.updates.open_uri_hook = Some(Rc::new(move |uri| {
                hook_log.borrow_mut().push(uri.to_owned());
            }));
            switch_theme(&mut host, "catppuccin-mocha");
            click(&mut host, "header-settings");
            click(&mut host, "settings-nav-about");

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
            for (key, name, desc, uri) in &expected {
                let nodes = view::all(&tree, &|n| n["key"] == *key);
                assert_eq!(nodes.len(), 1);
                assert_eq!(nodes[0]["role"], "link");
                assert_eq!(view::text(nodes[0], "name"), *name);
                if let Some(d) = desc {
                    assert_eq!(view::text(nodes[0], "description"), *d);
                }
                assert!(find_element(&host, key).focusable);

                click(&mut host, key);
                assert_eq!(
                    opened.borrow().last().map(String::as_str),
                    Some(uri.as_str())
                );
            }

            // Keyboard Return & Space activation while focused.
            for (key, key_sym, uri) in [
                (ABOUT_LINK_WEBSITE_KEY, Key::Enter, expected[0].3.as_str()),
                (
                    ABOUT_LINK_SOURCE_KEY,
                    Key::Text(" ".into()),
                    expected[1].3.as_str(),
                ),
            ] {
                let owned = key.to_owned();
                host.runtime().update(move |_, tx| tx.focus(owned, true));
                idle(&mut host);
                let t = host.tree();
                assert!(has_state(view::all(&t, &|n| n["key"] == key)[0], "focused"));
                let before = opened.borrow().len();
                press(&mut host, key_sym, Mods::default());
                assert_eq!(opened.borrow().len(), before + 1);
                assert_eq!(opened.borrow().last().map(String::as_str), Some(uri));
            }

            // Copy version info writes formatted details to clipboard.
            click(&mut host, "settings-about-copy");
            assert!(
                clipboard::fallback_text(host.app())
                    .is_some_and(|t| t.contains("Strata") && t.contains("License: MIT"))
            );

            // Logo tile & icon recolor live across dark -> light -> dark theme switches.
            let dark_text = host.app().look.kit.c.text_base;
            assert_eq!(
                find_element(&host, ABOUT_LOGO_TILE_KEY).fill,
                host.app().look.kit.c.layer_01
            );
            assert_eq!(
                find_element(&host, ABOUT_LOGO_ICON_KEY).text_color,
                Some(dark_text)
            );
            switch_theme(&mut host, "catppuccin-latte");
            let light_text = host.app().look.kit.c.text_base;
            assert_ne!(light_text, dark_text);
            assert_eq!(
                find_element(&host, ABOUT_LOGO_TILE_KEY).fill,
                host.app().look.kit.c.layer_01
            );
            assert_eq!(
                find_element(&host, ABOUT_LOGO_ICON_KEY).text_color,
                Some(light_text)
            );
            switch_theme(&mut host, "catppuccin-mocha");
            assert_eq!(
                find_element(&host, ABOUT_LOGO_ICON_KEY).text_color,
                Some(dark_text)
            );

            // Compact layout with large text keeps logo and links rendered and clickable.
            shell::saved(host.app_mut()).change(|s| s.text_size = TextSize::new(16));
            resize_window(&mut host, (640.0, 720.0));
            assert!(ResponsiveLayout::for_app(host.app()).compact_content);
            for key in [
                ABOUT_LOGO_TILE_KEY,
                ABOUT_LINK_WEBSITE_KEY,
                ABOUT_LINK_SOURCE_KEY,
                ABOUT_LINK_ISSUE_KEY,
                ABOUT_LINK_LICENSE_KEY,
            ] {
                let el = find_element(&host, key);
                assert!(el.rect[2] > 0.0 && el.rect[3] > 0.0, "{key}");
            }
            click(&mut host, ABOUT_LINK_LICENSE_KEY);
            assert_eq!(
                opened.borrow().last().map(String::as_str),
                Some(expected[3].3.as_str())
            );
        },
    );
}
