// SPDX-License-Identifier: MIT

//! The player's words, in English by default. A host translates them.

use crate::viewers::layout::Position;

#[derive(Clone, Debug)]
pub struct Labels {
    /// The timeline slider's name.
    pub timeline: String,
    /// The play button's name in the audio and video views.
    pub play: String,
    pub play_tooltip: String,
    pub previous_video: String,
    pub next_video: String,
    pub previous_audio: String,
    pub next_audio: String,
    pub previous_video_tooltip: String,
    pub next_video_tooltip: String,
    pub previous_audio_tooltip: String,
    pub next_audio_tooltip: String,
    /// The mute button's accessible name.
    pub mute: String,
    /// The mute button's tooltip, `{keys}` the shortcut.
    pub mute_tooltip: String,
    /// The volume slider's name.
    pub volume: String,
    pub video_frame: String,
    pub spectrum: String,
    pub artwork: String,
    /// `{elapsed} of {duration}`: the timeline's spoken value.
    pub value: String,
    /// The total when the duration isn't known.
    pub unknown_total: String,
    pub fps: String,
    pub mono: String,
    pub stereo: String,
    pub channels: String,
    pub captions: String,
    pub captions_many: String,
    /// The audio caption from tags: `Track {track} of {total}`, or `Track {track}`.
    pub track_of: String,
    pub track: String,
    pub position: fn(Position) -> String,
}

impl Default for Labels {
    fn default() -> Self {
        Labels {
            timeline: "Playback position".into(),
            play: "Play or pause".into(),
            play_tooltip: "Play/Pause ({keys})".into(),
            previous_video: "Previous video".into(),
            next_video: "Next video".into(),
            previous_audio: "Previous audio file".into(),
            next_audio: "Next audio file".into(),
            previous_video_tooltip: "Previous video ({keys})".into(),
            next_video_tooltip: "Next video ({keys})".into(),
            previous_audio_tooltip: "Previous audio file ({keys})".into(),
            next_audio_tooltip: "Next audio file ({keys})".into(),
            mute: "Mute / unmute".into(),
            mute_tooltip: "Mute/unmute ({keys})".into(),
            volume: "Volume".into(),
            video_frame: "Video frame".into(),
            spectrum: "Audio spectrum".into(),
            artwork: "Album art".into(),
            value: "{elapsed} of {duration}".into(),
            unknown_total: "--:--".into(),
            fps: "{rate} fps".into(),
            mono: "Mono".into(),
            stereo: "Stereo".into(),
            channels: "{channels} ch".into(),
            captions: "CC".into(),
            captions_many: "CC ×{count}".into(),
            track_of: "Track {track} of {total}".into(),
            track: "Track {track}".into(),
            position: Position::caption,
        }
    }
}

/// `template` with `{keys}` replaced, or with " ({keys})" dropped when there are none.
pub(crate) fn with_keys(template: &str, keys: Option<&str>) -> String {
    match keys {
        Some(k) => template.replace("{keys}", k),
        None => template.replace(" ({keys})", "").replace("{keys}", ""),
    }
}
