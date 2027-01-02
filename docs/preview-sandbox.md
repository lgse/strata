# Preview sandbox

Strata treats files shown while browsing as untrusted. Original-file native
parsing and decoding run inside bubblewrap, never in the application. The host
starts bubblewrap from a trusted absolute path found under admin-managed system
directories (FHS, NixOS/Guix system profiles, and NixOS wrappers), not inherited
`PATH`. The executed path is the search hit; its canonical target must sit under
FHS, `/run/wrappers/bin`, `/nix/store`, or `/gnu/store`. In a Flatpak, where
bubblewrap cannot start, [Flatpak's portal](#flatpak) starts the sandbox instead.

## Packaging non-FHS runtimes

Two kinds of configuration cover packages whose runtime does not live under
`/usr`: where the host finds bubblewrap and the other helpers it runs directly,
and which runtime tree and helper paths the sandbox binds and runs inside.

### Host helper directories

`STRATA_TRUSTED_COMMAND_PATH` is a colon-separated list of additional directories
in which the host looks for helpers such as `bwrap`, `xdg-mime`, and the
provider runtimes. It is read **only when compiling Strata**, so a package can
point it at the `bin` directories of its runtime closure without requiring users
to install those tools into a system profile:

```sh
STRATA_TRUSTED_COMMAND_PATH='/nix/store/<bubblewrap>/bin:/nix/store/<xdg-utils>/bin' \
cargo build --release --locked
```

The fixed system directories are always searched first, so `/run/wrappers/bin`
and the system profiles keep priority over configured directories. Every entry
must be an absolute directory; the build fails on empty or relative entries. At
run time a configured directory is searched only when it canonicalizes under one
of the trust roots above, and the helper found there must still canonicalize
under a trust root. The user's `PATH` and home directory are never consulted,
and a required helper that cannot be found in a trusted directory still fails
closed.

bubblewrap is the one helper that does not take a privileged wrapper: the lookup
skips a setuid or setgid `bwrap`, such as a NixOS `security.wrappers` entry in
`/run/wrappers/bin`, and continues with the next directory. bubblewrap rejects
the sandbox's size-limited `/tmp` in setuid mode, and builds without setuid
support refuse to run that way at all, so such a binary could never start a
preview sandbox. A host whose only `bwrap` is setuid reports the sandbox as
unavailable.

### Sandbox runtime paths

These variables select the runtime tree and helper paths inside the sandbox.
Each one is resolved in this order: a value set **when launching Strata**, then
a value embedded **when compiling Strata**, then the default.

| Variable | Default | Purpose |
| --- | --- | --- |
| `STRATA_SANDBOX_PATH` | `/usr/bin` | Colon-separated helper binary directories inside the sandbox |
| `STRATA_SANDBOX_ROOT` | `/usr` | System runtime tree, bound read-only at the same absolute path |
| `STRATA_SANDBOX_PRLIMIT` | `/usr/bin/prlimit` | Absolute resource-limit launcher path inside the sandbox |
| `STRATA_SANDBOX_GDK_PIXBUF_MODULE_FILE` | Unset | Optional absolute gdk-pixbuf `loaders.cache` path passed to helpers |

The absolute resource limiter is used both for one-shot helpers and for each
FFmpeg media decoder; its directory need not also appear in the sandbox `PATH`.
Waveform and storyboard helpers lower their scheduling priority directly, before
probing or spawning decoders, without requiring a `nice` executable. This affects
only the disposable background helper and its descendants, not the application
or interactive playback.

Older prebuilt releases, including 1.2.0, still look up `prlimit` and `nice` by name
for media. When wrapping those binaries, include the `util-linux` and `coreutils`
binary directories in `STRATA_SANDBOX_PATH` as well as configuring the absolute
limiter. Repackaging the prebuilt binary with those paths requires no source build.

For example, a Nix package can compile with:

```sh
STRATA_SANDBOX_PATH='/nix/store/<ffmpeg>/bin:/nix/store/<imagemagick>/bin' \
STRATA_SANDBOX_ROOT='/nix/store' \
STRATA_SANDBOX_PRLIMIT='/nix/store/<util-linux>/bin/prlimit' \
STRATA_SANDBOX_GDK_PIXBUF_MODULE_FILE='/nix/store/<pixbuf-loaders>/lib/gdk-pixbuf-2.0/2.10.0/loaders.cache' \
cargo build --release --locked
```

A prebuilt release can be configured the same way at launch, once its ELF
dependencies are available and bubblewrap is installed in a trusted system
directory:

```sh
STRATA_SANDBOX_PATH='/nix/store/<ffmpeg>/bin:/nix/store/<imagemagick>/bin' \
STRATA_SANDBOX_ROOT='/nix/store' \
STRATA_SANDBOX_PRLIMIT='/nix/store/<util-linux>/bin/prlimit' \
strata
```

Replace the illustrative store paths with package dependency paths and include
all required helper binary directories. The root replaces `/usr`, rather than
adding another mount. The launcher, helpers, loaders cache, and its referenced
modules and runtime dependencies must be reachable within the sandbox mounts.
Use only trusted, admin-managed runtime trees: binding `/` or a user-data tree
would expose private files to untrusted decoders. Values are taken literally;
leave variables unset to use defaults, rather than setting empty values.

Launch-time values are validated before use. Every path must be absolute and
free of `..` components, and a launch-time `STRATA_SANDBOX_ROOT` must be `/usr`,
`/nix/store`, or `/gnu/store`, or a directory inside one of them. A value
that fails validation is logged and ignored, and the embedded or default value
stays in effect. The sandbox still starts with a cleared environment. Media
helpers receive only the resolved, validated `STRATA_SANDBOX_PRLIMIT` value so
their per-decoder limits use the same configured executable as the host launcher.

These settings apply to one-shot, pooled browser, media, and RAR extraction
sandboxes. They do not change host-side trusted bubblewrap lookup, namespace
isolation, resource limits, or the other narrow optional runtime mounts.

## Flatpak

A Flatpak app may not create namespaces, so bubblewrap cannot start inside one.
There, and only there (`/.flatpak-info` exists), Strata asks
`org.freedesktop.portal.Flatpak` for a sub-sandbox and runs the same helper in
it. Every app may call that portal, so the package needs no extra permission. If
the call fails, the preview fails; there is no fallback without a sandbox.

| | bubblewrap | Flatpak |
| --- | --- | --- |
| Input file | Bound read-only at `/input.<ext>` | Exposed read-only at its own path |
| Private output | Bound at `/output` | Exposed at its own path |
| Other user files, network, session bus | None | None |
| Address space, CPU, and file limits | `prlimit` | `prlimit` |
| Size of `/tmp` | 512 MiB | Not limited; private and gone with the sandbox |
| GPU, for accelerated media only | Selected render nodes | Flatpak's `dri` devices |
| Thumbnail workers | Pooled supervisors | One sandbox for each file |
| Commands that plugins run (`strata.process`) | Work | Do not work: they need bubblewrap |

- Strata calls the portal itself instead of running `flatpak-spawn`, which cannot
  forward `SIGKILL`: a decoder that ignores the signals it does forward would
  outlive a cancelled preview. Cancelling sends `SIGKILL` to the helper's whole
  process group, and the sandbox ends with its first process.
- If Strata itself is killed, the portal interrupts the sandboxes it had started.
  A decoder that ignored the interrupt would run on until its own limits stop it.
- A sub-sandbox cannot be given anything from the app's `/tmp`. Renderer output
  and staged copies, such as the images in a document, therefore go to private
  mode-0700 folders in `$XDG_CACHE_HOME/strata/previews`, which Flatpak keeps
  under `~/.var/app/<id>/cache`. They are deleted after use, and the next run
  removes what a killed one left.
- That folder is on a disk, so a file on an unlocked private volume, whose
  rendered output Strata otherwise keeps in memory, has no preview or thumbnail
  if it needs an output folder. Media playback uses pipes and still works.
- Helpers and optional tools come from `/app/bin` and the runtime's `/usr/bin`.
  **Settings → Diagnostics** shows which are missing.

## Providers

- GDK Pixbuf/camera RAW, PDF (`reader-core`), ImageMagick, and dcraw fallbacks normalize
  images to dimension- and size-bounded PNG images. Pictures are turned the way their
  EXIF or TIFF orientation says, and their dimensions give the upright size. WebP is decoded first by the
  built-in decoder, so it needs no system pixbuf loader or ImageMagick. A WebP
  whose header declares an animation (the `VP8X` animation flag) plays in the
  media sandbox instead; static WebP files keep the still-image preview.
- `ffmpegthumbnailer` (or the software FFmpeg fallback) produces bounded media thumbnails. Browser thumbnails and
  media details share the bounded, reusable sandbox supervisors described below.
  Duplicate requests share work, obsolete targets detach, and thumbnail failures
  are cached for 30 seconds.
- Media previews use the incremental decoded-frame transport described below.
- Plain text stays in-process, invokes no native format parser, and is capped at
  1 MiB.
- Local XLS, XLSX, and ODS previews run Calamine inside the resource-limited
  helper, accepting at most 20 MiB of input. Only validated, bounded JSON cell
  values cross back into the application; macros and formulas are not executed.
- Local DOCX previews run `docx-rs` in the same helper under the same 20 MiB input
  limit. Only a validated, bounded JSON payload of generated HTML returns, and the
  application reparses it with the existing bounded HTML parser.
- Local ODT and OTT previews stream `content.xml` and `styles.xml` through
  `quick-xml` in the same helper under the same 20 MiB input limit, and return the
  same validated HTML payload as DOCX. ODP and OTP presentations use the same
  parser under a 100 MiB input limit.
- Local DOC, PPT, and PPTX previews run `office_oxide` in the same helper under a
  100 MiB input limit, with the reader's strict limits on parts and nesting, and
  return the same validated HTML payload as DOCX. Macros are never executed.
- Local EPUB previews resolve `META-INF/container.xml` and the OPF spine in the
  same helper under the same 20 MiB input limit, streaming each chapter's XHTML
  through `quick-xml` and returning the same validated HTML payload as DOCX.
- Each displayed picture in an EPUB, DOC, PPT, PPTX, or ODP file is extracted and
  rendered to bounded PNG by a separate helper run (`document-embedded-image`, or
  the EPUB cover operation), so image bytes never reach the application process.
- Local [Markdown, bounded HTML, RTF, CSV, and TSV previews](document-previews.md) are parsed
  in-process by pure-Rust parsers that receive only the bounded source string and
  cannot initiate filesystem access, network access, JavaScript execution, or
  subresource loading. Relative Markdown images are separately confined to the
  document directory and staged as bounded private files. Their decoders and the
  native Mermaid and RaTeX equation renderers run as jobs in the pooled sandbox
  supervisors described below. RaTeX parses equations natively with recursion,
  macro-expansion and layout-size limits and executes no scripts;
  SVG resource resolution is disabled and only validated PNG output returns.

## Password-protected PDFs

Quick Preview shows **Preview unavailable** with **This PDF is password
protected.** when the PDF engine reports that opening the document requires a password.
An **Open** button under the message hands the file to the default PDF reader,
where it can be unlocked; Strata does not prompt for, store, or submit PDF
passwords or create an unlocked copy. The file chooser, which never opens files
externally, shows the explanation alone. PDFs that open without a password, including owner-restricted
PDFs with an empty user password, still preview normally. Other rendering failures
keep their existing error behavior.

The helper identifies protection through `reader-core`'s `ErrorKind::Encrypted` and
returns a structured code through the existing bounded private error output.
Locked PDF thumbnails remain passwordless and fall back to the file icon.

## Local 3D model previews

Quick Preview accepts STL, 3MF, FreeCAD (`.FCStd`), and G-code (`.gcode`, `.gco`,
and binary `.bgcode`) files. STL and single-part
3MF geometry use a software render with four diagonal camera views looking down
at the model; FreeCAD and G-code use an embedded image. Rendered
meshes show media-style previous/next controls around a circular camera-position
indicator, with stable centring and scale. Its dot sweeps around the circle to the
selected corner, respecting the reduced-motion and system animation settings.
Next moves clockwise; Previous moves anticlockwise.
The indicator is a top-down map: a hollow circle marks the model at the centre,
and the camera dot sits on the outer circumference. Camera directions are shared
with the renderer: +X is right, −Y is front, and +Z is up. The initial front-left
camera therefore appears at the lower left; front-right is lower right,
back-right upper right and back-left upper left. These names follow the model's
coordinate axes.
View names are exposed to assistive technology; the visible controls use the
orbit diagram without a text caption.
The model and controls form one vertically centred block using the shared media
layout. Geometry renders on a square canvas, avoiding unused space from the pane's
aspect ratio. Above the badges, the filename and its position among model files
in the current sorted or filtered listing use the same styling as video previews.
Above the camera controls, media-style badges show the mesh encoding (binary STL,
ASCII STL or 3MF) and the rendered triangle count. These details come from the
existing parse/render pass and remain part of the cached preview. Thumbnail-only
previews do not parse geometry for badges. Dimensions and units are not shown.
The first loading view already shows the filename, listing position and file
format. The triangle count appears once parsing reports it, and the camera
controls become active when the first mesh image is ready. A spinner in the
preview header beside the open button is the only loading indicator, for both
the first load and later view changes; its accessible label follows the loading
stage. While another view renders, the last image dims. Failed view changes
retain that image with a visible error so the controls can retry. Completed
embedded-image previews have no camera controls and are never replaced with
geometry for view selection.
A 3MF package with exactly one usable embedded PNG uses that image, even if other
candidates are corrupt or its geometry spans multiple model parts. Two usable
images are ambiguous: Quick Preview tries geometry, while browser thumbnailing
leaves the normal file icon. Multipart geometry is not rendered.

G-code uses the slicer thumbnail in the file header. Text files store PNG, JPEG,
or QOI images as base64 comments (`; thumbnail begin`, including the `_PNG`,
`_JPG`, and `_QOI` forms). Binary `.bgcode` stores the same images in thumbnail
blocks. Several sizes are normal, unlike two usable PNG images in a 3MF package; Quick
Preview shows the largest image that decodes. There is no toolpath render.
A text file with no usable thumbnail keeps the ordinary text preview. A binary
file with none reports “This G-code file has no usable embedded thumbnail”.
Remote G-code is not staged for a thumbnail and keeps the text preview.

The reader does not scan the toolpath. Text is read only until the first command,
and only through `MAX_GCODE_HEADER_BYTES` (2 MiB), plus the rest of a thumbnail
block that has already started. That block still cannot exceed one 4 MiB image.
Binary files seek through metadata and stop at the first G-code block. Thumbnail
blocks are uncompressed; a compressed thumbnail block is skipped. G-code is not
subject to the 128 MiB model input cap.

3MF, FreeCAD, and G-code browser thumbnails extract embedded images only, through the **existing browser
worker pool** and its normal cache, cancellation and slow-job admission. There is
no geometry fallback or new pool. The 3MF decoder does not read
model XML when selecting an embedded image. G-code thumbnails are shown whenever
**Show thumbnails** is enabled and do not use the STL model thumbnails setting.
Missing or unusable images leave the
file icon, with the existing failure cache preventing immediate retries.

Local STL browser thumbnails are a separate opt-in under **Settings → Appearance
→ File icons → STL model thumbnails**; **Show thumbnails** must also be enabled.
They reuse the software model renderer in a one-shot sandbox at 256×256, with a
fixed camera, neutral model colors and a transparent background for the shared
freedesktop thumbnail cache. The existing
browser queue admits at most one such render across all windows in the process,
within its general worker limit, and cancels obsolete requests normally. This
does not create a reusable worker pool or raise any model/sandbox limits. An
interactive Quick Preview may run concurrently; it does not share this background
STL slot. Disabling the option hides cached STL thumbnails as well as preventing
new renders. It does not delete PNG thumbnails already stored in
`$XDG_CACHE_HOME/thumbnails/large`; other freedesktop clients may still display them.
Cancellation or the wall deadline sends SIGKILL and releases the background STL
worker and admission slot without waiting for the helper to be reaped. A detached
waiter keeps its private output and file-operation hold alive until reaping and
namespace cleanup finish. A killed helper stuck in kernel I/O can therefore
overlap a later render until the kernel allows it to exit. Interactive Quick Preview
retains its existing wait-for-exit policy. Failed models retain the file icon and normal retry backoff.

Heavy Quick Previews (models, PDFs, workbooks, documents and presentations) share one process-wide
permit and use one-shot sandboxes. Cancellation retains that permit until the
helper exits. Format is carried explicitly across the sandbox boundary, including
for symlinks; the UI supplies the render palette. Geometry PNG cache keys include
format, size, palette and camera view. Open model previews reload on palette
changes while retaining the selected camera; another file starts from the default
front-left view. The helper reports whether its PNG came from a mesh or an
embedded thumbnail, and mesh results must identify the requested camera view.

Input, package and geometry limits are centralized in
`crates/strata-preview/src/services/model_preview.rs`. These are compile-time constants, not Settings
options or environment variables:

| Constant | Limit | Applies to |
| --- | --- | --- |
| `MAX_MODEL_INPUT_BYTES` | 128 MiB (134,217,728 bytes) | STL, 3MF, and FreeCAD input, including embedded-thumbnail requests |
| `MAX_GCODE_HEADER_BYTES` | 2 MiB | Text G-code scanned before the first command. A thumbnail block already started may continue past it |
| `MAX_MODEL_XML_BYTES` | 128 MiB, independently of compressed file size | Unpacked 3MF model XML |
| `MAX_3MF_ARCHIVE_ENTRIES` | 256 | All ZIP entries in a 3MF package |
| `MAX_FREECAD_ARCHIVE_ENTRIES` | 4096 | All ZIP entries in a FreeCAD package |
| `MAX_3MF_OBJECTS` | 1024 | Objects in the 3MF model XML |
| `MAX_3MF_BUILD_ITEMS` | 1024 | Build items in the 3MF model XML |
| `MAX_3MF_COMPONENT_DEPTH` | 16 | Component nesting below a build item (depth zero) |
| `MAX_3MF_RELATIONSHIPS_BYTES` | 64 KiB | Unpacked `_rels/.rels` in a 3MF package |
| `MAX_MODEL_TRIANGLES` | 2 million | Parsed/emitted triangles |
| `MAX_MODEL_VERTICES` | 2 million | 3MF vertices |
| `MAX_MODEL_COMPONENT_REFERENCES` | 100,000 | Stored component references |
| `MAX_MODEL_COMPONENT_EXPANSIONS` | 100,000 | Expanded objects, including pending expansion work |
| `MAX_MODEL_RASTER_WORK` | 100 million | Triangle bounding-box pixel visits |

Package entry caps are checked **before looking for an embedded thumbnail**. A
package exceeding its entry cap is rejected even if it contains a usable PNG:
Quick Preview reports “Model package entry limit exceeded” and the browser keeps
the normal file icon. The `_rels/.rels` byte limit also applies before thumbnail
selection in 3MF packages. Object, build-item and component limits apply when
geometry is parsed, not when a usable embedded image is selected. Component
admission checks precede expansion-stack allocation. Render output is at most
800×800 pixels.

**These input-size limits are not RAM limits.** Input, parsed geometry and codec
allocations consume additional memory. Rendering releases source bytes first and
projects triangles in two passes rather than retaining a second mesh. Existing
sandbox CPU/wall-time and 2-GiB address-space limits remain a last-resort boundary;
address space is not a resident-memory guarantee or the total application budget.

Embedded-image limits live in `crates/strata-preview/src/sandbox_helper/model/embedded.rs`: at most 16
candidates, 4 MiB per candidate, 16 MiB total candidate bytes read and 16 megapixels
(16×1024×1024 pixels) total admitted to decoding. Oversized/invalid images are not
usable; exhausting a total inspection budget fails the operation rather than
assuming uninspected candidates are invalid. G-code reuses these limits. Only bounded PNG results return to
the UI. Thumbnail output remains at most 256×256, in the image's original colors.

## Offline route previews

Quick Preview accepts local GPX, FIT and KML files, including file symlinks.
The one-shot `preview-route` helper parses and draws the route without network,
map tiles or external resources. The drawer and file chooser use the shared media
layout, folder-position caption, filename header and compact format/distance badges.
A duration badge shows elapsed time between the earliest and latest recorded
timestamps, including pauses, when at least two distinct timestamps are available.
An elevation line is shown against cumulative distance when a connected pair has
recorded altitude;
otherwise that section is omitted. The shared media play/pause shortcuts animate
route and elevation markers over 15 seconds at a steady distance-based pace.
Hovering either graph pauses playback and synchronizes both markers; playback
resumes only on an explicit play action. When route passes overlap or nearly
overlap, hovering prefers the pass nearest the current distance among hits within
two screen pixels of the closest line. Seeking uses the media shortcuts too.
The timer stops when the preview is hidden, closed or replaced. The elevation
header shows the current marker height during playback, hovering and seeking,
when altitude is available. Playback uses calculated ground distance between GPS
points, not screen length or recorded timestamps.

The helper prepares a single projected trace with cumulative distance, segment
boundaries and optional elevation coordinates. Both PNG images are drawn from this
trace, and the same samples drive hover and playback in the UI. The plot owns
coordinate transforms, picking and marker drawing; the player owns position and
the playback timer. Host validation requires the PNG dimensions to match the
trace’s coordinate space (800×600 for the route, 800×70 for elevation).
Units follow the saved **Settings → General → Units** preference; the preview
has no separate unit selector. Distances use kilometres or miles; elevation uses
metres or feet.
Changing units updates labels in place without interrupting playback.

GPX tracks, route points and isolated waypoints preserve segment boundaries.
FIT uses `fitparser` with checksum validation, bounded sequence decoding and
streamed records; invalid GPS fixes and timer/session boundaries break the route.
Enhanced altitude takes precedence over legacy altitude. KML supports Points,
LineStrings and `gx:Track`, including these inside MultiGeometry/MultiTrack.
Polygon outlines, KMZ, NetworkLinks and external assets are not rendered. KML
altitude contributes to the profile only with explicit `absolute` altitude mode;
terrain-relative and default clamped altitude need terrain data unavailable here.

Missing altitude stays missing, including within a segment; zero and negative
altitudes remain valid. Distance never bridges disconnected segments. Longitude
wrapping keeps local date-line crossings together, with Web Mercator latitude
clamped at approximately 85 degrees for the drawing. Display thinning does not
change distance or altitude statistics. Distances use a spherical Earth model.

The helper caps input at 32 MiB, aggregate valid points at 250,000, XML nesting
at 64 and FIT objects at 1,000,000. Existing CPU, address-space, timeout,
cancellation and shared heavy-preview permit limits still apply. Output is bounded
JSON containing an 800×600 route PNG, an optional 800×70 elevation PNG and small
numeric metadata, plus at most 250,000 projected drawing positions with cumulative
distances, optional elevation heights and segment boundaries for interaction.
The host validates PNG dimensions, sample counts, finite drawing bounds, monotonic
distances, segment boundaries and profile consistency before presentation.
Geographic coordinates and original document data stay in the sandbox.
Route previews use the existing memory cache with format and palette identity;
visible previews reload on theme changes. No browser thumbnail job is added.

## Browser worker pool

Columns, List, and Icons share one lazy process-wide pool, retained across
navigation, view changes, and windows. **Settings → General → Performance →
Thumbnail workers** sets its maximum live (default: available parallelism capped
at four; range 1–16). The saved `thumbnail_workers` preference takes precedence
over `STRATA_THUMBNAIL_WORKERS`, which seeds the default when no count is saved
(invalid values use the CPU-based default). Lowering the limit lets active jobs
finish and retires excess idle supervisors. This includes browser media-metadata
probes, not preview playback or Properties inspection.

Idle supervisors stop after **60 seconds without a job**, and the pool can shrink
to zero while Strata stays open. `STRATA_THUMBNAIL_IDLE_SECONDS` overrides this at
startup (positive integer seconds, capped at 86,400; zero/invalid values use 60).
Each completed lease resets that worker's idle clock; busy decoders are never
interrupted by idle expiry. The existing lifetime launcher waits for the next
expiry, without a polling timer or another maintenance thread. New misses start
workers lazily again, within the same process-wide limit. This releases sandbox
process memory, not application-side thumbnail caches or the small launcher/cache
executor threads, so displayed and cached thumbnails remain available.

The main process opens regular sources read-only and sends descriptors over a
private Unix socket. A persistent bubblewrap **supervisor** handles only this
small control protocol, never original media. Each job forks a disposable decoder
from that codec-free process image, avoiding a helper exec per file. The setup
child creates fresh user/mount/PID/IPC namespaces and private `/tmp` and `/dev/shm`. The decoder receives no control socket or browsing-directory mount. A per-job,
write-only pipe sends results straight to the application: the supervisor never
buffers image/metadata bytes that a later fork could inherit. Exiting the job's
PID namespace terminates all descendants. Per-job CPU, address-space,
file-size and core limits do not accumulate over the supervisor's lifetime;
parent-enforced absolute deadlines retire stuck supervisors. A process-lifetime
launcher thread owns bubblewrap's parent-death relationship, independent of
short-lived metadata threads. Ordinary unbinds
remove subscribers without killing healthy supervisors.

Read-only descriptors alone are not a read-only filesystem boundary: a codec
could reopen `/proc/self/fd` for writing or change source attributes. Jobs require
fully enforced Landlock filesystem-write protection, including truncation (ABI 3), permitting writes
only to private scratch mounts and `/dev/null`. An inherited seccomp filter also
blocks attribute mutation, filesystem ioctls, and io_uring, which Landlock does
not fully mediate. It permits the Linux 6.6 syscall-number range except these
operations; unknown syscalls, alternate ABIs, and newer mutation interfaces fail
closed. All setup completes before parsing a file. On systems without Landlock
ABI 3, the pool retains the original one-shot read-only-bind bubblewrap path,
with the same concurrency budget; it never silently decodes without protection.
Some hosts let bubblewrap start but deny nested namespaces to everything inside
it, for example AppArmor's `unpriv_bwrap` profile on Ubuntu 24.04 and its
derivatives. Each supervisor therefore probes job-namespace setup before its
first job and answers with a one-byte handshake: ready, or restricted when the
probe was denied permission. A restricted answer switches the pool to the same
one-shot path for the rest of the process. Any other startup failure (exit
before the handshake, a failed probe fork, resource exhaustion, or the startup
deadline) fails only that request, and the next request starts a supervisor again.
GDK Pixbuf's glycin loaders cannot start their own bubblewrap sandbox inside a
job, because Landlock blocks its namespace setup, so they run directly under the
job's protections. The seccomp filter permits the loopback-interface lookup that
glycin's probe needs to detect this, and the persistent worker sets
`GLYCIN_DISABLE_SANDBOX` so newer glycin releases skip the probe. One-shot
sandboxes keep glycin's own sandbox. No GPU, network, desktop display, or session
bus is available to these workers.
Fork/namespace setup is confined to a checked single-threaded helper boundary;
see [the unsafe-code policy](unsafe-code.md#browser-sandbox-fork-boundary).

Source versions include device/inode, size, and nanosecond mtime/ctime. Shared
in-flight gates and a bounded result cache reuse image dimensions returned by
thumbnail decoding. Fresh thumbnail results also deliver these details directly
to still-bound browser entries, without waiting for the metadata queue. Recycled
and unbound targets cannot receive these updates. Image metadata-only jobs prefer the image header over
`ffprobe`; video/audio metadata still uses a bounded `ffprobe` operation. Video
thumbnailing and probing retain their existing separate tools, but no longer
start independent bubblewrap instances on the persistent path. Metadata and
thumbnail failures are independent. Worker results are checked against the source
version, and row request IDs reject obsolete UI completions.

Cache reads and rendering have separate bounded queues and dedicated thread
executors; decoder waits never occupy GIO's listing threads. Thumbnail admission
does not wait for a GIO metadata fill. Lookup resolves local size/mtime off the
UI thread, then rechecks the RAM cache before decoding a disk hit.
All views reuse the canonical 256-pixel RAM rendition irrespective of icon size;
the Freedesktop `large` disk cache remains unchanged. Entries Strata stores name it in
the specification's `Software` key. A JPEG or TIFF entry without that key is rendered
again: earlier releases wrote none and cached those pictures as stored, not upright.
Files anywhere under
`$XDG_CACHE_HOME/thumbnails` are never looked up or stored there, so browsing the
cache itself renders its entries in memory only instead of thumbnailing them
recursively. These thumbnail caches do not
carry source dimensions or duration: cache hits still use the separately prioritized
metadata path, whereas fresh image decodes publish their source dimensions directly.
PNG image decoding runs off the UI thread. Persistence remains bounded and
asynchronous.

Scheduling ranks visible targets before a small overscan region across enclosing
scrollers (including horizontally hidden Columns panes). Offscreen requests stay
deferred, and scroll changes reprioritize work outside layout.
RAM hits remain available while scrolling. Metadata requests batch without a fixed
100 ms delay, and identical in-flight file requests are reused.
With more than one render slot, slow
RAW/PDF/video and embedded-model work leaves capacity for ordinary images. Browser metadata admission
uses the same viewport policy; cheap filesystem metadata is published before
media inspection or directory counting. Each completed detail is published
without waiting for other probes. Viewport fills keep one active batch per folder,
with at most 16 entries; new requests do not cancel it. Scroll updates reorder the
remaining backlog with visible entries first, then overscan, then offscreen work.
At the pending-queue limit, visible/overscan requests displace the backlog's tail
instead of being dropped. Existing requests are promoted before admitting new ones;
the active batch is never cancelled. Displaced offscreen entries request details
again when they become visible.

At most one metadata probe occupies the shared worker pool at a time. While both
classes are waiting, a probe gets a turn after four thumbnail admissions, rather
than waiting indefinitely for the thumbnail queue to empty. No worker is reserved
when metadata is absent, and the existing slow-work limit still leaves room for
ordinary images when the pool has multiple slots. This is admission fairness,
not a wall-clock guarantee: long probes, source I/O, and the existing fill budget
can still delay details; a one-worker configuration must serialize decoding and
probing.

Still-image quick previews and document media (images, Mermaid diagrams, equations) reuse
the same supervisor implementation through a **second pool**, so an interactive
Space preview never queues behind a scrolled directory's thumbnail flood. Both
pools share the launcher thread, idle retirement, per-job isolation, and cache
machinery; the cache keys results by source version *and* operation so a
256-pixel thumbnail can never satisfy an 800-pixel preview of the same file.
Each preview still runs in a freshly forked, Landlock/seccomp-confined decoder
with per-job resource limits — only the supervisor process is reused.

`RUST_LOG=strata::sandbox::browser=debug` records supervisor starts and operation
latencies and idle retirements without source paths. It is useful for verifying
reuse: repeated cold files within the idle timeout should produce jobs, not a new
`browser sandbox started` line per file.

## Bundled interface icons

Strata's bundled Lucide and Catppuccin SVGs are trusted application resources
compiled into `strata-kit` (`crates/strata-kit/icons/README.md`), not browser files.
They render directly through Rune's vector/SVG icon pipeline without invoking
GdkPixbuf/Glycin loaders during row binding or live theme changes.

This in-process icon path is not used for user SVGs, phone photos, or thumbnails
of originals; those keep their sandbox boundary. User SVG previews and
thumbnails, Markdown SVGs, Mermaid diagrams, and equation output use a separate
`resvg` path inside the sandbox, with image references disabled and system font
loading enabled only when the document contains text.

## Remote still-image previews

Still images on GIO/GVfs locations (including phone camera, AFC, and MTP storage)
can use the preview pane and Space quick preview. The application streams the
selected original to a randomly named mode-0600 temporary file before invoking
the same image sandbox as local files. Only a short alphanumeric extension is
preserved; remote names never choose a local path. The displayed entry and its
actions retain the original URI.

Still-image transfers have a 64-MiB byte limit and a 30-second total deadline. Known
oversized files are rejected before opening; the stream limit also applies when
size metadata is missing or inaccurate. At most four transfers/staged originals
can be active per process, including ones waiting for cancellation or decoding.
A busy request fails with an explanatory message rather than starting another
unbounded transfer. Downloads run off the UI thread.

Changing selection or closing the preview cancels GIO. A backend that is slow to
acknowledge cancellation retains its slot until its worker exits. Partial files
are removed on transfer failure; successful inputs remain owned by the decoder
worker and are removed when it exits, even if the UI has already cancelled the
request. Normal cleanup does not guarantee removal after a process crash or
forced termination. Remote previews do not populate the persistent thumbnail
cache or the in-memory rendered-preview cache, and originals are never modified.

MOV and MP4 previews use the same staging boundary, with a 256-MiB byte limit
and 60-second deadline, and share the four-input admission limit with images.
Playback starts only after download completes. The sandboxed media descriptor
retains the temporary file and its admission permit across player clones,
seeks, resizing, and paused-worker restart. The final player/worker owner removes
the input, including cancellation and decoder-error paths; no compressed input
is handed to an in-process media parser.

Remote PDFs, animated GIFs, audio, and other video formats remain unsupported:
copy them locally first. In particular, remote PDF rendering needs a shared document
snapshot before it can safely request multiple pages without repeated downloads.
Supported still-image formats continue to depend on installed sandbox decoder tools;
HEIC/HEIF can use ImageMagick with libheif inside the image sandbox.

### Camera file-list thumbnails

Camera/PTP rows use the backend's `preview::icon` / `GLoadableIcon` interface.
GVfs's gphoto2 implementation requests `GP_FILE_TYPE_PREVIEW`, not the original.
Missing or failed previews leave the ordinary file icon; Strata does not fall
back to downloading full photos for thumbnails.

Retrieval is asynchronous, limited to 1 MiB and 15 seconds. These jobs share the
configurable browser render admission budget and bounded thumbnail queues, with
row-binding cancellation.
The compressed preview is written to a random mode-0600 temporary file, decoded
by the existing image-thumbnail sandbox, and removed after the decoder exits.
Only the normalized PNG reaches the UI. Generated camera thumbnails use the bounded
in-memory cache, never the persistent thumbnail cache. AFC and MTP file-list
thumbnails are not enabled by this path.

Complete Photos scans yield between batches to give visible thumbnails a bounded
turn on the camera connection. If the viewport is at the top, incoming batches
leave it there instead of following the old first photo down the sorted list.
After the user scrolls, normal viewport anchoring applies; background selection updates do
not reveal the selected photo. The initial folder listing still depends on GVfs
finishing that folder's enumeration before it publishes entries.

## Media metadata

File Properties shows available source-media details: image
resolution; audio/video duration and overall bitrate; video codec, frame rate and
HDR system; audio codec, sample rate, and channel count; and subtitle track and
chapter counts. The probe also returns the pixel format, colour transfer,
channel layout, chapter times with sanitized titles (at most 200) and subtitle
languages (at most 64 tracks) for the video preview's badges. These describe
the original file, not the preview's scaled frames or resampled audio. Attached
album artwork is not reported as a video track, and still images do not show
synthetic video timing.
For ordinary images and audio/video, missing individual fields are omitted; an
unsuccessful inspection shows `Media: Unavailable` without blocking the other
file information.

Properties uses an asynchronous inspector. Only regular files with a
local source are inspected; remote files are not downloaded for metadata. The
inspector runs `ffprobe` inside the existing software-only bubblewrap sandbox,
with a four-second probe timeout and a 256 KiB JSON limit. Image information can
fall back to GDK Pixbuf inside that same sandbox. The enclosing helper retains
the existing memory, CPU, and wall-time limits and receives no GPU access. Media
sandboxes expose only the optional BLAS/LAPACK runtime alternatives for supported
x86-64 and ARM64 Debian-family installations, not all of `/etc/alternatives`. Every
sandbox additionally exposes only the optional GL dispatch alternatives
(`glx--*`) that the helper itself needs to start on those installations. Only
validated numeric fields and bounded codec identifiers reach the UI, not arbitrary
embedded tags. Closing Properties cancels its work and prevents stale results
from appearing. Ordinary image and audio/video previews retain their normal size,
modified date, and type information; they do not run this metadata inspector.

Camera RAW files additionally show **Dimensions, Camera, Lens, Focal length,
Shutter speed, ISO, and GPS coordinates**, in that order, in both the preview
panel and Properties. All seven fields remain visible; missing or unreadable
values show `N/A`. Dimensions describe the original image, account for orientation,
and never use an embedded thumbnail's size. GPS is signed decimal latitude,
then longitude; there is no reverse geocoding or network request. Shutter speeds
use `1/N s` for integer reciprocals and decimal seconds otherwise (for example,
`0.3 s`, not `1/3.333 s`).

RAW inspection reuses LibRaw's `raw-identify -v` or classic `dcraw -i -v` when
installed, with a three-second limit per identification attempt. The bundled
`kamadak-exif` reader supplements capture and GPS tags from supported EXIF
containers, including TIFF-based RAW files, without decoding pixels. It is also
the fallback when those optional utilities are absent. ImageMagick's RAW metadata
output is not used: DNG redirection and incomplete EXIF exposure vary by version.
Support depends on the format and available tools; unavailable tags in other
RAW containers remain `N/A`.

Both parsers run only inside a short-lived, software-only sandbox with the
existing 512 MiB input limit, memory/CPU/wall-time limits, and a 256 KiB output
budget. Only the seven validated properties reach the UI; camera/lens strings
are bounded plain text. Locally backed Trash entries use their existing local
thumbnail source, recognizing the original display-name extension even when the
stored filename has a collision suffix. Remote RAW files are not downloaded for
metadata and show `N/A`. Selection changes and closing either surface cancel
pending work.
RAW preview labels remain in place during selection debounce and metadata loading;
only their values reset to `N/A` and update when inspection completes.
Detailed RAW inspection does not run for browser thumbnails.

Windows programs (`.exe`) and libraries (`.dll`) show **Product name, File
description, File version, Company name, Format, Architecture, Subsystem, DLL,
and Built** in the same two places. Only fields the file fills in are listed, so a
file that is not a PE image, such as a DOS program or a renamed script, shows
none. Without a version string, File version comes from the numeric version
field. Built is the linker's timestamp; it is left out when it is zero, in the
future, or a content hash, which reproducible builds mark in their debug
directory. Remote programs are not downloaded for an icon or details.

A program's icon is its thumbnail and its preview: the largest usable image of
the first icon group, which is the one Windows shows. Without one, the thumbnail
stays the file icon and the preview says there is none. Strata reads the headers,
the resource tree and those resources itself, inside the sandbox, with bounded
offsets and sizes (at most 4 MiB a resource). It never runs the program, and needs
no extra package.

## Incremental media playback

```text
One original local file (read-only)
  -> bubblewrap: ffprobe + FFmpeg video/audio decoding and scaling
  -> bounded, validated RGBA frames and PCM blocks
  -> Strata media player: Rune GPU frame presentation
                        + Rune PCM audio output (`rune::AudioOutput`:
                          dlopen PulseAudio/PipeWire or ALSA, silent clock fallback)
```

There is no compressed-video encoding, normalized MP4/WebM temporary file,
compressed-media pipeline, or original-file URI in the player. FFmpeg's
`rawvideo` output packs RGBA pixels; `pcm_s16le` packs decoded samples.
`rune::AudioOutput` receives only validated fixed-format PCM
blocks and streams them through runtime-loaded `libpulse-simple` or `libasound`
(falling back to a silent software clock when neither audio server is available).
No decoder-provided path, pipeline, caps string, or compressed packet crosses
into an unsandboxed media parser.

A media worker uses separate FFmpeg video and audio processes when both tracks
exist. Each decodes only its selected track. This avoids cross-output pipe
deadlocks with sparse/VFR video or attached cover art. Both processes remain in
one sandbox, with access to the same single input. Cover art in a video preview
is decoded once in software and retained alongside audio; audio files play
through an audio-only session that never decodes artwork into frames.
Video timing is normalized **inside the sandbox** to 30 fps, including holding
VFR/GIF frames. Audio is 48 kHz, stereo, interleaved signed 16-bit little-endian
PCM. Resampling preserves gaps/offsets relative to the common source timeline.

Previews play **the entire source**, without a 30-second playback cap. Seeking
restarts the sandbox at the requested source position, rounded down to the 30-fps
grid. A seek whose decoder dies before its first frame, as happens past the real
end of a truncated download whose header overstates the duration, resumes where
playback was instead of ending the preview. Video retains decoder preroll so a seek into a VFR gap can show the frame
covering that point. Short GIFs still batch loops into a 30-second generation,
with seeks mapped to their animation phase to avoid restarting a process every
cycle; this does not truncate the animation. Longer GIFs play their complete
animation before looping.

Animated WebP follows the same timing and looping rules, decoded inside the
sandbox by the built-in WebP decoder rather than FFmpeg so it does not depend on
FFmpeg's `webp_anim` demuxer. The cycle period is the sum of the `ANMF` frame
durations (0 ms delays fall back to 100 ms), read from chunk headers without
decoding pixels, bounded by the 50 MP source pixel budget and a 100,000-frame
limit. Short animations under 30 seconds loop inside a 30-second generation with
phase-preserving seeks and a bounded 32 MiB single-cycle decoded frame cache;
longer animations play their complete animation before looping and seek
linearly, and storyboards are rejected.

Files without a reported duration play until decoded EOF. Their timeline remains
unknown and seeking is disabled until the actual end is established; pause/idle
resume still retains the playback position. The wire's representable terminal
tick (about 4.5 years at 30 fps) is an arithmetic ceiling and unknown-duration
sentinel, not a practical preview-length policy.

The decode rectangle follows the pane's logical size times display scale, capped
at 1280 pixels on either axis. Frames preserve display aspect ratio, including
sample aspect ratio/right-angle rotation, without unnecessarily enlarging small
sources. Resizes settle for 250 ms; the previous texture remains visible.
Shrinking the pane never restarts decoding: the larger frames are downsampled on
screen and the next seek or restart adopts the smaller size. Growing restarts at
the current playback position only when the fitted frame would grow by 8 % or
more, so a resize costs at most one restart. A paused resize/seek stays paused. Mute/volume preferences initialize and update every player's raw-audio
output live; backend preference changes apply on the next preview request.

## Audio previews

Audio files open in a now-playing view with artwork, tags, a live spectrum, and a
waveform scrubber. Each part is sandboxed or derived from already-validated data:

- **Playback** uses the incremental media path with the `preview-audio`
  operation, which ignores attached pictures before validating dimensions.
  Broken or oversized artwork cannot prevent playback. A real video stream
  overrides the filename's audio type: the stream header selects the video view,
  including its normal resize and resume behavior. Pure audio never restarts on resize.
- **Artwork** comes from a separate `audio-cover` operation that maps exactly one
  attached-picture stream (tagged front cover first, otherwise the first picture)
  and scales it to at most 800×800 inside the sandbox. The result is validated like
  any preview PNG; the exact `null` payload means the probe found no artwork,
  distinct from a failed lookup. Playback, cover extraction and waveform decoding
  share FFmpeg allocation, pixel and filter-thread limits. Without embedded art, the first of
  `cover`, `folder`, `front`, `album`, or `albumart` (`.jpg`, `.jpeg`, `.png`,
  `.webp`) in the same local folder is decoded by the pooled image-preview
  helper. Remote files use embedded art only.
- **Tags** come from an `audio-tags` `ffprobe` operation limited to title, artist,
  album, album artist, and track number/total, bounded like media metadata. The
  parent removes control and bidirectional-override characters, collapses
  whitespace, caps each value at 200 characters, and shows them as plain text.
- **The spectrum** is computed in the application from the PCM it already plays,
  aligned to the audio sink's clock rather than to the decoder, so no extra
  parser or media framework sees the stream. It keeps one second
  behind the playhead plus everything decoded ahead of it, so it follows the
  sink however far the device delays playback.
- **The waveform overview** uses the media stream's initial 50 ms selection delay.
  Once the stream confirms audio and a known duration, the overview needs no
  second delay and does not wait for video thumbnails. One `audio-peaks` operation
  runs at a time with niceness 10. It streams `STRPEAK1` records: a header with
  1,024 buckets and the duration, then in-order runs of at most 256 one-byte RMS
  levels and an explicit empty end run. The parent rejects gaps, oversized or
  out-of-range runs, trailing output, and helper failure. Changing tracks cancels
  the decode, a 90-second limit bounds it, and finished overviews are cached in
  memory for 64 tracks. Unknown durations, failures, and timeouts keep the plain
  progress line.

Audio previews always start from the beginning, like a music player, and do not
remember where they stopped. Video previews reopen where they were closed, unless
they had played less than a second or reached the end.

Uncached tags and artwork also wait 50 ms; cache hits are immediate. Completed
lookups are cached for the last 12 tracks, but failed or cancelled lookups are
retried on revisiting. Folder artwork is separately cached for 12 directories,
with source-version checks before reuse. Consecutive audio files reuse one view.
The current artwork stays in place while details load, and only different artwork
crossfades. Cached artwork textures scale during resizing and regenerate after
120 ms at a stable size.

Previous/next skip playlists and MIDI. During filtering they follow visible audio
results, including subfolders, and untagged captions read “X of Y in results”
instead of “X of Y in folder”. Playback errors remain visible inside the audio
view without disabling track navigation. Tracks never advance automatically.

## Video previews

Video files open in a now-playing view of their own, laid out like the audio
view: the frame is the hero, the header with the file's position among the
folder's videos, the volume control, the title and the badges sits directly
under it, then the timeline and the same previous/play/next transport, with
the whole stack centred in the pane. The frame keeps its place from the first
paint, sized by the poster's aspect until the probe answers. Clicking the frame
toggles playback; there is no separate centre button. Consecutive video files
reuse one view, like audio. Previous/next step to the previous or next file of
the same media family, so audio steps to audio and video to video, following
visible search results like audio does. In every view, a local file joins the
sequence by its content, not its name: a file whose metadata probe found no media,
or whose leading bytes are text, is neither counted nor stepped to. Files the
probe has not reached yet are checked by reading their first 8 KiB off the UI
thread, outward from the shown file in growing chunks, as background work through
their mount's [request lane](filesystem-compatibility.md#request-lanes): while
other requests keep the mount busy the reads wait their turn, for up to 10 s
across all their folders, and once it stalls they give up at once, except the
one read let in to find out whether the mount answers again. Until a file
answers it stays out, and the position and previous/next buttons update after each
chunk. When the shown file changes, reading starts again outward from it, and
files not read before the wait ran out, that could not be read, or whose mount
stalled are asked again. Reading stops when the preview closes or replaces the
player with another kind of preview. Answers belong to one preview and last while
its listing shows the file. Remote (GVfs) locations and route files still go by
their name. Playback errors remain visible inside the view without disabling
navigation. The timeline uses the audio view's waveform slider with the same
played range, playhead and hover line, plus chapter ticks. Peaks appear as
batches arrive, even while the storyboard is still loading.

Badges under the title summarise the file from the same bounded `media-metadata`
`ffprobe` operation that File Properties uses: resolution class by the long
edge (SD, 720p, 1080p, 2K, 4K, 8K), HDR10 or HLG from the transfer
characteristics, 10-, 12- or 16-bit from the pixel format, rounded frame rate,
video codec, audio codec with channel layout, and a captions badge counting
embedded subtitle tracks plus subtitle files named after the video (`clip.srt`,
`clip.en.vtt`, and the `ass`, `ssa` and `sub` extensions), found by a bounded
scan of the original's folder off the UI thread. Chapter starts become ticks on
the timeline and chapter titles join the time in the storyboard bubble; nothing
renders subtitles over the frames. The probe starts after the same 50 ms settle as audio
details, is cancelled when the selection moves on, and completed results are
cached for the last 12 files. Until it answers, empty pills hold the row; a
failed probe leaves the row empty. Badges fade in with a short stagger once per
file, or appear at once under reduced motion; they never animate while idle.

The timeline shows a storyboard bubble while the pointer hovers or drags: the
keyframe nearest that time with its timestamp, or an empty cell until one has
arrived. A seek covers the stale frame with the nearest cell until the new frame
is decoded, so scrubbing never shows a frozen picture. Cells come from a
`video-storyboard` operation that starts only after the first frame is on screen
plus the 50 ms settle. Each process can run one storyboard and one waveform
worker concurrently at niceness 10. Neither waits for the other, and both are
cancelled when the selection moves on. The helper probes once,
then runs one software `ffmpeg` decode per cell of the keyframe at or before its
time (the frame a seek there lands on), with an input seek and `-skip_frame
nokey`, so the cost scales with the cell count rather than the file
length: 8 to 48 cells at one per two seconds, 128 pixels on the long edge,
never enlarged, in binary-subdivision order so the middle, quarters and eighths
arrive first. The `STRSTB01` stream carries a sheet header and raw RGBA cells
whose exact length, unique index and explicit end the parent checks; cells a seek
could not produce are absent and the nearest neighbour stands in. Clips under
four seconds, animations, attached pictures, raw elementary streams and unknown
durations have no storyboard. A 90-second limit bounds the decode, and finished
or partial boards are cached in memory for the last 8 clips (at most about 14
MB); a partial board keeps its decoded cells while the next visit decodes the
board again.

Opening a previewed video externally, with **Enter**, the header's Open button
or activation in the listing, pauses the preview and hands its position to the
default player. A file opened while its preview is still loading, as the second
click of a double-click does, stays paused once that preview lands instead of
autoplaying beside the player; moving to another file or pressing play lifts
the hold. The launcher inserts the player's start option into its desktop
`Exec` line before the file placeholder (or a bare `--`), seen through `env`
and Flatpak wrappers: `--start` for mpv, `--start-time` for VLC, `--mpv-start`
for Celluloid and `-ss` for MPlayer. Unknown players, failed timed launches and
positions within a second of either end open the file plainly. The launch uses
the display's launch context, so the player gets startup notification.

With **Preview autoplay** on, playback starts silent: the player scales its
output by a fade gain on top of the saved volume, which it never changes. The
gain rises on a slow-in, slow-out curve (a smoothstep squared, so the ear hears
an even rise), over 1 s from the first frame for video and over 0.5 s from the
first sample for audio, applied smoothly on the PCM sink's volume control. Files shorter
than 10 s would lose most of themselves to the rise, so they play at full volume
from the start; unknown durations ease in. A muted
saved state skips the ramp, and any play, pause, seek, volume or mute input, or
moving to another file, ends it immediately.

Ambient light bleeds the frame's border colours into a 24-pixel band around the
picture. While the poster stands in, the band takes its colours from the cached
thumbnail and the live frames ease in from there. The player samples a 6×4 grid
of a few pixels each from a decoded frame at most ten times a second, the view
eases towards it and uploads it as a tiny texture that the GPU scales with linear
filtering under the picture, and four gradients fade the band into the pane.
There is no blur, no per-frame CPU work beyond those samples, and nothing updates
while playback is paused. The light follows the **Element glow** preference,
which also releases the band, and stays off under reduced motion.

The frame area never shows a spinner. Until the first decoded frame it shows the
listing's cached thumbnail dimmed as a poster when that rendition is already in
memory, otherwise the picture's own surface colour, at the probed aspect once
the header has arrived, with no outline so the edge does not change when the
frame lands. A clip that resumes where it stopped shows the cell of its cached
storyboard nearest that point instead, at the seek cover's strength, so the
stand-in matches the frame about to arrive rather than the opening one.
The lookup never queues thumbnail work. The first frame fades the stand-in out
over 150 ms, or replaces it at once under reduced motion. Every media stream
waits 50 ms before starting its sandbox session, so a selection that moves on
within that window spawns no decoder.

## Wire validation and budgets

The versioned `STRRAW01` little-endian protocol has a 40-byte header: magic,
width, height, exact RGBA stride, audio-present flag, duration in microseconds,
starting tick, and a zero reserved field. Each 24-byte record contains its type,
tick, timestamp, and video/audio lengths. Frame records are followed by exactly
those payloads; an explicit end record has no payload. EOF alone is not success.

The parent independently checks:

- version/reserved fields, flags, requested dimensions, stride, and arithmetic;
- positive duration within the `u32` terminal-tick range and the requested start
  tick; the maximum representable duration denotes an unknown source duration;
- strictly consecutive ticks below the declared duration, exact
  `floor(tick * 1,000,000 / 30)` timestamps, and an end tick that cannot overflow;
- video length exactly `width * height * 4`, at most 6,553,600 bytes;
- PCM length exactly 6,400 bytes per tick (1,600 stereo samples); the first
  record of a generation carries 61 blocks because audio runs 60 ticks (2 s)
  ahead of video, and the last block is truncated to the advertised content
  duration before audio output;
- end timestamp/lengths, no trailing output, and successful helper exit.

Lengths are checked **before allocation**. Helper buffers cannot mutate GPU textures:
pipe reads create owned RGBA pixel buffers (`Vec<u8>`) that Rune uploads to the GPU
via `Pixels`, with no shared writable memory between the helper and the UI process.

The worker-to-UI queue holds three records, the presentation queue three frames,
and a worker may hold one pending frame. Including the displayed CPU frame,
that is at most eight directly application-held frames (50 MiB at the maximum
square size), plus small audio buffers and bounded kernel pipes. Audio never
pins frames to stay ahead of a slow sink: the first record of a generation
carries a 2-second PCM lead and later records run that far ahead of their frame,
so a sink that only starts once its own buffer fills, or whose device delay is
subtracted from its reported position (PipeWire-Pulse, Bluetooth A2DP), is
primed before playback starts. Audio files additionally read ahead until the
audio sink buffer is full rather than until the playhead moves, so no device
delay can starve them; video keeps its three-frame queue, which bounds the
start-up delay it tolerates at the lead. FFmpeg's input and output packet queues
are limited to two packets each, and the PCM sink buffer is bounded at 66 blocks
(2.2 s, about 420 KiB).
GPU/driver rendering caches and codec working memory are additional, not part of
that application-buffer claim. Total decoded bytes scale with playback duration,
but queued memory does not: no complete clip is accumulated. Seeking/looping
begins a new memory-bounded generation.

There is **no whole-clip media cache**. Closing or revisiting a file requires a new
decode. The existing byte/entry-bounded image/PDF preview cache is unchanged.
Image renders preserve small source dimensions so the UI can enforce its 2×
upscaling limit. Image previews do not use normalized shared-thumbnail
placeholders, which can already be enlarged and lack reliable native dimensions;
they request the bounded full render immediately. PDFs likewise wait for a bounded
page render with verified page count.

A still image zoomed past its 800-pixel preview asks for a sharper render once the
zoom has rested for 150 ms: the one-shot `preview-image-at` operation renders the
local file into a box between 800 and 2,560 pixels a side, sized to the zoomed
picture and never larger than the source (an SVG's own size). 2,560² RGBA stays
within the 32 MiB output limit even uncompressed. These renders take a
heavy-preview permit, bypass the preview cache and never replace the shared
thumbnail; the viewer drops one that is superseded by a closer zoom, and does not
ask again after one fails or comes back no sharper than what it shows. Camera RAW,
cover and model previews, and remote files, keep their single render. File-list
thumbnail storage/reuse is unchanged.

## Scheduling and deadlines

At most **four media sessions per application process** may own workers, across
browser windows and choosers sharing that process. Each owns one parent reader
thread and at most two FFmpeg decoding processes. A fifth request reports busy
instead of interrupting another player. The slot is retained through buffered
playback, so a fifth player cannot steal it between GIF loops. A short 250-ms
acquisition grace allows
an obsolete worker to finish cancellation. Separate application/portal processes
have separate limits, not a machine-global scheduler.

| State | Bound / behavior |
| --- | --- |
| Startup or seek | 22 seconds from request to first frame; includes a 4-second probe, hardware attempts of at most 4 seconds each / 8 seconds combined, and up to 8 seconds for software. Isolated seeks restart at once. Bursts wait for 60 ms of quiet and at least 200 ms since the last seek decoder started. |
| Active decoding | 8 seconds for a complete next record, not a deadline restarted by each byte. A stall mid-playback (frozen audio clock, decoder/worker failure, audio-sink error) restarts at the last position up to 3 times, then fails with the last error. |
| Backpressure | A full queue stops consumption and propagates pressure through bounded pipes; it does not accumulate a whole clip. Audio files read ahead until the audio sink queue is full, video until the presentation queue is, never until the playhead moves. Waiting for the consumer is not charged as decoder progress time. |
| Audio clock | Until the sink first advances after a start, seek or resume, the playhead and video hold their position instead of leading on wall time, so a start-up or resume delay never snaps the playhead back; the 3-second stuck-clock recovery is armed only once the clock has run, leaving the 8-second progress watchdog as the bound for a sink that never starts. After that, a stalled clock lets video lead on wall time by at most 2 seconds. |
| Paused | Keep position, frame and bounded queues for 30 seconds, then cancel the worker, drop PCM output/queues, and stop the polling timer. The displayed frame and position remain. Resume or a paused seek starts a new bounded decode. |
| Close / selection change / destruction | Cancel promptly; pipe/queue waits check cancellation at 10–20-ms intervals. Kill/reap the renderer and its sandbox descendants, then wait for the sandbox's namespace (below). No join of a blocked pipe reader on the UI thread. |
| A file operation changes the file | Stop as on close, refuse new work on the file until the operation ends, then follow the selection again (below). |
| End / malformed output / failure | Release the worker; malformed/truncated output, unavailable decoding and unsuccessful exit fail closed. No unsandboxed fallback. End-of-audio allows only sample-grid rounding (at most 22 µs), not a stalled clock. |

The old batch-conversion wall timeout does not govern a paused real-time player.
The limits do not promise instant startup, zero-latency seeking, or a total RAM
plateau for every toolkit/driver.

## Releasing files for file operations

Every sandbox, pooled decode, media session and in-process read registers the
file it reads, by the path it was given and by its real path, in
`crates/strata-core/src/file_activity.rs` before it opens anything. Before a delete, Trash,
move, rename, Replace, Merge, undo, restore, Empty Trash or unmount changes an
item, the operation stops every registered read of the item and of anything
inside it and waits, at most 2 seconds, until they have ended; reads that would
start meanwhile fail with "This item is being changed by a file operation." On
NFS, SMB and FUSE mounts a read still open there would leave the deleted file
behind under a hidden name, keep its folder from being removed or renamed, or
keep an unmounted filesystem alive. See
[Files that are still open](filesystem-compatibility.md#files-that-are-still-open).

- A preview drawer showing the item, or a file inside it, clears its target,
  which stops playback, waveform and storyboard work. When the operation ends,
  it shows the browser's focused entry again: the item at its new name after a
  rename or move, the same file after a failed operation.
- A thumbnail or metadata probe stopped or refused this way is not cached as a
  failure; thumbnails still bound are asked for again when the operation ends.
- bubblewrap reports its namespace's first process through `--info-fd`, on the
  sandbox's otherwise unused stderr, and Strata opens a pidfd on it while the
  sandbox runs. After every exit of bubblewrap, killed or normal, it waits on
  that pidfd, at most 1 second, until the kernel has reaped the namespace and
  dropped its bind of the user's file. With bubblewrap 0.12.0 the namespace was
  still alive after nearly every exit; the wait costs about 2 ms after a kill and
  0.1 ms after a normal exit. A sandbox's read counts as ended only after it.

## Isolation and hardware policy

Bubblewrap retains the existing namespace/mount policy:

- new user, mount, PID, IPC, UTS, cgroup, and network namespaces;
- read-only `/usr` (or the build-configured runtime tree), required runtime
  libraries and font/ImageMagick configuration, the Strata executable, and
  exactly one canonicalized regular input file;
- writable private mode-0700 output directories for image providers and a
  size-limited (512 MiB) private `/tmp`; media uses pipes, not output mounts;
- an empty environment, nonexistent home, and no desktop, session-bus, or
  audio-server sockets. Only the application handles presentation/audio output.

Image/PDF parsing has a 512-MiB input cap, 2-GiB address-space cap, 512-MiB file
cap, 32-MiB parent output cap, 12-second wall limit and 10-second CPU limit.
Media has no input-file size cap, playback-duration policy cap, or cumulative CPU
limit; per-record sizes, queue limits, and progress deadlines bound active work. Each software FFmpeg process has a 2-GiB
address-space limit and a 512-MiB file limit; all decoding processes disable core
dumps and cap individual media allocations at 512 MiB and source frames at 50
million pixels. Accelerated decoders are exempt from the address-space and file
limits because drivers reserve large virtual ranges and sparse memfds; this is
not a hardware RSS cap.

Automatic tries VA-API, then Vulkan, then software. Explicit VA-API/Vulkan falls
directly back to software when its hardware attempts fail before output begins.
A failure after playback starts fails closed rather than silently splicing a new
backend into the stream. VA-API receives only safe `/dev/dri/renderD<digits>`
nodes; Vulkan/Automatic may also receive `/dev/nvidia<digits>` and `/dev/nvidiactl`.
Accelerated helpers receive read-only `/sys` for discovery and, when present,
read-only `/run/opengl-driver`, where NixOS publishes its Mesa, VA-API, and Vulkan
drivers. The driver files it links to must sit under `STRATA_SANDBOX_ROOT`, as they
do for a Nix package built with `/nix/store`. Software/image/PDF/thumbnail helpers
receive no GPU devices, `/sys`, or driver mount.

The conservative AMD Polaris default remains unchanged: an unset acceleration
preference resolves to software for PCI IDs `0x67c0–0x67df`, `0x67e0–0x67ff`, or
`0x6980–0x699f`. Explicit opt-in remains available. Removing the old encoder path
is not evidence for changing device defaults or declaring driver issues fixed.
GPU access still expands the helper's attack surface into driver code.

## Compatibility scope

Strata requires no GStreamer libraries at build time or runtime. Audio output uses
Rune's `AudioOutput` (`dlopen` of `libpulse-simple` for PulseAudio/PipeWire or
`libasound` for ALSA, falling back to a silent software clock when neither is
present). GDK Pixbuf is used only inside the sandboxed image
preview/thumbnail helpers.

The sandbox includes optional read-only binds of the BLAS/LAPACK alternatives used by
media helpers on x86-64 and ARM64 Debian-family installations, plus the GL
dispatch alternatives (`glx--*`) every helper needs to start there. This resolves their
runtime links without exposing the whole `/etc/alternatives` directory or the
rest of `/etc`. Canonical pinned-container HEIC, AVIF, MOV,
and MP4 preview tests exercise actual sandbox startup and decoding; installed
systems still depend on their available codec libraries.
