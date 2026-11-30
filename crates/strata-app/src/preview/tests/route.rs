// SPDX-License-Identifier: MIT

use rune::{Key, Mods, Tx};
use strata_components::viewers::route::{RouteCommand, RouteState, Seek, Units};
use strata_core::model::Location;
use strata_desktop::settings::UnitSystem;
use strata_fs::services::{
    PreviewContent,
    route_preview::{RoutePreview, RouteSample},
};

use super::{
    MODULE, Viewer, disable_auto_preview, focus_view, press,
    provider::{Recorded, install, listed_with, png, png_rgba, set_drawer_suspended, switch_theme},
    select, space,
};
use crate::{
    App,
    commands::Holds,
    host::offscreen::Offscreen,
    shell,
    slots::Part,
    test_support::{PATIENCE, hosted},
};

fn state(host: &Offscreen) -> Option<&RouteState> {
    match &host.app().preview.viewer {
        Viewer::Route(route) => Some(&route.state),
        _ => None,
    }
}

fn shows(host: &mut Offscreen, done: impl Fn(&RouteState) -> bool, what: &str) {
    let shown = host.run_until(PATIENCE, |host| state(host).is_some_and(&done));
    assert!(shown, "the route view: {what}; it shows {:?}", state(host));
}

fn sample(x: f32, distance_m: f64, elevation_y: f32) -> RouteSample {
    RouteSample {
        position: [x, 30.0],
        distance_m,
        elevation_y: Some(elevation_y),
        starts_segment: distance_m == 0.0,
    }
}

fn route() -> PreviewContent {
    route_rgba([255, 255, 255, 255])
}

fn route_rgba(rgba: [u8; 4]) -> PreviewContent {
    PreviewContent::Route {
        preview: RoutePreview {
            png: png_rgba(80, 60, rgba),
            profile: Some(png(80, 7)),
            distance_m: 600.0,
            duration_seconds: Some(37_070),
            elevation: Some([10.0, 30.0]),
            points: 2,
            samples: vec![sample(10.0, 0.0, 5.0), sample(70.0, 600.0, 2.0)],
        },
    }
}

fn pixel_signature(host: &Offscreen) -> Option<(u64, u64)> {
    match &host.app().preview.viewer {
        Viewer::Route(route) => Some(route.pixels().signature()),
        _ => None,
    }
}

fn open_route(host: &mut Offscreen, provider: &Recorded) -> tempfile::TempDir {
    install(host, provider);
    let folder = listed_with(host, &[("route.gpx", "<gpx/>")]);
    disable_auto_preview(host);
    select(host, &Location::local(folder.path().join("route.gpx")));
    focus_view(host);
    space(host);
    provider.wait_for(host, 0);
    folder
}

enum Reach {
    Focus(&'static str),
    /// The filter's field, opened by Ctrl+F from the listing.
    Filter,
}

impl Reach {
    fn go(&self, host: &mut Offscreen) {
        match *self {
            Reach::Focus(key) => {
                host.runtime()
                    .update(move |_: &mut App, tx: &mut Tx| tx.focus(key, true));
                while host.turn() {}
            }
            Reach::Filter => {
                let ctrl = Mods {
                    ctrl: true,
                    cmd: true,
                    ..Mods::default()
                };
                press(host, Key::Command('f'), ctrl);
                let typing = |host: &Offscreen| {
                    <crate::filter::Filter as Part>::keyboard(host.app()) == Some(Holds::Filter)
                };
                assert!(host.run_until(PATIENCE, typing), "the filter's field");
            }
        }
    }

    fn leave(&self, host: &mut Offscreen) {
        if let Reach::Filter = self {
            press(host, Key::Escape, Mods::default());
        }
        focus_view(host);
    }
}

fn ctrl_alt() -> Mods {
    Mods {
        ctrl: true,
        alt: true,
        ..Mods::default()
    }
}

#[test]
fn a_route_plays_on_the_media_key_and_follows_the_saved_units() {
    hosted(
        MODULE,
        "route::a_route_plays_on_the_media_key_and_follows_the_saved_units",
        |mut host| {
            let provider = Recorded::default();
            install(&mut host, &provider);
            let files = [("route.gpx", "<gpx/>"), ("other.kml", "<kml/>")];
            let folder = listed_with(&mut host, &files);
            disable_auto_preview(&mut host);
            select(&mut host, &Location::local(folder.path().join("route.gpx")));
            focus_view(&mut host);
            space(&mut host);
            provider.wait_for(&mut host, 0);
            provider.answer(0, route());
            shows(
                &mut host,
                |s| s.total_text() == "0.6 km",
                "the decoded route",
            );
            let place = state(&host).and_then(|s| s.data().position);
            assert_eq!(
                place.map(|p| (p.index, p.count)),
                Some((2, 2)),
                "2 of 2 routes"
            );
            let duration = state(&host).and_then(RouteState::duration_text);
            assert_eq!(duration.as_deref(), Some("10:17:50"));

            let space = || Key::Text(" ".to_owned());
            press(&mut host, space(), ctrl_alt());
            shows(&mut host, RouteState::playing, "playing on Ctrl+Alt+Space");
            press(&mut host, space(), ctrl_alt());
            shows(&mut host, |s| !s.playing(), "paused on Ctrl+Alt+Space");

            for (place, reach) in [
                ("the sidebar", Reach::Focus("sidebar-place-home")),
                ("the header", Reach::Focus("header-sidebar-toggle")),
                ("a text field", Reach::Filter),
            ] {
                reach.go(&mut host);
                press(&mut host, space(), ctrl_alt());
                for _ in 0..5 {
                    host.turn();
                }
                assert!(state(&host).is_some_and(|s| !s.playing()), "from {place}");
                reach.leave(&mut host);
            }

            host.runtime().update(|app: &mut App, _: &mut Tx| {
                shell::saved(app).change(|settings| settings.unit_system = UnitSystem::Imperial);
            });
            let imperial = |s: &RouteState| s.units() == Units::Imperial;
            shows(&mut host, imperial, "the saved units");
            assert_eq!(
                state(&host).map(RouteState::total_text).as_deref(),
                Some("0.4 mi")
            );
        },
    );
}

#[test]
fn theme_change_rerenders_open_route_preserving_position_and_ignores_unrelated_updates() {
    hosted(
        MODULE,
        "route::theme_change_rerenders_open_route_preserving_position_and_ignores_unrelated_updates",
        |mut host| {
            switch_theme(&mut host, "catppuccin-mocha");
            let dark_palette = super::super::model::palette(&host.app().look);
            let provider = Recorded::default();
            let _folder = open_route(&mut host, &provider);
            assert_eq!(provider.request(0).model_palette, dark_palette);
            provider.answer(0, route_rgba([24, 28, 40, 255]));
            shows(
                &mut host,
                |s| s.total_text() == "0.6 km",
                "dark route loaded",
            );

            // Move the marker along the track so we verify theme re-render preserves it.
            host.runtime().update(|app: &mut App, _: &mut Tx| {
                assert!(super::super::route::command(
                    app,
                    RouteCommand::Seek(Seek::By(5.0))
                ));
            });
            while host.turn() {}
            let expected_distance = state(&host).expect("route state").distance();
            assert!(expected_distance > 0.0);
            let dark_sig = pixel_signature(&host).expect("dark route pixels");

            // Unrelated preference update leaving ModelPalette unchanged must not re-render.
            host.runtime().update(|app: &mut App, tx: &mut Tx| {
                shell::saved(app)
                    .change(|prefs| prefs.preview_text_wrap = !prefs.preview_text_wrap);
                shell::follow_look_tx(app, tx);
            });
            while host.turn() {}
            assert_eq!(
                provider.count(),
                1,
                "same model palette must not trigger a spurious route re-render"
            );

            // Dark -> light triggers a re-render with the new palette and updates pixels in place.
            switch_theme(&mut host, "catppuccin-latte");
            let light_palette = super::super::model::palette(&host.app().look);
            assert_ne!(light_palette, dark_palette);
            provider.wait_for(&mut host, 1);
            assert_eq!(provider.request(1).model_palette, light_palette);
            provider.answer(1, route_rgba([240, 244, 248, 255]));
            let updated = host.run_until(PATIENCE, |host| {
                pixel_signature(host).is_some_and(|sig| sig.0 == dark_sig.0 && sig.1 > dark_sig.1)
            });
            assert!(updated, "route map pixels updated in place for light theme");
            assert_eq!(
                state(&host).map(RouteState::distance),
                Some(expected_distance),
                "marker position preserved across theme re-render"
            );

            // Closed drawer must not reload on subsequent theme changes.
            press(&mut host, Key::Escape, Mods::default());
            assert!(!host.app().preview.enabled);
            switch_theme(&mut host, "catppuccin-mocha");
            assert_eq!(provider.count(), 2, "closed drawer must not reload");
        },
    );
}

#[test]
fn theme_change_while_narrow_suspended_defers_route_rerender_until_widened() {
    hosted(
        MODULE,
        "route::theme_change_while_narrow_suspended_defers_route_rerender_until_widened",
        |mut host| {
            switch_theme(&mut host, "catppuccin-mocha");
            let dark_palette = super::super::model::palette(&host.app().look);
            let provider = Recorded::default();
            let _folder = open_route(&mut host, &provider);
            provider.answer(0, route_rgba([24, 28, 40, 255]));
            shows(
                &mut host,
                |s| s.total_text() == "0.6 km",
                "dark route loaded",
            );

            host.runtime().update(|app: &mut App, _: &mut Tx| {
                assert!(super::super::route::command(
                    app,
                    RouteCommand::Seek(Seek::By(5.0))
                ));
            });
            while host.turn() {}
            let expected_distance = state(&host).expect("route state").distance();
            assert!(expected_distance > 0.0);
            let dark_sig = pixel_signature(&host).expect("dark route pixels");

            set_drawer_suspended(&mut host, true);
            switch_theme(&mut host, "catppuccin-latte");
            let light_palette = super::super::model::palette(&host.app().look);
            assert_ne!(light_palette, dark_palette);
            assert_eq!(
                provider.count(),
                1,
                "narrow-suspended route must defer re-render until drawer space returns"
            );

            set_drawer_suspended(&mut host, false);
            provider.wait_for(&mut host, 1);
            assert_eq!(provider.request(1).model_palette, light_palette);
            provider.answer(1, route_rgba([240, 244, 248, 255]));
            let updated = host.run_until(PATIENCE, |host| {
                pixel_signature(host).is_some_and(|sig| sig.0 == dark_sig.0 && sig.1 > dark_sig.1)
            });
            assert!(updated, "resumed route re-render updated pixels");
            assert_eq!(
                state(&host).map(RouteState::distance),
                Some(expected_distance),
                "marker position preserved across narrow suspend and theme change"
            );
        },
    );
}

#[test]
fn theme_change_mid_load_cancels_stale_route_request_and_uses_new_palette() {
    hosted(
        MODULE,
        "route::theme_change_mid_load_cancels_stale_route_request_and_uses_new_palette",
        |mut host| {
            switch_theme(&mut host, "catppuccin-mocha");
            let dark_palette = super::super::model::palette(&host.app().look);
            let provider = Recorded::default();
            let _folder = open_route(&mut host, &provider);
            assert_eq!(provider.request(0).model_palette, dark_palette);

            switch_theme(&mut host, "catppuccin-latte");
            let light_palette = super::super::model::palette(&host.app().look);
            provider.wait_for(&mut host, 1);
            assert!(
                provider.dropped_unanswered(0),
                "stale in-flight dark route request is cancelled"
            );
            assert_eq!(provider.request(1).model_palette, light_palette);
            provider.answer(1, route_rgba([240, 244, 248, 255]));
            shows(
                &mut host,
                |s| s.total_text() == "0.6 km",
                "light route loaded",
            );
        },
    );
}
