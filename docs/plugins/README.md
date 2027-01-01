# Strata Plugins

Strata supports sandboxed [Luau](https://luau.org/) (`.luau`) plugins that extend the file manager without risking host stability or privacy. Each plugin runs in an isolated Luau VM on a background worker thread with strict memory, CPU, wall-clock, and capability limits.

## Documentation in this section

| Guide | Audience | What it covers |
| --- | --- | --- |
| **[Plugin Walkthrough](walkthrough.md)** | New plugin authors | Step-by-step tutorial building a working `.luau` plugin from scratch—starting with a simple file preview, adding live-reloaded settings, upgrading to an interactive panel with `Ctrl+F` search and a 2D canvas chart, plus concise recipes for directory annotations, sidebar sections, and sandboxed CLI tools. |
| **[Luau Plugin Reference Guide](reference.md)** | All plugin authors | Complete, implementation-verified contract for `manifest.toml`, `plugins.toml`, every lifecycle hook, Tier 1 `ui.simple_preview`, Tier 2 `ui.*` & `ui.draw.*`, semantic color tokens, directory annotations, sidebar sections, every `strata.*` host API, and exact sandbox/resource limits. |

## What plugins can extend

A plugin declares one or more `kinds` in its `manifest.toml`:

- **File previews (`"preview"`, `api_version >= 1`):**
  - **Tier 1 (`ui.simple_preview`):** Fast structured metadata cards, badges, notices, action buttons, and an optional zoomable image viewport with no layout code required.
  - **Tier 2 (`M.open` + `M.render`):** Full declarative interactive panels with 26 UI primitives, custom 2D vector/pixel canvases (`ui.canvas`), keyboard navigation, timers, and native `Ctrl+F` find integration.
- **Directory & item annotations (`"annotations"`, `api_version >= 2`):**
  - Icon chips and status dots on files and folders, unified item dimming, Columns-view semantic name tinting, header indicator pills, and sortable List view columns (such as Git status).
- **Sidebar sections (`"sidebar"`, `api_version >= 3`):**
  - Collapsible sidebar lists with navigable URIs (`sftp://`, `smb://`, `file://`, and more), status badges, context-menu actions, optional periodic polling, and mounted network share deduplication.
- **Search providers (`"search"`, `api_version >= 4`):**
  - Adds a source to Ctrl+K that queries an external tool over a local Unix socket (via `capabilities = ["unix_http"]` and `[unix_http]`). The plugin runs only when the user searches with that source selected, never in the background; results may include an optional display location, a machine-readable target (page, line/column, or media time) opened in the preview, and a snippet.

### Plugins vs. Custom actions vs. Integrations

| Extension mechanism | Runs as | Best for |
| --- | --- | --- |
| **Luau Plugins** *(this section)* | Sandboxed `.luau` VM (`bwrap`-jailed subprocesses when opted in) | File previews, folder/item annotations, sortable columns, dynamic sidebar sections, and Ctrl+K search providers. |
| **[Custom actions](../custom-actions.md)** | Trusted local Python, Bash, or command scripts (unsandboxed) | Context-menu file operations and batch jobs that modify or transform files on disk. |
| **[External file providers](../file-providers.md)** | Opt-in host integrations from `integrations/` | Plugging external desktop services and devices into context menus and **Send to…**. |

## Where plugins live

Each plugin is a directory containing a `manifest.toml`, an entry script (default `init.luau`), any local helper `.luau` modules, and optionally [its translations](reference.md#translation-files):

```text
~/.config/strata/plugins/you.csv-inspector/
├── manifest.toml
├── init.luau
├── parser.luau    # loaded via require("./parser")
└── locales/       # optional translations, such as de.json
```

Strata discovers plugins from two tiers:

- **User plugins (`$XDG_CONFIG_HOME/strata/plugins/`, typically `~/.config/strata/plugins/`):** Off until you turn them on in **Settings → Plugins**, where each row lists what the plugin asks for. Turning one on records that list in `plugins.toml`; a plugin whose manifest later asks for more stays off, marked **New permissions**, until you turn it on again. A user plugin with the same `id` always overrides a bundled plugin. Changes to `manifest.toml`, `*.luau` files and `locales/*.json` here hot-reload automatically.
- **Bundled first-party plugins (`data/plugins/` in the repo, installed in `share/strata/plugins/` under the binary's prefix, such as `/usr/share/strata/plugins/` or `~/.local/share/strata/plugins/`):** Shipped with Strata. Every bundled plugin is off until you turn it on in **Settings → Plugins**; a manifest can set `default_enabled = true` to start on, and none of the shipped ones does.

Enable state, `override_builtin`, schema setting overrides, List column layout overrides, and sidebar section collapse states are stored separately from `settings.toml` in `$XDG_CONFIG_HOME/strata/plugins.toml`.

## Bundled first-party plugins

The five bundled plugins in [`data/plugins/`](../../data/plugins/) are also the best production examples to read alongside the [Reference Guide](reference.md):

| ID | Kind / Tier | `api_version` | Default | Capabilities | What it does |
| --- | --- | --- | --- | --- | --- |
| [`strata.git-status`](../../data/plugins/strata.git-status/) | Annotations | `2` | Disabled | `process` *(sandboxed `git`)* | Git branch header pill, status chips/dots, ignored-file dimming, configurable semantic hex colors, sortable `Git status` column, and clean repo badges in parent folders. |
| [`strata.font-preview`](../../data/plugins/strata.font-preview/) | Tier 1 preview | `1` | Disabled | `process` *(optional `magick`/`convert`)* | Previews `.ttf`, `.otf`, `.woff`, `.woff2`, and `font/*` files with a specimen render (pure-Luau RGBA fallback if ImageMagick or `bwrap` is absent). |
| [`strata.cert-preview`](../../data/plugins/strata.cert-preview/) | Tier 1 preview | `1` | Disabled | `process`, `clipboard` *(optional `openssl`)* | Previews `.pem`, `.crt`, `.cer`, `.der`, and X.509 certificates with a pure-Luau PEM/DER fallback. |
| [`strata.hex-inspector`](../../data/plugins/strata.hex-inspector/) | Tier 2 preview | `1` | Disabled | *(none — pure Luau)* | Paged hexadecimal/ASCII viewer for every file neither Strata nor another preview plugin can show, such as `.bin`, `.elf`, `.wasm`, or an unknown type, with a byte-frequency canvas histogram and `Ctrl+F` search. |
| [`strata.sqlite-preview`](../../data/plugins/strata.sqlite-preview/) | Tier 2 preview | `1` | Disabled | `process`, `clipboard` *(optional `sqlite3`)* | Interactive SQLite database browser for `.sqlite`, `.sqlite3`, `.db` with a pure-Luau header fallback. |

## Managing plugins in Settings

Open **Settings → Plugins** (<kbd>Ctrl</kbd>+<kbd>,</kbd>). One list holds every plugin: the ones on your computer, each with a switch, and the ones the [community list](#community-plugins) offers, each with **Install**. The plugins that are on when the page opens come first, then the rest by name.

Select a plugin name to open its details directly below the row. Select it again to close the drawer, or select another plugin to switch drawers. With the name focused, press **Enter** or **Space** to toggle the drawer.

- **Enable plugins:** Global master switch (`plugins_enabled` in `settings.toml`, default `true`) that enables or disables preview, annotation, sidebar, and search plugins live across all windows.
- **Folder and updates:** Opens the rows for the plugins folder and automatic updates. **Open plugins folder** jumps to `~/.config/strata/plugins/` (creating it if missing), and **Reload plugins** forces a full rediscovery across all roots.
- **Search plugins:** Narrows the list to the plugins whose name, description, ID, category, topics, or maintainer contain every word you type.
- **All / Installed / Updates:** Shows every plugin, only the ones on your computer, or only the ones with an update.
- **Categories:** Each plugin is filed under one of **Developer**, **Network**, **Media**, **Documents**, **Security**, **System**, or **Other**. A category's button shows how many of the listed plugins it holds, and narrows the list to them.
- **Topics:** A plugin's drawer lists up to five topics. Select one to see only the plugins that share it; select it again, or the topic above the list, to see all of them.
- **Where a plugin comes from:** **Bundled** plugins ship with Strata, are updated with it, and can only be turned off. **Local** plugins are the ones you put in the plugins folder yourself; Strata never updates or removes them. A plugin with neither badge was installed from the community list, and its drawer offers **Update**, **Go back**, and **Remove**.
- **Per-plugin details:** Inspect version, category, `API vN`, health (`Active` / `Disabled` / `Error`), declared kinds, matchers, columns/sections, and capabilities. Toggle individual plugins, toggle **Override built-in previews** for preview plugins, configure schema-generated settings, click **Reset to defaults**, or **Reload** a single plugin.
- **Error isolation:** If a plugin has an invalid manifest, throws a runtime error, exceeds its 32 MiB memory cap, or exceeds a CPU/wall-clock budget, only that plugin enters `Error` health. Select it in **Settings → Plugins** (or check the preview error card) to read and copy the full stack traceback.

## Community plugins

[lgse/strata-extras](https://github.com/lgse/strata-extras) collects plugins and integrations made by other people. To share yours, see its contribution guide.

Up to 1.5.0, Strata came with three entries that are now there: the plugin `strata.tailscale-sftp`, and the integrations KDE Connect and LocalSend. The plugin keeps its settings when you install it from the list. An integration that is already installed keeps working and is updated from the list. The plugin `strata.farbfeld-preview` is gone: with ImageMagick installed, Strata previews `.ff` images itself.

**Settings → Plugins** downloads the list from GitHub when you open the page, and shows its plugins among your own. A plugin's drawer says what it asks for and who maintains it. With **Check for updates automatically** off in **Settings → Updates**, the page downloads nothing by itself: it shows the last list it downloaded, if any, and **Load list** downloads it. **Reload list** downloads it again. If a download fails, the page says why and keeps showing the last list.

- **Install** downloads the plugin's files at the commit the list names, refuses them unless every file has the listed SHA-256 hash, and writes them to `~/.config/strata/plugins/<id>/`. The plugin stays off until you turn it on, like any other user plugin.
- An installed plugin's drawer offers **Update to …**, **Go back to …** (the version the last update replaced, kept in `~/.config/strata/plugins-previous/`) and **Remove**. Strata asks first if you edited the installed files. An update that asks for new permissions leaves the plugin off until you turn it on again.
- Once something from the list is installed, Strata also looks for updates whenever it checks for its own, under **Check for updates automatically** in **Settings → Updates** or with **Check now**. It downloads the list and compares it on your computer. A notice in the sidebar tells you once about each new set of updates, and the **Plugins** and **Integrations** pages show how many there are.
- **Update all** installs the updates that need no decision. One that asks for new permissions, or that would replace files you edited, stays listed for you to update by itself. A version you went back from is not counted and is left out too; **Update to …** on the plugin still installs it.
- **Install plugin updates automatically**, off by default, lets a check install those same plugin updates. It never installs a version you went back from. Integrations always wait for you.
- `.strata-install.json` in the plugin's directory records what was installed. A plugin without that file, or one that is a symbolic link, is yours: Strata never replaces or removes it.
- A plugin that needs a newer Strata is listed but cannot be installed.
- The list names each plugin's category and topics. A plugin's own `manifest.toml` cannot, as long as Strata 1.5 and older, which refuse a manifest with a key they do not know, may install it.

Community integrations are in **Settings → Integrations**, in one list with the installed ones. The page downloads the list as the Plugins page does, and has the same search field, filters, **Load list** and **Reload list**. Integrations run outside any sandbox, so **Install** first shows the command the integration runs and what it requires. The previous version is kept in `~/.config/strata/providers-previous/`.

## Editor setup & live reload

1. **Type checking:** Strata ships full Luau type definitions at [`types/strata.d.luau`](../../types/strata.d.luau). Start every `.luau` file with `--!strict` and configure `luau-lsp`:

   ```json
   {
     "luau-lsp.types.definitionFiles": [
       "/path/to/strata/types/strata.d.luau"
     ]
   }
   ```

   You can also check files from the command line:

   ```bash
   luau-lsp analyze --platform=standard --definitions=types/strata.d.luau ~/.config/strata/plugins/you.my-plugin/init.luau
   ```

2. **Live auto-reload:** Saving `manifest.toml`, a `*.luau` file or a `locales/*.json` file under `~/.config/strata/plugins/` automatically reloads that plugin (40 ms debounce) and refreshes any open preview drawer displaying it.
3. **Debug logging:** Run Strata with structured tracing to inspect `strata.log.*` calls, manifest warnings, blocked image paths, and reload events:

   ```bash
   RUST_LOG=strata_luau=debug,strata_app::plugins=debug strata
   ```

4. **Check before sharing:** `strata --check-plugin` reports, without opening a window, what would stop a plugin from loading before its code runs: manifest errors, a missing entry script or one that escapes the plugin directory, and an entry script or `.luau` file that does not compile (`.d.luau` definition files and hidden directories are skipped). It also reports each file in `locales/` that Strata would ignore. Add `--load` to then run the plugin's code as far as Strata does to load it, in the same sandbox and with the same limits, which finds errors it raises and a top-level `require` of a missing module. Nothing outside the sandbox answers there, so a plugin that reads a file or runs a program while loading fails the check. Each directory prints as `DIRECTORY: ok`, or as `DIRECTORY: PROBLEM` for each problem, and the exit status is non-zero when any has a problem; `--json` prints `[{"path", "ok", "problems"}]` for CI:

   ```bash
   strata --check-plugin --load ~/.config/strata/plugins/you.my-plugin
   ```

   A problem can quote the plugin: an error message it raises, or one of its file names. When CI checks a plugin it does not trust, it must not let that text act on the log it is printed in. In GitHub Actions, where a printed line can be a [workflow command](https://docs.github.com/en/actions/reference/workflows-and-actions/workflow-commands#stopping-and-starting-workflow-commands), stop workflow commands around the check and whatever prints its result.

Ready to build your first plugin? Continue to the **[Plugin Walkthrough](walkthrough.md)**, or dive straight into the **[Luau Plugin Reference Guide](reference.md)**.
