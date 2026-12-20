// SPDX-License-Identifier: MIT

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;

use rune::clipboard::CopyError;

use crate::clipboard::api::{CopyId, Error, Limits, ReadError};
use crate::clipboard::files::{GNOME_COPIED_FILES, KDE_CUT_SELECTION, URI_LIST};
use crate::clipboard::hub::{Job, Posters};
use crate::transfer::{SourceSpec, Writer};

use super::{OwnedCopy, Probe, RuneEvent, RuneHandle, finish_read, map_write_error};

fn test_handle() -> (RuneHandle, Arc<AtomicBool>, mpsc::Receiver<()>) {
    let posters = Posters::default();
    let (tx, rx) = mpsc::channel();
    let pending = Arc::new(AtomicBool::new(false));
    posters.set(
        1,
        Arc::new(move |_: Job| {
            let _ = tx.send(());
        }),
        pending.clone(),
    );
    let handle = RuneHandle {
        events: Arc::new(Mutex::new(VecDeque::new())),
        owned: Arc::new(Mutex::new(HashMap::new())),
        probe: Arc::new(Probe::new()),
        posters,
    };
    (handle, pending, rx)
}

#[test]
fn build_offer_preserves_mimes_filters_invalid_and_revokes_on_clear_or_loss() {
    let calls = Arc::new(AtomicUsize::new(0));
    let calls_ref = calls.clone();
    let spec = SourceSpec::new()
        .with(
            GNOME_COPIED_FILES,
            Writer::lazy(move || {
                calls_ref.fetch_add(1, Ordering::SeqCst);
                b"cut\nfile:///tmp/demo.txt".to_vec()
            }),
        )
        .with("bad mime with spaces", Writer::bytes(*b"ignored"))
        .with(URI_LIST, Writer::bytes(*b"file:///tmp/demo.txt\r\n"))
        .with(KDE_CUT_SELECTION, Writer::bytes(*b"1"));

    let (handle, _, rx) = test_handle();
    let copy = CopyId(42);
    let revoked = Arc::new(AtomicBool::new(false));
    handle.owned.lock().expect("owned lock").insert(
        copy,
        OwnedCopy {
            revoked: revoked.clone(),
        },
    );

    let (offer, mimes) = handle.build_offer(&spec, copy, revoked);
    assert_eq!(mimes, vec![GNOME_COPIED_FILES, URI_LIST, KDE_CUT_SELECTION]);
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    assert_eq!(
        offer.resolve(GNOME_COPIED_FILES).as_deref(),
        Some(&b"cut\nfile:///tmp/demo.txt"[..])
    );
    assert_eq!(calls.load(Ordering::SeqCst), 1);

    // Clearing revokes the lazy writers locally, emits Lost once, and makes later on_lost a no-op.
    assert_eq!(handle.clear(copy), Ok(true));
    assert_eq!(handle.clear(copy), Ok(false));
    assert!(!handle.is_owned(copy));
    assert_eq!(offer.resolve(GNOME_COPIED_FILES), None);
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert!(rx.recv_timeout(Duration::from_secs(1)).is_ok());
    let mut drained = handle.events.lock().expect("events lock");
    assert_eq!(drained.pop_front(), Some(RuneEvent::Lost(copy)));
    assert_eq!(drained.pop_front(), Some(RuneEvent::Selection(None)));
    drop(drained);

    offer.fire_lost();
    assert!(handle.events.lock().expect("events lock").is_empty());
}

#[test]
fn write_error_and_read_limit_mapping() {
    assert_eq!(
        map_write_error(CopyError::Failed(
            "no Wayland input to own the clipboard with yet".into()
        )),
        Error::NoSerial
    );
    assert_eq!(
        map_write_error(CopyError::Failed("clipboard worker stopped".into())),
        Error::Platform("clipboard worker stopped".into())
    );

    let lim = Limits {
        max_bytes: 4,
        ..Limits::default()
    };
    assert_eq!(
        finish_read(Some(b"abcd".to_vec()), lim),
        Ok(b"abcd".to_vec())
    );
    assert_eq!(
        finish_read(Some(b"abcde".to_vec()), lim),
        Err(ReadError::TooLarge)
    );
    assert_eq!(finish_read(None, lim), Err(ReadError::NothingOffered));
}

#[test]
fn probe_publishes_updates_drops_stale_fetches_and_times_out_refused_writes() {
    let (handle, pending, rx) = test_handle();
    let (enter_tx, enter_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let release_rx = Arc::new(Mutex::new(release_rx));
    let call_num = Arc::new(AtomicUsize::new(0));
    let call_ref = call_num.clone();
    let release_ref = release_rx.clone();

    handle.spawn_probe(move || {
        match call_ref.fetch_add(1, Ordering::SeqCst) {
            0 => vec![GNOME_COPIED_FILES.to_owned(), URI_LIST.to_owned()],
            1 => {
                // Simulate an in-flight probe superseded by a newer copy before returning.
                let _ = enter_tx.send(());
                let _ = release_ref.lock().expect("release lock").recv();
                vec!["text/plain".to_owned()]
            }
            _ => Vec::new(),
        }
    });

    // 1. Normal selection update.
    handle.probe.mark_dirty();
    assert!(rx.recv_timeout(Duration::from_secs(2)).is_ok());
    assert_eq!(
        handle.events.lock().expect("events lock").pop_front(),
        Some(RuneEvent::Selection(Some(vec![
            GNOME_COPIED_FILES.to_owned(),
            URI_LIST.to_owned(),
        ])))
    );

    // 2. Stale in-flight probe is dropped when a newer write bumps generation.
    pending.store(false, Ordering::SeqCst);
    handle.probe.mark_dirty();
    assert!(enter_rx.recv_timeout(Duration::from_secs(2)).is_ok());
    let copy = CopyId(77);
    let revoked = Arc::new(AtomicBool::new(false));
    handle.owned.lock().expect("owned lock").insert(
        copy,
        OwnedCopy {
            revoked: revoked.clone(),
        },
    );
    handle.probe.arm_write(copy, Duration::from_millis(25));
    let _ = release_tx.send(());

    // 3. No echo arrives for `copy`: echo timeout revokes it and emits Refused.
    assert!(rx.recv_timeout(Duration::from_secs(2)).is_ok());
    assert_eq!(
        handle.events.lock().expect("events lock").pop_front(),
        Some(RuneEvent::Refused(copy))
    );
    assert!(!handle.is_owned(copy));
    assert!(revoked.load(Ordering::Acquire));

    // 4. Empty selection update.
    pending.store(false, Ordering::SeqCst);
    handle.probe.mark_dirty();
    assert!(rx.recv_timeout(Duration::from_secs(2)).is_ok());
    assert_eq!(
        handle.events.lock().expect("events lock").pop_front(),
        Some(RuneEvent::Selection(None))
    );

    handle.probe.stop();
}
