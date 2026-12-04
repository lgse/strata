// SPDX-License-Identifier: MIT

use std::cell::Cell;

use rune::accesskit::{Role, Toggled};
use rune::{Cx, El, Env, Runtime, Tx};
use strata_kit::look::Look;

use super::trace::{at_distance, nearest, profile_distance, profile_x};
use super::{
    MAX_TICK_DT, PLAYBACK_SECONDS, RouteCommand, RouteData, RouteLabels, RouteSample, RouteState,
    RouteView, Seek, Units,
};

fn sample(
    x: f32,
    y: f32,
    distance_m: f64,
    elevation_y: Option<f32>,
    starts_segment: bool,
) -> RouteSample {
    RouteSample {
        position: [x, y],
        distance_m,
        elevation_y,
        starts_segment,
    }
}

fn straight(total: f64, n: usize, labels: RouteLabels) -> RouteState {
    let samples = (0..=n)
        .map(|i| {
            let t = i as f32 / n as f32;
            sample(
                40.0 + 720.0 * t,
                300.0,
                total * f64::from(t),
                Some(66.0 - 62.0 * t),
                i == 0,
            )
        })
        .collect();
    RouteState::new(
        RouteData {
            name: "ridge.gpx".into(),
            format: "GPX".into(),
            distance_m: total,
            duration_s: Some(37_070),
            elevation: Some([10.0, 30.0]),
            samples,
            image_px: [800.0, 600.0],
            profile_px: [800.0, 70.0],
            ..RouteData::default()
        },
        labels,
    )
}

#[test]
fn trace_nearest_gaps_submetre_stickiness_and_tick_clamping() {
    let seg = [
        sample(0.0, 0.0, 0.0, Some(120.0), true),
        sample(100.0, 100.0, 1000.0, Some(20.0), false),
    ];
    let h = nearest(&seg, [25.0, 25.0], None, 0.0).unwrap();
    assert_eq!(
        (
            h.position,
            h.distance_m,
            h.elevation_y,
            at_distance(&seg, 250.0)
        ),
        ([25.0, 25.0], 250.0, Some(95.0), Some(h))
    );
    assert_eq!(at_distance(&seg, 5000.0).unwrap().distance_m, 1000.0);

    // Route/elevation gaps are not bridged; stationary points avoid div-by-zero; sub-metre profile round-trips.
    let gapped = [
        sample(0.0, 0.0, 0.0, Some(120.0), true),
        sample(100.0, 0.0, 100.0, None, false),
        sample(500.0, 0.0, 100.0, Some(20.0), true),
        sample(600.0, 0.0, 200.0, Some(40.0), false),
    ];
    let gap = nearest(&gapped, [300.0, 0.0], None, 0.0).unwrap();
    assert!(gap.position == [100.0, 0.0] || gap.position == [500.0, 0.0]);
    assert!(at_distance(&gapped, 50.0).unwrap().elevation_y.is_none());
    assert_eq!(at_distance(&gapped, 150.0).unwrap().elevation_y, Some(30.0));

    let iso = [
        sample(10.0, 20.0, 0.0, None, true),
        sample(10.0, 20.0, 0.0, None, false),
        sample(400.0, 100.0, 0.0, None, true),
    ];
    assert!(
        nearest(&iso, [399.0, 100.0], None, 0.0).unwrap().position == [400.0, 100.0]
            && at_distance(&[], 0.0).is_none()
    );

    let short = [
        sample(0.0, 0.0, 0.0, Some(120.0), true),
        sample(100.0, 100.0, 0.5, Some(20.0), false),
    ];
    let end_x = profile_x(0.5, 0.5, 800.0);
    assert_eq!(
        at_distance(&short, profile_distance(end_x / 2.0 + 1.0, 0.5, 800.0))
            .unwrap()
            .distance_m,
        0.25
    );

    // Return pass stays sticky until pointer moves closer to outward pass.
    let passes = [
        sample(0.0, 0.0, 0.0, Some(10.0), true),
        sample(100.0, 0.0, 100.0, Some(20.0), false),
        sample(100.0, 1.0, 100.0, Some(30.0), true),
        sample(0.0, 1.0, 200.0, Some(40.0), false),
    ];
    let h1 = nearest(&passes, [25.0, 0.4], Some(170.0), 2.0).unwrap();
    assert_eq!((h1.position, h1.distance_m), ([25.0, 1.0], 175.0));
    assert_eq!(
        nearest(&passes, [25.0, 0.0], Some(h1.distance_m), 0.5)
            .unwrap()
            .distance_m,
        25.0
    );

    // Commands, units, zero-length guard, frame-stall clamping, and backward/NaN timestamps.
    let mut st = straight(12_000.0, 12, RouteLabels::default());
    st.command(RouteCommand::PlayPause);
    st.command(RouteCommand::Seek(Seek::By(5.0)));
    assert!(!st.playing() && st.distance_text() == "4.0 km");
    st.command(RouteCommand::Seek(Seek::End));
    st.toggle();
    assert!(st.playing() && st.distance_text() == "0.0 km");
    st.set_units(Units::Imperial);
    assert!(st.playing() && st.total_text() == "7.5 mi");

    let mut zero = RouteState::new(
        RouteData {
            samples: vec![sample(400.0, 300.0, 0.0, None, true)],
            ..RouteData::default()
        },
        RouteLabels::default(),
    );
    assert!(!zero.playable() && !zero.command(RouteCommand::PlayPause));

    let mut st = straight(12_000.0, 12, RouteLabels::default());
    let total = st.data().distance_m;
    let mut tx = Tx::default();
    st.toggle();
    st.tick(1.0, &mut tx);
    st.tick(61.0, &mut tx);
    assert!(st.playing() && (st.distance() - MAX_TICK_DT / PLAYBACK_SECONDS * total).abs() < 1e-6);

    let mut st = straight(12_000.0, 12, RouteLabels::default());
    st.toggle();
    st.tick(10.0, &mut tx);
    st.tick(10.1, &mut tx);
    let step = 0.1 / PLAYBACK_SECONDS * total;
    st.tick(5.0, &mut tx);
    for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        st.tick(bad, &mut tx);
        assert!(st.playing() && (st.distance() - step).abs() < 1e-6);
    }
    st.tick(5.1, &mut tx);
    assert!((st.distance() - step * 2.0).abs() < 1e-6);
}

#[test]
fn playback_commit_rate_completion_and_play_button_a11y() {
    const DT: f64 = 1.0 / 60.0;
    thread_local! { static VIEWS: Cell<u32> = const { Cell::new(0) }; }
    struct App {
        route: RouteState,
        look: Look,
    }
    let mount = |labels: RouteLabels| {
        let mut rt = Runtime::new(
            App {
                route: straight(1_000_000.0, 100, labels),
                look: Look::fallback(false),
            },
            |s: &App, cx: &mut Cx<App>| -> El {
                VIEWS.with(|v| v.set(v.get() + 1));
                RouteView::new(
                    &s.route,
                    |s: &mut App| &mut s.route,
                    |s: &mut App| &mut s.route.viewport,
                )
                .build(&s.look, cx)
            },
            (420.0, 640.0),
            Env::new(false, 1.0),
        );
        rt.poll = Some(|s: &mut App, t: f64, tx: &mut Tx| s.route.tick(t, tx));
        for _ in 0..20 {
            rt.frame(DT);
        }
        rt
    };
    let play_node = |rt: &Runtime<App>| {
        rt.accessibility_tree()
            .nodes
            .into_iter()
            .find(|(_, n)| n.author_id() == Some("route-play"))
            .unwrap()
            .1
    };
    let shown = |rt: &Runtime<App>, k: &str| {
        rt.elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some(k))
            .and_then(|e| e.text)
            .unwrap()
    };

    let mut rt = mount(RouteLabels::default());
    let paused = play_node(&rt);
    assert_eq!(
        (paused.role(), paused.toggled(), paused.label()),
        (Role::Button, Some(Toggled::False), Some("Play or pause"))
    );
    assert_eq!(paused.description(), Some("Play/Pause (Ctrl+Alt+Space)"));

    rt.update(|s, _| s.route.toggle());
    rt.frame(DT);
    rt.frame(DT);
    assert_eq!(play_node(&rt).toggled(), Some(Toggled::True));

    let before = VIEWS.with(Cell::get);
    for _ in 0..180 {
        rt.frame(DT);
    }
    assert!((20..=33).contains(&(VIEWS.with(Cell::get) - before)));

    rt.update(|s, _| {
        s.route.command(RouteCommand::PlayPause);
    });
    rt.frame(DT);
    rt.frame(DT);
    assert!(
        !rt.state.route.playing() && shown(&rt, "route-elapsed") == rt.state.route.distance_text()
    );

    rt.update(|s, _| s.route.toggle());
    for _ in 0..16 * 60 {
        rt.frame(DT);
    }
    assert!(!rt.state.route.playing() && shown(&rt, "route-elapsed") == "1000.0 km");

    let mut labels = RouteLabels::default();
    labels.play_tooltip = labels.play.clone();
    let keyless = play_node(&mount(labels));
    assert_eq!(
        (keyless.description(), keyless.toggled()),
        (None, Some(Toggled::False))
    );
}
