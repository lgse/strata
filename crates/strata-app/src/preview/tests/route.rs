// SPDX-License-Identifier: MIT

use rune::Key;
use strata_components::viewers::route::{RouteCommand, RouteState, Seek, Units};
use strata_core::model::Location;
use strata_desktop::settings::UnitSystem;
use strata_fs::services::{
    PreviewContent,
    route_preview::{RoutePreview, RouteSample},
};

use super::*;
use crate::{commands::Holds, host::offscreen::Offscreen, slots::Part, test_support::PATIENCE};

fn state(h: &Offscreen) -> Option<&RouteState> {
    match &h.app().preview.viewer {
        Viewer::Route(r) => Some(&r.state),
        _ => None,
    }
}
fn shows(h: &mut Offscreen, done: impl Fn(&RouteState) -> bool) {
    assert!(h.run_until(PATIENCE, |h| state(h).is_some_and(&done)));
}
fn route_rgba(rgba: [u8; 4]) -> PreviewContent {
    let s = |x, distance_m, elevation_y| RouteSample {
        position: [x, 30.0],
        distance_m,
        elevation_y: Some(elevation_y),
        starts_segment: distance_m == 0.0,
    };
    PreviewContent::Route {
        preview: RoutePreview {
            png: png_rgba(80, 60, rgba),
            profile: Some(png(80, 7)),
            distance_m: 600.0,
            duration_seconds: Some(37_070),
            elevation: Some([10.0, 30.0]),
            points: 2,
            samples: vec![s(10.0, 0.0, 5.0), s(70.0, 600.0, 2.0)],
        },
    }
}
fn sig(h: &Offscreen) -> Option<(u64, u64)> {
    match &h.app().preview.viewer {
        Viewer::Route(r) => Some(r.pixels().signature()),
        _ => None,
    }
}

hosted_test!(
    route_playback_focus_guards_units_and_theme_rerender_lifecycle,
    |h| {
        switch_theme(&mut h, "catppuccin-mocha");
        let dark = super::super::model::palette(&h.app().look);
        let p = Recorded::default();
        install(&mut h, &p);
        let dir = listed_with(&mut h, &[("route.gpx", "<gpx/>"), ("other.kml", "<kml/>")]);
        disable_auto_preview(&mut h);
        select(&mut h, &Location::local(dir.path().join("route.gpx")));
        focus_view(&mut h);
        space(&mut h);
        p.wait_for(&mut h, 0);
        assert_eq!(p.request(0).model_palette, dark);

        // 1. Mid-load theme switch cancels stale request & requests new palette.
        switch_theme(&mut h, "catppuccin-latte");
        let light = super::super::model::palette(&h.app().look);
        p.wait_for(&mut h, 1);
        assert!(light != dark && p.dropped_unanswered(0) && p.request(1).model_palette == light);
        p.answer(1, route_rgba([240, 244, 248, 255]));
        shows(&mut h, |s| s.total_text() == "0.6 km");
        assert_eq!(
            (
                state(&h)
                    .and_then(|s| s.data().position)
                    .map(|p| (p.index, p.count)),
                state(&h).and_then(RouteState::duration_text).as_deref(),
            ),
            (Some((2, 2)), Some("10:17:50"))
        );

        // 2. Ctrl+Alt+Space toggles from listing, ignored from sidebar/header/filter.
        press(&mut h, Key::Text(" ".into()), CTRL_ALT);
        shows(&mut h, RouteState::playing);
        press(&mut h, Key::Text(" ".into()), CTRL_ALT);
        shows(&mut h, |s| !s.playing());
        for k in ["sidebar-place-home", "header-sidebar-toggle"] {
            focus_key(&mut h, k);
            press(&mut h, Key::Text(" ".into()), CTRL_ALT);
            assert!(state(&h).is_some_and(|s| !s.playing()));
            focus_view(&mut h);
        }
        press(&mut h, Key::Command('f'), CTRL_CMD);
        wait_until(&mut h, |h| {
            <crate::filter::Filter as Part>::keyboard(h.app()) == Some(Holds::Filter)
        });
        press(&mut h, Key::Text(" ".into()), CTRL_ALT);
        assert!(state(&h).is_some_and(|s| !s.playing()));
        esc(&mut h);
        focus_view(&mut h);

        // 3. Unit system propagates live; seek preserved across suspended theme re-render; closed skips.
        set_prefs(&mut h, |s| s.unit_system = UnitSystem::Imperial);
        shows(&mut h, |s| {
            s.units() == Units::Imperial && s.total_text() == "0.4 mi"
        });

        h.runtime().update(|a, _| {
            assert!(super::super::route::command(
                a,
                RouteCommand::Seek(Seek::By(5.0))
            ))
        });
        while h.turn() {}
        let (dist, lsig) = (state(&h).unwrap().distance(), sig(&h).unwrap());
        assert!(dist > 0.0);

        set_drawer_suspended(&mut h, true);
        switch_theme(&mut h, "catppuccin-mocha");
        assert_eq!(p.count(), 2);
        set_drawer_suspended(&mut h, false);
        p.wait_for(&mut h, 2);
        assert_eq!(p.request(2).model_palette, dark);
        p.answer(2, route_rgba([24, 28, 40, 255]));
        wait_until(&mut h, |h| {
            sig(h).is_some_and(|s| s.0 == lsig.0 && s.1 > lsig.1)
        });
        assert_eq!(state(&h).map(RouteState::distance), Some(dist));

        esc(&mut h);
        switch_theme(&mut h, "catppuccin-latte");
        assert_eq!(p.count(), 3);
    }
);
