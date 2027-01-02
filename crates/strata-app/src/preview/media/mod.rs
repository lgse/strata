// SPDX-License-Identifier: MIT

use std::{cell::Cell, time::Duration};

use rune::{Cx, El, Pixels, Tx};
use strata_components::{
    media_player::{
        Clip, Details, Labels, MediaCommand, MediaError, MediaIntent, MediaKind, MediaPlayer,
        MediaState, PlaybackClock, PlaybackState, audio::spectrum as spectrum_bars,
        time as media_time,
    },
    preview_drawer::PreviewTarget,
    viewers::{layout::Position, viewport::ViewportState},
};
use strata_core::{
    i18n::tr,
    model::{FileEntry, Location},
};
use strata_desktop::keys::{
    Keys as Shown,
    bindings::{MEDIA_MUTE, MEDIA_NEXT, MEDIA_PLAY_PAUSE, MEDIA_PREVIOUS},
};
use strata_fs::services::{SandboxedMedia, is_raw_video_stream};

use super::{
    labels,
    viewer::{self, Viewer},
};
use crate::{App, location::labels::with_keys, shell, slots::Later};

mod audio_details;
mod audio_sink;
mod cache;
mod details;
mod ease_in;
mod history;
mod keys;
mod peaks;
mod positions;
pub(super) mod sequence;
mod spectrum;
mod storyboard;
mod stream;

#[cfg(test)]
pub(in crate::preview) use audio_details::{
    PARSE as PARSE_AUDIO_DETAILS, clear_cache as clear_audio_details_cache,
};
#[cfg(test)]
pub(in crate::preview) use details::{
    PARSE as PARSE_VIDEO_DETAILS, clear_cache as clear_video_details_cache,
};
#[cfg(test)]
pub(in crate::preview) use peaks::{
    MockPeaks, START as START_PEAKS, clear_cache as clear_peaks_cache,
};
#[cfg(test)]
pub(in crate::preview) use positions::{forget as forget_position, remember as remember_position};
#[cfg(test)]
pub(in crate::preview) use storyboard::{
    MockStoryboard, START as START_STORYBOARD, clear_cache as clear_storyboard_cache,
};
#[cfg(test)]
pub(in crate::preview) use stream::START as START_DECODER;

pub(crate) use sequence::Checks;
use stream::{Inlet, Received, Stream};

pub(super) fn clear_idle_caches() {
    audio_details::clear_caches();
    details::clear_caches();
    storyboard::clear_caches();
}

/// Key of the media player inside the preview drawer.
pub(crate) const MEDIA_KEY: &str = "preview-media";

thread_local! {
    static NEXT_VIEWER: Cell<u64> = const { Cell::new(1) };
}

/// The kind of file a player steps through.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Family {
    Audio,
    Video,
}

/// Static clock for a media player whose load failed before streaming started.
struct FailedClock;

impl PlaybackClock for FailedClock {
    fn position(&self) -> Duration {
        Duration::ZERO
    }

    fn duration(&self) -> Option<Duration> {
        None
    }

    fn state(&self) -> PlaybackState {
        PlaybackState::Paused
    }
}

pub(super) struct MediaViewer {
    pub(super) state: MediaState,
    keys: keys::Source,
    pixels: Pixels,
    stream: Option<Stream>,
    entry: FileEntry,
    family: Option<Family>,
    id: u64,
    details: Option<details::DetailsLoad>,
    audio_details: Option<audio_details::AudioDetailsLoad>,
    spectrum: Option<spectrum::SpectrumFeed>,
    peaks: Option<peaks::PeaksLoad>,
    peaks_started: bool,
    storyboard: Option<storyboard::StoryboardLoad>,
    storyboard_started: bool,
    resume_on_unsuspend: bool,
    pending_seek: Option<Duration>,
    requested_time: Option<Duration>,
}

/// A sandboxed media preview, as the provider answered it.
pub(super) struct Arrived {
    pub(super) entry: FileEntry,
    pub(super) content_type: String,
    pub(super) media: SandboxedMedia,
}

/// What Settings say a player opens with.
struct Opening {
    start_percent: u32,
    autoplay: bool,
    volume: f32,
    muted: bool,
    keys: keys::Source,
    animation: bool,
}

impl Opening {
    fn of(app: &App, content_type: &str) -> Self {
        let keys = keys::Source::current(app);
        let prefs = shell::preferences(app);
        let animation = is_animation(content_type);
        // Animated images and raw streams start at their first frame (`render_sandboxed_media`).
        let from_start = animation || is_raw_video_stream(content_type);
        Self {
            start_percent: if from_start {
                0
            } else {
                prefs.preview_video_start
            },
            autoplay: prefs.preview_autoplay,
            volume: prefs.preview_volume as f32,
            muted: prefs.preview_muted,
            keys,
            animation,
        }
    }
}

/// Images reach the media player only as GIFs or animated WebPs, so any image
/// type there loops from the start with play/pause as its only control.
fn is_animation(content_type: &str) -> bool {
    content_type.starts_with("image/")
}

fn open_stream(media: SandboxedMedia, inlet: Inlet, opening: &Opening, now: f64) -> Stream {
    let mut stream = Stream::new(media, inlet, opening.start_percent, now);
    if stream.source().audio_only {
        stream.retain_played_audio();
    }
    stream.set_loop(opening.animation);
    let _ = stream.set_audio(opening.volume, opening.muted);
    stream
}

/// A sandboxed media preview arrived: the player for its kind, decoding from the start.
pub(super) fn ready(app: &mut App, arrived: Arrived, tx: &mut Tx) -> Viewer {
    let Arrived {
        entry,
        content_type,
        mut media,
    } = arrived;
    let id = NEXT_VIEWER.with(|next| next.replace(next.get().wrapping_add(1)));
    let family = sequence::family_of_type(&content_type);
    media.audio_only = family == Some(Family::Audio);
    let opening = Opening::of(app, &content_type);
    let later = app.preview.loader.later.clone();
    let inlet = Inlet {
        later: later.clone(),
        viewer: id,
        deliver: received,
    };
    let now = tx.clock();
    let mut stream = open_stream(media, inlet, &opening, now);
    let suspended = app.preview.drawer.is_suspended();
    if suspended {
        stream.suspend(now);
    }
    let stepped = app
        .preview
        .stepped
        .take()
        .filter(|stepped| stepped.to == entry.location && family.is_some());
    let handed_off = app.preview.handed_off.as_ref() == Some(&entry.location);
    let continuing = stepped.as_ref().is_some_and(|stepped| stepped.playing);
    let wants_play = !handed_off && (opening.autoplay || continuing);
    if !handed_off
        && opening.autoplay
        && !continuing
        && let Some(ramp) = ease_in::ramp_for(family)
    {
        stream.arm_ease_in(ramp);
    }
    let resume_on_unsuspend = wants_play && suspended;
    if wants_play && !suspended {
        stream.play(now);
    }
    if stepped.is_some_and(|stepped| stepped.keys) {
        super::arm_focus_handoff(app, tx);
        app.preview.drawer.focus_content_when_shown(tx);
    }
    let previous_art = app
        .preview
        .outgoing_audio_art
        .take()
        .or_else(|| previous_audio_art(app, family))
        .filter(|_| family == Some(Family::Audio));
    let mut state = player(&entry, family, &opening);
    state.set_motion(app.look.animations);
    if let Some(art) = previous_art {
        state.seed_art(Some(art));
    }
    let mut viewer = MediaViewer {
        state,
        keys: opening.keys,
        pixels: Pixels::new(),
        stream: Some(stream),
        entry,
        family,
        id,
        details: None,
        audio_details: None,
        spectrum: (family == Some(Family::Audio)).then(spectrum::SpectrumFeed::new),
        peaks: None,
        peaks_started: false,
        storyboard: None,
        storyboard_started: false,
        resume_on_unsuspend,
        pending_seek: None,
        requested_time: None,
    };
    viewer.restore_cached_background(tx);
    viewer.populate_poster(app);
    viewer.load_video_details(later.clone(), tx);
    viewer.load_audio_details(later, app.window.image_cache().cloned(), tx);
    let (position, previous, next) = place(app, family, &viewer.entry.location);
    viewer.state.set_listing(position, previous, next);
    Viewer::Media(Box::new(viewer))
}

/// A pre-stream audio/video load failure: shows the error inside the player shell
/// without spawning a decoder, keeping listing position and Previous/Next intact.
pub(super) fn failed(
    app: &mut App,
    entry: FileEntry,
    family: Family,
    message: &str,
    tx: &mut Tx,
) -> Viewer {
    let id = NEXT_VIEWER.with(|next| next.replace(next.get().wrapping_add(1)));
    let keys = keys::Source::current(app);
    let (volume, muted) = {
        let prefs = shell::preferences(app);
        (prefs.preview_volume as f32, prefs.preview_muted)
    };
    let stepped = app
        .preview
        .stepped
        .take()
        .filter(|stepped| stepped.to == entry.location);
    if stepped.is_some_and(|stepped| stepped.keys) {
        super::arm_focus_handoff(app, tx);
        app.preview.drawer.focus_content_when_shown(tx);
    }
    let mut state = MediaState::new(Clip {
        kind: match family {
            Family::Video => MediaKind::Video,
            Family::Audio => MediaKind::Audio,
        },
        name: entry.display_name.clone(),
        ..Clip::default()
    });
    state.set_labels(media_labels());
    state.set_keys(keys.build());
    state.set_volume(volume, muted);
    state.set_details(Details::Failed);
    state.set_error(Some(MediaError {
        title: tr("Preview unavailable"),
        detail: tr(message),
    }));
    let (position, previous, next) = place(app, Some(family), &entry.location);
    state.set_listing(position, previous, next);
    let viewer = MediaViewer {
        state,
        keys,
        pixels: Pixels::new(),
        stream: None,
        entry,
        family: Some(family),
        id,
        details: None,
        audio_details: None,
        spectrum: None,
        peaks: None,
        peaks_started: false,
        storyboard: None,
        storyboard_started: false,
        resume_on_unsuspend: false,
        pending_seek: None,
        requested_time: None,
    };
    Viewer::Media(Box::new(viewer))
}

pub(super) struct Stepped {
    to: Location,
    playing: bool,
    keys: bool,
}

/// Updates an open media player's keymap when 10xer mode or keybindings change live.
pub(super) fn sync_keys(app: &mut App) -> bool {
    let next = keys::Source::current(app);
    let Viewer::Media(media) = &mut app.preview.viewer else {
        return false;
    };
    if media.keys == next {
        return false;
    }
    media.state.set_keys(next.build());
    media.state.set_labels(media_labels());
    media.keys = next;
    true
}

/// Carries the active audio artwork across consecutive audio tracks so `set_art` crossfades.
fn previous_audio_art(
    app: &App,
    family: Option<Family>,
) -> Option<strata_components::media_player::Art> {
    if family != Some(Family::Audio) {
        return None;
    }
    match &app.preview.viewer {
        Viewer::Media(prev) if prev.family == Some(Family::Audio) => prev.state.art().cloned(),
        _ => None,
    }
}

/// The player's state for `entry`: its view, words, keys and volume.
fn player(entry: &FileEntry, family: Option<Family>, opening: &Opening) -> MediaState {
    let mut state = MediaState::new(Clip {
        kind: match family {
            Some(Family::Video) => MediaKind::Video,
            Some(Family::Audio) => MediaKind::Audio,
            None if opening.animation => MediaKind::Animation,
            None => MediaKind::Plain,
        },
        name: entry.display_name.clone(),
        ..Clip::default()
    });
    state.set_labels(media_labels());
    state.set_keys(opening.keys.build());
    state.set_volume(opening.volume, opening.muted);
    state.set_details(match family {
        Some(Family::Video) => Details::Loading,
        _ => Details::Failed,
    });
    state
}

/// The clip's place among its kind's files, and whether it has a previous and a next.
fn place(
    app: &mut App,
    family: Option<Family>,
    location: &Location,
) -> (Option<Position>, bool, bool) {
    family
        .and_then(|family| sequence::listing(app, family, location, None))
        .map_or((None, false, false), |(files, index, results)| {
            let position = Position {
                index: index + 1,
                count: files.len(),
                results,
            };
            (Some(position), index > 0, index + 1 < files.len())
        })
}

/// Reads or filter changes refresh the shown player's place. True when it changed.
pub(super) fn refresh_listing(app: &mut App) -> bool {
    let Viewer::Media(media) = &app.preview.viewer else {
        return false;
    };
    let (family, location) = (media.family, media.entry.location.clone());
    let (position, previous, next) = place(app, family, &location);
    let Viewer::Media(media) = &mut app.preview.viewer else {
        return false;
    };
    let clip = media.state.clip();
    let changed =
        clip.position != position || clip.has_previous != previous || clip.has_next != next;
    media.state.set_listing(position, previous, next);
    changed
}

/// A pump's events for the player `viewer`, dropped when it has gone.
fn received(app: &mut App, (viewer, session): (u64, u64), events: Received, tx: &mut Tx) -> bool {
    let later = app.preview.loader.later.clone();
    let Some(media) = shown(app, viewer) else {
        return false;
    };
    let now = tx.clock();
    let Some(stream) = &mut media.stream else {
        return false;
    };
    let frame = stream.receive(session, events, now);
    let promoted = media.family == Some(Family::Audio) && stream.has_video();
    let held = stream.error() == Some(strata_core::file_activity::HELD_FOR_OPERATION);
    if promoted {
        media.promote_to_video(later.clone(), tx);
    }
    media.show(frame, now);
    if held {
        let entry = media.entry.clone();
        if super::load::handle_held_for_operation(app, &entry, tx) {
            return true;
        }
    }
    if promoted {
        refresh_listing(app);
    }
    let Some(media) = shown(app, viewer) else {
        return true;
    };
    let received_ok = media
        .stream
        .as_ref()
        .is_some_and(|stream| stream.error().is_none() && stream.has_received_media());
    let _ = media.sync_error();
    if received_ok && media.family.is_some() {
        media.maybe_start_peaks(later, tx);
    }
    if received_ok {
        app.preview.loader.reset_held_retry();
    }
    // The poll's tick reads the clock: the duration, the first frame, an error.
    tx.wake_after(Duration::ZERO);
    true
}

/// The probe's answer for the player `viewer`.
fn detailed(app: &mut App, viewer: u64, probed: details::Probed) -> bool {
    let Some(media) = shown(app, viewer) else {
        return false;
    };
    media.state.set_details(probed.details);
    media.state.set_chapters(probed.chapters);
    true
}

/// Audio tags or cover art for the player `viewer`, dropped when it has gone.
fn audio_detailed(app: &mut App, viewer: u64, update: audio_details::Update, tx: &mut Tx) -> bool {
    let Some(media) = shown(app, viewer) else {
        return false;
    };
    if media.family != Some(Family::Audio) {
        return false;
    }
    match update {
        audio_details::Update::Tags(tags) => media.state.set_tags(tags),
        audio_details::Update::Cover(art) => {
            media.state.set_art(art);
            tx.wake_after(Duration::ZERO);
        }
    }
    true
}

/// Waveform peak batches for the player `viewer`, dropped when it has gone.
fn peaks_received(app: &mut App, viewer: u64, batch: peaks::Batch, tx: &mut Tx) -> bool {
    let Some(media) = shown(app, viewer) else {
        return false;
    };
    for (start, levels) in batch {
        apply_levels(&mut media.state, start, &levels);
    }
    tx.wake_after(Duration::ZERO);
    true
}

#[cfg(test)]
pub(in crate::preview) fn deliver_peaks(
    app: &mut App,
    viewer: u64,
    batch: peaks::Batch,
    tx: &mut Tx,
) -> bool {
    peaks_received(app, viewer, batch, tx)
}

/// Storyboard progress for the player `viewer`, dropped when it has gone.
fn storyboard_updated(app: &mut App, viewer: u64, update: storyboard::Update, tx: &mut Tx) -> bool {
    let Some(media) = shown(app, viewer) else {
        return false;
    };
    match update {
        storyboard::Update::Board(board) => {
            media.state.set_storyboard(Some(board));
            tx.wake_after(Duration::ZERO);
            true
        }
        storyboard::Update::Done => {
            media.storyboard = None;
            false
        }
    }
}

fn apply_levels(state: &mut MediaState, start: u32, levels: &[u8]) {
    let rms: Vec<f32> = levels
        .iter()
        .copied()
        .map(strata_preview::media::peaks::rms)
        .collect();
    state.set_levels(
        strata_preview::media::peaks::BUCKETS as usize,
        start as usize,
        &rms,
    );
}

fn aspect_of(width: u32, height: u32) -> Option<f32> {
    if width == 0 || height == 0 {
        return None;
    }
    let aspect = width as f32 / height as f32;
    aspect.is_finite().then_some(aspect)
}

fn entry_aspect(entry: &FileEntry) -> Option<f32> {
    match entry.image_dimensions {
        strata_core::model::MetadataValue::Known((width, height)) => aspect_of(width, height),
        _ => None,
    }
}

fn shown(app: &mut App, viewer: u64) -> Option<&mut MediaViewer> {
    match &mut app.preview.viewer {
        Viewer::Media(media) if media.id == viewer => Some(media),
        _ => None,
    }
}

impl MediaViewer {
    pub(super) fn is_audio(&self) -> bool {
        self.family == Some(Family::Audio)
    }

    fn restore_cached_background(&mut self, tx: &mut Tx) {
        if self.family.is_some()
            && let Some(cached) = peaks::cached(&self.entry)
        {
            apply_levels(&mut self.state, 0, &cached);
            self.peaks_started = true;
            tx.wake_after(Duration::ZERO);
        }
        if self.family == Some(Family::Video)
            && let Some((board, complete)) = storyboard::cached(&self.entry)
        {
            self.state.set_storyboard(Some(board));
            self.storyboard_started = complete;
        }
    }

    fn populate_poster(&mut self, app: &App) {
        if self.family != Some(Family::Video) {
            return;
        }
        let resume_cell = self
            .stream
            .as_ref()
            .and_then(|stream| positions::resume(&stream.source().path))
            .and_then(|position_us| {
                let board = self.state.storyboard()?;
                let (_, cell) = board.nearest(Duration::from_micros(position_us))?;
                let [width, height] = board.sheet().cell;
                let (pw, ph) = cell.size();
                let aspect = aspect_of(pw, ph)
                    .or_else(|| aspect_of(width, height))
                    .or_else(|| entry_aspect(&self.entry));
                Some((cell.clone(), aspect))
            });
        if let Some((poster, aspect)) = resume_cell {
            self.state.set_poster(Some(poster), aspect);
            return;
        }
        if let Some((poster, [width, height])) = crate::thumbnails::cached(app, &self.entry) {
            let aspect = aspect_of(width, height).or_else(|| entry_aspect(&self.entry));
            self.state.set_poster(Some(poster), aspect);
            return;
        }
        if let Some(aspect) = entry_aspect(&self.entry) {
            self.state.set_poster(None, Some(aspect));
        }
    }

    fn load_video_details(&mut self, later: Later<App>, tx: &mut Tx) {
        if self.family != Some(Family::Video) {
            return;
        }
        let Some(stream) = &self.stream else {
            return;
        };
        if let Some(cached) = details::cached(&self.entry) {
            self.state.set_details(Details::Ready(cached.details));
            self.state.set_chapters(cached.chapters);
            tx.wake_after(Duration::ZERO);
            return;
        }
        let inlet = details::Inlet {
            later,
            viewer: self.id,
            deliver: detailed,
        };
        self.details = Some(details::load(&self.entry, stream.source(), inlet));
    }

    fn load_audio_details(
        &mut self,
        later: Later<App>,
        image_cache: Option<std::sync::Arc<rune::ImageCache>>,
        tx: &mut Tx,
    ) {
        if self.family != Some(Family::Audio) {
            return;
        }
        let Some(stream) = &self.stream else {
            return;
        };
        if let Some(cached) = audio_details::cached(&self.entry) {
            self.state.set_tags(cached.tags);
            self.state.set_art(cached.art);
            tx.wake_after(Duration::ZERO);
            return;
        }
        let inlet = audio_details::Inlet {
            later,
            image_cache,
            viewer: self.id,
            deliver: audio_detailed,
        };
        self.audio_details = Some(audio_details::load(&self.entry, stream.source(), inlet));
    }

    fn feed_spectrum(&mut self) {
        let (Some(feed), Some(stream)) = (&mut self.spectrum, &self.stream) else {
            return;
        };
        if !stream.played_samples(feed.window_mut()) {
            return;
        }
        let bands = self
            .state
            .spectrum()
            .count()
            .clamp(spectrum_bars::MIN_BARS, spectrum_bars::MAX_BARS);
        let levels = feed.analyze(bands);
        self.state.feed_bands(levels);
    }

    fn promote_to_video(&mut self, later: Later<App>, tx: &mut Tx) {
        let Some(stream) = &mut self.stream else {
            return;
        };
        self.family = Some(Family::Video);
        self.audio_details = None;
        self.spectrum = None;
        stream.promote_to_video();
        self.state.promote_to_video();
        if let Some((board, complete)) = storyboard::cached(&self.entry) {
            self.state.set_storyboard(Some(board));
            self.storyboard_started = complete;
        }
        self.load_video_details(later, tx);
        if tx.focused() == Some(MEDIA_KEY) {
            tx.focus_when_shown(format!("{MEDIA_KEY}-frame"), true);
        }
    }

    fn show(&mut self, frame: Option<stream::Shown>, now: f64) {
        if let Some(frame) = frame {
            let [width, height] = frame.size;
            self.state.feed_ambient(&frame.pixels, frame.size, now);
            self.pixels.set(width, height, frame.pixels);
            self.state.set_frame(Some(frame.size));
        }
    }

    fn sync_error(&mut self) -> bool {
        let Some(stream) = &self.stream else {
            return false;
        };
        let next = stream.error().map(error_feedback);
        if self.state.error() == next.as_ref() {
            return false;
        }
        self.state.set_error(next);
        true
    }

    fn start_storyboard(&mut self, later: Later<App>) {
        if self.storyboard_started || self.family != Some(Family::Video) {
            return;
        }
        let Some(stream) = &self.stream else {
            return;
        };
        self.storyboard_started = true;
        let long_enough = stream
            .duration_us()
            .is_some_and(|duration| duration >= storyboard::MIN_DURATION_US);
        if !long_enough {
            return;
        }
        let inlet = storyboard::Inlet {
            later,
            viewer: self.id,
            deliver: storyboard_updated,
        };
        self.storyboard = Some(storyboard::load(
            &self.entry,
            stream.source().clone(),
            inlet,
        ));
    }

    fn maybe_start_peaks(&mut self, later: Later<App>, tx: &mut Tx) {
        let Some(stream) = &self.stream else {
            return;
        };
        if self.peaks_started || !stream.can_decode_peaks() {
            return;
        }
        self.peaks_started = true;
        if let Some(cached) = peaks::cached(&self.entry) {
            apply_levels(&mut self.state, 0, &cached);
            tx.wake_after(Duration::ZERO);
            return;
        }
        let inlet = peaks::Inlet {
            later,
            viewer: self.id,
            deliver: peaks_received,
        };
        self.peaks = Some(peaks::load(&self.entry, stream.source().clone(), inlet));
    }

    pub(super) fn suspend(&mut self, now: f64) -> bool {
        let Some(stream) = &mut self.stream else {
            return false;
        };
        let was_playing = stream.playing();
        if was_playing {
            self.resume_on_unsuspend = true;
        }
        stream.suspend(now);
        was_playing
    }

    pub(super) fn resume(&mut self, now: f64) -> bool {
        let Some(stream) = &mut self.stream else {
            return false;
        };
        let retry_armed = stream.resume(now);
        if std::mem::take(&mut self.resume_on_unsuspend) {
            stream.play(now);
            return true;
        }
        retry_armed
    }

    pub(super) fn sync_audio(&mut self, volume: f32, muted: bool) -> bool {
        let volume = if volume.is_finite() {
            volume.clamp(0.0, 1.0)
        } else {
            1.0
        };
        let state_changed = self.state.volume() != volume || self.state.muted() != muted;
        self.state.set_volume(volume, muted);
        let stream_changed = self
            .stream
            .as_mut()
            .is_some_and(|stream| stream.set_audio(volume, muted));
        state_changed || stream_changed
    }

    pub(super) fn stop(&mut self) {
        self.resume_on_unsuspend = false;
        if let Some(stream) = &mut self.stream
            && stream.playing()
        {
            stream.pause(stream.now());
        }
        self.state.clear_ambient();
        self.details = None;
        self.audio_details = None;
        self.peaks = None;
        self.storyboard = None;
    }

    pub(super) fn jump_to(&mut self, target: PreviewTarget, tx: &mut Tx) -> bool {
        let PreviewTarget::Time(at) = target else {
            return false;
        };
        self.pending_seek = Some(at);
        self.requested_time = Some(at);
        tx.wake_after(Duration::ZERO);
        true
    }

    fn apply_pending_seek(&mut self) -> bool {
        if !self.state.seekable() {
            return false;
        }
        let Some(at) = self.pending_seek.take() else {
            return false;
        };
        self.state.seek_to(at);
        true
    }

    pub(super) fn handoff_position(&self) -> Option<Duration> {
        let stream = self.stream.as_ref()?;
        let duration = stream.duration_us().map(Duration::from_micros);
        let position = self.pending_seek.unwrap_or_else(|| stream.position());
        if self.family == Some(Family::Video) && stream.has_video() {
            return media_time::hand_off_at(position, duration);
        }
        // Audio normally opens from the start, except when a search result explicitly asked
        // for this time and the player has not moved away from it yet.
        let target = self.requested_time?;
        let at_target = if let Some(pending) = self.pending_seek {
            pending == target
        } else {
            let diff = stream.position().abs_diff(target);
            diff <= Duration::from_secs(1)
        };
        at_target
            .then(|| media_time::hand_off_at(target, duration))
            .flatten()
    }

    #[cfg(all(test, feature = "previews"))]
    pub(super) fn audio_levels(&self) -> Option<(f32, bool)> {
        self.stream.as_ref().and_then(Stream::audio_levels)
    }

    #[cfg(all(test, feature = "previews"))]
    pub(super) fn is_easing_in(&self) -> bool {
        self.stream.as_ref().is_some_and(Stream::is_easing_in)
    }

    #[cfg(test)]
    pub(super) fn has_stream(&self) -> bool {
        self.stream.is_some()
    }

    #[cfg(test)]
    pub(super) fn is_restarting(&self) -> bool {
        self.stream.as_ref().is_some_and(Stream::is_restarting)
    }

    #[cfg(test)]
    pub(super) fn viewer_id(&self) -> u64 {
        self.id
    }
}

/// Playback's frame, from the preview's poll. True when the view changed.
pub(super) fn poll(app: &mut App, clock: f64, tx: &mut Tx) -> bool {
    if !matches!(app.preview.viewer, Viewer::Media(_)) {
        return false;
    }
    let keys_changed = sync_keys(app);
    let Viewer::Media(media) = &mut app.preview.viewer else {
        return false;
    };
    if let Some(stream) = &mut media.stream {
        let frame = stream.advance(clock, tx);
        let held = stream.error() == Some(strata_core::file_activity::HELD_FOR_OPERATION);
        media.show(frame, clock);
        if held {
            let entry = media.entry.clone();
            if super::load::handle_held_for_operation(app, &entry, tx) {
                return true;
            }
        }
    }
    let Viewer::Media(media) = &mut app.preview.viewer else {
        return true;
    };
    let error_changed = media.sync_error();
    media.feed_spectrum();
    let playback_clock: &dyn PlaybackClock = match &media.stream {
        Some(stream) => stream,
        None => &FailedClock,
    };
    let ticked = media.state.tick(playback_clock, clock, tx);
    let sought = media.apply_pending_seek();
    let changed = ticked | sought | error_changed | keys_changed;
    let intents = media.state.drain_intents();
    intents
        .into_iter()
        .fold(changed, |changed, intent| apply(app, intent, tx) | changed)
}

pub(super) fn command(app: &mut App, command: MediaCommand, tx: &mut Tx) -> bool {
    let Viewer::Media(media) = &mut app.preview.viewer else {
        return false;
    };
    if !media.state.command(command) {
        return false;
    }
    for intent in media.state.drain_intents() {
        apply(app, intent, tx);
    }
    tx.wake_after(Duration::ZERO);
    true
}

pub(super) fn prepare_handoff(app: &mut App, tx: &mut Tx) -> Option<Duration> {
    let Viewer::Media(media) = &mut app.preview.viewer else {
        return None;
    };
    media.resume_on_unsuspend = false;
    if let Some(stream) = &mut media.stream
        && stream.playing()
    {
        stream.pause(tx.clock());
        tx.wake_after(Duration::ZERO);
    }
    media.handoff_position()
}

/// What the player asked: to the clock, to Settings, to the listing, or to the desktop.
fn apply(app: &mut App, intent: MediaIntent, tx: &mut Tx) -> bool {
    match intent {
        MediaIntent::Step(by) => return step(app, by, tx),
        MediaIntent::Play => {
            app.preview.handed_off = None;
        }
        MediaIntent::SetVolume { volume, muted } => {
            shell::saved(app).change(|settings| {
                settings.preview_volume = f64::from(volume);
                settings.preview_muted = muted;
            });
        }
        MediaIntent::HandOff { at } => return hand_off(app, at, tx),
        _ => {}
    }
    let later = app.preview.loader.later.clone();
    let suspended = app.preview.drawer.is_suspended();
    let Viewer::Media(media) = &mut app.preview.viewer else {
        return false;
    };
    apply_viewer_intent(media, intent, suspended, later, tx);
    tx.wake_after(Duration::ZERO);
    true
}

fn apply_viewer_intent(
    media: &mut MediaViewer,
    intent: MediaIntent,
    suspended: bool,
    later: Later<App>,
    tx: &mut Tx,
) {
    match intent {
        MediaIntent::SetVolume { volume, muted } => {
            let _ = media.sync_audio(volume, muted);
            if let Some(stream) = &mut media.stream {
                stream.end_ease_in();
            }
            return;
        }
        MediaIntent::StoryboardWanted => {
            media.start_storyboard(later);
            return;
        }
        _ => {}
    }
    let Some(stream) = &mut media.stream else {
        return;
    };
    match intent {
        MediaIntent::Play if suspended => {
            stream.end_ease_in();
            media.resume_on_unsuspend = true;
        }
        MediaIntent::Play => {
            stream.end_ease_in();
            stream.play(tx.clock());
        }
        MediaIntent::Pause => {
            media.resume_on_unsuspend = false;
            stream.pause(tx.clock());
        }
        MediaIntent::Seek(to) => stream.seek(to, tx.clock()),
        MediaIntent::DecodeSize(size) => stream.resize(size, tx.clock()),
        MediaIntent::SetVolume { .. }
        | MediaIntent::StoryboardWanted
        | MediaIntent::Step(_)
        | MediaIntent::HandOff { .. } => {}
    }
}

fn hand_off(app: &mut App, at: Option<Duration>, tx: &mut Tx) -> bool {
    if app.browser.is_chooser_mode() {
        return false;
    }
    let Viewer::Media(media) = &app.preview.viewer else {
        return false;
    };
    let location = media.entry.location.clone();
    let has_video =
        media.family == Some(Family::Video) && media.stream.as_ref().is_some_and(Stream::has_video);
    let prepared = super::prepare_handoff(app, &location, tx);
    let position = at.filter(|_| has_video).or(prepared);
    crate::open_with::open_location_at(app, &location, position);
    tx.wake_after(Duration::ZERO);
    true
}

fn step(app: &mut App, by: i8, tx: &mut Tx) -> bool {
    let Viewer::Media(media) = &app.preview.viewer else {
        return false;
    };
    let Some(family) = media.family else {
        return false;
    };
    let (current, playing) = (
        media.entry.location.clone(),
        media.stream.as_ref().is_some_and(Stream::playing),
    );
    let keys = tx.focused().is_some_and(|key| key.starts_with(MEDIA_KEY));
    let Some(to) = sequence::step(app, (family, &current), by, tx) else {
        return false;
    };
    app.preview.stepped = Some(Stepped { to, playing, keys });
    true
}

fn error_feedback(message: &str) -> MediaError {
    let normalized = message.to_ascii_lowercase();
    let plugin = ["missing decoder", "no decoder", "decoder not found"]
        .iter()
        .any(|marker| normalized.contains(marker));
    if plugin {
        return MediaError {
            title: tr("Additional media support required"),
            detail: tr(
                "Install an FFmpeg build that includes the required codec, then restart Strata.",
            ),
        };
    }
    MediaError {
        title: tr("Preview unavailable"),
        detail: rust_i18n::t!(
            "Unable to play this media preview: %{message}",
            message = tr(message)
        )
        .into_owned(),
    }
}

/// A catalog message whose placeholders C13 fills: `%{rate}` becomes `{rate}`.
fn template(message: &str) -> String {
    tr(message).replace("%{", "{")
}

fn media_labels() -> Labels {
    let step = |message, keyless, binding: strata_desktop::keys::Command| {
        with_keys(message, Some(keyless), Shown::One(binding.shown()))
    };
    let mut labels = Labels::default();
    labels.timeline = tr("Playback position");
    labels.play = tr("Play or pause");
    labels.play_tooltip = with_keys(
        "Play/Pause (%{keys})",
        Some("Play or pause"),
        Shown::One(MEDIA_PLAY_PAUSE.shown()),
    );
    labels.previous_video = tr("Previous video");
    labels.next_video = tr("Next video");
    labels.previous_audio = tr("Previous audio file");
    labels.next_audio = tr("Next audio file");
    labels.previous_video_tooltip =
        step("Previous video (%{keys})", "Previous video", MEDIA_PREVIOUS);
    labels.next_video_tooltip = step("Next video (%{keys})", "Next video", MEDIA_NEXT);
    labels.previous_audio_tooltip = step(
        "Previous audio file (%{keys})",
        "Previous audio file",
        MEDIA_PREVIOUS,
    );
    labels.next_audio_tooltip = step("Next audio file (%{keys})", "Next audio file", MEDIA_NEXT);
    labels.mute = tr("Mute / unmute");
    labels.mute_tooltip = with_keys(
        "Mute/unmute (%{keys})",
        Some("Mute / unmute"),
        Shown::One(MEDIA_MUTE.shown()),
    );
    labels.volume = tr("Volume");
    labels.video_frame = tr("Video frame");
    labels.spectrum = tr("Audio spectrum");
    labels.artwork = tr("Album art");
    labels.value = template("%{elapsed} of %{duration}");
    labels.fps = template("%{rate} fps");
    labels.mono = tr("Mono");
    labels.stereo = tr("Stereo");
    labels.channels = template("%{channels} ch");
    labels.track_of = template("Track %{track} of %{total}");
    labels.track = template("Track %{track}");
    labels.position = labels::position_caption;
    labels
}

pub(super) fn build_view(media: &MediaViewer, app: &App, cx: &mut Cx<App>) -> El {
    MediaPlayer::new(&media.state, media_mut, viewport_mut)
        .key(MEDIA_KEY)
        .video(&media.pixels)
        .drag_source(crate::dnd::binder(app), crate::dnd::preview_drag_source())
        .on_intent(|app: &mut App, intent, tx| {
            apply(app, intent, tx);
        })
        .build(&app.look, cx)
}

fn media_mut(app: &mut App) -> &mut MediaState {
    let preview = &mut app.preview;
    match &mut preview.viewer {
        Viewer::Media(media) => &mut media.state,
        _ => viewer::spare("media", &mut preview.detached.media),
    }
}

fn viewport_mut(app: &mut App) -> &mut ViewportState {
    let preview = &mut app.preview;
    match &mut preview.viewer {
        Viewer::Media(media) => &mut media.state.viewport,
        _ => viewer::spare("media", &mut preview.detached.viewport),
    }
}
