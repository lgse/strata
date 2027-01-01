// SPDX-License-Identifier: MIT

use std::{cell::Cell, rc::Rc, time::Duration};

use rune::{Key, KeyEvent};
use strata_core::model::Location;

use crate::{
    application::{
        CONNECTING_DELAY,
        argument::{CANCEL_KEY, STATUS_KEY},
    },
    commands,
    host::offscreen::Offscreen,
    mount_prompts::tests::{click_key, wait_key},
    open_failed::{MountRunner, set_mount_runner},
    test_support::{
        PATIENCE, folder_of, hosted_with_source, remote::RemoteFileSource, send_key, view::idle,
    },
};

const MODULE: &str = "open_failed::connecting::tests";
const SHARE: &str = "smb://nas.example/docs";

/// Counts the mounts under way, none of which ever finishes.
fn hang_mounts(host: &mut Offscreen) -> Rc<Cell<usize>> {
    struct UnderWay(Rc<Cell<usize>>);
    impl Drop for UnderWay {
        fn drop(&mut self) {
            self.0.set(self.0.get() - 1);
        }
    }
    let count = Rc::new(Cell::new(0));
    let counted = Rc::clone(&count);
    let runner: MountRunner = Rc::new(move |_, _, _| {
        counted.set(counted.get() + 1);
        let under_way = UnderWay(Rc::clone(&counted));
        Box::pin(async move {
            let _under_way = under_way;
            std::future::pending().await
        })
    });
    host.runtime()
        .update(move |app, _| set_mount_runner(app, Some(runner)));
    count
}

fn navigate(host: &mut Offscreen, location: Location) {
    host.runtime()
        .update(move |app, _| app.browser.navigate_location(location, true));
}

fn descend(host: &mut Offscreen, depth: usize, uri: &'static str) {
    host.runtime()
        .update(move |app, _| app.browser.descend(depth, Location::uri(uri)));
}

#[track_caller]
fn wait_active(host: &mut Offscreen, expected: &Location) {
    assert!(host.run_until(PATIENCE, |h| {
        h.app().browser().active_location().as_ref() == Some(expected)
    }));
}

#[test]
fn a_slow_open_shows_the_card_until_it_ends_is_cancelled_or_is_left_behind() {
    let source = RemoteFileSource::new();
    let remote = source.clone();
    hosted_with_source(
        MODULE,
        "a_slow_open_shows_the_card_until_it_ends_is_cancelled_or_is_left_behind",
        move || Rc::new(source),
        move |host| run(host, &remote),
    );
}

fn run(mut host: Offscreen, remote: &RemoteFileSource) {
    let share = Location::uri(SHARE);
    let mounts = hang_mounts(&mut host);

    // A tab without a folder has nowhere to stay.
    navigate(&mut host, share.clone());
    wait_key(&mut host, STATUS_KEY, true);
    click_key(&mut host, CANCEL_KEY);
    wait_active(&mut host, &Location::local(crate::launch::home_directory()));
    assert!(host.run_until(PATIENCE, |_| mounts.get() == 0));

    let folder = folder_of(&["a.txt"]);
    let start = Location::local(folder.path());
    navigate(&mut host, start.clone());
    wait_active(&mut host, &start);
    navigate(&mut host, share.clone());
    wait_key(&mut host, STATUS_KEY, true);
    assert_eq!(mounts.get(), 1);
    click_key(&mut host, CANCEL_KEY);
    wait_key(&mut host, STATUS_KEY, false);
    assert!(host.run_until(PATIENCE, |_| mounts.get() == 0));
    assert_eq!(host.app().browser().active_location(), Some(start.clone()));

    // A mounted share can be slow to answer too.
    remote.mark_mounted(SHARE);
    remote.hold_validations(true);
    navigate(&mut host, share.clone());
    wait_key(&mut host, STATUS_KEY, true);
    remote.hold_validations(false);
    wait_active(&mut host, &share);
    wait_key(&mut host, STATUS_KEY, false);

    // Replacing the column a share was opened from leaves its mount running, unwanted.
    let server = "smb://nas.example";
    remote.mark_mounted("network:///");
    remote.mark_mounted(server);
    navigate(&mut host, Location::uri("network:///"));
    wait_active(&mut host, &Location::uri("network:///"));
    descend(&mut host, 0, server);
    wait_active(&mut host, &Location::uri(server));
    descend(&mut host, 1, "smb://nas.example/photos");
    wait_key(&mut host, STATUS_KEY, true);
    descend(&mut host, 0, SHARE);
    wait_active(&mut host, &share);
    wait_key(&mut host, STATUS_KEY, false);
    assert_eq!(mounts.get(), 1);

    host.runtime().update(|app, tx| {
        commands::run(app, "connect-to-server", commands::On::Focus, tx);
    });
    idle(&mut host);
    send_key(
        &mut host,
        KeyEvent::from(Key::Text("smb://nas.example/music".into())),
    );
    idle(&mut host);
    send_key(&mut host, KeyEvent::from(Key::Enter));
    assert!(
        !host.run_until(CONNECTING_DELAY + Duration::from_millis(300), |h| {
            h.elements()
                .iter()
                .any(|element| element.key.as_deref() == Some(STATUS_KEY))
        }),
        "the dialog reports its own progress"
    );
    assert_eq!(mounts.get(), 1);
}
