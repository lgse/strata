---
id: BRW-VIEW-05
title: "Disk thumbnail persistence runs synchronously inside the render worker instead of an async bounded queue"
status: fixed
severity: P2
area: browser
source_pass: pass1
category: "Parity Gap"
feature_nodes: [browser/thumbnails/cache]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: "verified-in-source"
upstream_rune_issues: []
consolidated_ids: []
---

# BRW-VIEW-05: Disk thumbnail persistence runs synchronously inside the render worker instead of an async bounded queue

## Summary

In `main`, rendered thumbnails are delivered to the UI immediately and persisted to the FreeDesktop disk cache asynchronously via a bounded 32-entry drop-oldest queue so slow storage never delays display or occupies render worker slots. In `strata-next`, `render_file()` calls `thumbnail_cache::store(...)` synchronously before decoding and returning the thumbnail, blocking both display and render concurrency on slow or saturated disks.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `verified-in-source`
- **Evidence**: Verified in `crates/strata-app/src/thumbnails/mod.rs:397-420` at `8c235cb5c`: inside `gio::spawn_blocking`, lines 413–415 execute `thumbnail_cache::store(&path, mtime, &rendered.png)` synchronously before line 416 (`made(rendered, edge)`), and `render()` at lines 392–394 only frees the pool slot (`pool.count(kind, false)`) and calls `done(made)` after `render_file` completes.

## Reproduction Steps

1. Point `XDG_CACHE_HOME` at a slow or I/O-throttled filesystem (e.g., USB flash drive, FUSE delay mount, or heavily loaded disk).
2. Open a directory with many uncached images in Icons view.
3. Observe that thumbnails do not paint until `thumbnail_cache::store` finishes re-decoding via `gdk_pixbuf::PixbufLoader`, rescaling, re-encoding PNG, and performing an atomic write + `chmod`, and render slots remain occupied throughout disk I/O.

## Expected vs Actual

- **Expected** (`main` `src/ui/thumbnail/persist.rs:15-84`, `src/ui/thumbnail/jobs.rs:279-281`): The decoded texture reaches the UI first, the render slot is freed promptly, and disk cache writes are handed to a bounded 32-entry asynchronous queue that drops the oldest pending write under backpressure.
- **Actual**: `thumbnail_cache::store(&path, mtime, &rendered.png)` runs synchronously inside `render_file` before `made(rendered, edge)` returns, delaying thumbnail display and holding render concurrency during disk I/O.

## Root Cause

- `crates/strata-app/src/thumbnails/mod.rs:405-419` (`render_file`): invokes `thumbnail_cache::store(&path, mtime, &rendered.png)` inline inside the render blocking task before returning `made(rendered, edge)`.
- `main`'s bounded async persistence worker (`src/ui/thumbnail/persist.rs`, `MAX_PERSIST_QUEUE = 32`) was not ported to `crates/strata-app/src/thumbnails/`.

## Proposed Fix

- Port `main`'s bounded async persist queue (`MAX_PERSIST_QUEUE = 32`, drop-oldest on overflow) into `crates/strata-app/src/thumbnails/persist.rs`.
- In `render_file()`, decode the PNG for UI display first and enqueue `(path, mtime, rendered.png)` onto the async persistence queue without blocking `render_file`'s return or holding the render pool slot.
- Add a unit test verifying bounded queue backpressure (oldest entry dropped past 32) and confirming thumbnail delivery is decoupled from slow disk persistence.

## Resolution

- Added `crates/strata-app/src/thumbnails/persist.rs` with a process-wide bounded async persistence queue (`MAX_PERSIST_QUEUE = 32`, drop-oldest on overflow) drained off the render worker by a single background `gio::spawn_blocking` consumer.
- Updated `render_file()` in `crates/strata-app/src/thumbnails/mod.rs` to decode the rendered PNG for UI display first and enqueue `(path, mtime, png)` onto `persist::enqueue` only when decoding succeeds, returning immediately so neither thumbnail delivery nor render pool slots wait on disk persistence.
- Added behavioral unit tests in `crates/strata-app/src/thumbnails/persist/tests.rs` covering 32-entry drop-oldest backpressure, pump restart after idle, immediate delivery and render slot release while disk persistence is blocked, and asynchronous FreeDesktop disk cache writes (skipping corrupt PNG payloads).
