---
id: INT-10X-21
title: "g - flashes 'Unpinned …' before async save completes; g + flashes truncated 'Pinned “Name” as ' when GO is unbound"
status: fixed
severity: P2
area: integration
source_pass: pass1
category: "Main Bug (Still Present)"
feature_nodes: [integration/10xer-mode/places]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: verified-in-source
upstream_rune_issues: []
consolidated_ids: []
---

# INT-10X-21: `g -` flashes `"Unpinned …"` before async save completes; `g +` flashes truncated `"Pinned “Name” as "` when `GO` is unbound

## Summary

Two pin/unpin feedback bugs present in `main` were ported verbatim into `strata-next`: (1) `g -` immediately flashes `"Unpinned “Name”"` before the asynchronous `bookmarks::update` write finishes, producing a false success message if writing fails (whereas `g +` properly waits for `Ok(_)` before flashing); and (2) `g +` formats `"Pinned “%{name}” as %{keys}"` for pins in slots 1–9 without checking if `key_catalog::digit_label(PIN_NUMBERS, ...)` is empty, producing a truncated `"Pinned “Name” as "` flash when `go` / `PIN_NUMBERS` is unbound.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `verified-in-source`
- **Evidence**:
  - `crates/strata-app/src/tenxer/go.rs:240-245`: on `(false, PinState::Pinned)`, calls `remove_pin(app.tenxer.later.clone(), location)` and immediately calls `app.tenxer.flash.show(rust_i18n::t!("Unpinned “%{name}”", name = name), tx)` before the async `bookmarks::update` completes.
  - `crates/strata-app/src/tenxer/go.rs:292-308` (`pinned_feedback`): formats `"Pinned “%{name}” as %{keys}"` whenever `slot` is `Some(index)` (`index < 9`), even when `key_catalog::digit_label(PIN_NUMBERS, (index + 1) as u8)` returns an empty string.

## Reproduction Steps

1. **Optimistic `g -` flash**:
   1. Pin a folder in the sidebar, then make `~/.config/gtk-3.0/bookmarks` (or its parent directory) read-only so `bookmarks::update` returns `Err`.
   2. Focus the pinned folder in 10xer mode and press `g` then `-`.
   3. Observe the footer immediately flashes `"Unpinned “<name>”"`, followed by an `"Unable to update pinned folders"` error dialog while the pin remains in the sidebar.
2. **Truncated `g +` flash**:
   1. Unbind the `go` chord / `PIN_NUMBERS` shortcut in keymap settings so `key_catalog::digit_label(PIN_NUMBERS, ...)` returns `""`, and pin a folder in slots 1–9 via `g +` (or rebound equivalent).
   2. Observe the footer flash reads `"Pinned “<name>” as "` with a dangling trailing `"as "`.

## Expected vs Actual

- **Expected**:
  1. `g -` flashes `"Unpinned “<name>”"` only inside `remove_pin`'s `Ok(_)` completion callback (matching `save_pin`'s error handling).
  2. `g +` falls back to `"Pinned “<name>”"` whenever `key_catalog::digit_label(PIN_NUMBERS, ...)` is empty.
- **Actual**: Both `main` (`src/ui/browser/file_commands.rs:713-720`, `src/ui/window/keyboard/chords.rs:394-399`) and `strata-next` (`crates/strata-app/src/tenxer/go.rs:240-245, 292-308`) flash `"Unpinned …"` optimistically and emit truncated `"Pinned “<name>” as "` when the digit label is empty.

## Root Cause

- `crates/strata-app/src/tenxer/go.rs:240-245` flashes immediately instead of passing `name` into `remove_pin` (`lines 310-333`) and flashing on `Ok(_)`.
- `crates/strata-app/src/tenxer/go.rs:292-308` (`pinned_feedback`) checks only `slot < 9` without `.filter(|keys| !keys.is_empty())` on `key_catalog::digit_label(PIN_NUMBERS, (index + 1) as u8)`.
- Reference `main`: `src/ui/browser/file_commands.rs:713-720`, `src/ui/window/keyboard/chords.rs:394-399`.

## Proposed Fix

- Pass `name: String` into `remove_pin` in `crates/strata-app/src/tenxer/go.rs` and move `app.tenxer.flash.show(rust_i18n::t!("Unpinned “%{name}”", name = name), tx)` into the `Ok(_)` arm of `bookmarks::update`'s completion callback (removing the eager flash at `lines 242-244`).
- In `pinned_feedback` (`tenxer/go.rs:292-308`), bind `let keys = key_catalog::digit_label(PIN_NUMBERS, (index + 1) as u8);` and fall back to `rust_i18n::t!("Pinned “%{name}”", name = name)` when `keys.is_empty()`.
- Add unit tests verifying (1) failed `bookmarks::update` on `g -` does not flash `"Unpinned …"`, and (2) `pinned_feedback` with an empty digit label returns `"Pinned “Name”"` without trailing `" as "`.

## Resolution

- Deferred the `"Unpinned “%{name}”"` flash in `crates/strata-app/src/tenxer/go.rs` by passing `name` into `remove_pin` and flashing only inside `bookmarks::update`'s `Ok(_)` completion arm (leaving `Err` to show the `"Unable to update pinned folders"` error dialog without a false success flash).
- Updated `pinned_feedback` in `crates/strata-app/src/tenxer/go.rs` to filter out empty `key_catalog::digit_label(PIN_NUMBERS, ...)` results so pinning falls back to `"Pinned “%{name}”"` when `go` / `PIN_NUMBERS` is unbound.
- Added behavioral tests in `crates/strata-app/src/tenxer/go/tests.rs` covering deferred/error-suppressed `g -` unpin feedback and bound/rebound/unbound `pinned_feedback`.
