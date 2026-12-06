// SPDX-License-Identifier: MIT

use std::{
    fs,
    sync::{
        Arc, Barrier, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    time::Duration,
};

use super::{Contents, Policy, Writer};
use crate::storage::{FileStamp, file_stamp};

#[test]
fn writer_serializes_jobs_survives_panics_coalesces_saves_and_tracks_rereads() {
    let writer = Writer::start("strata-settings-test");
    let ran = Arc::new(Mutex::new(Vec::new()));
    let held = writer.hold();
    let answers: Vec<_> = (0..3)
        .map(|i| {
            let ran = ran.clone();
            writer.run(move || {
                assert_ne!(i, 1, "injected failure");
                ran.lock()
                    .expect("ok")
                    .push((i, std::thread::current().id()));
                i
            })
        })
        .collect();
    assert!(!writer.flush(Duration::from_millis(50)) && ran.lock().expect("ok").is_empty());
    drop(held);
    assert!(writer.flush(Duration::from_secs(10)));
    let ran = ran.lock().expect("ok").clone();
    assert_eq!(ran.iter().map(|(i, _)| *i).collect::<Vec<_>>(), [0, 2]);
    assert!(
        ran.iter()
            .all(|(_, tid)| *tid != std::thread::current().id())
    );
    let got: Vec<_> = answers
        .into_iter()
        .map(|mut a| a.try_recv().ok().flatten())
        .collect();
    assert_eq!(got, [Some(0), None, Some(2)]);

    let dir = tempfile::tempdir().expect("ok");
    let (settings, state, gone) = (
        dir.path().join("config/settings.toml"),
        dir.path().join("state.json"),
        dir.path().join("tabs.toml"),
    );
    std::fs::write(&gone, b"old tabs").expect("ok");
    let produced = Arc::new(Mutex::new(Vec::new()));
    let held = writer.hold();
    let save_answers: Vec<_> = ["first", "second"]
        .into_iter()
        .map(|contents| {
            let produced = produced.clone();
            let prod = Contents::Produced(Box::new(move || {
                produced.lock().expect("ok").push(contents);
                Ok(contents.as_bytes().to_vec())
            }));
            writer.save(settings.clone(), prod, Policy::Config, None)
        })
        .collect();
    drop(writer.save(
        state.clone(),
        Contents::Bytes(b"{}".to_vec()),
        Policy::State,
        None,
    ));
    drop(writer.save(gone.clone(), Contents::Removed, Policy::State, None));
    drop(held);
    assert!(writer.flush(Duration::from_secs(10)));
    assert_eq!(*produced.lock().expect("ok"), ["second"]);
    assert_eq!(std::fs::read(&settings).expect("ok"), b"second");
    assert_eq!(std::fs::read(&state).expect("ok"), b"{}");
    assert!(!gone.exists());
    assert!(
        save_answers
            .into_iter()
            .all(|mut a| matches!(a.try_recv(), Ok(Some(Ok(Some(_))))))
    );

    let reread = || writer.reread(&state, |c| Ok(c.to_owned())).expect("ok");
    assert_eq!(reread(), None);
    std::fs::write(&state, b"{\"external\":true}").expect("ok");
    assert_eq!(reread().as_deref(), Some("{\"external\":true}"));
    assert_eq!(reread(), None);
}

#[test]
fn save_coalescing_respects_run_barrier() {
    let writer = Writer::start("strata-settings-barrier-test");
    let dir = tempfile::tempdir().expect("ok");
    let primary = dir.path().join("primary.toml");
    let other = dir.path().join("other.toml");
    let produced = Arc::new(Mutex::new(Vec::new()));
    let make_save = |label: &'static str| {
        let produced = produced.clone();
        Contents::Produced(Box::new(move || {
            produced.lock().expect("ok").push(label);
            Ok(label.as_bytes().to_vec())
        }))
    };

    let held = writer.hold();
    let mut s1 = writer.save(primary.clone(), make_save("v1"), Policy::State, None);
    let mut other_done = writer.save(
        other.clone(),
        Contents::Bytes(b"o1".to_vec()),
        Policy::State,
        None,
    );
    let mut s2 = writer.save(primary.clone(), make_save("v2"), Policy::State, None);
    let (read_primary, read_other) = (primary.clone(), other.clone());
    let mut observed = writer.run(move || {
        (
            fs::read_to_string(&read_primary).ok(),
            fs::read_to_string(&read_other).ok(),
        )
    });
    let mut s3 = writer.save(primary.clone(), make_save("v3"), Policy::State, None);
    let mut s4 = writer.save(primary.clone(), make_save("v4"), Policy::State, None);
    drop(held);

    assert!(writer.flush(Duration::from_secs(10)));
    assert_eq!(
        observed.try_recv().ok().flatten(),
        Some((Some("v2".to_owned()), Some("o1".to_owned())))
    );
    assert_eq!(*produced.lock().expect("ok"), ["v2", "v4"]);
    assert_eq!(fs::read(&primary).expect("ok"), b"v4");
    assert_eq!(fs::read(&other).expect("ok"), b"o1");

    let stamp =
        |rx: &mut futures_channel::oneshot::Receiver<std::io::Result<Option<FileStamp>>>| {
            rx.try_recv()
                .expect("closed")
                .expect("delivered")
                .expect("saved")
                .expect("stamped")
        };
    let (st1, st2, st3, st4) = (
        stamp(&mut s1),
        stamp(&mut s2),
        stamp(&mut s3),
        stamp(&mut s4),
    );
    assert_eq!(st1, st2);
    assert_eq!(st3, st4);
    assert_eq!(Some(st4), file_stamp(&primary));
    assert_eq!(Some(stamp(&mut other_done)), file_stamp(&other));
}

#[test]
fn concurrent_save_and_flush_waits_for_disk_write() {
    const ROUNDS: usize = 500;
    let writer = Writer::start("strata-settings-flush-race-test");
    let dir = tempfile::tempdir().expect("ok");
    let paths: Vec<_> = (0..ROUNDS)
        .map(|i| dir.path().join(format!("item-{i}.toml")))
        .collect();
    let ready = AtomicUsize::new(0);
    let failed = AtomicBool::new(false);
    let error = Mutex::new(None::<String>);
    let end = Barrier::new(2);

    let save_and_verify = |path: &std::path::Path, payload: &'static [u8], round: usize| {
        drop(writer.save(
            path.to_path_buf(),
            Contents::Bytes(payload.to_vec()),
            Policy::State,
            None,
        ));
        let problem = if !writer.flush(Duration::from_secs(10)) {
            Some(format!("round {round}: flush timed out"))
        } else {
            match fs::read(path) {
                Ok(bytes) if bytes == b"v1" || bytes == b"v2" => None,
                Ok(bytes) => Some(format!("round {round}: unexpected bytes {bytes:?}")),
                Err(err) => Some(format!("round {round}: missing on disk after flush: {err}")),
            }
        };
        if let Some(message) = problem {
            *error.lock().expect("ok") = Some(message);
            failed.store(true, Ordering::Release);
        }
    };

    std::thread::scope(|scope| {
        scope.spawn(|| {
            for (round, path) in paths.iter().enumerate() {
                while ready.load(Ordering::Acquire) != round + 1 {
                    if failed.load(Ordering::Acquire) {
                        return;
                    }
                    std::hint::spin_loop();
                }
                save_and_verify(path, b"v1", round);
                end.wait();
                if failed.load(Ordering::Acquire) {
                    return;
                }
            }
        });

        for (round, path) in paths.iter().enumerate() {
            if !writer.flush(Duration::from_secs(10)) {
                *error.lock().expect("ok") = Some(format!("round {round}: idle flush timed out"));
                failed.store(true, Ordering::Release);
                break;
            }
            ready.store(round + 1, Ordering::Release);
            save_and_verify(path, b"v2", round);
            end.wait();
            if failed.load(Ordering::Acquire) {
                break;
            }
        }
    });

    assert_eq!(error.into_inner().expect("ok"), None);
}
