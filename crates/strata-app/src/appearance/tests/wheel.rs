// SPDX-License-Identifier: MIT

use rune::{Mods, Tx, WheelEvent};
use strata_core::model::Location;
use strata_desktop::settings::TextSize;

use super::{ICONS, LIST, MODULE, ctrl};
use crate::{
    App,
    chooser::source::ChooserFileSource,
    host::offscreen::Offscreen,
    portal::{ChooserKind, ChooserRequest},
    shell,
    startup::{self, UiThread},
    test_support::{
        PATIENCE, fixture, in_own_process,
        view::{Shape, all, hosted_with, idle, open, text, wheel_held},
    },
};

const COLUMNS: Shape = Shape {
    described: "Columns view",
    list: "list-box",
    entry: "list-box-option",
};

/// One notch of a mouse wheel turned up, in Rune's points.
const NOTCH: f32 = 40.0;

fn text_size(host: &Offscreen) -> TextSize {
    shell::preferences(host.app()).text_size
}

fn with(more: Mods) -> Mods {
    Mods {
        shift: more.shift,
        alt: more.alt,
        ..ctrl()
    }
}

/// The tile size one step up from the one shown, which is shown again after.
fn step_and_back(host: &mut Offscreen) -> i32 {
    host.runtime()
        .update(|app, tx: &mut Tx| crate::icons::size::step(app, 1, tx));
    idle(host);
    let up = crate::icons::size::shown(host.app());
    host.runtime()
        .update(|app, tx: &mut Tx| crate::icons::size::step(app, -1, tx));
    idle(host);
    up
}

/// One notch over the window's Settings button, which no scroll view holds.
fn wheel_over_header(host: &mut Offscreen, mods: Mods) {
    let tree = host.tree();
    let settings = all(&tree, &|node| {
        node["role"] == "button" && text(node, "name") == "Settings"
    });
    let bounds = &settings.first().expect("the Settings button")["bounds"];
    let at = |index: usize| bounds[index].as_f64().expect("a bound");
    #[expect(clippy::cast_possible_truncation, reason = "window points")]
    let (x, y) = ((at(0) + at(2) / 2.0) as f32, (at(1) + at(3) / 2.0) as f32);
    host.runtime()
        .wheel_event(WheelEvent::new(0.0, NOTCH).at(x, y).mods(mods));
    idle(host);
}

fn ctrl_wheel_steps_the_text_size(mode: &'static str, shape: Shape, name: &str) {
    hosted_with(
        MODULE,
        mode,
        "text_size = 20\n".to_owned(),
        name,
        |mut host| {
            let folder = fixture();
            open(&mut host, shape, folder.path());

            wheel_held(&mut host, NOTCH, ctrl());
            wheel_held(&mut host, NOTCH, ctrl());
            assert_eq!(
                text_size(&host),
                TextSize::new(22),
                "{mode}: two notches of Ctrl+wheel"
            );
            let notices = crate::transfer::dock_notices(host.app());
            assert_eq!(
                notices.len(),
                1,
                "{mode}: consecutive Ctrl+wheel notches replace a single notice"
            );
            assert_eq!(notices[0].text, "Text size: 22px", "{mode}");
            assert!(!notices[0].check, "{mode}: status notice has no check");
            assert!((notices[0].shown_for - 1.2).abs() < 1e-6, "{mode}");

            let alt = Mods {
                alt: true,
                ..Mods::default()
            };
            wheel_held(&mut host, NOTCH, with(alt));
            assert_eq!(
                text_size(&host),
                TextSize::new(22),
                "{mode}: Ctrl+Alt+wheel"
            );

            wheel_over_header(&mut host, ctrl());
            assert_eq!(
                text_size(&host),
                TextSize::new(23),
                "{mode}: over the header"
            );
        },
    );
}

#[test]
fn ctrl_wheel_steps_the_text_size_in_columns() {
    ctrl_wheel_steps_the_text_size(
        "columns",
        COLUMNS,
        "wheel::ctrl_wheel_steps_the_text_size_in_columns",
    );
}

#[test]
fn ctrl_wheel_steps_the_text_size_in_list() {
    ctrl_wheel_steps_the_text_size(
        "list",
        LIST,
        "wheel::ctrl_wheel_steps_the_text_size_in_list",
    );
}

#[test]
fn ctrl_wheel_steps_the_text_size_in_icons() {
    ctrl_wheel_steps_the_text_size(
        "icons",
        ICONS,
        "wheel::ctrl_wheel_steps_the_text_size_in_icons",
    );
}

fn ctrl_shift() -> Mods {
    with(Mods {
        shift: true,
        ..Mods::default()
    })
}

#[test]
fn ctrl_shift_wheel_steps_the_icons_tiles_once_a_notch() {
    hosted_with(
        MODULE,
        "icons",
        String::new(),
        "wheel::ctrl_shift_wheel_steps_the_icons_tiles_once_a_notch",
        |mut host| {
            let folder = fixture();
            open(&mut host, ICONS, folder.path());
            let text = text_size(&host);
            let tiles = crate::icons::size::shown(host.app());
            let one_step = step_and_back(&mut host);
            assert!(one_step > tiles, "a step makes the tiles larger");

            wheel_held(&mut host, NOTCH, ctrl_shift());
            let shown = crate::icons::size::shown(host.app());
            assert_eq!(shown, one_step, "a notch over the grid");
            wheel_over_header(&mut host, ctrl_shift());
            let shown = crate::icons::size::shown(host.app());
            assert!(shown > one_step, "a notch over the header");
            assert_eq!(text_size(&host), text, "the text");
        },
    );
}

/// In List, Ctrl+Shift+wheel sizes nothing: there are no tiles, and it is no text wheel.
#[test]
fn ctrl_shift_wheel_sizes_nothing_in_list() {
    hosted_with(
        MODULE,
        "list",
        String::new(),
        "wheel::ctrl_shift_wheel_sizes_nothing_in_list",
        |mut host| {
            let folder = fixture();
            open(&mut host, LIST, folder.path());
            let text = text_size(&host);
            wheel_held(&mut host, NOTCH, ctrl_shift());
            assert_eq!(text_size(&host), text, "Ctrl+Shift+wheel in List");
        },
    );
}

fn hosted_chooser(mode: &'static str, name: &str, run: impl FnOnce(Offscreen)) {
    in_own_process(&format!("{MODULE}::{name}"), &[], || {
        let config_file = strata_core::storage::config_directory().join("settings.toml");
        std::fs::create_dir_all(config_file.parent().expect("config dir")).expect("dir");
        std::fs::write(
            config_file,
            format!(
                "mode = \"theme\"\ntheme = \"azure-glow\"\nbrowser_mode = \"{mode}\"\ntext_size = 20\n"
            ),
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
        let listed = host.run_until(PATIENCE, |host| {
            host.app().browser().column_entry_counts(0).is_some()
        });
        assert!(listed, "initial chooser listing");
        idle(&mut host);
        run(host);
    });
}

/// One notch over the chooser header's Cancel button, which no scroll view holds.
fn wheel_over_chooser_header(host: &mut Offscreen, mods: Mods) {
    let tree = host.tree();
    let close = all(&tree, &|node| node["key"] == "header-chooser-close");
    let bounds = &close.first().expect("chooser close button")["bounds"];
    let at = |index: usize| bounds[index].as_f64().expect("a bound");
    #[expect(clippy::cast_possible_truncation, reason = "window points")]
    let (x, y) = ((at(0) + at(2) / 2.0) as f32, (at(1) + at(3) / 2.0) as f32);
    host.runtime()
        .wheel_event(WheelEvent::new(0.0, NOTCH).at(x, y).mods(mods));
    idle(host);
}

fn wheel_heard(host: &mut Offscreen, mods: Mods) -> bool {
    let mut consumed = false;
    host.runtime().update(|app, tx: &mut Tx| {
        consumed = crate::appearance::wheel::heard(app, WheelEvent::new(0.0, NOTCH).mods(mods), tx);
    });
    idle(host);
    consumed
}

#[test]
fn chooser_mode_ignores_wheel_zoom_in_icons() {
    hosted_chooser(
        "icons",
        "wheel::chooser_mode_ignores_wheel_zoom_in_icons",
        |mut host| {
            assert!(host.app().browser().is_chooser_mode());
            let initial_text = text_size(&host);
            let initial_tiles = crate::icons::size::shown(host.app());

            assert!(
                !wheel_heard(&mut host, ctrl()),
                "Ctrl+wheel should not be claimed in chooser mode"
            );
            assert!(
                !wheel_heard(&mut host, ctrl_shift()),
                "Ctrl+Shift+wheel should not be claimed in chooser mode"
            );

            wheel_held(&mut host, NOTCH, ctrl_shift());
            wheel_over_chooser_header(&mut host, ctrl_shift());
            wheel_held(&mut host, NOTCH, ctrl());
            wheel_over_chooser_header(&mut host, ctrl());

            assert_eq!(
                crate::icons::size::shown(host.app()),
                initial_tiles,
                "Icons tile size must stay unchanged in chooser mode"
            );
            assert_eq!(
                text_size(&host),
                initial_text,
                "Text size must stay unchanged in chooser mode"
            );
        },
    );
}

fn chooser_mode_ignores_ctrl_wheel_in_mode(mode: &'static str, name: &str) {
    hosted_chooser(mode, name, |mut host| {
        assert!(host.app().browser().is_chooser_mode());
        let initial_text = text_size(&host);

        assert!(
            !wheel_heard(&mut host, ctrl()),
            "{mode}: Ctrl+wheel should not be claimed in chooser mode"
        );

        wheel_held(&mut host, NOTCH, ctrl());
        wheel_over_chooser_header(&mut host, ctrl());
        assert_eq!(
            text_size(&host),
            initial_text,
            "{mode}: text size must stay unchanged in chooser mode"
        );
    });
}

#[test]
fn chooser_mode_ignores_ctrl_wheel_in_columns() {
    chooser_mode_ignores_ctrl_wheel_in_mode(
        "columns",
        "wheel::chooser_mode_ignores_ctrl_wheel_in_columns",
    );
}

#[test]
fn chooser_mode_ignores_ctrl_wheel_in_list() {
    chooser_mode_ignores_ctrl_wheel_in_mode(
        "list",
        "wheel::chooser_mode_ignores_ctrl_wheel_in_list",
    );
}
