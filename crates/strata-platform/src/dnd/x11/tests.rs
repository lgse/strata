// SPDX-License-Identifier: MIT

use super::*;

#[test]
fn button_mapping_ask_descriptions_and_icon_crop() {
    assert!(is_primary(&[1, 2, 3], 1) && !is_primary(&[1, 2, 3], 3));
    assert!(is_primary(&[3, 2, 1], 3) && !is_primary(&[3, 2, 1], 1));
    assert!(is_primary(&[], 1));
    assert_eq!(
        descriptions(Actions::COPY | Actions::MOVE | Actions::ASK),
        b"Copy\0Move\0Ask\0"
    );

    let image = DragImage::new(vec![255u8; 70_000 * 2 * 4], 70_000, 2).unwrap();
    let (iw, ih, px) = icon_pixels(&image);
    assert_eq!(
        (iw, ih, px.len()),
        (ICON_MAX as u16, 2, ICON_MAX as usize * 2 * 4)
    );
}

#[test]
fn icon_shape_keeps_only_visible_pixels() {
    let px = |a: u8| [0, 0, 0, a];
    // Row 0: clear, opaque, mostly opaque, clear. Row 1: shadow, clear, clear, opaque.
    let pixels: Vec<u8> = [0, 255, 200, 0, 100, 0, 0, 255]
        .into_iter()
        .flat_map(px)
        .collect();
    let runs: Vec<_> = opaque_runs(4, &pixels)
        .iter()
        .map(|r| (r.x, r.y, r.width, r.height))
        .collect();
    assert_eq!(runs, [(1, 0, 2, 1), (3, 1, 1, 1)]);
}

#[test]
fn finish_suppresses_pre_drop_hover_and_sends_post_drop_reply() {
    let make_incoming = |serial: u64, version: u32, drop_time: Option<u32>| Incoming {
        serial,
        source: 10,
        target: 20,
        key: "win".into(),
        version,
        mimes: Vec::new(),
        listed: Actions::COPY,
        time: 1,
        drop_time,
        told: true,
    };

    let mut incoming = Some(make_incoming(7, 5, None));
    assert_eq!(take_finished(&mut incoming, 99, None, |_| 0), None);
    assert!(incoming.is_some());
    assert_eq!(take_finished(&mut incoming, 7, None, |_| 0), None);
    assert!(incoming.is_none());

    incoming = Some(make_incoming(8, 5, Some(42)));
    assert_eq!(
        take_finished(&mut incoming, 8, Some(DragAction::Copy), |_| 77),
        Some((10, [20, 1, 77, 0, 0]))
    );
    assert!(incoming.is_none());

    incoming = Some(make_incoming(9, 4, Some(43)));
    assert_eq!(
        take_finished(&mut incoming, 9, None, |_| 0),
        Some((10, [20, 0, 0, 0, 0]))
    );
    assert!(incoming.is_none());
}

#[test]
fn only_a_named_action_ends_a_version_five_drop_moved() {
    use DragAction::{Copy, Link, Move};
    for (version, accepted, named, last_status, want) in [
        (5, true, Some(Move), Some(Move), DragOutcome::Moved),
        (5, true, Some(Link), Some(Move), DragOutcome::Linked),
        (5, true, Some(Copy), Some(Move), DragOutcome::Copied),
        // Accepted, but the target does not say what it did with the data.
        (5, true, None, Some(Move), DragOutcome::Copied),
        (5, false, Some(Move), Some(Move), DragOutcome::Cancelled),
        (5, false, None, None, DragOutcome::Cancelled),
        // Before version 5 the message carries neither field.
        (4, false, None, Some(Move), DragOutcome::Moved),
        (4, false, None, Some(Link), DragOutcome::Linked),
        (4, false, None, None, DragOutcome::Copied),
    ] {
        let finished = Finished {
            version,
            accepted,
            named,
            last_status,
        };
        assert_eq!(
            finished.outcome(),
            want,
            "{version} {accepted} {named:?} {last_status:?}"
        );
    }
}
