// SPDX-License-Identifier: MIT

use super::*;
use crate::{
    adapters::{FsOp, FsQuirks, LocalFileSource, Quirks, mount_lanes},
    test_support::Gate,
};

fn pump_until(done: impl Fn() -> bool) -> bool {
    let ctx = glib::MainContext::default();
    let dl = Instant::now() + Duration::from_secs(10);
    while !done() && Instant::now() < dl {
        ctx.iteration(false);
        std::thread::sleep(Duration::from_millis(1));
    }
    done()
}

#[test]
fn a_folder_that_failed_while_its_mount_was_stalled_reloads_once_the_mount_answers() {
    #[derive(Clone, Copy)]
    enum Waiting {
        CheckOfFolder,
        Gvfs,
        OutlivingListing,
        FailedAnswering,
    }
    use Waiting::*;
    let _serial = lock_async();

    for (row, waiting) in [
        ("check gave up", CheckOfFolder),
        ("gvfs request", Gvfs),
        ("queued behind listing", OutlivingListing),
        ("failed answering", FailedAnswering),
    ] {
        let root = tempfile::tempdir().expect("ok");
        let folder = root.path().join("folder");
        std::fs::create_dir_all(folder.join("stalled")).expect("ok");
        std::fs::create_dir(folder.join("broken")).expect("ok");
        std::fs::write(folder.join("stalled/listed.txt"), "").expect("ok");
        let gate = Gate::default();
        let _quirks = FsQuirks::install(
            root.path(),
            Quirks {
                before: vec![(FsOp::FolderStamp, "stalled", 0, gate.racer())],
                fail: vec![(FsOp::FolderStamp, "broken", 0, rustix::io::Errno::IO)],
                ..Default::default()
            },
        );
        let target = match waiting {
            CheckOfFolder | OutlivingListing => Location::local(folder.join("stalled")),
            Gvfs => Location::uri("sftp://strata-recovering-backend.invalid/share"),
            FailedAnswering => Location::local(folder.join("broken")),
        };
        let browser = Browser::new(Rc::new(LocalFileSource));
        let events = recorded(&browser);
        let reloads = || count_ev!(events, BrowserEvent::ColumnReloaded { depth: 0 });
        let state_is = |pred: fn(&LoadState) -> bool| {
            browser
                .state
                .borrow()
                .columns
                .first()
                .is_some_and(|c| pred(&c.load_state))
        };
        let failed = || state_is(|s| matches!(s, LoadState::Error(_)));
        let loading = || state_is(|s| matches!(s, LoadState::Loading));

        let (mut check, mut request) = (None, None);
        match waiting {
            CheckOfFolder => {
                check =
                    Some(LocalFileSource.validate_location_async(target.clone(), Rc::new(|_| {})));
            }
            Gvfs => {
                let auth = mount_lanes::authority(target.uri_value().unwrap_or_default());
                request = mount_lanes::admit_remote(auth, mount_lanes::Class::Interactive).ok();
            }
            OutlivingListing => {
                request =
                    mount_lanes::admit(&folder.join("stalled"), mount_lanes::Class::Interactive)
                        .ok();
                browser.navigate(target.clone());
                assert!(pump_until(|| gate.reached()), "{row}");
                browser.retry_column(0);
                for _ in 0..50 {
                    glib::MainContext::default().iteration(false);
                }
            }
            FailedAnswering => {}
        }

        assert!(
            matches!(waiting, FailedAnswering)
                || pump_until(|| LocalFileSource.responsiveness(&target) == Responsiveness::Stalled),
            "{row}"
        );
        drop(check.take());
        if !matches!(waiting, OutlivingListing) {
            browser.navigate(target.clone());
        }
        assert!(
            if matches!(waiting, OutlivingListing) {
                loading()
            } else {
                pump_until(failed)
            },
            "{row}"
        );
        let r0 = reloads();
        browser.follow_responsiveness();
        assert_eq!(reloads() - r0, 0, "{row}");

        assert!(
            pump_until(|| !glib::MainContext::default().pending()),
            "{row}"
        );
        gate.release();
        if matches!(waiting, OutlivingListing) {
            let dl = Instant::now() + Duration::from_secs(10);
            while !glib::MainContext::default().pending() && Instant::now() < dl {
                std::thread::sleep(Duration::from_millis(1));
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        if let Some(req) = request.take() {
            req.progress().beat();
        }
        assert!(
            pump_until(|| LocalFileSource.responsiveness(&target) == Responsiveness::Answering),
            "{row}"
        );
        if matches!(waiting, OutlivingListing) {
            assert!(pump_until(failed), "{row}");
        }
        let r1 = reloads();
        browser.follow_responsiveness();
        pump_until(|| !loading());
        browser.follow_responsiveness();
        let exp = match waiting {
            CheckOfFolder | OutlivingListing => (owned(&["listed.txt"]), 1, false),
            Gvfs => (Vec::new(), 1, true),
            FailedAnswering => (Vec::new(), 0, true),
        };
        assert_eq!(
            (names_at(&browser, 0), reloads() - r1, failed()),
            exp,
            "{row}"
        );
    }
}
