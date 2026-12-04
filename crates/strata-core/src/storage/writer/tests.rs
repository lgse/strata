// SPDX-License-Identifier: MIT

use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

use super::{Contents, Policy, Writer};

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
