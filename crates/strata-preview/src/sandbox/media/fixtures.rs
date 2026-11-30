// SPDX-License-Identifier: MIT

//! Streams that stand in for a sandboxed decoder in tests.

use super::*;
use crate::media::Frame;

pub fn stream(header: Header) -> Result<Session, String> {
    stream_to(header, header.duration_us)
}

pub fn stream_to(header: Header, end: u64) -> Result<Session, String> {
    stream_with_tone(header, end, None)
}

pub fn stream_tone(header: Header, frequency_hz: f32) -> Result<Session, String> {
    stream_with_tone(header, header.duration_us, Some(frequency_hz))
}

fn stream_with_tone(header: Header, end: u64, tone_hz: Option<f32>) -> Result<Session, String> {
    let slot = WorkerSlot::acquire().ok_or("Media previews are busy (four active players)")?;
    let slot = Arc::new(slot);
    let worker_slot = slot.clone();
    let cancellation = Cancellation::default();
    let cancelled = cancellation.clone();
    let (sender, receiver) = mpsc::sync_channel(QUEUED_PACKETS);
    let worker = thread::spawn(move || {
        let _slot = worker_slot;
        if send(&sender, Event::Prepared(header), &cancelled).is_err() {
            return;
        }
        let end_tick = Header {
            duration_us: end,
            ..header
        }
        .ticks();
        let mut sample_index: u64 = 0;
        for tick in header.start_tick..end_tick {
            let bytes = crate::media::audio_bytes(header, tick);
            let samples = match tone_hz {
                Some(frequency) => sine_pcm(bytes, frequency, &mut sample_index),
                None => vec![0; bytes],
            };
            let frame = Frame {
                tick,
                pixels: vec![(tick % 255) as u8; header.video_bytes()],
                samples,
            };
            if send(&sender, Event::Packet(Packet::Frame(frame)), &cancelled).is_err() {
                return;
            }
        }
        let _sent = send(&sender, Event::Packet(Packet::End(end)), &cancelled);
    });
    Ok(Session {
        cancellation,
        receiver,
        worker,
        _slot: slot,
    })
}

fn sine_pcm(byte_len: usize, frequency_hz: f32, sample_index: &mut u64) -> Vec<u8> {
    let frames = byte_len / 4;
    let mut out = Vec::with_capacity(frames * 4);
    let step = std::f32::consts::TAU * frequency_hz / crate::media::SAMPLE_RATE as f32;
    for _ in 0..frames {
        let sample = ((*sample_index as f32 * step).sin() * 16_384.0) as i16;
        let le = sample.to_le_bytes();
        out.extend_from_slice(&[le[0], le[1], le[0], le[1]]);
        *sample_index += 1;
    }
    out
}

/// Holds `Prepared` and all frames until `release` signals (or drops), allowing tests to
/// observe the pre-first-frame stand-in state deterministically before releasing frame 1.
pub fn gated_stream(header: Header, release: mpsc::Receiver<()>) -> Result<Session, String> {
    let slot = WorkerSlot::acquire().ok_or("Media previews are busy (four active players)")?;
    let slot = Arc::new(slot);
    let worker_slot = slot.clone();
    let cancellation = Cancellation::default();
    let cancelled = cancellation.clone();
    let (sender, receiver) = mpsc::sync_channel(QUEUED_PACKETS);
    let worker = thread::spawn(move || {
        let _slot = worker_slot;
        loop {
            if cancelled.is_cancelled() {
                return;
            }
            match release.recv_timeout(std::time::Duration::from_millis(5)) {
                Ok(()) => break,
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => return,
            }
        }
        if send(&sender, Event::Prepared(header), &cancelled).is_err() {
            return;
        }
        let end_tick = header.ticks();
        for tick in header.start_tick..end_tick {
            let frame = Frame {
                tick,
                pixels: vec![(tick % 255) as u8; header.video_bytes()],
                samples: vec![0; crate::media::audio_bytes(header, tick)],
            };
            if send(&sender, Event::Packet(Packet::Frame(frame)), &cancelled).is_err() {
                return;
            }
        }
        let _sent = send(
            &sender,
            Event::Packet(Packet::End(header.duration_us)),
            &cancelled,
        );
    });
    Ok(Session {
        cancellation,
        receiver,
        worker,
        _slot: slot,
    })
}

pub fn failing_stream() -> Result<Session, String> {
    let slot = WorkerSlot::acquire().ok_or("Media previews are busy (four active players)")?;
    let slot = Arc::new(slot);
    let worker_slot = slot.clone();
    let cancellation = Cancellation::default();
    let cancelled = cancellation.clone();
    let (sender, receiver) = mpsc::sync_channel(QUEUED_PACKETS);
    let worker = thread::spawn(move || {
        let _slot = worker_slot;
        let _sent = send(
            &sender,
            Event::Failed("failed to fill whole buffer".into()),
            &cancelled,
        );
    });
    Ok(Session {
        cancellation,
        receiver,
        worker,
        _slot: slot,
    })
}

/// Emits `Prepared(header)`, `frames` decoded frames starting at `header.start_tick`,
/// and then `Event::Failed(error)` to simulate a mid-stream decoder failure.
pub fn failing_after(
    header: Header,
    frames: u32,
    error: impl Into<String>,
) -> Result<Session, String> {
    let slot = WorkerSlot::acquire().ok_or("Media previews are busy (four active players)")?;
    let slot = Arc::new(slot);
    let worker_slot = slot.clone();
    let cancellation = Cancellation::default();
    let cancelled = cancellation.clone();
    let (sender, receiver) = mpsc::sync_channel(QUEUED_PACKETS);
    let error = error.into();
    let worker = thread::spawn(move || {
        let _slot = worker_slot;
        if send(&sender, Event::Prepared(header), &cancelled).is_err() {
            return;
        }
        let end_tick = header.start_tick.saturating_add(frames).min(header.ticks());
        for tick in header.start_tick..end_tick {
            let frame = Frame {
                tick,
                pixels: vec![(tick % 255) as u8; header.video_bytes()],
                samples: vec![0; crate::media::audio_bytes(header, tick)],
            };
            if send(&sender, Event::Packet(Packet::Frame(frame)), &cancelled).is_err() {
                return;
            }
        }
        let _sent = send(&sender, Event::Failed(error), &cancelled);
    });
    Ok(Session {
        cancellation,
        receiver,
        worker,
        _slot: slot,
    })
}
