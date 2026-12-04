// SPDX-License-Identifier: MIT

use super::*;

const H: f32 = 24.0;

fn band(y0: f32, y1: f32) -> Rect {
    Rect::from_corners(Point::new(10.0, y0), Point::new(200.0, y1))
}

#[test]
#[expect(
    clippy::single_range_in_vec_init,
    reason = "comparing single-range slice expectations"
)]
fn uniform_rows_hit_testing_bands_neighbors_paging_insets_and_ranges() {
    let g = UniformRows::new(100_000, H, 400.0).viewport_height(240.0);

    let set = g.range_in(band(5_000.0 * H, 15_000.0 * H));
    assert!(set.ranges() == [5_000..15_000] && set.count() == 10_000);
    assert_eq!(
        g.range_in(band(-50.0, 100_001.0 * H)).ranges(),
        [0..100_000]
    );

    let down = g.range_in(Rect::from_corners(
        Point::new(10.0, 30.0),
        Point::new(90.0, 100.0),
    ));
    assert_eq!(down.ranges(), [1..5]);
    assert_eq!(
        g.range_in(Rect::from_corners(
            Point::new(90.0, 100.0),
            Point::new(10.0, 30.0)
        )),
        down
    );
    assert_eq!(g.range_in(Rect::new(90.0, 100.0, -80.0, -70.0)), down);
    assert_eq!(g.range_in(band(2.0 * H, 4.0 * H)).ranges(), [2..4]);
    assert_eq!(
        g.range_in(band(2.0 * H - 0.5, 4.0 * H + 0.5)).ranges(),
        [1..5]
    );
    assert_eq!(g.range_in(band(3.5 * H, 3.5 * H)).ranges(), [3..4]);
    for out in [
        Rect::new(400.0, 0.0, 50.0, 100.0),
        Rect::new(-60.0, 0.0, 50.0, 100.0),
        band(-100.0, -1.0),
        band(100_000.0 * H, 100_010.0 * H),
        Rect::new(0.0, f32::NAN, 10.0, 10.0),
    ] {
        assert!(g.range_in(out).is_empty());
    }

    for i in [0, 1, 4_999, 99_999] {
        assert_eq!(g.index_at(g.rect_of(i).center()), Some(i));
    }
    for pt in [
        Point::new(5.0, 100_000.0 * H),
        Point::new(400.0, 5.0),
        Point::new(-1.0, 5.0),
        Point::new(f32::NAN, 5.0),
    ] {
        assert_eq!(g.index_at(pt), None);
    }

    // Top inset & vertical row gap inset.
    let top = UniformRows::new(10, H, 400.0).top(30.0);
    assert_eq!(top.index_at(Point::new(5.0, 29.0)), None);
    assert_eq!(top.index_at(Point::new(5.0, 30.0)), Some(0));
    assert_eq!(top.range_in(band(0.0, 30.0 + H)).ranges(), [0..1]);

    let gap = UniformRows::new(10, 26.0, 400.0).inset_y(1.0);
    for (y, want) in [
        (102.9, Some(3)),
        (103.0, None),
        (104.9, None),
        (105.0, Some(4)),
    ] {
        assert_eq!(gap.index_at(Point::new(20.0, y)), want);
    }
    assert_eq!(
        gap.range_in(band(gap.rect_of(4).y - 2.0, 140.0)).ranges(),
        [4..6]
    );
    assert!(gap.range_in(band(103.2, 104.8)).is_empty());

    // Neighbors, empty collection, page_step, and IndexRanges.
    assert_eq!(g.neighbor(0, Direction::Up), None);
    assert_eq!(g.neighbor(0, Direction::Down), Some(1));
    assert_eq!(g.neighbor(99_999, Direction::Down), None);
    assert_eq!(g.neighbor(500, Direction::Left), None);
    assert_eq!(g.neighbor(100_000, Direction::Up), None);
    let empty = UniformRows::new(0, H, 400.0).viewport_height(240.0);
    assert!(empty.index_at(Point::new(5.0, 5.0)).is_none());
    assert!(empty.range_in(band(0.0, 1_000.0)).is_empty());

    for (row_h, vp_h, want) in [
        (H, 250.0, 9),
        (H, 2.0 * H, 1),
        (H, 3.0 * H, 2),
        (H, 0.0, 1),
        (0.0, 240.0, 1),
    ] {
        assert_eq!(
            UniformRows::new(50, row_h, 400.0)
                .viewport_height(vp_h)
                .page_step(),
            want
        );
    }

    let mut r = IndexRanges::new();
    for seg in [2..4, 4..6, 5..7, 9..9, 10..12] {
        r.push(seg);
    }
    assert!(r.ranges() == [2..7, 10..12] && r.count() == 7);
    assert_eq!(r.indices().collect::<Vec<_>>(), [2, 3, 4, 5, 6, 10, 11]);
    assert!(!r.contains(1) && r.contains(2) && !r.contains(7) && r.contains(10) && !r.contains(12));
}
