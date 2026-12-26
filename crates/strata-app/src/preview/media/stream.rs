// SPDX-License-Identifier: MIT

use std::{
    cell::{Cell, RefCell},
    collections::VecDeque,
    rc::{Rc, Weak},
    time::Duration,
};

use rune::{
    AudioEvent, AudioOutput, AudioOutputError, AudioOutputSpec, AudioOutputState, AudioPushError,
    SampleFormat, Tx,
};
use strata_components::media_player::{PlaybackClock, PlaybackState};
use strata_fs::services::{MediaPreviewSize, SandboxedMedia};
use strata_preview::{
    media::{self, Frame, Header, Packet},
    sandbox::media::{Event, Session, is_busy_error},
};

use super::{
    ease_in::{self, EaseIn},
    history::PcmHistory,
    positions,
};
use crate::{App, slots::Later};

pub(super) const PRESENTATION_QUEUE: usize = 3;
/// Interleaved stereo PCM emitted by the sandboxed decoder (48 kHz S16LE).
const AUDIO_CHANNELS: u16 = 2;
/// Lookahead buffered in the PCM sink: covers the first record's lead plus presentation slack.
const AUDIO_LOOKAHEAD: Duration =
    Duration::from_micros((media::AUDIO_LEAD_TICKS as u64 + 12) * 1_000_000 / media::FPS as u64);
/// Sample-boundary tolerance when checking end-of-stream against the audio clock.
const AUDIO_END_TOLERANCE_US: u64 = 1_000_000_u64.div_ceil(media::SAMPLE_RATE) + 1;
const START_DWELL: f64 = 0.05;
const START_RETRY: f64 = 0.25;
/// Coalesces rapid key-repeat seeks before spawning a decoder; a lone seek starts at once.
const SEEK_DWELL: f64 = 0.06;
/// Coalesces slower repeated seeks that arrive shortly after a seek decoder starts.
const SEEK_DELAY: f64 = 0.2;
/// Retry interval while all sandboxed media worker slots are busy.
const BUSY_RETRY: f64 = 0.25;
const PAUSED_IDLE: f64 = 30.0;
/// How long a resize settles before the decoder restarts at the new size (`RESIZE_DELAY`).
const RESIZE_DELAY: f64 = 0.25;
/// Maximum consecutive mid-play stall or decoder-failure restarts before failing fatally.
const MAX_STALL_RECOVERIES: u8 = 3;
/// How long an active audio clock may stay frozen before triggering stall recovery.
const AUDIO_STUCK_TIMEOUT: f64 = 3.0;
/// How long an actively playing stream may make no forward progress before triggering recovery.
const PROGRESS_TIMEOUT: f64 = media::FRAME_TIMEOUT.as_secs_f64();
/// How often the pump drains the worker's events.
const PUMP_INTERVAL: Duration = Duration::from_millis(8);
/// How often a waiting player polls while a cancelled worker finishes.
const WAITING: Duration = Duration::from_millis(16);

/// What a pump hands the app: the events of one session, in order.
pub(super) type Received = Vec<Event>;

pub(super) struct Pump {
    session: Session,
    /// Frames the app can take before the worker must wait.
    room: Cell<usize>,
    timer: RefCell<Option<glib::SourceId>>,
}

impl Pump {
    fn cancel(&self) {
        self.session.cancel();
        if let Some(timer) = self.timer.borrow_mut().take() {
            timer.remove();
        }
    }

    fn finished(&self) -> bool {
        self.session.finished()
    }
}

impl Drop for Pump {
    fn drop(&mut self) {
        self.cancel();
    }
}

#[derive(Clone)]
pub(super) struct Inlet {
    pub(super) later: Later<App>,
    pub(super) viewer: u64,
    /// Hands over the events of the session for the viewer: `(viewer, session)`.
    pub(super) deliver: fn(&mut App, (u64, u64), Received, &mut Tx) -> bool,
}

/// What starts a decoder session at a tick.
#[cfg(test)]
type Start = fn(SandboxedMedia, u32) -> Result<Session, String>;

#[cfg(test)]
thread_local! {
    /// What starts a decoder in tests: a fixture stream in the sandbox's place.
    pub(in crate::preview) static START: Cell<Option<Start>> = const { Cell::new(None) };
    /// Optional fixed `heard_duration` (microseconds) for deterministic audio-clock tests.
    pub(super) static AUDIO_HEARD_US: Cell<Option<u64>> = const { Cell::new(None) };
}

fn start_session(source: SandboxedMedia, tick: u32) -> Result<Session, String> {
    #[cfg(test)]
    if let Some(start) = START.get() {
        return start(source, tick);
    }
    Session::start(source, tick)
}

impl Pump {
    fn start(
        source: SandboxedMedia,
        tick: u32,
        session: u64,
        inlet: Inlet,
    ) -> Result<Rc<Self>, String> {
        let pump = Rc::new(Self {
            session: start_session(source, tick)?,
            room: Cell::new(PRESENTATION_QUEUE),
            timer: RefCell::new(None),
        });
        let weak = Rc::downgrade(&pump);
        let timer = glib::timeout_add_local(PUMP_INTERVAL, move || drain(&weak, session, &inlet));
        pump.timer.replace(Some(timer));
        Ok(pump)
    }
}

fn drain(pump: &Weak<Pump>, session: u64, inlet: &Inlet) -> glib::ControlFlow {
    let Some(pump) = pump.upgrade() else {
        return glib::ControlFlow::Break;
    };
    let mut events = Vec::new();
    let mut done = false;
    while !done && pump.room.get() > 0 {
        let Some(event) = pump.session.receive() else {
            break;
        };
        match &event {
            Event::Packet(Packet::Frame(_)) => pump.room.set(pump.room.get() - 1),
            Event::Packet(Packet::End(_)) | Event::Failed(_) => done = true,
            Event::Prepared(_) => {}
        }
        events.push(event);
    }
    if !events.is_empty() {
        let (viewer, deliver) = (inlet.viewer, inlet.deliver);
        inlet
            .later
            .then(move |app: &mut App, tx: &mut Tx| deliver(app, (viewer, session), events, tx));
    }
    if done {
        pump.timer.borrow_mut().take();
        glib::ControlFlow::Break
    } else {
        glib::ControlFlow::Continue
    }
}

/// What a frame shown now is: its pixels, in the header's size.
pub(super) struct Shown {
    pub(super) size: [u32; 2],
    pub(super) pixels: Vec<u8>,
}

enum StreamError {
    /// Transient worker-slot refusal; retries and clears once a slot opens or a seek restarts.
    Busy(String),
    Fatal(String),
}

impl StreamError {
    fn message(&self) -> &str {
        match self {
            Self::Busy(message) | Self::Fatal(message) => message,
        }
    }

    fn is_busy(&self) -> bool {
        matches!(self, Self::Busy(_))
    }

    fn is_fatal(&self) -> bool {
        matches!(self, Self::Fatal(_))
    }
}

/// One player's decode, audio output, and playback clock.
pub(super) struct Stream {
    source: SandboxedMedia,
    inlet: Inlet,
    pump: Option<Rc<Pump>>,
    /// Cancelled previous pump waiting for its worker thread to exit and release its slot.
    stopping: Option<Rc<Pump>>,
    /// The current session, so events from one cancelled are dropped.
    session: u64,
    /// A restart waiting to start its session, at this tick, not before this time.
    restart: Option<(u32, f64)>,
    /// When the current start first attempted `Pump::start`, for silent retry backoff.
    starting: Option<f64>,
    /// When a seek last spawned a decoder, to debounce slower repeated seeks.
    last_seek_start: Option<f64>,
    header: Option<Header>,
    frames: VecDeque<Frame>,
    audio: Option<AudioOutput>,
    history: Option<PcmHistory>,
    pending_audio: VecDeque<Vec<u8>>,
    audio_chunks: u32,
    audio_base_us: u64,
    /// Highest `heard_duration` (microseconds) observed in the current audio generation.
    audio_heard_us: u64,
    /// True once the audio sink has advanced past its start or resume position.
    audio_anchored: bool,
    /// When an already-advancing audio clock stopped moving while playing.
    audio_stuck_since: Option<f64>,
    audio_eos_pending: bool,
    /// Frame slots owed back to the pump once the audio sink has room.
    held_room: usize,
    volume: f32,
    muted: bool,
    ease_in: EaseIn,
    first_frame: bool,
    /// Decoded frames received in the current session generation.
    decoded_frames: u32,
    /// A seek runs: no frame from its place yet.
    seeking: bool,
    end: Option<u64>,
    position_us: u64,
    /// Playing without audio: the poll clock and the position it played on from.
    anchor: Option<(f64, u64)>,
    /// When playback last made forward progress, started, resumed, or began recovery.
    last_progress: Option<f64>,
    /// Consecutive mid-play stall/failure restarts since the last healthy forward progress.
    stall_recoveries: u8,
    playing: bool,
    ended: bool,
    paused_at: Option<f64>,
    idle_wake_at: Option<f64>,
    suspended: bool,
    dormant: bool,
    resized_at: Option<f64>,
    looped: bool,
    /// The configured start, a percentage of the duration, until the header takes it.
    start_percent: u32,
    /// A position saved when this file was left partway, until the header takes it.
    restore: Option<u64>,
    start_requested: bool,
    error: Option<StreamError>,
    now: f64,
}

impl Stream {
    pub(super) fn new(source: SandboxedMedia, inlet: Inlet, start_percent: u32, now: f64) -> Self {
        let previewed = positions::recall(&source.path).is_some();
        let restore = positions::resume(&source.path);
        Self {
            source,
            inlet,
            pump: None,
            stopping: None,
            session: 0,
            restart: Some((0, now + START_DWELL)),
            starting: None,
            last_seek_start: None,
            header: None,
            frames: VecDeque::new(),
            audio: None,
            history: None,
            pending_audio: VecDeque::new(),
            audio_chunks: 0,
            audio_base_us: 0,
            audio_heard_us: 0,
            audio_anchored: false,
            audio_stuck_since: None,
            audio_eos_pending: false,
            held_room: 0,
            volume: 1.0,
            muted: false,
            ease_in: EaseIn::default(),
            first_frame: false,
            decoded_frames: 0,
            seeking: false,
            end: None,
            position_us: 0,
            anchor: None,
            last_progress: None,
            stall_recoveries: 0,
            playing: false,
            ended: false,
            paused_at: Some(now),
            idle_wake_at: None,
            suspended: false,
            dormant: false,
            resized_at: None,
            looped: false,
            start_percent: if previewed { 0 } else { start_percent },
            restore,
            start_requested: start_percent > 0,
            error: None,
            now,
        }
    }

    /// Plays from the start again at the end, as a GIF does.
    pub(super) fn set_loop(&mut self, looped: bool) {
        self.looped = looped;
    }

    pub(super) fn retain_played_audio(&mut self) {
        self.history.get_or_insert_with(PcmHistory::default);
    }

    /// Clears audio-only decode and PCM-history state after discovering a real video track.
    pub(super) fn promote_to_video(&mut self) {
        self.source.audio_only = false;
        self.history = None;
    }

    pub(super) fn played_samples(&self, window: &mut [f32]) -> bool {
        if !self.playing || !self.first_frame {
            return false;
        }
        let Some(played) = self.played_frame() else {
            return false;
        };
        self.history
            .as_ref()
            .is_some_and(|history| history.window_ending_at(played, window))
    }

    fn played_frame(&self) -> Option<u64> {
        self.audio.as_ref().map(AudioOutput::heard_frames)
    }

    fn clear_history(&mut self) {
        if let Some(history) = &mut self.history {
            history.clear();
        }
    }

    fn trim_history(&mut self) {
        if let (Some(played), Some(history)) = (self.played_frame(), &mut self.history) {
            history.trim_behind(played);
        }
    }

    fn effective_volume(&self) -> f32 {
        (self.volume * self.ease_in.fade()).clamp(0.0, 1.0)
    }

    fn apply_audio_volume(&self) {
        if let Some(audio) = &self.audio {
            audio.set_volume(self.effective_volume());
        }
    }

    /// Arms a silent autoplay ramp for unmuted playback; settled once the header arrives.
    pub(super) fn arm_ease_in(&mut self, ramp: Duration) {
        if self.muted {
            return;
        }
        self.ease_in.arm(ramp);
        self.apply_audio_volume();
    }

    /// Cancels any active autoplay ramp and snaps audio output immediately to target gain.
    pub(super) fn end_ease_in(&mut self) {
        if self.ease_in.cancel() {
            self.apply_audio_volume();
        }
    }

    fn start_ease_in(&mut self) {
        self.ease_in.start(self.now);
    }

    fn advance_ease_in(&mut self, tx: &mut Tx) {
        if self.ease_in.advance(self.now) {
            self.apply_audio_volume();
        }
        if self.ease_in.is_rising() {
            tx.wake_after(ease_in::STEP);
        }
    }

    /// Applies linear output volume (`0.0..=1.0`) and mute immediately to live audio.
    /// Returns `true` when the target volume or mute state changed.
    pub(super) fn set_audio(&mut self, volume: f32, muted: bool) -> bool {
        let volume = if volume.is_finite() {
            volume.clamp(0.0, 1.0)
        } else {
            1.0
        };
        let changed = self.volume != volume || self.muted != muted;
        self.volume = volume;
        self.muted = muted;
        if changed {
            self.ease_in.cancel();
            if let Some(audio) = &self.audio {
                audio.set_volume(self.effective_volume());
                audio.set_muted(muted);
            }
        }
        changed
    }

    #[cfg(test)]
    pub(in crate::preview) fn audio_levels(&self) -> Option<(f32, bool)> {
        self.audio
            .as_ref()
            .map(|audio| (audio.volume(), audio.muted()))
    }

    #[cfg(test)]
    pub(in crate::preview) fn is_easing_in(&self) -> bool {
        self.ease_in.is_active()
    }

    pub(super) fn error(&self) -> Option<&str> {
        self.error.as_ref().map(StreamError::message)
    }

    pub(super) fn has_received_media(&self) -> bool {
        self.header.is_some() || self.first_frame
    }

    fn is_busy(&self) -> bool {
        self.error.as_ref().is_some_and(StreamError::is_busy)
    }

    fn has_fatal_error(&self) -> bool {
        self.error.as_ref().is_some_and(StreamError::is_fatal)
    }

    pub(super) fn now(&self) -> f64 {
        self.now
    }

    pub(super) fn has_video(&self) -> bool {
        self.header.is_some_and(|header| header.width > 0)
    }

    pub(super) fn has_audio(&self) -> bool {
        self.header.is_some_and(|header| header.audio)
    }

    pub(super) fn duration_us(&self) -> Option<u64> {
        let header = self.header?;
        let duration = self.end.unwrap_or(header.duration_us);
        (duration > 0 && duration != media::MAX_DURATION_US).then_some(duration)
    }

    pub(super) fn can_decode_peaks(&self) -> bool {
        self.has_audio() && self.duration_us().is_some()
    }

    pub(super) fn source(&self) -> &SandboxedMedia {
        &self.source
    }

    pub(super) fn playing(&self) -> bool {
        self.playing
    }

    #[cfg(test)]
    pub(super) fn is_restarting(&self) -> bool {
        self.resized_at.is_some() || self.restart.is_some() || !self.first_frame
    }

    pub(super) fn play(&mut self, now: f64) {
        self.now = now;
        if self.has_fatal_error() {
            return;
        }
        let had_busy = self.error.take().is_some();
        let was_playing = self.playing;
        self.restart_for_play(had_busy);
        self.playing = true;
        self.paused_at = None;
        self.audio_stuck_since = None;
        if !was_playing || self.last_progress.is_none() {
            self.last_progress = Some(self.now);
        }
        self.resume_clock_if_ready();
    }

    fn restart_for_play(&mut self, had_busy: bool) {
        if self.ended {
            self.ended = false;
            self.restart_at(0);
            return;
        }
        let wake_dormant = std::mem::take(&mut self.dormant);
        let retry_busy = had_busy && self.pump.is_none() && self.restart.is_none();
        if wake_dormant || retry_busy {
            self.restart_at(self.position_us);
        }
    }

    fn resume_clock_if_ready(&mut self) {
        if !self.first_frame {
            return;
        }
        if let Some(audio) = &self.audio {
            audio.play();
            self.start_ease_in();
        } else {
            self.anchor = Some((self.now, self.position_us));
        }
    }

    pub(super) fn pause(&mut self, now: f64) {
        self.now = now;
        self.end_ease_in();
        self.capture_progress(true);
        self.playing = false;
        self.anchor = None;
        // Resuming waits for the audio sink again, like a fresh start.
        self.audio_anchored = false;
        self.audio_stuck_since = None;
        self.last_progress = None;
        self.stall_recoveries = 0;
        self.paused_at = Some(self.now);
        if let Some(audio) = &self.audio {
            audio.pause();
        }
    }

    pub(super) fn suspend(&mut self, now: f64) {
        self.suspended = true;
        self.resized_at = None;
        self.pause(now);
    }

    pub(super) fn resume(&mut self, now: f64) -> bool {
        self.now = now;
        self.suspended = false;
        if let Some((tick, _)) = self.restart
            && self.is_busy()
        {
            self.restart = Some((tick, now));
            return true;
        }
        false
    }

    pub(super) fn seek(&mut self, to: Duration, now: f64) {
        self.now = now;
        if self.has_fatal_error() {
            return;
        }
        self.end_ease_in();
        self.error = None;
        self.ended = false;
        self.dormant = false;
        self.stall_recoveries = 0;
        let deadline = if let Some(at) = self
            .last_seek_start
            .filter(|&at| self.now - at < SEEK_DELAY)
        {
            (at + SEEK_DELAY).max(self.now + SEEK_DWELL)
        } else if self.restart.is_some() {
            self.now + SEEK_DWELL
        } else {
            self.now
        };
        self.restart_at_after(to.as_micros() as u64, deadline);
        self.seeking = true;
    }

    pub(super) fn resize(&mut self, [width, height]: [u32; 2], now: f64) {
        self.now = now;
        let size = MediaPreviewSize::new(width as i32, height as i32);
        if self.source.size != size {
            self.source.size = size;
            self.resized_at = Some(self.now);
        }
    }

    fn restart_at(&mut self, position_us: u64) {
        self.restart_at_after(position_us, self.now);
    }

    fn restart_at_after(&mut self, position_us: u64, after: f64) {
        let duration = self
            .header
            .map_or(1, |header| self.end.unwrap_or(header.duration_us));
        let tick = media::seek_tick(position_us, duration);
        if let Some(pump) = self.pump.take() {
            pump.cancel();
            if !pump.finished() {
                self.stopping = Some(pump);
            }
        }
        self.session += 1;
        self.frames.clear();
        self.pending_audio.clear();
        self.clear_history();
        self.audio_chunks = 0;
        self.audio_eos_pending = false;
        self.held_room = 0;
        self.first_frame = false;
        self.decoded_frames = 0;
        self.end = None;
        self.position_us = media::timestamp(tick);
        self.audio_base_us = self.position_us;
        self.audio_heard_us = 0;
        self.audio_anchored = false;
        self.audio_stuck_since = None;
        self.last_progress = None;
        self.anchor = None;
        if let Some(audio) = &self.audio {
            audio.pause();
            audio.flush();
        }
        self.restart = Some((tick, after));
        self.resized_at = None;
        self.starting = None;
        if !self.playing {
            self.paused_at = Some(self.now);
        }
    }

    pub(super) fn advance(&mut self, now: f64, tx: &mut Tx) -> Option<Shown> {
        self.now = now;
        if self.has_fatal_error() {
            return None;
        }
        self.settle_resize(tx);
        self.release_idle(tx);
        self.start_waiting(tx);
        self.poll_audio_events();
        self.drain_pending_audio();
        self.trim_history();
        self.flush_room();
        if !self.playing || !self.first_frame {
            return None;
        }
        self.capture_progress(true);
        let ended = self.reached_end();
        if !ended && self.check_stall_watchdog(tx) {
            return None;
        }
        let shown = self.due_frame();
        self.flush_room();
        if ended {
            self.finish();
        } else {
            self.advance_ease_in(tx);
        }
        shown
    }

    fn check_stall_watchdog(&mut self, tx: &mut Tx) -> bool {
        let reason = if self
            .audio_stuck_since
            .is_some_and(|since| self.now - since > AUDIO_STUCK_TIMEOUT)
        {
            "Audio output stopped advancing"
        } else if self
            .last_progress
            .is_some_and(|at| self.now - at > PROGRESS_TIMEOUT)
        {
            "Media playback clock stopped making progress"
        } else {
            return false;
        };
        if self.recover(reason.to_owned()) {
            tx.wake_after(Duration::ZERO);
        }
        true
    }

    fn settle_resize(&mut self, tx: &mut Tx) {
        let Some(at) = self.resized_at else {
            return;
        };
        if self.suspended {
            return;
        }
        let remaining = RESIZE_DELAY - (self.now - at);
        if remaining > 0.0 {
            tx.wake_after(Duration::from_secs_f64(remaining));
            return;
        }
        self.resized_at = None;
        if !self.dormant && self.has_video() {
            self.capture_progress(true);
            self.restart_at(self.position_us);
        }
    }

    /// Paused with a live worker that has shown its frame and has not finished.
    fn holds_paused_worker(&self) -> bool {
        !self.playing && self.first_frame && !self.dormant && !self.ended
    }

    fn release_idle(&mut self, tx: &mut Tx) {
        let Some(at) = self.paused_at.filter(|_| self.holds_paused_worker()) else {
            self.idle_wake_at = None;
            return;
        };
        let remaining = PAUSED_IDLE - (self.now - at);
        // A wake lands on its deadline give or take the clock's rounding.
        if remaining > 1e-6 {
            if self.idle_wake_at != Some(at) {
                self.idle_wake_at = Some(at);
                tx.wake_after(Duration::from_secs_f64(remaining));
            }
            return;
        }
        self.idle_wake_at = None;
        self.pump = None;
        self.stopping = None;
        self.audio = None;
        self.audio_heard_us = 0;
        self.audio_anchored = false;
        self.audio_stuck_since = None;
        self.restart = None;
        self.frames.clear();
        self.pending_audio.clear();
        self.clear_history();
        self.audio_eos_pending = false;
        self.held_room = 0;
        self.decoded_frames = 0;
        self.dormant = true;
        tracing::debug!("sandboxed media paused worker released");
    }

    fn start_waiting(&mut self, tx: &mut Tx) {
        let Some((tick, after)) = self.restart else {
            return;
        };
        if self.suspended && self.is_busy() {
            return;
        }
        if self.now < after {
            tx.wake_after(Duration::from_secs_f64((after - self.now).max(0.0)));
            return;
        }
        if !self.stopping_cleared() {
            tx.wake_after(WAITING);
            return;
        }
        let _ = self.starting.get_or_insert(self.now);
        let inlet = self.inlet.clone();
        match Pump::start(self.source.clone(), tick, self.session, inlet) {
            Ok(pump) => self.on_pump_started(pump),
            Err(error) => self.on_start_error(tick, error, tx),
        }
    }

    fn stopping_cleared(&mut self) -> bool {
        let Some(stopping) = &self.stopping else {
            return true;
        };
        if !stopping.finished() {
            return false;
        }
        self.stopping = None;
        true
    }

    fn on_pump_started(&mut self, pump: Rc<Pump>) {
        self.pump = Some(pump);
        self.restart = None;
        self.error = None;
        if self.seeking {
            self.last_seek_start = Some(self.now);
        }
    }

    fn on_start_error(&mut self, tick: u32, error: String, tx: &mut Tx) {
        if self.starting.is_some_and(|at| self.now - at < START_RETRY) {
            tracing::debug!(error, "sandboxed media start deferred");
            self.restart = Some((tick, self.now + START_DWELL));
            tx.wake_after(Duration::from_secs_f64(START_DWELL));
            return;
        }
        if is_busy_error(&error) {
            tracing::debug!(error, "sandboxed media preview busy; retrying");
            self.error = Some(StreamError::Busy(error));
            self.restart = Some((tick, self.now + BUSY_RETRY));
            if !self.suspended {
                tx.wake_after(Duration::from_secs_f64(BUSY_RETRY));
            }
            return;
        }
        self.fail(error);
    }

    pub(super) fn receive(&mut self, session: u64, events: Received, now: f64) -> Option<Shown> {
        self.now = now;
        if session != self.session || self.has_fatal_error() {
            return None;
        }
        let mut shown = None;
        for event in events {
            match event {
                Event::Prepared(header) => self.prepared(header),
                Event::Packet(Packet::Frame(frame)) => {
                    if let Some(first) = self.frame(frame) {
                        shown = Some(first);
                    }
                }
                Event::Packet(Packet::End(duration)) => self.on_end(duration),
                Event::Failed(error) => self.on_failed(error),
            }
            if session != self.session {
                break;
            }
        }
        shown
    }

    fn on_failed(&mut self, error: String) {
        // Whatever changed under the file, the next decoder probes it again.
        self.source.known_audio_duration_us = None;
        if error == strata_core::file_activity::HELD_FOR_OPERATION {
            self.fail(error);
            return;
        }
        if self.playing && (self.first_frame || self.stall_recoveries > 0) {
            self.recover(error);
            return;
        }
        self.fail(error);
    }

    fn recover(&mut self, reason: String) -> bool {
        if self.stall_recoveries >= MAX_STALL_RECOVERIES {
            self.fail(reason);
            return false;
        }
        self.stall_recoveries += 1;
        // Snapshot the playhead without resetting the strike counter on failure.
        self.capture_progress(false);
        let position = self.position_us;
        tracing::warn!(
            recoveries = self.stall_recoveries,
            reason,
            position_us = position,
            "restarting stalled media playback"
        );
        // Stalled-playback recovery resumes mid-clip and must never re-arm or linger on ease-in.
        self.end_ease_in();
        // Drop the audio output so a wedged sink is reopened cleanly on recovery.
        if let Some(audio) = self.audio.take() {
            audio.pause();
        }
        self.restart_at(position);
        self.last_progress = Some(self.now);
        true
    }

    fn prepared(&mut self, header: Header) {
        self.header = Some(header);
        self.source.known_audio_duration_us =
            (header.width == 0 && header.audio).then_some(header.duration_us);
        let known = header.duration_us != media::MAX_DURATION_US;
        let video = header.width > 0;
        if let Some(saved) = self
            .restore
            .take()
            .filter(|&saved| video && saved < header.duration_us)
        {
            tracing::debug!(position_us = saved, "resuming media preview");
            self.restart_at(saved);
            return;
        }
        let percent = std::mem::take(&mut self.start_percent);
        if header.raw_video {
            self.start_requested = false;
        }
        let start = (video && known && !header.raw_video)
            .then(|| header.duration_us / 100 * u64::from(percent))
            .filter(|&position| media::seek_tick(position, header.duration_us) > 0);
        if let Some(position) = start {
            tracing::debug!(position_us = position, "starting video preview");
            self.restart_at(position);
            return;
        }
        let _ = self.ease_in.settle(header.audio, self.duration_us());
        self.ensure_audio(header);
    }

    fn ensure_audio(&mut self, header: Header) {
        self.audio_base_us = media::timestamp(header.start_tick);
        self.audio_chunks = 0;
        self.audio_heard_us = 0;
        self.audio_anchored = false;
        self.audio_stuck_since = None;
        self.pending_audio.clear();
        self.clear_history();
        self.audio_eos_pending = false;
        if !header.audio {
            self.audio = None;
            return;
        }
        let volume = self.effective_volume();
        if let Some(audio) = &self.audio {
            if !matches!(audio.state(), AudioOutputState::DeviceLost(_)) {
                audio.pause();
                audio.flush();
                audio.set_volume(volume);
                audio.set_muted(self.muted);
                return;
            }
            self.audio = None;
        }
        match open_audio_output(volume, self.muted) {
            Ok(output) => self.audio = Some(output),
            Err(error) => {
                tracing::warn!(%error, "unable to open PCM audio output; using silent clock");
            }
        }
    }

    fn poll_audio_events(&mut self) {
        let Some(audio) = &self.audio else {
            return;
        };
        let mut device_lost = None;
        for event in audio.take_events() {
            if let AudioEvent::DeviceLost(reason) = event {
                device_lost = Some(reason);
            }
        }
        if let Some(reason) = device_lost {
            tracing::warn!(%reason, "audio output device lost; using silent clock");
            self.degrade_to_silent_clock();
        }
    }

    fn degrade_to_silent_clock(&mut self) {
        self.ease_in.cancel();
        self.capture_progress(false);
        self.audio = None;
        self.audio_heard_us = 0;
        self.audio_anchored = false;
        self.audio_stuck_since = None;
        self.pending_audio.clear();
        self.audio_eos_pending = false;
        if self.playing && self.first_frame {
            self.anchor = Some((self.now, self.position_us));
            self.last_progress = Some(self.now);
        }
        self.flush_room();
    }

    fn on_end(&mut self, duration: u64) {
        self.end = Some(duration);
        self.audio_eos_pending = self.audio.is_some();
        self.drain_pending_audio();
    }

    /// Queues a decoded frame, or returns the first one to show at once.
    fn frame(&mut self, mut frame: Frame) -> Option<Shown> {
        self.decoded_frames = self.decoded_frames.saturating_add(1);
        if let Some(header) = self.header.filter(|header| header.audio) {
            let samples = std::mem::take(&mut frame.samples);
            self.queue_audio(&header, samples);
            self.drain_pending_audio();
        }
        if self.first_frame {
            if self.has_video() {
                self.frames.push_back(frame);
            } else {
                self.held_room += 1;
                self.flush_room();
            }
            return None;
        }
        self.first_frame = true;
        self.seeking = false;
        self.starting = None;
        self.last_progress = Some(self.now);
        self.held_room += 1;
        self.flush_room();
        if self.playing {
            if let Some(audio) = &self.audio {
                audio.play();
                self.start_ease_in();
            } else {
                self.anchor = Some((self.now, self.position_us));
            }
        }
        self.show(frame)
    }

    fn queue_audio(&mut self, header: &Header, samples: Vec<u8>) {
        if self.audio.is_none() || samples.is_empty() {
            return;
        }
        for block in samples.chunks(media::AUDIO_BYTES) {
            let chunk = self.audio_chunks;
            let tick = header.start_tick.saturating_add(chunk);
            let samples_left = header.duration_us.saturating_sub(media::timestamp(tick))
                * media::SAMPLE_RATE
                / 1_000_000;
            let max_frames = samples_left.min(block.len() as u64 / 4) as usize;
            let trimmed = &block[..max_frames * 4];
            if !trimmed.is_empty() {
                if let Some(history) = &mut self.history {
                    history.push(trimmed);
                }
                self.push_or_pend_audio(trimmed);
            }
            self.audio_chunks = chunk + 1;
        }
    }

    fn push_or_pend_audio(&mut self, block: &[u8]) {
        if self.pending_audio.is_empty()
            && let Some(audio) = &self.audio
        {
            match audio.push_bytes(block) {
                Ok(written) if written >= block.len() => return,
                Ok(written) => {
                    self.pending_audio.push_back(block[written..].to_vec());
                    return;
                }
                Err(AudioPushError::Full) => {}
                Err(AudioPushError::DeviceLost) => {
                    self.degrade_to_silent_clock();
                    return;
                }
                Err(_) => return,
            }
        }
        self.pending_audio.push_back(block.to_vec());
    }

    fn drain_pending_audio(&mut self) {
        let mut device_lost = false;
        while let Some(front) = self.pending_audio.front_mut() {
            let Some(audio) = &self.audio else {
                self.pending_audio.clear();
                break;
            };
            match audio.push_bytes(front) {
                Ok(written) if written >= front.len() => {
                    self.pending_audio.pop_front();
                }
                Ok(0) | Err(AudioPushError::Full) => break,
                Ok(written) => {
                    front.drain(..written);
                    break;
                }
                Err(AudioPushError::DeviceLost) => {
                    device_lost = true;
                    break;
                }
                Err(_) => {
                    self.pending_audio.pop_front();
                }
            }
        }
        if device_lost {
            self.degrade_to_silent_clock();
            return;
        }
        self.finish_audio_if_eos();
    }

    fn finish_audio_if_eos(&mut self) {
        if self.audio_eos_pending && self.pending_audio.is_empty() {
            self.audio_eos_pending = false;
            if let Some(audio) = &self.audio {
                audio.finish();
            }
        }
    }

    fn can_accept_more_audio(&self) -> bool {
        if !self.pending_audio.is_empty() {
            return false;
        }
        self.audio.as_ref().is_none_or(|audio| {
            !matches!(
                audio.state(),
                AudioOutputState::Draining | AudioOutputState::Ended
            ) && audio.free_bytes() >= media::AUDIO_BYTES
        })
    }

    fn flush_room(&mut self) {
        while self.held_room > 0 && self.can_accept_more_audio() {
            self.held_room -= 1;
            self.give_room();
        }
    }

    fn due_frame(&mut self) -> Option<Shown> {
        let mut due = None;
        while self
            .frames
            .front()
            .is_some_and(|frame| media::timestamp(frame.tick) <= self.position_us)
        {
            due = self.frames.pop_front();
            self.held_room += 1;
        }
        due.and_then(|frame| self.show(frame))
    }

    fn give_room(&self) {
        if let Some(pump) = &self.pump {
            pump.room.set((pump.room.get() + 1).min(PRESENTATION_QUEUE));
        }
    }

    fn show(&self, frame: Frame) -> Option<Shown> {
        let header = self.header.filter(|header| header.width > 0)?;
        if frame.pixels.len() != header.video_bytes() {
            return None;
        }
        Some(Shown {
            size: [header.width, header.height],
            pixels: frame.pixels,
        })
    }

    fn audio_heard_us(&self) -> Option<u64> {
        let audio = self.audio.as_ref()?;
        #[cfg(test)]
        if let Some(heard_us) = AUDIO_HEARD_US.get() {
            return Some(heard_us);
        }
        Some(u64::try_from(audio.heard_duration().as_micros()).unwrap_or(u64::MAX))
    }

    fn capture_progress(&mut self, clears_recoveries: bool) {
        if !self.first_frame {
            return;
        }
        let limit = self
            .end
            .or(self.header.map(|header| header.duration_us))
            .unwrap_or(u64::MAX);
        if let Some(heard_us) = self.audio_heard_us() {
            self.capture_audio_progress(heard_us, limit, clears_recoveries);
            return;
        }
        let Some((since, from)) = self.anchor else {
            return;
        };
        let played = ((self.now - since).max(0.0) * 1_000_000.0) as u64;
        let position = from.saturating_add(played).min(limit);
        if position != self.position_us {
            self.last_progress = Some(self.now);
            if clears_recoveries && self.decoded_frames > 1 {
                self.stall_recoveries = 0;
            }
        }
        self.position_us = position;
    }

    fn capture_audio_progress(&mut self, heard_us: u64, limit: u64, clears_recoveries: bool) {
        let audio_flowing = heard_us > self.audio_heard_us;
        if audio_flowing {
            self.audio_heard_us = heard_us;
            self.audio_anchored = true;
            self.audio_stuck_since = None;
        } else if self.playing && self.audio_anchored && self.audio_stuck_since.is_none() {
            // The stuck timer only watches a sink that has already run; a slow
            // initial/resuming start is bounded by `PROGRESS_TIMEOUT` instead.
            self.audio_stuck_since = Some(self.now);
        }
        let position = self.audio_base_us.saturating_add(heard_us).min(limit);
        if position != self.position_us {
            self.last_progress = Some(self.now);
            if clears_recoveries && audio_flowing {
                self.stall_recoveries = 0;
            }
        }
        self.position_us = position;
    }

    fn reached_end(&mut self) -> bool {
        let Some(end) = self.end else {
            return false;
        };
        if let Some(audio) = &self.audio {
            let by_time = self.position_us.saturating_add(AUDIO_END_TOLERANCE_US) >= end;
            let by_drain =
                self.pending_audio.is_empty() && audio.state() == AudioOutputState::Ended;
            if by_time || by_drain {
                self.position_us = end;
                return true;
            }
            return false;
        }
        self.position_us >= end
    }

    fn finish(&mut self) {
        if self.looped {
            self.restart_at(0);
            return;
        }
        self.ease_in.cancel();
        self.pump = None;
        self.stopping = None;
        self.audio = None;
        self.audio_heard_us = 0;
        self.audio_anchored = false;
        self.audio_stuck_since = None;
        self.pending_audio.clear();
        self.clear_history();
        self.audio_eos_pending = false;
        self.held_room = 0;
        self.playing = false;
        self.anchor = None;
        self.last_progress = None;
        self.stall_recoveries = 0;
        self.decoded_frames = 0;
        self.ended = true;
        self.paused_at = Some(self.now);
    }

    fn fail(&mut self, error: String) {
        tracing::debug!(error, "sandboxed media preview failed");
        self.ease_in.cancel();
        self.pump = None;
        self.stopping = None;
        self.audio = None;
        self.audio_heard_us = 0;
        self.audio_anchored = false;
        self.audio_stuck_since = None;
        self.restart = None;
        self.frames.clear();
        self.pending_audio.clear();
        self.clear_history();
        self.audio_eos_pending = false;
        self.held_room = 0;
        self.playing = false;
        self.anchor = None;
        self.last_progress = None;
        self.stall_recoveries = 0;
        self.decoded_frames = 0;
        self.error = Some(StreamError::Fatal(error));
    }

    pub(super) fn close(&mut self) {
        self.capture_progress(false);
        self.pump = None;
        self.stopping = None;
        self.audio = None;
        self.pending_audio.clear();
        self.clear_history();
        // Leave any prior resume position untouched if the decoder never delivered a header.
        let Some(header) = self.header else {
            return;
        };
        let path = self.source.path.clone();
        let duration = self.end.unwrap_or(header.duration_us);
        let partway = self.position_us > positions::RESTORE_MIN_US
            && (duration == 0 || self.position_us < duration);
        if self.has_video() && partway {
            positions::remember(path, self.position_us);
        } else if self.start_requested && self.has_video() {
            positions::remember(path, 0);
        } else {
            positions::forget(&path);
        }
    }
}

fn open_audio_output(volume: f32, muted: bool) -> Result<AudioOutput, AudioOutputError> {
    let spec = AudioOutputSpec::new(SampleFormat::I16, media::SAMPLE_RATE as u32, AUDIO_CHANNELS)
        .app_name("Strata")
        .stream_name("Media preview")
        .buffer_duration(AUDIO_LOOKAHEAD)
        .volume(volume)
        .muted(muted);
    if cfg!(test) {
        return AudioOutput::open_silent(spec);
    }
    AudioOutput::open(spec.clone()).or_else(|error| {
        tracing::debug!(%error, "unable to open system audio output; using silent sink");
        AudioOutput::open_silent(spec)
    })
}

impl Drop for Stream {
    fn drop(&mut self) {
        self.close();
    }
}

impl PlaybackClock for Stream {
    fn position(&self) -> Duration {
        Duration::from_micros(self.position_us)
    }

    fn duration(&self) -> Option<Duration> {
        let header = self.header?;
        let duration = self.end.unwrap_or(header.duration_us);
        (duration != media::MAX_DURATION_US).then(|| Duration::from_micros(duration))
    }

    fn state(&self) -> PlaybackState {
        if self.error.is_some() {
            return PlaybackState::Paused;
        }
        let settled = self.first_frame || self.dormant || self.stall_recoveries > 0;
        if self.ended {
            PlaybackState::Ended
        } else if settled && self.playing {
            PlaybackState::Playing
        } else if settled {
            PlaybackState::Paused
        } else if self.seeking {
            PlaybackState::Seeking
        } else {
            PlaybackState::Loading
        }
    }
}

#[cfg(test)]
mod tests;
