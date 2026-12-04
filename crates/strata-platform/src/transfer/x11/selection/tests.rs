// SPDX-License-Identifier: MIT

use x11rb::protocol::xproto::SELECTION_REQUEST_EVENT;

use super::super::super::data::SourceSpec;
use super::*;

#[test]
fn request_timestamp_wrap_and_cancelled_takes_preserve_order() {
    let owned = |time| Owned {
        id: SourceId::next(),
        spec: SourceSpec::new(),
        time,
    };
    let req = |time| SelectionRequestEvent {
        response_type: SELECTION_REQUEST_EVENT,
        sequence: 0,
        time,
        owner: 1,
        requestor: 2,
        selection: 3,
        target: 4,
        property: 5,
    };
    for (r, o, early) in [
        (5, 10, true),
        (10, 5, false),
        (7, 7, false),
        (CURRENT_TIME, 7, false),
        (3, u32::MAX - 3, false),
        (u32::MAX - 3, 3, true),
    ] {
        assert_eq!(predates(&req(r), &owned(o)), early, "req={r} owned={o}");
    }

    let take = |id| Owning {
        sel: 1,
        id,
        spec: SourceSpec::new(),
        cancelled: false,
    };
    let (a, b) = (SourceId::next(), SourceId::next());
    let mut takes = Takes::default();
    takes.push(take(a));
    takes.push(take(b));
    assert!(takes.cancel(a) && !takes.cancel(a));
    assert!(takes.next().is_none());
    assert_eq!(takes.next().map(|o| o.id), Some(b));
    assert!(takes.next().is_none());
}
