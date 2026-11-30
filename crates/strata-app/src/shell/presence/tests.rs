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
    test_support::{PATIENCE, folder_of, hosted, hosted_with_source},
};

const MODULE: &str = "shell::presence::tests";

/// Every tab's browser's presence, in strip order.
fn presences(app: &App) -> Vec<Presence> {
    tabs(app)
        .iter()
        .filter_map(|&key| tab_browser(app, key))
        .map(|browser| browser.freshness_input().presence)
        .collect()
}

fn settle(host: &mut Offscreen) {
    host.run_until(PATIENCE, |_| true);
    while host.turn() {}
}

struct NetworkStampSource {
    checks: Rc<Cell<usize>>,
}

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
    fn validate_location(&self, _location: &Location) -> Result<(), LocationValidationError> {
        Ok(())
    }

    fn enumerate(&self, request: DirectoryRequest, emit: Rc<dyn Fn(DirectoryEvent)>) -> LoadHandle {
        if request.location.native_path().is_none() {
            emit(DirectoryEvent::Stamp {
                request_id: request.id,
                stamp: Self::stamp(),
            });
        }
        emit(DirectoryEvent::Finished {
            request_id: request.id,
            truncated: false,
            can_trash: Some(false),
            can_delete: Some(false),
        });
        LoadHandle::new(|| {})
    }

    fn check_stamps(
        &self,
        locations: Vec<Location>,
        emit: Rc<dyn Fn(Location, StampAnswer)>,
    ) -> LoadHandle {
        self.checks.set(self.checks.get() + locations.len());
        for location in locations {
            emit(location, StampAnswer::Stamp(Self::stamp()));
        }
        LoadHandle::new(|| {})
    }
}

#[test]
fn only_the_active_tab_follows_the_window_s_focus_and_visibility() {
    hosted(
        MODULE,
        "only_the_active_tab_follows_the_window_s_focus_and_visibility",
        |mut host| {
            let folder = folder_of(&["one.txt"]);
            let location = Location::local(folder.path());
            host.app().open(location.clone());
            settle(&mut host);
            assert_eq!(presences(host.app()), vec![Presence::Focused]);

            let opened = location.clone();
            host.runtime()
                .update(move |app, tx| tab_strip::open_in_new_tab(app, opened, tx));
            settle(&mut host);
            assert_eq!(
                presences(host.app()),
                vec![Presence::Hidden, Presence::Focused]
            );

            host.runtime().window_focus(false);
            settle(&mut host);
            assert_eq!(
                presences(host.app()),
                vec![Presence::Hidden, Presence::Visible]
            );

            let opened = location.clone();
            host.runtime()
                .update(move |app, tx| tab_strip::open_in_new_tab(app, opened, tx));
            settle(&mut host);
            assert_eq!(
                presences(host.app()),
                vec![Presence::Hidden, Presence::Hidden, Presence::Visible]
            );

            host.runtime()
                .update(|app, tx| super::window_shown(app, false, tx));
            settle(&mut host);
            assert_eq!(presences(host.app()), vec![Presence::Hidden; 3]);

            host.runtime()
                .update(|app, tx| super::window_shown(app, true, tx));
            settle(&mut host);
            assert_eq!(
                presences(host.app()),
                vec![Presence::Hidden, Presence::Hidden, Presence::Visible]
            );

            host.runtime().window_focus(true);
            settle(&mut host);
            assert_eq!(
                presences(host.app()),
                vec![Presence::Hidden, Presence::Hidden, Presence::Focused]
            );
        },
    );
}

#[test]
fn switching_and_closing_tabs_transfers_presence_and_hides_parked_tabs() {
    hosted(
        MODULE,
        "switching_and_closing_tabs_transfers_presence_and_hides_parked_tabs",
        |mut host| {
            let folder = folder_of(&["one.txt"]);
            let location = Location::local(folder.path());
            host.app().open(location.clone());
            let first = shown_tab(host.app());

            let opened = location.clone();
            host.runtime()
                .update(move |app, tx| tab_strip::open_in_new_tab(app, opened, tx));
            let opened = location.clone();
            host.runtime()
                .update(move |app, tx| tab_strip::open_in_new_tab(app, opened, tx));
            settle(&mut host);
            let order = tabs(host.app()).to_vec();
            let (second, third) = (order[1], order[2]);
            assert_eq!(
                presences(host.app()),
                vec![Presence::Hidden, Presence::Hidden, Presence::Focused]
            );

            host.runtime().update(move |app, tx| {
                assert!(show(app, first, tx));
            });
            settle(&mut host);
            assert_eq!(
                presences(host.app()),
                vec![Presence::Focused, Presence::Hidden, Presence::Hidden]
            );

            host.runtime().window_focus(false);
            settle(&mut host);
            host.runtime().update(move |app, tx| {
                assert!(show(app, second, tx));
            });
            settle(&mut host);
            assert_eq!(
                presences(host.app()),
                vec![Presence::Hidden, Presence::Visible, Presence::Hidden]
            );

            host.runtime()
                .update(|app, tx| super::window_shown(app, false, tx));
            host.runtime().update(move |app, tx| {
                assert!(show(app, third, tx));
            });
            settle(&mut host);
            assert_eq!(presences(host.app()), vec![Presence::Hidden; 3]);

            host.runtime()
                .update(|app, tx| super::window_shown(app, true, tx));
            host.runtime().window_focus(true);
            settle(&mut host);
            assert_eq!(
                presences(host.app()),
                vec![Presence::Hidden, Presence::Hidden, Presence::Focused]
            );

            host.runtime().update(move |app, tx| {
                assert!(close(app, third, tx));
            });
            settle(&mut host);
            assert_eq!(
                presences(host.app()),
                vec![Presence::Hidden, Presence::Focused]
            );
        },
    );
}

#[test]
fn returning_to_a_parked_network_tab_triggers_a_freshness_check() {
    let checks = Rc::new(Cell::new(0));
    let source_checks = Rc::clone(&checks);
    hosted_with_source(
        MODULE,
        "returning_to_a_parked_network_tab_triggers_a_freshness_check",
        move || {
            Rc::new(NetworkStampSource {
                checks: Rc::clone(&source_checks),
            })
        },
        |mut host| {
            let network = Location::uri("sftp://host/share");
            let local = folder_of(&["local.txt"]);
            host.app().open(network.clone());
            let loaded = host.run_until(PATIENCE, |host| {
                host.app().browser().active_location().as_ref() == Some(&network)
            });
            assert!(loaded, "the network tab finishes its initial listing");
            settle(&mut host);
            let first = shown_tab(host.app());
            assert_eq!(checks.get(), 0);

            let second_location = Location::local(local.path());
            host.runtime()
                .update(move |app, tx| tab_strip::open_in_new_tab(app, second_location, tx));
            settle(&mut host);
            let second = shown_tab(host.app());
            assert_eq!(
                presences(host.app()),
                vec![Presence::Hidden, Presence::Focused]
            );
            assert_eq!(checks.get(), 0);

            host.runtime().update(move |app, tx| {
                assert!(show(app, first, tx));
            });
            settle(&mut host);
            assert_eq!(
                presences(host.app()),
                vec![Presence::Focused, Presence::Hidden]
            );
            assert_eq!(
                checks.get(),
                1,
                "returning to the parked tab triggers a Hidden -> Focused stamp check"
            );

            host.runtime().update(move |app, tx| {
                assert!(show(app, second, tx));
            });
            host.runtime().window_focus(false);
            settle(&mut host);
            host.runtime().update(move |app, tx| {
                assert!(show(app, first, tx));
            });
            settle(&mut host);
            assert_eq!(
                presences(host.app()),
                vec![Presence::Visible, Presence::Hidden]
            );
            assert_eq!(
                checks.get(),
                1,
                "switching while unfocused transitions Hidden -> Visible without a focus check"
            );

            host.runtime().window_focus(true);
            settle(&mut host);
            assert_eq!(
                checks.get(),
                2,
                "regaining window focus runs the deferred Visible -> Focused stamp check"
            );
        },
    );
}
