// SPDX-License-Identifier: MIT

use rune::{Cx, Env, Phase, Runtime, ScrollPos, Tx, el};
use strata_kit::look::Look;

use super::{MAX_STEP_IDLE_POLLS, Position, PositionKeys, PositionSync, SAID_SETTLE_SECS};
use crate::scroll::BarLook;

fn bar(n: usize) -> Position {
    let p = Position::default();
    p.configure(
        PositionKeys {
            scroll: "s".into(),
            list: "l".into(),
            row_prefix: "r".into(),
            fixed: None,
        },
        n,
        BarLook::app(&Look::fallback(false)),
    );
    p.track(100.0);
    p.viewport([0.0, 0.0, 100.0, 100.0]);
    p
}

fn scroll(p: &Position, offset: f32, heights: &[f32]) {
    let mut tx = Tx::default();
    let (mut y, mut first, mut last) = (-offset, None, 0);
    for (r, h) in heights.iter().enumerate() {
        if y + h > -200.0 && y < 300.0 {
            p.row(r, [0.0, y, 100.0, *h], &mut tx);
            if y + h > 0.0 && first.is_none() {
                first = Some(r);
            }
            if y < 100.0 {
                last = r + 1;
            }
        }
        y += h;
    }
    p.set_visible(first.unwrap_or(0)..last);
    let mut pos = ScrollPos::default();
    pos.offset = [0.0, offset];
    pos.max = [0.0, (heights.iter().sum::<f32>() - 100.0).max(0.0)];
    pos.viewport = [100.0, 100.0];
    pos.drawn = [100.0, 100.0];
    p.follow(pos);
}

#[test]
fn row_progress_invariants_and_reset() {
    let p = bar(100);
    let mut heights = vec![10.0; 100];

    scroll(&p, 0.0, &heights);
    assert_eq!(p.progress(), 0.0);
    scroll(&p, 450.0, &heights);
    assert!((p.start() - 45.0).abs() < 1e-3 && (p.progress() - 0.5).abs() < 1e-3);

    // Remeasuring a row in view or below never moves the thumb backward.
    let before = p.progress();
    heights[53] = 40.0;
    scroll(&p, 450.0, &heights);
    assert_eq!(p.progress(), before);
    heights[80] = 200.0;
    scroll(&p, 450.0, &heights);
    assert_eq!(p.progress(), before);
    scroll(&p, 460.0, &heights);
    assert!(p.progress() >= before);

    // Bringing the last row's end into view puts the thumb at 1.0.
    let p = bar(100);
    let mut heights = vec![10.0; 100];
    scroll(&p, 850.0, &heights);
    assert!(p.progress() < 1.0);
    heights[90..].fill(5.0);
    scroll(&p, 850.0, &heights);
    assert_eq!(p.progress(), 1.0);

    // Reset clears any armed keyboard-step state.
    let p = bar(100);
    let heights = vec![10.0; 100];
    scroll(&p, 0.0, &heights);
    p.step(1.0, &mut Tx::default());
    p.reset();
    scroll(&p, 100.0, &heights);
    assert!(!p.take_stepped(true));
}

#[test]
fn position_sync_bounds_stale_steps_settle_drag_and_nan() {
    struct SyncHost {
        pos: Position,
        sync: PositionSync,
        commits: usize,
    }
    let p = bar(100);
    let heights = vec![10.0; 100];
    scroll(&p, 0.0, &heights);
    let mut rt = Runtime::new(
        SyncHost {
            pos: p,
            sync: PositionSync::default(),
            commits: 0,
        },
        |_: &SyncHost, _: &mut Cx<SyncHost>| el().size(100.0, 100.0),
        (100.0, 100.0),
        Env::new(false, 1.0),
    );
    rt.poll = Some(|h, _, tx| {
        let changed = h.sync.poll(&h.pos, false, false, tx);
        if changed {
            h.commits += 1;
        }
        changed
    });
    rt.frame(0.0);
    rt.frame(1.0 / 60.0);
    assert_eq!(rt.wake_deadline(), None);

    // NaN said value is ignored without arming step/pending/wakes.
    rt.update(|h, tx| h.pos.set_said_value(f64::NAN, tx));
    assert!(!rt.state.pos.is_stepped() && !rt.state.pos.has_pending());
    assert_eq!(rt.wake_deadline(), None);

    // Unresolved pending step clears after bounded idle polls and stops waking.
    rt.update(|h, tx| h.pos.go_step(60.0, tx));
    assert!(rt.state.pos.is_stepped() && rt.state.pos.has_pending());
    for _ in 0..=MAX_STEP_IDLE_POLLS {
        rt.frame(1.0 / 60.0);
    }
    assert!(!rt.state.pos.is_stepped() && !rt.state.pos.has_pending());
    assert_eq!(rt.wake_deadline(), None);

    // No-op step expires cleanly, so a subsequent non-step scroll respects SAID_SETTLE_SECS.
    rt.update(|h, tx| h.pos.go_step(0.0, tx));
    for _ in 0..=MAX_STEP_IDLE_POLLS {
        rt.frame(1.0 / 60.0);
    }
    assert!(!rt.state.pos.is_stepped() && rt.wake_deadline().is_none());
    let commits_before = rt.state.commits;
    scroll(&rt.state.pos, 200.0, &heights);
    rt.frame(1.0 / 60.0);
    assert_eq!(rt.state.commits, commits_before);
    let wake = rt.wake_deadline().expect("settle timer armed");
    assert!(wake - rt.clock >= SAID_SETTLE_SECS - 0.02);

    // Pointer drag start immediately clears an armed stepped flag.
    rt.update(|h, tx| h.pos.go_step(0.0, tx));
    assert!(rt.state.pos.is_stepped());
    rt.update(|h, tx| h.pos.drag(Phase::Down, 50.0, tx));
    assert!(!rt.state.pos.is_stepped());
    rt.update(|h, tx| h.pos.drag(Phase::Up, 50.0, tx));
}
