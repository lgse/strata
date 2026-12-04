// SPDX-License-Identifier: MIT

use rune::{Key, Mods, Tx, WheelEvent};
use strata_core::model::Location;
use strata_desktop::settings::TextSize;

use super::{ICONS, LIST, MODULE, ctrl, open_in_columns};
use crate::{
    App,
    chooser::source::ChooserFileSource,
    host::offscreen::Offscreen,
    portal::{ChooserKind, ChooserRequest},
    shell,
    startup::{self, UiThread},
    test_support::{
        PATIENCE, fixture, in_own_process,
        view::{all, hosted_with, idle, press, text, wait, wheel_held},
    },
};

const NOTCH: f32 = 40.0;

fn text_size(host: &Offscreen) -> TextSize {
    shell::preferences(host.app()).text_size
}

fn with(shift: bool, alt: bool) -> Mods {
    Mods {
        shift,
        alt,
        ..ctrl()
    }
}

fn wheel_over_node(
    host: &mut Offscreen,
    mods: Mods,
    predicate: impl Fn(&serde_json::Value) -> bool,
) {
    let tree = host.tree();
    let bounds = &all(&tree, &predicate).first().expect("target node")["bounds"];
    let at = |i: usize| bounds[i].as_f64().expect("bound");
    #[expect(clippy::cast_possible_truncation, reason = "window points")]
    let (x, y) = ((at(0) + at(2) / 2.0) as f32, (at(1) + at(3) / 2.0) as f32);
    host.runtime()
        .wheel_event(WheelEvent::new(0.0, NOTCH).at(x, y).mods(mods));
    idle(host);
}

fn wheel_over_header(host: &mut Offscreen, mods: Mods) {
    wheel_over_node(host, mods, |n| {
        n["role"] == "button" && text(n, "name") == "Settings"
    });
}

fn step_tile_and_back(host: &mut Offscreen) -> i32 {
    host.runtime()
        .update(|app, tx: &mut Tx| crate::icons::size::step(app, 1, tx));
    idle(host);
    let up = crate::icons::size::shown(host.app());
    host.runtime()
        .update(|app, tx: &mut Tx| crate::icons::size::step(app, -1, tx));
    idle(host);
    up
}

#[test]
fn wheel_zoom_steps_text_across_views_and_tiles_only_in_icons() {
    let name = "wheel::wheel_zoom_steps_text_across_views_and_tiles_only_in_icons";
    hosted_with(
        MODULE,
        "columns",
        "text_size = 20\n".to_owned(),
        name,
        |mut host| {
            let folder = fixture();
            open_in_columns(&mut host, folder.path());

            let mut expected = 20u32;
            for (idx, switch_key, mode) in [
                (0, None, "columns"),
                (1, Some('3'), "list"),
                (2, Some('2'), "icons"),
            ] {
                if let Some(digit) = switch_key {
                    press(&mut host, Key::Command(digit), ctrl());
                    let shape = if digit == '3' { LIST } else { ICONS };
                    wait(&mut host, shape, mode, |s| s.entries.len() == 5);
                    idle(&mut host);
                }

                wheel_held(&mut host, NOTCH, ctrl());
                wheel_held(&mut host, NOTCH, ctrl());
                expected += 2;
                assert_eq!(text_size(&host), TextSize::new(expected), "{mode}");
                let notices = crate::transfer::dock_notices(host.app());
                assert_eq!(notices.len(), 1, "{mode}: single replacing notice");
                assert_eq!(
                    notices[0].text,
                    format!("Text size: {expected}px"),
                    "{mode}"
                );
                assert!(!notices[0].check && (notices[0].shown_for - 1.2).abs() < 1e-6);

                // Ctrl+Alt+wheel never changes text size; Ctrl+wheel over header does.
                wheel_held(&mut host, NOTCH, with(false, true));
                assert_eq!(
                    text_size(&host),
                    TextSize::new(expected),
                    "{mode}: Ctrl+Alt"
                );
                wheel_over_header(&mut host, ctrl());
                expected += 1;
                assert_eq!(text_size(&host), TextSize::new(expected), "{mode}: header");

                if idx == 1 {
                    // List ignores Ctrl+Shift+wheel.
                    wheel_held(&mut host, NOTCH, with(true, false));
                    assert_eq!(text_size(&host), TextSize::new(expected), "list Ctrl+Shift");
                } else if idx == 2 {
                    // Icons steps tiles on Ctrl+Shift+wheel over grid and header without changing text.
                    let tiles = crate::icons::size::shown(host.app());
                    let one_step = step_tile_and_back(&mut host);
                    assert!(one_step > tiles);
                    wheel_held(&mut host, NOTCH, with(true, false));
                    assert_eq!(crate::icons::size::shown(host.app()), one_step);
                    wheel_over_header(&mut host, with(true, false));
                    assert!(crate::icons::size::shown(host.app()) > one_step);
                    assert_eq!(text_size(&host), TextSize::new(expected));
                }
            }
        },
    );
}

#[test]
fn chooser_mode_ignores_wheel_zoom_across_views() {
    in_own_process(
        &format!("{MODULE}::wheel::chooser_mode_ignores_wheel_zoom_across_views"),
        &[],
        || {
            let config_file = strata_core::storage::config_directory().join("settings.toml");
            std::fs::create_dir_all(config_file.parent().expect("config dir")).expect("dir");
            std::fs::write(
                config_file,
                "mode = \"theme\"\ntheme = \"azure-glow\"\nbrowser_mode = \"icons\"\ntext_size = 20\n",
            )
            .expect("settings");
            let settings = startup::load_settings();
            let ui = UiThread::claim().expect("UI thread");
            let folder = fixture();
            let initial = folder.path().to_path_buf();
            let request = ChooserRequest {
                token: "wheel-chooser-test".into(),
                title: "Choose".into(),
                accept_label: "Accept".into(),
                modal: true,
                parent: None,
                parent_size_hint: None,
                initial_directory: initial.clone(),
                kind: ChooserKind::Open {
                    multiple: false,
                    directory: false,
                },
                filters: Vec::new(),
                current_filter: None,
                choices: Vec::new(),
            };
            let app = App::new_chooser(
                &ui,
                settings,
                (
                    request,
                    ChooserFileSource::new(None),
                    None,
                    Box::new(|_| {}),
                ),
            );
            let mut host = Offscreen::from_app(ui, app, (1200.0, 800.0));
            host.app().open(Location::local(&initial));
            assert!(host.run_until(PATIENCE, |h| {
                h.app().browser().column_entry_counts(0).is_some()
            }));
            idle(&mut host);
            assert!(host.app().browser().is_chooser_mode());

            let initial_text = text_size(&host);
            let initial_tiles = crate::icons::size::shown(host.app());
            for mods in [ctrl(), with(true, false)] {
                let mut consumed = false;
                host.runtime().update(|app, tx: &mut Tx| {
                    consumed = crate::appearance::wheel::heard(
                        app,
                        WheelEvent::new(0.0, NOTCH).mods(mods),
                        tx,
                    );
                });
                assert!(!consumed, "chooser must not claim wheel zoom");
                wheel_held(&mut host, NOTCH, mods);
                wheel_over_node(&mut host, mods, |n| n["key"] == "header-chooser-close");
            }
            assert_eq!(crate::icons::size::shown(host.app()), initial_tiles);
            assert_eq!(text_size(&host), initial_text);
        },
    );
}
