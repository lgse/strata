# Strata Luau Plugin Reference Guide

This document is the normative, implementation-verified reference for authoring Strata `.luau` preview, directory-annotation, sidebar, and search plugins (`api_version = 1..=4`).

For an overview and bundled plugin catalog, see [Strata Plugins](README.md). For a hands-on tutorial building a plugin from scratch, see the [Plugin Walkthrough](walkthrough.md).

## Contents

1. [Overview, API Versioning & Discovery](#1-overview-api-versioning--discovery)
2. [Manifest Schema (`manifest.toml`) & `plugins.toml` Storage](#2-manifest-schema-manifesttoml--pluginstoml-storage)
3. [Plugin Module Lifecycle & Hooks (`init.luau`)](#3-plugin-module-lifecycle--hooks-initluau)
4. [Tier 1 Simple Preview (`ui.simple_preview`)](#4-tier-1-simple-preview-uisimple_preview)
5. [Tier 2 Declarative UI (`ui.*` & `ui.draw.*`)](#5-tier-2-declarative-ui-ui--uidraw)
6. [Host Runtime API (`strata.*`)](#6-host-runtime-api-strata)
7. [Luau Sandbox, Security & Resource Budgets](#7-luau-sandbox-security--resource-budgets)
8. [Editor Tooling & Debugging](#8-editor-tooling--debugging)

---

## 1. Overview, API Versioning & Discovery

### API version contract

| Constant / Symbol | Value | Purpose |
| --- | --- | --- |
| `MIN_SUPPORTED_PLUGIN_API_VERSION` | `1` | Lowest `manifest.toml` `api_version` accepted by Strata |
| `CURRENT_PLUGIN_API_VERSION` | `4` | Current `manifest.toml` `api_version` and runtime contract |
| `strata.api_version` | `4` | Integer exposed at runtime for Luau feature detection |

Every `manifest.toml` **must** declare `api_version` as a positive integer within `1..=4` (`MIN_SUPPORTED_PLUGIN_API_VERSION..=CURRENT_PLUGIN_API_VERSION`).

- **Version-gated manifest features:**
  - `"annotations"` in `kinds` requires `api_version >= 2`.
  - `"sidebar"` in `kinds` requires `api_version >= 3`.
  - `"unix_http"` in `capabilities` requires `api_version >= 3`.
  - `"search"` in `kinds` requires `api_version >= 4`.
  - Existing `api_version = 1` preview and `api_version = 2` annotation plugins continue to load unchanged. Note that `[process]` is gated on `"process"` in `capabilities` (not on `api_version`), and `type = "color"` in `[[settings_schema]]` is accepted across all supported API versions.
- **Compatibility & error isolation:** A missing `api_version` fails TOML parsing; an unsupported integer fails semantic validation with the supported range (`1..=4`). Only the offending plugin transitions to `PluginHealth::Error` (recorded by the preview worker under its directory basename with `version = "0.0.0"`, `api_version = 0`) so it remains visible for inspection in **Settings → Plugins** without blocking other plugins.
- **Forward feature detection:** Plugins can inspect `strata.api_version` at runtime before relying on features introduced in newer revisions.
- **Global plugin switch:** `Preferences::plugins_enabled` in `settings.toml` (default `true`, toggled in **Settings → Plugins → Enable plugins**) globally enables or disables **preview, annotation, sidebar, and search** plugins live across all windows. While it is off no plugin code runs (no entry script, hook, or timer): installed plugins stay listed in **Settings → Plugins** from their manifests with `Disabled` health, and turning the switch on loads them without a restart.
- **Startup loading:** Each worker discovers and loads its own plugins on its thread after Strata starts, so a slow entry script or plugin directory never delays the first window. Until a worker has published its plugins, Strata behaves as if none of that kind were installed: a preview uses the built-in viewer and reloads once a matching plugin arrives, plugin columns, badges, and sidebar sections appear when their worker is ready, and a search provider joins the Ctrl+K source switcher once the search worker (`strata-luau-search`) is ready.

### Discovery paths & override precedence

Strata discovers plugins as direct subdirectories containing a `manifest.toml` file across two tiers:

| Source | Default Enabled | Search Locations (in scan order) |
| --- | --- | --- |
| **Bundled** (`PluginSource::Bundled`) | `manifest.default_enabled` (default `false`; no shipped plugin sets it, so all start off) | 1. `STRATA_BUNDLED_PLUGINS_DIR` (colon-separated path list, if set)<br>2. Executable-relative `../share/strata/plugins`<br>3. In a development build only, up to 4 ancestor directories of the executable containing `data/plugins` (a source checkout)<br>4. `$XDG_DATA_DIRS/strata/plugins` (`XDG_DATA_DIRS` defaults to `/usr/local/share:/usr/share` when unset or empty)<br>Relative entries in either variable are ignored. |
| **User** (`PluginSource::User`) | `false` (`default_enabled` ignored): off until the user turns it on, see [Consent for user plugins](#consent-for-user-plugins) | `$XDG_CONFIG_HOME/strata/plugins` (typically `~/.config/strata/plugins`) |

Within each existing root directory, subdirectories are scanned in lexicographical order. All bundled roots are scanned before the user root.

- **Duplicate `id` precedence:**
  - A **User** plugin always overrides a **Bundled** plugin with the same `manifest.id`; a bundled plugin never overrides a user plugin.
  - Among multiple bundled roots, **later-scanned roots replace earlier-scanned roots** when the same `manifest.id` appears in more than one bundled root (note that because `STRATA_BUNDLED_PLUGINS_DIR` is scanned first, a duplicate `id` present in a later root such as `../share/strata/plugins` or `$XDG_DATA_DIRS/strata/plugins` will win over it unless those directories do not contain that ID).
- **Per-plugin persistence:** Enable state, `override_builtin`, schema setting overrides, List column layout overrides, and sidebar section collapse states are persisted separately from `settings.toml` in `$XDG_CONFIG_HOME/strata/plugins.toml`.

### Consent for user plugins

A user plugin runs no code until the user turns it on in **Settings → Plugins**. Its row lists what its manifest asks for before the switch is flipped: capabilities, the programs and mount scope of `[process]`, and the sockets, each by its whole path, and request paths of `[unix_http]`.

Turning the plugin on records that list under `granted` in `plugins.toml`:

| Entry | Meaning |
| --- | --- |
| `run` | Running the plugin at all. Always recorded, so the switch of a bundled plugin, which records nothing, never covers a user plugin that takes its id. |
| `clipboard`, `fs`, `process`, `timer`, `unix_http` | A declared capability. |
| `process:<program>` | A program in `[process].allowed_programs`. |
| `process-scope:directory`, `process-scope:ancestor_root` | A `[process].scope` wider than `active_file`. |
| `process-root:<marker>` | An `[annotations].ancestor_markers` entry when the scope is `ancestor_root`, since it picks the directory that is mounted. |
| `unix-socket:<path>`, `unix-path:<path>` | An entry of `[unix_http].allowed_sockets` or `allowed_paths`. |

Whenever the plugin is loaded or hot-reloaded, its manifest is compared with the record. A manifest that asks for an entry the record lacks leaves the plugin off, marked **New permissions**, until the user turns it on again; one that asks for less keeps running. Bundled plugins ship with Strata and are not subject to this.

### Portal file chooser behavior

When Strata opens an XDG Desktop Portal file chooser window:

- It refreshes `settings.toml`, `plugins.toml`, and plugin manifests from disk across all four plugin workers (preview, annotator, sidebar, search), waiting up to **500 ms per worker** (`PORTAL_RELOAD_WAIT`).
- Plugin previews run normally inside chooser windows; the **Open Settings** button on plugin error cards is omitted in chooser mode.
- In chooser (`local_only`) mode, sidebar plugin items with a non-`file://` `uri` are filtered out (items with `uri = nil` remain visible), non-`file://` `open_uri` context-menu actions are omitted, and `SidebarActionResult.open_uri` rejects non-`file://` URIs.

### Live auto-reload & scope watchers

#### User plugin auto-reload (`strata-luau-worker`)

Strata runs a recursive filesystem watcher (`notify`) on the **user plugins directory** (`$XDG_CONFIG_HOME/strata/plugins`) only (bundled plugin directories are not watched):

- **Watched files & events:** `Create`, `Modify`, and `Remove` events on exact filename `manifest.toml`, any `*.luau` file (case-insensitive `.luau` extension), or a translation file in a plugin's `locales/` folder.
- **Whole folders:** A folder directly inside the plugins directory that is moved in, moved out (including to the Trash), renamed, or copied in is picked up as well, although its files raise no events of their own. A new folder with no `manifest.toml` is ignored until the manifest arrives.
- **Polling & debounce:** Polled at most every **120 ms** (`WATCHER_POLL_INTERVAL`, sooner if a debounce or timer expires) with a **40 ms** debounce window (`WATCHER_DEBOUNCE`) to coalesce atomic editor saves.
- **Directory reattachment:** Tracks the `(dev, ino)` identity of the user plugins directory on each poll; if the folder is created after startup, deleted, or replaced, the watcher reattaches automatically and runs a full rediscovery.
- **Hot-reload lifecycle:**
  - Editing an existing preview plugin's `manifest.toml` or `.luau` files closes its active preview session, cancels its pending timers, spawns a fresh Luau VM, refreshes **Settings → Plugins**, and reloads any open preview drawer showing or matching that plugin.
  - Editing a valid non-preview plugin (annotations, sidebar, and/or search only) reloads that plugin on its respective worker without interrupting active preview sessions.
  - Adding a new preview plugin directory (or an invalid manifest) or removing any plugin's `manifest.toml` triggers a full rediscovery across all workers and roots; adding a valid annotation-, sidebar-, or search-only plugin rediscovers only on the matching non-preview worker(s).
  - Manual reloads are also available via each plugin's **Reload** button and the global **Reload plugins** button in **Settings → Plugins**.

#### Annotation scope watcher (`ScopeWatcher`)

Annotation plugins declaring `watch_root_paths` are invalidated by a dedicated non-recursive parent/BFS watcher (`ScopeWatcher`):

- **Debounce:** **150 ms** (`DEFAULT_SCOPE_DEBOUNCE`) with a **500 ms** hard latency cap (`MAX_DEBOUNCE_LATENCY`) during continuous bursts.
- **Bounds:** Tracks up to **16** LRU-evicted scope roots (`MAX_WATCHED_SCOPE_ROOTS`) and up to **256** recursive subdirectories per root (`DEFAULT_MAX_RECURSIVE_DIRS`). Ignores `Access` events and non-rename `*.lock` events unless exact-matching a watched path.

---

## 2. Manifest Schema (`manifest.toml`) & `plugins.toml` Storage

### Top-level fields

A key the schema does not define, at the top level or inside a table such as `[process]` or `[unix_http]`, is a manifest error: a misspelt restriction never falls back to its permissive default. `[defaults]` is the exception, since its keys are the plugin's own.

The whole file is limited to **64 KiB** (`MAX_MANIFEST_BYTES`).

| Field | Type | Required | Default | Validation & Notes |
| --- | --- | --- | --- | --- |
| `id` | `string` | Yes | — | Non-empty ASCII matching `[A-Za-z0-9._-]`; cannot be `"."` or `".."`. |
| `name` | `string` | Yes | — | Non-empty after trimming whitespace. Displayed in Settings and error cards. |
| `version` | `string` | Yes | — | Non-empty after trimming whitespace. |
| `api_version` | `integer` (`u32`) | Yes | — | Must be in `1..=4`. `"annotations"` requires `>= 2`; `"sidebar"` and `"unix_http"` require `>= 3`; `"search"` requires `>= 4`. |
| `default_enabled` | `boolean` | No | `false` | Initial enabled state for **Bundled** plugins when `plugins.toml` has no explicit override (ignored for user plugins). |
| `description` | `string` | No | `""` | Short summary shown in Settings → Plugins (UI falls back to `id` if empty). |
| `category` | `string` | No | `"other"` | Where Settings → Plugins files the plugin: `"developer"`, `"network"`, `"media"`, `"documents"`, `"security"`, `"system"`, or `"other"`. A value this Strata does not know is filed under `"other"`, never a manifest error. Strata 1.5 and older refuse a manifest with this key, so a plugin published in the community list leaves it out; the list names its category. |
| `topics` | `string[]` | No | `[]` | Up to 5 words that Settings → Plugins shows in the plugin's drawer, searches, and filters by. Each is 1–24 lowercase ASCII letters, digits, or hyphens, starting and ending with a letter or digit. Topics that do not fit, repeats, and any past the fifth are left out, never a manifest error. The same note about Strata 1.5 and older applies. |
| `entry` | `string` | No | `"init.luau"` | Non-empty trimmed relative POSIX path inside the plugin directory. Rejects NUL bytes, `\`, absolute paths, `..`, paths without a normal component, and symlinks escaping the plugin directory. |
| `kinds` | `string[]` | Yes *(non-empty)* | `[]` *(fails validation if empty)* | Supported values: `"preview"` (alias `"Preview"`), `"annotations"` (alias `"Annotations"`), `"sidebar"` (alias `"Sidebar"`), and `"search"` (alias `"Search"`; `api_version >= 4`). A plugin may declare multiple kinds. |
| `capabilities` | `string[]` | No | `[]` | Requested host capabilities (see table below). |
| `[preview]` | `table` | If `"preview"` in `kinds` | `none` | File matching rules and precedence metadata. |
| `[annotations]` | `table` | Required for `M.annotate_directory` to run *(not rejected by parser if omitted)* | `none` | Directory marker matching, watch paths, exclusion setting, and declarative List view columns. Include at least an empty `[annotations]` table on `"annotations"` plugins. |
| `[process]` | `table` | If `"process"` in `capabilities` | `none` | Subprocess mount scope and the programs the plugin may run (rejected unless `"process"` is in `capabilities`). |
| `[sidebar]` | `table` | If `"sidebar"` in `kinds` | `none` | Sidebar section declarations, ordering priority, and optional polling interval (`api_version >= 3`; rejected if `"sidebar"` is not in `kinds`). |
| `[search]` | `table` | If `"search"` in `kinds` | `none` | Search provider display label (`api_version >= 4`; rejected if `"search"` is not in `kinds`). Pair with `capabilities = ["unix_http"]` and a `[unix_http]` allowlist to query a local external indexer. |
| `[unix_http]` | `table` | If `"unix_http"` in `capabilities` | `none` | Allowlisted Unix domain sockets and HTTP GET paths (`api_version >= 3`; rejected if `"unix_http"` is not in `capabilities`). |
| `[defaults]` | `table` | No | `{}` | Default configuration values merged beneath user overrides in `plugins.toml`. Top-level `color` schema defaults are validated as `""` or `#RRGGBB` (`#RRGGBBAA` when `alpha = true`). |
| `[[settings_schema]]` | `table[]` | No | `[]` | Declarative Settings UI schema fields. |

### `capabilities`

Reading the currently previewed file via `strata.file.*` is automatically scoped to the active file and requires **no** capability. Similarly, `copyable = true` on `InfoEntry` / `ui.info_row` mounts a native copy button without requiring `"clipboard"`.

| Capability | Accepted Alias | Unlocks |
| --- | --- | --- |
| `"clipboard"` | `"Clipboard"` | `strata.clipboard.copy`, sidebar `copy_text` actions, and `SidebarActionResult.copy_text` |
| `"fs"` | `"Fs"` | Read-only `strata.fs.*` and `ImageSource::Path` decoding, both limited to the folders in [`strata.fs`](#stratafs-read-only) |
| `"process"` | `"Process"` | `strata.process.run` (always jailed inside `bwrap`) |
| `"timer"` | `"Timer"` | `strata.timer.after_ms` and `strata.timer.cancel` (preview worker only) |
| `"unix_http"` | `"UnixHttp"` | Read-only `strata.unix_http.get` over `[unix_http]` allowlisted local sockets (`api_version >= 3`) |

### `[preview]` matcher semantics

Required whenever `"preview"` is listed in `kinds`. At least one of `extensions`, `mime_types`, or `filename_globs` must be non-empty. A file matches if **any** configured rule matches. Directories and non-local/virtual locations never match preview plugins.

Each of the three lists holds up to **256** entries (`MAX_PREVIEW_MATCHER_ENTRIES`) of at most **256** bytes (`MAX_PREVIEW_MATCHER_ENTRY_BYTES`).

| Field | Type | Default | Matching Semantics |
| --- | --- | --- | --- |
| `extensions` | `string[]` | `[]` | Trimmed of whitespace and leading `.`; must be non-empty. **Case-insensitive ASCII.** Single extensions match `Path::extension()`. Compound extensions containing `.` (e.g. `"tar.gz"`) match `.<ext>` at the end of the filename and require at least one stem byte before the leading `.`. |
| `mime_types` | `string[]` | `[]` | Trimmed; must be non-empty. **Case-insensitive ASCII.** Supports `"*"` and `"*/*"` (any non-empty MIME), `"type/*"` (MIME primary type, e.g. `"font/*"`), and exact matches (e.g. `"application/vnd.sqlite3"`). |
| `filename_globs` | `string[]` | `[]` | Non-empty glob patterns (not trimmed) matched against the filename. Supports `*` (zero or more Unicode chars) and `?` (any single Unicode char). **Case-sensitive.** |
| `priority` | `integer` (`i32`) | `0` | Tie-breaker when multiple matching plugins compete in the same pass; higher wins. |
| `override_builtin` | `boolean` | `false` | `true` runs in the pre-builtin pass before Strata's built-in previewer; `false` runs post-builtin only when the built-in previewer yields `Unsupported`. Overridable by the user in Settings → Plugins. |

**Candidate ranking order:** Active, enabled preview plugins matching a file are ranked by `(effective_override_builtin DESC, priority DESC, id ASC)`. Within the app, candidates are partitioned into pre-builtin (`override_builtin == true`) and post-builtin (`override_builtin == false`), each sorted by `(priority DESC, id ASC)`.

### `[annotations]` & `[[annotations.columns]]`

Configuration for `"annotations"` plugins (`api_version >= 2`). Although manifest validation does not reject a missing `[annotations]` table, the annotator worker skips any plugin without `[annotations]`—include at least an empty `[annotations]` table to match all local directories. When at least one `ancestor_markers` or `child_markers` entry is declared, Strata invokes `M.annotate_directory` **only** when a marker matches (and the directory is not excluded by `exclude_paths_setting`). Non-local/virtual locations never invoke annotation plugins.

| Field | Type | Default | Validation & Semantics |
| --- | --- | --- | --- |
| `priority` | `integer` (`i32`) | `0` | Tie-breaker across active annotation plugins for icon chips and `name_tone`/`name_color` (higher wins; ties broken by `id ASC`). Plugins with `priority >= 0` override external `file_providers` raster badges; `< 0` yield to them. |
| `ancestor_markers` | `string[]` | `[]` | Up to `8` (`MAX_ANCESTOR_MARKERS`) relative POSIX paths (no `\0`, `\`, `..`, or leading `/`). Host walks up at most `64` levels (`MAX_ANCESTOR_DEPTH`) from `dir` to find the nearest ancestor containing any marker, populating `ctx.scope_root` and `ctx.rel_dir`. |
| `child_markers` | `string[]` | `[]` | Up to `8` (`MAX_CHILD_MARKERS`) single-segment names (no `/`, `\`, `\0`, `..`, or `.`). Host probes direct subdirectories (capped at `MAX_CHILD_MARKER_PROBES = 128`) and passes matching names in `ctx.matched_children`. |
| `watch_root_paths` | `string[]` | `[]` | Up to `16` (`MAX_WATCH_ROOT_PATHS`) relative POSIX paths under `scope_root` monitored by `ScopeWatcher` for invalidation and reported in `ctx.present_watch_paths` when present. |
| `exclude_paths_setting` | `string?` | `none` | Non-empty key (no whitespace) referencing a top-level `string_list` field in `[[settings_schema]]`. The Rust host expands `~` / `~/` prefixes against `$HOME`, rejects non-absolute entries, and skips the plugin when `dir` or `scope_root` matches (raw or canonicalized) without exposing `$HOME` to Luau. |
| `[[annotations.columns]]` | `ColumnDeclaration[]` | `[]` | Up to `4` (`MAX_COLUMNS_PER_PLUGIN`) declarative List view columns per plugin (at most `8` active globally, `MAX_ACTIVE_PLUGIN_COLUMNS`). |

#### `[[annotations.columns]]` fields

| Field | Type | Default | Validation & Semantics |
| --- | --- | --- | --- |
| `id` | `string` | *(required)* | `1..=32` ASCII chars matching `[a-z0-9_-]`, unique within the plugin. Exposed in List view as `plugin:<plugin_id>:<col_id>`. |
| `title` | `string` | *(required)* | Non-empty trimmed display title, `<= 48` bytes. Translated from the plugin's [`locales/`](#translation-files), and for bundled plugins from Strata's catalogs. |
| `width` | `integer` (`i32`) | `120` | Preferred width in points (`48..=600`). |
| `min_width` | `integer` (`i32`) | `48` | Minimum width in points (`48..=width`). |
| `align` | `"start" \| "center" \| "end"` | `"start"` | Horizontal cell alignment. |
| `sortable` | `boolean` | `false` | Allows sorting listings by this column across List, Icons, and Columns views. |
| `default_sort_dir` | `"asc" \| "desc"` | `"asc"` | Initial sort direction when first activating this column sort. |
| `default_sort_rank` | `number?` | `none` | Finite `f64` assigned to unannotated entries during sort (enables O(dirty) plugins). |
| `auto_show` | `boolean` | `true` | Automatically shows the column in directories where `annotate_directory` returns `active = true`. |
| `default_after` | `string?` | `"name"` | Valid column ID (`1..=32` ASCII `[a-z0-9_-]`) after which this column anchors by default. |

### `[process]` policy

Required whenever `"process"` is in `capabilities`, and rejected without it. Controls the read-only `bwrap` mount scope and names the only programs `strata.process.run` may start.

| Field | Type | Default | Validation & Semantics |
| --- | --- | --- | --- |
| `scope` | `"active_file" \| "directory" \| "ancestor_root"` | `"active_file"` | `"active_file"` binds only the previewed file at `/input/<sanitized_name>`; `"directory"` binds the active directory read-only at `/workspace`; `"ancestor_root"` binds `scope_root` read-only at `/workspace` (requires non-empty `[annotations].ancestor_markers`). **Per-worker behavior:** the preview worker always enforces `active_file`; the annotator worker honors `directory`, `ancestor_root` (requires a non-`nil` `scope_root` for the directory), and `active_file` (runs with no host file or `/workspace` mounted); the sidebar worker never binds a `[process]` policy (`strata.process.run` is unavailable in sidebar hooks). |
| `allowed_programs` | `string[]` | *(required)* | `1..=8` (`MAX_ALLOWED_PROGRAMS`) single command names matching `[A-Za-z0-9._+-]` (cannot be `.` or `..`). `strata.process.run` rejects any program not listed; an empty or missing list is a manifest error, not permission to run anything. |

### `[sidebar]` & `[[sidebar.sections]]` (`api_version >= 3`)

Required whenever `"sidebar"` is declared in `kinds` (and rejected otherwise). Requires `api_version >= 3`.

| Field | Type | Default | Validation & Semantics |
| --- | --- | --- | --- |
| `priority` | `integer` (`i32`) | `0` | Ordering across sidebar plugins (higher appears earlier; ties broken by `plugin_id ASC`, then `section_id ASC`). At most `8` sections compose globally (`MAX_SIDEBAR_SECTIONS_GLOBAL`). |
| `refresh_interval_ms` | `integer?` (`u64`) | `none` | Optional periodic background polling interval in `5,000..=3,600,000` ms (`MIN_SIDEBAR_REFRESH_INTERVAL_MS..=MAX_SIDEBAR_REFRESH_INTERVAL_MS`). When omitted, refreshes only on startup, config change, focus (10 s cooldown), manual refresh, or action result. |
| `[[sidebar.sections]]` | `SidebarSectionDeclaration[]` | *(required)* | Between `1` and `4` sections per plugin (`MAX_SIDEBAR_SECTIONS_PER_PLUGIN`). |

#### `[[sidebar.sections]]` fields

| Field | Type | Default | Validation & Semantics |
| --- | --- | --- | --- |
| `id` | `string` | *(required)* | `1..=32` ASCII chars matching `[a-z0-9_-]` (forbids `/` and `:`), unique within the plugin. |
| `title` | `string` | *(required)* | Non-empty after trim, `<= 48` bytes, no control characters. Translated from the plugin's [`locales/`](#translation-files), and for bundled plugins from Strata's catalogs. |
| `default_collapsed` | `boolean` | `false` | Initial collapse state when no override is stored in `plugins.toml`. |
| `hide_when_empty` | `boolean` | `true` | Hides the section **only** when its visible `items` are empty **and** `error_text` is `nil`. |
| `claim_mounted_shares` | `boolean` | `false` | When `true`, mounted network shares matching an item's `uri` or `match_uris` in this section are deduplicated out of the built-in **DEVICES** section while listed here. A `file://` `uri` claims a local FUSE mount (`rclone`, `gocryptfs`, a cloud drive) or a kernel NFS/SMB mount when it names the mount point itself, not a folder inside it. Local and removable drives, `fuseblk` ones included, are never affected. A mount reappears automatically in **DEVICES** if its item leaves the section or is `disabled`, the section is collapsed, or the plugin is disabled. |

### `[unix_http]` policy (`api_version >= 3`)

Required whenever `"unix_http"` is declared in `capabilities` (and rejected otherwise). Requires `api_version >= 3`.

| Field | Type | Validation & Semantics |
| --- | --- | --- |
| `allowed_sockets` | `string[]` | `1..=8` (`MAX_ALLOWED_UNIX_SOCKETS`) clean absolute POSIX socket paths, each `1..=107` bytes (`MAX_UNIX_HTTP_SOCKET_BYTES`). Rejects leading `@` (abstract sockets), NUL, whitespace, control chars, `\`, `.` / `..`, `//`, trailing `/`, reserved system roots (`/proc`, `/dev`, `/sys`, `/etc`, `/usr`, `/bin`, `/lib`, `/lib64`, `/boot`, `/root`), and sockets of the session and of privileged daemons, by path component: `bus`, `dbus`, `systemd`, `pulse`, `gnupg`, `keyring`, `gcr`, `.X11-unix`, `snapd.socket`, `snapd-snap.socket`, and anything starting with `at-spi`, `wayland-`, `pipewire-`, `ssh-`, `docker`, `podman`, `containerd`, `crio`, `libvirt`, `lxd`, or `incus`. |
| `allowed_paths` | `string[]` | `1..=16` (`MAX_ALLOWED_UNIX_HTTP_PATHS`) exact HTTP GET request paths, each starting with `/`, `<= 256` bytes (`MAX_UNIX_HTTP_PATH_BYTES`), printable ASCII (`0x21..=0x7e`) without whitespace, NUL, CR, LF, `?`, `#`, `%`, `\`, `//`, `/./`, trailing `/.`, `/../`, or trailing `/..`. |

### `[search]` (`api_version >= 4`)

Required whenever `"search"` is declared in `kinds` (and rejected otherwise). Requires `api_version >= 4`. Search providers may also declare `capabilities = ["unix_http"]` with a [`[unix_http]`](#unix_http-policy-api_version--3) allowlist to query a local external indexer over a Unix domain socket.

| Field | Type | Default | Validation & Semantics |
| --- | --- | --- | --- |
| `label` | `string` | *(required)* | Short display label, non-empty after trim, `<= 48` bytes, no control characters and no bidi formatting characters (`U+061C`, `U+200E`, `U+200F`, `U+202A..U+202E`, `U+2066..U+2069`). Shown in the Ctrl+K search source switcher; the plugin `name` is the long name. Translated from the plugin's [`locales/`](#translation-files), and for bundled plugins from Strata's catalogs. |

### `[[settings_schema]]` & `plugins.toml` storage

Each `[[settings_schema]]` entry defines a setting control rendered in **Settings → Plugins** and indexed by **Search settings**. `label`, `description`, `section`, `placeholder`, a numeric `unit`, and enum option `label`/`description` are translated from the plugin's [`locales/`](#translation-files), and for bundled plugins from Strata's catalogs.

#### Common field attributes

| Field | Type | Required | Validation & Behavior |
| --- | --- | --- | --- |
| `key` | `string` | Yes | Non-empty after trim, no whitespace characters, unique among sibling fields. |
| `label` | `string` | Yes | Non-empty after trimming. Displayed as control title and search target. |
| `description` | `string` | No | Helper text rendered below the label. |
| `section` | `string` | No | Groups fields sharing the same trimmed section name under one card heading (in order of first appearance; omitted/empty fields group under `"SETTINGS"`). |
| `type` | `string` | Yes | One of `bool`, `int`, `float`, `enum`, `string`, `color`, `string_list`, `object_list`. |

#### Supported `type` variants & native Settings UI mapping

| `type` | Extra Schema Fields | Validation Rules | Native Settings Control & Storage Behavior |
| --- | --- | --- | --- |
| `"bool"` | *(none)* | — | Toggle `Switch`. Stores boolean. New `object_list` item default: `false`. |
| `"int"` | `min?: i64`, `max?: i64`, `step?: i64`, `unit?: string` | `min <= max` (if both set); `step > 0` (if set). | **Slider + paired numeric field** when both `min` and `max` are set, `max > min`, `max - min <= 1000`, and `\|min\|, \|max\| <= 1e12`; otherwise **`NumberField` stepper** (`±` buttons). Default step `1`; unbounded sides span `1_000_000` (clamped to `±1e12`). Commits rounded `i64`. `unit` omits leading space for `%` / `×`, adds leading space otherwise. New `object_list` item default: `min` or `0`. |
| `"float"` | `min?: f64`, `max?: f64`, `step?: f64`, `unit?: string` | `min`/`max`/`step` must be finite; `min <= max`; `step > 0.0`. | **Slider + paired numeric field** when both finite `min` and `max` are set, `max > min`, `(max - min)` is finite, and `\|min\|, \|max\| <= 1e12`; otherwise **`NumberField` stepper**. Default step: `0.05` (span `<= 1`), `0.1` (span `<= 10`), else `1.0` (clamped `1e-6..=1e12`). New `object_list` item default: finite `min` or `0.0`. |
| `"enum"` | `options: { value, label, description? }[]` | Non-empty `options`; every `value` and `label` non-empty after trim; unique `value`s. | **Segmented control** when `1..=3` options *(note: per-option `description` is not rendered on segmented controls)*; anchored **Choice popover dropdown** (rendering `description` subtitles) when `> 3` options. Stores selected `value` string. New `object_list` item default: first option's `value`. |
| `"string"` | `placeholder?: string`, `secret?: bool` (default `false`) | — | Single-line `TextInput`. When `secret = true`, masks input with a trailing **Show / Hide secret** toggle button. New `object_list` item default: `""`. |
| `"color"` | `alpha?: bool` (default `false`), `default_tone?: AnnotationTone` | Top-level `[defaults]` value (if set) must be `""` (follow theme default) or valid `#RRGGBB` (`#RRGGBBAA` when `alpha = true`). | Native **ColorPicker** swatch button with HSV/hex popover, current-theme 7-tone swatches, recent colors, hex/`"Default"` label, and per-field **Reset** button when a custom hex override is set. Stores `""` (follow active theme) or lowercase `#rrggbb` (`#rrggbbaa` when `alpha = true` and translucent). New `object_list` item default: `""`. |
| `"string_list"` | *(none)* | — | Draft text input (`Enter` or **Add** button; trims whitespace, ignores empty) + bordered list with per-item **Remove item** icon buttons. Stores `string[]`. New `object_list` item default: `[]`. |
| `"object_list"` | `item_fields: SettingFieldSchema[]` | Non-empty `item_fields`; recursive nesting strictly bounded by `MAX_SCHEMA_DEPTH = 4` (`object_list` allowed at depths `0`, `1`, `2` with leaf fields up to depth `3`; an `object_list` at depth `3` fails validation). | Numbered cards (`Entry 1`, `Entry 2`, …) with recursive sub-controls, per-card **Remove entry**, and an **Add entry** button populating field defaults. Stores `object[]`. New `object_list` item default: `[]`. |

#### `plugins.toml` layout

User overrides are atomically persisted to `$XDG_CONFIG_HOME/strata/plugins.toml` (preserving unknown top-level keys and salvaging valid fields if a sibling entry is malformed):

```toml
[plugins."acme.asset-preview"]
enabled = true
granted = ["clipboard", "process", "process:exiftool", "run"]
override_builtin = true

[plugins."acme.asset-preview".settings]
show_checksum = false
max_entries = 100

[plugins."strata.git-status".columns.status]
visible = true
width = 110
after = "name"

[plugins."strata.tailscale-sftp".sidebar_sections]
tailscale = false
```

At runtime, `[plugins.<id>.settings]` is shallow-merged on top of the manifest's `[defaults]` table before being exposed via `ctx.config`, `panel_ctx.config`, and `strata.config.get()`. Clicking **Reset to defaults** in Settings clears **only** `[plugins.<id>.settings]`, preserving `enabled`, `override_builtin`, `[plugins.<id>.columns.<col_id>]`, and `[plugins.<id>.sidebar_sections]`.

---

## 3. Plugin Module Lifecycle & Hooks (`init.luau`)

A plugin's entry script is evaluated once when its sandboxed VM starts (or reloads) under the **2,000 ms** load budget with chunk name `"@<plugin_id>/<entry>"`. It **must return a module table `M`**; returning any other value transitions the plugin to `PluginHealth::Error`.

Search plugins (`kinds = ["search"]`, `api_version >= 4`) load on the `strata-luau-search` worker. Strata invokes `M.search` only when the user searches in Ctrl+K with that provider selected; the plugin is never run in the background. When no search provider is installed, enabled, and healthy, Ctrl+K behaves exactly as built-in name search.

### Pre-builtin vs. post-builtin preview dispatch order

When the user previews a local file (directories and non-local/virtual locations never invoke preview plugins):

1. **Global gate:** If `plugins_enabled` is `false`, or the user explicitly chose **Show built-in preview** (or opened an encrypted archive with a password), Strata skips plugins and runs the built-in previewer.
2. **Pre-builtin pass:** Matching active plugins with `override_builtin == true` (matched using filename-guessed MIME type) are tried in `(priority DESC, id ASC)` order. If a candidate declines (`can_preview` returns `false`/`nil`, or `open`/`preview` returns `nil`), Strata advances to the next candidate.
3. **Built-in previewer:** Runs if no pre-builtin plugin handled the file, and sniffs the file's actual MIME type.
4. **Post-builtin pass:** Runs **only** if the built-in previewer yields `Unsupported`. Re-evaluates matchers with the sniffed MIME type, trying any untried `override_builtin == true` candidates followed by `override_builtin == false` candidates in `(priority DESC, id ASC)` order. If all decline, Strata displays its built-in unsupported preview card.
5. **Error containment:** If a plugin throws a runtime error, exceeds its CPU budget, or hits the 32 MiB memory limit during any hook, only that plugin transitions to `PluginHealth::Error { message, traceback }`. Its active session and pending timers are cleared, it is excluded from subsequent matching until reloaded, and the preview drawer displays a **Plugin error** card (with **Copy traceback** when a traceback is present, **Open Settings** outside chooser mode, and **Show built-in preview** if the error occurred during the pre-builtin pass).

### Tier 1 vs. Tier 2 selection

When opening a preview, Strata inspects `M` in this order:

1. If `M.open` is a function → **Tier 2 interactive panel**: calls `M.open(ctx)`, stores the returned non-`nil` state in the VM registry, and immediately calls `M.render(state, panel_ctx)` (with `find_query = nil`, `wrap = false`). Defining `M.open` without `M.render` raises a runtime error.
2. Else if `M.preview` is a function → **Tier 1 simple preview**: calls `M.preview(ctx)` and stores an empty state table `{}` so optional footer `actions` can still invoke `M.on_action`.
3. Otherwise → declines the file (`Fallback`).

### Context & event argument schemas

All Rust `None` and JSON `null` values serialize to Luau `nil`.

#### `PreviewFileInfo`

| Field | Type | Description |
| --- | --- | --- |
| `path` | `string` | Native filesystem path of the previewed file |
| `name` | `string` | Filename (`native_name`, falling back to `display_name`) |
| `stem` | `string` | Filename without its final extension |
| `extension` | `string?` | Final extension without leading `.`, or `nil` |
| `mime` | `string` | Guessed (pre-builtin) or sniffed (post-builtin) MIME type |
| `size` | `number` | File size in bytes (`u64`) |
| `modified_unix` | `number?` | Last-modified Unix timestamp in seconds (`i64`), or `nil` |
| `is_symlink` | `boolean` | `true` if the entry is a symbolic link |

#### `PreviewViewportCtx`

| Field | Type | Description |
| --- | --- | --- |
| `width` | `number` | Current preview drawer content width in logical px (default `480.0`) |
| `height` | `number` | Window height in logical px (default `640.0`) |
| `scale` | `number` | Display scale factor (`1.0`) |
| `reduce_motion` | `boolean` | `true` when animations are disabled (`!look.animations`) |
| `is_light` | `boolean` | `true` when active theme `bg_base` relative luminance `>= 0.5` |
| `unit_system` | `string` | Unit system identifier (`"si"` in Strata app; `"iec"` in default struct) |

#### `PreviewCtx` (passed to `M.preview` and `M.open`)

```lua
{
	file: PreviewFileInfo,
	config: { [string]: JsonValue }, -- merged manifest [defaults] + plugins.toml overrides
	viewport: PreviewViewportCtx,
}
```

#### `PanelCtx` (passed to `M.render`)

```lua
{
	viewport: PreviewViewportCtx,
	config: { [string]: JsonValue }, -- merged manifest [defaults] + plugins.toml overrides
	find_query: string?,             -- active Ctrl+F query, or nil
	wrap: boolean,                   -- current drawer wrap toggle (false on initial open render)
}
```

#### `KeyEvent` (Rust IR: `PluginKeyEvent`, passed to `M.on_key`)

| Field | Type | Notes |
| --- | --- | --- |
| `key` | `string` | `"Escape"`, `"Enter"`, `"Tab"`, `"Backspace"`, `"Delete"`, `"Up"`, `"Down"`, `"Left"`, `"Right"`, `"Home"`, `"End"`, `"PageUp"`, `"PageDown"`, `"Space"`, `"F1"`..`"F24"`, printable character string, or debug name |
| `ctrl` | `boolean` | Control modifier |
| `alt` | `boolean` | Alt modifier |
| `shift` | `boolean` | Shift modifier |
| `super_key` | `boolean` | Super / Meta / Logo modifier *(note: node `on_key` action payloads use key `"super"`, whereas `M.on_key` receives `super_key`)* |

#### `FindStatus` (Rust IR: `PluginFindStatus`, returned by `M.on_find` / `M.on_find_step`)

```lua
{
	current: number?, -- active match index (non-negative integer or nil)
	total: number,    -- total match count (non-negative integer; defaults to 0 if omitted)
}
```

#### `PanelResult` (returned by `M.render`)

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `node` | `ViewNode` | *(required)* | Root declarative UI node (or return a bare `ViewNode` directly). |
| `header_details` | `string[]` | `[]` | Replaces the preview drawer header detail items when non-empty. |
| `searchable` | `boolean` | `false` | Enables the preview drawer's `Ctrl+F` find bar (`M.on_find*`). |
| `wrap` | `boolean?` | `nil` | When non-`nil`, shows the drawer's word-wrap toggle and syncs wrap state via `panel_ctx.wrap`. |
| `busy` | `string?` | `nil` | Optional busy status label reported to the preview drawer. |
| `captures_left_key` | `boolean` | `false` | When `true`, pressing `Left` arrow stays inside the panel instead of returning focus to the file list. Focused text/number inputs also suppress leaving on `Left`. |

### Complete hook reference

| Hook | Signature | Budget | Return & Behavior |
| --- | --- | --- | --- |
| `M.can_preview` | `(file: PreviewFileInfo) -> boolean?` | 50 ms CPU | Optional fast header sniff before `open`/`preview`. `strata.file.*` is temporarily bound to `file` and restored afterward. Return `true` to proceed, `false`/`nil` to decline (`Fallback`). Any other return type raises a runtime error. Omitted = `true`. |
| `M.preview` | `(ctx: PreviewCtx) -> SimplePreview?` | 2,000 ms CPU *(cancellable)* | Tier 1 entry point. Return `ui.simple_preview({...})` (or matching table) to display, or `nil` to decline (`Fallback`). |
| `M.open` | `(ctx: PreviewCtx) -> State?` | 2,000 ms CPU *(cancellable)* | Tier 2 entry point. Return any non-`nil` state to open an interactive session (followed immediately by `M.render` with its own 50 ms budget), or `nil` to decline (`Fallback`). Takes precedence over `M.preview` if both exist. |
| `M.render` | `(state: State, panel_ctx: PanelCtx) -> ViewNode \| PanelResult` | 50 ms CPU | Builds the Tier 2 declarative tree. Returns either a bare `ViewNode` or a `PanelResult` table. |
| `M.on_action` | `(state: State, action_id: string, payload: JsonValue?)` | 50 ms CPU *(+ 50 ms re-render)* | Handles Tier 2 control/event actions, Tier 1 `SimplePreview.actions` buttons, and fired `strata.timer` callbacks. Automatically calls `M.render` afterward if `M.render` is defined. |
| `M.on_key` | `(state: State, key: KeyEvent) -> boolean?` | 50 ms CPU *(+ 50 ms re-render if consumed)* | Invoked when a focused `ViewNode` with `on_key` receives a key press (after the node's `on_key` action fires). Re-renders **only** when returning exact boolean `true` and `M.render` is defined. |
| `M.on_find` | `(state: State, query: string) -> FindStatus?` | 50 ms CPU *(+ 50 ms re-render)* | Invoked as the user edits the preview drawer `Ctrl+F` query. Returns `{ current?, total }` or `nil`, then automatically re-renders if `M.render` is defined. |
| `M.on_find_step` | `(state: State, forward: boolean) -> FindStatus?` | 50 ms CPU *(+ 50 ms re-render)* | Steps to the next (`forward = true`) or previous (`forward = false`) match. Returns `FindStatus?`, then automatically re-renders. |
| `M.on_find_end` | `(state: State)` | 50 ms CPU *(+ 50 ms re-render)* | Called when the find bar closes. Clears highlight state, then automatically re-renders. |
| `M.on_config_change` | `(state: State, config: JsonObject)` | 50 ms CPU | Called live when plugin settings change while a session is open (`strata.config.get()` is already updated). Tier 2 panels re-render immediately; Tier 1 previews reload (`M.preview`). |
| `M.on_close` | `(state: State)` | 50 ms CPU | Cleanup hook called when switching files, closing the drawer, reloading/disabling the plugin, or exiting. Session state and pending timers are cleared afterward. |
| `M.annotate_directory` | `(ctx: DirectoryAnnotateCtx) -> DirectoryAnnotation?` | 500 ms CPU / 10,000 ms wall *(cancellable)* | Annotation hook (`kinds = ["annotations"]`, `api_version >= 2`). Runs on `strata-luau-annotator`. Return a `DirectoryAnnotation` table or `nil` to contribute no annotations. |
| `M.sidebar_items` | `(ctx: SidebarRefreshCtx) -> SidebarSnapshot?` | 500 ms CPU / 8,000 ms wall *(cancellable)* | Sidebar refresh hook (`kinds = ["sidebar"]`, `api_version >= 3`). Runs on `strata-luau-sidebar`. Read plugin settings via `strata.config.get()`. Return a `SidebarSnapshot` table or `nil`. |
| `M.on_sidebar_action` | `(ctx: SidebarActionCtx) -> SidebarActionResult?` | 500 ms CPU / 8,000 ms wall *(cancellable)* | Optional sidebar context-menu callback invoked for actions with `kind = "callback"`. Return `{ refresh?, copy_text?, open_uri? }` or `nil`. |
| `M.search` | `(query: string) -> SearchResults?` | 500 ms CPU / 8,000 ms wall *(cancellable)* | Search provider hook (`kinds = ["search"]`, `api_version >= 4`; required for that kind). Runs on `strata-luau-search` only when the user searches with this provider selected. Return `{ results = { { path, location?, target?, snippet?, is_directory? }, ... } }` (or the bare array) with at most **100** results (`path` must be absolute with no `.`/`..` components; `location` a string <= 256 B; `target` one of `{ page = 1..100000 }`, `{ line = 1..10000000, column = 1..10000000? }`, or `{ time = 0..10000000 }`; `snippet` <= 512 B) or `nil`. See [the search contract](#search-plugin-contract-msearch-api_version--4). |

### Directory annotations contract (`M.annotate_directory`)

Annotation plugins receive a `DirectoryAnnotateCtx` table:

```lua
{
	dir: string,                         -- active directory path
	scope_root: string?,                 -- nearest ancestor matching ancestor_markers, or nil
	rel_dir: string?,                    -- directory path relative to scope_root, or nil
	scope_epoch: number,                 -- monotonic counter bumped on repo/scope invalidation
	matched_children: { string },        -- direct subdirs matching child_markers (max 128 probed)
	present_watch_paths: { string },     -- subset of manifest watch_root_paths currently present
	entries: { DirectoryEntryInfo },     -- up to 10,000 { name, is_dir, is_symlink, is_hidden }
	entries_truncated: boolean,          -- true when entries exceeded MAX_ANNOTATE_INPUT_ENTRIES (10,000)
	config: { [string]: JsonValue },     -- merged manifest [defaults] + plugins.toml overrides
	trigger: "load" | "fs_change" | "config_change" | "manual" | "focus",
}
```

And return `nil` or a `DirectoryAnnotation` table:

```lua
{
	active: boolean?,                    -- default true; false suppresses all plugin columns/cells & header pills (item badges, dimming, name tinting, and a11y_label still apply)
	header_badges: {                     -- max 2 per plugin, 3 globally
		{
			id: string?,                 -- <= 64 B
			text: string,                -- <= 80 B; blank badges silently dropped
			icon: string?,               -- <= 64 B
			tone: AnnotationTone?,       -- default "neutral"
			color: string?,              -- optional #RRGGBB / #RRGGBBAA override (invalid silently ignored)
			copy_text: string?,          -- <= 256 B (rejects NUL)
		}
	}?,
	items: {                             -- keyed by direct child filename (lossy UTF-8); max 10,000
		[string]: {
			badge: {
				tone: AnnotationTone,    -- required
				color: string?,          -- optional #RRGGBB / #RRGGBBAA override
				style: ("icon" | "dot")?,-- default "icon"
				icon: string?,           -- <= 64 B
				label: string?,          -- <= 64 B (parsed into IR; currently ignored by renderer—use a11y_label for assistive text)
			}?,
			dimmed: boolean?,            -- logical OR across active plugins
			name_tone: AnnotationTone?,  -- Columns view semantic name tint
			name_color: string?,         -- optional #RRGGBB / #RRGGBBAA name override (falls back to name_tone)
			cells: {                     -- unknown or over-cap column keys dropped silently
				[string]: {
					text: string,        -- required, <= 64 B
					tone: AnnotationTone?,
					color: string?,      -- optional #RRGGBB / #RRGGBBAA override (falls back to tone)
					muted: boolean?,     -- default false
					mono: boolean?,      -- default false
					sort_rank: number?,  -- finite number (NaN/Inf silently coerced to nil)
					sort_text: string?,  -- <= 128 B
				}
			}?,
			a11y_label: string?,         -- <= 128 B (composed across plugins up to 256 B)
		}
	}?,
	ttl_ms: number?,                     -- clamped to 500..=60,000 ms (NaN/Inf coerced to nil = no time expiry)
}
```

- **Closed `AnnotationTone` values:** `"neutral"`, `"muted"`, `"accent"`, `"info"`, `"success"`, `"warning"`, `"danger"`.
- **Sanitization:** Display strings strip control chars (`\n`/`\r`/`\t` become spaces) and truncate at UTF-8 boundaries. Invalid hex strings for `color`/`name_color` and non-finite numbers for `sort_rank`/`ttl_ms` silently coerce to `nil` (falling back to `tone` or no TTL) rather than raising errors.
- **Composition across plugins:** Active plugins compose in `(priority DESC, id ASC)` order. The first plugin providing `badge` wins; the first plugin providing either `name_tone` or `name_color` claims both; `dimmed` is logically OR'd across plugins. In Columns view, a subtle badge renders only when `badge` is set and both `name_tone` and `name_color` are unset.
- **Caching & budgets:** Worker LRU cache holds up to `256` `(plugin_id, canonical_dir)` entries, invalidated when `scope_root`, `scope_epoch`, `config_rev`, or `ttl_ms` changes. Each `M.annotate_directory` call may invoke `strata.process.run` at most **4** times (`MAX_PROCESS_RUNS_PER_ANNOTATE`).

### Sidebar plugin contract (`M.sidebar_items` & `M.on_sidebar_action`, `api_version >= 3`)

Sidebar plugins receive `SidebarRefreshCtx` (`{ trigger: "startup" | "interval" | "manual" | "config_change" | "focus" | "action" }`) — read settings via `strata.config.get()` — and return `nil` or a `SidebarSnapshot`:

```lua
{
	sections = {
		{
			id = "tailscale",            -- must match [[sidebar.sections]]; undeclared/duplicate dropped
			empty_text = "No peers",     -- optional, <= 96 B
			error_text = nil,            -- optional, <= 96 B (suppresses hide_when_empty)
			items = {                    -- max 64 per section; duplicate/invalid IDs or blank labels dropped
				{
					id = "peer:1",       -- 1..=64 ASCII [A-Za-z0-9._:-] (forbids '/')
					label = "build-box", -- required, <= 64 B
					subtitle = "100.64.0.1", -- optional, <= 128 B (a11y description / rail help)
					icon = "terminal",   -- optional icon name (<= 64 B; resolves Lucide/Catppuccin/IconName, fallback "network")
					uri = "sftp://build-box.ts.net/", -- optional validated URI (<= 1024 B)
					match_uris = { "sftp://100.64.0.1/" }, -- optional <= 4 alternate network URIs (non-file://)
					badge = { tone = "success", color = nil, text = "SSH", dot = true }, -- text <= 24 B; dot defaults to (text == nil)
					disabled = false,    -- dims row & disables primary click; keeps context menu
					actions = {          -- max 8 per item; id 1..=32 ASCII [A-Za-z0-9._-]; label <= 48 B; icon uses semantic IconName IDs (e.g. "network", "copy", "refresh", "terminal" — no "strata-" prefix)
						{ id = "open", label = "Connect", icon = "network", kind = "open_uri", uri = "sftp://..." },
						{ id = "copy", label = "Copy IP", icon = "copy", kind = "copy_text", text = "100.64.0.1" },
						{ id = "ref",  label = "Refresh", icon = "refresh", kind = "refresh" },
						{ id = "cb",   label = "Inspect", icon = "terminal", kind = "callback" },
					},
				},
			},
		},
	},
}
```

- **`M.on_sidebar_action(ctx)`:** Receives `{ section_id: string, item_id: string, action_id: string }` when a user activates an action with `kind = "callback"`. Return `nil` or `{ refresh?: boolean, copy_text?: string, open_uri?: string }`.
- **Navigation URI allowlist (`validate_plugin_navigation_uri`):** Only exact lowercase schemes `sftp`, `smb`, `ftp`, `ftps`, `dav`, `davs`, and `file` are permitted (`admin`, `nfs`, `afp`, `http`, `https`, `javascript`, `data`, and uppercase/unknown schemes are stripped/rejected). Rejects control chars, NUL, whitespace, `\`, `?`, `#`, malformed `%XX`, `%00`, length `> 1,024` B, SSH leading-`-` userinfo (raw or decoded), `:`/`;`/`%3a`/`%3b`/`%2f`/`%40` in userinfo, multiple `@`, unbracketed IPv6, invalid ports (must be `1..=65535`), and `file://` path traversal (`..`, `%2e%2e`, `%5c`, non-local hosts; must start with `file:///` or `file://localhost/`).
- **`match_uris` limits:** Accepts up to **4** validated non-`file://` network URIs (deduplicated against `uri` and each other); the parser inspects at most the first **8** array slots.
- **Clipboard anti-hijacking:** Declarative `copy_text` actions and `SidebarActionResult.copy_text` require `"clipboard"` in `capabilities` and are capped at `2,048` B (rejecting NUL and stripping control chars other than `\t` and `\n`). Background `M.sidebar_items` calls **cannot** call `strata.clipboard.copy`; clipboard writes are permitted only during user-initiated `M.on_sidebar_action` callbacks.

### Search plugin contract (`M.search`, `api_version >= 4`)

Search plugins receive only the trimmed query string and return `nil` or a result table:

```lua
{
	results = {                          -- max 100 results; more is an error
		{
			path = "/abs/path/file.pdf", -- required absolute path
			location = "page 4",         -- optional display string, <= 256 B
			target = { page = 4 },       -- optional: { page } | { line, column? } | { time }
			snippet = "matched text…",   -- optional string, <= 512 B
			is_directory = false,        -- optional, default false
		},
		{
			path = "/abs/path/src/main.rs",
			target = { line = 120, column = 8 },
		},
		{
			path = "/abs/path/media/talk.mkv",
			target = { time = 754.5 },   -- seconds
		},
	},
}
```

The array of results may also be returned directly, without the `results` wrapper (`return { { path = "/abs/file" } }`); the two shapes mean the same thing. Returning `nil` shows no results.

A search hook cannot start programs (the search worker binds no `[process]` policy, so `strata.process.run` raises `denied`) and cannot read the user's files: `strata.file.*` and `strata.fs.*` see only the plugin's own directory. A provider that searches file contents therefore needs an external indexer (a daemon that keeps its own index) reached over [`strata.unix_http`](#strataunix_http-api_version--3): the plugin sends the query with the request's `query` field and turns the indexer's reply into results.

- `M.search` runs on demand on `strata-luau-search` with a **500 ms** CPU interrupt budget and an **8,000 ms** wall-clock budget; it is called only while the user searches with that provider selected, never in the background.
- A plugin whose `kinds` include `"search"` must define `M.search`; without it every query fails with `plugin declares kind "search" but defines no M.search`.
- A hook that raises an error or runs out of budget shows that error in the palette. The plugin then follows the general [error containment](#pre-builtin-vs-post-builtin-preview-dispatch-order) rule: later queries answer that the provider is not available, and it is missing from Ctrl+K the next time the palette opens, until the plugin is reloaded. Wrap `strata.unix_http.get` in `pcall`, as below, so an indexer that is not running gives no results instead.
- `target` is a machine-readable destination for the preview: give exactly one of `page` (`1..=100000`), `line` (`1..=10000000`, optionally with `column` from `1..=10000000`), or `time` (finite seconds, `0..=10000000`). Unknown keys, combining target kinds (including `column` without `line`), non-integer page/line/column values, wrong types, and out-of-range values fail the query. PDF opens at the requested page, text/code previews reveal and select the line, and audio/video seek to the time once the player is ready. Document, sheet, image, and plugin previews ignore an unsupported target; video and audio opened outside Strata start at a time target; page and line targets open normally. When `location` is absent and `target` is set, the row shows a localized `page 4`, `line 120`, or clock `12:34`; an explicit `location` still wins for display.
- Invalid results fail the query with an error: a relative, empty, or over-long path (`<= 4,096` B), a path with a `.` or `..` component (paths are rejected, never normalized, because a lexical `..` fold disagrees with the filesystem across symbolic links), a `location` over 256 bytes, a `snippet` over 512 bytes, a field of the wrong type, or more than 100 results. Control characters and bidi formatting characters (embeddings, overrides, isolates and the `U+061C`/`U+200E`/`U+200F` marks) are rejected in `path` and `location`; zero-width joiners and other format characters stay allowed because emoji sequences and several scripts need them, and stripped from `snippet` (which keeps `\t` and `\n`).
- Providers that query an external indexer declare `capabilities = ["unix_http"]` and allowlist the socket and the exact request path in `[unix_http]`; the query itself travels in the request's [`query`](#strataunix_httpgetrequest---unixhttpresponse) table, never in the path. The provider label shown in Ctrl+K comes from `[search].label`.

`manifest.toml`:

```toml
id = "you.local-docs"
name = "Local Documents"
version = "0.1.0"
api_version = 4
description = "Searches a local document index over a Unix socket."
entry = "init.luau"
kinds = ["search"]
capabilities = ["unix_http"]

[search]
label = "Documents"

[unix_http]
allowed_sockets = ["/run/user/1000/local-index.sock"]
allowed_paths = ["/documents"]
```

`init.luau`, for an indexer that answers `GET /documents?q=<query>&limit=<n>` with `{ "hits": [{ "path": ..., "page": ..., "excerpt": ... }] }`:

```lua
--!strict

local M = {}

function M.search(query: string): SearchResults?
	local ok, response = pcall(strata.unix_http.get, {
		socket = "/run/user/1000/local-index.sock",
		path = "/documents",
		query = { q = query, limit = "50" },
		timeout_ms = 2000,
	})
	if not ok or response.status ~= 200 then
		return nil
	end

	local decoded = strata.json.decode(response.body)
	local results: { SearchResult } = {}
	if type(decoded) == "table" and type(decoded.hits) == "table" then
		for _, hit in decoded.hits do
			if type(hit.path) == "string" then
				table.insert(results, {
					path = hit.path,
					location = if hit.page ~= nil then "page " .. tostring(hit.page) else nil,
					target = if hit.page ~= nil then { page = hit.page } else nil,
					snippet = if type(hit.excerpt) == "string" then hit.excerpt else nil,
					is_directory = false,
				})
			end
		end
	end
	return { results = results }
end

return M
```

Strata sends `GET /documents?limit=50&q=annual%20report HTTP/1.1` for the query `annual report`; the indexer does the matching.

---

## 4. Tier 1 Simple Preview (`ui.simple_preview`)

`ui.simple_preview(opts?)` builds a native-layout preview combining an optional image viewport with a structured metadata footer (capped at `260px` height with vertical scroll when paired with an image, or full-body scrollable when no image is provided). `parse_simple_preview` also accepts a plain table with the same keys.

### `SimplePreview` table schema

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `image` | `SimpleImage?` | `nil` | Optional top image area. |
| `header_details` | `string[]` | `[]` | Header subtitle chips in the preview drawer header. |
| `badges` | `PreviewBadge[]` | `[]` | Wrapping strip of semantic pill badges. |
| `info` | `InfoEntry[]` | `[]` | Key-value metadata rows (`112px` label column + selectable wrapped value). |
| `notices` | `string[]` | `[]` | Info-styled callout banners with an info icon. |
| `actions` | `SimpleAction[]` | `[]` | Wrapping row of footer action buttons dispatching to `M.on_action`. |

### `SimpleImage` & `ImageSource`

An image source may be provided either **flat** on the `image` table (or on `ui.image` / `ui.image_viewport`) or nested inside `source = { ... }`. Flat fields are checked before `source`; within each table, precedence is `path` → `png_bytes` → `rgba`.

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `path` | `string?` | `nil` | Local filesystem path (subject to path scoping rules below). |
| `png_bytes` | `buffer \| string?` | `nil` | Encoded image bytes. Despite the key name, Strata auto-detects image format (PNG, JPEG, WebP, GIF, BMP, etc.) within decode limits. |
| `rgba` | `{ width: number, height: number, bytes: buffer \| string }?` | `nil` | Raw RGBA8 pixels. `width` and `height` must be positive `u32` and `bytes` length must equal `width * height * 4`. |
| `fit` | `"contain" \| "scale-down" \| "cover" \| "fill" \| "none"` | `"contain"` | Scaling mode when `zoomable = false` (`scale_down` alias accepted). `contain`/`scale-down`/`none` map to `Fit`; `cover`/`fill` map to `Fill`. |
| `zoomable` | `boolean` | `true` | When `true`, mounts Strata's native pan/zoom `ImageView` (with transparency checkerboard if pixels have alpha and drag-out support). When `false`, renders a static image with optional visible caption below it. |
| `caption` | `string?` | `nil` | Accessible label for the image (and visible muted caption below the image when `zoomable = false`). |

### `PreviewBadge`, `InfoEntry`, and `SimpleAction`

- **`PreviewBadge`:** `{ label: string, tone?: BadgeTone, icon?: string }`
  - `BadgeTone`: `"default"` *(default)*, `"muted"`, `"accent"`, `"success"`, `"warning"`, `"danger"`.
- **`InfoEntry`:** `{ label: string, value: string, monospace?: boolean, copyable?: boolean }`
  - `monospace` defaults to `false`; `copyable` defaults to `false`.
  - When `copyable = true`, Strata mounts a native copy icon button that writes `value` directly to the system clipboard **without requiring the `"clipboard"` capability**.
- **`SimpleAction`:** `{ label: string, icon?: string, variant?: ButtonVariant, action?: ActionRef, on_press?: ActionRef, handler?: string, payload?: JsonValue }`
  - `variant`: `"default"` *(default)*, `"primary"`, `"ghost"`, `"danger"`, `"pill"`.
  - Action binding resolution order: `action` → `on_press` → inline `handler` (+ optional `payload`).

### `ImageSource::Path` scoping & safety rules

Every `path`-based image (in both Tier 1 `SimpleImage` and Tier 2 `ui.image` / `ui.image_viewport`) is decoded off the UI thread with strict confinement:

1. Empty paths and paths containing NUL (`\0`) are rejected.
2. The path is canonicalized (`fs::canonicalize`).
3. Access is allowed **only if at least one** condition holds:
   - The plugin declares `"fs"` in `manifest.toml` `capabilities` and the canonical path lies in the folder of the **active preview file**, **or**
   - The canonical path equals the canonical **active preview file**, **or**
   - The canonical path lies inside the plugin's own canonical **plugin directory** (allowing bundled plugin assets without `"fs"`).
4. The file is opened with `O_NONBLOCK` and checked via open-FD `metadata().is_file()` to reject FIFOs, devices, and directories without blocking or TOCTOU races.
5. Encoded file size must be `1..=16 MiB` (`MAX_IMAGE_ENCODED_BYTES`), and decoded dimensions/allocations must stay within the limits in [Image, SVG & canvas limits](#image-svg--canvas-limits).
6. Tier 2 panels decode at most **32** distinct `ImageSource::Path` images per render (`MAX_PANEL_PATH_IMAGES`).

---

## 5. Tier 2 Declarative UI (`ui.*` & `ui.draw.*`)

### Constructor calling conventions

| Group | Constructors | Accepted Call Forms |
| --- | --- | --- |
| **Containers (6)** | `ui.row`, `ui.col`, `ui.stack`, `ui.box`, `ui.scroll`, `ui.grid` | `ui.col()`<br>`ui.col(children)` *(when `children[1]` is a `ViewNode` table)*<br>`ui.col(props)`<br>`ui.col(nil, children)`<br>`ui.col(props, children)` |
| **Table-only (10)** | `ui.image`, `ui.image_viewport`, `ui.canvas`, `ui.toggle`, `ui.slider`, `ui.dropdown`, `ui.segmented`, `ui.text_field`, `ui.number_field`, `ui.menu_row` | `ui.<name>(opts)` *(table required)* |
| **Optional table (1)** | `ui.separator` | `ui.separator()` or `ui.separator(opts)` |
| **String shorthand (6)** | `ui.text` (`text`), `ui.icon` (`name`), `ui.code_block` (`code`), `ui.badge` (`label`), `ui.section_header` (`title`), `ui.button` (`label`) | `ui.<name>(str, opts?)` or `ui.<name>(opts)` |
| **Number shorthand (2)** | `ui.spacer` (`flex`), `ui.progress` (`value`) | `ui.<name>()`, `ui.<name>(num, opts?)`, or `ui.<name>(opts)` *(note: passing `(nil, opts)` ignores `opts`)* |
| **Pair shorthand (1)** | `ui.info_row` | `ui.info_row(label, value, opts?)` or `ui.info_row({ label, value, ... })` |

- `nil` entries inside a `children` array (within `1..=#children`) are skipped.
- Any `NodeStyle` field may be passed **flat** on `props` or nested inside `props.style = { ... }`. When specified in both, `props.style` overrides the flat field—with five node-specific exceptions:
  1. `ui.icon`: top-level `color` takes precedence over `props.style.color`.
  2. `ui.info_row`: reads only top-level `monospace` (ignoring `props.style.monospace`).
  3. `ui.code_block`: reads only top-level `wrap` (ignoring `props.style.wrap`).
  4. `ui.text`: reads text `align` only from top-level `align` (ignoring `props.style.align`).
  5. `ui.canvas`: reads internal drawing `width`/`height` (`view_box`) only from top-level `width`/`height` (`props.style.width`/`height` only sizes the outer wrapper).

### Shared `EventProps` & `ActionRef` payload merging

All 7 layout nodes, all 11 display nodes, `ui.button`, and `ui.menu_row` support the shared `EventProps` fields below. (`ui.toggle`, `ui.slider`, `ui.dropdown`, `ui.segmented`, `ui.text_field`, and `ui.number_field` use `key`, `NodeStyle`, and their dedicated `on_change` / `on_submit` callbacks; other `EventProps` on those 6 controls are ignored by `LuauView`.)

#### `ActionRef` forms

- String shorthand: `"next_page"` → `{ handler = "next_page", payload = nil }`
- Table form: `{ handler = "select_row", payload = { index = 3 } }`
  - `payload` must be JSON-compatible (booleans, finite numbers, strings, arrays, string-keyed tables; max nesting depth `MAX_JSON_DEPTH = 32`).

#### Payload merging rule

When an interactive control or event supplies dynamic `event_data`, Strata merges it with any static `ActionRef.payload` before calling `M.on_action(state, handler, payload)`:

| Static `ActionRef.payload` | Dynamic `event_data` | Payload Delivered to `M.on_action` |
| --- | --- | --- |
| `nil` | `nil` | `nil` |
| `nil` | `{ ... }` | `{ ... }` |
| `{ a = 1, x = 0 }` *(object)* | `{ x = 42 }` *(object)* | `{ a = 1, x = 42 }` *(event keys overwrite colliding static keys)* |
| `"row-7"` *(non-object)* | `{ hovered = true }` *(object)* | `{ hovered = true, context = "row-7" }` *(static value placed in `context`)* |
| any value | `nil` | Static `ActionRef.payload` unchanged |

#### Complete event payload table

| Event Prop | Supported On | Dynamic Payload Shape Delivered to `M.on_action` | Notes |
| --- | --- | --- | --- |
| `key` | All 26 nodes | *(reconciliation key, not an event)* | Trimmed non-empty string overrides structural path key. Preserves focus, text edits, scroll position, slider drag, and pixel caches across re-renders. |
| `tooltip` | Icon-only `ui.button` only | *(tooltip text, not an event)* | Rendered **only** when `ui.button` has `icon` and no `label` (also used as its accessible name). Ignored on all labelled buttons and other nodes. |
| `on_press` | Layout, Display, `button`, `menu_row` | `nil` *(static payload only)* | Sets pointer cursor. |
| `on_secondary_press` | Layout, Display, `button`, `menu_row` | `{ x: number, y: number }` | Right-click / secondary pointer press coordinates. |
| `on_double_press` | Layout, Display, `button`, `menu_row` | `nil` *(static payload only)* | Double-click / double-press. |
| `on_wheel` | Layout, Display, `button`, `menu_row` | `{ dx: number, dy: number }` | Integer detent steps (`-1`/`0`/`+1` per discrete notch; precise touchpads accumulate against a `24.0` logical-px threshold). Not emitted when `dx == 0 and dy == 0`. |
| `on_hover_change` | Layout, Display, `button`, `menu_row` | `{ hovered: boolean }` | Fires on pointer enter (`true`) and leave (`false`). |
| `on_drag` | Layout, Display, `button`, `menu_row` | `{ phase: "down" \| "move" \| "up", x: number, y: number, dx: number, dy: number, cancelled: boolean }` | Pointer drag lifecycle. |
| `on_key` | Layout, Display, `button`, `menu_row` | `{ key: string, ctrl: boolean, alt: boolean, shift: boolean, super: boolean }` | Makes node `focusable(true)`. Also emits `KeyPressed`, invoking `M.on_key(state, { key, ctrl, alt, shift, super_key })`. The plugin hears every key, but `Tab`, `Escape`, function keys, and any chord with `Ctrl`, `Alt`, or `Super` also reach Strata, so focus can always leave the node and application shortcuts keep working. |
| `on_change` | `toggle` | `{ checked: boolean }` | New toggled state (`not checked`). |
| `on_change` | `slider` | `{ value: number, phase: "live" \| "commit" \| "cancel" }` | `"live"` while dragging, `"commit"` on release / step / wheel, `"cancel"` on cancelled drag. |
| `on_change` | `dropdown`, `segmented`, `text_field` | `{ value: string }` | Selected option `value` or edited text. |
| `on_change` | `number_field` | `{ value: number }` | Committed numeric value (on `±` stepper, `Enter`, step keys, wheel, or blur). |
| `on_submit` | `text_field` (`multiline = false`) | `{ value: string }` | Fires on unmodified `Enter` in single-line text fields. |

---

### Complete reference for all 26 `ViewNode` variants

#### Layout containers (7)

| Constructor | Props (beyond `NodeStyle` & `EventProps`) | Defaults & Notes |
| --- | --- | --- |
| `ui.row` | `children?: ViewNode[]` | Horizontal flex container. |
| `ui.col` | `children?: ViewNode[]` | Vertical flex container. |
| `ui.stack` | `children?: ViewNode[]` | Layered container for overlapping children (combine with `x`, `y` positioning). |
| `ui.box` | `children?: ViewNode[]` | Styled vertical container wrapper. |
| `ui.scroll` | `axis?: "vertical" \| "horizontal" \| "both"`, `children?: ViewNode[]` | `axis` defaults to `"vertical"`. Renders native Strata overlay scrollbars. |
| `ui.grid` | `columns?: number`, `row_gap?: number`, `col_gap?: number`, `children?: ViewNode[]` | `columns` defaults to `2` and is clamped to `1..=64`, equal-fraction tracks (`1fr`). `row_gap` / `col_gap` default to `look.space.sm`. |
| `ui.spacer` | `flex?: number` | `flex` defaults to `1.0` (clamped `>= 0.0`). |

#### Display & preview primitives (11)

| Constructor | Props (beyond `NodeStyle` & `EventProps`) | Defaults & Notes |
| --- | --- | --- |
| `ui.text` | `text: string` *(req)*, `align?: "left" \| "center" \| "right"`, `selectable?: boolean` | `align` defaults to `"left"` (`"start"`/`"end"` aliases accepted by parser); `selectable` defaults to `false`. Uses `NodeStyle` typography (`color`, `font_family`, `font_size`, `font_weight`, `italic`, `monospace`, `wrap`, `ellipsize`). |
| `ui.icon` | One of `name?: string`, `glyph?: string`, `svg?: string` *(req, checked in that order)*; `size?: number`, `color?: SemanticColor` | `size` defaults to `look.icon_size.md`; top-level `color` overrides `style.color` (default `icon_base`). `name` resolves Lucide/Catppuccin icons (optional `"lucide:"` / `"catppuccin:"` prefix; falls back to `File`). `svg` is rasterized up to `256 KiB` (`MAX_SVG_BYTES`) and is not tinted by `color`. |
| `ui.image` | `ImageSource` (`path` \| `png_bytes` \| `rgba`, flat or under `source`) *(req)*, `fit?: ImageFit`, `width?: number`, `height?: number`, `alt?: string` | `fit` defaults to `"contain"`. Renders a muted placeholder frame while loading or if blocked/invalid. |
| `ui.image_viewport` | `ImageSource` (`path` \| `png_bytes` \| `rgba`, flat or under `source`) *(req)*, `fit?: ImageFit`, `caption?: string`, `checkerboard?: boolean` | Mounts Strata's native pan/zoom `ImageView`. `checkerboard` defaults to `false`. `fit` defaults to `"contain"` and is parsed into the IR, but currently ignored by `LuauView` (`ImageView` manages fit/zoom natively). |
| `ui.code_block` | `code: string` *(req)*, `language?: string`, `line_numbers?: boolean`, `wrap?: boolean` | Syntax-highlighted asynchronously by Rune's built-in lexers. `line_numbers` default `false`; `wrap` default `false` (uses wrap-anywhere when `true`; ignores `style.wrap`). Always selectable monospace text inside a bordered `surface` box. |
| `ui.canvas` | `width?: number`, `height?: number`, `ops?: CanvasOp[]` | `width` defaults to `200.0` (min `1.0`), `height` defaults to `100.0` (min `1.0`), `ops` default `[]`. Clipped to `style.radius`. |
| `ui.info_row` | `label: string` *(req)*, `value: string` *(req)*, `monospace?: boolean`, `copyable?: boolean` | `monospace` default `false` (ignores `style.monospace`); `copyable` default `false`. Selectable wrapped value; `copyable = true` adds a native copy button (no `"clipboard"` capability needed). |
| `ui.badge` | `label: string` *(req)*, `tone?: BadgeTone`, `icon?: string` | `tone` defaults to `"default"` (`"default"`, `"muted"`, `"accent"`, `"success"`, `"warning"`, `"danger"`). |
| `ui.section_header` | `title: string` *(req)*, `subtitle?: string` | Renders an accessible level-3 heading with optional faint subtitle. |
| `ui.separator` | `vertical?: boolean` | `vertical` defaults to `false` (horizontal hairline; `1px` full-height bar when `true`). Color comes from `style.color` (default `border_muted`). |
| `ui.progress` | `value?: number`, `indeterminate?: boolean`, `label?: string` | `value` defaults to `0.0` (clamped `0.0..=1.0`); `indeterminate` defaults to `false` (centered 35% bar). |

#### Interactive controls (8)

| Constructor | Props (beyond `NodeStyle` & `key`) | Defaults & Notes |
| --- | --- | --- |
| `ui.button` | `label?: string`, `icon?: string`, `variant?: ButtonVariant`, `disabled?: boolean`, `active?: boolean`, + `EventProps` | `variant`: `"default"` *(default)*, `"primary"`, `"ghost"`, `"danger"`, `"pill"`. `disabled` / `active` default `false`. When `disabled = true`, opacity is `0.45` and events are suppressed. `tooltip` renders **only** when icon-only (`icon ~= nil and label == nil`). |
| `ui.toggle` | `checked?: boolean`, `label?: string`, `disabled?: boolean`, `on_change?: ActionRef` | `checked` / `disabled` default `false`. `on_change` payload: `{ checked: boolean }`. |
| `ui.slider` | `value?: number`, `min?: number`, `max?: number`, `step?: number`, `unit?: string`, `ticks?: SliderTick[]`, `disabled?: boolean`, `on_change?: ActionRef` | `min` default `0.0`, `max` default `100.0` (error if `min > max`), `value` default `min`, `step` default `max(\|max-min\|/100, 0.01)` (clamped `[1e-6, span]`; bounds clamped to `±1e12`). `SliderTick` is `number` or `{ value: number, label?: string }` (ticks render as 4px markers and snap within `look.space.lg`; `SliderTick.label` is parsed into the IR but currently ignored by `LuauView`). `on_change` payload: `{ value: number, phase: "live" \| "commit" \| "cancel" }`. |
| `ui.dropdown` | `value?: string`, `options?: ChoiceOption[]`, `placeholder?: string`, `disabled?: boolean`, `on_change?: ActionRef` | `value` default `""`, `options` default `[]`. `ChoiceOption`: `{ value: string, label: string, icon?: string, disabled?: boolean }` (`ChoiceOption.icon` is parsed into the IR but currently ignored on `dropdown`; it is rendered on `ui.segmented`). Anchored modal popover (`min_w = 160px`). `on_change` payload: `{ value: string }`. |
| `ui.segmented` | `value?: string`, `options?: ChoiceOption[]`, `disabled?: boolean`, `on_change?: ActionRef` | `value` default `""`, `options` default `[]`. Renders `radiogroup` with optional per-option `icon` and `disabled`. `on_change` payload: `{ value: string }`. |
| `ui.text_field` | `value?: string`, `placeholder?: string`, `multiline?: boolean`, `secret?: boolean`, `disabled?: boolean`, `on_change?: ActionRef`, `on_submit?: ActionRef` | `value` default `""`; `multiline` (`min_h = 72px`), `secret`, `disabled` default `false`. External `value` updates are deferred while focused. `on_submit` fires on unmodified `Enter` when `multiline == false`. Payload: `{ value: string }`. |
| `ui.number_field` | `value?: number`, `min?: number`, `max?: number`, `step?: number`, `unit?: string`, `disabled?: boolean`, `on_change?: ActionRef` | `value` default `0.0`; `min` default `-1e6`, `max` default `1e6` (clamped `±1e12`), `step` default `1.0`. Renders `[-]` / input / optional unit / `[+]`. `on_change` payload: `{ value: number }`. |
| `ui.menu_row` | `label: string` *(req)*, `description?: string`, `icon?: string`, `shortcut?: string`, `active?: boolean`, `disabled?: boolean`, + `EventProps` *(no tooltip)* | `active` / `disabled` default `false`. Full-width clickable menu item with hover/press states. |

---

### 2D Canvas Primitives (`ui.draw.*`)

`ui.canvas` uses a top-left `(0, 0)` logical-pixel coordinate system (`+x` right, `+y` down) sized to `width × height`.

- **Painter's order:** Ops render strictly in array order. Adjacent vector ops (`rect`, `circle`, `arc`, `line`, `polyline`, `polygon`) are batched into vector layers interleaved with `text` and `pixels` overlays.
- **Points:** `CanvasPoint` accepts either `{ x = 10, y = 20 }` or positional `{ 10, 20 }`.
- **Stroke width:** Defaults to `1.0` logical px (minimum `0.5`).

| Primitive | Parameters | Defaults & Validation |
| --- | --- | --- |
| `ui.draw.rect` | `width`, `height` *(req)*; `x?`, `y?`, `fill?`, `stroke?`, `stroke_width?`, `radius?` | `x`, `y` default `0.0`; `radius` default `0.0`. Non-positive or non-finite dimensions are skipped. Stroke cap `Butt`. |
| `ui.draw.circle` | `radius` *(req)*; `cx?`/`x?`, `cy?`/`y?`, `fill?`, `stroke?`, `stroke_width?` | Center defaults to `(0, 0)`. Tessellated into `16..=72` segments. `radius <= 0` skipped. Stroke cap `Round`. |
| `ui.draw.arc` | `radius`, `start_angle`, `end_angle` *(req)*; `cx?`/`x?`, `cy?`/`y?`, `fill?`, `stroke?`, `stroke_width?` | Angles in **radians** (`0` = +X, clockwise). Sweep clamped to `[-2π, 2π]` (`8..=72` steps). `fill` draws a closed pie wedge from `(cx, cy)`; `stroke` draws an open arc (`Round` cap). |
| `ui.draw.line` | `x1`, `y1`, `x2`, `y2`, `stroke` *(req)*; `stroke_width?` | Unresolved `stroke` token falls back to `text_strong`. `Round` cap. |
| `ui.draw.polyline` | `points`, `stroke` *(req)*; `stroke_width?`, `closed?` | `closed` defaults to `false`. Fewer than 2 finite points are skipped. Unresolved `stroke` falls back to `text_strong`. `Round` cap. |
| `ui.draw.polygon` | `points` *(req)*; `fill?`, `stroke?`, `stroke_width?` | Fewer than 3 finite points are skipped. Stroke is always closed (`Round` cap). |
| `ui.draw.text` | `text` *(req)*; `x?`, `y?`, `color?`, `font_size?`, `font_family?`, `align?` | `x`, `y` default `0.0`; `color` defaults to `text_base`; `font_size` defaults to `small` (clamped `6.0..=128.0`); `align` (`"left"`/`"start"`, `"center"`, `"right"`/`"end"`) shifts `x` by measured text advance. |
| `ui.draw.pixels` | `width`, `height`, `rgba` or `bytes` *(req)*; `x?`, `y?`, `draw_width?`, `draw_height?` | `x`, `y` default `0.0`; `width`/`height` positive `u32`; `rgba` (`buffer \| string`) length **must** equal `width * height * 4` (validated at lowering). Renderer enforces `width, height <= 2048` and `<= 16 MiB`. `draw_width`/`draw_height` default to `width`/`height` (min `1.0`, `SurfaceFit::Fill`). |

---

### `NodeStyle` reference

#### `EdgeInsets` (`padding`, `margin`)

- Uniform number: `padding = 8` → `{ top = 8, right = 8, bottom = 8, left = 8 }`
- Table form: `{ top?, right?, bottom?, left?, v?, h?, vertical?, horizontal? }`
  - `top`/`bottom` fall back to `v` → `vertical` → `0`; `left`/`right` fall back to `h` → `horizontal` → `0`.
  - `padding` clamps negative sides to `0.0`; `margin` accepts finite negative values.

#### Style properties

| Category | Fields & Accepted Values |
| --- | --- |
| **Sizing** | `width`, `height`, `min_width`, `max_width`, `min_height`, `max_height`, `flex` *(maps to flex grow; non-negative finite numbers)* |
| **Spacing & Flex** | `padding: EdgeInsets`, `margin: EdgeInsets`, `gap: number`, `align: "start" \| "center" \| "end" \| "stretch"`, `justify: "start" \| "center" \| "end" \| "space-between" \| "space-around" \| "space-evenly"` *(snake_case aliases `space_between`, `space_around`, `space_evenly` accepted)* |
| **Surface & Borders** | `bg: SemanticColor`, `border_color: SemanticColor`, `border_width: number` *(default `1.0` when `border_color` set)*, `radius: number` *(scaled by user corner-roundness preference)*, `clip: boolean` *(clips to `radius`)*, `opacity: number` *(clamped `0.0..=1.0`)*, `hover_bg: SemanticColor`, `hover_border: SemanticColor` |
| **Typography** *(`ui.text`)* | `color: SemanticColor`, `font_family: string` *(`"sans"`/`"system"`/`"default"`/`""` → Sans; `"mono"`/`"monospace"` → Mono; `"system-mono"` → SystemMono; custom names interned up to 64 unique families, then fall back to Sans)*, `font_size: number` *(clamped `6.0..=128.0`; sets `line_height = round(size * 1.4)`)*, `font_weight: "thin" \| "light" \| "normal" \| "medium" \| "semibold" \| "bold" \| "extrabold"` *(aliases `"regular"`, `"semi-bold"`, `"semi_bold"`, `"extra-bold"`, `"extra_bold"`)*, `italic: boolean`, `monospace: boolean`, `wrap: boolean`, `ellipsize: boolean` |
| **Position & Transforms** | `x`, `y` *(absolute positioning when either is set)*, `translate_x`, `translate_y`, `scale` *(`> 0`)*, `rotate_deg` *(degrees)*, `press_scale` *(`> 0`)*, `z_index` *(parsed in IR; currently ignored by `LuauView`)* |

### Semantic color tokens

Always style Strata UI chrome with semantic tokens so built-in themes, custom themes, Omarchy live themes, and transparency update automatically. Token lookup in `LuauView` is **case-insensitive**.

| Canonical Token | Accepted Aliases (`style.rs`) | Exported in `strata.theme.tokens()` | Semantic Role |
| --- | --- | --- | --- |
| `text_base` | `text.base`, `text`, `fg` | Yes | Primary body text |
| `text_strong` | `text.strong` | Yes | Emphasized text / fallback line stroke |
| `text_muted` | `text.muted`, `muted` | Yes | Secondary labels and descriptions |
| `text_faint` | `text.faint`, `faint`, `subtle` | Yes | Tertiary metadata, shortcuts, placeholders |
| `text_accent` | `text.accent`, `accent_fg`, `accent.fg` | Yes | Accent-colored text |
| `text_inverse` | `text.inverse`, `inverse` | Yes | Text on inverted surfaces |
| `accent` | `bg_accent` | Yes | Primary accent fill |
| `accent_bg` | `accent.bg` | Yes | Translucent accent wash (`bg_accent` at 18% alpha) |
| `bg_base` | `bg` | Yes | Base window background |
| `bg_deep` | `surface_deep` | Yes | Recessed background |
| `surface` | — | Yes | Card / panel surface (`layer_01`) |
| `surface_muted` | `surface_raised`, `surface.raised` | Yes *(also exports `surface_raised` separately)* | Muted control/strip fill (`look.fill.muted`; note `strata.theme.tokens().surface_raised` exports `c.surface_raised`, whereas passing `"surface_raised"` in a `ViewNode` resolves to `look.fill.muted`) |
| `surface_highlight` | `highlight` | Yes | Active/selected row highlight |
| `border` | `border_base` | Yes *(both `border` and `border_base`)* | Standard control border |
| `border_muted` | `border.muted` | Yes | Hairline / subtle divider border |
| `border_strong` | `border.strong` | Yes | Emphasized / popover border |
| `border_focus` | `focus` | Yes | Keyboard focus ring border |
| `hover` | — | Yes | Interactive hover fill |
| `pressed` | — | Yes | Interactive press fill |
| `danger` | `error` | Yes | Danger / error foreground |
| `danger_bg` | `danger.bg` | Yes | Danger tinted background |
| `danger_border` | — | Yes | Danger border |
| `success` | — | Yes | Success foreground |
| `success_bg` | `success.bg` | Yes | Success tinted background |
| `success_border` | — | Yes | Success border |
| `warning` | — | Yes | Warning foreground |
| `warning_bg` | `warning.bg` | Yes | Warning tinted background |
| `warning_border` | — | Yes | Warning border |
| `info` | — | Yes | Info foreground |
| `info_bg` | `info.bg` | Yes | Info tinted background |
| `info_border` | — | Yes | Info border |
| `transparent` | `none` | No | Fully transparent (`rgba(0,0,0,0)`) |
| `white` | — | No | Theme white constant |
| `black` | — | No | Theme black constant |

For **data visualization** (such as `ui.canvas` series or heatmaps), CSS-style literal colors are also accepted: `#RGB`, `#RGBA`, `#RRGGBB`, `#RRGGBBAA`, `rgb(r, g, b)` (`0..255`), and `rgba(r, g, b, a)` (`r,g,b` `0..255`, `a` `0.0..1.0`). Do not hardcode literal colors for UI chrome.

### Tooltip rules

Strata enforces its icon-only tooltip policy in `LuauView`:

- `tooltip` is **only rendered on icon-only `ui.button` nodes** (`icon ~= nil` and `label == nil`), where it also provides the button's accessible name.
- Tooltips set on labelled buttons, menu rows, containers, or display nodes are ignored.

### Image, SVG & canvas limits

| Constant | Limit | Applies To |
| --- | --- | --- |
| `MAX_IMAGE_ENCODED_BYTES` | `16 MiB` (16,777,216 B) | Encoded `ImageSource::Path` and `ImageSource::PngBytes` payloads |
| `MAX_IMAGE_DIMENSION` | `4096` px | Maximum width or height of any plugin image or SVG |
| `MAX_IMAGE_PIXELS` | `4096 × 4096` (16,777,216 px) | Maximum total decoded pixels |
| `MAX_IMAGE_RGBA_BYTES` | `64 MiB` (67,108,864 B) | Maximum decoded RGBA8 buffer allocation |
| `MAX_SVG_BYTES` | `256 KiB` (262,144 B) | Maximum inline `ui.icon({ svg = ... })` byte length |
| `MAX_CANVAS_PIXELS_DIM` | `2048` px | Maximum width or height of a `ui.draw.pixels` overlay |
| `MAX_CANVAS_PIXELS_BYTES` | `16 MiB` (16,777,216 B) | Maximum RGBA byte length of a `ui.draw.pixels` overlay |
| `MAX_PANEL_PATH_IMAGES` | `32` | Maximum distinct `ImageSource::Path` images decoded per panel render |

---

## 6. Host Runtime API (`strata.*`)

Synchronous host bridge I/O calls **pause** the Luau VM's CPU interrupt budget while host work is in flight so I/O latency does not consume Luau's CPU time:

- **Pauses CPU budget:** `strata.file.{read_text, read_bytes, lines}`, `strata.fs.*`, `strata.process.run`, `strata.unix_http.get`, `strata.theme.*`, `strata.i18n.tr` (bundled plugins only), `strata.clipboard.copy`, and `strata.timer.*`.
- **Does NOT pause CPU budget:** `strata.log.*`, `strata.config.get`, `strata.file.info`, `strata.i18n.tr` (user plugins, and keys in the plugin's own `locales/`), and `strata.json.decode`.
- Hard wall-clock caps (`ANNOTATE_WALL_CLOCK_BUDGET`, `SIDEBAR_WALL_CLOCK_BUDGET`) always continue counting during paused I/O.

Missing capabilities raise a Luau runtime error:
`capability denied: plugin '<id>' is missing required capability '<cap>' for <api>`.

### `strata.api_version`

- **Type:** `number` (`4`)
- **Capability:** None
- Exposes `CURRENT_PLUGIN_API_VERSION`.

### `strata.log`

- **Capability:** None
- Functions: `strata.log.debug(msg)`, `strata.log.info(msg)`, `strata.log.warn(msg)`, `strata.log.error(msg)` (all take `string`, return nothing).
- Emits structured `tracing` events tagged with `plugin_id = <id>`.
- Luau's `print(...)` logs the same way at `info`, up to 16 KiB a call. It does not write to standard output.

### `strata.config`

- **Capability:** None
- `strata.config.get() -> { [string]: JsonValue }`: returns the full merged configuration table (`manifest.defaults` overlaid with `plugins.toml` overrides).
- `strata.config.get(key: string) -> JsonValue?`: returns the merged value for `key`, or `nil` if absent.

### `strata.theme`

- **Capability:** None
- `strata.theme.is_light() -> boolean`: `true` if `bg_base` relative luminance (`0.2126*r + 0.7152*g + 0.0722*b`) is `>= 0.5`.
- `strata.theme.name() -> string`: active theme name (`"omarchy"` when Omarchy mode is active, otherwise the selected Strata theme name; `"default"` before initial sync).
- `strata.theme.tokens() -> { [string]: string }`: map of 33 semantic token names (`bg_base`, `bg_deep`, `surface`, `surface_muted`, `surface_raised`, `surface_highlight`, `text_base`, `text_strong`, `text_muted`, `text_faint`, `text_accent`, `text_inverse`, `accent`, `accent_bg`, `border`, `border_base`, `border_muted`, `border_strong`, `border_focus`, `hover`, `pressed`, `danger`, `danger_bg`, `danger_border`, `success`, `success_bg`, `success_border`, `warning`, `warning_bg`, `warning_border`, `info`, `info_bg`, `info_border`) to `#rrggbb` (opaque) or `#rrggbbaa` (translucent) hex strings.

### `strata.i18n`

- **Capability:** None
- `strata.i18n.tr(key: string) -> string`:
  - Looks `key` up in the plugin's own `locales/<language>.json` for the language Strata is shown in, then in its `locales/en.json`.
  - For **Bundled** first-party plugins (`PluginSource::Bundled`), a key found in neither resolves against Strata's active locale catalog (falling back to `key` verbatim if not found).
  - For **User** plugins (`PluginSource::User`), a key found in neither is returned unchanged without calling the host catalog, preventing accidental key collisions with Strata's internal translations.

#### Translation files

`locales/<language>.json` is a flat JSON map from the English text (or a key of your choice) to its translation:

```json
{
  "Git status": "Git-Status",
  "Page %{page}/%{pages}": "Seite %{page}/%{pages}"
}
```

- Name each file by language tag, as in `de.json` or `pt-BR.json`. Strata's languages are listed in [Internationalization](../internationalization.md#catalogs); files for others are not used. A plugin with only one of `pt-BR` and `pt-PT` uses it for both.
- `locales/en.json` is optional. It is needed only for keys that are not themselves the English text.
- The same files translate what Strata shows from `manifest.toml`: `name`, `description`, column and sidebar section titles, and the labels, descriptions, sections, options, units and placeholders of `[[settings_schema]]`.
- `tr` does not fill placeholders. Replace them in the returned text.
- A file is at most 64 KiB, and a plugin has at most 64 of them. A file that is too large or not such a map is logged and ignored, and the plugin still loads. So is a symbolic link, whether it is `locales` itself or a file in it.
- For text from `manifest.toml`, a translation left blank counts as missing, and a column or sidebar section title is shown in English when its translation has a control character or is longer than 192 bytes.

### `strata.file` (active-file scoped)

- **Capability:** None (strictly scoped to the currently previewed file).
- **Availability:** Callable while a preview file is bound (`can_preview`, `preview`, `open`, `render`, `on_action`, `on_key`, `on_find*`, `on_config_change`). Calling during module load raises an error. When closing, reloading, or disabling a session, the host unbinds `active_files` before invoking `M.on_close`, so `strata.file.read_text`, `strata.file.read_bytes`, and `strata.file.lines` fail during `M.on_close` (`denied: no active preview target bound for plugin`, or target mismatch if switching straight to another file); only `strata.file.info()` remains readable until `M.on_close` returns.
- **Safety:** The host verifies the canonical path against the bound preview target, opens with `O_NONBLOCK`, and rejects non-regular files (FIFOs, devices, directories).

| Function | Arguments & Defaults | Return | Caps & Behavior |
| --- | --- | --- | --- |
| `strata.file.info()` | — | `PreviewFileInfo` | Returns metadata for the active preview file. |
| `strata.file.read_text(max_bytes?)` | `max_bytes` default `1 MiB` (1,048,576) | `string` | Hard cap `4 MiB` (4,194,304 B). Trims any incomplete trailing multi-byte UTF-8 sequence when truncated at the limit, then lossy UTF-8 decodes. |
| `strata.file.read_bytes(offset?, len?)` | `offset` default `0`; `len` default `64 KiB` (65,536) | `buffer` | Hard cap `4 MiB` (4,194,304 B). Seeks to `offset` (`u64`) and reads up to `len` bytes into a Luau `buffer`. |
| `strata.file.lines(max_lines?, max_bytes?)` | `max_lines` default `1,000`; `max_bytes` default `1 MiB` | `string[]` | `max_bytes` hard-capped at `4 MiB`. Reads bounded text and splits into up to `max_lines` lines (1-indexed array). |

### `strata.clipboard`

- **Capability:** `"clipboard"`
- `strata.clipboard.copy(text: string)`: copies UTF-8 text to the system clipboard via the active UI window.
- **Byte cap:** `MAX_CLIPBOARD_BYTES = 1 MiB` (1,048,576 bytes). Exceeding raises an invalid-argument error.
- **Background restriction:** Denied during background `M.sidebar_items` and `M.annotate_directory` calls (`denied: clipboard access is only permitted during user-initiated actions`); permitted during user-initiated `M.on_sidebar_action` callbacks and preview hooks.

### `strata.fs` (read-only)

- **Capability:** `"fs"`
- **Readable folders:** the plugin's own directory, plus the folder the running hook is about: the folder of the active preview file in a preview hook, or the directory passed to `M.annotate_directory` while that call runs. A sidebar or search hook reads the plugin's own directory only. Any other path raises `denied`, whether or not it exists, and so does a path that leaves a readable folder through `..` or a symbolic link.
- All paths must be absolute, non-empty and contain no NUL (`\0`) bytes. File reads open with `O_NONBLOCK` and reject non-regular files (FIFOs, named pipes, devices, directories) so plugins cannot hang the worker thread.

| Function | Arguments & Defaults | Return | Caps & Behavior |
| --- | --- | --- | --- |
| `strata.fs.exists(path)` | `path: string` | `boolean` | Returns `true` if `path` exists in a readable folder. |
| `strata.fs.read_text(path, max_bytes?)` | `max_bytes` default `1 MiB` | `string` | Hard cap `4 MiB` (4,194,304 B). Trims incomplete UTF-8 tail at limit; lossy UTF-8 decode. |
| `strata.fs.read_bytes(path, offset?, len?)` | `offset` default `0`; `len` default `64 KiB` | `buffer` | Hard cap `4 MiB` (4,194,304 B). Returns raw bytes as a Luau `buffer`. |
| `strata.fs.list_dir(path)` | `path: string` | `FsEntry[]` | Capped at `MAX_LIST_DIR_ENTRIES = 2,048` entries, sorted lexicographically by `name`. |
| `strata.fs.stat(path)` | `path: string` | `FsStat` | Missing paths return `{ exists = false, is_dir = false, is_file = false, is_symlink = false, size = 0, modified_unix = nil }` instead of throwing. |

#### `FsEntry` & `FsStat` shapes

- **`FsEntry`:** `{ name: string, path: string, is_dir: boolean, is_file: boolean, is_symlink: boolean, size: number }`
- **`FsStat`:** `{ exists: boolean, is_dir: boolean, is_file: boolean, is_symlink: boolean, size: number, modified_unix: number? }`
- For symbolic links, `is_symlink` is `true` while `is_dir`, `is_file`, `size`, and `modified_unix` reflect the link target (falling back to symlink metadata for broken links).

### `strata.process` (mandatory `bwrap` sandbox)

- **Capability:** `"process"`
- **Fail-closed guarantee:** `strata.process.run` **always** executes inside `bwrap` (bubblewrap) and **never** falls back to unsandboxed host execution. If `bwrap` or the sandbox runtime root is missing, if Strata runs in a Flatpak, where `bwrap` cannot start, if no `[process]` policy is bound for the worker (for example in sidebar hooks, which never bind a process policy), or if `scope = "ancestor_root"` has no active `scope_root` for the directory, it raises a `denied` runtime error. Wrap calls in `pcall(strata.process.run, ...)` when your plugin can fall back to pure Luau.

#### `strata.process.run(request) -> ProcessRunOutput`

**Request table (`ProcessRunRequest`):**

| Field | Type | Required | Default / Rules |
| --- | --- | --- | --- |
| `program` | `string` | Yes | Either a single command name (no `/`, resolved on sandbox `PATH`) or a plain absolute path under the active sandbox runtime root (default `/usr`; configurable via `STRATA_SANDBOX_ROOT` under `/usr`, `/nix/store`, or `/gnu/store`) or `/bin`. No `..`, relative paths, or NUL bytes. When `[process].allowed_programs` is non-empty, `program` must be in that allowlist. |
| `args` | `string[]` | No | `[]`. No NUL bytes. **Placeholder rewriting:** in `active_file` scope, `"{file}"` (exact or substring) and the active file's original/canonical path rewrite to `/input/<sanitized_name>`. In `directory` / `ancestor_root` scope (annotator worker only), `"{root}"` (exact or substring) and the mounted workspace root (`ctx.dir` in `directory` scope, `ctx.scope_root` in `ancestor_root` scope) rewrite to `/workspace`, and `"{dir}"` (exact or substring) and the resolved host working directory (`<mounted_root>/<cwd>` when `cwd` is set, otherwise `ctx.dir`) rewrite to the `bwrap --chdir` path (`/workspace/<cwd>` when `cwd` is set, otherwise `/workspace` in `directory` scope or `/workspace/<rel_dir>` in `ancestor_root` scope). |
| `stdin` | `string \| buffer` | No | `nil` (connects `/dev/null`). Passing a `string` pipes UTF-8 bytes; passing a `buffer` pipes raw binary bytes. Any other type raises an error. |
| `binary` | `boolean` | No | `false`. When `true`, raw stdout bytes are returned in `stdout_bytes: buffer` and `stdout` is `""`. When `false`, stdout is lossy-decoded into `stdout: string` and `stdout_bytes` is `nil`. |
| `timeout_ms` | `number` | No | Default `5,000 ms` (also when `0`); hard-capped at `10,000 ms` (`10s`). |
| `cwd` | `string` | No | Optional relative POSIX path inside `/workspace` (passed to `bwrap --chdir` in `directory` / `ancestor_root` scope; rejects leading `/`, `..`, `\`, and NUL bytes; ignored in `active_file` mode). |

Subprocesses cannot supply arbitrary environment variables. During `M.annotate_directory`, each call may invoke `strata.process.run` at most **4** times (`MAX_PROCESS_RUNS_PER_ANNOTATE`), and cancellation returns `HostError::Cancelled` which propagates cleanly out of `pcall` / `xpcall` without poisoning plugin health or caches.

**Return table (`ProcessRunOutput`):**

| Field | Type | Description |
| --- | --- | --- |
| `exit_code` | `number` | Exit code, `128 + signal` if killed by a signal, or `-1` on timeout/unknown. |
| `stdout` | `string` | Lossy UTF-8 stdout (`""` when `binary = true` or `timed_out = true`). |
| `stdout_bytes` | `buffer?` | Raw binary stdout `buffer` when `binary = true` and not timed out; `nil` otherwise. |
| `stderr` | `string` | Lossy UTF-8 stderr (or `"sandboxed plugin process timed out"` when timed out). |
| `timed_out` | `boolean` | `true` if the subprocess exceeded `timeout_ms` (returns normally rather than throwing). |

**Exact `bwrap` isolation & resource caps:**

- **Namespace & session flags:** `--die-with-parent`, `--unshare-all` (no network, host PIDs, IPC, or session D-Bus), `--new-session`, `--clearenv`.
- **Environment sanitization:** Sets `PATH=<runtime.path>` (default `/usr/bin`), `LC_ALL=C`, `HOME=/nonexistent`, `TMPDIR=/tmp`, `XDG_CACHE_HOME=/tmp/cache`, and `MALLOC_ARENA_MAX=1`. The host bridge also unconditionally injects hardened Git variables (`GIT_OPTIONAL_LOCKS=0`, `GIT_CONFIG_NOSYSTEM=1`, `GIT_CONFIG_GLOBAL=/dev/null`, `GIT_ATTR_NOSYSTEM=1`, `GIT_TERMINAL_PROMPT=0`, `GIT_NO_LAZY_FETCH=1`), and for Git worktrees/submodules injects `GIT_DIR`, `GIT_WORK_TREE=/workspace`, and optionally `GIT_COMMON_DIR=/git-common`.
- **Filesystem binds:**
  - Ephemeral mounts: `--proc /proc`, `--dev /dev`, `--tmpfs /tmp` capped at **64 MiB** (`--size 67108864`), empty `--dir /input` and `--dir /etc`.
  - Read-only system runtime root (`--ro-bind` of `/usr`, or `STRATA_SANDBOX_ROOT` under `/usr`, `/nix/store`, `/gnu/store`), plus `--ro-bind-try` for `/lib`, `/lib64`, `/bin`, `/etc/fonts`, `/etc/ssl`, `/etc/ld.so.cache`, and `/var/cache/fontconfig`.
  - **`active_file` scope:** Read-only bind of the single active preview file (regular files only) at `/input/<sanitized_filename>` (non-`[A-Za-z0-9._-]` replaced with `_`, leading `.` stripped, fallback `"file"`, max 128 chars preserving `<= 16`-char extension).
  - **`directory` / `ancestor_root` scope:** Read-only bind of the validated root at `/workspace`, `--chdir` to `/workspace` or `/workspace/<cwd_rel>` (verified to remain inside the canonical root), plus any host-validated read-only extra binds (such as `/gitdir` and `/git-common` for Git worktrees/submodules).
- **`prlimit` caps** (`STRATA_SANDBOX_PRLIMIT`, default `/usr/bin/prlimit`; without it `strata.process.run` fails as sandbox-unavailable and the program does not run): address space `--as=2 GiB`, CPU `--cpu=10`, file size `--fsize=64 MiB`.
- **Stream capture & termination:** Stdout and stderr are each capped at **8 MiB** (`DEFAULT_PLUGIN_OUTPUT_BYTES`; hard max `16 MiB` in `strata-preview`). Each child runs in its own process group (`process_group(0)`); timeout or cancellation kills the entire process group with `SIGKILL`.

```lua
local ok, out = pcall(strata.process.run, {
	program = "ff2png",
	args = {},
	stdin = strata.file.read_bytes(0, 4 * 1024 * 1024),
	binary = true,
	timeout_ms = 3000,
})
if ok and not out.timed_out and out.exit_code == 0 and out.stdout_bytes then
	return ui.simple_preview({ image = { png_bytes = out.stdout_bytes } })
end
```

### `strata.timer`

- **Capability:** `"timer"`
- **Worker support:** Timers are polled only on the preview worker (`strata-luau-worker`); timers scheduled from annotation or sidebar hooks do not fire.
- `strata.timer.after_ms(delay_ms: number, action_id: string) -> number`:
  - Schedules a one-shot timer returning its unique numeric `timer_id`.
  - `action_id` must be non-empty after trimming.
  - `delay_ms` is clamped to `MAX_TIMER_DELAY_MS = 300,000 ms` (5 minutes).
  - Global limit across all plugins on the preview worker: `MAX_PENDING_TIMERS = 64` simultaneous pending timers (exceeding raises an error).
  - When due during an active preview session, Strata invokes `M.on_action(state, action_id, { timer_id = <timer_id> })` (and re-renders Tier 2 panels).
- `strata.timer.cancel(timer_id: number)`: cancels a pending timer owned by the calling plugin (no-op if unknown or already fired).
- **Session-end cleanup:** Closing a preview session, switching files, reloading, disabling, or encountering a runtime error cancels all pending timers for that plugin automatically.

### `strata.unix_http` (`api_version >= 3`)

- **Capability:** `"unix_http"` (requires `[unix_http]` policy in `manifest.toml`).
- Performs a strictly read-only HTTP/1.1 `GET` request over a manifest-allowlisted local Unix domain socket (`MAX_UNIX_HTTP_CALLS_PER_HOOK = 4` calls per sidebar or search hook invocation). Bound on the sidebar worker (`M.sidebar_items` and `M.on_sidebar_action`) and the search worker (`M.search`).

#### `strata.unix_http.get(request) -> UnixHttpResponse`

**Request table (`UnixHttpGetRequest`):**

| Field | Type | Required | Default / Rules |
| --- | --- | --- | --- |
| `socket` | `string` | Yes | Exact match against `[unix_http].allowed_sockets`. |
| `path` | `string` | Yes | Exact match against `[unix_http].allowed_paths`. It may not carry a query string: `?`, `#`, and `%` are rejected. |
| `query` | `{ [string]: string }` | No | Query parameters. Strata appends them after the path has matched the allowlist, as `?key=value&...` in byte order of the keys, percent-encoding every byte outside `A-Z a-z 0-9 - . _ ~` (a space becomes `%20`, UTF-8 is encoded byte by byte). At most `16` pairs (`MAX_UNIX_HTTP_QUERY_PAIRS`); keys `1..=64` B, values `<= 1,024` B, no control characters; the encoded suffix `<= 4,096` B. Keys and values must both be strings (use `tostring` for numbers); anything else raises an error before the request is sent. |
| `host` | `string` | No | Optional HTTP `Host` header (`hostname[:port]`, `1..=128` B, `[A-Za-z0-9._-]+`, port `1..=65535`; defaults to `"localhost"`). |
| `timeout_ms` | `number` | No | Default `2,000` ms, clamped to `100..=5,000` ms and further capped to the active hook's remaining wall-clock budget (down to `1` ms; fails immediately if 0 ms remain). Covers connect + write + read under a single deadline. |

**Return table (`UnixHttpResponse`):**

| Field | Type | Description |
| --- | --- | --- |
| `status` | `number` | HTTP status code (e.g. `200`, `403`, `404`). Redirects (`3xx`) are never followed; no HTTP-level retries are performed. |
| `body` | `string` | Lossy UTF-8 response body capped at `MAX_UNIX_HTTP_BODY_BYTES = 4 MiB` (trimmed on a valid UTF-8 boundary when truncated). `204`/`304` return `""` with `truncated = false`. |
| `truncated` | `boolean` | `true` if the response body exceeded the 4 MiB cap. |

**Transport hardening:** Opens the parent directory and connects to the socket leaf via `openat(..., O_PATH | O_NOFOLLOW)` + `S_IFSOCK` + `/proc/self/fd/<fd>` to eliminate symlink TOCTOU races. Sends fixed headers (`Accept-Encoding: identity`, `Connection: close`, `User-Agent: Strata-Plugin`), caps headers at `32 KiB` / `64` lines and chunked trailers at `8 KiB`, skips at most `2` interim `1xx` responses (rejecting `101 Switching Protocols`), and rejects conflicting `Content-Length` / `Transfer-Encoding` framing.

### `strata.json`

- **Capability:** None.
- `strata.json.decode(text: string) -> JsonValue`:
  - Streams JSON directly into Luau values without constructing an intermediate Rust DOM heap allocation.
  - Does **not** pause the CPU interrupt budget; checks CPU/wall-clock/cancellation budgets at entry, every `1,024` decoded values (`BUDGET_CHECK_INTERVAL`), and at exit.
  - Hard limits (raising catchable Luau errors on violation):
    - `MAX_JSON_INPUT_BYTES = 4 MiB` (`4,194,304` bytes)
    - `MAX_JSON_DEPTH = 32` container nesting levels
    - `MAX_JSON_VALUES = 200,000` decoded values per call
  - Semantics: rejects invalid UTF-8 and trailing non-whitespace; `null` decodes to `nil` (arrays containing `null` produce sparse 1-indexed Luau tables); duplicate object keys use last-wins (including overwriting with `null`); integers convert to Luau `number` (`f64`, exact up to $2^{53}$).

---

## 7. Luau Sandbox, Security & Resource Budgets

Every enabled plugin runs in its own dedicated Luau VM on Strata's background `strata-luau-worker` (preview plugins), `strata-luau-annotator` (annotation plugins), `strata-luau-sidebar` (sidebar plugins), or `strata-luau-search` (search plugins) thread:

| Mechanism | Exact Rule / Limit |
| --- | --- |
| **Standard library** | `StdLib::ALL_SAFE` (safe Luau libs: `base`, `table`, `string`, `math`, `bit32`, `utf8`, `buffer`, `coroutine`, safe `os` time functions, `vector`). |
| **Removed globals** | `debug`, `io`, `package`, `dofile`, `loadfile` are explicitly set to `nil` before freezing. |
| **VM sandbox freeze** | `lua.sandbox(true)` freezes global and standard library tables before plugin code executes. |
| **Sandboxed `require()`** | Relative-only inside the plugin's canonical directory. Accepts `"./mod"`, `"mod"`, `"mod.luau"`, `"sub/mod"`, or dot-separated `"sub.mod"` (resolved to `<rel>.luau` or `<rel>/init.luau`, chunk name `"@<module_name>.luau"`). Rejects NUL bytes, leading `/` or `\`, any `\` or `..`, and any symlink escaping the plugin directory. Caches module exports per VM with circular-require recursion protection. |
| **Memory cap** | **32 MiB** (`MEMORY_LIMIT_BYTES = 33,554,432`) per plugin VM. Exceeding isolates only that plugin into `PluginHealth::Error`. |
| **CPU & wall-clock budgets** | **2,000 ms** (`OPEN_INTERRUPT_BUDGET`) for module load, `M.preview`, and `M.open`.<br>**50 ms** (`RENDER_INTERRUPT_BUDGET`) for `M.can_preview`, `M.render`, `M.on_action`, `M.on_key`, `M.on_find`, `M.on_find_step`, `M.on_find_end`, `M.on_config_change`, and `M.on_close` *(auto re-renders after `on_action`/`on_key`/`on_find*` receive their own 50 ms budget)*.<br>**500 ms** CPU (`ANNOTATE_INTERRUPT_BUDGET`) + **10,000 ms** hard wall clock (`ANNOTATE_WALL_CLOCK_BUDGET`) + max **4** process spawns (`MAX_PROCESS_RUNS_PER_ANNOTATE`) for `M.annotate_directory`.<br>**500 ms** CPU (`SIDEBAR_INTERRUPT_BUDGET`) + **8,000 ms** hard wall clock (`SIDEBAR_WALL_CLOCK_BUDGET`) + max **4** Unix HTTP GET calls (`MAX_UNIX_HTTP_CALLS_PER_HOOK`) for `M.sidebar_items` and `M.on_sidebar_action`.<br>**500 ms** CPU (`SEARCH_INTERRUPT_BUDGET`) + **8,000 ms** hard wall clock (`SEARCH_WALL_CLOCK_BUDGET`) + max **4** Unix HTTP GET calls for `M.search`.<br>CPU budgets pause during synchronous host bridge I/O calls; wall-clock caps and `strata.json.decode` do not. |
| **`pcall` / `xpcall` abort propagation** | Both `pcall` and `xpcall` (including `xpcall`'s error handler) are wrapped so interrupt timeout and cancellation errors **cannot be caught or swallowed** by plugin code. |
| **Output size caps** | Turning one `M.preview` / `M.render` result into host data may read at most `1,000,000` table fields and array slots and copy at most `128 MiB` of strings and buffers. A table referenced from several places counts once per reference. Past either limit the hook fails with `plugin output is too large to display`. |
| **Nesting depth caps** | `ViewNode` tree: `MAX_NODE_DEPTH = 64` (errors when `depth > 64`).<br>`ActionRef.payload` JSON: `MAX_JSON_DEPTH = 32` (errors when `depth > 32`).<br>`object_list` settings schema: `MAX_SCHEMA_DEPTH = 4` (`object_list` allowed at depths `0..=2`, leaf fields up to depth `3`). |
| **Cancellation** | Navigating away or closing the preview sets an atomic cancellation flag checked by both the Luau interrupt hook and any running `bwrap` subprocess or Unix HTTP socket poll. Cancelled invocations clean up silently **without** marking the plugin as `Error`. |

---

## 8. Editor Tooling & Debugging

### Type checking with `types/strata.d.luau` & `luau-lsp`

Strata ships Luau type definitions at [`types/strata.d.luau`](../../types/strata.d.luau) covering `ui`, `ui.draw`, `strata`, `ViewNode`, `SimplePreview`, `PanelResult`, `PreviewPlugin<State>`, `DirectoryAnnotateCtx`, `DirectoryAnnotation`, `AnnotationsPlugin`, `SidebarRefreshCtx`, `SidebarSnapshot`, `SidebarActionCtx`, `SidebarActionResult`, `SidebarPlugin`, `SearchResult`, `SearchResults`, `SearchPlugin`, `UnixHttpGetRequest`, and `UnixHttpResponse`.

1. Begin every plugin file with `--!strict`.
2. Configure `luau-lsp` (VS Code, Neovim, Helix, etc.) to load the definition file:

```json
{
  "luau-lsp.types.definitionFiles": [
    "/path/to/strata/types/strata.d.luau"
  ]
}
```

3. Run static type checks from the command line:

```bash
luau-lsp analyze --platform=standard --definitions=types/strata.d.luau ~/.config/strata/plugins/acme.my-plugin/init.luau
```

### Hot-reload development loop

1. Create your plugin folder under `~/.config/strata/plugins/<plugin-id>/` (or click **Open plugins folder** in **Settings → Plugins**).
2. Open a matching file in Strata's preview drawer (or navigate into a matching folder / inspect the sidebar).
3. Save edits to `manifest.toml`, a `*.luau` file or a `locales/*.json` file — Strata debounces saves (40 ms), reloads the VM, updates any changed `[[settings_schema]]` controls in Settings, and refreshes open views automatically.

### Inspecting errors, tracebacks & logs

- **Preview drawer error card:** Displays the plugin name, error summary, selectable monospace stack traceback, **Copy traceback** (when a traceback is present), **Open Settings** (outside chooser mode), and **Show built-in preview** (when the error occurred in the pre-builtin pass).
- **Settings → Plugins:** Shows each plugin's `v<version>`, `API vN`, source (`Bundled` / `User`), health badge (`Active` / `Disabled` / `Error`), declared kinds, matchers/columns/sections, and capabilities. Selecting an errored plugin displays the full error message, scrollable traceback, **Copy traceback**, and a **Reload** button.
- **Tracing logs:** Launch Strata with structured debug logging to inspect `strata.log.*` output, discovery/manifest warnings, blocked image paths, auto-reload events, and sandbox diagnostics:

```bash
RUST_LOG=strata_luau=debug,strata_app::plugins=debug strata
```
