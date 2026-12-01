// SPDX-License-Identifier: MIT

use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};

use rune::Tx;
use strata_components::media_player::{Chapter, Details, badges::VideoDetails};
use strata_core::{
    file_activity,
    model::{EntryKind, FileEntry, Location, MetadataValue},
};
use strata_fs::services::{MediaPreviewSize, SandboxedMedia};
use strata_preview::{
    media::Header,
    sandbox::{
        MediaPreviewBackend, ParseOperation,
        media::{Session, fixtures},
        metadata::{Chapter as SandboxedChapter, MediaMetadata},
    },
};

use super::{
    CachedDetails, DETAILS, DETAILS_CACHE, LOAD_SETTLE, PARSE, cached, clear_cache, video_details,
};
use crate::{
    App,
    host::offscreen::Offscreen,
    preview::{
        media::{Arrived, START_DECODER, clear_idle_caches, ready},
        viewer::Viewer,
    },
    test_support::{PATIENCE, hosted},
};

const MODULE: &str = "preview::media::details::tests";

fn video_entry(path: PathBuf, size: u64, modified: i64) -> FileEntry {
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("clip.mp4")
        .to_owned();
    FileEntry {
        location: Location::local(path),
        thumbnail_path: None,
        native_name: name.clone().into(),
        display_name: name,
        kind: EntryKind::File,
        size: MetadataValue::Known(size),
        modified_unix_seconds: MetadataValue::Known(modified),
        created_unix_seconds: MetadataValue::Unknown,
        recent_unix_seconds: MetadataValue::Unknown,
        recent_uri: None,
        mode: MetadataValue::Unknown,
        image_dimensions: MetadataValue::Unknown,
        child_count: MetadataValue::Unknown,
        duration_seconds: MetadataValue::Unknown,
        listable: MetadataValue::Unknown,
        is_hidden: false,
    }
}

fn sample_cached(codec: &str) -> CachedDetails {
    CachedDetails {
        details: VideoDetails {
            video_codec: Some(codec.to_owned()),
            ..VideoDetails::default()
        },
        chapters: Vec::new(),
    }
}

struct ProbeGuard;

impl ProbeGuard {
    fn install(hook: super::ParseFn) -> Self {
        clear_cache();
        START_DECODER.set(Some(mock_video_decoder));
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

fn mock_video_decoder(_: SandboxedMedia, start_tick: u32) -> Result<Session, String> {
    fixtures::stream(Header {
        width: 64,
        height: 48,
        audio: false,
        duration_us: 10_000_000,
        start_tick,
        raw_video: false,
    })
}

fn open_video(host: &mut Offscreen, entry: FileEntry) {
    let path = entry
        .location
        .native_path()
        .expect("local fixture")
        .to_path_buf();
    let media = SandboxedMedia {
        path,
        size: MediaPreviewSize::new(320, 180),
        backend: MediaPreviewBackend::Software,
        input_owner: None,
        audio_only: false,
    };
    host.runtime().update(move |app: &mut App, tx: &mut Tx| {
        crate::shell::saved(app).change(|prefs| prefs.preview_autoplay = false);
        app.preview.viewer.stop();
        app.preview.viewer = ready(
            app,
            Arrived {
                entry,
                content_type: "video/mp4".to_owned(),
                media,
            },
            tx,
        );
        tx.wake_after(Duration::ZERO);
    });
}

fn viewer_details(host: &Offscreen) -> Option<(&Details, &[Chapter])> {
    match &host.app().preview.viewer {
        Viewer::Media(media) => Some((media.state.details(), media.state.chapters())),
        _ => None,
    }
}

fn wait_for_details(host: &mut Offscreen, ready_check: impl Fn(&Details) -> bool, why: &str) {
    assert!(
        host.run_until(PATIENCE, |host| {
            viewer_details(host).is_some_and(|(details, _)| ready_check(details))
        }),
        "timed out waiting for {why}"
    );
}

fn dwell(host: &mut Offscreen, duration: Duration) {
    let until = Instant::now() + duration;
    while Instant::now() < until {
        host.turn();
        std::thread::sleep(Duration::from_millis(2));
    }
}

#[test]
fn lru_evicts_oldest_promotes_hits_invalidates_metadata_and_clears_on_idle() {
    clear_cache();
    let entries: Vec<FileEntry> = (0..=DETAILS_CACHE)
        .map(|i| {
            video_entry(
                PathBuf::from(format!("/tmp/clip-{i}.mp4")),
                1024,
                1_700_000_000,
            )
        })
        .collect();

    for (i, entry) in entries.iter().take(DETAILS_CACHE).enumerate() {
        let key = super::TrackKey::of(entry);
        DETAILS.with_borrow_mut(|cache| cache.insert(key, sample_cached(&format!("codec-{i}"))));
    }

    // Accessing entry 0 promotes it to MRU so entry 1 becomes the LRU victim.
    assert_eq!(cached(&entries[0]), Some(sample_cached("codec-0")));

    let extra_key = super::TrackKey::of(&entries[DETAILS_CACHE]);
    DETAILS.with_borrow_mut(|cache| cache.insert(extra_key, sample_cached("codec-extra")));

    assert_eq!(
        cached(&entries[1]),
        None,
        "least-recently-used entry is evicted past 12 entries"
    );
    assert_eq!(
        cached(&entries[0]),
        Some(sample_cached("codec-0")),
        "promoted entry survives eviction"
    );
    for (i, entry) in entries.iter().enumerate().take(DETAILS_CACHE).skip(2) {
        assert_eq!(cached(entry), Some(sample_cached(&format!("codec-{i}"))));
    }
    assert_eq!(
        cached(&entries[DETAILS_CACHE]),
        Some(sample_cached("codec-extra"))
    );

    let resized = video_entry(PathBuf::from("/tmp/clip-0.mp4"), 2048, 1_700_000_000);
    let retimed = video_entry(PathBuf::from("/tmp/clip-0.mp4"), 1024, 1_700_000_099);
    assert_eq!(cached(&resized), None, "size change invalidates cache");
    assert_eq!(cached(&retimed), None, "mtime change invalidates cache");
    assert_eq!(cached(&entries[0]), Some(sample_cached("codec-0")));

    clear_idle_caches();
    assert_eq!(cached(&entries[0]), None);
    assert_eq!(cached(&entries[DETAILS_CACHE]), None);
}

#[test]
fn stepping_between_videos_caches_probes_invalidates_on_change_and_clears_on_idle() {
    hosted(
        MODULE,
        "stepping_between_videos_caches_probes_invalidates_on_change_and_clears_on_idle",
        |mut host| {
            let dir = tempfile::tempdir().expect("video directory");
            let alpha_path = dir.path().join("alpha.mp4");
            let beta_path = dir.path().join("beta.mp4");
            std::fs::write(&alpha_path, b"alpha").expect("write alpha");
            std::fs::write(&beta_path, b"beta").expect("write beta");
            for sidecar in ["alpha.srt", "Alpha.EN.vtt", "alpha2.srt", "alpha.txt"] {
                std::fs::write(dir.path().join(sidecar), b"1").expect("write sidecar");
            }
            std::fs::create_dir(dir.path().join("alpha.sub")).expect("decoy directory");

            let alpha_probes = Arc::new(AtomicUsize::new(0));
            let beta_probes = Arc::new(AtomicUsize::new(0));
            let alpha_count = alpha_probes.clone();
            let beta_count = beta_probes.clone();
            let _guard = ProbeGuard::install(Arc::new(move |path, op, _| {
                assert_eq!(op, ParseOperation::MediaMetadata);
                match path.file_name().and_then(|n| n.to_str()) {
                    Some("alpha.mp4") => {
                        alpha_count.fetch_add(1, Ordering::AcqRel);
                        Some(
                            br#"{
                                "streams": [{"codec_type": "video", "codec_name": "av1", "width": 1920, "height": 1080}],
                                "chapters": [{"start_time": "0", "end_time": "10", "tags": {"title": "Intro"}}],
                                "format": {"duration": "10"}
                            }"#
                            .to_vec(),
                        )
                    }
                    Some("beta.mp4") => {
                        beta_count.fetch_add(1, Ordering::AcqRel);
                        Some(
                            br#"{
                                "streams": [{"codec_type": "video", "codec_name": "vp9", "width": 1280, "height": 720}],
                                "chapters": [],
                                "format": {"duration": "10"}
                            }"#
                            .to_vec(),
                        )
                    }
                    _ => None,
                }
            }));

            let alpha = video_entry(alpha_path.clone(), 500, 1_700_000_000);
            let beta = video_entry(beta_path, 600, 1_700_000_000);

            // Step A -> B -> A.
            open_video(&mut host, alpha.clone());
            wait_for_details(&mut host, |d| matches!(d, Details::Ready(_)), "alpha ready");
            assert_eq!(alpha_probes.load(Ordering::Acquire), 1);

            open_video(&mut host, beta);
            wait_for_details(&mut host, |d| matches!(d, Details::Ready(_)), "beta ready");
            assert_eq!(beta_probes.load(Ordering::Acquire), 1);

            open_video(&mut host, alpha.clone());
            let (details, chapters) = viewer_details(&host).expect("alpha viewer");
            match details {
                Details::Ready(video) => {
                    assert_eq!(video.video_codec.as_deref(), Some("av1"));
                    assert_eq!(video.sidecar_captions, 2);
                }
                other => panic!("expected immediate cache hit, got {other:?}"),
            }
            assert_eq!(
                chapters,
                &[Chapter {
                    start: Duration::ZERO,
                    title: "Intro".into(),
                }]
            );
            dwell(&mut host, LOAD_SETTLE + Duration::from_millis(40));
            assert_eq!(
                alpha_probes.load(Ordering::Acquire),
                1,
                "returning to unchanged alpha does not re-probe"
            );

            // Size change invalidates the cached entry and re-probes.
            let resized = video_entry(alpha_path.clone(), 999, 1_700_000_000);
            open_video(&mut host, resized);
            assert!(matches!(
                viewer_details(&host).map(|(d, _)| d),
                Some(Details::Loading)
            ));
            wait_for_details(
                &mut host,
                |d| matches!(d, Details::Ready(_)),
                "resized alpha ready",
            );
            assert_eq!(alpha_probes.load(Ordering::Acquire), 2);

            // mtime change invalidates the cached entry and re-probes.
            let retimed = video_entry(alpha_path, 999, 1_700_000_042);
            open_video(&mut host, retimed.clone());
            assert!(matches!(
                viewer_details(&host).map(|(d, _)| d),
                Some(Details::Loading)
            ));
            wait_for_details(
                &mut host,
                |d| matches!(d, Details::Ready(_)),
                "retimed alpha ready",
            );
            assert_eq!(alpha_probes.load(Ordering::Acquire), 3);

            // Idle cache clearing evicts video details so the next visit re-probes.
            clear_idle_caches();
            assert_eq!(cached(&retimed), None);
            open_video(&mut host, retimed);
            assert!(matches!(
                viewer_details(&host).map(|(d, _)| d),
                Some(Details::Loading)
            ));
            wait_for_details(
                &mut host,
                |d| matches!(d, Details::Ready(_)),
                "re-probed alpha after idle clear",
            );
            assert_eq!(alpha_probes.load(Ordering::Acquire), 4);
        },
    );
}

#[test]
fn failed_fenced_and_cancelled_probes_are_not_cached() {
    hosted(
        MODULE,
        "failed_fenced_and_cancelled_probes_are_not_cached",
        |mut host| {
            let dir = tempfile::tempdir().expect("clip directory");
            let clip_path = dir.path().join("clip.mp4");
            std::fs::write(&clip_path, b"clip").expect("write clip");
            let entry = video_entry(clip_path, 128, 1_700_000_000);

            let should_succeed = Arc::new(AtomicBool::new(false));
            let wait_for_cancel = Arc::new(AtomicBool::new(false));
            let cancelled_seen = Arc::new(AtomicBool::new(false));
            let probes = Arc::new(AtomicUsize::new(0));
            let hook_ok = should_succeed.clone();
            let hook_wait = wait_for_cancel.clone();
            let hook_cancelled = cancelled_seen.clone();
            let hook_probes = probes.clone();
            let _guard = ProbeGuard::install(Arc::new(move |_, _, cancel| {
                hook_probes.fetch_add(1, Ordering::AcqRel);
                if hook_wait.load(Ordering::Acquire) {
                    let deadline = Instant::now() + Duration::from_secs(5);
                    while !cancel.is_cancelled() && Instant::now() < deadline {
                        std::thread::sleep(Duration::from_millis(2));
                    }
                    if cancel.is_cancelled() {
                        hook_cancelled.store(true, Ordering::Release);
                    }
                    return None;
                }
                hook_ok.load(Ordering::Acquire).then(|| {
                    br#"{"streams":[{"codec_type":"video","codec_name":"h264","width":1280,"height":720}]}"#
                        .to_vec()
                })
            }));

            // Failed probes are not cached and are retried.
            open_video(&mut host, entry.clone());
            wait_for_details(&mut host, |d| matches!(d, Details::Failed), "failed probe");
            assert_eq!(cached(&entry), None);

            // Fenced folders refuse sidecar listing and are not cached.
            should_succeed.store(true, Ordering::Release);
            let activity = file_activity::begin(file_activity::OperationScope::default());
            let fence = activity.fence([dir.path().to_owned()]);
            open_video(&mut host, entry.clone());
            wait_for_details(&mut host, |d| matches!(d, Details::Failed), "fenced probe");
            assert_eq!(cached(&entry), None);
            drop(fence);

            // Cancelled probes never populate the cache.
            wait_for_cancel.store(true, Ordering::Release);
            open_video(&mut host, entry.clone());
            let before = probes.load(Ordering::Acquire);
            assert!(host.run_until(PATIENCE, |_| probes.load(Ordering::Acquire) > before));
            host.runtime().update(|app: &mut App, _| {
                app.preview.viewer.stop();
            });
            assert!(host.run_until(PATIENCE, |_| cancelled_seen.load(Ordering::Acquire)));
            assert_eq!(cached(&entry), None);

            // Subsequent clean probe succeeds and caches.
            wait_for_cancel.store(false, Ordering::Release);
            open_video(&mut host, entry.clone());
            wait_for_details(&mut host, |d| matches!(d, Details::Ready(_)), "clean probe");
            assert!(cached(&entry).is_some());
        },
    );
}

#[test]
fn video_details_maps_sorts_and_sanitizes_chapters_from_metadata() {
    let metadata = MediaMetadata::from_json(
        br#"{
            "streams": [{"codec_type": "video", "codec_name": "h264", "width": 1280, "height": 720}],
            "chapters": [
                {"start_time": "90.5", "end_time": "120", "tags": {"title": "End"}},
                {"start_time": "0", "end_time": "30", "tags": {"title": " Intro\u202e\n  reel "}},
                {"start_time": "30", "end_time": "90.5"},
                {"start_time": "60", "end_time": "10", "tags": {"title": "Reversed"}},
                {"start_time": "-5", "end_time": "10", "tags": {"title": "Negative"}}
            ],
            "format": {"duration": "120"}
        }"#,
        false,
    )
    .expect("parse metadata");

    let (details, chapters) = video_details(metadata, 1);
    assert_eq!(details.dimensions, Some((1280, 720)));
    assert_eq!(details.video_codec.as_deref(), Some("h264"));
    assert_eq!(details.sidecar_captions, 1);
    assert_eq!(
        chapters,
        vec![
            Chapter {
                start: Duration::ZERO,
                title: "Intro reel".into(),
            },
            Chapter {
                start: Duration::from_secs(30),
                title: String::new(),
            },
            Chapter {
                start: Duration::from_millis(90_500),
                title: "End".into(),
            },
        ]
    );
}

#[test]
fn non_finite_or_negative_chapter_starts_are_dropped() {
    let metadata = MediaMetadata {
        chapters: vec![
            SandboxedChapter {
                start: f64::NAN,
                end: 10.0,
                title: Some("NaN".into()),
            },
            SandboxedChapter {
                start: -1.0,
                end: 5.0,
                title: Some("Neg".into()),
            },
            SandboxedChapter {
                start: f64::INFINITY,
                end: f64::INFINITY,
                title: Some("Inf".into()),
            },
            SandboxedChapter {
                start: 12.0,
                end: 20.0,
                title: Some("Valid".into()),
            },
        ],
        ..MediaMetadata::default()
    };

    let (_, chapters) = video_details(metadata, 0);
    assert_eq!(
        chapters,
        vec![Chapter {
            start: Duration::from_secs(12),
            title: "Valid".into(),
        }]
    );
}
