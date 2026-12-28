// SPDX-License-Identifier: MIT

use std::{cell::RefCell, rc::Rc};

use futures_channel::oneshot;
use strata_core::model::Location;
use strata_fs::{adapters::remote_mounts, services::RemoteMountEvent};

use super::{Disconnecting, begin_disconnect};
use crate::{
    App,
    host::offscreen::Offscreen,
    launch, remote_status,
    test_support::{
        PATIENCE, hosted_with_source,
        remote::RemoteFileSource,
        send_key,
        view::{all, idle},
    },
};

const MODULE: &str = "sidebar::devices::release::tests";
const SHARE: &str = "sftp://alice@nas.test/";
const DOCS: &str = "sftp://alice@nas.test/docs";

type Answer = oneshot::Sender<Result<(), glib::Error>>;

fn dialog_texts(host: &Offscreen) -> Vec<String> {
    all(&host.tree(), &|node| node["role"] == "dialog")
        .into_iter()
        .flat_map(|dialog| {
            // The title names the dialog itself.
            std::iter::once(dialog)
                .chain(all(dialog, &|_| true))
                .filter_map(|node| node["name"].as_str().map(str::to_owned))
                .collect::<Vec<_>>()
        })
        .collect()
}

fn wait_at(host: &mut Offscreen, location: &Location) {
    assert!(
        host.run_until(PATIENCE, |h| {
            h.app().browser().active_location().as_ref() == Some(location)
        }),
        "at {:?}, not {location:?}",
        host.app().browser().active_location()
    );
    idle(host);
}

fn open_docs(host: &mut Offscreen) {
    host.runtime().update(|app: &mut App, _| {
        app.browser.navigate_location(Location::uri(DOCS), true);
    });
    wait_at(host, &Location::uri(DOCS));
}

/// Starts a disconnect whose unmount waits for the returned sender.
fn start(host: &mut Offscreen, still_mounted: bool) -> Answer {
    let (answer, answered) = oneshot::channel();
    let answered = RefCell::new(Some(answered));
    host.runtime().update(move |app: &mut App, tx| {
        let answered = answered.take().expect("one disconnect");
        begin_disconnect(
            app,
            Disconnecting {
                id: "nas".to_owned(),
                root: Location::uri(SHARE),
                unmount: move |_| async move { answered.await.expect("an answer") },
                still_mounted: move || still_mounted,
            },
            tx,
        );
    });
    wait_at(host, &Location::local(launch::home_directory()));
    answer
}

#[test]
fn a_disconnect_leaves_the_share_and_returns_only_when_it_is_still_mounted() {
    let source = RemoteFileSource::new();
    source.mark_mounted(DOCS);
    hosted_with_source(
        MODULE,
        "a_disconnect_leaves_the_share_and_returns_only_when_it_is_still_mounted",
        move || Rc::new(source),
        |mut host| {
            use gio::IOErrorEnum::{Busy, Cancelled, Closed};
            let _reset = remote_status::ResetGuard::new();
            remote_status::ensure_watching();
            let (docs, home) = (
                Location::uri(DOCS),
                Location::local(launch::home_directory()),
            );
            let error = |code| Err(glib::Error::new(code, "sftp://alice@nas.test/ is busy"));

            open_docs(&mut host);
            start(&mut host, true).send(error(Busy)).expect("waiting");
            assert!(host.run_until(PATIENCE, |h| !dialog_texts(h).is_empty()));
            let said = dialog_texts(&host);
            assert!(
                said.iter().any(|text| text == "Unable to disconnect")
                    && said.iter().any(|text| text.contains("in use"))
                    && !said.iter().any(|text| text.contains("nas.test")),
                "{said:?}"
            );
            assert!(!remote_status::is_errored(&docs));
            send_key(&mut host, rune::KeyEvent::from(rune::Key::Enter));
            assert!(host.run_until(PATIENCE, |h| dialog_texts(h).is_empty()));
            wait_at(&mut host, &docs);

            // Dismissing the "programs are using it" question is not a failure to report.
            start(&mut host, true)
                .send(error(Cancelled))
                .expect("waiting");
            wait_at(&mut host, &docs);
            assert!(dialog_texts(&host).is_empty());

            // The share went away although the unmount reported an error.
            start(&mut host, false)
                .send(error(Closed))
                .expect("waiting");
            assert!(host.run_until(PATIENCE, |h| !dialog_texts(h).is_empty()));
            assert_eq!(host.app().browser().active_location(), Some(home.clone()));
            send_key(&mut host, rune::KeyEvent::from(rune::Key::Enter));
            assert!(host.run_until(PATIENCE, |h| dialog_texts(h).is_empty()));

            open_docs(&mut host);
            start(&mut host, false).send(Ok(())).expect("waiting");
            idle(&mut host);
            remote_mounts::emit_for_test(RemoteMountEvent::Removed(Location::uri(SHARE)));
            idle(&mut host);
            assert_eq!(host.app().browser().active_location(), Some(home));
            assert!(dialog_texts(&host).is_empty() && !remote_status::is_errored(&docs));
        },
    );
}
