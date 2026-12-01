---
id: APP-23
title: "Committed AUR PKGBUILD and .SRCINFO drop GTK4 dependencies while still pointing at GTK4 release v0.9.0"
status: fixed
severity: P2
area: app
source_pass: pass1
category: "Rune Bug"
feature_nodes: [app/packaging/aur]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: verified-in-source
upstream_rune_issues: []
consolidated_ids: []
---

# APP-23: Committed AUR PKGBUILD and .SRCINFO drop GTK4 dependencies while still pointing at GTK4 release v0.9.0

## Summary

`packaging/aur/strata-bin/{PKGBUILD,.SRCINFO}` and `packaging/aur/strata-rc-bin/{PKGBUILD,.SRCINFO}` on `strata-next` dropped `gtk4>=4.12`, `gtksourceview5`, `gstreamer>=1.20`, and `gst-plugins-base` while still targeting `_releasever=0.9.0` (a GTK4 binary!). Because `.github/workflows/publish-aur.yml` automatically publishes changed AUR files upon merge to `main`, merging `strata-next` before cutting the first Rune release would ship broken `0.9.0` AUR packages.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `verified-in-source`
- **Evidence**:
  - `packaging/aur/strata-bin/PKGBUILD:5-25`: `_releasever=0.9.0` with `depends` omitting `gtk4`, `gtksourceview5`, `gstreamer`, and `gst-plugins-base`.
  - Same in `packaging/aur/strata-bin/.SRCINFO:10-21`, `packaging/aur/strata-rc-bin/PKGBUILD:5-25`, and `packaging/aur/strata-rc-bin/.SRCINFO`.
  - Contrast with `install.sh:15-17`, which explicitly retains GTK4 dependencies as a transitional measure until the first Rune release archive is published.
  - `.github/workflows/publish-aur.yml:4-10,53-67` triggers on pushes to `main` touching `packaging/aur/**` and publishes whenever `AUR_PUBLISH_ENABLED == 'true'`.

## Reproduction Steps

1. Inspect `packaging/aur/strata-bin/PKGBUILD` and `packaging/aur/strata-rc-bin/PKGBUILD` on `strata-next`.
2. Notice `_releasever=0.9.0` downloads the GTK4 release binary archive while `depends` lists only Rune runtime dependencies (`gtk4`, `gtksourceview5`, `gstreamer`, `gst-plugins-base` removed).
3. Installing the built `0.9.0` package on a clean Arch system without GTK4 fails at runtime with missing shared libraries (`libgtk-4.so.1`, etc.).

## Expected vs Actual

- **Expected**: Committed AUR `PKGBUILD`/`.SRCINFO` files always list the runtime dependencies required by the `_releasever` binary they currently point to (keeping transitional GTK4 deps until the first Rune release tag is cut, matching `install.sh:15-17`, or gating `publish-aur.yml`).
- **Actual**: Committed AUR packages point to GTK4 `v0.9.0` while declaring Rune-only dependencies, creating a merge hazard via `publish-aur.yml`.

## Root Cause

- `packaging/aur/PKGBUILD.in` was updated for Rune and regenerated into `strata-bin/` and `strata-rc-bin/` prior to cutting a Rune release tag, without retaining transitional GTK4 dependencies or gating `.github/workflows/publish-aur.yml`.

## Proposed Fix

- Either restore the transitional GTK4/SourceView/GStreamer dependencies in `packaging/aur/PKGBUILD.in` (and regenerate `PKGBUILD`/`.SRCINFO`) until the first Rune release tag is published (mirroring `install.sh:15-17`), or revert the committed `strata-bin`/`strata-rc-bin` files to `main`'s `0.9.0` state until the Rune release PR updates `_releasever` and `depends` together.
- Verify with `scripts/update_aur.py --check` and `namcap` before merging `strata-next` to `main`.

## Resolution

- Commit `82c822401` (merged via PR #2891) restored `packaging/aur/PKGBUILD.in`, `packaging/aur/strata-bin/{PKGBUILD,.SRCINFO}`, and `packaging/aur/strata-rc-bin/{PKGBUILD,.SRCINFO}` to match `main`'s GTK4 `v0.9.0` state (`depends` retains `gstreamer>=1.20`, `gst-plugins-base`, `gtk4>=4.12`, and `gtksourceview5`; `optdepends` retains `gst-libav` and `gst-plugins-good`), keeping zero diff against `main` so merging `strata-next` does not trigger `.github/workflows/publish-aur.yml` before the first Rune release is published.
- Added offline regression tests in `scripts/test_update_aur.py` (`test_committed_packages_match_template_and_srcinfo` and `test_committed_gtk4_packages_retain_gtk4_runtime_dependencies`) verifying that committed AUR packages match `PKGBUILD.in` and `.SRCINFO`, and retain GTK4/SourceView/GStreamer runtime dependencies whenever `_releasever` points at a pre-Rune (`<= 1.2.2`) release.
- Verified with `python3 -m unittest discover -s scripts -p 'test_update_aur.py'` and `python3 scripts/update_aur.py --stable 0.9.0 --preview 0.9.0 --check`.
