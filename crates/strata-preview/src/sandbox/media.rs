// SPDX-License-Identifier: MIT

use std::{
    io::{self, Read},
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};

use crate::{
    media::{Decoder, FRAME_TIMEOUT, Header, Packet, STARTUP_TIMEOUT, TimedReader},
    services::{
        SandboxedMedia,
        file_activity::{self, Hold},
    },
};

use super::*;

pub const MAX_WORKERS: usize = 4;
pub const BUSY_ERROR: &str =
    "Media previews are busy (four active players). Pause or close another preview and retry.";
const QUEUED_PACKETS: usize = 3;
static ACTIVE_WORKERS: AtomicUsize = AtomicUsize::new(0);

/// Whether a media session error is a transient busy-slots refusal rather than a decode failure.
pub fn is_busy_error(error: &str) -> bool {
    error.starts_with("Media previews are busy")
}

struct WorkerSlot;

impl WorkerSlot {
    fn acquire() -> Option<Self> {
        ACTIVE_WORKERS
            .try_update(Ordering::AcqRel, Ordering::Acquire, |count| {
                (count < MAX_WORKERS).then_some(count + 1)
            })
            .ok()
            .map(|_| Self)
    }
}

impl Drop for WorkerSlot {
    fn drop(&mut self) {
        let previous = ACTIVE_WORKERS.fetch_sub(1, Ordering::AcqRel);
        tracing::debug!(
            active_workers = previous - 1,
            "sandboxed media worker stopped"
        );
    }
}

pub enum Event {
    Prepared(Header),
    Packet(Packet),
    Failed(String),
}

pub struct Session {
    cancellation: Cancellation,
    receiver: mpsc::Receiver<Event>,
    worker: thread::JoinHandle<()>,
    _slot: Arc<WorkerSlot>,
}

impl Session {
    pub fn start(source: SandboxedMedia, start_tick: u32) -> Result<Self, String> {
        let slot = WorkerSlot::acquire().ok_or_else(|| BUSY_ERROR.to_owned())?;
        let slot = Arc::new(slot);
        let worker_slot = slot.clone();
        tracing::debug!(
            active_workers = ACTIVE_WORKERS.load(Ordering::Acquire),
            "sandboxed media worker started"
        );
        let cancellation = Cancellation::default();
        let cancelled = cancellation.clone();
        let (sender, receiver) = mpsc::sync_channel(QUEUED_PACKETS);
        let worker = thread::Builder::new()
            .name("media-preview".into())
            .spawn(move || {
                let _slot = worker_slot;
                if let Err(error) = render(&source, start_tick, &cancelled, &sender) {
                    let _sent = send(&sender, Event::Failed(error), &cancelled);
                }
            })
            .map_err(|error| error.to_string())?;
        Ok(Self {
            cancellation,
            receiver,
            worker,
            _slot: slot,
        })
    }

    pub fn receive(&self) -> Option<Event> {
        match self.receiver.try_recv() {
            Ok(event) => Some(event),
            Err(mpsc::TryRecvError::Empty) => None,
            Err(mpsc::TryRecvError::Disconnected) => Some(Event::Failed(
                "The sandboxed media worker stopped unexpectedly".into(),
            )),
        }
    }

    pub fn cancel(&self) {
        self.cancellation.cancel();
    }

    pub fn finished(&self) -> bool {
        self.worker.is_finished()
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.cancel();
    }
}

fn send(
    sender: &mpsc::SyncSender<Event>,
    mut event: Event,
    cancellation: &Cancellation,
) -> Result<(), String> {
    loop {
        if cancellation.is_cancelled() {
            return Err("Preview cancelled".into());
        }
        match sender.try_send(event) {
            Ok(()) => return Ok(()),
            Err(mpsc::TrySendError::Disconnected(_)) => return Err("Preview closed".into()),
            Err(mpsc::TrySendError::Full(pending)) => event = pending,
        }
        thread::sleep(Duration::from_millis(10));
    }
}

fn spawn_helper(
    source: &SandboxedMedia,
    operation: ParseOperation,
    start_tick: Option<u32>,
    cancellation: &Cancellation,
) -> Result<(Renderer, Option<PrivateOutput>, Hold), String> {
    let input = source
        .path
        .canonicalize()
        .map_err(|error| crate::error_text::io_error_message(&error))?;
    let stop = cancellation.clone();
    let hold = file_activity::hold([&source.path, &input], move || stop.cancel())?;
    if !input.is_file() {
        return Err("Preview input is not a regular file".into());
    }
    let backend = if matches!(operation, ParseOperation::PreviewMedia(_)) {
        source.backend
    } else {
        MediaPreviewBackend::Software
    };
    let mut trailing = Vec::new();
    if let Some(start_tick) = start_tick {
        trailing.push(start_tick.to_string());
        trailing.extend(
            source
                .known_audio_duration_us
                .map(|duration_us| duration_us.to_string()),
        );
    }
    let devices = gpu_devices(Path::new("/dev"), backend);
    let run = SandboxCommand {
        input: &input,
        // Media goes to the helper's standard output.
        output: Path::new(""),
        operation,
        value: 0,
        media_backend: backend,
        devices: &devices,
        trailing,
    };
    if crate::flatpak::is_sandboxed() {
        let request = run
            .flatpak()
            .map_err(|error| super::sandbox_start_failed(&error))?;
        if cancellation.is_cancelled() {
            return Err("Preview cancelled".into());
        }
        let child =
            spawn_in_flatpak(request).map_err(|error| super::sandbox_start_failed(&error))?;
        return Ok((child, None, hold));
    }
    let output = PrivateOutput::create_for(&input)
        .map_err(|error| crate::error_text::io_error_message(&error))?;
    let current = std::env::current_exe().map_err(|error| error.to_string())?;
    let running = PathBuf::from(format!("/proc/{}/exe", std::process::id()));
    let executable = resolve_renderer_executable(&current, &running, output.path())?;
    let bwrap = crate::trusted_command::resolve_unprivileged("bwrap")
        .map_err(|error| super::sandbox_unavailable(&error))?;
    let mut command = run.bubblewrap(&bwrap, &executable);
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    if cancellation.is_cancelled() {
        return Err("Preview cancelled".into());
    }
    let child =
        spawn_renderer(&mut command).map_err(|error| super::sandbox_start_failed(&error))?;
    Ok((child, Some(output), hold))
}

fn consume_error(
    namespace_reported: bool,
    cancellation: &Cancellation,
    error: io::Error,
) -> String {
    if cancellation.is_cancelled() {
        return crate::error_text::io_error_message(&error);
    }
    if let Some(error) = runtime_configuration_error(true) {
        return error;
    }
    if !namespace_reported {
        return sandbox_could_not_start();
    }
    crate::error_text::io_error_message(&error)
}

fn render(
    source: &SandboxedMedia,
    start_tick: u32,
    cancellation: &Cancellation,
    sender: &mpsc::SyncSender<Event>,
) -> Result<(), String> {
    let operation = if source.audio_only {
        ParseOperation::PreviewAudio(source.size)
    } else {
        ParseOperation::PreviewMedia(source.size)
    };
    let (mut child, _output, hold) =
        spawn_helper(source, operation, Some(start_tick), cancellation)?;
    let namespace_reported = child.namespace_reported();
    let result = consume(&mut child, source, start_tick, cancellation, sender);
    // Also tear down descendants which keep a pipe open or outlive their leader.
    if result.is_err() {
        terminate(&mut child);
    }
    hold.settle(result.map_err(|error| consume_error(namespace_reported, cancellation, error)))
}

fn consume(
    child: &mut Renderer,
    source: &SandboxedMedia,
    start_tick: u32,
    cancellation: &Cancellation,
    sender: &mpsc::SyncSender<Event>,
) -> io::Result<()> {
    let stdout = child
        .stdout()
        .ok_or_else(|| io::Error::other("Missing decoded-media pipe"))?;
    let mut reader = TimedReader {
        fd: &stdout,
        deadline: Instant::now() + STARTUP_TIMEOUT,
        cancellation,
    };
    let header = Header::read(&mut reader, source.size, start_tick)?;
    send(sender, Event::Prepared(header), cancellation).map_err(io::Error::other)?;
    let mut decoder = Decoder::new(header);
    loop {
        reader.deadline = Instant::now() + FRAME_TIMEOUT;
        let packet = decoder.read(&mut reader)?;
        if let Packet::End(duration) = packet {
            reader.deadline = Instant::now() + Duration::from_secs(2);
            if reader.read(&mut [0])? != 0 {
                return Err(io::Error::other("Trailing decoded-media output"));
            }
            let status = wait_for_renderer(child, cancellation, Duration::from_secs(2))
                .map_err(io::Error::other)?;
            if !status.success() {
                return Err(io::Error::other("The sandboxed decoder failed"));
            }
            send(sender, Event::Packet(Packet::End(duration)), cancellation)
                .map_err(io::Error::other)?;
            return Ok(());
        }
        send(sender, Event::Packet(packet), cancellation).map_err(io::Error::other)?;
    }
}

pub enum PeaksEvent {
    Levels { start: u32, levels: Vec<u8> },
    Finished,
    Failed,
}

const PEAKS_TIMEOUT: Duration = Duration::from_secs(90);
static PEAKS_BUSY: AtomicBool = AtomicBool::new(false);
static STORYBOARD_BUSY: AtomicBool = AtomicBool::new(false);

struct BackgroundSlot(&'static AtomicBool);

impl BackgroundSlot {
    fn acquire(flag: &'static AtomicBool) -> Option<Self> {
        flag.compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .ok()
            .map(|_| Self(flag))
    }
}

impl Drop for BackgroundSlot {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

/// A background waveform-overview decode. Dropping it cancels the sandbox.
pub struct PeaksSession {
    cancellation: Cancellation,
    receiver: mpsc::Receiver<PeaksEvent>,
}

impl PeaksSession {
    /// Only one background waveform decode runs at a time; callers retry once the slot frees.
    pub fn start(source: SandboxedMedia) -> Option<Self> {
        let slot = BackgroundSlot::acquire(&PEAKS_BUSY)?;
        let cancellation = Cancellation::default();
        let cancelled = cancellation.clone();
        let (sender, receiver) = mpsc::sync_channel(64);
        thread::Builder::new()
            .name("audio-peaks".into())
            .spawn(move || {
                let _slot = slot;
                let event = match render_peaks(&source, &cancelled, &sender) {
                    Ok(()) => PeaksEvent::Finished,
                    Err(_) => PeaksEvent::Failed,
                };
                let _sent = sender.send(event);
            })
            .ok()?;
        Some(Self {
            cancellation,
            receiver,
        })
    }

    pub fn receive(&self) -> Option<PeaksEvent> {
        match self.receiver.try_recv() {
            Ok(event) => Some(event),
            Err(mpsc::TryRecvError::Empty) => None,
            Err(mpsc::TryRecvError::Disconnected) => Some(PeaksEvent::Failed),
        }
    }
}

impl Drop for PeaksSession {
    fn drop(&mut self) {
        self.cancellation.cancel();
    }
}

fn render_peaks(
    source: &SandboxedMedia,
    cancellation: &Cancellation,
    sender: &mpsc::SyncSender<PeaksEvent>,
) -> Result<(), String> {
    let (mut child, _output, _hold) =
        spawn_helper(source, ParseOperation::AudioPeaks, None, cancellation)?;
    let namespace_reported = child.namespace_reported();
    let result = consume_peaks(&mut child, cancellation, sender);
    if result.is_err() {
        terminate(&mut child);
    }
    result.map_err(|error| consume_error(namespace_reported, cancellation, error))
}

fn consume_peaks(
    child: &mut Renderer,
    cancellation: &Cancellation,
    sender: &mpsc::SyncSender<PeaksEvent>,
) -> io::Result<()> {
    let stdout = child
        .stdout()
        .ok_or_else(|| io::Error::other("Missing waveform pipe"))?;
    let deadline = Instant::now() + PEAKS_TIMEOUT;
    let mut reader = TimedReader {
        fd: &stdout,
        deadline: Instant::now() + STARTUP_TIMEOUT,
        cancellation,
    };
    crate::media::peaks::read_header(&mut reader)?;
    let forward = |event| {
        sender
            .send(event)
            .map_err(|_| io::Error::other("Waveform preview closed"))
    };
    let mut runs = crate::media::peaks::RunReader::default();
    loop {
        reader.deadline = deadline.min(Instant::now() + FRAME_TIMEOUT);
        let Some((start, levels)) = runs.read(&mut reader)? else {
            break;
        };
        forward(PeaksEvent::Levels { start, levels })?;
    }
    reader.deadline = Instant::now() + Duration::from_secs(2);
    if reader.read(&mut [0])? != 0 {
        return Err(io::Error::other("Trailing waveform output"));
    }
    let status =
        wait_for_renderer(child, cancellation, Duration::from_secs(2)).map_err(io::Error::other)?;
    if !status.success() {
        return Err(io::Error::other("The sandboxed waveform decoder failed"));
    }
    Ok(())
}

pub enum StoryboardEvent {
    Sheet(crate::media::storyboard::Sheet),
    Cell { index: u32, pixels: Vec<u8> },
    Finished,
    Failed,
}

/// A background keyframe storyboard decode. Dropping it cancels the sandbox.
pub struct StoryboardSession {
    cancellation: Cancellation,
    receiver: mpsc::Receiver<StoryboardEvent>,
}

impl StoryboardSession {
    /// One storyboard can run alongside a waveform decode, even for the same video.
    pub fn start(source: SandboxedMedia, cell_edge: u32) -> Option<Self> {
        let slot = BackgroundSlot::acquire(&STORYBOARD_BUSY)?;
        let cancellation = Cancellation::default();
        let cancelled = cancellation.clone();
        let (sender, receiver) = mpsc::sync_channel(64);
        thread::Builder::new()
            .name("video-storyboard".into())
            .spawn(move || {
                let _slot = slot;
                let event = match render_storyboard(&source, cell_edge, &cancelled, &sender) {
                    Ok(()) => StoryboardEvent::Finished,
                    Err(_) => StoryboardEvent::Failed,
                };
                let _sent = sender.send(event);
            })
            .ok()?;
        Some(Self {
            cancellation,
            receiver,
        })
    }

    pub fn receive(&self) -> Option<StoryboardEvent> {
        match self.receiver.try_recv() {
            Ok(event) => Some(event),
            Err(mpsc::TryRecvError::Empty) => None,
            Err(mpsc::TryRecvError::Disconnected) => Some(StoryboardEvent::Failed),
        }
    }
}

impl Drop for StoryboardSession {
    fn drop(&mut self) {
        self.cancellation.cancel();
    }
}

fn render_storyboard(
    source: &SandboxedMedia,
    cell_edge: u32,
    cancellation: &Cancellation,
    sender: &mpsc::SyncSender<StoryboardEvent>,
) -> Result<(), String> {
    let (mut child, _output, _hold) = spawn_helper(
        source,
        ParseOperation::VideoStoryboard { cell_edge },
        None,
        cancellation,
    )?;
    let namespace_reported = child.namespace_reported();
    let result = consume_storyboard(&mut child, cancellation, sender);
    if result.is_err() {
        terminate(&mut child);
    }
    result.map_err(|error| consume_error(namespace_reported, cancellation, error))
}

fn consume_storyboard(
    child: &mut Renderer,
    cancellation: &Cancellation,
    sender: &mpsc::SyncSender<StoryboardEvent>,
) -> io::Result<()> {
    use crate::media::storyboard::{CellReader, Sheet};

    let stdout = child
        .stdout()
        .ok_or_else(|| io::Error::other("Missing storyboard pipe"))?;
    let deadline = Instant::now() + PEAKS_TIMEOUT;
    let mut reader = TimedReader {
        fd: &stdout,
        deadline: Instant::now() + STARTUP_TIMEOUT,
        cancellation,
    };
    let sheet = Sheet::read(&mut reader)?;
    let forward = |event| {
        sender
            .send(event)
            .map_err(|_| io::Error::other("Storyboard preview closed"))
    };
    forward(StoryboardEvent::Sheet(sheet))?;
    let mut cells = CellReader::new(sheet);
    loop {
        reader.deadline = deadline.min(Instant::now() + FRAME_TIMEOUT);
        let Some((index, pixels)) = cells.read(&mut reader)? else {
            break;
        };
        forward(StoryboardEvent::Cell { index, pixels })?;
    }
    reader.deadline = Instant::now() + Duration::from_secs(2);
    if reader.read(&mut [0])? != 0 {
        return Err(io::Error::other("Trailing storyboard output"));
    }
    let status =
        wait_for_renderer(child, cancellation, Duration::from_secs(2)).map_err(io::Error::other)?;
    if !status.success() {
        return Err(io::Error::other("The sandboxed storyboard decoder failed"));
    }
    Ok(())
}

#[cfg(any(test, feature = "test-support"))]
pub mod fixtures;
#[cfg(test)]
mod tests;
