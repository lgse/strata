// SPDX-License-Identifier: MIT

use std::collections::HashSet;
use std::rc::Rc;
use std::sync::Arc;

use rune::Tx;

use super::super::api::{Actions, DragAction, DropOffer};
use super::super::hub::{self, InPort, Job, Poster, Routed};
use super::super::session::Landing;
use super::{Dnd, InDrag};

pub(crate) struct TestDrop {
    pub(crate) port: Rc<dyn InPort>,
    pub(crate) mimes: Vec<String>,
    pub(crate) key: String,
}

impl<S: 'static> Dnd<S> {
    /// For the headless tests: `r` is routed to this window, as the hub would.
    pub(crate) fn route_for_test(&self, r: Routed, s: &mut S, tx: &mut Tx) {
        self.0.queue.borrow_mut().push_back(r);
        self.0.drain(s, tx);
    }

    pub(crate) fn set_poster_for_test(&self, poster: Poster) {
        *self.0.poster.borrow_mut() = Some(poster);
    }

    /// For the headless tests: runs a posted job, as the window's update would.
    pub(crate) fn run_job_for_test(&self, job: Job, s: &mut S, tx: &mut Tx) -> bool {
        self.0.run_job(job, s, tx)
    }

    pub(crate) fn drop_on_for_test(&self, drop: TestDrop, s: &mut S, tx: &mut Tx) -> bool {
        let TestDrop { port, mimes, key } = drop;
        let offer = DropOffer {
            mimes,
            actions: Actions::COPY,
            local: false,
            mods: None,
            serial: hub::next_id(),
            peeked: Vec::new(),
        };
        *self.0.drag.borrow_mut() = Some(InDrag {
            port,
            offer,
            local: None,
            landing: Landing::Accepting {
                key,
                action: DragAction::Copy,
                accept: String::new(),
            },
            at: (0.0, 0.0),
            peeks: HashSet::new(),
        });
        self.0.dropped(s, tx)
    }

    /// For the headless tests: the drag this window started, if any.
    pub(crate) fn drag_id_for_test(&self) -> Option<u64> {
        self.0.out.get()
    }
}

#[test]
fn failed_attach_leaves_dnd_handle_fields_untouched() {
    let app = rune::App::new(rune::AppSpec::new(
        "dnd-attach-fail",
        (80.0, 60.0),
        || (),
        |_, _| rune::el(),
    ));
    let app_handle = app.handle();
    let window = rune::open_window(rune::WindowSpec::from_app("dnd-closed", app));
    let dnd = Dnd::<()>::new();

    assert!(dnd.attach(&window, &app_handle).is_err());
    assert!(dnd.0.key.borrow().is_none());
    assert!(dnd.0.poster.borrow().is_none());

    let existing_poster: Poster = Arc::new(|_: Job| {});
    *dnd.0.key.borrow_mut() = Some("dnd-existing".into());
    *dnd.0.poster.borrow_mut() = Some(existing_poster.clone());

    assert!(dnd.attach(&window, &app_handle).is_err());
    assert_eq!(dnd.0.key.borrow().as_deref(), Some("dnd-existing"));
    assert!(
        dnd.0
            .poster
            .borrow()
            .as_ref()
            .is_some_and(|p| Arc::ptr_eq(p, &existing_poster))
    );
}
