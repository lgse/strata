// SPDX-License-Identifier: MIT

use std::{cell::Cell, rc::Rc, time::SystemTime};

use strata_core::model::Location;
use strata_fs::{
    app::Presence,
    services::{
        DirectoryEvent, DirectoryRequest, DirectoryStamp, FileSource, LoadHandle,
        LocationValidationError, StampAnswer,
    },
};

use crate::{
    App,
    host::offscreen::Offscreen,
    shell::tabs::{close, show, shown_tab, tab_browser, tabs},
    tab_strip,
    test_support::{PATIENCE, folder_of, hosted_with_source},
};

fn presences(app: &App) -> Vec<Presence> {
    tabs(app)
        .iter()
        .filter_map(|&k| tab_browser(app, k))
        .map(|b| b.freshness_input().presence)
        .collect()
}
fn settle(host: &mut Offscreen) {
    host.run_until(PATIENCE, |_| true);
    while host.turn() {}
}

struct NetworkStampSource(Rc<Cell<usize>>);

impl NetworkStampSource {
    fn stamp() -> Box<DirectoryStamp> {
        Box::new(DirectoryStamp {
            modified: (1_700_000_000, 0),
            changed: None,
            identity: None,
            mount: None,
            outside_writers: true,
            coarse_window: None,
            daemon_cache: None,
            read_at: SystemTime::UNIX_EPOCH,
        })
    }
}

impl FileSource for NetworkStampSource {
    fn validate_location(&self, _: &Location) -> Result<(), LocationValidationError> {
        Ok(())
    }
    fn enumerate(&self, req: DirectoryRequest, emit: Rc<dyn Fn(DirectoryEvent)>) -> LoadHandle {
        if req.location.native_path().is_none() {
            emit(DirectoryEvent::Stamp {
                request_id: req.id,
                stamp: Self::stamp(),
            });
        }
        emit(DirectoryEvent::Finished {
            request_id: req.id,
            truncated: false,
            can_trash: Some(false),
            can_delete: Some(false),
        });
        LoadHandle::new(|| {})
    }
    fn check_stamps(
        &self,
        locs: Vec<Location>,
        emit: Rc<dyn Fn(Location, StampAnswer)>,
    ) -> LoadHandle {
        self.0.set(self.0.get() + locs.len());
        for loc in locs {
            emit(loc, StampAnswer::Stamp(Self::stamp()));
        }
        LoadHandle::new(|| {})
    }
}

#[test]
fn tab_presence_tracks_focus_visibility_switches_closes_and_network_freshness() {
    use Presence::{Focused, Hidden, Visible};
    let checks = Rc::new(Cell::new(0));
    let src = Rc::clone(&checks);
    hosted_with_source(
        "shell::presence::tests",
        "tab_presence_tracks_focus_visibility_switches_closes_and_network_freshness",
        move || Rc::new(NetworkStampSource(Rc::clone(&src))),
        |mut host| {
            let net = Location::uri("sftp://host/share");
            let local = folder_of(&["local.txt"]);
            let loc = Location::local(local.path());
            host.app().open(net.clone());
            assert!(
                host.run_until(PATIENCE, |h| h.app().browser().active_location().as_ref()
                    == Some(&net))
            );
            settle(&mut host);
            let first = shown_tab(host.app());
            assert_eq!((presences(host.app()), checks.get()), (vec![Focused], 0));

            // 1) Returning to parked network tab checks freshness only when focused.
            let l2 = loc.clone();
            host.runtime()
                .update(move |a, tx| tab_strip::open_in_new_tab(a, l2, tx));
            settle(&mut host);
            let second = shown_tab(host.app());
            assert_eq!(
                (presences(host.app()), checks.get()),
                (vec![Hidden, Focused], 0)
            );

            host.runtime()
                .update(move |a, tx| assert!(show(a, first, tx)));
            settle(&mut host);
            assert_eq!(
                (presences(host.app()), checks.get()),
                (vec![Focused, Hidden], 1)
            );

            host.runtime()
                .update(move |a, tx| assert!(show(a, second, tx)));
            host.runtime().window_focus(false);
            settle(&mut host);
            host.runtime()
                .update(move |a, tx| assert!(show(a, first, tx)));
            settle(&mut host);
            assert_eq!(
                (presences(host.app()), checks.get()),
                (vec![Visible, Hidden], 1)
            );

            host.runtime().window_focus(true);
            settle(&mut host);
            assert_eq!(
                (presences(host.app()), checks.get()),
                (vec![Focused, Hidden], 2)
            );

            // 2) Window hide/show, focus, tab open/switch/close update every tab's presence.
            host.runtime().window_focus(false);
            host.runtime()
                .update(move |a, tx| tab_strip::open_in_new_tab(a, loc, tx));
            settle(&mut host);
            let third = tabs(host.app())[2];
            assert_eq!(presences(host.app()), vec![Hidden, Hidden, Visible]);

            host.runtime()
                .update(|a, tx| super::window_shown(a, false, tx));
            settle(&mut host);
            host.runtime()
                .update(move |a, tx| assert!(show(a, first, tx)));
            settle(&mut host);
            assert_eq!(presences(host.app()), vec![Hidden; 3]);

            host.runtime()
                .update(|a, tx| super::window_shown(a, true, tx));
            settle(&mut host);
            assert_eq!(presences(host.app()), vec![Visible, Hidden, Hidden]);

            host.runtime().window_focus(true);
            host.runtime()
                .update(move |a, tx| assert!(show(a, third, tx)));
            settle(&mut host);
            assert_eq!(presences(host.app()), vec![Hidden, Hidden, Focused]);

            host.runtime()
                .update(move |a, tx| assert!(close(a, third, tx)));
            settle(&mut host);
            assert_eq!(presences(host.app()), vec![Hidden, Focused]);
        },
    );
}
