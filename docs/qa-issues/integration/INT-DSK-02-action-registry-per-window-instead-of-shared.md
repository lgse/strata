---
id: INT-DSK-02
title: "`ActionRegistry` is instantiated per window instead of shared process-wide"
status: fixed
severity: P2
area: integration
source_pass: pass1
category: "Parity Gap"
feature_nodes: [integration/custom-actions]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: verified-in-source
upstream_rune_issues: []
consolidated_ids: []
---

# INT-DSK-02: `ActionRegistry` is instantiated per window instead of shared process-wide

## Summary

Each Strata window creates its own independent `ActionRegistry` instead of sharing a single process-wide registry. When two browser windows are open, creating, editing, toggling, or deleting a custom action in Window 1 does not notify Window 2, leaving Window 2's Settings → Actions, Settings → Keyboard, context menus, and custom-action slots displaying stale state until an async reload completes.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `verified-in-source`
- **Evidence**: Verified in `crates/strata-app/src/custom_actions.rs:121-154`: `CustomActions::ensure_services` instantiates a fresh `ActionRegistry::new(LocalActionStore::new())` per window at line `125`, right next to `let jobs = shared::join();` (line `126`), which properly shares a thread-local `Weak<JobService>` across windows. `crates/strata-app/src/settings_dialog/keyboard.rs:102` also reads the per-window catalog.

## Reproduction Steps

1. Launch Strata and open a second browser window (`Ctrl+N`).
2. In Window 2, open Settings → **Actions** (or Settings → **Keyboard**) so its registry is initialized.
3. In Window 1, open Settings → **Actions** and create, rename, toggle, or delete a custom action.
4. Observe Window 2's Settings → **Actions** list, Settings → **Keyboard** custom-action slot labels, and the first context-menu / slot press in Window 2.
5. Observe that Window 2 does not immediately reflect Window 1's mutations.

## Expected vs Actual

- **Expected**: On `main` (`src/ui/actions.rs:25-49`), `SHARED_REGISTRY` is a thread-local `OnceCell<Rc<ActionRegistry>>` shared across all browser windows, Settings → Actions, and Settings → Keyboard; mutations in one window notify every observer immediately.
- **Actual**: Each window owns a separate `ActionRegistry` created in `CustomActions::ensure_services` (`crates/strata-app/src/custom_actions.rs:125`), so registry observers in sibling windows are never notified of edits made in another window.

## Root Cause

- `crates/strata-app/src/custom_actions.rs:122-137`: `ensure_services` constructs `ActionRegistry::new(LocalActionStore::new())` per `CustomActions` window part instead of joining a process-wide shared instance like `shared::join()` does for `JobService`.
- `crates/strata-app/src/settings_dialog/keyboard.rs:102`: reads slot names from the window's local `custom_actions` service rather than a shared process registry.
- `main` reference: `src/ui/actions.rs:25-49`.

## Proposed Fix

- Share `ActionRegistry` via a thread-local `Weak<ActionRegistry>` in `crates/strata-app/src/custom_actions/shared.rs` (mirroring `JobService`'s `shared::join()` pattern so unit tests remain isolated when all windows drop).
- Observe the shared registry from Settings → Actions and Settings → Keyboard (and trigger `shared_registry(app)` when Settings → Keyboard opens) so slot labels and action lists update immediately across all windows.
- Add a two-window unit test in `crates/strata-app/src/custom_actions/tests.rs` verifying that creating or renaming an action in Window 1 immediately updates Window 2's catalog and slot names.

## Resolution

- Shared `ActionRegistry` process-wide via a thread-local `Weak<ActionRegistry>` (`shared::join_registry` and `shared::loaded_catalog`) in `crates/strata-app/src/custom_actions/shared.rs`, matching `JobService`'s weak-singleton pattern so dropping all windows releases the registry cleanly.
- Updated `CustomActions::ensure_services` and `CustomActions::catalog` in `crates/strata-app/src/custom_actions.rs` to join and read from the shared registry.
- Ensured Settings → Actions and Settings → Keyboard observe the shared registry, wake sibling windows via `host::queues::wake_pending()`, and resync the Settings search index immediately on registry mutations.
- Added multi-window behavioral regression tests in `crates/strata-app/src/custom_actions/tests.rs` and `crates/strata-app/src/settings_dialog/keyboard/tests.rs`.
