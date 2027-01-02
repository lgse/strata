// SPDX-License-Identifier: MIT

//! PCM audio output wrapper that compiles out `rune/media` when `previews` is disabled.

#[cfg_attr(
    not(feature = "previews"),
    expect(dead_code, reason = "constructed only when rune/media is enabled")
)]
pub(super) enum PushError {
    Full,
    DeviceLost,
    Other,
}

#[cfg(feature = "previews")]
mod imp {
    use std::time::Duration;

    use rune::{
        AudioEvent, AudioOutput, AudioOutputError, AudioOutputSpec, AudioOutputState,
        AudioPushError, SampleFormat,
    };
    use strata_preview::media;

    use super::PushError;

    /// Interleaved stereo PCM emitted by the sandboxed decoder (48 kHz S16LE).
    const CHANNELS: u16 = 2;
    /// Lookahead buffered in the PCM sink: covers the first record's lead plus presentation slack.
    const LOOKAHEAD: Duration = Duration::from_micros(
        (media::AUDIO_LEAD_TICKS as u64 + 12) * 1_000_000 / media::FPS as u64,
    );

    pub(in crate::preview::media) struct AudioSink(AudioOutput);

    impl AudioSink {
        pub(in crate::preview::media) fn open(
            volume: f32,
            muted: bool,
        ) -> Result<Self, AudioOutputError> {
            let spec = AudioOutputSpec::new(SampleFormat::I16, media::SAMPLE_RATE as u32, CHANNELS)
                .app_name("Strata")
                .stream_name("Media preview")
                .buffer_duration(LOOKAHEAD)
                .volume(volume)
                .muted(muted);
            let output = if cfg!(test) {
                AudioOutput::open_silent(spec)?
            } else {
                AudioOutput::open(spec.clone()).or_else(|error| {
                    tracing::debug!(%error, "unable to open system audio output; using silent sink");
                    AudioOutput::open_silent(spec)
                })?
            };
            Ok(Self(output))
        }

        pub(in crate::preview::media) fn is_device_lost(&self) -> bool {
            matches!(self.0.state(), AudioOutputState::DeviceLost(_))
        }

        pub(in crate::preview::media) fn is_draining_or_ended(&self) -> bool {
            matches!(
                self.0.state(),
                AudioOutputState::Draining | AudioOutputState::Ended
            )
        }

        pub(in crate::preview::media) fn is_ended(&self) -> bool {
            self.0.state() == AudioOutputState::Ended
        }

        pub(in crate::preview::media) fn free_bytes(&self) -> usize {
            self.0.free_bytes()
        }

        pub(in crate::preview::media) fn heard_frames(&self) -> u64 {
            self.0.heard_frames()
        }

        pub(in crate::preview::media) fn heard_duration(&self) -> Duration {
            self.0.heard_duration()
        }

        pub(in crate::preview::media) fn play(&self) {
            self.0.play();
        }

        pub(in crate::preview::media) fn pause(&self) {
            self.0.pause();
        }

        pub(in crate::preview::media) fn flush(&self) {
            self.0.flush();
        }

        pub(in crate::preview::media) fn finish(&self) {
            self.0.finish();
        }

        pub(in crate::preview::media) fn set_volume(&self, volume: f32) {
            self.0.set_volume(volume);
        }

        pub(in crate::preview::media) fn set_muted(&self, muted: bool) {
            self.0.set_muted(muted);
        }

        #[cfg(test)]
        pub(in crate::preview::media) fn volume(&self) -> f32 {
            self.0.volume()
        }

        #[cfg(test)]
        pub(in crate::preview::media) fn muted(&self) -> bool {
            self.0.muted()
        }

        pub(in crate::preview::media) fn push_bytes(
            &self,
            bytes: &[u8],
        ) -> Result<usize, PushError> {
            self.0.push_bytes(bytes).map_err(|error| match error {
                AudioPushError::Full => PushError::Full,
                AudioPushError::DeviceLost => PushError::DeviceLost,
                _ => PushError::Other,
            })
        }

        pub(in crate::preview::media) fn take_device_lost(&self) -> Option<String> {
            let mut lost = None;
            for event in self.0.take_events() {
                if let AudioEvent::DeviceLost(reason) = event {
                    lost = Some(reason);
                }
            }
            lost
        }
    }
}

#[cfg(not(feature = "previews"))]
mod imp {
    use std::time::Duration;

    use super::PushError;

    pub(in crate::preview::media) enum AudioSink {}

    impl AudioSink {
        pub(in crate::preview::media) fn open(
            _volume: f32,
            _muted: bool,
        ) -> Result<Self, &'static str> {
            Err("audio output is disabled when the `previews` feature is off")
        }

        pub(in crate::preview::media) fn is_device_lost(&self) -> bool {
            match *self {}
        }

        pub(in crate::preview::media) fn is_draining_or_ended(&self) -> bool {
            match *self {}
        }

        pub(in crate::preview::media) fn is_ended(&self) -> bool {
            match *self {}
        }

        pub(in crate::preview::media) fn free_bytes(&self) -> usize {
            match *self {}
        }

        pub(in crate::preview::media) fn heard_frames(&self) -> u64 {
            match *self {}
        }

        pub(in crate::preview::media) fn heard_duration(&self) -> Duration {
            match *self {}
        }

        pub(in crate::preview::media) fn play(&self) {
            match *self {}
        }

        pub(in crate::preview::media) fn pause(&self) {
            match *self {}
        }

        pub(in crate::preview::media) fn flush(&self) {
            match *self {}
        }

        pub(in crate::preview::media) fn finish(&self) {
            match *self {}
        }

        pub(in crate::preview::media) fn set_volume(&self, _volume: f32) {
            match *self {}
        }

        pub(in crate::preview::media) fn set_muted(&self, _muted: bool) {
            match *self {}
        }

        pub(in crate::preview::media) fn push_bytes(
            &self,
            _bytes: &[u8],
        ) -> Result<usize, PushError> {
            match *self {}
        }

        pub(in crate::preview::media) fn take_device_lost(&self) -> Option<String> {
            match *self {}
        }
    }
}

pub(super) use imp::AudioSink;
