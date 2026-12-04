// SPDX-License-Identifier: MIT

use std::io::Cursor;

use super::*;

const SHEET: Sheet = Sheet {
    width: 2,
    height: 1,
    count: 8,
    duration_us: 16_000_000,
};

fn with_cells(cells: &[(u32, &[u8])], end: bool) -> Vec<u8> {
    let mut b = Vec::new();
    SHEET.write(&mut b).expect("s");
    for (i, px) in cells {
        write_cell(&mut b, *i, px).expect("c");
    }
    if end {
        write_end(&mut b, SHEET).expect("e");
    }
    b
}

#[test]
fn subdivision_timing_wire_roundtrip_and_validation() {
    assert_eq!(subdivision_order(8), [4, 2, 6, 1, 3, 5, 7, 0]);
    for n in [1, 2, 3, 8, 47, 48] {
        let mut o = subdivision_order(n);
        o.sort_unstable();
        assert!(o.iter().copied().eq(0..n));
    }
    assert_eq!(cell_count(1_000_000), MIN_CELLS);
    assert_eq!(cell_count(60_000_000), 30);
    assert_eq!(cell_count(7_200_000_000), MAX_CELLS);
    assert_eq!(
        (SHEET.cell_time_us(0), SHEET.cell_time_us(7)),
        (1_000_000, 15_000_000)
    );
    assert_eq!(
        [
            SHEET.cell_at(0),
            SHEET.cell_at(2_999_999),
            SHEET.cell_at(16_000_000),
            SHEET.cell_at(u64::MAX)
        ],
        [0, 1, 7, 7]
    );

    let mut r = Cursor::new(with_cells(&[(4, &[1; 8]), (0, &[2; 8])], true));
    let s = Sheet::read(&mut r).expect("s");
    assert_eq!(s, SHEET);
    let mut cr = CellReader::new(s);
    assert_eq!(cr.read(&mut r).expect("0"), Some((4, vec![1; 8])));
    assert_eq!(cr.read(&mut r).expect("1"), Some((0, vec![2; 8])));
    assert!(cr.read(&mut r).expect("end").is_none() && cr.read(&mut r).is_err());

    for bad in [
        with_cells(&[(4, &[1; 8]), (4, &[1; 8])], false),
        with_cells(&[(1, &[1; 7])], false),
        with_cells(&[(9, &[1; 8])], false),
    ] {
        let mut r = Cursor::new(bad);
        let mut cr = CellReader::new(Sheet::read(&mut r).expect("s"));
        while cr.read(&mut r).ok().flatten().is_some() {}
        assert!(cr.read(&mut r).is_err());
    }

    for bad in [
        Sheet { width: 0, ..SHEET },
        Sheet {
            height: MAX_CELL_EDGE + 1,
            ..SHEET
        },
        Sheet { count: 0, ..SHEET },
        Sheet {
            count: MAX_CELLS + 1,
            ..SHEET
        },
        Sheet {
            duration_us: 0,
            ..SHEET
        },
        Sheet {
            duration_us: MAX_DURATION_US,
            ..SHEET
        },
    ] {
        let mut b = Vec::new();
        bad.write(&mut b).expect("s");
        assert!(Sheet::read(&mut Cursor::new(b)).is_err());
    }
    assert!(Sheet::read(&mut Cursor::new(b"STRPEAK1".repeat(4))).is_err());
}
