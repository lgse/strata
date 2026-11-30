---
id: INT-10X-19
title: "Folder picker prompts (go ›, move to ›, copy to ›, extract to ›) omit 'N of M' candidate position in the footer"
status: fixed
severity: P2
area: integration
source_pass: pass1
category: "Parity Gap"
feature_nodes: [integration/10xer-mode/places]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: reproduced-live
upstream_rune_issues: []
consolidated_ids: []
---

# INT-10X-19: Folder picker prompts (`go ›`, `move to ›`, `copy to ›`, `extract to ›`) omit `"N of M"` candidate position in the footer

## Summary

In `main`, every 10xer footer prompt with more than one candidate (`go ›`, `jump ›`, `recent ›`, `move to ›`, `copy to ›`, `extract to ›`) displays the `"N of M"` candidate position readout in the footer. In `strata-next`, `PromptKind::spec` sets `position: self.picks_history()`, restricting `"N of M"` strictly to `jump ›` (`z`) and `recent ›` (`Z`) and omitting it on all four folder-picker prompts (`go ›`, `move to ›`, `copy to ›`, `extract to ›`).

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live`
- **Evidence**:
  - Live QA (`ver-int-10x`, Columns view, `tenxer_mode = true`): opening `go ›` (`{"key":"g"}`, `{"key":"space"}`) and typing `{"type":"./"}` displayed 8 candidates (`list-box-option#prompt-option-0` through `#prompt-option-7` inside `list-box#prompt-candidates`), yet `group#footer` contained only `group#prompt` → `combo-box#prompt-combo` → `text-input#prompt-field` with no `"1 of 8"` position readout.
  - Source verified at `crates/strata-app/src/tenxer/prompts/spec.rs:91-98` (`position: self.picks_history()`).

## Reproduction Steps

1. Start `strata --qa` in 10xer mode (`--pref tenxer_mode=true`) in a directory with at least 2 subfolders.
2. Press `{"key":"g"}`, `{"key":"space"}` to open `go ›` (or `M`, `C`, or `; E` on an archive) and type `{"type":"./"}`.
3. Inspect the footer (`{"query":"tree"}`) while `list-box#prompt-candidates` lists ≥2 folder options.
4. Observe that no `"1 of N"` candidate position label is rendered (compare with `z` / `Z`, which render `"1 of N"`).

## Expected vs Actual

- **Expected**: Matching `main` (`src/ui/window/keyboard/prompts.rs:714-715, 762-779`), all folder-picker prompts (`go ›`, `move to ›`, `copy to ›`, `extract to ›`) display `"N of M"` in the footer whenever more than one candidate is listed, updating as the user cycles candidates with `Tab`/`Down`/`Up`.
- **Actual**: Only `jump ›` (`z`) and `recent ›` (`Z`) display `"N of M"`; all four folder-picker prompts omit the position readout.

## Root Cause

- `crates/strata-app/src/tenxer/prompts/spec.rs:91-98` (`PromptKind::spec`):
  ```rust
  PromptSpec {
      label: self.label(),
      name: self.name(),
      undo: self != Self::Go,
      arrows,
      legend,
      position: self.picks_history(),
  }
  ```
- Setting `position: self.picks_history()` excludes `PromptKind::Go`, `MoveTo`, `CopyTo`, and `ExtractTo` (`self.picks_folder()`).
- Reference `main`: `src/ui/window/keyboard/prompts.rs:714-715, 762-779`.

## Proposed Fix

- Change line `97` of `crates/strata-app/src/tenxer/prompts/spec.rs` from `position: self.picks_history(),` to `position: self.picks_history() || self.picks_folder(),`.
- Add a test in `crates/strata-app/src/tenxer/prompts/tests.rs` opening `go ›` with ≥2 folder candidates and asserting `"1 of N"` appears and updates to `"2 of N"` on `Down`/`Tab`.

## Resolution

- Enabled `position` on folder-picker prompts (`self.picks_history() || self.picks_folder()` in `crates/strata-app/src/tenxer/prompts/spec.rs` and `PromptSpec::picker` in `crates/strata-components/src/filter_bar/prompt/spec.rs`).
- Matched `main` in `FooterPrompt::hint` (`crates/strata-components/src/filter_bar/prompt/view.rs`) so `"N of M"` renders only when `n > 1` (hiding for 0 or 1 candidate), and cleared stale hints when stepping between candidates in `PromptState::step` (`crates/strata-components/src/filter_bar/prompt/state.rs`).
- Added unit and offscreen regression tests in `crates/strata-components/src/filter_bar/tests/prompt.rs` and `crates/strata-app/src/tenxer/prompts/tests.rs`.
