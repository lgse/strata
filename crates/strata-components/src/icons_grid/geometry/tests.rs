// SPDX-License-Identifier: MIT

use super::*;

fn grid() -> IconsGeometry {
    IconsGeometry {
        len: 10,
        per: 4,
        cell_w: 100.0,
        row_h: 50.0,
        pad: 10.0,
        viewport_h: 150.0,
    }
}

fn indices(r: IndexRanges) -> Vec<usize> {
    r.indices().collect()
}

#[test]
fn index_at_and_range_in_bounds_and_merging() {
    let g = grid();
    for (pt, expected) in [
        (Point::new(10.0, 0.0), Some(0)),
        (Point::new(9.9, 0.0), None),
        (Point::new(409.9, 99.9), Some(7)),
        (Point::new(410.0, 10.0), None),
        (Point::new(110.0, 100.0), Some(9)),
        (Point::new(210.0, 100.0), None),
        (Point::new(10.0, 150.0), None),
        (Point::new(f32::NAN, 10.0), None),
    ] {
        assert_eq!(g.index_at(pt), expected, "{pt:?}");
    }
    for i in 0..10 {
        assert_eq!(g.index_at(g.rect_of(i).center()), Some(i));
    }

    // Sub-row block (both drag directions), full-width merge, edges, lines, points, and empty bands.
    let band = Rect::new(120.0, 10.0, 150.0, 120.0);
    assert_eq!(indices(g.range_in(band)), [1, 2, 5, 6, 9]);
    assert_eq!(g.range_in(band).ranges().len(), 3);
    assert_eq!(
        indices(g.range_in(Rect::new(270.0, 130.0, -150.0, -120.0))),
        [1, 2, 5, 6, 9]
    );

    let full = g.range_in(Rect::new(0.0, 20.0, 500.0, 60.0));
    assert_eq!(full.ranges().len(), 1);
    assert_eq!(indices(full), (0..8).collect::<Vec<_>>());

    assert_eq!(indices(g.range_in(Rect::new(10.0, 0.0, 100.0, 50.0))), [0]);
    assert_eq!(
        indices(g.range_in(Rect::new(250.0, 0.0, 0.0, 120.0))),
        [2, 6]
    );
    assert_eq!(indices(g.range_in(Rect::new(150.0, 60.0, 0.0, 0.0))), [5]);
    assert!(g.range_in(Rect::new(0.0, 0.0, 0.0, 100.0)).is_empty());
    assert!(g.range_in(Rect::new(10.0, 200.0, 300.0, 50.0)).is_empty());
}

#[test]
fn neighbors_and_page_step() {
    let g = grid();
    for (idx, dir, expected) in [
        (5, Direction::Up, Some(1)),
        (1, Direction::Up, None),
        (1, Direction::Down, Some(5)),
        (5, Direction::Down, Some(9)),
        (6, Direction::Down, Some(9)),
        (9, Direction::Down, None),
        (5, Direction::Left, Some(4)),
        (4, Direction::Left, None),
        (3, Direction::Right, None),
        (8, Direction::Right, Some(9)),
        (9, Direction::Right, None),
    ] {
        assert_eq!(g.neighbor(idx, dir), expected, "({idx}, {dir:?})");
    }
    assert_eq!(
        (IconsGeometry { len: 8, ..g }).neighbor(5, Direction::Down),
        None
    );
    assert_eq!(g.page_step(), 8);
    assert_eq!(
        (IconsGeometry {
            viewport_h: 40.0,
            ..g
        })
        .page_step(),
        4
    );
}
