---
id: INT-DSK-17
title: "URL download with known `Content-Length` renders an indeterminate spinner instead of a circular progress ring"
status: fixed
severity: P3
area: integration
source_pass: pass1
category: "Parity Gap"
feature_nodes: [integration/portal-file-chooser/url-download]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: verified-in-source
upstream_rune_issues: []
consolidated_ids: []
---

# INT-DSK-17: URL download with known `Content-Length` renders an indeterminate spinner instead of a circular progress ring

## Summary

When downloading an `http(s)://` URL with a known `Content-Length` in the file chooser, the bottom-left progress indicator renders an indeterminate spinning icon instead of a determinate circular progress ring filled proportionally to `downloaded / total`. Progress percentage is currently exposed only via the accessible `a11y_value`, giving sighted users no visual completion feedback.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `verified-in-source`
- **Evidence**: Verified in `crates/strata-app/src/chooser/view.rs:434-451`: `build_download_progress` matches `Some(_)` on `progress.fraction` (ignoring the fraction value) and embeds `Spinner::new().size(16.0).build(kit).a11y_hidden()` inside `el().key("chooser-download-ring").role("progressbar")` (lines `437-449`), visually identical to the `None` (unknown-size) branch at line `450`.

## Reproduction Steps

1. Start a throttled local HTTP server serving a file with an explicit `Content-Length` header.
2. Open a portal **OpenFile** chooser, paste the `http://127.0.0.1:<port>/file` URL into the `Name` field, and press `Enter`.
3. Observe the bottom-left progress indicator beside the download cancel button while the file downloads.
4. Observe an indeterminate `Spinner` instead of a determinate circular progress arc filling from 0% to 100%.

## Expected vs Actual

- **Expected**: Per `features/integration/portal-file-chooser/url-download.md` (`lgse/strata#1285`) and `main` (`src/ui/chooser/download.rs:40-85, 137-144`), known-size downloads draw a determinate circular progress ring proportional to `progress.fraction` (`downloaded / total`), switching to an indeterminate spinner only when total size is unknown (`progress.fraction == None`).
- **Actual**: `crates/strata-app/src/chooser/view.rs:436-451` discards the `fraction` value visually (`Some(_)`) and renders `Spinner::new().size(16.0)` in both branches.

## Root Cause

- `crates/strata-app/src/chooser/view.rs:436-451`:
  ```rust
  let indicator = match progress.fraction {
      Some(_) => {
          let mut bar = el()
              .key("chooser-download-ring")
              .role("progressbar")
              ...
              .child(Spinner::new().size(16.0).build(kit).a11y_hidden());
          ...
          bar
      }
      None => Spinner::new().size(16.0).build(kit),
  };
  ```
- `main` reference: `src/ui/chooser/download.rs:40-85, 137-144` (Cairo arc ring `DrawingArea`).

## Proposed Fix

- Add a determinate circular progress ring element (e.g., via Rune vector/canvas/SVG arc drawing using `progress.fraction.clamp(0.0, 1.0)` with track and accent stroke colors matching `kit.c`) and render it in the `Some(fraction)` branch of `build_download_progress` (`crates/strata-app/src/chooser/view.rs:437-449`), keeping `Spinner` for `None`.
- Also expose `range_value(fraction * 100.0, 0.0, 100.0)` alongside `a11y_value` on `"chooser-download-ring"` for richer assistive-technology progress reporting.
- Verify with a local HTTP server fixture sending `Content-Length` vs chunked transfer encoding.

## Resolution

Replaced the indeterminate `Spinner` in the `Some(fraction)` branch of `build_download_progress` (`crates/strata-app/src/chooser/view.rs`) with a determinate `20×20` circular progress ring drawn with Rune vector `canvas` strokes (`kit.c.icon_accent`, 2 pt round-capped stroke, full circular track at 20% opacity, and clockwise progress arc from 12 o'clock proportional to the clamped finite fraction, using a closed circle at `1.0` to avoid 360-degree degeneracy). Exposed `range_value(percent, 0.0, 100.0)` alongside `a11y_value` on `"chooser-download-ring"`, preserved `Spinner` for unknown-size (`None`) downloads, and added behavioral tests in `crates/strata-app/src/chooser/tests/download_progress.rs`.
