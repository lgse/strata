// SPDX-License-Identifier: MIT

use std::{cell::RefCell, path::Path};

use strata_core::model::{EntryKind, FileEntry, Location, MetadataValue as MV};

use super::{Details, Filler, Fills, SCROLL_SETTLE, ScrollSettle};
use crate::{
    listing::{Column, Edit, Row},
    slots::Ids,
};

fn photo(i: usize) -> FileEntry {
    let name = format!("p{i}.png");
    FileEntry {
        location: Location::local(Path::new("/photos").join(&name)),
        thumbnail_path: None,
        native_name: name.clone().into(),
        display_name: name,
        kind: EntryKind::File,
        size: MV::Unknown,
        modified_unix_seconds: MV::Unknown,
        created_unix_seconds: MV::Unknown,
        recent_unix_seconds: MV::Unknown,
        recent_uri: None,
        mode: MV::Unknown,
        image_dimensions: MV::Unknown,
        child_count: MV::Unknown,
        duration_seconds: MV::Unknown,
        listable: MV::Unavailable,
        is_hidden: false,
    }
}

#[derive(Default)]
struct Recorder {
    entries: RefCell<Vec<FileEntry>>,
    details: RefCell<Vec<(usize, bool)>>,
    priorities: RefCell<usize>,
}

impl Recorder {
    fn of(len: usize) -> Self {
        Self {
            entries: RefCell::new((0..len).map(photo).collect()),
            ..Self::default()
        }
    }
    fn take(&self) -> Vec<usize> {
        self.take_details().into_iter().map(|(p, _)| p).collect()
    }
    fn take_details(&self) -> Vec<(usize, bool)> {
        std::mem::take(&mut self.details.borrow_mut())
    }
}

impl Filler for Recorder {
    fn entry_at(&self, _: usize, p: usize) -> Option<FileEntry> {
        self.entries.borrow().get(p).cloned()
    }
    fn request(&self, (_, p): (usize, usize), _: Location, details: bool) {
        self.details.borrow_mut().push((p, details));
    }
    fn prioritize(&self, _: usize, _: &[Location]) {
        *self.priorities.borrow_mut() += 1;
    }
    fn touched(&self, _: &Location) -> bool {
        false
    }
}

fn listing(b: &Recorder, ids: &Ids) -> Column {
    let mut c = Column::new(Location::local("/photos"), false, None);
    c.apply(Edit::Replace(
        b.entries
            .borrow()
            .iter()
            .map(|e| Row::of(e.clone(), ids))
            .collect(),
    ));
    c
}

#[test]
fn scroll_batching_refill_invalidate_details_and_settle() {
    let ids = Ids::default();
    let b = Recorder::of(100);
    let col = listing(&b, &ids);
    let mut fills = Fills::new(Details::All);

    fills.see(0..20);
    fills.request(&b, 0, &col);
    assert_eq!(b.take(), (0..25).collect::<Vec<_>>());
    fills.request(&b, 0, &col);
    assert!(b.take().is_empty() && *b.priorities.borrow() == 1);

    for s in 1..=40 {
        fills.see(s..s + 20);
    }
    fills.request(&b, 0, &col);
    assert_eq!((*b.priorities.borrow(), b.take()), (2, (35..65).collect()));
    fills.see(0..20);
    fills.request(&b, 0, &col);
    assert_eq!(b.take(), (0..25).collect::<Vec<_>>());

    // Refill does not re-scan; structural insert re-checks partial fill; invalidate re-admits all.
    let b = Recorder::of(3);
    let mut col = listing(&b, &ids);
    let mut fills = Fills::new(Details::All);
    fills.see(0..3);
    fills.request(&b, 0, &col);
    assert_eq!(b.take(), [0, 1, 2]);
    {
        let mut e = b.entries.borrow_mut();
        for row in &mut e[..2] {
            (row.size, row.modified_unix_seconds, row.mode) =
                (MV::Known(10), MV::Known(1), MV::Known(0o644));
        }
        e[1].image_dimensions = MV::Known((320, 180));
    }
    let refilled = (0..2)
        .map(|p| (p, Row::of(b.entries.borrow()[p].clone(), &ids)))
        .collect();
    col.apply(Edit::Refill(refilled));
    fills.request(&b, 0, &col);
    assert!(b.take().is_empty() && *b.priorities.borrow() == 1);

    let extra = photo(3);
    b.entries.borrow_mut().push(extra.clone());
    col.apply(Edit::Insert(vec![(3, vec![Row::of(extra.clone(), &ids)])]));
    fills.request(&b, 0, &col);
    assert_eq!(b.take(), [0, 3]);
    fills.invalidate();
    fills.request(&b, 0, &col);
    assert_eq!(b.take(), [0, 2, 3]);

    // Details modes & upgrade to Details::All.
    let dir = FileEntry {
        kind: EntryKind::Directory,
        listable: MV::Known(true),
        size: MV::Known(1),
        modified_unix_seconds: MV::Known(1),
        ..photo(0)
    };
    let file = FileEntry {
        size: MV::Known(1),
        modified_unix_seconds: MV::Known(1),
        child_count: MV::Known(1),
        ..photo(1)
    };
    let b = Recorder {
        entries: RefCell::new(vec![dir, file]),
        ..Recorder::default()
    };
    let col = listing(&b, &ids);
    for (mut f, exp) in [
        (Fills::unfilled(Details::Folders), vec![(0, true)]),
        (Fills::unfilled(Details::Off), vec![]),
        (Fills::new(Details::Folders), vec![(0, true), (1, false)]),
    ] {
        f.see(0..2);
        f.request(&b, 0, &col);
        assert_eq!(b.take_details(), exp);
    }
    let mut f = Fills::new(Details::Folders);
    f.see(0..2);
    f.request(&b, 0, &col);
    let _ = b.take_details();
    f.set_details(Details::All);
    f.request(&b, 0, &col);
    assert_eq!(b.take_details(), [(0, true), (1, true)]);

    // ScrollSettle thumb drag deferral & immediate flush on release.
    let mut settle = ScrollSettle::default();
    settle.visit(&Location::local("/tmp/big"));
    settle.see(&(0..30));
    assert!(settle.settled(0.0, false).is_ok() && settle.settled_for_drag(0.0, false).is_ok());
    settle.see(&(500..530));
    assert!(settle.settled(2.0, true).is_err() && settle.settled_for_drag(2.0, true).is_err());
    assert!(settle.settled(2.0 + SCROLL_SETTLE + 0.001, true).is_ok());
    settle.see(&(9000..9030));
    assert!(settle.settled(3.0, true).is_err() && settle.settled(3.016, false).is_ok());
}
