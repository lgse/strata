// SPDX-License-Identifier: MIT

mod perf;

use std::cell::Cell;
use std::rc::Rc;

use rune::{Cx, El, Env, Runtime, col, el, row, text};
use strata_kit::icons::IconName;
use strata_kit::look::Look;

use super::*;

const W: f32 = 520.0;
const H: f32 = 400.0;
const ROW_H: f32 = 26.0;
const DT: f64 = 1.0 / 60.0;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Owe {
    RemoveAtLaunch,
    ShowAtLanded,
    RemoveAtDone,
}

struct Host {
    fx: Effects,
    look: Look,
    rows: Vec<u64>,
    vanished: Vec<u64>,
    target: bool,
    target_y: f32,
    side_h: f32,
    owed: Vec<(EffectId, Owe, Vec<u64>)>,
    events: Vec<(f64, Event)>,
    t: f64,
    instant: bool,
    unprompted: bool,
    rows_in: bool,
    list_h: f32,
    ghost: bool,
    clicks: Vec<u64>,
    views: Rc<Cell<usize>>,
}

impl Host {
    fn new(n: u64) -> Self {
        Self {
            fx: Effects::new(),
            look: Look::fallback(false),
            rows: (0..n).collect(),
            vanished: Vec::new(),
            target: true,
            target_y: 100.0,
            side_h: H,
            owed: Vec::new(),
            events: Vec::new(),
            t: 0.0,
            instant: false,
            unprompted: false,
            rows_in: false,
            list_h: H,
            ghost: true,
            clicks: Vec::new(),
            views: Rc::default(),
        }
    }

    fn icon(&self) -> &'static rune::Icon {
        self.look.icon(IconName::File)
    }

    fn kinds(&self) -> Vec<&'static str> {
        self.events
            .iter()
            .map(|(_, e)| match e {
                Event::Launched(_) => "launched",
                Event::Landed(_) => "landed",
                Event::Done(_) => "done",
            })
            .collect()
    }

    fn at(&self, kind: &str) -> f64 {
        let i = self.kinds().iter().position(|k| *k == kind).unwrap();
        self.events[i].0
    }
}

fn ghost(_: &Host, token: u64, look: &Look) -> El {
    row()
        .w_full()
        .h_full()
        .gap(6.0)
        .center_y()
        .fill(rune_kit::TableStyle::from_kit(&look.kit).selected)
        .child(el().size(16.0, 16.0).fill(look.kit.c.icon_base))
        .child(text(format!("entry {token}")))
}

fn view(s: &Host, cx: &mut Cx<Host>) -> El {
    s.views.set(s.views.get() + 1);
    let mut side = el().key("side").w(120.0).h(s.side_h).clip_soft(0.0);
    if s.target {
        let t = el()
            .key("trash")
            .size(24.0, 24.0)
            .fill(s.look.kit.c.icon_muted);
        side = side.child(
            el().absolute(40.0, s.target_y)
                .child(dress_target(&s.fx, "trash", t)),
        );
    }
    let list = col()
        .key("list")
        .w(W - 120.0)
        .h(s.list_h)
        .clip_soft(0.0)
        .children(s.rows.iter().map(|&i| {
            if s.vanished.contains(&i) {
                el().key(format!("row-{i}")).w_full().h(ROW_H).inert()
            } else {
                row()
                    .key(format!("row-{i}"))
                    .w_full()
                    .h(ROW_H)
                    .gap(6.0)
                    .center_y()
                    .on_press(move |s: &mut Host| s.clicks.push(i))
                    .child(
                        el().key("icon")
                            .size(16.0, 16.0)
                            .fill(s.look.kit.c.icon_base),
                    )
                    .child(text(format!("entry {i}")))
            }
        }));
    let mut layer = MotionLayer::new(|s: &Host| &s.fx).bounds_of("stage");
    if s.ghost {
        layer = layer.ghost(ghost);
    }
    row()
        .key("stage")
        .size(W, H)
        .child(side)
        .child(list)
        .children(layer.build(s, &s.look, cx))
}

fn poll(s: &mut Host, t: f64, tx: &mut rune::Tx) -> bool {
    s.t = t;
    if s.unprompted {
        tx.instant();
    }
    let events = s.fx.tick(t, tx);
    let changed = !events.is_empty();
    for e in events {
        s.events.push((t, e));
        let (id, at) = match e {
            Event::Launched(id) => (id, Owe::RemoveAtLaunch),
            Event::Landed(id) => (id, Owe::ShowAtLanded),
            Event::Done(id) => (id, Owe::RemoveAtDone),
        };
        let rows: Vec<u64> = s
            .owed
            .iter()
            .filter(|o| o.0 == id && o.1 == at)
            .flat_map(|o| o.2.clone())
            .collect();
        match at {
            Owe::RemoveAtLaunch if !rows.is_empty() => {
                s.rows.retain(|r| !rows.contains(r));
                if s.instant {
                    tx.instant();
                }
            }
            Owe::ShowAtLanded => s.vanished.retain(|v| !rows.contains(v)),
            Owe::RemoveAtDone => {
                s.rows.retain(|r| !rows.contains(r));
                s.vanished.retain(|v| !rows.contains(v));
            }
            Owe::RemoveAtLaunch => {}
        }
        if matches!(e, Event::Done(_)) {
            s.owed.retain(|o| o.0 != id);
        }
    }
    changed
}

fn runtime(host: Host) -> Runtime<Host> {
    let mut rt = Runtime::new(host, view, (W, H), Env::new(false, 1.0));
    rt.poll = Some(poll);
    rt.frame(0.0);
    rt.frame(DT);
    rt
}

fn icons(s: &Host, rows: &[u64], part: &str) -> Vec<(String, &'static rune::Icon)> {
    rows.iter()
        .map(|i| (format!("row-{i}{part}"), s.icon()))
        .collect()
}

fn trash(rt: &mut Runtime<Host>, rows: &[u64]) -> Option<EffectId> {
    let mut out = None;
    rt.update(|s, tx| {
        let mut f = Flight::into_target("trash", icons(s, rows, "/icon")).target_in("side");
        if s.rows_in {
            f = f.rows_in("list");
        }
        let Host { fx, look, .. } = s;
        out = fx.fly(f, look, tx);
        match out {
            Some(id) => s.owed.push((id, Owe::RemoveAtLaunch, rows.to_vec())),
            None => s.rows.retain(|r| !rows.contains(r)),
        }
    });
    rt.frame(DT);
    out
}

fn restore(rt: &mut Runtime<Host>, rows: &[u64]) -> Option<EffectId> {
    let mut out = None;
    rt.update(|s, tx| {
        for &r in rows {
            if !s.rows.contains(&r) {
                s.rows.push(r);
            }
        }
        s.rows.sort_unstable();
        let f = Flight::out_of_target("trash", icons(s, rows, "")).target_in("side");
        let Host { fx, look, .. } = s;
        out = fx.fly(f, look, tx);
        if let Some(id) = out {
            s.vanished.extend_from_slice(rows);
            s.owed.push((id, Owe::ShowAtLanded, rows.to_vec()));
        }
    });
    rt.frame(DT);
    out
}

fn dissolve(rt: &mut Runtime<Host>, rows: &[u64]) -> Option<EffectId> {
    let mut out = None;
    rt.update(|s, tx| {
        let d = Dissolve::rows(rows.iter().map(|&i| (format!("row-{i}"), i))).within("list");
        let Host { fx, look, .. } = s;
        out = fx.dissolve(d, look, tx);
        match out {
            Some(id) => {
                s.owed.push((id, Owe::RemoveAtDone, rows.to_vec()));
                s.vanished.extend_from_slice(rows);
            }
            None => s.rows.retain(|r| !rows.contains(r)),
        }
    });
    rt.frame(DT);
    out
}

fn wake_to_wake(rt: &mut Runtime<Host>, limit: f64, done: impl Fn(&Host) -> bool) {
    let end = rt.state.t + limit;
    while !done(&rt.state) && rt.state.t < end {
        let Some(due) = rt.wake_deadline() else { break };
        rt.frame((due - rt.state.t).max(0.001));
    }
}

fn frames(rt: &mut Runtime<Host>, limit: f64, done: impl Fn(&Host) -> bool) {
    let end = rt.state.t + limit;
    while !done(&rt.state) && rt.state.t < end {
        rt.frame(DT);
    }
}

fn has(rt: &Runtime<Host>, key: &str) -> bool {
    rt.elements()
        .iter()
        .any(|e| !e.exiting && e.key.as_deref() == Some(key))
}

fn keys_with(rt: &Runtime<Host>, prefix: &str) -> Vec<String> {
    rt.elements()
        .into_iter()
        .filter(|e| !e.exiting)
        .filter_map(|e| e.key)
        .filter(|k| k.starts_with(prefix))
        .collect()
}

fn mid(r: [f32; 4]) -> [f32; 2] {
    [r[0] + r[2] / 2.0, r[1] + r[3] / 2.0]
}

fn dist(a: [f32; 2], b: [f32; 2]) -> f32 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}

fn launched(s: &Host) -> bool {
    s.kinds().contains(&"launched")
}

fn finished(s: &Host) -> bool {
    s.kinds().contains(&"done")
}

#[test]
fn flight_lifecycle_target_rings_click_passthrough_same_poll_and_settle() {
    assert_ne!(ring_key("a/b", 1), ring_key("a_b", 1));
    assert_ne!(ring_key("a_/b", 1), ring_key("a/_b", 1));

    let mut rt = runtime(Host::new(5));
    let id = trash(&mut rt, &[1, 3]).unwrap();
    assert!(has(&rt, &launch_key(id, 0)) && has(&rt, "row-1"));
    let [lx, ly] = mid(rt.presented(&launch_key(id, 0)).unwrap().0);
    rt.pointer_down(lx, ly);
    rt.pointer_up(lx, ly);
    rt.frame(DT);
    assert_eq!(rt.state.clicks, [1]);

    wake_to_wake(&mut rt, 1.0, launched);
    let flip = rt.state.at("launched");
    assert!(
        !has(&rt, "row-1")
            && has(&rt, &flyer_key(id, 0))
            && has(&rt, &format!("c23-receiving-{}", id.0))
            && !has(&rt, "c23-pulse-1")
    );
    rt.frame(DT);
    let views = rt.state.views.get();
    frames(&mut rt, 1.0, |s| s.t - flip > TRAVEL);
    assert_eq!(rt.state.views.get(), views);

    wake_to_wake(&mut rt, 2.0, |s| s.kinds().contains(&"landed"));
    rt.frame(DT);
    assert!(has(&rt, "c23-pulse-1") && has(&rt, &ring_key("trash", 1)));
    wake_to_wake(&mut rt, 2.0, finished);
    let land = rt.state.at("landed") - flip;
    let done = rt.state.at("done") - rt.state.at("landed");
    assert!((TRAVEL + STAGGER - 1e-3..TRAVEL + STAGGER + 0.02).contains(&land));
    assert!((BOUNCE - 1e-3..BOUNCE + 0.02).contains(&done));
    rt.frame(DT);
    assert_eq!(rt.wake_deadline(), None);

    // Concurrent flights into one target emit one ring for the latest pulse.
    let mut rt2 = runtime(Host::new(6));
    rt2.update(|s, tx| {
        for r in [1, 3] {
            let f = Flight::into_target("trash", icons(s, &[r], "/icon")).target_in("side");
            let Host { fx, look, .. } = s;
            let id = fx.fly(f, look, tx).unwrap();
            s.owed.push((id, Owe::RemoveAtLaunch, vec![r]));
        }
    });
    rt2.frame(DT);
    wake_to_wake(&mut rt2, 1.0, |s| {
        s.kinds().iter().filter(|&&k| k == "landed").count() == 2
    });
    rt2.frame(DT);
    assert_eq!(keys_with(&rt2, "c23-ring"), [ring_key("trash", 2)]);

    // Effect started before tick in same poll still plays; settle emits all owed events.
    let mut rt3 = runtime(Host::new(6));
    let mut fid = None;
    rt3.update(|s, tx| {
        let f = Flight::into_target("trash", icons(s, &[2], "/icon"));
        let Host { fx, look, t, .. } = s;
        fid = fx.fly(f, look, tx);
        assert!(fx.tick(*t, tx).is_empty());
    });
    rt3.frame(DT);
    let fid = fid.unwrap();
    rt3.state.owed.push((fid, Owe::RemoveAtLaunch, vec![2]));
    frames(&mut rt3, 1.0, launched);
    assert!(has(&rt3, &flyer_key(fid, 0)));

    rt3.update(|s, tx| {
        let d = Dissolve::rows([("row-3".into(), 3)]);
        let Host { fx, look, .. } = s;
        fx.dissolve(d, look, tx).unwrap();
    });
    rt3.frame(DT);
    assert!(rt3.state.fx.settle().len() >= 3 && !rt3.state.fx.playing());
}

#[test]
fn reduced_motion_offscreen_fallbacks_restore_tracking_and_remount_suppression() {
    let mut off = Host::new(5);
    off.look.animations = false;
    let mut rt = runtime(off);
    assert!(trash(&mut rt, &[1]).is_none() && dissolve(&mut rt, &[2]).is_none());
    rt.frame(DT);
    assert!(!has(&rt, "row-1") && !has(&rt, "row-2") && rt.wake_deadline().is_none());

    let mut rm = runtime(Host::new(5));
    rm.state.rows.retain(|&r| r != 2);
    rm.set_system_reduced_motion(true);
    rm.frame(DT);
    trash(&mut rm, &[1]).unwrap();
    restore(&mut rm, &[2]).unwrap();
    dissolve(&mut rm, &[3]).unwrap();
    assert!(keys_with(&rm, "c23-").iter().all(|k| k == LAYER));
    wake_to_wake(&mut rm, 0.2, |s| {
        s.kinds().iter().filter(|&&k| k == "done").count() == 3
    });
    assert_eq!(
        rm.state.kinds(),
        [
            "launched", "landed", "done", "launched", "landed", "done", "done"
        ]
    );

    // Offscreen / unmounted targets or rows fly nothing but emit launched->landed->done.
    for (setup, kind, rows) in [
        ((|_| {}) as fn(&mut Host), 0u8, &[99u64][..]),
        (
            |s| {
                s.rows_in = true;
                s.list_h = 100.0;
            },
            0,
            &[6],
        ),
        (|s| s.target = false, 0, &[1]),
        (|s| s.target_y = H + 40.0, 0, &[1]),
        (|s| s.side_h = 50.0, 1, &[2]),
        (|s| s.target = false, 2, &[2]),
    ] {
        let mut h = Host::new(30);
        if kind == 1 {
            h.rows.retain(|r| !rows.contains(r));
        }
        setup(&mut h);
        let mut rt = runtime(h);
        match kind {
            0 => {
                trash(&mut rt, rows).unwrap();
            }
            1 => {
                restore(&mut rt, rows).unwrap();
            }
            _ => rt.update(|s, tx| {
                let f = Flight::release("trash", icons(s, rows, "/icon")).target_in("side");
                let Host { fx, look, .. } = s;
                let id = fx.fly(f, look, tx).unwrap();
                s.owed.push((id, Owe::RemoveAtLaunch, rows.to_vec()));
            }),
        }
        rt.frame(DT);
        assert!(keys_with(&rt, "c23-launch").is_empty());
        wake_to_wake(&mut rt, 0.2, finished);
        assert_eq!(rt.state.kinds(), ["launched", "landed", "done"]);
    }

    // Target removed mid-flight ends without bounce replay; moving target redirects flyer.
    let mut gone = runtime(Host::new(5));
    let id = trash(&mut gone, &[1]).unwrap();
    frames(&mut gone, 1.0, launched);
    gone.update(|s, _| s.target = false);
    gone.frame(DT);
    assert!(!has(&gone, &flyer_key(id, 0)));
    frames(&mut gone, 1.0, |s| s.kinds().contains(&"landed"));
    gone.update(|s, _| s.target = true);
    assert!((0..15).all(|_| {
        gone.frame(DT);
        (gone.presented_pose("trash").unwrap().scale() - 1.0).abs() < 1e-3
    }));

    let mut mv = runtime(Host::new(5));
    let id = trash(&mut mv, &[4]).unwrap();
    frames(&mut mv, 1.0, launched);
    mv.update(|s, _| s.target_y = 300.0);
    frames(&mut mv, 1.0, |s| s.t - s.at("launched") > TRAVEL - 0.03);
    assert!(
        dist(
            mid(mv.presented(&flyer_key(id, 0)).unwrap().0),
            mid(mv.presented("trash").unwrap().0)
        ) < 12.0
    );

    for instant in [false, true] {
        let mut h = Host::new(5);
        if instant {
            h.instant = true;
        } else {
            h.unprompted = true;
        }
        let mut rt = runtime(h);
        let id = trash(&mut rt, &[4]).unwrap();
        frames(&mut rt, 1.0, launched);
        rt.frame(DT);
        let d = dist(
            mid(rt.presented(&flyer_key(id, 0)).unwrap().0),
            mid(rt.presented("trash").unwrap().0),
        );
        assert!(if instant { d < 1.0 } else { d > 20.0 });
    }

    // Restore flies out of target and shows rows on Landed.
    let mut rh = Host::new(6);
    rh.rows.retain(|&r| r != 2 && r != 4);
    let mut rrt = runtime(rh);
    let id = restore(&mut rrt, &[2, 4]).unwrap();
    assert!(
        dist(
            mid(rrt.presented(&launch_key(id, 0)).unwrap().0),
            mid(rrt.presented("trash").unwrap().0)
        ) < 1.0
    );
    frames(&mut rrt, 1.0, launched);
    rrt.frame(DT);
    assert!(has(&rrt, "c23-pulse-1"));
    frames(&mut rrt, 1.0, |s| s.kinds().contains(&"landed"));
    assert!(rrt.state.vanished.is_empty());

    // Remounting target after impact or settle never replays its bounce.
    for settle_early in [false, true] {
        let mut rt = runtime(Host::new(5));
        trash(&mut rt, &[1]).unwrap();
        if settle_early {
            wake_to_wake(&mut rt, 2.0, |s| s.kinds().contains(&"landed"));
            rt.frame(DT);
            rt.state.fx.settle();
            rt.invalidate();
        } else {
            wake_to_wake(&mut rt, 2.0, finished);
        }
        frames(&mut rt, 1.5, |_| false);
        rt.update(|s, _| s.target = false);
        frames(&mut rt, 0.3, |_| false);
        rt.update(|s, _| s.target = true);
        assert!((0..15).all(|_| {
            rt.frame(DT);
            (rt.presented_pose("trash").unwrap().scale() - 1.0).abs() < 1e-3
        }));
    }
}

#[test]
fn dissolve_clipping_fading_concurrency_clicks_and_precaptured_effects() {
    let mut rt = runtime(Host::new(30));
    dissolve(&mut rt, &[2, 25]).unwrap();
    {
        let plan = rt.state.fx.dissolve.as_ref().unwrap().plan.borrow();
        let plan = plan.as_ref().unwrap();
        assert_eq!(plan.rows.len(), 1);
        assert!((80..=MAX_FRAGMENTS).contains(&plan.pieces.len()));
    }
    assert_eq!(dissolve(&mut rt, &[4]), None);
    let surv = rt.presented("row-3").unwrap().0;
    rt.frame(DT);
    rt.frame(DT);
    rt.pointer_down(surv[0] + 30.0, surv[1] + 4.0);
    rt.pointer_up(surv[0] + 30.0, surv[1] + 4.0);
    rt.frame(DT);
    assert_eq!(rt.state.clicks, [3]);

    let views = rt.state.views.get();
    let (mut opacity, mut fading) = (1.0, false);
    while !finished(&rt.state) {
        rt.frame(DT);
        if finished(&rt.state) {
            break;
        }
        assert!(rt.state.views.get() == views && rt.presented("row-3").unwrap().0 == surv);
        let now = rt
            .state
            .fx
            .dissolve
            .as_ref()
            .unwrap()
            .plan
            .borrow()
            .as_ref()
            .unwrap()
            .pieces[0]
            .op
            .get();
        assert!(now <= opacity);
        fading |= now < opacity;
        opacity = now;
    }
    assert!(fading);
    rt.frame(DT);
    assert!(!has(&rt, "row-2") && !has(&rt, "row-25") && keys_with(&rt, "c23-dissolve").is_empty());
    assert_eq!(rt.wake_deadline(), None);

    // Pre-captured Dissolve::rects and Flight::into_target_from_rects play after source rows are removed.
    let mut pre = runtime(Host::new(6));
    let (row_r, icon_r, list_r) = (
        pre.presented("row-1").unwrap().0,
        pre.presented("row-2/icon").unwrap().0,
        pre.presented("list").unwrap().0,
    );
    pre.update(|s, tx| {
        s.rows.retain(|&r| r != 1 && r != 2);
        let d = Dissolve::rects([(row_r, 1), ([120.0, H + 80.0, 200.0, ROW_H], 99)]).clip(list_r);
        let f = Flight::into_target_from_rects("trash", [(icon_r, s.icon())])
            .target_in("side")
            .rows_clip(list_r);
        let Host { fx, look, .. } = s;
        fx.dissolve(d, look, tx).unwrap();
        fx.fly(f, look, tx).unwrap();
    });
    pre.frame(DT);
    assert_eq!(
        pre.state
            .fx
            .dissolve
            .as_ref()
            .unwrap()
            .plan
            .borrow()
            .as_ref()
            .unwrap()
            .rows
            .len(),
        1
    );
    wake_to_wake(&mut pre, 2.0, |s| !s.fx.playing());
    assert!(
        pre.state.kinds().iter().filter(|&&k| k == "done").count() == 2
            && pre.wake_deadline().is_none()
    );
}
