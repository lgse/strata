// SPDX-License-Identifier: MIT

use std::{
    cell::Cell,
    path::{Path, PathBuf},
};

use rune::{Key, Mods, Tx};
use strata_components::{
    media_player::{Details, MediaKind, MediaState},
    viewers::layout::Position,
};
use strata_core::model::{Location, MetadataValue};
use strata_fs::services::{MediaPreviewSize, MetadataUpdate, PreviewContent, SandboxedMedia};
use strata_preview::{
    media::Header,
    sandbox::{
        MediaPreviewBackend,
        media::{Session, fixtures},
    },
};

use super::{
    MODULE, Viewer, disable_auto_preview, focus_view, press,
    provider::{Recorded, install, listed_with},
    select, space, tree_has_name,
};
use crate::{
    App, filter,
    host::offscreen::Offscreen,
    preview::media::START_DECODER,
    shell,
    test_support::{PATIENCE, hosted},
};

const MP4: &str = "\0\0\0\u{18}ftypmp42\0\0\0\0";
const MP3: &str = "ID3\u{3}\0\0\0\0\0\0";

thread_local! {
    static DECODER_STARTS: Cell<usize> = const { Cell::new(0) };
}

fn counting_video(_: SandboxedMedia, start_tick: u32) -> Result<Session, String> {
    DECODER_STARTS.with(|count| count.set(count.get() + 1));
    fixtures::stream(Header {
        width: 16,
        height: 16,
        audio: false,
        duration_us: 10_000_000,
        start_tick,
        raw_video: false,
    })
}

fn counting_audio(_: SandboxedMedia, start_tick: u32) -> Result<Session, String> {
    DECODER_STARTS.with(|count| count.set(count.get() + 1));
    fixtures::stream(Header {
        width: 0,
        height: 0,
        audio: true,
        duration_us: 10_000_000,
        start_tick,
        raw_video: false,
    })
}

fn sandboxed(path: PathBuf, audio_only: bool) -> PreviewContent {
    PreviewContent::SandboxedMedia {
        media: SandboxedMedia {
            path,
            size: MediaPreviewSize::new(320, 180),
            backend: MediaPreviewBackend::Software,
            input_owner: None,
            audio_only,
        },
    }
}

fn media_state(host: &Offscreen) -> Option<&MediaState> {
    match &host.app().preview.viewer {
        Viewer::Media(media) => Some(&media.state),
        _ => None,
    }
}

fn has_live_stream(host: &Offscreen) -> bool {
    matches!(&host.app().preview.viewer, Viewer::Media(media) if media.has_stream())
}

fn wait_media(host: &mut Offscreen, done: impl Fn(&MediaState) -> bool, what: &str) {
    let shown = host.run_until(PATIENCE, |host| media_state(host).is_some_and(&done));
    assert!(
        shown,
        "media player: {what}; state={:?}",
        media_state(host).map(|s| (
            s.clip().name.clone(),
            s.clip().kind,
            s.clip().position,
            s.clip().has_previous,
            s.clip().has_next,
            s.error().map(|e| e.detail.clone()),
        ))
    );
    while host.turn() {}
}

fn has_key(host: &mut Offscreen, key: &str) -> bool {
    host.elements()
        .iter()
        .any(|el| !el.exiting && el.key.as_deref() == Some(key))
}

fn click(host: &mut Offscreen, key: &str) {
    let el = host
        .elements()
        .into_iter()
        .find(|el| !el.exiting && el.key.as_deref() == Some(key))
        .unwrap_or_else(|| panic!("expected element {key:?}"));
    let [x, y, w, h] = el.visible;
    let (cx, cy) = (x + w / 2.0, y + h / 2.0);
    host.runtime().pointer_move(cx, cy);
    host.runtime().pointer_down(cx, cy);
    host.turn();
    host.runtime().pointer_up(cx, cy);
    while host.turn() {}
}

fn set_probed(
    host: &mut Offscreen,
    known: &'static [&'static str],
    unavailable: &'static [&'static str],
) {
    host.runtime().update(move |app: &mut App, _: &mut Tx| {
        let listed: Vec<_> = (0..).map_while(|at| app.browser.entry_at(0, at)).collect();
        for (position, entry) in listed.into_iter().enumerate() {
            let (duration, dims) = if known.contains(&entry.display_name.as_str()) {
                (MetadataValue::Known(10), MetadataValue::Known((16, 16)))
            } else if unavailable.contains(&entry.display_name.as_str()) {
                (MetadataValue::Unavailable, MetadataValue::Unavailable)
            } else {
                continue;
            };
            let update = MetadataUpdate {
                location: entry.location,
                size: MetadataValue::Unknown,
                modified_unix_seconds: MetadataValue::Unknown,
                created_unix_seconds: MetadataValue::Unknown,
                mode: MetadataValue::Unknown,
                image_dimensions: dims,
                child_count: MetadataValue::Unknown,
                duration_seconds: duration,
                listable: MetadataValue::Unknown,
            };
            app.browser.apply_thumbnail_metadata(0, position, update);
        }
    });
    while host.turn() {}
}

fn disable_thumbnails_and_auto_preview(host: &mut Offscreen) {
    disable_auto_preview(host);
    host.runtime().update(|app: &mut App, _: &mut Tx| {
        shell::saved(app).change(|settings| settings.show_thumbnails = false);
        let _ = app.window.thumbnails_mut().set_enabled(false);
    });
    while host.turn() {}
}

fn ctrl() -> Mods {
    Mods {
        ctrl: true,
        ..Mods::default()
    }
}

fn step_mods() -> Mods {
    Mods {
        ctrl: true,
        alt: true,
        shift: true,
        ..Mods::default()
    }
}

fn answer_media(
    host: &mut Offscreen,
    provider: &Recorded,
    index: usize,
    expected_name: &str,
    content_type: &str,
    audio_only: bool,
) {
    provider.wait_for(host, index);
    let entry = provider.request(index).entry;
    assert_eq!(entry.display_name, expected_name);
    let path = entry
        .location
        .native_path()
        .map(Path::to_path_buf)
        .expect("local media path");
    provider.answer_as(index, content_type, sandboxed(path, audio_only));
}

#[test]
fn pre_stream_video_failure_keeps_eyebrow_and_prev_next_navigation() {
    hosted(
        MODULE,
        "media_failure::pre_stream_video_failure_keeps_eyebrow_and_prev_next_navigation",
        |mut host| {
            DECODER_STARTS.set(0);
            START_DECODER.set(Some(counting_video));
            let provider = Recorded::default();
            install(&mut host, &provider);
            let folder = listed_with(
                &mut host,
                &[
                    ("01_ok.mp4", MP4),
                    ("02_unreadable.mp4", MP4),
                    ("03_ok.mp4", MP4),
                ],
            );
            disable_thumbnails_and_auto_preview(&mut host);
            set_probed(
                &mut host,
                &["01_ok.mp4", "03_ok.mp4"],
                &["02_unreadable.mp4"],
            );

            select(
                &mut host,
                &Location::local(folder.path().join("02_unreadable.mp4")),
            );
            focus_view(&mut host);
            space(&mut host);
            provider.wait_for(&mut host, 0);
            let message = "Copy this media format locally before previewing it";
            provider.fail(0, message);

            let middle = Position {
                index: 2,
                count: 3,
                results: false,
            };
            wait_media(
                &mut host,
                |s| {
                    s.clip().kind == MediaKind::Video
                        && s.clip().position == Some(middle)
                        && s.clip().has_previous
                        && s.clip().has_next
                        && s.error().is_some_and(|err| err.detail == message)
                },
                "failed video stays in MediaPlayer with position and Prev/Next",
            );
            assert!(
                !has_live_stream(&host),
                "failed viewer must not spawn a stream"
            );
            assert_eq!(
                DECODER_STARTS.get(),
                0,
                "failed viewer must not spawn a decoder"
            );
            assert_eq!(
                media_state(&host).map(MediaState::details),
                Some(&Details::Failed),
                "failed video clears skeleton detail pills"
            );
            let tree = host.tree();
            assert!(tree_has_name(&tree, "Preview unavailable"));
            assert!(tree_has_name(&tree, message));
            assert!(tree_has_name(&tree, "2 of 3 in folder"));
            assert!(has_key(&mut host, "preview-media-previous"));
            assert!(has_key(&mut host, "preview-media-next"));

            click(&mut host, "preview-media-next");
            answer_media(&mut host, &provider, 1, "03_ok.mp4", "video/mp4", false);
            wait_media(
                &mut host,
                |s| s.clip().name == "03_ok.mp4" && s.has_frame(),
                "clicking Next on failed video opens 03_ok.mp4",
            );
            assert_eq!(DECODER_STARTS.get(), 1);

            // Re-select the failed video and verify Previous button navigates to 01_ok.mp4.
            select(
                &mut host,
                &Location::local(folder.path().join("02_unreadable.mp4")),
            );
            provider.wait_for(&mut host, 2);
            provider.fail(2, message);
            wait_media(
                &mut host,
                |s| s.clip().name == "02_unreadable.mp4" && s.error().is_some(),
                "failed video reloaded on selection",
            );
            click(&mut host, "preview-media-previous");
            answer_media(&mut host, &provider, 3, "01_ok.mp4", "video/mp4", false);
            wait_media(
                &mut host,
                |s| s.clip().name == "01_ok.mp4" && s.has_frame(),
                "clicking Previous on failed video opens 01_ok.mp4",
            );

            // Keyboard stepping also works directly on a pre-stream failed video.
            select(
                &mut host,
                &Location::local(folder.path().join("02_unreadable.mp4")),
            );
            provider.wait_for(&mut host, 4);
            provider.fail(4, message);
            wait_media(
                &mut host,
                |s| s.clip().name == "02_unreadable.mp4" && s.error().is_some(),
                "failed video ready for keyboard step",
            );
            press(&mut host, Key::Text(">".to_owned()), step_mods());
            answer_media(&mut host, &provider, 5, "03_ok.mp4", "video/mp4", false);
            wait_media(
                &mut host,
                |s| s.clip().name == "03_ok.mp4" && s.has_frame(),
                "Ctrl+Alt+> steps past failed video to 03_ok.mp4",
            );
        },
    );
}

#[test]
fn pre_stream_audio_failure_keeps_prev_next_and_updates_on_filter() {
    hosted(
        MODULE,
        "media_failure::pre_stream_audio_failure_keeps_prev_next_and_updates_on_filter",
        |mut host| {
            DECODER_STARTS.set(0);
            START_DECODER.set(Some(counting_audio));
            let provider = Recorded::default();
            install(&mut host, &provider);
            let folder = listed_with(
                &mut host,
                &[
                    ("01_track.mp3", MP3),
                    ("02_broken.mp3", MP3),
                    ("03_track.mp3", MP3),
                ],
            );
            disable_thumbnails_and_auto_preview(&mut host);
            set_probed(
                &mut host,
                &["01_track.mp3", "03_track.mp3"],
                &["02_broken.mp3"],
            );

            select(
                &mut host,
                &Location::local(folder.path().join("02_broken.mp3")),
            );
            focus_view(&mut host);
            space(&mut host);
            provider.wait_for(&mut host, 0);
            let message = "Permission denied";
            provider.fail(0, message);

            let middle = Position {
                index: 2,
                count: 3,
                results: false,
            };
            wait_media(
                &mut host,
                |s| {
                    s.clip().kind == MediaKind::Audio
                        && s.clip().position == Some(middle)
                        && s.clip().has_previous
                        && s.clip().has_next
                        && s.error().is_some_and(|err| err.detail == message)
                },
                "failed audio stays in MediaPlayer with position and Prev/Next",
            );
            assert!(
                !has_live_stream(&host),
                "failed audio must not spawn a stream"
            );
            assert_eq!(
                DECODER_STARTS.get(),
                0,
                "failed audio must not spawn a decoder"
            );
            let tree = host.tree();
            assert!(tree_has_name(&tree, "Preview unavailable"));
            assert!(tree_has_name(&tree, message));
            assert!(tree_has_name(&tree, "2 of 3 in folder"));
            assert!(has_key(&mut host, "preview-media-previous"));
            assert!(has_key(&mut host, "preview-media-next"));

            // Filtering updates the failed audio viewer's listing position and step bounds live.
            focus_view(&mut host);
            press(&mut host, Key::Text("f".to_owned()), ctrl());
            for ch in "broken".chars() {
                press(&mut host, Key::Text(ch.to_string()), Mods::default());
            }
            let narrowed = host.run_until(PATIENCE, |host| {
                filter::targets::displayed_at(host.app(), 0)
                    .is_some_and(|entries| entries.len() == 1)
            });
            assert!(narrowed, "filter narrows listing to 02_broken.mp3");
            let alone = Position {
                index: 1,
                count: 1,
                results: true,
            };
            wait_media(
                &mut host,
                |s| {
                    s.clip().position == Some(alone) && !s.clip().has_previous && !s.clip().has_next
                },
                "filter updates failed audio viewer to 1 of 1 in results",
            );

            // Dismissing the filter restores 2 of 3 in folder and re-enables Previous/Next.
            focus_view(&mut host);
            press(&mut host, Key::Escape, Mods::default());
            let closed = host.run_until(PATIENCE, |host| !filter::is_open(host.app()));
            assert!(closed, "Escape closes filter");
            wait_media(
                &mut host,
                |s| s.clip().position == Some(middle) && s.clip().has_previous && s.clip().has_next,
                "closing filter restores failed audio viewer to 2 of 3 in folder",
            );

            // Clicking Next navigates to 03_track.mp3; Ctrl+Alt+< from failed steps to 01_track.mp3.
            click(&mut host, "preview-media-next");
            answer_media(&mut host, &provider, 1, "03_track.mp3", "audio/mpeg", true);
            wait_media(
                &mut host,
                |s| s.clip().name == "03_track.mp3" && s.error().is_none(),
                "clicking Next on failed audio opens 03_track.mp3",
            );

            select(
                &mut host,
                &Location::local(folder.path().join("02_broken.mp3")),
            );
            provider.wait_for(&mut host, 2);
            provider.fail(2, message);
            wait_media(
                &mut host,
                |s| s.clip().name == "02_broken.mp3" && s.error().is_some(),
                "failed audio reloaded for keyboard step",
            );
            press(&mut host, Key::Text("<".to_owned()), step_mods());
            answer_media(&mut host, &provider, 3, "01_track.mp3", "audio/mpeg", true);
            wait_media(
                &mut host,
                |s| s.clip().name == "01_track.mp3" && s.error().is_none(),
                "Ctrl+Alt+< steps past failed audio to 01_track.mp3",
            );
        },
    );
}

#[test]
fn non_media_and_animated_image_failures_stay_plain_message_viewer() {
    hosted(
        MODULE,
        "media_failure::non_media_and_animated_image_failures_stay_plain_message_viewer",
        |mut host| {
            let provider = Recorded::default();
            install(&mut host, &provider);
            let folder = listed_with(
                &mut host,
                &[
                    ("notes.txt", "hello"),
                    ("anim.gif", "GIF89a"),
                    ("photo.png", "not-png"),
                    ("01_ok.mp4", MP4),
                ],
            );
            disable_thumbnails_and_auto_preview(&mut host);

            for (index, name) in ["notes.txt", "anim.gif", "photo.png"]
                .into_iter()
                .enumerate()
            {
                select(&mut host, &Location::local(folder.path().join(name)));
                if index == 0 {
                    focus_view(&mut host);
                    space(&mut host);
                }
                provider.wait_for(&mut host, index);
                provider.fail(index, "Permission denied");

                let shown = host.run_until(PATIENCE, |host| {
                    matches!(
                        &host.app().preview.viewer,
                        Viewer::Message {
                            detail: Some(detail),
                            ..
                        } if detail == "Permission denied"
                    )
                });
                assert!(shown, "{name} failure should remain Viewer::Message");
                while host.turn() {}
                assert!(
                    !has_key(&mut host, "preview-media-previous"),
                    "{name} must not render media Previous button"
                );
                assert!(
                    !has_key(&mut host, "preview-media-next"),
                    "{name} must not render media Next button"
                );
            }
        },
    );
}
