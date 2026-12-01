---
id: PRV-26
title: "Audio album art switches immediately without crossfade transition"
status: fixed
severity: P3
area: preview
source_pass: pass1
category: "Parity Gap"
feature_nodes: [preview/preview-panel/media/audio]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: "verified-in-source"
upstream_rune_issues: []
consolidated_ids: []
---

# PRV-26: Audio album art switches immediately without crossfade transition

## Summary

When stepping between audio tracks with different embedded album artwork, `main` crossfades smoothly from the outgoing sleeve artwork to the incoming artwork (`FADE_SECONDS`). On `strata-next`, `media_player/audio/mod.rs` keys the sleeve container directly by `a.id` and swaps the artwork instantaneously with no transition.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `verified-in-source`
- **Evidence**: Verified directly in `crates/strata-components/src/media_player/audio/mod.rs:219-237`: `el().key(format!("{key}-art-{}", a.id))` renders only the single active `Art` with no retained outgoing artwork handle or opacity crossfade animation.

## Reproduction Steps

1. Place two audio tracks (`track1.mp3`, `track2.mp3`) with distinct embedded album cover art in the same folder.
2. Enable animations, preview `track1.mp3`, and click **Next audio file** (`Ctrl+Alt+>`).
3. Observe the album sleeve image transition.

## Expected vs Actual

- **Expected**: Matching `main` (`src/ui/preview/audio/artwork.rs:361`, `FADE_SECONDS`), when animations are enabled and the new track has different album artwork, the sleeve smoothly crossfades from the previous cover to the new cover (skipping the crossfade when animations are disabled or the artwork is identical).
- **Actual**: The album art swaps instantaneously on a single frame.

## Root Cause

- `crates/strata-components/src/media_player/audio/mod.rs:219-237` mounts only the current `Art` (`cover_image(a, side, radius)`) with no outgoing-art state or `Live<f32>` opacity animation in `MediaState`.
- Reference `main`: `src/ui/preview/audio/artwork.rs:361`.

## Proposed Fix

1. Store an optional outgoing `Art` handle and a `Live<f32>` crossfade progress/opacity on `MediaState` (`crates/strata-components/src/media_player/state.rs`).
2. When `set_art` receives a new artwork with a different identity (and `look.animations` is enabled), retain the previous artwork behind/over the incoming sleeve and animate opacity across `FADE_SECONDS`, dropping the outgoing handle when the fade completes.
3. Add a component test verifying crossfade progress advances between distinct tracks when `look.animations == true` and skips when `look.animations == false` or artwork matches.

## Resolution

- Added `FADE_SECONDS` (`0.24` s) album-art crossfade state (`ArtFade`) and `Live<f32>` opacity channels (`art_in`, `art_out`) to `MediaState`, retaining the outgoing cover beneath the incoming cover (avoiding a mid-fade brightness dip) and supporting transitions to/from the no-artwork vinyl record placeholder.
- Skipped crossfading immediately when artwork identity matches, when `look.animations` is disabled (or toggled off mid-fade), or when `MediaState` switches away from `MediaKind::Audio`, and dropped the outgoing `Art` handle and 60 Hz wakeups as soon as the fade settles.
- Carried active audio artwork across consecutive audio viewers in `crates/strata-app/src/preview/media/mod.rs` so stepping between audio tracks crossfades smoothly from the previous cover instead of flashing to the placeholder record.
- Added component and app preview tests covering crossfade progression, outgoing handle disposal, identical artwork skip, reduced-motion skip, rapid mid-fade switches, placeholder transitions, and kind resets.
