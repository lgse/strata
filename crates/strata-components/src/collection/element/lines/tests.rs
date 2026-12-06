// SPDX-License-Identifier: MIT

use super::*;

const H: f32 = 20.0;

/// Three groups: lines `H0 e0 e1 e2 | H1 e3 e4 | H2 e5 e6 e7 e8`.
fn groups() -> Groups {
    Groups::new([
        Group::new(10, "Folders", 3),
        Group::new(20, "Images", 0),
        Group::new(30, "Documents", 2),
        Group::new(40, "Other", 4),
    ])
}

#[test]
fn line_map_headers_entries_guards_and_fingerprint() {
    let g = groups();
    assert_eq!((g.groups().len(), g.len()), (3, 9));
    let map = LineMap::new(1, Some(&g), 9);
    assert_eq!(map.count(9), 12);
    let lines: Vec<Line> = (0..12).map(|l| map.line(l, 9)).collect();
    assert_eq!(
        (&lines[0], &lines[3], &lines[4], &lines[7], &lines[11]),
        (
            &Line::Header(0),
            &Line::Entries(2..3),
            &Line::Header(1),
            &Line::Header(2),
            &Line::Entries(8..9),
        )
    );
    for i in 0..9 {
        assert_eq!(map.line(map.line_of(i), 9), Line::Entries(i..i + 1));
    }
    assert_eq!(
        (g.group_of(3), g.entries(2), g.group_of(9)),
        (Some(1), 5..9, None)
    );

    for (range, expected) in [(0..1, 0..0), (3..6, 2..4), (4..8, 3..5), (0..12, 0..9)] {
        assert_eq!(map.entries_in(range.clone(), 9), expected, "{range:?}");
    }

    assert!(LineMap::new(1, Some(&g), 9).groups().is_some());
    assert!(LineMap::new(1, Some(&g), 10).groups().is_none());
    assert!(LineMap::new(3, Some(&g), 9).groups().is_none());
    assert!(
        LineMap::new(1, Some(&Groups::default()), 0)
            .groups()
            .is_none()
    );

    assert_eq!(g.fingerprint(), groups().fingerprint());
    let regrouped = Groups::new([Group::new(10, "Folders", 4), Group::new(40, "Other", 5)]);
    assert_ne!(g.fingerprint(), regrouped.fingerprint());
}

#[test]
fn grouped_geometry_hits_bands_steps_and_stuck_header() {
    let g = GroupedRows::new(groups(), H, 300.0).viewport_height(5.0 * H);
    assert_eq!((g.rect_of(0).y, g.rect_of(3).y), (H, 5.0 * H));
    for (pt, expected) in [
        (Point::new(10.0, 0.5 * H), None),
        (Point::new(10.0, 4.5 * H), None),
        (Point::new(10.0, 5.5 * H), Some(3)),
        (Point::new(10.0, 12.5 * H), None),
        (Point::new(-1.0, 5.5 * H), None),
    ] {
        assert_eq!(g.index_at(pt), expected, "{pt:?}");
    }

    assert_eq!(
        g.range_in(Rect::new(0.0, 3.5 * H, 50.0, 2.0 * H)),
        IndexRanges::from(2..4)
    );
    assert!(
        g.range_in(Rect::new(0.0, 4.2 * H, 50.0, 0.5 * H))
            .is_empty()
    );
    assert_eq!(
        g.range_in(Rect::new(10.0, 5.5 * H, 0.0, 0.0)),
        IndexRanges::from(3..4)
    );

    assert_eq!(g.neighbor(2, Direction::Down), Some(3));
    assert_eq!(g.neighbor(3, Direction::Up), Some(2));
    assert_eq!(g.neighbor(8, Direction::Down), None);
    assert_eq!(g.neighbor(3, Direction::Left), None);
    assert_eq!(g.page_step(), 3);
    assert_eq!(
        GroupedRows::new(groups(), H, 300.0)
            .viewport_height(H)
            .page_step(),
        1
    );

    let map = LineMap::new(1, Some(&groups()), 9);
    for (y, top, extent) in [
        (0.0, Some(0), H),
        (3.5 * H, Some(0), 0.5 * H),
        (4.0 * H, Some(1), H),
    ] {
        assert_eq!((map.top_group(y, H), map.stuck_extent(y, H)), (top, extent));
    }
    assert_eq!(LineMap::Packed(1).stuck_extent(4.0 * H, H), 0.0);

    assert_eq!(map.top_pad(7.0), 0.0);
    assert_eq!(LineMap::Packed(1).top_pad(7.0), 7.0);
    assert_eq!(LineMap::Packed(3).top_pad(7.0), 0.0);
    for (offset, shown, expected) in [
        (0.0, 0, 0.0),
        (-5.0, 0, 5.0),
        (3.5 * H, 0, -0.5 * H),
        (4.0 * H, 0, -H),
        (4.0 * H, 1, 0.0),
        (0.0, 1, -H),
    ] {
        assert_eq!(
            map.stuck_shift(offset, H, shown),
            expected,
            "offset={offset} shown={shown}"
        );
    }
}
