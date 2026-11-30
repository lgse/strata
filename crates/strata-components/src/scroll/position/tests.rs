// SPDX-License-Identifier: MIT

use rune::{Cx, Env, Phase, Runtime, ScrollPos, Tx, el};
use strata_kit::look::Look;

use super::{MAX_STEP_IDLE_POLLS, Position, PositionKeys, PositionSync, SAID_SETTLE_SECS};
use crate::scroll::BarLook;

fn bar(n: usize) -> Position {
    let p = Position::default();
    let look = BarLook::app(&Look::fallback(false));
    p.configure(
        PositionKeys {
            scroll: "s".into(),
            list: "l".into(),
            row_prefix: "r".into(),
            fixed: None,
        },
        n,
        look,
    );
    p.track(100.0);
    p.viewport([0.0, 0.0, 100.0, 100.0]);
    p
}

fn scroll(p: &Position, offset: f32, heights: &[f32]) {
    let mut tx = Tx::default();
    let mut y = -offset;
    let mut first = None;
    let mut last = 0;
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
    let total: f32 = heights.iter().sum();
    let mut pos = ScrollPos::default();
    pos.offset = [0.0, offset];
    pos.max = [0.0, (total - 100.0).max(0.0)];
    pos.viewport = [100.0, 100.0];
    pos.drawn = [100.0, 100.0];
    p.follow(pos);
}

#[test]
fn the_position_is_rows_not_offsets() {
    let p = bar(100);
    let heights = vec![10.0; 100];
    scroll(&p, 0.0, &heights);
    assert_eq!(p.progress(), 0.0, "at the first row's top");
    scroll(&p, 450.0, &heights);
    assert!((p.start() - 45.0).abs() < 1e-3);
    assert!((p.progress() - 0.5).abs() < 1e-3);
    scroll(&p, 900.0, &heights);
    assert_eq!(p.progress(), 1.0, "with the last row's end in view");
}

#[test]
fn a_row_measured_in_view_holds_the_thumb() {
    let p = bar(100);
    let mut heights = vec![10.0; 100];
    scroll(&p, 450.0, &heights);
    let before = p.progress();
    heights[53] = 40.0;
    scroll(&p, 450.0, &heights);
    assert_eq!(p.progress(), before);
}

#[test]
fn the_last_row_s_end_in_view_puts_the_thumb_at_the_bottom() {
    let p = bar(100);
    let mut heights = vec![10.0; 100];
    scroll(&p, 850.0, &heights);
    assert!(p.progress() < 1.0);
    for h in &mut heights[90..] {
        *h = 5.0;
    }
    scroll(&p, 850.0, &heights);
    assert_eq!(p.progress(), 1.0);
}

#[test]
fn a_row_measured_below_never_moves_the_thumb_back() {
    let p = bar(100);
    let mut heights = vec![10.0; 100];
    scroll(&p, 450.0, &heights);
    let before = p.progress();
    // A row below the viewport measures taller: the content holds, and so does the thumb.
    heights[80] = 200.0;
    scroll(&p, 450.0, &heights);
    assert_eq!(p.progress(), before);
    // Moving forward never takes it back.
    scroll(&p, 460.0, &heights);
    assert!(p.progress() >= before);
}

#[test]
fn reset_clears_armed_step_state() {
    let p = bar(100);
    let heights = vec![10.0; 100];
    scroll(&p, 0.0, &heights);
    let mut tx = Tx::default();
    p.step(1.0, &mut tx);
    p.reset();
    scroll(&p, 100.0, &heights);
    assert!(
        !p.take_stepped(true),
        "reset must clear any pending keyboard-step flag"
    );
}

struct SyncHost {
    pos: Position,
    sync: PositionSync,
    commits: usize,
}

fn sync_runtime(pos: Position) -> Runtime<SyncHost> {
    let mut rt = Runtime::new(
        SyncHost {
            pos,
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
    rt
}

#[test]
fn poll_bounds_stale_pending_step_and_stops_waking() {
    let p = bar(100);
    let heights = vec![10.0; 100];
    scroll(&p, 0.0, &heights);
    let mut rt = sync_runtime(p);
    assert_eq!(rt.wake_deadline(), None);

    // Jump to an unmounted row far outside visible 0..10 so `pending` is armed,
    // then never mount that row so `pending` stays unresolved with no scroll movement.
    rt.update(|h, tx| h.pos.go_step(60.0, tx));
    assert!(rt.state.pos.is_stepped());
    assert!(rt.state.pos.has_pending());

    for _ in 0..=MAX_STEP_IDLE_POLLS {
        rt.frame(1.0 / 60.0);
    }

    assert!(
        !rt.state.pos.is_stepped(),
        "stale stepped flag must clear after bounded idle polls"
    );
    assert!(
        !rt.state.pos.has_pending(),
        "stale pending target must clear after bounded idle polls"
    );
    assert_eq!(
        rt.wake_deadline(),
        None,
        "poll must stop scheduling Duration::ZERO wakes once bounded idle polls expire"
    );
}

#[test]
fn noop_step_and_pointer_drag_clear_stepped_so_scroll_respects_settle_window() {
    let p = bar(100);
    let heights = vec![10.0; 100];
    scroll(&p, 0.0, &heights);
    let mut rt = sync_runtime(p);

    // 1. No-op step (Home while already at top) expires cleanly and stops waking.
    rt.update(|h, tx| h.pos.go_step(0.0, tx));
    for _ in 0..=MAX_STEP_IDLE_POLLS {
        rt.frame(1.0 / 60.0);
    }
    assert!(!rt.state.pos.is_stepped());
    assert_eq!(rt.wake_deadline(), None);

    // A subsequent non-step scroll must defer by SAID_SETTLE_SECS, not commit immediately or spin.
    let commits_before = rt.state.commits;
    scroll(&rt.state.pos, 200.0, &heights);
    rt.frame(1.0 / 60.0);
    assert_eq!(
        rt.state.commits, commits_before,
        "non-step scroll after no-op step must not bypass SAID_SETTLE_SECS"
    );
    let wake = rt.wake_deadline().expect("settle timer armed");
    assert!(
        wake - rt.clock >= SAID_SETTLE_SECS - 0.02,
        "expected settle deadline ~{SAID_SETTLE_SECS}s ahead, got {}",
        wake - rt.clock
    );

    // 2. Starting a pointer drag immediately clears an armed stepped flag.
    rt.update(|h, tx| h.pos.go_step(0.0, tx));
    assert!(rt.state.pos.is_stepped());
    rt.update(|h, tx| h.pos.drag(Phase::Down, 50.0, tx));
    assert!(
        !rt.state.pos.is_stepped(),
        "pointer drag start must clear any earlier stepped flag"
    );
    rt.update(|h, tx| h.pos.drag(Phase::Up, 50.0, tx));
}

#[test]
fn set_said_value_ignores_nan() {
    let p = bar(100);
    let heights = vec![10.0; 100];
    scroll(&p, 0.0, &heights);
    let mut rt = sync_runtime(p);
    rt.update(|h, tx| h.pos.set_said_value(f64::NAN, tx));
    assert!(!rt.state.pos.is_stepped());
    assert!(!rt.state.pos.has_pending());
    assert_eq!(rt.wake_deadline(), None);
}
