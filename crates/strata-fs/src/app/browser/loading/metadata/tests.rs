// SPDX-License-Identifier: MIT

use std::rc::Rc;

use super::super::super::{SortOrigin, ViewportFill};
use super::super::tests::Fixture;
use super::*;
use crate::app::browser::tests::support::{loc, lock_async, meta_update};
use crate::{
    model::MetadataValue,
    services::{DirectoryChange, DirectoryEvent},
};

fn loaded() -> Fixture {
    let f = Fixture::new(loc("/fixture"));
    f.batch(vec![f.entry("beta"), f.entry("alpha")]);
    f.finish();
    f.events.borrow_mut().clear();
    f
}

fn install_fill(f: &Fixture, full_sort: bool) -> RequestId {
    let id = f.browser.new_request_id();
    f.browser.fill_tokens.borrow_mut().insert(
        id,
        ViewportFill {
            depth: 0,
            directory_request: f.request(),
            tokens: HashMap::from([(f.entry("beta").location, 1)]),
            include_icon_details: false,
        },
    );
    if full_sort {
        f.browser.sort_awaiting_fill.borrow_mut().insert(
            0,
            SortFill {
                media: None,
                generation: 1,
                depth: 0,
                origin: SortOrigin::Chosen,
                fill_request: id,
                directory_request: f.request(),
                preferences: f.browser.preferences(),
            },
        );
    }
    id
}

fn upd(location: Location, size: u64) -> MetadataUpdate {
    MetadataUpdate {
        size: MetadataValue::Known(size),
        modified_unix_seconds: MetadataValue::Known(123),
        mode: MetadataValue::Known(0o644),
        ..meta_update(location)
    }
}

#[test]
fn metadata_fill_routing_token_validation_reentrancy_and_positioning() {
    let _g = lock_async();

    for full_sort in [false, true] {
        let f = loaded();
        let id = install_fill(&f, full_sort);
        f.browser.handle_directory_change(
            0,
            &f.location,
            DirectoryChange::Upsert(f.entry("aardvark")),
        );
        f.events.borrow_mut().clear();
        f.browser
            .handle_directory_event(DirectoryEvent::MetadataFilled {
                request_id: id,
                updates: vec![
                    upd(f.entry("beta").location, 41),
                    upd(f.entry("unrequested").location, 41),
                ],
            });
        let exp = if full_sort {
            MetadataValue::Known(41)
        } else {
            MetadataValue::Unknown
        };
        assert_eq!(f.browser.entry_at(0, 2).expect("ok").size, exp);
        assert_eq!(f.events.borrow().len(), usize::from(full_sort));

        let f = loaded();
        let id = install_fill(&f, full_sort);
        let repl = f.browser.new_request_id();
        f.browser
            .state
            .borrow_mut()
            .navigate(f.location.clone(), repl);
        f.browser
            .handle_directory_event(DirectoryEvent::MetadataFilled {
                request_id: id,
                updates: vec![upd(f.entry("beta").location, 41)],
            });
        assert!(f.events.borrow().is_empty());
    }

    for route in [Some(false), Some(true), None] {
        let f = loaded();
        let id = route.map(|s| install_fill(&f, s));
        let weak = Rc::downgrade(&f.browser);
        f.browser.observe(move |e| {
            if matches!(e, BrowserEvent::MetadataFilled { .. }) {
                weak.upgrade().expect("ok").navigate(loc("/replacement"));
            }
        });
        let u = upd(f.entry("beta").location, 41);
        if let Some(request_id) = id {
            f.browser
                .handle_directory_event(DirectoryEvent::MetadataFilled {
                    request_id,
                    updates: vec![u],
                });
        } else {
            // A delayed thumbnail must not update the row now occupying its old position.
            let before = f.browser.entry_at(0, 0).expect("alpha");
            f.browser
                .apply_thumbnail_metadata(0, 0, upd(f.entry("beta").location, 41));
            assert_eq!(f.browser.entry_at(0, 0), Some(before));
            f.browser.apply_thumbnail_metadata(0, 1, u);
        }
        assert_eq!(f.browser.active_location(), Some(loc("/replacement")));
        assert!(
            f.browser.fill_tokens.borrow().is_empty()
                && f.browser.sort_awaiting_fill.borrow().is_empty()
        );
    }

    let l = loc("/fixture/beta");
    let pos = position_updates(
        &HashMap::from([(l.clone(), 3)]),
        vec![
            upd(l.clone(), 41),
            upd(loc("/fixture/other"), 41),
            upd(l, 42),
        ],
    );
    assert_eq!(pos.len(), 2);
    assert_eq!((pos[0].0, pos[1].0), (3, 3));
    assert_eq!(
        (&pos[0].1.size, &pos[1].1.size),
        (&MetadataValue::Known(41), &MetadataValue::Known(42))
    );
}
