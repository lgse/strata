// SPDX-License-Identifier: MIT

use super::*;
use crate::{
    dnd,
    host::offscreen::Offscreen,
    shelf,
    test_support::{
        PATIENCE, fixture,
        remote::remote_file_entry,
        view::{hosted_in, idle},
    },
};
use strata_components::collection::element::row_key;

const STALLED: &str = "test-stalled://server/share/a.txt";

pub(super) async fn before_probe(locations: &[Location]) {
    if locations.iter().any(|loc| loc.uri_value() == Some(STALLED)) {
        std::future::pending::<()>().await;
    }
}

pub(in crate::shelf) fn drag_row(host: &mut Offscreen, id: EntryId) {
    let key = row_key(id);
    let [x, y, w, h] = host
        .elements()
        .into_iter()
        .find(|el| !el.exiting && el.key.as_deref() == Some(&key))
        .unwrap()
        .visible;
    let (x, y) = (x + w / 2.0, y + h / 2.0);
    host.runtime().pointer_move(x, y);
    host.turn();
    host.runtime().pointer_down(x, y);
    host.turn();
    host.runtime().pointer_move(x - 30.0, y);
    host.turn();
}

#[test]
fn local_drag_after_reopen_does_not_wait_for_a_stalled_remote() {
    hosted_in(
        "shelf::refresh::tests",
        "list",
        "local_drag_after_reopen_does_not_wait_for_a_stalled_remote",
        |mut host| {
            let root = fixture();
            let local = Location::local(root.path().join("todo.txt"));
            let first = Location::local(root.path().join("readme.md"));
            shelf::add_locations(host.app_mut(), vec![first, local.clone()]);
            assert!(host.run_until(PATIENCE, |h| !h.app().shelf.pending.any()));
            host.runtime().update(shelf::open);
            assert!(host.run_until(PATIENCE, |h| {
                let shelf = &h.app().shelf;
                shelf.items.iter().all(|item| !shelf.checking(item.id))
            }));
            host.runtime().update(shelf::close);
            idle(&mut host);

            // Substitute a stalled URI for the first admitted row only on reopen.
            let shelf = &mut host.app_mut().shelf;
            shelf.items[0].entry = remote_file_entry(Location::uri(STALLED), "a.txt");
            let (slow, fast) = (shelf.items[0].id, shelf.items[1].id);
            host.runtime().update(shelf::open);
            assert!(host.app().shelf.checking(fast));
            assert!(host.run_until(PATIENCE, |h| !h.app().shelf.checking(fast)));
            assert!(host.app().shelf.checking(slow));

            // Let a fresh notification overtake a completed local probe in the inbox.
            let parent = local.parent().expect("local fixture parent");
            std::fs::write(root.path().join("todo.txt"), [0; 37]).expect("grow the file");
            let delayed = crate::slots::Inbox::new();
            let shelf = &mut host.app_mut().shelf;
            let normal = std::mem::replace(&mut shelf.later, delayed.later());
            shelf.refresh_parent(&parent);
            shelf.later = normal;
            assert!(host.run_until(PATIENCE, |_| !delayed.is_empty()));
            host.app_mut().shelf.refresh_parent(&parent);
            host.app_mut().shelf.refresh_parent(&parent);
            host.runtime()
                .update_if(delayed.pop().expect("local probe").update);
            assert!(host.app().shelf.checking(fast));
            assert_eq!(
                host.app().shelf.items[1].detail(),
                strata_core::i18n::file_size(37),
                "ongoing notifications must still allow the measured size to advance"
            );
            assert!(host.run_until(PATIENCE, |h| !h.app().shelf.checking(fast)));
            idle(&mut host);
            drag_row(&mut host, fast);
            assert_eq!(dnd::drag_sources(host.app()), Some([local].as_slice()));
            assert!(host.app().shelf.checking(slow));
        },
    );
}
