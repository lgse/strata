# Plugins

Strata supports sandboxed Luau (`.luau`) plugins for **file previews**
(extending the preview drawer with custom metadata cards, rendered images, and
interactive panels), **directory & item annotations** (`api_version = 2`:
status badges/dots, dimming, Columns-view semantic name tinting, sortable List
view columns, and header indicator pills), and **sidebar sections**
(`api_version = 3`: collapsible sidebar lists with navigable URIs, status dots,
and context-menu actions). Each plugin runs in an isolated Luau VM with strict
memory, time, and capability limits.

> For the complete, code-verified contract covering every manifest rule,
> lifecycle hook, `ViewNode` primitive, `ui.draw.*` op, semantic color token,
> `strata.*` host API, and sandbox limit, see the
> [Plugin API Reference](plugin-api.md).

## Where plugins live

Strata discovers plugins from two locations:

- **Bundled first-party plugins** (`data/plugins/` in the repository, installed
  under `$XDG_DATA_DIRS/strata/plugins/`): shipped with Strata. Bundled preview
  plugins are **disabled by default** and can be opted into individually from
  **Settings → Plugins**; bundled plugins declaring `default_enabled = true`
  (such as `strata.git-status` and `strata.tailscale-sftp`) are enabled out of
  the box and can be disabled or customized in **Settings → Plugins**.
- **User plugins** (`$XDG_CONFIG_HOME/strata/plugins/`, typically
  `~/.config/strata/plugins/`): enabled by default once installed. A user
  plugin with the same `id` overrides a bundled plugin.

Each plugin lives in its own directory containing a `manifest.toml`, an entry
script (default `init.luau`), and any local helper modules:

```text
~/.config/strata/plugins/acme.font-preview/
├── manifest.toml
├── init.luau
└── helpers.luau    # loaded via require("./helpers")
```

### Bundled first-party plugins

| ID | Kind / Tier | Default | Capabilities | Scope / File types |
| --- | --- | --- | --- | --- |
| `strata.git-status` | Annotations (`api_version = 2`) | Enabled | `process` *(sandboxed `git`, `scope = "ancestor_root"`, no `fs`)* | Git repositories (branch pill, status chips/dots, ignored dimming, sortable `Git status` column, clean repo badges in parent folders) |
| `strata.tailscale-sftp` | Sidebar (`api_version = 3`) | Enabled | `unix_http`, `clipboard` *(read-only Tailscale LocalAPI GET)* | Tailscale devices in a collapsible `TAILSCALE` sidebar section with OS icons, online/offline badges, and native SFTP auto-mount |
| `strata.font-preview` | Simple preview | Disabled | `process` *(optional `magick`/`convert`, pure-Luau RGBA fallback)* | `.ttf`, `.otf`, `.woff`, `.woff2`, `font/*` |
| `strata.farbfeld-preview` | Simple preview | Disabled | `process` *(ImageMagick `magick`/`convert` or `ff2png` inside `bwrap`, metadata fallback)* | `.ff`, `image/x-farbfeld` |
| `strata.cert-preview` | Simple preview | Disabled | `process`, `clipboard` *(optional `openssl`, pure-Luau PEM/DER fallback)* | `.pem`, `.crt`, `.cer`, `.der`, X.509 MIME types |
| `strata.hex-inspector` | Interactive panel | Disabled | *(none — pure Luau)* | `.bin`, `.elf`, `.o`, `.wasm`, `.rom`, `.img`, `.dat` |
| `strata.sqlite-preview` | Interactive panel | Disabled | `process`, `clipboard` *(optional `sqlite3`, pure-Luau header fallback)* | `.sqlite`, `.sqlite3`, `.db`, SQLite MIME types |

### Bundled Tailscale SFTP sidebar plugin (`strata.tailscale-sftp`)

`strata.tailscale-sftp` is a bundled first-party sidebar plugin
(`default_enabled = true`) that lists devices on your tailnet under a
collapsible **TAILSCALE** sidebar section and opens them over Strata's native
GIO/GVfs SFTP pipeline:

- **Automatic availability:** Enabled out of the box (and toggleable in
  **Settings → Plugins → Tailscale SFTP**), Strata queries `tailscaled` over
  its read-only LocalAPI Unix socket (`/run/tailscale/tailscaled.sock`, falling
  back to `/var/run/tailscale/tailscaled.sock` only when the primary socket does
  not exist). When `tailscaled` is not installed, the section hides cleanly.
- **SFTP auto-mount & sidebar deduplication:** Clicking an online peer opens
  `sftp://...` through Strata's validated remote location flow, preserving
  OpenSSH host-key verification, `~/.ssh/config` defaults, credential prompts,
  mount tracking, and **Disconnect**. Because the section declares
  `claim_mounted_shares = true` and publishes each peer's MagicDNS and
  Tailscale IP aliases via `match_uris`, mounted Tailscale SFTP shares stay
  under **TAILSCALE** instead of duplicating under **DEVICES** (and reappear
  under **DEVICES** automatically if the peer leaves the section or the plugin
  is disabled). Offline and expired devices appear dimmed with a **Connect
  anyway** context-menu action alongside **Copy Tailscale IP**, **Copy SFTP
  address**, and **Refresh**.
- **Configuration & per-device overrides:** Configure default SSH username, port,
  remote starting path, MagicDNS vs. Tailscale IP addressing, offline/self/Tailscale
  SSH visibility, ACL tag filters, and sort order in **Settings → Plugins → Tailscale
  SFTP**. Add **Per-device overrides** matching a device's short DNS label, full
  MagicDNS name, hostname, or Tailscale IP (case-insensitively) to customize
  username, port (`0` inherits the default port), remote path, or hide individual
  devices.

## `manifest.toml` reference

```toml
id = "acme.asset-preview"
name = "Asset Preview"
version = "1.0.0"
api_version = 3              # required; Strata plugin API version (1..=3; annotations >= 2, sidebar/unix_http >= 3)
default_enabled = false      # optional; bundled-only default enable state (default false)
description = "Inspects custom binary asset headers and thumbnails."
entry = "init.luau"          # relative POSIX path inside the plugin directory
kinds = ["preview"]          # "preview", "annotations", "sidebar", or any combination
capabilities = ["clipboard"] # optional: "clipboard", "fs", "process", "timer", "unix_http"

[preview]
# At least one of extensions, mime_types, or filename_globs is required.
extensions = ["pak", "asset"]
mime_types = ["application/x-acme-asset"]
filename_globs = ["*.asset.bin"]
priority = 10                # higher wins when multiple plugins match (default 0)
override_builtin = false     # true runs before Strata's built-in previewer

[defaults]
show_checksum = true
max_entries = 50
format = "compact"

[[settings_schema]]
key = "show_checksum"
label = "Show checksum"
description = "Display header checksum in the metadata footer"
section = "Details"
type = "bool"

[[settings_schema]]
key = "max_entries"
label = "Maximum entries"
section = "Display"
type = "int"
min = 10
max = 200
step = 10
unit = "items"

[[settings_schema]]
key = "format"
label = "Output format"
section = "Display"
type = "enum"
options = [
    { value = "compact", label = "Compact" },
    { value = "detailed", label = "Detailed" },
]
```

### Manifest validation rules

- `id`: non-empty ASCII matching `[A-Za-z0-9._-]` (cannot be `.` or `..`).
- `api_version`: required positive integer declaring the Strata plugin API
  version the plugin targets (currently `1..=3`; `"annotations"` plugins require
  `api_version >= 2`, and `"sidebar"` plugins or the `"unix_http"` capability
  require `api_version >= 3`). Missing or unsupported values isolate only that
  plugin into `Error` health with a compatibility message listing the supported
  version range.
- `default_enabled`: optional boolean honored only for bundled first-party
  plugins when `plugins.toml` has no explicit override (default `false`).
- `entry`: relative POSIX path staying inside the plugin directory (no `..`,
  absolute paths, or symlinks escaping the plugin directory).
- `[preview]`: required when `"preview"` is in `kinds`; at least one matcher
  entry must be non-empty. Candidate resolution orders matching plugins by
  `(override_builtin desc, priority desc, id asc)`.
- `[annotations]` & `[process]`: optional `api_version = 2` sections declaring
  directory marker matching (`ancestor_markers`, `child_markers`,
  `watch_root_paths`, `exclude_paths_setting`), up to 4 sortable List view
  columns (`[[annotations.columns]]`), and sandboxed subprocess mount scoping
  (`scope = "active_file" | "directory" | "ancestor_root"`, `allowed_programs`).
- `[sidebar]` & `[unix_http]`: `api_version = 3` sections required when
  `"sidebar"` is in `kinds` (`priority`, optional `refresh_interval_ms` in
  `5,000..=3,600,000` ms, and `1..=4` `[[sidebar.sections]]` declarations) and
  when `"unix_http"` is in `capabilities` (`1..=8` allowlisted absolute Unix
  socket paths in `allowed_sockets` and `1..=16` exact GET paths in
  `allowed_paths`).
- `[[settings_schema]]`: generates per-plugin controls in **Settings → Plugins**
  and indexes them in Settings Search. Supported `type` values:
  - `bool` — toggle switch
  - `int` (`min?`, `max?`, `step?`, `unit?`) — slider or numeric stepper
  - `float` (`min?`, `max?`, `step?`, `unit?`) — slider or numeric stepper
  - `enum` (`options = [{ value, label, description? }]`) — segmented control or dropdown
  - `string` (`placeholder?`, `secret?`) — text input
  - `string_list` — editable list of strings
  - `object_list` (`item_fields = [...]`) — editable list of structured records (nested up to depth 4)

User overrides are stored separately from `settings.toml` in
`$XDG_CONFIG_HOME/strata/plugins.toml` and merged over `[defaults]` before
reaching `ctx.config` and `strata.config.get()`.

### API version compatibility

`api_version` versions both the `manifest.toml` schema and the `strata.*` /
`ui.*` host contract. Strata currently supports `api_version = 1..=3` and
exposes the runtime's current integer version as `strata.api_version` (`3`) so
plugins can feature-detect host capabilities cleanly across API revisions.

## Authoring directory annotation plugins (`api_version = 2`)

Plugins declaring `kinds = ["annotations"]` (with `api_version = 2`) implement
`M.annotate_directory(ctx: DirectoryAnnotateCtx): DirectoryAnnotation?` and run
on a dedicated background worker (`strata-luau-annotator`) so directory scans
never stall interactive file previews or the UI thread.

```lua
--!strict
local M = {}

function M.annotate_directory(ctx: DirectoryAnnotateCtx): DirectoryAnnotation?
    if not ctx.scope_root then
        return { active = false, items = {} }
    end

    local items: { [string]: ItemAnnotation } = {}
    for _, entry in ctx.entries do
        if string.sub(entry.name, -4) == ".bak" then
            items[entry.name] = {
                dimmed = true,
                cells = { status = { text = "Backup", tone = "muted", muted = true, sort_rank = 10 } },
                a11y_label = "Backup file",
            }
        end
    end
    return {
        active = true,
        header_badges = { { id = "scope", text = "Workspace", tone = "neutral" } },
        items = items,
    }
end

return M
```

See [`data/plugins/strata.git-status/`](../data/plugins/strata.git-status/) for a
complete production example using `[annotations]`, `[process]`
(`scope = "ancestor_root"`, `allowed_programs = ["git"]`), `scope_epoch` LRU
caching, `present_watch_paths`, and `strata.i18n.tr`.

## Authoring preview plugins

An entry script returns a module table `M`. Returning `nil` from `M.preview` or
`M.open` (or `false` from `M.can_preview`) declines the file so Strata falls
through to the next matching plugin or its built-in previewer.

### Tier 1: Simple preview (`ui.simple_preview`)

Use Tier 1 when you want an optional zoomable image (file path, encoded PNG
bytes, or raw RGBA8 pixels) plus badges, structured key-value `info` rows,
notices, and quick action buttons without writing layout code.

```lua
--!strict
local M = {}

function M.preview(ctx: PreviewCtx): SimplePreview?
    local buf = strata.file.read_bytes(0, 16)
    if buffer.len(buf) < 5 or buffer.readstring(buf, 0, 4) ~= "ACME" then
        return nil -- fall through to next candidate or built-in viewer
    end

    local version = buffer.readu8(buf, 4)
    return ui.simple_preview({
        header_details = { "ACME Asset", string.format("v%d", version) },
        badges = {
            { label = "ACME", tone = "accent" },
            { label = string.format("v%d", version), tone = "muted" },
        },
        info = {
            { label = "FILE", value = ctx.file.name, copyable = true },
            { label = "FORMAT VERSION", value = tostring(version), monospace = true },
        },
        actions = {
            {
                label = "Copy name",
                icon = "strata-copy",
                handler = "copy_name",
                payload = ctx.file.name,
            },
        },
    })
end

function M.on_action(_state: any, action_id: string, payload: JsonValue?)
    if action_id == "copy_name" and type(payload) == "string" then
        strata.clipboard.copy(payload)
    end
end

return M
```

### Tier 2: Interactive panel preview (`ViewNode` IR)

Use Tier 2 when your preview maintains interactive state (pagination, view
switching, table selection, canvas charts, or `Ctrl+F` find).

| Hook | Signature | Purpose |
| --- | --- | --- |
| `M.can_preview` | `(file: PreviewFileInfo) -> boolean?` | Optional fast header sniff before opening |
| `M.open` | `(ctx: PreviewCtx) -> State?` | Initializes panel state; return `nil` to fall through |
| `M.render` | `(state: State, panel_ctx: PanelCtx) -> ViewNode \| PanelResult` | Builds the declarative `ui.*` tree |
| `M.on_action` | `(state: State, action_id: string, payload: JsonValue?)` | Handles button presses and control changes |
| `M.on_key` | `(state: State, key: KeyEvent) -> boolean?` | Optional key handler (return `true` if consumed) |
| `M.on_find` | `(state: State, query: string) -> FindStatus?` | Integrates with the preview drawer `Ctrl+F` bar |
| `M.on_find_step` | `(state: State, forward: boolean) -> FindStatus?` | Steps to next/previous search match |
| `M.on_find_end` | `(state: State)` | Clears search state when the find bar closes |
| `M.on_config_change` | `(state: State, config: JsonObject)` | Reacts live when plugin settings change |
| `M.on_close` | `(state: State)` | Optional cleanup when switching files or closing |

```lua
--!strict
type State = { page: number, total_pages: number, text: string }

local M = {}

function M.open(ctx: PreviewCtx): State?
    if ctx.file.size == 0 then
        return nil
    end
    return { page = 1, total_pages = 3, text = strata.file.read_text(4096) }
end

function M.render(state: State, _panel_ctx: PanelCtx): PanelResult
    return {
        node = ui.col({ flex = 1, gap = 8 }, {
            ui.row({ gap = 8, padding = { v = 6, h = 10 }, align = "center", bg = "surface_muted" }, {
                ui.button({ label = "Prev", disabled = state.page <= 1, on_press = "prev" }),
                ui.text(string.format("Page %d / %d", state.page, state.total_pages), { color = "text_muted" }),
                ui.button({ label = "Next", disabled = state.page >= state.total_pages, on_press = "next" }),
            }),
            ui.scroll({ axis = "both", flex = 1 }, {
                ui.code_block(state.text, { language = "text", wrap = false }),
            }),
        }),
        header_details = { string.format("Page %d/%d", state.page, state.total_pages) },
        searchable = false,
    }
end

function M.on_action(state: State, action_id: string, _payload: JsonValue?)
    if action_id == "prev" and state.page > 1 then
        state.page -= 1
    elseif action_id == "next" and state.page < state.total_pages then
        state.page += 1
    end
end

return M
```

#### Available `ui.*` primitives and styling rules

- **Containers:** `ui.row`, `ui.col`, `ui.stack`, `ui.box`, `ui.scroll`,
  `ui.grid`, `ui.spacer`
- **Display:** `ui.text`, `ui.icon`, `ui.image`, `ui.image_viewport` (native
  pan/zoom viewer), `ui.code_block` (syntax-highlighted via `syntect`),
  `ui.canvas` + `ui.draw.{rect, circle, arc, line, polyline, polygon, text, pixels}`,
  `ui.info_row`, `ui.badge`, `ui.section_header`, `ui.separator`, `ui.progress`
- **Controls:** `ui.button`, `ui.toggle`, `ui.slider`, `ui.dropdown`,
  `ui.segmented`, `ui.text_field`, `ui.number_field`, `ui.menu_row`
- **Semantic colors:** Always style UI chrome and canvas surfaces with semantic
  theme tokens (`"text_base"`, `"text_muted"`, `"accent"`, `"bg_base"`,
  `"surface"`, `"surface_muted"`, `"border"`, `"border_muted"`, `"danger"`,
  `"success"`, `"warning"`) so built-in, custom, Omarchy, and transparency
  changes apply live.
- **Tooltips:** Attach `tooltip` only to icon-only controls; omit tooltips on
  buttons that already have visible text labels.
- **Local modules:** Split larger plugins across helper `.luau` files inside
  the plugin directory and import them with `require("./helper")`. Paths
  escaping the plugin directory (via `..`, absolute paths, or symlinks) are
  denied.

## `strata.*` host API & sandboxing

Every plugin runs in a dedicated Luau VM configured with `StdLib::ALL_SAFE` and
`sandbox(true)` (no `io`, `debug`, `package`, `dofile`, or `loadfile`), a
**32 MiB** memory cap, and per-hook CPU / wall-clock interrupt budgets
(**2,000 ms** for `preview`/`open`, **50 ms** for
`render`/`on_action`/`on_key`/`on_config_change`, **500 ms** CPU /
**10,000 ms** wall-clock for `annotate_directory`, and **500 ms** CPU /
**8,000 ms** wall-clock for `sidebar_items`/`on_sidebar_action`).
Unhandled errors, memory limits, or timeouts transition only the offending
plugin to `Error` health with its traceback without crashing Strata.

| Namespace | Capability | Operations |
| --- | --- | --- |
| `strata.api_version` | *(none)* | Current host plugin API version integer (`3`) for feature detection |
| `strata.log` | *(none)* | `debug`, `info`, `warn`, `error` |
| `strata.config` | *(none)* | `get(key?)` — merged defaults + user settings |
| `strata.theme` | *(none)* | `is_light()`, `name()`, `tokens()` |
| `strata.i18n` | *(none)* | `tr(key)` — translates catalog keys for bundled plugins; returns `key` unchanged for user plugins |
| `strata.file` | *(none — scoped to active file)* | `info()`, `read_text(max_bytes?)`, `read_bytes(offset?, len?)`, `lines(max_lines?, max_bytes?)` |
| `strata.clipboard` | `"clipboard"` | `copy(text)` |
| `strata.fs` | `"fs"` | Read-only `exists`, `read_text`, `read_bytes`, `list_dir`, `stat` |
| `strata.process` | `"process"` | `run({ program, args?, stdin?, binary?, timeout_ms?, cwd? })` (`binary = true` returns raw bytes in `stdout_bytes`) |
| `strata.timer` | `"timer"` | `after_ms(delay_ms, action_id)`, `cancel(timer_id)` |
| `strata.unix_http` | `"unix_http"` | Read-only `get({ socket, path, host?, timeout_ms? })` over `[unix_http]` allowlisted local Unix sockets (`api_version >= 3`) |
| `strata.json` | *(none)* | Streaming bounded `decode(text)` into Luau values (`api_version >= 3`) |

### `bwrap` sandboxing for `strata.process`

Subprocesses invoked through `strata.process.run` are **always jailed inside
`bwrap` (bubblewrap)** using Strata's sandbox runtime:

- `--unshare-all` (no network, IPC, or host PID visibility) and
  `--die-with-parent`.
- Read-only runtime system root (`/usr`, `/nix/store`, or `/gnu/store`) with a
  private ephemeral `/tmp`.
- Read-only bind of the **single active preview file** (`scope = "active_file"`)
  or the validated **workspace / ancestor root** at `/workspace`
  (`scope = "directory"` / `"ancestor_root"`) only — no access to the user's
  home directory, other host files, or session D-Bus.
- Strict stdout/stderr byte caps and wall-clock timeout (default 5 seconds).
- **Fails closed:** If `bwrap` is unavailable, `strata.process.run` returns an
  error and never falls back to unsandboxed host execution. Wrap calls in
  `pcall(strata.process.run, ...)` so your plugin degrades gracefully to a
  pure-Luau summary when an external CLI tool or `bwrap` is absent.

## Live auto-reload & editor setup

### Auto-reload

Strata watches `~/.config/strata/plugins/` recursively for edits to
`manifest.toml` and `*.luau` files. Saving a file rebuilds that plugin's VM
automatically, refreshes its schema and health status in **Settings → Plugins**,
and re-runs any open preview drawer currently displaying it. A manual **Reload**
button is also available in **Settings → Plugins**.

### `luau-lsp` & `types/strata.d.luau`

The repository ships full Luau type definitions at [`types/strata.d.luau`](../types/strata.d.luau)
for `ui`, `ui.draw`, `strata`, and preview lifecycle types. Start plugin files
with `--!strict` and point `luau-lsp` (or `luau-analyze --strict`) at the
definition file:

```json
{
  "luau-lsp.types.definitionFiles": [
    "/path/to/strata/types/strata.d.luau"
  ]
}
```

From the command line:

```bash
luau-analyze --defs=types/strata.d.luau data/plugins/strata.hex-inspector/init.luau
luau-analyze --defs=types/strata.d.luau data/plugins/strata.git-status/init.luau
```
