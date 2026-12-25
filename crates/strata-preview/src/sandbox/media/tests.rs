// SPDX-License-Identifier: MIT

use super::{fixtures::stream, *};
use crate::{media::Frame, services::file_activity};

fn wait_for(cond: impl Fn() -> bool) {
    let dl = Instant::now() + Duration::from_secs(2);
    while !cond() {
        assert!(Instant::now() < dl, "deadline");
        thread::sleep(Duration::from_millis(5));
    }
}

fn src(path: PathBuf) -> SandboxedMedia {
    SandboxedMedia {
        path,
        size: crate::services::MediaPreviewSize::new(16, 16),
        backend: MediaPreviewBackend::Software,
        input_owner: None,
        audio_only: false,
        known_audio_duration_us: None,
    }
}

fn spawn_cat(path: &std::path::Path, suffix: &str) -> super::super::Renderer {
    spawn_renderer(
        Command::new("sh")
            .args(["-c", &format!("cat \"$1\"; {suffix}"), "f"])
            .arg(path)
            .stdout(Stdio::piped()),
    )
    .expect("w")
}

#[test]
fn slots_backpressure_streams_and_fencing_are_bounded() {
    let h = Header {
        width: 16,
        height: 16,
        audio: true,
        duration_us: 60_000_000,
        start_tick: 0,
        raw_video: false,
    };
    let ws: Vec<_> = (0..MAX_WORKERS).map(|_| stream(h).expect("w")).collect();
    assert!(stream(h).is_err());
    thread::sleep(Duration::from_millis(20));
    for w in &ws {
        assert!(!w.finished());
        w.cancel();
    }
    wait_for(|| ws.iter().all(Session::finished));
    for w in &ws {
        assert!(
            w.receiver.try_iter().count() <= QUEUED_PACKETS
                && matches!(w.receive(), Some(Event::Failed(_)))
        );
    }
    drop(ws);
    assert_eq!(ACTIVE_WORKERS.load(Ordering::Acquire), 0);

    let s = src("/unused".into());
    let peaks = BackgroundSlot::acquire(&PEAKS_BUSY).expect("peaks slot");
    let storyboard = BackgroundSlot::acquire(&STORYBOARD_BUSY).expect("storyboard slot");
    assert!(
        StoryboardSession::start(s.clone(), 128).is_none()
            && PeaksSession::start(s.clone()).is_none()
    );
    drop(peaks);
    assert!(BackgroundSlot::acquire(&PEAKS_BUSY).is_some());
    assert!(StoryboardSession::start(s.clone(), 128).is_none());
    drop(storyboard);
    assert!(BackgroundSlot::acquire(&STORYBOARD_BUSY).is_some());

    let mut raw = Vec::new();
    let h1 = Header {
        width: 1,
        height: 1,
        audio: false,
        duration_us: 33_333,
        start_tick: 0,
        raw_video: false,
    };
    h1.write(&mut raw).expect("h");
    Frame {
        tick: 0,
        pixels: vec![0; 4],
        samples: vec![],
    }
    .write(&mut raw)
    .expect("f");
    crate::media::write_end(&mut raw, 1, h1.duration_us).expect("e");
    let rf = tempfile::NamedTempFile::new().expect("f");
    fs::write(rf.path(), raw).expect("w");
    for suf in ["exit 1", "printf garbage"] {
        let mut ch = spawn_cat(rf.path(), suf);
        let (tx, rx) = mpsc::sync_channel(8);
        assert!(consume(&mut ch, &s, 0, &Cancellation::default(), &tx).is_err());
        assert!(
            !rx.try_iter()
                .any(|e| matches!(e, Event::Packet(Packet::End(_))))
        );
        terminate(&mut ch);
    }

    let mut peaks = Vec::new();
    crate::media::peaks::write_header(&mut peaks, 2_000_000).expect("h");
    let mut acc = crate::media::peaks::Accumulator::new(2_000_000);
    acc.push(&[0x40; 32_000], &mut peaks).expect("p");
    acc.finish(&mut peaks).expect("f");
    let pf = tempfile::NamedTempFile::new().expect("f");
    fs::write(pf.path(), peaks).expect("w");
    for (suf, ok) in [("", true), ("exit 1", false)] {
        let mut ch = spawn_cat(pf.path(), suf);
        let (tx, rx) = mpsc::sync_channel(4096);
        assert_eq!(
            consume_peaks(&mut ch, &Cancellation::default(), &tx).is_ok(),
            ok
        );
        let n: usize = rx
            .try_iter()
            .map(|e| match e {
                PeaksEvent::Levels { levels, .. } => levels.len(),
                _ => 0,
            })
            .sum();
        assert_eq!(n, crate::media::peaks::BUCKETS as usize);
        terminate(&mut ch);
    }

    use crate::media::storyboard::{Sheet, write_cell, write_end};
    let sheet = Sheet {
        width: 2,
        height: 2,
        count: 8,
        duration_us: 16_000_000,
    };
    let mut board = Vec::new();
    sheet.write(&mut board).expect("s");
    write_cell(&mut board, 4, &[7; 16]).expect("c");
    write_end(&mut board, sheet).expect("e");
    let bf = tempfile::NamedTempFile::new().expect("f");
    fs::write(bf.path(), board).expect("w");
    for (suf, ok) in [("", true), ("printf garbage", false)] {
        let mut ch = spawn_cat(bf.path(), suf);
        let (tx, rx) = mpsc::sync_channel(64);
        assert_eq!(
            consume_storyboard(&mut ch, &Cancellation::default(), &tx).is_ok(),
            ok
        );
        let evs: Vec<_> = rx.try_iter().collect();
        assert!(matches!(evs.first(), Some(StoryboardEvent::Sheet(r)) if *r == sheet));
        assert!(evs.iter().any(
            |e| matches!(e, StoryboardEvent::Cell { index: 4, pixels } if pixels.len() == 16)
        ));
        terminate(&mut ch);
    }

    let root = tempfile::tempdir().expect("r");
    let real = root.path().canonicalize().expect("c").join("real");
    fs::create_dir(&real).expect("d");
    fs::write(real.join("clip.mp4"), b"clip").expect("w");
    let link = root.path().join("link");
    std::os::unix::fs::symlink(&real, &link).expect("s");
    let fenced_src = src(link.join("clip.mp4"));
    let act = file_activity::begin(file_activity::OperationScope::default());
    for p in [&real, &link] {
        let _f = act.fence([p.clone()]);
        let err = spawn_helper(
            &fenced_src,
            ParseOperation::AudioPeaks,
            None,
            &Cancellation::default(),
        )
        .err();
        assert_eq!(err.as_deref(), Some(file_activity::HELD_FOR_OPERATION));
    }
}
