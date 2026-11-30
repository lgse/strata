---
id: SET-20
title: "Diagnostics Audio playback check reports Warning (\"This check couldn't run.\") instead of Problem when no audio sink is available"
status: fixed
severity: P2
area: settings
source_pass: pass1
category: "Rune Bug"
feature_nodes: [settings/diagnostics]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: "verified-in-source"
upstream_rune_issues: []
consolidated_ids: []
---

# SET-20: Diagnostics Audio playback check reports Warning ("This check couldn't run.") instead of Problem when no audio sink is available

## Summary

When PulseAudio, PipeWire, and ALSA are unavailable so audio playback genuinely fails, Settings → Diagnostics reports the `Audio playback` check as a **Warning** (`"This check couldn't run."`) and discards the underlying error message, instead of reporting a **Problem** explaining that no audio output is available along with the diagnostic error detail.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `verified-in-source` (also confirmed live in Pass 2 `qa2-set` Diagnostics run)
- **Evidence**:
  - `crates/strata-app/src/settings_dialog/diagnostics/runner.rs:215-223`:
    ```rust
    fn probe_audio_backend() -> rune::AudioBackend {
        ...
        match rune::AudioOutput::open(spec) {
            Ok(output) => output.backend(),
            Err(_) => rune::AudioBackend::Silent,
        }
    }
    ```
    Rune's `AudioOutput::open()` returns a structured `Result<AudioOutput, AudioOutputError>` (`OpenFailed("PulseAudio: ...; ALSA: ...")`), which `probe_audio_backend()` discards into `AudioBackend::Silent`.
  - `crates/strata-app/src/settings_dialog/diagnostics/checks.rs:445-461`:
    ```rust
    pub(super) fn audio_playback(backend: AudioBackend) -> Check {
        match backend {
            AudioBackend::PulseAudio => ...,
            AudioBackend::Alsa => ...,
            _ => Check::not_run(CheckId::AudioPlayback),
        }
    }
    ```
    Maps `AudioBackend::Silent` to `Check::not_run` (rendered as Warning `"This check couldn't run."`).

## Reproduction Steps

1. Run Strata in an environment without an accessible PulseAudio/PipeWire/ALSA sink (such as the headless QA container).
2. Open Settings (`Ctrl+,`) → `Diagnostics` → run diagnostics checks.
3. Inspect the `Audio playback` result row and the copied diagnostics report: it shows `Warning` / `"This check couldn't run."` with no backend error details.

## Expected vs Actual

- **Expected**: When no audio sink can be opened, `Audio playback` reports `Status::Problem` with a localized explanation that no audio output is available and attaches the underlying `AudioOutput::open()` error detail (`main`: `src/services/diagnostics.rs`, `lgse/strata#1735`).
- **Actual**: `Audio playback` reports `Warning` (`"This check couldn't run."`) and swallows the `AudioOutputError` details completely.

## Root Cause

- `crates/strata-app/src/settings_dialog/diagnostics/runner.rs:215-223`: `probe_audio_backend()` returns `rune::AudioBackend` instead of `Result<rune::AudioBackend, String>`, collapsing `Err(error)` into `AudioBackend::Silent`.
- `crates/strata-app/src/settings_dialog/diagnostics/checks.rs:445-461`: `audio_playback()` maps any non-`PulseAudio`/non-`Alsa` variant to `Check::not_run(CheckId::AudioPlayback)`.
- `main` reference: `src/services/diagnostics.rs` (`lgse/strata#1735`).

## Proposed Fix

1. Change `probe_audio_backend()` in `crates/strata-app/src/settings_dialog/diagnostics/runner.rs:215-223` to return `Result<rune::AudioBackend, String>` preserving `error.to_string()`.
2. Update `audio_playback()` in `crates/strata-app/src/settings_dialog/diagnostics/checks.rs:445-461` (and `Finding` in `format.rs`) to emit `Check::problem(CheckId::AudioPlayback, ...)` with a localized finding message and the error detail on `Err(detail)` or `Ok(AudioBackend::Silent)`.
3. Add unit tests in `settings_dialog::diagnostics` covering `Ok(PulseAudio)`, `Ok(Alsa)`, `Ok(Silent)`, and `Err(detail)` outcomes.

## Resolution

Updated `probe_audio_backend()` in `crates/strata-app/src/settings_dialog/diagnostics/runner.rs` to return `Result<rune::AudioBackend, String>` preserving the `AudioOutput::open()` error text, and updated `audio_playback()` in `checks.rs` plus `Finding::NoAudioOutput` in `format.rs` (localized across all 13 catalogs in `data/locales/`) to report `Status::Problem` ("No audio output is available.") with the error detail attached when audio output cannot be opened or resolves to `AudioBackend::Silent`. Added unit test coverage for `PulseAudio`, `Alsa`, `Silent`, and error detail formatting in `crates/strata-app/src/settings_dialog/diagnostics/tests.rs`.
