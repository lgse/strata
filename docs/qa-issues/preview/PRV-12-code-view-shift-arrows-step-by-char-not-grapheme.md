---
id: PRV-12
title: "CodeView Shift+Left/Shift+Right steps by Unicode scalar (char) instead of grapheme cluster"
status: fixed
severity: P2
area: preview
source_pass: pass1
category: "Rune Bug"
feature_nodes: [preview/preview-panel/documents]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: "verified-in-source"
upstream_rune_issues: []
consolidated_ids: []
---

# PRV-12: CodeView Shift+Left/Shift+Right steps by Unicode scalar (char) instead of grapheme cluster

## Summary

In `CodeView`, keyboard text selection stepping with `Shift+Left` and `Shift+Right` moves by Rust `char` (Unicode scalar value) boundaries instead of extended grapheme cluster boundaries. Stepping across ZWJ emoji sequences, skin-tone modifiers, or base characters with combining diacritical marks splits single visual characters in half.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `verified-in-source`
- **Evidence**: Verified in `crates/strata-components/src/code_view/caret.rs:91-105`: `prev_char` uses `text[..clamped].char_indices().next_back()` and `next_char` uses `text[clamped..].chars().next()`.

## Reproduction Steps

1. Create a UTF-8 text file containing multi-codepoint grapheme clusters such as `👨‍👩‍👧‍👦`, `👍🏽`, and `e\u{0301}` (e + combining acute accent).
2. Preview the file in `CodeView` and focus the preview body.
3. Use `Shift+Right` / `Shift+Left` to step across the emoji and combining-accent characters, then press `Ctrl+C`.

## Expected vs Actual

- **Expected**: Matching `main` (`src/ui/virtual_preview/keyboard.rs`, `features/preview/preview-panel/documents/index.md` Behavior #36), a single `Shift+Right` or `Shift+Left` steps across an entire extended grapheme cluster (`👨‍👩‍👧‍👦`, `👍🏽`, `é`) as one atomic character.
- **Actual**: Each `Shift+Right` / `Shift+Left` advances by one Unicode scalar (`char`), requiring 7 presses to cross `👨‍👩‍👧‍👦` or 2 presses to cross `e\u{0301}`, leaving partial-grapheme selections (such as a bare combining mark or broken ZWJ sequence).

## Root Cause

- `crates/strata-components/src/code_view/caret.rs:91-105`:
  - `prev_char(text, at)` finds the previous `char_indices()` byte offset rather than the previous extended grapheme boundary.
  - `next_char(text, at)` advances by `ch.len_utf8()` for a single `char` rather than the next extended grapheme boundary.
- Reference `main`: `src/ui/virtual_preview/keyboard.rs`.

## Proposed Fix

1. Replace scalar stepping in `crates/strata-components/src/code_view/caret.rs:91-105` (`prev_char` / `next_char`, or rename to `prev_grapheme` / `next_grapheme`) with `unicode_segmentation::UnicodeSegmentation::grapheme_indices(true)` (or `GraphemeCursor` for O(1) backward/forward boundary lookup without scanning the whole line from byte 0).
2. Ensure `prev_word` / `next_word` still respect grapheme boundaries when starting or ending inside a combining-mark sequence.
3. Add unit tests in `crates/strata-components/src/code_view/` stepping forward and backward across `👨‍👩‍👧‍👦`, `👍🏽`, flag emoji `🇨🇭`, and `e\u{0301}`.

## Resolution

Replaced scalar (`char`) stepping in `crates/strata-components/src/code_view/caret.rs` with extended grapheme cluster stepping via `unicode_segmentation::GraphemeCursor` and `UnicodeSegmentation`:

- Replaced `prev_char` / `next_char` with `prev_grapheme` / `next_grapheme` for horizontal caret movement and `Shift+Left` / `Shift+Right` selection.
- Updated `prev_word` / `next_word` (`Ctrl+Shift+Left` / `Ctrl+Shift+Right`) to classify and step by extended grapheme clusters so combining-mark sequences stay attached to their words and emoji clusters are never split.
- Updated `line_bounds`, `step_line` (`Shift+Up` / `Shift+Down`), and `CodeState::apply_caret_inner` to count columns by grapheme cluster and snap arbitrary byte offsets safely to extended grapheme boundaries.
- Added behavioral tests in `crates/strata-components/src/code_view/tests/caret.rs` covering ZWJ emoji (`👨‍👩‍👧‍👦`), skin-tone modifiers (`👍🏽`), regional-indicator flags (`🇨🇭`, `🇯🇵`), combining marks (`e\u{0301}`), CRLF line breaks, vertical column clamping, and arbitrary byte-offset safety.
