# ISSUE-015: Main `strata` process calls `gdk_pixbuf::PixbufLoader` in `thumbnail_cache.rs`, spawning persistent `bwrap ... glycin-image-rs` children and violating preview sandbox policy

- **Status:** Open
- **Severity:** P2
- **Category:** Sandbox boundary
- **Area / Feature node(s):** `browser/thumbnails`, `browser/thumbnails/cache`
- **Reproduced at:** `strata-next` @ `fa1f933b8fdb5e2f36e9e9a44954df4e14fcb6a0`
- **Reproduction tools:** `./scripts/qa-drive.sh`
- **Origin QA sweep:** `09-preview` (out-of-scope observation → `03-browser-2`)

## Summary

`crates/strata-fs/src/adapters/thumbnail_cache.rs` (`normalize_to_canonical`) invokes `gdk_pixbuf::PixbufLoader::new()` and `Pixbuf::save_to_bufferv("png", ...)` directly inside the unsandboxed main `strata` process whenever a thumbnail or local image/PDF preview is persisted to `$XDG_CACHE_HOME/thumbnails/large`. On systems with `gdk-pixbuf2` 2.44+ (including the pinned Arch container), a single thumbnail write spawns **two** persistent, unmanaged `bwrap ... /usr/lib/glycin-loaders/2+/glycin-image-rs --dbus-fd <N>` process trees (6 extra processes, ~20 MiB RSS) directly under `strata` that outlive Strata's own idle-retired `--browser-worker` supervisors; on systems using legacy in-process C `gdk-pixbuf` loaders, image decoding and format sniffing run completely unsandboxed in the main UI process. This is the sole remaining non-sandboxed `gdk_pixbuf` call site in the entire workspace and directly contradicts `docs/preview-sandbox.md:1004` (*"GDK Pixbuf is used only inside the sandboxed image preview/thumbnail helpers."*).

## Reproduction

### Preconditions & Setup

- Pinned QA container (`./scripts/qa-drive.sh`, Arch snapshot `2026/09/11` with `gdk-pixbuf2` built with `glycin` loaders and `bubblewrap`).
- Clean fixture containing one text file and an empty directory, then a 320×240 PNG added at runtime.
- `STRATA_THUMBNAIL_IDLE_SECONDS=3` set to demonstrate that Strata's own managed `--browser-worker` supervisors retire cleanly after 3 s while the `glycin-image-rs` children spawned by the main process persist indefinitely.

### Exact Commands

```sh
# 1. Case A: Icons view thumbnail persistence (persist.rs:133 -> thumbnail_cache::store)
./scripts/qa-drive.sh start \
  --tree '{"notes.txt":"hello","empty":{}}' \
  --pref browser_mode=icons \
  --pref show_thumbnails=true \
  --env STRATA_THUMBNAIL_IDLE_SECONDS=3

# Baseline: confirm zero child processes under strata before any image exists
./scripts/qa-drive.sh exec 'ps -ef'

# Create a 320x240 PNG in the watched fixture directory
./scripts/qa-drive.sh exec 'python3 - << "PY"
import struct, zlib, os
w, h = 320, 240
def chunk(tag, data):
    return struct.pack(">I", len(data)) + tag + data + struct.pack(">I", zlib.crc32(tag + data) & 0xffffffff)
raw = b"".join(b"\x00" + b"\x20\x60\xc0" * w for _ in range(h))
png = (
    b"\x89PNG\r\n\x1a\n"
    + chunk(b"IHDR", struct.pack(">IIBBBBB", w, h, 8, 2, 0, 0, 0))
    + chunk(b"IDAT", zlib.compress(raw))
    + chunk(b"IEND", b"")
)
with open(os.path.join(os.environ["FIXTURE"], "sample.png"), "wb") as f:
    f.write(png)
PY'

./scripts/qa-drive.sh send '{"wait":{"entries":{"contains":["sample.png"]}}}'

# Wait for the freedesktop disk cache entry, then inspect process tree immediately and after 10s
./scripts/qa-drive.sh exec '
for i in $(seq 1 40); do
  ls "$XDG_CACHE_HOME/thumbnails/large/"*.png >/dev/null 2>&1 && break
  sleep 0.25
done
ls -la "$XDG_CACHE_HOME/thumbnails/large/"
ps -eo pid,ppid,rss,etime,comm,args --forest
sleep 10
echo "--- After 10s (past STRATA_THUMBNAIL_IDLE_SECONDS=3) ---"
ps -eo pid,ppid,rss,etime,comm,args --forest
'

# 2. Case B: Space quick preview with show_thumbnails=false (local_preview/load.rs:206 -> thumbnail_cache::store)
./scripts/qa-drive.sh exec 'rm -rf "$XDG_CACHE_HOME/thumbnails"'
./scripts/qa-drive.sh restart \
  --pref browser_mode=columns \
  --pref show_thumbnails=false \
  --env STRATA_THUMBNAIL_IDLE_SECONDS=3

./scripts/qa-drive.sh send '{"select":{"entry":"sample.png"}}' '{"key":"space"}'
./scripts/qa-drive.sh exec '
for i in $(seq 1 40); do
  ls "$XDG_CACHE_HOME/thumbnails/large/"*.png >/dev/null 2>&1 && break
  sleep 0.25
done
ls -la "$XDG_CACHE_HOME/thumbnails/large/"
'
./scripts/qa-drive.sh send '{"key":"space"}' '{"wait":{"preview":null}}'
./scripts/qa-drive.sh exec 'sleep 10 && ps -eo pid,ppid,rss,etime,comm,args --forest'

./scripts/qa-drive.sh stop
```

### Observed Output (Actual)

**Case A — Baseline (before adding `sample.png`):** `strata` (`PID 52`) has zero child processes:

```text
UID          PID    PPID  C STIME TTY          TIME CMD
strata-+      52       1 68 20:14 ?        00:00:00 /cache/build/debug/strata --qa /tmp/strata-qa-fixture-BkqdDo
```

**Case A — Immediately after `sample.png` is cached (`d13a36b73e1ee98bf2408f2eb801ef07.png`, 671 B):** `strata` (`PID 52`) has two expected `--browser-worker` sandboxes (`PID 130`, `PID 137`) **plus two unexpected `bwrap ... glycin-image-rs` subtrees** (`PID 170` and `PID 177`) spawned directly under `PID 52`:

```text
    PID    PPID   RSS     ELAPSED COMMAND         COMMAND
     52       1 165040      00:00  \_ strata       \_ /cache/build/debug/strata --qa /tmp/strata-qa-fixture-BkqdDo
    130      52  2152       00:00  |   \_ bwrap    |   \_ /usr/bin/bwrap ... --setenv GLYCIN_DISABLE_SANDBOX i-know-the-risks -- /app/strata --browser-worker
    131     130  1428       00:00  |   |   \_ bwr  |   |   \_ /usr/bin/bwrap ... -- /app/strata --browser-worker
    132     131 51124       00:00  |   |      str  |   |       \_ /app/strata --browser-worker
    137      52  2072       00:00  |   \_ bwrap    |   \_ /usr/bin/bwrap ... --setenv GLYCIN_DISABLE_SANDBOX i-know-the-risks -- /app/strata --browser-worker
    140     137  1260       00:00  |   |   \_ bwr  |   |   \_ /usr/bin/bwrap ... -- /app/strata --browser-worker
    141     140 51012       00:00  |   |      str  |   |       \_ /app/strata --browser-worker
    170      52  2084       00:00  |   \_ bwrap    |   \_ bwrap --unshare-all --die-with-parent --chdir / --ro-bind /usr /usr --dev /dev --ro-bind-try /etc/ld.so.cache /etc/ld.so.cache --ro-bind-try /nix/store /nix/store --tmpfs /tmp-home --tmpfs /tmp-run --clearenv --setenv HOME /tmp-home --setenv XDG_RUNTIME_DIR /tmp-run --setenv RUST_BACKTRACE 1 --setenv XDG_RUNTIME_DIR /tmp/qa-drive/runtime --symlink /usr/lib /lib --symlink /usr/lib /lib64 --seccomp 28 /usr/lib/glycin-loaders/2+/glycin-image-rs --dbus-fd 27
    171     170  1320       00:00  |   |   \_ bwr  |   |   \_ bwrap ... /usr/lib/glycin-loaders/2+/glycin-image-rs --dbus-fd 27
    172     171  7008       00:00  |   |      gly  |   |       \_ /usr/lib/glycin-loaders/2+/glycin-image-rs --dbus-fd 27
    177      52  2068       00:00  |   \_ bwrap    |   \_ bwrap ... --seccomp 28 /usr/lib/glycin-loaders/2+/glycin-image-rs --dbus-fd 27
    178     177  1236       00:00  |       \_ bwr  |       \_ bwrap ... /usr/lib/glycin-loaders/2+/glycin-image-rs --dbus-fd 27
    179     178  6664       00:00  |          gly  |           \_ /usr/lib/glycin-loaders/2+/glycin-image-rs --dbus-fd 27
```

**Case A — After 10 s (past `STRATA_THUMBNAIL_IDLE_SECONDS=3`):** Both managed `--browser-worker` supervisors have cleanly retired, while **both** `bwrap ... glycin-image-rs` trees (6 processes, 20,480 kB combined RSS) remain alive under `PID 52`:

```text
    PID    PPID   RSS     ELAPSED COMMAND         COMMAND
     52       1 165044      00:10  \_ strata       \_ /cache/build/debug/strata --qa /tmp/strata-qa-fixture-BkqdDo
    170      52  2084       00:10  |   \_ bwrap    |   \_ bwrap ... --seccomp 28 /usr/lib/glycin-loaders/2+/glycin-image-rs --dbus-fd 27
    171     170  1320       00:10  |   |   \_ bwr  |   |   \_ bwrap ... /usr/lib/glycin-loaders/2+/glycin-image-rs --dbus-fd 27
    172     171  7108       00:10  |   |      gly  |   |       \_ /usr/lib/glycin-loaders/2+/glycin-image-rs --dbus-fd 27
    177      52  2068       00:10  |   \_ bwrap    |   \_ bwrap ... --seccomp 28 /usr/lib/glycin-loaders/2+/glycin-image-rs --dbus-fd 27
    178     177  1236       00:10  |       \_ bwr  |       \_ bwrap ... /usr/lib/glycin-loaders/2+/glycin-image-rs --dbus-fd 27
    179     178  6664       00:10  |          gly  |           \_ /usr/lib/glycin-loaders/2+/glycin-image-rs --dbus-fd 27
```

**Case B — Space quick preview with `show_thumbnails=false` (`local_preview/load.rs:206`), 10 s after closing preview:** Identical leak under restarted `strata` (`PID 255`), even though folder thumbnails are disabled and Strata's preview worker has already retired:

```text
    PID    PPID   RSS     ELAPSED COMMAND         COMMAND
    255       1 165312      00:11  \_ strata       \_ /cache/build/debug/strata --qa /tmp/strata-qa-fixture-BkqdDo
    383     255  2012       00:10  |   \_ bwrap    |   \_ bwrap ... --seccomp 24 /usr/lib/glycin-loaders/2+/glycin-image-rs --dbus-fd 23
    386     383  1304       00:10  |   |   \_ bwr  |   |   \_ bwrap ... /usr/lib/glycin-loaders/2+/glycin-image-rs --dbus-fd 23
    390     386  7092       00:10  |   |      gly  |   |       \_ /usr/lib/glycin-loaders/2+/glycin-image-rs --dbus-fd 23
    399     255  2192       00:10  |   \_ bwrap    |   \_ bwrap ... --seccomp 24 /usr/lib/glycin-loaders/2+/glycin-image-rs --dbus-fd 23
    400     399  1424       00:10  |       \_ bwr  |       \_ bwrap ... /usr/lib/glycin-loaders/2+/glycin-image-rs --dbus-fd 23
    401     400  6752       00:10  |          gly  |           \_ /usr/lib/glycin-loaders/2+/glycin-image-rs --dbus-fd 23
```

(In the originating `09-preview` QA sweep, these `glycin-image-rs` children were observed remaining alive for >7 minutes.)

### Expected Behavior

Per `docs/preview-sandbox.md:1004-1005`:

> *"GDK Pixbuf is used only inside the sandboxed image preview/thumbnail helpers."*

The main `strata` process must never invoke `gdk_pixbuf` (nor spawn unmanaged `bwrap ... glycin-image-rs` helper processes). Persisting a canonical 256 px tagged PNG to `$XDG_CACHE_HOME/thumbnails/large` must use pure-Rust bounded PNG decoding, scaling, and `tEXt`-tagged PNG encoding in-process—matching how the main process already decodes thumbnail and preview PNGs—leaving zero unmanaged child processes under `strata` once Strata's own `--browser-worker` supervisors retire.

## Root Cause Analysis

### Primary Code Locations

- `crates/strata-fs/src/adapters/thumbnail_cache.rs:180-220` (`normalize_to_canonical`) — calls `gdk_pixbuf::PixbufLoader::new()`, `loader.write(png)`, `loader.close()`, `pixbuf.scale_simple(...)`, and `pixbuf.save_to_bufferv("png", &options)` directly in the main `strata` process.
- `crates/strata-fs/src/adapters/thumbnail_cache.rs:50-68` (`store`) — invokes `normalize_to_canonical` before `atomic_write`.
- `crates/strata-fs/Cargo.toml:37` — pulls `gdk-pixbuf.workspace = true` into `strata-fs`, which is linked directly into the main `strata` process.
- `crates/strata-app/src/thumbnails/persist.rs:126-134` (`store_job`) — production caller #1: dispatches `thumbnail_cache::store` on a `gio::spawn_blocking` thread inside the main process after every browser thumbnail render.
- `crates/strata-fs/src/adapters/local_preview/load.rs:204-209` (`PreviewLoad::run`) — production caller #2: dispatches `thumbnail_cache::store` on a `gio::spawn_blocking` thread inside the main process after every local still-image or PDF page-1 preview render (even when `show_thumbnails = false`).
- `crates/strata-fs/src/adapters/thumbnail_cache/tests.rs:77-85` (`solid_png`) — test fixture helper also depending on `gdk_pixbuf::Pixbuf::new`.
- `docs/workspace.md:13` & `deny.toml:68-90` — `strata-fs` still lists `gdk-pixbuf` as a direct dependency and `deny.toml` does not restrict `gdk-pixbuf` to `strata-preview`.

### Causal Chain

1. Either:
   - A local file thumbnail finishes rendering in the browser (`crates/strata-app/src/thumbnails/mod.rs:475` → `persist::enqueue` → `persist.rs:105-133` `gio::spawn_blocking` → `thumbnail_cache::store`), **or**
   - A local image or PDF page 1 finishes rendering in the preview panel / Space quick preview (`crates/strata-fs/src/adapters/local_preview/load.rs:677-694` sets `self.thumbnail`, then `load.rs:204-209` runs `gio::spawn_blocking` → `thumbnail_cache::store`).
2. `thumbnail_cache::store` (`thumbnail_cache.rs:64`) calls `normalize_to_canonical(png, &uri, mtime, raw)` inside the unsandboxed main `strata` process:
   ```rust
   fn normalize_to_canonical(png: &[u8], uri: &str, mtime: i64, raw: bool) -> Result<Vec<u8>, String> {
       use gdk_pixbuf::prelude::PixbufLoaderExt;
       let loader = gdk_pixbuf::PixbufLoader::new();
       loader.write(png).map_err(|error| error.to_string())?;
       loader.close().map_err(|error| error.to_string())?;
       ...
       pixbuf
           .save_to_bufferv("png", &options)
           .map_err(|error| error.to_string())
           .map(|bytes| bytes.to_vec())
   }
   ```
3. On `gdk-pixbuf2` 2.44+ with built-in Glycin loaders (Arch, Fedora, modern GNOME):
   - `PixbufLoader::new()` + `write`/`close` invokes Glycin's PNG loader, which spawns a pooled `bwrap ... /usr/lib/glycin-loaders/2+/glycin-image-rs --dbus-fd <fd>` process tree directly under the main `strata` PID (passing the parent's `XDG_RUNTIME_DIR`).
   - `pixbuf.save_to_bufferv("png", &options)` invokes Glycin's PNG saver, spawning a **second** pooled `bwrap ... /usr/lib/glycin-loaders/2+/glycin-image-rs --dbus-fd <fd>` process tree directly under `strata`.
   - Both process trees are retained by `libglycin`'s internal process-global pool outside Strata's lifecycle management, ignoring `STRATA_THUMBNAIL_IDLE_SECONDS` / `DEFAULT_WORKER_IDLE_TIMEOUT` (60 s in `crates/strata-preview/src/sandbox/browser.rs:34`), holding ~20 MiB RSS, 6 PIDs, user/mount/PID/net namespaces, and D-Bus FDs for the lifetime of the pool.
4. On distributions or Nix builds using non-glycin C `gdk-pixbuf` loaders (or custom `GDK_PIXBUF_MODULE_FILE`), the impact is worse from a security perspective:
   - `PixbufLoader::new()` (unrestricted by format, not even `with_type("png")`) sniffs magic bytes across **all** installed C pixbuf loaders inside the unsandboxed main `strata` process—exposing the main process (with full home directory, session D-Bus, and Wayland access) to any memory-safety bug in `gdk-pixbuf` / `libpng` / other loaders if a compromised sandbox helper returns crafted bytes.
   - No decoded pixel/dimension cap is checked before `PixbufLoader` allocates the uncompressed buffer (unlike `lookup`, which guards `png_dimensions` against `MAX_CACHED_DIMENSION` / `MAX_CACHED_PIXELS` at `thumbnail_cache.rs:30-36`).

### Contrasting Working Code Paths & Related Callers

Workspace-wide audit of every `gdk_pixbuf` / `gdk-pixbuf` reference across `Cargo.toml`, `crates/`, `src/`, `tests/`, and `docs/`:

| Location | Process context | Status |
| --- | --- | --- |
| `crates/strata-fs/src/adapters/thumbnail_cache.rs:181-219` (`normalize_to_canonical`) | **Main `strata` process** | **Bug (sole non-sandboxed production site)** |
| `crates/strata-fs/src/adapters/thumbnail_cache/tests.rs:78` (`solid_png`) | `strata-fs` unit test | Remove alongside `strata-fs` dependency |
| `crates/strata-preview/src/sandbox_helper.rs:259` (`read_media_metadata`) | Sandboxed `--preview-helper` / `--browser-worker` (`launch.rs:307-355`) | Sandboxed (compliant) |
| `crates/strata-preview/src/sandbox_helper/raster.rs:10,171,186,390,413` | Sandboxed `--preview-helper` / `--browser-worker` | Sandboxed (compliant) |
| `crates/strata-preview/src/sandbox_helper/archive_cover.rs:253-295` (`render_image`) | Sandboxed `--preview-helper` | Sandboxed (compliant) |
| `crates/strata-preview/src/sandbox_helper/tests.rs:49` | `strata-preview` unit test | Test fixture inside `strata-preview` |
| `crates/strata-preview/src/sandbox/{runtime,command}.rs` | Env forwarding (`GDK_PIXBUF_MODULE_FILE`) only | Does not call `gdk_pixbuf` |

Every other main-process PNG decode/encode path in `strata-app` has already migrated to pure-Rust `image` (`crates/strata-app/src/thumbnails/mod.rs:562-578`, `preview/image.rs:42`, `preview/pdf.rs:143`, `preview/document.rs:306`, `preview/model.rs:271`, `preview/route.rs:104,233`, `preview/media/audio_details.rs:189`, `file_providers/hub.rs:105`, `dnd/content/decode.rs:14-19`). Furthermore, `tests/qa/fs_helpers.rs:128-153` already demonstrates pure-Rust `png::Encoder` encoding with `add_text_chunk("Thumb::URI", ...)` and `add_text_chunk("Thumb::MTime", ...)`.

### Why Existing Tests Missed It

- `crates/strata-fs/src/adapters/thumbnail_cache/tests.rs` tests dimensions, tags, mtime invalidation, hostile cache entries, file modes, URI keys, and recursive-tree exclusion, but never asserts process isolation or inspects child processes spawned by `store()`.
- Existing thumbnail QA scenarios (`tests/qa/scenarios/browser_workers/*.jsonl`, `thumbnail_worker_settings/*.jsonl`) check UI state and preferences only; none inspect `/proc` or `ps` for leaked child processes under the main `strata` PID.
- `deny.toml:68-90` bans `gtk4`, `gdk4`, `sourceview5`, and `gstreamer` workspace-wide, but has no `{ crate = "gdk-pixbuf", wrappers = ["strata-preview"] }` rule to prevent `strata-fs` or `strata-app` from linking `gdk-pixbuf`.

## Suggested Fix Direction

Replace `gdk_pixbuf` in `normalize_to_canonical` with pure-Rust PNG decoding, bounded scaling, and `tEXt`-tagged PNG encoding using crates already pinned in the workspace (`image = "0.25.10"` is already a dependency of `strata-fs`, and `png = "0.18"` is already in root `[workspace.dependencies]` at `Cargo.toml:101`):

1. **Pure-Rust `normalize_to_canonical` in `crates/strata-fs/src/adapters/thumbnail_cache.rs`:**
   - Validate PNG header dimensions up front with `png_dimensions(png)` (rejecting zero dimensions or extreme decoded pixel counts, e.g., capping width/height/pixels and configuring `image::Limits` on `image::ImageReader::with_format(Cursor::new(png), image::ImageFormat::Png)` so a crafted PNG from a compromised helper cannot OOM the main process).
   - Explicitly restrict decoding to `ImageFormat::Png` (never sniff arbitrary formats in the main process).
   - Preserve exact canonical sizing math (`long_edge = width.max(height)`): when `long_edge != CANONICAL_MAX_EDGE as u32`, compute:
     ```rust
     let scale = f64::from(CANONICAL_MAX_EDGE as u32) / f64::from(long_edge);
     let scaled_width = ((f64::from(width) * scale).round() as u32).max(1);
     let scaled_height = ((f64::from(height) * scale).round() as u32).max(1);
     ```
     and resize with `image.resize_exact(scaled_width, scaled_height, image::imageops::FilterType::Triangle)` (bilinear interpolation, preserving exact rounding for both downscaling `300x200 -> 256x171` and upscaling `20x10 -> 256x128` as tested by `stored_entries_are_canonical_large`).
   - Encode with `png::Encoder` (following `tests/qa/fs_helpers.rs:128-153`):
     - Preserve alpha when present: encode `image.to_rgba8()` with `png::ColorType::Rgba` when `image.color().has_alpha()`, or `image.to_rgb8()` with `png::ColorType::Rgb` when opaque, `png::BitDepth::Eight`, and `png::Compression::Fast`.
     - Attach standard `tEXt` chunks via `encoder.add_text_chunk(...)`:
       - `"Thumb::URI"` → `uri`
       - `"Thumb::MTime"` → `mtime.to_string()`
       - If `raw`: `RAW_RENDER_KEYWORD` (`"X-Strata-Raw-Render"`) → `RAW_RENDER_REVISION` (`"1"`)
   - Update `solid_png` in `crates/strata-fs/src/adapters/thumbnail_cache/tests.rs:77-85` to use `image::RgbImage` + `ImageFormat::Png` (matching `crates/strata-app/src/thumbnails/tests.rs:63`).

2. **Remove `gdk-pixbuf` from `strata-fs` and enforce the boundary in `deny.toml`:**
   - In `crates/strata-fs/Cargo.toml`: remove `gdk-pixbuf.workspace = true` (line 37) and add `png.workspace = true`.
   - In `deny.toml` (`[bans] deny`): add `{ crate = "gdk-pixbuf", wrappers = ["strata-preview"] }` so CI (`cargo deny check bans`) permanently prevents any main-process crate (`strata-fs`, `strata-app`, `strata-desktop`, `strata-components`, `strata`) from ever reintroducing `gdk-pixbuf`.
   - Update `docs/workspace.md:13` to remove `gdk-pixbuf` from `strata-fs`'s dependency list. (`docs/preview-sandbox.md:1004` then matches reality without needing doc changes.)

3. **Invariants & edge cases to preserve:**
   - **Alpha transparency:** PNG/SVG/WebP/AppImage thumbnails with transparency must keep their alpha channel when normalized (do not flatten to `Rgb8`).
   - **Downscaling and upscaling:** Both >256 px inputs (e.g., 800 px preview renders from `local_preview/load.rs:206`, or 300×200) and <256 px inputs (e.g., 20×10 small images) must normalize to a 256 px long edge (`CANONICAL_MAX_EDGE`).
   - **Dimension / allocation safety:** Enforce strict `image::Limits` (`max_image_width`, `max_image_height`, `max_alloc`) before decoding so decompression bombs fail closed with `Err` rather than panicking or exhausting main-process RAM.
   - **Tag compatibility:** `png::Encoder::add_text_chunk` writes uncompressed `tEXt` chunks (`keyword\0value`), which round-trip cleanly through `read_thumb_tags` (`thumbnail_cache.rs:254-293`) and follow the Freedesktop Thumbnail Managing Standard.
   - **Format rejection:** Non-PNG bytes (including valid JPEGs or SVGs passed directly to `store`) must fail cleanly because `ImageFormat::Png` is fixed and no format sniffing occurs.

4. **Pitfalls / trade-offs:**
   - Avoid `DynamicImage::resize` directly without `resize_exact`, because `resize` rounds dimensions internally and may differ by 1 px from the explicit `round().max(1)` formula asserted by `stored_entries_are_canonical_large`.
   - Moving normalization into the sandbox helper alone would not eliminate the need for pure-Rust `tEXt` handling on preview renders (where `local_preview/load.rs:206` receives an 800 px preview PNG and reuses it to populate the 256 px disk cache without a second sandbox round-trip). Doing bounded pure-Rust `image` + `png` normalization in `thumbnail_cache.rs` is simpler, faster (zero extra IPC/spawn), fixes both callers simultaneously, and removes `gdk-pixbuf` from `strata-fs` altogether.

## Recommended Verification & Regression Tests

- **Unit / integration Rust tests:**
  - In `crates/strata-fs/src/adapters/thumbnail_cache/tests.rs`, extend coverage with:
    1. Alpha-channel preservation test (RGBA PNG normalized through `store`/`lookup` decodes back with non-opaque alpha preserved and 256 px long edge).
    2. Non-PNG image bytes (e.g., valid JPEG header/payload) rejected by `normalize_to_canonical` without format sniffing.
    3. Decompression-bomb / oversized-IHDR PNG rejected cleanly before pixel allocation.
  - Run:
    ```sh
    mise run test thumbnail_cache::
    mise run test thumbnails::persist::
    mise run test local_preview::tests::cache
    ```
  - Run workspace dependency & lint checks:
    ```sh
    cargo deny check bans
    ./scripts/quality.sh fmt
    ./scripts/quality.sh clippy
    ```

- **QA scenarios:**
  ```sh
  ./scripts/qa.sh browser_workers/icons-rename-reuses-thumbnail-details
  ./scripts/qa.sh quick_preview/camera-formats-preview-sandbox
  ```

- **Interactive process-tree verification (`./scripts/qa-drive.sh`):**
  Re-run both Case A (Icons view + `show_thumbnails=true`) and Case B (Columns view + `show_thumbnails=false` + `Space` preview) from the Reproduction section above with `STRATA_THUMBNAIL_IDLE_SECONDS=3`. Confirm:
  1. `$XDG_CACHE_HOME/thumbnails/large/<md5>.png` is written with mode `0600`, 256 px long edge, and valid `Thumb::URI` / `Thumb::MTime` tags in both cases.
  2. Zero `glycin-image-rs` (or non-Strata `bwrap`) child processes appear under the main `strata` PID at any point—either immediately after caching or 10 s later after `--browser-worker` retires.
