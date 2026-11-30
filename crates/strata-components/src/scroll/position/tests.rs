// SPDX-License-Identifier: MIT

use rune::{ScrollPos, Tx};
use strata_kit::look::Look;

use super::{Position, PositionKeys};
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
