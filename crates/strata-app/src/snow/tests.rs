// SPDX-License-Identifier: MIT

use rune::Tx;

use super::*;
use crate::{
    host::offscreen::Offscreen,
    shell,
    startup::{UiThread, load_settings},
    test_support::{in_own_process, view::idle},
    theme::themes_directory,
};

const MODULE: &str = "snow::tests";

fn write_theme(snow: &str) {
    let dir = themes_directory();
    std::fs::create_dir_all(&dir).unwrap();
    let body = format!(
        "name = \"Christmas\"\nbackground = \"#141816\"\nsurface = \"#1b211e\"\ntext = \"#f2efe9\"\naccent = \"#e07a5f\"\nmuted = \"#243029\"\nhighlight = \"#1f4a33\"\nborder = \"#33443a\"\ndim_text = \"#9aa59e\"\n{snow}"
    );
    std::fs::write(dir.join("christmas.toml"), body).unwrap();
}

fn overlay(h: &Offscreen) -> Option<rune::ElementInfo> {
    h.elements()
        .into_iter()
        .find(|e| !e.exiting && e.key.as_deref() == Some(OVERLAY_KEY))
}

fn falls(h: &mut Offscreen) -> bool {
    let before = elapsed(h.app());
    for _ in 0..12 {
        h.step_virtual(0.05);
    }
    elapsed(h.app()) > before + 0.3
}

fn reload_themes(h: &mut Offscreen) {
    h.runtime().update(|a: &mut App, tx: &mut Tx| {
        shell::reload_custom_themes(a);
        shell::follow_look_tx(a, tx);
    });
    idle(h);
}

fn change(h: &mut Offscreen, f: impl FnOnce(&mut strata_desktop::settings::Preferences) + 'static) {
    h.runtime().update(move |a: &mut App, tx: &mut Tx| {
        shell::saved(a).change(f);
        shell::follow_look_tx(a, tx);
    });
    idle(h);
}

#[test]
fn snow_follows_the_theme_file_motion_settings_and_theme_choice() {
    in_own_process(
        &format!("{MODULE}::snow_follows_the_theme_file_motion_settings_and_theme_choice"),
        &[],
        || {
            let ui = UiThread::claim().expect("UI thread");
            let cfg = strata_core::storage::config_directory().join("settings.toml");
            std::fs::create_dir_all(cfg.parent().unwrap()).unwrap();
            std::fs::write(&cfg, "mode = \"theme\"\ntheme = \"christmas\"\n").unwrap();
            write_theme("snow = true\n");
            let mut h = Offscreen::new(ui, load_settings());
            idle(&mut h);

            let snow = overlay(&h).expect("a snowy theme shows snow");
            assert!(snow.inert, "snow never takes clicks, hover or focus");
            assert!(falls(&mut h), "flakes fall as time passes");

            change(&mut h, |s| s.reduce_motion = true);
            assert!(overlay(&h).is_some(), "reduced motion keeps the snow");
            assert!(!falls(&mut h), "but holds it still");
            change(&mut h, |s| s.reduce_motion = false);
            assert!(falls(&mut h), "and it falls again when motion returns");

            write_theme("");
            reload_themes(&mut h);
            assert!(
                overlay(&h).is_none(),
                "the theme file turning snow off clears it"
            );
            write_theme("snow = true\n");
            reload_themes(&mut h);
            assert!(
                overlay(&h).is_some(),
                "and turning it on brings it back live"
            );

            change(&mut h, |s| s.theme = "azure-glow".to_owned());
            assert!(overlay(&h).is_none(), "another theme has no snow");
        },
    );
}
