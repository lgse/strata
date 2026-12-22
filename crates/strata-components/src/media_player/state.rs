// SPDX-License-Identifier: MIT

use std::cell::{Cell, RefCell};
use std::time::Duration;

use rune::{Live, Pixels, Tx};

use super::ambient::{self, AmbientGlow, EdgeGrid};
use super::audio::layout::{Plan, plan as plan_audio};
use super::audio::spectrum::Spectrum;
use super::audio::{
    DISC_SLID_OUT, DISC_SLIDE_RATE, DISC_TUCK_RATE, DISC_TUCKED, FADE_SECONDS as ART_FADE_SECONDS,
};
use super::clock::{PlaybackClock, PlaybackState};
use super::data::{Art, AudioTags, Chapter, Clip, Details, MediaError, MediaKind};
use super::intent::MediaIntent;
use super::keys::{MediaCommand, MediaKeys, Seek};
use super::labels::Labels;
use super::storyboard::Storyboard;
use super::time::{self, VOLUME_STEP};
use super::timeline::levels::Levels;
use crate::viewers::layout::{self, SlotPart};
use crate::viewers::viewport::{Mode, ViewportState};

/// The stand-in fades out over this long once the first frame shows (`frame.rs`, `FADE`).
pub const STAND_IN_FADE: f64 = 0.15;
/// Grow-in frames commit at most this often, in seconds (OWNER ruling: 30 Hz).
pub const GROW_INTERVAL: f64 = 1.0 / 30.0;
const SEEK_REACHED: Duration = Duration::from_millis(250);
const SEEK_GIVE_UP: f64 = 1.0;
/// The tick a playing player asks for.
const FRAME: Duration = Duration::from_millis(16);

/// Where the stand-in stands.
#[derive(Clone, Copy, Debug, PartialEq)]
enum StandIn {
    /// No frame yet: the poster (or a plain surface) shows.
    Shown,
    /// The first frame showed at this time: the stand-in fades.
    Fading(f64),
    Gone,
}

/// An active album-art crossfade from an optional outgoing cover to the current art (or record).
struct ArtFade {
    previous: Option<Art>,
    /// Virtual-clock timestamp recorded on the first `tick` after the switch.
    since: Option<f64>,
    /// Linear crossfade progress in `0.0..=1.0`.
    progress: f32,
}

/// The live values: positions the view binds and never reads.
#[derive(Clone)]
pub(crate) struct Lives {
    /// The clip over the played copy of the waveform (or the plain bar's fill).
    pub(crate) played: Live<[f32; 4]>,
    /// The clip over the hover-tinted copy.
    pub(crate) hovered: Live<[f32; 4]>,
    /// The playhead (or the plain bar's knob).
    pub(crate) head: Live<[f32; 2]>,
    /// The pointer's line, and whether it shows.
    pub(crate) pointer: Live<[f32; 2]>,
    pub(crate) pointer_shown: Live<f32>,
    /// The hover bubble's offset from the frame's left edge.
    pub(crate) bubble: Live<[f32; 2]>,
    /// The stand-in's opacity.
    pub(crate) stand_in: Live<f32>,
    /// The video ambient glow's opacity.
    pub(crate) ambient: Live<f32>,
    /// The peeking vinyl disc's offset behind the album cover.
    pub(crate) disc: Live<[f32; 2]>,
    /// The incoming album cover's opacity during an artwork crossfade.
    pub(crate) art_in: Live<f32>,
    /// The outgoing album cover's opacity while dissolving to the vinyl record.
    pub(crate) art_out: Live<f32>,
}

impl Default for Lives {
    fn default() -> Self {
        Lives {
            played: Live::new([0.0; 4]),
            hovered: Live::new([0.0; 4]),
            head: Live::new([0.0; 2]),
            pointer: Live::new([0.0; 2]),
            pointer_shown: Live::new(0.0),
            bubble: Live::new([0.0; 2]),
            stand_in: Live::new(1.0),
            ambient: Live::new(0.0),
            disc: Live::new([0.0; 2]),
            art_in: Live::new(1.0),
            art_out: Live::new(0.0),
        }
    }
}

/// The bubble's nearest cell (its index and pixels), its time and its chapter.
pub(crate) type Bubble<'a> = (Option<(u32, &'a Pixels)>, Duration, Option<&'a Chapter>);

/// What the built view shows that the state can move: a change commits.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Shown {
    kind: MediaKind,
    elapsed: u64,
    target: bool,
    value: u64,
    total: Option<u64>,
    playback: PlaybackState,
    seekable: bool,
    stand_in: bool,
    poster: bool,
    ambient: bool,
    cover: Option<u32>,
    bubble: Option<(Option<u32>, u64, Option<usize>)>,
    chapters: u64,
    levels: u64,
    bars: usize,
    spectrum: usize,
    plan: Plan,
    volume: (u32, bool),
    art: Option<u64>,
    art_fade: Option<Option<u64>>,
}

pub struct MediaState {
    clip: Clip,
    pub viewport: ViewportState,
    labels: Labels,
    keys: MediaKeys,

    position: Duration,
    duration: Option<Duration>,
    playback: PlaybackState,
    seekable: bool,
    pending_seek: Option<(Duration, Option<f64>)>,

    volume: f32,
    muted: bool,
    /// The volume and mute a volume drag started from, to put back if it's cancelled.
    volume_drag: Option<(f32, bool)>,

    error: Option<MediaError>,
    chapters: Vec<Chapter>,
    chapters_gen: u64,
    pub(crate) levels: Levels,
    levels_shown: u64,
    grow_at: f64,
    storyboard: Option<Storyboard>,
    details: Details,
    poster: Option<Pixels>,
    aspect: Option<f32>,
    frame: Option<[u32; 2]>,
    ambient: AmbientGlow,
    art: Option<Art>,
    art_fade: Option<ArtFade>,
    /// The peeking vinyl disc's horizontal offset behind the album cover, as a share of side.
    disc_offset: f32,
    tags: AudioTags,
    pub(crate) spectrum: Spectrum,

    hover: Option<f32>,
    drag: Option<f32>,
    timeline_w: Cell<f32>,
    bars: Cell<usize>,
    frame_box: Cell<[f32; 2]>,
    section_box: Option<[f32; 2]>,
    lower_height: f32,
    lower_laid_out: bool,
    decode_scale: f32,
    bubble_w: Cell<f32>,
    plan: Cell<Plan>,

    pub(crate) live: Lives,

    stand_in: StandIn,
    asked_storyboard: bool,
    decode_loaded: Option<[u32; 2]>,
    last_tick: Option<f64>,
    wheel: f32,

    outbox: Vec<MediaIntent>,
    built: RefCell<Option<Shown>>,
    pub(crate) motion: Cell<bool>,
    pub(crate) glow: Cell<bool>,
    pub(crate) bar_pitch: Cell<f32>,
    pub(crate) wave_h: Cell<f32>,
    pub(crate) slot_pad: Cell<f32>,
    pub(crate) slot_gap: Cell<f32>,
    pub(crate) slot_inset: Cell<f32>,
}

impl Default for MediaState {
    fn default() -> Self {
        MediaState::new(Clip::default())
    }
}

fn viewport_mode(kind: MediaKind) -> Mode {
    match kind {
        MediaKind::Video | MediaKind::Animation | MediaKind::Plain => {
            Mode::FitMax(crate::viewers::layout::MAX_UPSCALE)
        }
        MediaKind::Audio => Mode::Fit,
    }
}

impl MediaState {
    /// A player for `clip`, at its start, paused, at full volume.
    pub fn new(clip: Clip) -> MediaState {
        let mode = viewport_mode(clip.kind);
        MediaState {
            clip,
            viewport: ViewportState::new(mode),
            labels: Labels::default(),
            keys: MediaKeys::default_map(),
            position: Duration::ZERO,
            duration: None,
            playback: PlaybackState::Loading,
            seekable: false,
            pending_seek: None,
            volume: 1.0,
            muted: false,
            volume_drag: None,
            error: None,
            chapters: Vec::new(),
            chapters_gen: 0,
            levels: Levels::default(),
            levels_shown: 0,
            grow_at: f64::NEG_INFINITY,
            storyboard: None,
            details: Details::Loading,
            poster: None,
            aspect: None,
            frame: None,
            ambient: AmbientGlow::new(),
            art: None,
            art_fade: None,
            disc_offset: DISC_TUCKED,
            tags: AudioTags::default(),
            spectrum: Spectrum::default(),
            hover: None,
            drag: None,
            timeline_w: Cell::new(0.0),
            bars: Cell::new(0),
            frame_box: Cell::new([0.0, 0.0]),
            section_box: None,
            lower_height: 0.0,
            lower_laid_out: false,
            decode_scale: 1.0,
            bubble_w: Cell::new(0.0),
            plan: Cell::new(Plan::default()),
            live: Lives::default(),
            stand_in: StandIn::Shown,
            asked_storyboard: false,
            decode_loaded: None,
            last_tick: None,
            wheel: 0.0,
            outbox: Vec::new(),
            built: RefCell::new(None),
            motion: Cell::new(true),
            glow: Cell::new(true),
            bar_pitch: Cell::new(3.0),
            wave_h: Cell::new(40.0),
            slot_pad: Cell::new(0.0),
            slot_gap: Cell::new(0.0),
            slot_inset: Cell::new(0.0),
        }
    }

    // What the host sets.

    pub fn set_clip(&mut self, clip: Clip) {
        self.clip = clip;
        self.position = Duration::ZERO;
        self.duration = None;
        self.playback = PlaybackState::Loading;
        self.seekable = false;
        self.pending_seek = None;
        self.error = None;
        if !self.chapters.is_empty() {
            self.chapters.clear();
            self.chapters_gen = self.chapters_gen.wrapping_add(1);
        }
        self.levels.clear();
        self.storyboard = None;
        self.details = Details::Loading;
        self.poster = None;
        self.aspect = None;
        self.frame = None;
        self.ambient.clear();
        if self.clip.kind != MediaKind::Audio {
            self.art = None;
            self.clear_art_fade();
            self.disc_offset = DISC_TUCKED;
        }
        self.viewport
            .set_default_mode(viewport_mode(self.clip.kind));
        self.viewport.set_content(None);
        self.tags = AudioTags::default();
        self.hover = None;
        self.drag = None;
        self.stand_in = StandIn::Shown;
        self.live.stand_in.set(1.0);
        self.live.ambient.set(0.0);
        self.asked_storyboard = false;
        self.decode_loaded = None;
        self.wheel = 0.0;
        self.place();
    }

    /// Updates the listing facts (position, previous and next) without resetting playback.
    pub fn set_listing(
        &mut self,
        position: Option<crate::viewers::layout::Position>,
        has_previous: bool,
        has_next: bool,
    ) {
        self.clip.position = position;
        self.clip.has_previous = has_previous;
        self.clip.has_next = has_next;
    }

    /// Switches an audio-classified clip to the video layout without resetting playback.
    pub fn promote_to_video(&mut self) {
        if self.clip.kind != MediaKind::Audio {
            return;
        }
        self.clip.kind = MediaKind::Video;
        self.art = None;
        self.clear_art_fade();
        self.disc_offset = DISC_TUCKED;
        self.tags = AudioTags::default();
        self.spectrum = Spectrum::default();
        self.plan.set(Plan::default());
        self.details = Details::Loading;
        self.stand_in = StandIn::Shown;
        self.live.stand_in.set(1.0);
        self.asked_storyboard = false;
        self.decode_loaded = None;
        self.viewport
            .set_default_mode(viewport_mode(MediaKind::Video));
        self.place();
    }

    pub fn clip(&self) -> &Clip {
        &self.clip
    }

    /// The saved volume and mute, as the host's preference holds them.
    pub fn set_volume(&mut self, volume: f32, muted: bool) {
        self.volume = volume.clamp(0.0, 1.0);
        self.muted = muted;
    }

    pub fn volume(&self) -> f32 {
        self.volume
    }

    pub fn muted(&self) -> bool {
        self.muted
    }

    pub fn set_error(&mut self, error: Option<MediaError>) {
        if error.is_some() {
            self.clear_ambient();
            self.poster = None;
        }
        self.error = error;
    }

    pub fn error(&self) -> Option<&MediaError> {
        self.error.as_ref()
    }

    pub fn set_chapters(&mut self, mut chapters: Vec<Chapter>) {
        chapters.sort_by_key(|c| c.start);
        if self.chapters == chapters {
            return;
        }
        self.chapters = chapters;
        self.chapters_gen = self.chapters_gen.wrapping_add(1);
    }

    pub fn chapters(&self) -> &[Chapter] {
        &self.chapters
    }

    pub fn set_levels(&mut self, buckets: usize, start: usize, levels: &[f32]) {
        self.levels.set(buckets, start, levels);
    }

    pub fn settle_levels(&mut self) {
        self.levels.step(0.0, false);
        self.levels_shown = self.levels.generation();
    }

    /// The levels lower to the plain line.
    pub fn clear_levels(&mut self) {
        self.levels.clear();
    }

    pub fn levels(&self) -> &Levels {
        &self.levels
    }

    pub fn set_storyboard(&mut self, board: Option<Storyboard>) {
        self.storyboard = board;
    }

    /// The board, to hand cells over as they land.
    pub fn storyboard_mut(&mut self) -> Option<&mut Storyboard> {
        self.storyboard.as_mut()
    }

    pub fn storyboard(&self) -> Option<&Storyboard> {
        self.storyboard.as_ref()
    }

    pub fn set_details(&mut self, details: Details) {
        self.details = details;
    }

    pub fn details(&self) -> &Details {
        &self.details
    }

    pub fn set_poster(&mut self, poster: Option<Pixels>, aspect: Option<f32>) {
        self.poster = poster;
        self.aspect = aspect;
    }

    pub fn set_frame(&mut self, size: Option<[u32; 2]>) {
        if size.is_none() {
            self.clear_ambient();
        }
        if self.frame == size {
            return;
        }
        self.frame = size;
        self.viewport
            .set_content(size.map(|[w, h]| [w as f32, h as f32]));
        if let Some(s) = size {
            self.aspect = Some(s[0] as f32 / s[1].max(1) as f32);
        }
    }

    pub fn has_frame(&self) -> bool {
        self.frame.is_some()
    }

    pub fn feed_ambient(&mut self, pixels: &[u8], size: [u32; 2], now: f64) -> bool {
        if self.clip.kind != MediaKind::Video {
            return false;
        }
        let Some(grid) = EdgeGrid::sample(pixels, size[0], size[1]) else {
            return false;
        };
        let updated = self.ambient.update(&grid, now);
        if updated && (self.stand_in == StandIn::Gone || !self.motion.get()) {
            self.live.ambient.set(ambient::OPACITY);
        }
        updated
    }

    /// Clears the ambient glow (for file switches, errors, or preview close).
    pub fn clear_ambient(&mut self) {
        self.ambient.clear();
        self.live.ambient.set(0.0);
    }

    pub fn ambient(&self) -> &AmbientGlow {
        &self.ambient
    }

    /// Whether the ambient glow layer should be mounted behind the video frame.
    pub fn ambient_shown(&self) -> bool {
        self.clip.kind == MediaKind::Video
            && self.has_frame()
            && self.ambient.is_lit()
            && self.glow.get()
            && self.motion.get()
    }

    pub fn set_art(&mut self, art: Option<Art>) {
        if art.is_none() {
            self.disc_offset = DISC_TUCKED;
        }
        let same = match (&self.art, &art) {
            (Some(cur), Some(next)) => cur.id == next.id,
            (None, None) => true,
            _ => false,
        };
        if same {
            self.art = art;
            self.place();
            return;
        }
        let previous = std::mem::replace(&mut self.art, art);
        if self.clip.kind == MediaKind::Audio && self.motion.get() {
            self.art_fade = Some(ArtFade {
                previous,
                since: None,
                progress: 0.0,
            });
            self.sync_art_opacity();
        } else {
            self.clear_art_fade();
        }
        self.place();
    }

    /// Seeds initial album artwork without starting a crossfade (used when carrying art across audio tracks).
    pub fn seed_art(&mut self, art: Option<Art>) {
        if art.is_none() {
            self.disc_offset = DISC_TUCKED;
        }
        self.art = art;
        self.clear_art_fade();
        self.place();
    }

    /// Updates whether motion animations are enabled before the next view build.
    pub fn set_motion(&mut self, animations: bool) {
        self.motion.set(animations);
        if !animations {
            self.clear_art_fade();
        }
    }

    pub fn art(&self) -> Option<&Art> {
        self.art.as_ref()
    }

    /// The outgoing cover retained during an active album-art crossfade, if any.
    pub fn outgoing_art(&self) -> Option<&Art> {
        self.motion
            .get()
            .then(|| self.art_fade.as_ref().and_then(|f| f.previous.as_ref()))
            .flatten()
    }

    /// Whether an album-art crossfade is currently active.
    pub fn art_fading(&self) -> bool {
        self.motion.get() && self.art_fade.is_some()
    }

    /// Current album-art crossfade progress in `0.0..=1.0` (`1.0` when idle).
    pub fn art_fade_progress(&self) -> f32 {
        if !self.motion.get() {
            return 1.0;
        }
        self.art_fade.as_ref().map_or(1.0, |f| f.progress)
    }

    /// The peeking vinyl disc's current offset behind the album cover, as a fraction of cover side.
    pub fn disc_offset(&self) -> f32 {
        self.disc_offset
    }

    pub fn set_tags(&mut self, tags: AudioTags) {
        self.tags = tags;
    }

    pub fn tags(&self) -> &AudioTags {
        &self.tags
    }

    /// Band levels heard since the last tick, for the spectrum.
    pub fn feed_bands(&mut self, bands: &[f32]) {
        self.spectrum.feed(bands);
    }

    pub fn spectrum(&self) -> &Spectrum {
        &self.spectrum
    }

    pub fn set_keys(&mut self, keys: MediaKeys) {
        self.keys = keys;
    }

    pub fn keys(&self) -> &MediaKeys {
        &self.keys
    }

    pub fn set_labels(&mut self, labels: Labels) {
        self.labels = labels;
    }

    pub fn labels(&self) -> &Labels {
        &self.labels
    }

    pub fn decode_size(&mut self) -> Option<[u32; 2]> {
        let (frame, scale) = self.decode_frame()?;
        let wanted = time::decode_request(frame, scale);
        self.decode_loaded = Some(wanted);
        Some(wanted)
    }

    fn decode_frame(&self) -> Option<([f32; 2], f32)> {
        let uncapped = self
            .section_box
            .filter(|_| self.lower_laid_out)
            .and_then(|section| {
                let aspect = self.aspect.unwrap_or(16.0 / 9.0);
                layout::uncapped_content_slot(
                    section,
                    self.lower_height,
                    self.slot_inset.get(),
                    aspect,
                    self.slot_pad.get(),
                    self.slot_gap.get(),
                )
                .map(|slot| (slot, self.decode_scale))
            });
        uncapped.or_else(|| {
            self.viewport
                .frame()
                .map(|frame| (frame, self.viewport.scale()))
        })
    }

    // What the clock says.

    pub fn position(&self) -> Duration {
        self.position
    }

    pub fn duration(&self) -> Option<Duration> {
        self.duration
    }

    pub fn playback(&self) -> PlaybackState {
        self.playback
    }

    pub fn playing(&self) -> bool {
        self.playback == PlaybackState::Playing
    }

    /// Whether a seek can run now.
    pub fn seekable(&self) -> bool {
        self.seekable && self.duration.is_some_and(|d| !d.is_zero())
    }

    /// The time under the pointer (or the drag), if any.
    pub fn pointer_time(&self) -> Option<Duration> {
        let f = self.drag.or(self.hover)?;
        let d = self.duration?;
        Some(d.mul_f64(f64::from(f)))
    }

    pub fn tick(&mut self, clock: &dyn PlaybackClock, now: f64, tx: &mut Tx) -> bool {
        let elapsed = self.last_tick.map_or(1.0 / 60.0, |t| (now - t).max(0.0)) as f32;
        self.last_tick = Some(now);
        self.read(clock, now);
        let motion = self.motion.get();

        if self.frame.is_some() {
            if self.stand_in == StandIn::Shown {
                self.stand_in = if motion {
                    StandIn::Fading(now)
                } else {
                    self.poster = None;
                    StandIn::Gone
                };
                if self.clip.kind == MediaKind::Video && !self.asked_storyboard {
                    self.asked_storyboard = true;
                    self.outbox.push(MediaIntent::StoryboardWanted);
                }
            }
            if let StandIn::Fading(since) = self.stand_in {
                let t = (now - since) / STAND_IN_FADE;
                if t >= 1.0 || !motion {
                    self.stand_in = StandIn::Gone;
                    self.poster = None;
                }
                self.live.stand_in.set((1.0 - t).clamp(0.0, 1.0) as f32);
            }
        }
        self.sync_ambient_opacity(now);

        self.levels.step(elapsed, motion);
        let generation = self.levels.generation();
        if generation != self.levels_shown
            && (now - self.grow_at >= GROW_INTERVAL || !self.levels.moving())
        {
            self.levels_shown = generation;
            self.grow_at = now;
        }

        let spectrum = self.clip.kind == MediaKind::Audio && self.spectrum.tick(elapsed);
        let disc_moving = self.step_disc(elapsed, motion);
        let art_fading = self.step_art_fade(now, motion);
        self.check_decode();
        self.place();

        let fading = matches!(self.stand_in, StandIn::Fading(_));
        if self.playing() || spectrum || self.levels.moving() || fading || disc_moving || art_fading
        {
            tx.wake_after(FRAME);
        }
        self.stale()
    }

    fn sync_ambient_opacity(&self, now: f64) {
        if !self.ambient.is_lit() {
            self.live.ambient.set(0.0);
            return;
        }
        let opacity = match self.stand_in {
            StandIn::Gone => ambient::OPACITY,
            StandIn::Shown => {
                if self.motion.get() {
                    0.0
                } else {
                    ambient::OPACITY
                }
            }
            StandIn::Fading(since) => {
                let t = ((now - since) / STAND_IN_FADE).clamp(0.0, 1.0) as f32;
                ambient::OPACITY * t
            }
        };
        self.live.ambient.set(opacity);
    }

    /// Advances the peeking vinyl disc offset behind the album sleeve. True while still moving.
    fn step_disc(&mut self, elapsed: f32, motion: bool) -> bool {
        if self.clip.kind != MediaKind::Audio || self.art.is_none() {
            self.disc_offset = DISC_TUCKED;
            return false;
        }
        let target = if self.playing() {
            DISC_SLID_OUT
        } else {
            DISC_TUCKED
        };
        if !motion {
            self.disc_offset = target;
            return false;
        }
        if (self.disc_offset - target).abs() == 0.0 {
            return false;
        }
        let rate = if target > self.disc_offset {
            DISC_SLIDE_RATE
        } else {
            DISC_TUCK_RATE
        };
        let dt = elapsed.clamp(0.0, 0.1);
        let moved = self.disc_offset + (target - self.disc_offset) * (1.0 - (-rate * dt).exp());
        let side = self.plan.get().art.unwrap_or(160.0).max(1.0);
        self.disc_offset = if (target - moved).abs() * side < 0.5 {
            target
        } else {
            moved
        };
        (self.disc_offset - target).abs() > 0.0
    }

    /// Advances an active album-art crossfade across `ART_FADE_SECONDS`. True while still fading.
    fn step_art_fade(&mut self, now: f64, motion: bool) -> bool {
        let Some(fade) = &mut self.art_fade else {
            return false;
        };
        if self.clip.kind != MediaKind::Audio || !motion {
            self.clear_art_fade();
            return false;
        }
        let since = *fade.since.get_or_insert(now);
        let progress = ((now - since) / ART_FADE_SECONDS).clamp(0.0, 1.0) as f32;
        if progress >= 1.0 {
            self.clear_art_fade();
            return false;
        }
        fade.progress = progress;
        self.sync_art_opacity();
        true
    }

    fn sync_art_opacity(&self) {
        let Some(fade) = &self.art_fade else {
            self.live.art_in.set(1.0);
            self.live.art_out.set(0.0);
            return;
        };
        if self.art.is_some() {
            // Keep the outgoing cover opaque beneath the incoming one to avoid a brightness dip.
            self.live.art_in.set(fade.progress);
            self.live.art_out.set(1.0);
        } else {
            self.live.art_in.set(1.0);
            self.live.art_out.set(1.0 - fade.progress);
        }
    }

    fn clear_art_fade(&mut self) {
        self.art_fade = None;
        self.live.art_in.set(1.0);
        self.live.art_out.set(0.0);
    }

    fn read(&mut self, clock: &dyn PlaybackClock, now: f64) {
        let position = clock.position();
        self.duration = clock.duration();
        self.playback = clock.state();
        self.seekable = clock.seekable();
        self.position = match &mut self.pending_seek {
            Some((target, since)) => {
                let since = *since.get_or_insert(now);
                let reached = position >= *target && position - *target <= SEEK_REACHED;
                if reached || now - since > SEEK_GIVE_UP {
                    self.pending_seek = None;
                    position
                } else {
                    *target
                }
            }
            None => position,
        };
    }

    fn check_decode(&mut self) {
        if self.clip.kind == MediaKind::Audio {
            return;
        }
        let (Some(decoded), Some((frame, scale))) = (self.frame, self.decode_frame()) else {
            return;
        };
        let wanted = time::decode_request(frame, scale);
        let loaded = *self.decode_loaded.get_or_insert(decoded);
        if time::needs_restart(decoded, loaded, wanted) {
            self.decode_loaded = Some(wanted);
            self.outbox.push(MediaIntent::DecodeSize(wanted));
        }
    }

    pub(crate) fn outbox_is_empty(&self) -> bool {
        self.outbox.is_empty()
    }

    /// What the player asked since the last drain, oldest first.
    pub fn drain_intents(&mut self) -> Vec<MediaIntent> {
        std::mem::take(&mut self.outbox)
    }

    // Commands.

    pub fn command(&mut self, command: MediaCommand) -> bool {
        match command {
            MediaCommand::PlayPause => self.toggle(),
            MediaCommand::Seek(seek) => self.seek_by(seek),
            MediaCommand::VolumeUp => self.step_volume(1.0),
            MediaCommand::VolumeDown => self.step_volume(-1.0),
            MediaCommand::Mute => self.toggle_mute(),
            MediaCommand::Previous => self.step(-1),
            MediaCommand::Next => self.step(1),
            MediaCommand::HandOff => return self.hand_off(),
        }
        true
    }

    /// Play, or pause. Off while an error shows.
    pub fn toggle(&mut self) {
        if self.error.is_some() {
            return;
        }
        let intent = if self.playing() {
            MediaIntent::Pause
        } else {
            MediaIntent::Play
        };
        self.outbox.push(intent);
    }

    pub fn seek_by(&mut self, seek: Seek) {
        let Some(d) = self.duration else { return };
        let to = match seek {
            Seek::Back(by) => self.position.saturating_sub(by),
            Seek::Forward(by) => self.position + by,
            Seek::Start => Duration::ZERO,
            Seek::End => time::last_frame(d),
        };
        self.seek_to(to);
    }

    /// A seek to `to`, clamped. The timeline shows the target at once.
    pub fn seek_to(&mut self, to: Duration) {
        if !self.seekable() {
            return;
        }
        let d = self.duration.unwrap_or_default();
        let to = to.min(time::last_frame(d));
        self.position = to;
        self.pending_seek = Some((to, None));
        self.outbox.push(MediaIntent::Seek(to));
        self.place();
    }

    /// The volume `steps` grid steps on (0.1 each), from 0 while muted; reaching 0 mutes.
    pub fn step_volume(&mut self, steps: f32) {
        let from = if self.muted { 0.0 } else { self.volume };
        self.set_user_volume(time::snapped_volume(from + steps * VOLUME_STEP));
    }

    pub fn set_user_volume(&mut self, volume: f32) {
        let volume = volume.clamp(0.0, 1.0);
        self.muted = volume == 0.0;
        if !self.muted || self.volume == 0.0 {
            self.volume = volume;
        }
        self.outbox.push(MediaIntent::SetVolume {
            volume: self.volume,
            muted: self.muted,
        });
    }

    /// A volume drag moved to `volume`: the first move keeps where it started from.
    pub(crate) fn drag_volume(&mut self, volume: f32) {
        self.volume_drag.get_or_insert((self.volume, self.muted));
        self.set_user_volume(volume);
    }

    pub(crate) fn end_volume_drag(&mut self, cancelled: bool) {
        if let Some((volume, muted)) = self.volume_drag.take()
            && cancelled
        {
            self.volume = volume;
            self.muted = muted;
            self.outbox.push(MediaIntent::SetVolume { volume, muted });
        }
    }

    pub fn toggle_mute(&mut self) {
        self.muted = !self.muted;
        self.outbox.push(MediaIntent::SetVolume {
            volume: self.volume,
            muted: self.muted,
        });
    }

    fn step(&mut self, by: i8) {
        let enabled = if by < 0 {
            self.clip.has_previous
        } else {
            self.clip.has_next
        };
        if enabled {
            self.outbox.push(MediaIntent::Step(by));
        }
    }

    pub fn hand_off(&mut self) -> bool {
        if self.clip.kind != MediaKind::Video {
            return false;
        }
        if self.playing() {
            self.outbox.push(MediaIntent::Pause);
        }
        self.outbox.push(MediaIntent::HandOff {
            at: time::hand_off_at(self.position, self.duration),
        });
        true
    }

    // The pointer.

    pub fn hover_at(&mut self, x: Option<f32>) -> bool {
        let f = x.map(|x| self.fraction(x));
        if self.hover == f {
            return false;
        }
        self.hover = f;
        self.place();
        self.stale()
    }

    pub fn drag_at(&mut self, x: Option<f32>, seek: bool) -> bool {
        match x {
            Some(x) if self.seekable() => {
                self.drag = Some(self.fraction(x));
            }
            Some(_) => return false,
            None => {
                if let (Some(f), true) = (self.drag.take(), seek)
                    && let Some(d) = self.duration
                {
                    self.seek_to(d.mul_f64(f64::from(f)));
                }
            }
        }
        self.place();
        self.stale()
    }

    pub fn preset_hover(&mut self, fraction: f32) {
        self.hover = Some(fraction.clamp(0.0, 1.0));
        self.place();
    }

    pub fn dragging(&self) -> bool {
        self.drag.is_some()
    }

    pub fn wheel(&mut self, dy: f32, precise: bool) -> bool {
        if !self.seekable() {
            return false;
        }
        let steps = if precise {
            self.wheel += dy / 40.0;
            std::mem::take(&mut self.wheel)
        } else {
            dy.signum()
        };
        let by = time::SEEK_STEP.mul_f32(steps.abs());
        if by < time::tick() {
            self.wheel = steps;
            return false;
        }
        let seek = if steps > 0.0 {
            Seek::Forward(by)
        } else {
            Seek::Back(by)
        };
        self.seek_by(seek);
        true
    }

    fn fraction(&self, x: f32) -> f32 {
        let w = self.timeline_w.get();
        if w <= 0.0 {
            0.0
        } else {
            (x / w).clamp(0.0, 1.0)
        }
    }

    pub(crate) fn set_timeline_width(&self, w: f32) {
        self.timeline_w.set(w);
        let pitch = self.bar_pitch.get().max(1.0);
        let bars = (((w + 1.0) / pitch).floor().max(1.0)) as usize;
        self.bars.set(bars);
        self.place();
    }

    pub(crate) fn timeline_width(&self) -> f32 {
        self.timeline_w.get()
    }

    pub(crate) fn bars(&self) -> usize {
        self.bars.get()
    }

    /// The frame's laid-out size, for the bubble.
    pub(crate) fn set_frame_box(&self, size: [f32; 2]) {
        self.frame_box.set(size);
        self.place();
    }

    /// Records the section or lower-controls layout box for uncapped decode sizing.
    /// Returns true if this triggered a pending `DecodeSize` intent.
    pub(crate) fn set_slot_part(&mut self, part: SlotPart, size: [f32; 2], scale: f32) -> bool {
        if scale.is_finite() && scale > 0.0 {
            self.decode_scale = scale;
        }
        match part {
            SlotPart::Section if size[0] > 0.0 && size[1] > 0.0 => {
                self.section_box = Some(size);
            }
            SlotPart::Lower => {
                self.lower_height = size[1].max(0.0);
                self.lower_laid_out = true;
            }
            SlotPart::Section => {}
        }
        let before = self.outbox.len();
        if self.lower_laid_out {
            self.check_decode();
        }
        self.outbox.len() > before
    }

    pub(crate) fn set_bubble_width(&self, w: f32) {
        self.bubble_w.set(w);
    }

    /// The audio layout for the element's latest size, kept for hysteresis and the disc offset.
    pub(crate) fn audio_plan(&self, size: Option<[f32; 2]>, fixed: f32, gap: f32) -> Plan {
        let previous = self.plan.get();
        let Some([width, height]) = size else {
            return previous;
        };
        let next = plan_audio(width, height, fixed, gap, previous.wide);
        if next != previous {
            self.plan.set(next);
            self.place();
        }
        next
    }

    /// Writes the live values from the state.
    pub(crate) fn place(&self) {
        let w = self.timeline_w.get();
        let played = self.drag.unwrap_or_else(|| self.played_fraction());
        let px = played * w;
        let h = self.wave_h.get();
        self.live.played.set([0.0, 0.0, px, h]);
        let pointer = self.drag.or(self.hover);
        let hx = pointer.map(|f| f * w);
        self.live.hovered.set([0.0, 0.0, hx.unwrap_or(0.0), h]);
        let head = px.clamp(1.0, (w - 1.0).max(1.0));
        self.live.head.set([head - 1.0, 0.0]);
        match hx {
            Some(x) if (x - head).abs() > 2.0 => {
                self.live
                    .pointer
                    .set([x.clamp(0.0, (w - 1.0).max(0.0)), 0.0]);
                self.live.pointer_shown.set(1.0);
            }
            _ => {
                self.live.pointer_shown.set(0.0);
            }
        }
        if let Some(f) = pointer {
            let bw = self.bubble_w.get();
            let along = (f * w - bw / 2.0).clamp(0.0, (w - bw).max(0.0));
            // The bubble is laid out from the frame, which is centred over the timeline and
            // narrower than it when the pane's height caps the picture.
            let x = along + (self.frame_box.get()[0] - w) / 2.0;
            self.live.bubble.set([x, 0.0]);
        }
        let side = self.plan.get().art.unwrap_or(0.0);
        self.live.disc.set([self.disc_offset * side, 0.0]);
    }

    fn played_fraction(&self) -> f32 {
        match self.duration {
            Some(d) if !d.is_zero() => {
                (self.position.as_secs_f64() / d.as_secs_f64()).clamp(0.0, 1.0) as f32
            }
            _ => 0.0,
        }
    }

    // What the view reads.

    pub fn poster(&self) -> Option<&Pixels> {
        self.poster.as_ref()
    }

    pub fn aspect(&self) -> Option<f32> {
        self.aspect
    }

    pub fn stand_in_shown(&self) -> bool {
        self.stand_in != StandIn::Gone
    }

    /// The storyboard cell that covers the frame while a seek runs.
    pub(crate) fn cover(&self) -> Option<(u32, &Pixels)> {
        if self.playback != PlaybackState::Seeking || self.frame.is_none() {
            return None;
        }
        self.storyboard.as_ref()?.nearest(self.position)
    }

    /// The bubble's cell, time and chapter, while the pointer is over the timeline.
    pub(crate) fn bubble(&self) -> Option<Bubble<'_>> {
        if self.clip.kind != MediaKind::Video {
            return None;
        }
        let t = self.pointer_time()?;
        let cell = self.storyboard.as_ref().and_then(|b| b.nearest(t));
        Some((cell, t, self.chapter_at(t)))
    }

    /// The chapter `t` falls in.
    pub fn chapter_at(&self, t: Duration) -> Option<&Chapter> {
        self.chapters.iter().rev().find(|c| c.start <= t)
    }

    /// The elapsed label's time: the pointer's while it is over the timeline.
    pub(crate) fn shown_time(&self) -> Duration {
        self.pointer_time().unwrap_or(self.position)
    }

    /// The timeline's spoken value: "1:05 of 3:20".
    pub(crate) fn value_text(&self) -> String {
        let total = self
            .duration
            .map_or_else(|| self.labels.unknown_total.clone(), time::clock);
        self.labels
            .value
            .replace("{elapsed}", &time::clock(self.position))
            .replace("{duration}", &total)
    }

    fn shown(&self) -> Shown {
        Shown {
            kind: self.clip.kind,
            elapsed: self.shown_time().as_secs(),
            target: self.pointer_time().is_some(),
            value: self.position.as_secs(),
            total: self.duration.map(|d| d.as_secs()),
            playback: self.playback,
            seekable: self.seekable(),
            stand_in: self.stand_in_shown(),
            poster: self.poster.is_some(),
            ambient: self.ambient_shown(),
            cover: self.cover().map(|(i, _)| i),
            bubble: self.bubble().map(|(c, t, ch)| {
                (
                    c.map(|(i, _)| i),
                    t.as_secs(),
                    ch.map(|c| c.start.as_millis() as usize),
                )
            }),
            chapters: self.chapters_gen,
            levels: self.levels_shown,
            bars: self.bars(),
            spectrum: self.spectrum.count(),
            plan: self.plan.get(),
            volume: ((self.volume * 1000.0).round() as u32, self.muted),
            art: self.art.as_ref().map(|a| a.id),
            art_fade: self.art_fading().then(|| {
                self.art_fade
                    .as_ref()
                    .and_then(|f| f.previous.as_ref().map(|a| a.id))
            }),
        }
    }

    /// The view built what the state shows now: `MediaPlayer::build` calls it.
    pub(crate) fn note_built(&self) {
        *self.built.borrow_mut() = Some(self.shown());
    }

    /// What the view shows is behind the state.
    pub(crate) fn stale(&self) -> bool {
        self.built.borrow().as_ref() != Some(&self.shown())
    }

    /// Commits only when what the view shows changed; else says `live_only`.
    pub(crate) fn finish(&self, tx: &mut Tx) {
        if !self.stale() {
            tx.live_only();
        }
    }
}
