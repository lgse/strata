// SPDX-License-Identifier: MIT

#[cfg(test)]
use std::sync::Arc;
use std::{cell::RefCell, path::Path, time::Duration};

use rune::Tx;
use strata_components::media_player::{Chapter, Details, badges::VideoDetails};
use strata_core::{file_activity, model::FileEntry};
use strata_fs::services::SandboxedMedia;
use strata_preview::sandbox::{
    self, Cancellation, MediaPreviewBackend, ParseOperation,
    metadata::{Chapter as SandboxedChapter, MediaMetadata},
};

use super::cache::{Lru, TrackKey};
use crate::{App, slots::Later};

const DETAILS_CACHE: usize = 12;
const LOAD_SETTLE: Duration = Duration::from_millis(50);
const SIDECAR_EXTENSIONS: [&str; 5] = ["srt", "vtt", "ass", "ssa", "sub"];
const SIDECAR_SCAN_LIMIT: usize = 5_000;

/// Cached video metadata and chapters for one clip.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct CachedDetails {
    pub(super) details: VideoDetails,
    pub(super) chapters: Vec<Chapter>,
}

thread_local! {
    static DETAILS: RefCell<Lru<TrackKey, CachedDetails>> =
        const { RefCell::new(Lru::new(DETAILS_CACHE)) };
}

/// Cached video metadata and chapters for `entry`, if previously probed cleanly.
pub(super) fn cached(entry: &FileEntry) -> Option<CachedDetails> {
    let key = TrackKey::of(entry);
    DETAILS.with_borrow_mut(|cache| cache.get(&key))
}

pub(crate) fn clear_caches() {
    DETAILS.with_borrow_mut(Lru::clear);
}

#[cfg(test)]
pub(in crate::preview) fn clear_cache() {
    clear_caches();
}

/// What a video's metadata probe produces for the player.
pub(super) struct Probed {
    pub(super) details: Details,
    pub(super) chapters: Vec<Chapter>,
}

/// Where video details updates go: the viewer id and delivery callback on `Later`.
pub(super) struct Inlet {
    pub(super) later: Later<App>,
    pub(super) viewer: u64,
    pub(super) deliver: fn(&mut App, u64, Probed) -> bool,
}

#[cfg(test)]
pub(in crate::preview) type ParseFn =
    Arc<dyn Fn(&Path, ParseOperation, &Cancellation) -> Option<Vec<u8>> + Send + Sync>;

#[cfg(test)]
thread_local! {
    /// Test hook replacing sandbox metadata parsing so offscreen tests need no host helpers.
    pub(in crate::preview) static PARSE: RefCell<Option<ParseFn>> = const { RefCell::new(None) };
}

/// The probe of one shown video; dropping it cancels the probe.
pub(super) struct DetailsLoad(Cancellation);

impl Drop for DetailsLoad {
    fn drop(&mut self) {
        self.0.cancel();
    }
}

fn sandbox_parse(
    path: &Path,
    operation: ParseOperation,
    cancellation: &Cancellation,
) -> Option<Vec<u8>> {
    sandbox::parse(
        path,
        operation,
        0,
        MediaPreviewBackend::Software,
        cancellation,
    )
    .ok()
    .map(|output| output.data)
}

/// Probes `source` for the viewer named in `inlet`.
pub(super) fn load(entry: &FileEntry, source: &SandboxedMedia, inlet: Inlet) -> DetailsLoad {
    #[cfg(test)]
    if let Some(hook) = PARSE.with_borrow(Clone::clone) {
        return load_with(entry, source, inlet, move |path, op, cancel| {
            hook(path, op, cancel)
        });
    }
    load_with(entry, source, inlet, sandbox_parse)
}

fn load_with<F>(entry: &FileEntry, source: &SandboxedMedia, inlet: Inlet, parse: F) -> DetailsLoad
where
    F: Fn(&Path, ParseOperation, &Cancellation) -> Option<Vec<u8>> + Send + 'static,
{
    let key = TrackKey::of(entry);
    let cancellation = Cancellation::default();
    let (job, cancelled) = (cancellation.clone(), cancellation.clone());
    let path = source.path.clone();
    // Sidecars sit next to the original, not next to a staged remote copy.
    let original = entry.location.native_path().map(Path::to_path_buf);
    let lease = source.clone();
    glib::MainContext::default().spawn_local(async move {
        glib::timeout_future(LOAD_SETTLE).await;
        if cancelled.is_cancelled() {
            return;
        }
        let probed = gio::spawn_blocking(move || {
            let _lease = lease;
            probe(&path, original.as_deref(), &job, &parse)
        })
        .await
        .ok()
        .flatten();
        if cancelled.is_cancelled() {
            return;
        }
        let result = match probed {
            Some((details, chapters)) => {
                let cached = CachedDetails {
                    details: details.clone(),
                    chapters: chapters.clone(),
                };
                DETAILS.with_borrow_mut(|cache| cache.insert(key, cached));
                Probed {
                    details: Details::Ready(details),
                    chapters,
                }
            }
            None => Probed {
                details: Details::Failed,
                chapters: Vec::new(),
            },
        };
        let (viewer, deliver) = (inlet.viewer, inlet.deliver);
        inlet
            .later
            .then(move |app: &mut App, _: &mut Tx| deliver(app, viewer, result));
    });
    DetailsLoad(cancellation)
}

fn probe<F>(
    path: &Path,
    original: Option<&Path>,
    job: &Cancellation,
    parse: &F,
) -> Option<(VideoDetails, Vec<Chapter>)>
where
    F: Fn(&Path, ParseOperation, &Cancellation) -> Option<Vec<u8>>,
{
    let data = parse(path, ParseOperation::MediaMetadata, job)?;
    let metadata = MediaMetadata::from_json(&data, false).ok()?;
    let sidecar_captions = original.map_or(Some(0), sidecar_captions)?;
    Some(video_details(metadata, sidecar_captions))
}

fn video_details(metadata: MediaMetadata, sidecar_captions: usize) -> (VideoDetails, Vec<Chapter>) {
    let chapters = chapters(metadata.chapters);
    let details = VideoDetails {
        dimensions: metadata.dimensions,
        color_transfer: metadata.color_transfer,
        pixel_format: metadata.pixel_format,
        frame_rate: metadata.frame_rate,
        video_codec: metadata.video_codec,
        audio_codec: metadata.audio_codec,
        channels: metadata.channels,
        channel_layout: metadata.channel_layout,
        subtitle_tracks: metadata.subtitle_tracks.len(),
        sidecar_captions,
    };
    (details, chapters)
}

fn chapters(chapters: Vec<SandboxedChapter>) -> Vec<Chapter> {
    let mut converted: Vec<Chapter> = chapters
        .into_iter()
        .filter_map(|chapter| {
            let start = Duration::try_from_secs_f64(chapter.start).ok()?;
            Some(Chapter {
                start,
                title: chapter.title.unwrap_or_default(),
            })
        })
        .collect();
    converted.sort_by_key(|chapter| chapter.start);
    converted
}

/// Caption files named after `video` beside it; `None` when the folder can't be read now.
fn sidecar_captions(video: &Path) -> Option<usize> {
    let (Some(directory), Some(stem)) = (
        video.parent(),
        video.file_stem().and_then(|stem| stem.to_str()),
    ) else {
        return Some(0);
    };
    let mut entries = match file_activity::list(directory) {
        Ok(entries) => entries,
        Err(error) if file_activity::is_refusal(&error) => return None,
        Err(_) => return Some(0),
    };
    let prefix = format!("{}.", stem.to_ascii_lowercase());
    let count = entries
        .by_ref()
        .take(SIDECAR_SCAN_LIMIT)
        .filter_map(Result::ok)
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_file()))
        .filter(|entry| {
            let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
            name.starts_with(&prefix)
                && SIDECAR_EXTENSIONS
                    .iter()
                    .any(|extension| name.ends_with(&format!(".{extension}")))
        })
        .count();
    (!entries.stopped()).then_some(count)
}

#[cfg(test)]
mod tests;
