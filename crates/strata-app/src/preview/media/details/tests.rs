// SPDX-License-Identifier: MIT

use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};

use strata_components::media_player::{Chapter, Details, badges::VideoDetails};
use strata_core::{
    file_activity,
    model::{FileEntry, MetadataValue},
};
use strata_fs::services::{MediaPreviewSize, SandboxedMedia};
use strata_preview::{
    media::Header,
    sandbox::{
        MediaPreviewBackend, ParseOperation,
        media::fixtures,
        metadata::{Chapter as SandboxedChapter, MediaMetadata},
    },
};

use super::{
    CachedDetails, DETAILS, DETAILS_CACHE, LOAD_SETTLE, PARSE, cached, clear_cache, video_details,
};
use crate::{
    host::offscreen::Offscreen,
    preview::{
        media::{Arrived, START_DECODER, clear_idle_caches, ready},
        viewer::Viewer,
    },
    test_support::{PATIENCE, hosted},
};

fn video_entry(path: PathBuf, size: u64, modified: i64) -> FileEntry {
    FileEntry {
        size: MetadataValue::Known(size),
        modified_unix_seconds: MetadataValue::Known(modified),
        ..crate::preview::tests::file_entry(path)
    }
}

struct ProbeGuard;
impl ProbeGuard {
    fn install(hook: super::ParseFn) -> Self {
        clear_cache();
        START_DECODER.set(Some(|_, start_tick| {
            fixtures::stream(Header {
                width: 64,
                height: 48,
                audio: false,
                duration_us: 10_000_000,
                start_tick,
                raw_video: false,
            })
        }));
        PARSE.replace(Some(hook));
        Self
    }
}
impl Drop for ProbeGuard {
    fn drop(&mut self) {
        PARSE.replace(None);
        START_DECODER.set(None);
        clear_cache();
    }
}

fn open_video(h: &mut Offscreen, entry: FileEntry) {
    let media = SandboxedMedia {
        path: entry.location.native_path().unwrap().to_path_buf(),
        size: MediaPreviewSize::new(320, 180),
        backend: MediaPreviewBackend::Software,
        input_owner: None,
        audio_only: false,
        known_audio_duration_us: None,
    };
    h.runtime().update(move |a, tx| {
        crate::shell::saved(a).change(|p| p.preview_autoplay = false);
        a.preview.viewer.stop();
        a.preview.viewer = ready(
            a,
            Arrived {
                entry,
                content_type: "video/mp4".into(),
                media,
            },
            tx,
        );
        tx.wake_after(Duration::ZERO);
    });
}
fn viewer_details(h: &Offscreen) -> Option<(&Details, &[Chapter])> {
    match &h.app().preview.viewer {
        Viewer::Media(m) => Some((m.state.details(), m.state.chapters())),
        _ => None,
    }
}
fn wait_details(h: &mut Offscreen, check: impl Fn(&Details) -> bool) {
    assert!(h.run_until(PATIENCE, |h| {
        viewer_details(h).is_some_and(|(d, _)| check(d))
    }));
}

#[test]
fn lru_evicts_and_promotes_and_chapters_sanitize() {
    clear_cache();
    let sample = |c: &str| CachedDetails {
        details: VideoDetails {
            video_codec: Some(c.into()),
            ..VideoDetails::default()
        },
        chapters: Vec::new(),
    };
    let entries: Vec<_> = (0..=DETAILS_CACHE)
        .map(|i| {
            video_entry(
                PathBuf::from(format!("/tmp/clip-{i}.mp4")),
                1024,
                1_700_000_000,
            )
        })
        .collect();
    for (i, e) in entries.iter().take(DETAILS_CACHE).enumerate() {
        DETAILS.with_borrow_mut(|c| c.insert(super::TrackKey::of(e), sample(&format!("c-{i}"))));
    }
    assert_eq!(cached(&entries[0]), Some(sample("c-0")));
    DETAILS.with_borrow_mut(|c| {
        c.insert(
            super::TrackKey::of(&entries[DETAILS_CACHE]),
            sample("extra"),
        )
    });
    assert_eq!(
        (
            cached(&entries[1]),
            cached(&entries[0]),
            cached(&entries[DETAILS_CACHE])
        ),
        (None, Some(sample("c-0")), Some(sample("extra")))
    );

    // Chapter sorting, bidi/whitespace sanitization, and invalid/NaN/Inf filtering.
    let md = MediaMetadata::from_json(
        br#"{"streams":[{"codec_type":"video","codec_name":"h264","width":1280,"height":720}],"chapters":[{"start_time":"90.5","end_time":"120","tags":{"title":"End"}},{"start_time":"0","end_time":"30","tags":{"title":" Intro\u202e\n  reel "}},{"start_time":"30","end_time":"90.5"},{"start_time":"60","end_time":"10","tags":{"title":"Rev"}},{"start_time":"-5","end_time":"10","tags":{"title":"Neg"}}],"format":{"duration":"120"}}"#,
        false,
    ).unwrap();
    let (d, ch) = video_details(md, 1);
    assert_eq!(
        (d.dimensions, d.video_codec.as_deref(), d.sidecar_captions),
        (Some((1280, 720)), Some("h264"), 1)
    );
    assert_eq!(
        ch,
        vec![
            Chapter {
                start: Duration::ZERO,
                title: "Intro reel".into()
            },
            Chapter {
                start: Duration::from_secs(30),
                title: String::new()
            },
            Chapter {
                start: Duration::from_millis(90_500),
                title: "End".into()
            },
        ]
    );
    let sc = |start, end, title: &str| SandboxedChapter {
        start,
        end,
        title: Some(title.into()),
    };
    let (_, filtered) = video_details(
        MediaMetadata {
            chapters: vec![
                sc(f64::NAN, 10.0, "NaN"),
                sc(-1.0, 5.0, "Neg"),
                sc(f64::INFINITY, f64::INFINITY, "Inf"),
                sc(12.0, 20.0, "Valid"),
            ],
            ..MediaMetadata::default()
        },
        0,
    );
    assert_eq!(
        filtered,
        vec![Chapter {
            start: Duration::from_secs(12),
            title: "Valid".into()
        }]
    );
}

#[test]
fn video_details_probes_cache_invalidate_and_skip_failed_fenced_cancelled() {
    hosted(
        "preview::media::details::tests",
        "video_details_probes_cache_invalidate_and_skip_failed_fenced_cancelled",
        |mut h| {
            let dir = tempfile::tempdir().unwrap();
            let (alpha_p, beta_p, clip_p) = (
                dir.path().join("alpha.mp4"),
                dir.path().join("beta.mp4"),
                dir.path().join("clip.mp4"),
            );
            for p in [&alpha_p, &beta_p, &clip_p] {
                std::fs::write(p, b"v").unwrap();
            }
            for s in ["alpha.srt", "Alpha.EN.vtt", "alpha2.srt", "alpha.txt"] {
                std::fs::write(dir.path().join(s), b"1").unwrap();
            }
            std::fs::create_dir(dir.path().join("alpha.sub")).unwrap();

            let (alpha_probes, clip_probes) =
                (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
            let (clip_ok, clip_wait, clip_cancel) = (
                Arc::new(AtomicBool::new(false)),
                Arc::new(AtomicBool::new(false)),
                Arc::new(AtomicBool::new(false)),
            );
            let (ap, cp, cok, cw, cc) = (
                alpha_probes.clone(),
                clip_probes.clone(),
                clip_ok.clone(),
                clip_wait.clone(),
                clip_cancel.clone(),
            );
            let _guard = ProbeGuard::install(Arc::new(move |path, op, cancel| {
                assert_eq!(op, ParseOperation::MediaMetadata);
                match path.file_name().and_then(|n| n.to_str()) {
                Some("alpha.mp4") => { ap.fetch_add(1, Ordering::AcqRel); Some(br#"{"streams":[{"codec_type":"video","codec_name":"av1","width":1920,"height":1080}],"chapters":[{"start_time":"0","end_time":"10","tags":{"title":"Intro"}}],"format":{"duration":"10"}}"#.to_vec()) }
                Some("beta.mp4") => Some(br#"{"streams":[{"codec_type":"video","codec_name":"vp9","width":1280,"height":720}],"chapters":[],"format":{"duration":"10"}}"#.to_vec()),
                Some("clip.mp4") => {
                    cp.fetch_add(1, Ordering::AcqRel);
                    if cw.load(Ordering::Acquire) {
                        let end = Instant::now() + Duration::from_secs(5);
                        while !cancel.is_cancelled() && Instant::now() < end { std::thread::sleep(Duration::from_millis(2)); }
                        if cancel.is_cancelled() { cc.store(true, Ordering::Release); }
                        return None;
                    }
                    cok.load(Ordering::Acquire).then(|| br#"{"streams":[{"codec_type":"video","codec_name":"h264","width":1280,"height":720}]}"#.to_vec())
                }
                _ => None,
            }
            }));

            // 1. A -> B -> A hits cache with 2 sidecars & 1 chapter; size/mtime/idle clear re-probe.
            let alpha = video_entry(alpha_p.clone(), 500, 1_700_000_000);
            open_video(&mut h, alpha.clone());
            wait_details(&mut h, |d| matches!(d, Details::Ready(_)));
            open_video(&mut h, video_entry(beta_p, 600, 1_700_000_000));
            wait_details(&mut h, |d| matches!(d, Details::Ready(_)));
            open_video(&mut h, alpha);
            let (Details::Ready(v), ch) = viewer_details(&h).unwrap() else {
                panic!("cache hit")
            };
            assert_eq!(
                (v.video_codec.as_deref(), v.sidecar_captions, ch.len()),
                (Some("av1"), 2, 1)
            );
            let until = Instant::now() + LOAD_SETTLE + Duration::from_millis(40);
            while Instant::now() < until {
                h.turn();
                std::thread::sleep(Duration::from_millis(2));
            }
            assert_eq!(alpha_probes.load(Ordering::Acquire), 1);

            for (size, mtime, exp) in [(999, 1_700_000_000, 2), (999, 1_700_000_042, 3)] {
                open_video(&mut h, video_entry(alpha_p.clone(), size, mtime));
                assert!(matches!(
                    viewer_details(&h).map(|(d, _)| d),
                    Some(Details::Loading)
                ));
                wait_details(&mut h, |d| matches!(d, Details::Ready(_)));
                assert_eq!(alpha_probes.load(Ordering::Acquire), exp);
            }
            clear_idle_caches();
            open_video(&mut h, video_entry(alpha_p, 999, 1_700_000_042));
            wait_details(&mut h, |d| matches!(d, Details::Ready(_)));
            assert_eq!(alpha_probes.load(Ordering::Acquire), 4);

            // 2. Failed, fenced, and cancelled probes skip cache; clean probe caches.
            let clip = video_entry(clip_p, 128, 1_700_000_000);
            open_video(&mut h, clip.clone());
            wait_details(&mut h, |d| matches!(d, Details::Failed));
            assert_eq!(cached(&clip), None);

            clip_ok.store(true, Ordering::Release);
            let fence = file_activity::begin(file_activity::OperationScope::default())
                .fence([dir.path().to_owned()]);
            open_video(&mut h, clip.clone());
            wait_details(&mut h, |d| matches!(d, Details::Failed));
            assert_eq!(cached(&clip), None);
            drop(fence);

            clip_wait.store(true, Ordering::Release);
            let before = clip_probes.load(Ordering::Acquire);
            open_video(&mut h, clip.clone());
            assert!(h.run_until(PATIENCE, |_| clip_probes.load(Ordering::Acquire) > before));
            h.runtime().update(|a, _| a.preview.viewer.stop());
            assert!(h.run_until(PATIENCE, |_| clip_cancel.load(Ordering::Acquire)));
            assert_eq!(cached(&clip), None);

            clip_wait.store(false, Ordering::Release);
            open_video(&mut h, clip.clone());
            wait_details(&mut h, |d| matches!(d, Details::Ready(_)));
            assert!(cached(&clip).is_some());
        },
    );
}
