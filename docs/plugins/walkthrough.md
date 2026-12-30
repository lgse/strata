# Walkthrough: Build Your First Strata Plugin

This walkthrough takes you from an empty directory to a working, interactive `.luau` plugin running live inside Strata.

We will build **CSV Inspector** (`you.csv-inspector`), a pure-Luau plugin that previews `.csv` and `.tsv` files:

1. Start with a minimal **Tier 1 simple preview** (summary metadata, badges, and copyable rows).
2. Experience Strata's **live auto-reload** and error inspection workflow.
3. Add **user-configurable settings** that automatically render in **Settings → Plugins**.
4. Upgrade to a **Tier 2 interactive panel** with pagination, a view switcher, a 2D `ui.canvas` bar chart, `Ctrl+F` search, and a local helper module (`require("./parser")`).
5. Wrap up with short, copy-pasteable recipes for **directory annotations**, **sidebar sections**, and **sandboxed CLI tools**.

> **Need exact field names, limits, or every `ui.*` / `strata.*` function?** Keep the [Luau Plugin Reference Guide](reference.md) open alongside this walkthrough.

---

## Prerequisites

- **Strata** installed and running (with **Settings → Plugins → Enable plugins** turned on, which is the default).
- Any text editor. For autocompletion and static type checking, configure `luau-lsp` with Strata's [`types/strata.d.luau`](../../types/strata.d.luau) definition file (see [Editor setup](README.md#editor-setup--live-reload)).
- A sample `.csv` file to preview. You can create a quick test file anywhere, for example:

```bash
cat <<'EOF' > /tmp/sample-inventory.csv
sku,name,category,stock,notes
A-101,Mechanical Keyboard,Hardware,42,Hot-swappable switches
A-102,USB-C Hub,Hardware,18,7-in-1 aluminum
B-201,Linen Notebook,Stationery,0,Backordered
B-202,Fountain Pen,Stationery,15,
C-301,Desk Lamp,Lighting,7,Warm LED dimmable
EOF
```

---

## Step 1: Create the plugin folder and `manifest.toml`

User plugins live in `$XDG_CONFIG_HOME/strata/plugins/` (usually `~/.config/strata/plugins/`). Each plugin gets its own directory named after its ID.

Create the directory (or click **Settings → Plugins → Open plugins folder**):

```bash
mkdir -p ~/.config/strata/plugins/you.csv-inspector
```

Now create `~/.config/strata/plugins/you.csv-inspector/manifest.toml`:

```toml
id = "you.csv-inspector"
name = "CSV Inspector"
version = "0.1.0"
api_version = 3
description = "Inspects CSV and TSV files with column summaries and paged table rows."
entry = "init.luau"
kinds = ["preview"]
capabilities = []

[preview]
extensions = ["csv", "tsv"]
mime_types = ["text/csv", "text/tab-separated-values"]
priority = 10
override_builtin = true
```

A few details worth noticing right away:

- **`api_version = 3`** names the plugin API this plugin is written for. Strata accepts `1` to `4`; each version adds plugin kinds and capabilities (search plugins need `4`). Always declare it explicitly.
- **`capabilities = []`** requests no extra host permissions. Reading the currently previewed file via `strata.file.*` is always allowed automatically and scoped strictly to that single file.
- **`override_builtin = true`** tells Strata to run this plugin *before* its built-in previewer (because Strata already previews `.csv` and `.tsv` natively). For custom formats Strata does not recognize natively, leave `override_builtin = false` (the default) so your plugin runs only when the built-in previewer returns `Unsupported`. Users can always override this toggle per plugin in **Settings → Plugins**, or click **Show built-in preview** if a pre-builtin plugin errors.

---

## Step 2: Write a Tier 1 simple preview (`init.luau`)

Create `~/.config/strata/plugins/you.csv-inspector/init.luau`. Every Strata plugin entry script must return a module table `M`.

For a Tier 1 preview, implement `M.preview(ctx)` and return `ui.simple_preview({ ... })`—or return `nil` to decline the file and let Strata fall back to the next plugin or its built-in previewer:

```lua
--!strict

local M = {}

local function split_line(line: string, delim: string): { string }
	local fields: { string } = {}
	local start = 1
	local sep_len = #delim
	while true do
		local idx = string.find(line, delim, start, true)
		if not idx then
			table.insert(fields, string.sub(line, start))
			break
		end
		table.insert(fields, string.sub(line, start, idx - 1))
		start = idx + sep_len
	end
	return fields
end

local function detect_delimiter(file: PreviewFileInfo, first_line: string): string
	if file.extension and string.lower(file.extension) == "tsv" then
		return "\t"
	end
	local _, commas = string.gsub(first_line, ",", "")
	local _, tabs = string.gsub(first_line, "\t", "")
	return if tabs > commas then "\t" else ","
end

function M.preview(ctx: PreviewCtx): SimplePreview?
	local lines = strata.file.lines(200, 256 * 1024)
	if #lines == 0 then
		return nil -- fall back to Strata's built-in preview
	end

	local delim = detect_delimiter(ctx.file, lines[1])
	local headers = split_line(lines[1], delim)
	if #headers < 2 then
		return nil -- not structured tabular data; let the built-in viewer handle it
	end

	local data_rows = math.max(0, #lines - 1)
	local delim_name = if delim == "\t" then "TSV (tab)" else "CSV (comma)"

	local info: { InfoEntry } = {
		{ label = "FILE", value = ctx.file.name, copyable = true },
		{ label = "FORMAT", value = delim_name },
		{ label = "COLUMNS", value = string.format("%d (%s)", #headers, table.concat(headers, ", ")), copyable = true },
		{ label = "SAMPLED ROWS", value = tostring(data_rows), monospace = true },
	}

	local notices: { string } = {}
	if ctx.file.size > 256 * 1024 or #lines >= 200 then
		table.insert(notices, "Showing statistics from the first 200 lines / 256 KiB.")
	end

	return ui.simple_preview({
		header_details = { delim_name, string.format("%d cols", #headers), string.format("%d rows", data_rows) },
		badges = {
			{ label = if delim == "\t" then "TSV" else "CSV", tone = "accent" },
			{ label = string.format("%d columns", #headers), tone = "muted" },
		},
		info = info,
		notices = notices,
	})
end

return M
```

Notice two handy Tier 1 features here:

- Setting `copyable = true` on an `info` row adds a native copy button **without** needing the `"clipboard"` capability.
- Returning `nil` when a file is empty or single-column cleanly falls through to Strata's built-in preview instead of showing an error.

---

## Step 3: Test live with auto-reload

You do not need to restart Strata while developing:

1. Open Strata and navigate to `/tmp/` (or wherever you saved `sample-inventory.csv`).
2. Open **Settings → Plugins** (<kbd>Ctrl</kbd>+<kbd>,</kbd>). Strata has detected the new plugin in `~/.config/strata/plugins/` and lists **CSV Inspector** with `v0.1.0`, `API v3`, and `User`, switched off: a plugin you add runs nothing until you turn it on.
3. Turn **CSV Inspector** on and verify its health badge reads **Active**.
4. Select `sample-inventory.csv` and open the preview drawer. It renders your **CSV Inspector** summary card!
5. Try editing a badge label in `init.luau` and saving. Strata debounces file saves (40 ms), rebuilds the plugin's sandboxed VM, and refreshes the open preview drawer automatically.

> **Try triggering an error on purpose:** Temporarily add `error("test error")` at the top of `M.preview` and save. Strata isolates the failure to `you.csv-inspector`, shows a **Plugin error** card with the full monospace traceback and a **Show built-in preview** button, and marks the plugin **Error** in **Settings → Plugins**. Remove the `error(...)` line and save again—auto-reload recovers it immediately.

---

## Step 4: Add settings (`[defaults]` and `[[settings_schema]]`)

Hardcoded limits (`200` lines, auto-detected delimiter) are much nicer when users can tweak them live from **Settings → Plugins**.

Update `manifest.toml` to declare defaults and a declarative settings schema (we will also add `"clipboard"` to `capabilities` so we can add a **Copy header row** button in the next step):

```toml
id = "you.csv-inspector"
name = "CSV Inspector"
version = "0.2.0"
api_version = 3
description = "Inspects CSV and TSV files with column summaries and paged table rows."
entry = "init.luau"
kinds = ["preview"]
capabilities = ["clipboard"]

[preview]
extensions = ["csv", "tsv"]
mime_types = ["text/csv", "text/tab-separated-values"]
priority = 10
override_builtin = true

[defaults]
delimiter = "auto"
rows_per_page = 15
show_row_numbers = true
show_fill_chart = true

[[settings_schema]]
key = "delimiter"
label = "Delimiter"
description = "Column separator used when parsing files"
section = "Parsing"
type = "enum"
options = [
    { value = "auto", label = "Auto" },
    { value = "comma", label = "Comma" },
    { value = "tab", label = "Tab" },
]

[[settings_schema]]
key = "rows_per_page"
label = "Rows per page"
description = "Number of data rows shown on each page"
section = "Display"
type = "int"
min = 5
max = 50
step = 5
unit = "rows"

[[settings_schema]]
key = "show_row_numbers"
label = "Show row numbers"
section = "Display"
type = "bool"

[[settings_schema]]
key = "show_fill_chart"
label = "Show column fill chart"
description = "Render a 2D bar chart of non-empty cell percentages per column"
section = "Display"
type = "bool"
```

Save `manifest.toml` and check **Settings → Plugins → CSV Inspector**. The manifest now asks for `clipboard`, which you have not allowed yet, so Strata switches the plugin off and marks it **New permissions**. Turn it on again to allow it. The same happens whenever a manifest asks for more than you allowed: a new capability, another program or socket, or a wider process scope.

- `delimiter` (3 options) automatically renders as a native segmented control under **Parsing**.
- `rows_per_page` (`min = 5`, `max = 50`) automatically renders as a slider paired with a numeric input under **Display**.
- `show_row_numbers` and `show_fill_chart` render as toggle switches.
- Every field is automatically indexed in **Search settings**, and user edits are persisted to `~/.config/strata/plugins.toml` and merged over `[defaults]` before reaching `ctx.config`, `panel_ctx.config`, and `strata.config.get()`.

---

## Step 5: Upgrade to a Tier 2 interactive panel

Tier 1 (`M.preview`) is static metadata + image. When you want pagination, view-mode tabs, interactive buttons, custom 2D drawings, or `Ctrl+F` search inside the preview drawer, switch to **Tier 2** by implementing `M.open`, `M.render`, and `M.on_action`.

### 5.1 Extract a local helper module (`parser.luau`)

Larger plugins stay clean when you split parsing logic into local `.luau` modules and import them with `require("./parser")`. Create `~/.config/strata/plugins/you.csv-inspector/parser.luau`:

```lua
--!strict

export type ParsedTable = {
	delimiter: string,
	headers: { string },
	rows: { { string } },
	truncated: boolean,
}

local Parser = {}

-- Splits one RFC-4180-style delimited line (handles quoted fields and "" escapes).
local function parse_line(line: string, delim: string): { string }
	local fields: { string } = {}
	local len = #line
	local i = 1
	local sep_byte = string.byte(delim, 1)

	while i <= len do
		if string.byte(line, i) == 34 then -- '"'
			i += 1
			local parts: { string } = {}
			while i <= len do
				local b = string.byte(line, i)
				if b == 34 then
					if i < len and string.byte(line, i + 1) == 34 then
						table.insert(parts, '"')
						i += 2
					else
						i += 1
						break
					end
				else
					table.insert(parts, string.sub(line, i, i))
					i += 1
				end
			end
			table.insert(fields, table.concat(parts))
			if i <= len and string.byte(line, i) == sep_byte then
				i += 1
				if i > len then
					table.insert(fields, "")
				end
			end
		else
			local next_sep = string.find(line, delim, i, true)
			if not next_sep then
				table.insert(fields, string.sub(line, i))
				break
			end
			table.insert(fields, string.sub(line, i, next_sep - 1))
			i = next_sep + 1
			if i > len then
				table.insert(fields, "")
			end
		end
	end

	return fields
end

function Parser.choose_delimiter(mode: string, extension: string?, first_line: string): string
	if mode == "comma" then
		return ","
	elseif mode == "tab" then
		return "\t"
	end
	if extension and string.lower(extension) == "tsv" then
		return "\t"
	end
	local _, commas = string.gsub(first_line, ",", "")
	local _, tabs = string.gsub(first_line, "\t", "")
	return if tabs > commas then "\t" else ","
end

function Parser.parse(lines: { string }, delim: string, was_truncated: boolean): ParsedTable?
	if #lines == 0 then
		return nil
	end
	local headers = parse_line(lines[1], delim)
	if #headers < 2 then
		return nil
	end
	local rows: { { string } } = {}
	for r = 2, #lines do
		if lines[r] ~= "" then
			table.insert(rows, parse_line(lines[r], delim))
		end
	end
	return {
		delimiter = delim,
		headers = headers,
		rows = rows,
		truncated = was_truncated,
	}
end

return Parser
```

### 5.2 Implement the interactive panel (`init.luau`)

Now replace `~/.config/strata/plugins/you.csv-inspector/init.luau` with the Tier 2 panel. Notice how it:

- Uses **`M.open`** to parse the file once and return a `State` table.
- Uses **`M.render`** to return a `PanelResult` (`node`, `header_details`, `searchable = true`).
- Uses **`M.on_action`** to handle pagination, view-mode switching, and clipboard copy (automatically triggering a re-render).
- Uses **`M.on_find` / `M.on_find_step` / `M.on_find_end`** so pressing <kbd>Ctrl</kbd>+<kbd>F</kbd> in the preview drawer searches rows and jumps straight to the matching page!
- Uses **`M.on_config_change`** so tweaking settings in **Settings → Plugins** updates the open preview live.
- Uses **semantic color tokens** (`surface`, `surface_muted`, `surface_highlight`, `border_muted`, `text_base`, `text_muted`, `accent`) so it adapts to every Strata theme, light/dark mode, and Omarchy palette automatically.
- Puts `tooltip` **only** on icon-only buttons (`icon` set, `label` omitted), matching Strata's tooltip rule.

```lua
--!strict

local parser = require("./parser")

type ViewMode = "table" | "summary"

type State = {
	file: PreviewFileInfo,
	lines: { string },
	was_truncated: boolean,
	table_data: parser.ParsedTable,
	delimiter_mode: string,
	rows_per_page: number,
	show_row_numbers: boolean,
	show_fill_chart: boolean,
	view_mode: ViewMode,
	page: number,
	find_query: string?,
	find_matches: { number },
	find_index: number,
	copied_notice: boolean,
}

local MAX_LINES = 500
local MAX_BYTES = 512 * 1024

local M = {}

local function read_config(cfg: JsonObject): (string, number, boolean, boolean)
	local delim = if type(cfg["delimiter"]) == "string" then cfg["delimiter"] :: string else "auto"
	local rows = if type(cfg["rows_per_page"]) == "number"
		then math.max(5, math.min(50, math.floor(cfg["rows_per_page"] :: number)))
		else 15
	local show_nums = if type(cfg["show_row_numbers"]) == "boolean" then cfg["show_row_numbers"] :: boolean else true
	local show_chart = if type(cfg["show_fill_chart"]) == "boolean" then cfg["show_fill_chart"] :: boolean else true
	return delim, rows, show_nums, show_chart
end

local function total_pages(state: State): number
	if #state.table_data.rows == 0 then
		return 1
	end
	return math.max(1, math.ceil(#state.table_data.rows / state.rows_per_page))
end

local function clamp_page(state: State)
	local pages = total_pages(state)
	if state.page < 1 then
		state.page = 1
	elseif state.page > pages then
		state.page = pages
	end
end

local function compute_fill_rates(data: parser.ParsedTable): { number }
	local col_count = #data.headers
	local row_count = #data.rows
	local rates: { number } = {}
	for c = 1, col_count do
		local filled = 0
		for _, row in data.rows do
			local val = row[c]
			if val ~= nil and string.match(val, "%S") ~= nil then
				filled += 1
			end
		end
		rates[c] = if row_count > 0 then filled / row_count else 0
	end
	return rates
end

local function build_fill_chart(data: parser.ParsedTable, width: number): ViewNode
	local rates = compute_fill_rates(data)
	local count = math.min(#data.headers, 12)
	local chart_w = math.max(240, math.min(width - 32, 560))
	local row_h = 22
	local chart_h = math.max(40, count * row_h + 12)
	local label_w = 110
	local bar_max_w = math.max(60, chart_w - label_w - 56)

	local ops: { CanvasOp } = {
		ui.draw.rect({ x = 0, y = 0, width = chart_w, height = chart_h, fill = "surface", radius = 6 }),
	}

	for i = 1, count do
		local y = 8 + (i - 1) * row_h
		local pct = rates[i]
		local name = data.headers[i]
		local cut = utf8.offset(name, 14)
		if cut and cut <= #name then
			name = string.sub(name, 1, cut - 1) .. "…"
		end
		table.insert(ops, ui.draw.text({
			x = 8,
			y = y + 3,
			text = name,
			color = "text_muted",
			font_size = 11,
		}))
		table.insert(ops, ui.draw.rect({
			x = label_w,
			y = y + 4,
			width = bar_max_w,
			height = 12,
			fill = "surface_muted",
			radius = 3,
		}))
		local bar_w = math.max(2, math.floor(bar_max_w * pct))
		table.insert(ops, ui.draw.rect({
			x = label_w,
			y = y + 4,
			width = bar_w,
			height = 12,
			fill = if pct >= 0.99 then "success" elseif pct >= 0.5 then "accent" else "warning",
			radius = 3,
		}))
		table.insert(ops, ui.draw.text({
			x = label_w + bar_max_w + 8,
			y = y + 3,
			text = string.format("%d%%", math.floor(pct * 100 + 0.5)),
			color = "text_faint",
			font_size = 11,
		}))
	end

	return ui.canvas({
		key = "fill-chart",
		width = chart_w,
		height = chart_h,
		ops = ops,
		radius = 6,
		border_color = "border_muted",
		border_width = 1,
	})
end

function M.open(ctx: PreviewCtx): State?
	local lines = strata.file.lines(MAX_LINES, MAX_BYTES)
	if #lines == 0 then
		return nil
	end

	local delim_mode, rows_per_page, show_nums, show_chart = read_config(ctx.config)
	local delim = parser.choose_delimiter(delim_mode, ctx.file.extension, lines[1])
	local was_truncated = ctx.file.size > MAX_BYTES or #lines >= MAX_LINES
	local parsed = parser.parse(lines, delim, was_truncated)
	if not parsed then
		return nil
	end

	return {
		file = ctx.file,
		lines = lines,
		was_truncated = was_truncated,
		table_data = parsed,
		delimiter_mode = delim_mode,
		rows_per_page = rows_per_page,
		show_row_numbers = show_nums,
		show_fill_chart = show_chart,
		view_mode = "table",
		page = 1,
		find_query = nil,
		find_matches = {},
		find_index = 0,
		copied_notice = false,
	}
end

function M.render(state: State, panel_ctx: PanelCtx): PanelResult
	local data = state.table_data
	local pages = total_pages(state)
	local active_match_row = if state.find_index >= 1 then state.find_matches[state.find_index] else nil

	local toolbar = ui.row({
		gap = 8,
		padding = { v = 6, h = 10 },
		align = "center",
		bg = "surface_muted",
		border_color = "border_muted",
		border_width = 1,
		radius = 6,
	}, {
		ui.segmented({
			key = "view-mode",
			value = state.view_mode,
			options = {
				{ value = "table", label = "Table" },
				{ value = "summary", label = "Summary" },
			},
			on_change = "set_view_mode",
		}),
		ui.spacer(),
		ui.button({
			key = "copy-headers",
			icon = "strata-copy",
			variant = "ghost",
			tooltip = "Copy header row",
			on_press = "copy_headers",
		}),
		ui.button({ label = "Prev", disabled = state.page <= 1, on_press = "prev_page" }),
		ui.text(string.format("%d / %d", state.page, pages), { color = "text_muted", monospace = true }),
		ui.button({ label = "Next", disabled = state.page >= pages, on_press = "next_page" }),
	})

	local body_children: { ViewNode } = {}

	if state.copied_notice then
		table.insert(body_children, ui.badge("Copied headers to clipboard", { tone = "success" }))
	end

	if state.view_mode == "summary" then
		table.insert(body_children, ui.section_header("Dataset overview", { subtitle = state.file.name }))
		table.insert(body_children, ui.info_row("Columns", tostring(#data.headers), { monospace = true }))
		table.insert(body_children, ui.info_row("Loaded rows", tostring(#data.rows), { monospace = true }))
		table.insert(
			body_children,
			ui.info_row("Delimiter", if data.delimiter == "\t" then "Tab (\\t)" else "Comma (,)")
		)
		if state.show_fill_chart then
			table.insert(
				body_children,
				ui.section_header("Column fill rate", { subtitle = "Percentage of non-empty cells" })
			)
			table.insert(body_children, build_fill_chart(data, panel_ctx.viewport.width))
		end
	else
		local start_row = (state.page - 1) * state.rows_per_page + 1
		local end_row = math.min(#data.rows, start_row + state.rows_per_page - 1)

		local header_cells: { ViewNode } = {}
		if state.show_row_numbers then
			table.insert(header_cells, ui.text("#", { width = 36, color = "text_faint", font_weight = "semibold", monospace = true }))
		end
		for _, h in data.headers do
			table.insert(header_cells, ui.text(h, { flex = 1, min_width = 80, color = "text_strong", font_weight = "semibold", ellipsize = true }))
		end
		table.insert(body_children, ui.row({
			gap = 8,
			padding = { v = 6, h = 8 },
			bg = "surface_muted",
			radius = 4,
		}, header_cells))

		for r = start_row, end_row do
			local row = data.rows[r]
			local is_match = active_match_row == r
			local cells: { ViewNode } = {}
			if state.show_row_numbers then
				table.insert(cells, ui.text(tostring(r), { width = 36, color = "text_faint", monospace = true }))
			end
			for c = 1, #data.headers do
				local cell = row[c] or ""
				table.insert(cells, ui.text(cell, {
					flex = 1,
					min_width = 80,
					color = if cell == "" then "text_faint" else "text_base",
					selectable = true,
					ellipsize = true,
				}))
			end
			table.insert(body_children, ui.row({
				key = "row-" .. tostring(r),
				gap = 8,
				padding = { v = 4, h = 8 },
				bg = if is_match then "surface_highlight" elseif r % 2 == 0 then "surface" else "transparent",
				radius = 4,
			}, cells))
		end
	end

	local delim_tag = if data.delimiter == "\t" then "TSV" else "CSV"
	return {
		node = ui.col({ flex = 1, gap = 8, padding = 10 }, {
			toolbar,
			ui.scroll({ key = "csv-body", axis = "both", flex = 1 }, {
				ui.col({ gap = 4 }, body_children),
			}),
		}),
		header_details = {
			delim_tag,
			string.format("%d cols", #data.headers),
			string.format("%d rows", #data.rows),
		},
		searchable = true,
	}
end

function M.on_action(state: State, action_id: string, payload: JsonValue?)
	state.copied_notice = false
	if action_id == "prev_page" and state.page > 1 then
		state.page -= 1
	elseif action_id == "next_page" and state.page < total_pages(state) then
		state.page += 1
	elseif action_id == "set_view_mode" and type(payload) == "table" then
		local value = (payload :: { [string]: any }).value
		if value == "table" or value == "summary" then
			state.view_mode = value
		end
	elseif action_id == "copy_headers" then
		strata.clipboard.copy(table.concat(state.table_data.headers, state.table_data.delimiter))
		state.copied_notice = true
	end
end

local function jump_to_match(state: State)
	local row_idx = state.find_matches[state.find_index]
	if row_idx then
		state.view_mode = "table"
		state.page = math.floor((row_idx - 1) / state.rows_per_page) + 1
		clamp_page(state)
	end
end

function M.on_find(state: State, query: string): FindStatus?
	state.find_matches = {}
	state.find_index = 0
	if query == "" then
		state.find_query = nil
		return { current = nil, total = 0 }
	end

	local needle = string.lower(query)
	state.find_query = needle
	for r, row in state.table_data.rows do
		for _, cell in row do
			if string.find(string.lower(cell), needle, 1, true) then
				table.insert(state.find_matches, r)
				break
			end
		end
	end

	if #state.find_matches > 0 then
		state.find_index = 1
		jump_to_match(state)
		return { current = 1, total = #state.find_matches }
	end
	return { current = nil, total = 0 }
end

function M.on_find_step(state: State, forward: boolean): FindStatus?
	local total = #state.find_matches
	if total == 0 then
		return { current = nil, total = 0 }
	end
	if forward then
		state.find_index = (state.find_index % total) + 1
	else
		state.find_index = ((state.find_index - 2) % total) + 1
	end
	jump_to_match(state)
	return { current = state.find_index, total = total }
end

function M.on_find_end(state: State)
	state.find_query = nil
	state.find_matches = {}
	state.find_index = 0
end

function M.on_config_change(state: State, config: JsonObject)
	local delim_mode, rows_per_page, show_nums, show_chart = read_config(config)
	state.rows_per_page = rows_per_page
	state.show_row_numbers = show_nums
	state.show_fill_chart = show_chart

	if delim_mode ~= state.delimiter_mode then
		state.delimiter_mode = delim_mode
		local delim = parser.choose_delimiter(delim_mode, state.file.extension, state.lines[1])
		local parsed = parser.parse(state.lines, delim, state.was_truncated)
		if parsed then
			state.table_data = parsed
		end
	end
	clamp_page(state)
end

return M
```

Save both files and try your upgraded plugin in Strata:

- Click **Table / Summary** to switch views and see the `ui.canvas` column fill chart.
- Press <kbd>Ctrl</kbd>+<kbd>F</kbd> in the preview drawer, type `Backordered`, and press <kbd>Enter</kbd> to jump directly to and highlight the matching row.
- Click the copy icon button to copy the header row using `"clipboard"`.
- Open **Settings → Plugins → CSV Inspector**, drag **Rows per page** or toggle **Show row numbers**, and watch the preview update live.

---

## Step 6: Beyond previews — Annotations, Sidebar & Search plugins

Preview plugins are only one of four plugin kinds. Directory annotations, sidebar sections, and search providers use the exact same folder layout, `manifest.toml`, `[[settings_schema]]`, and auto-reload loop. Like every plugin you add, each one runs only after you turn it on in **Settings → Plugins**.

### Recipe A: Directory annotations plugin (`api_version >= 2`)

This plugin highlights backup files (`.bak`, `.tmp`) inside any project containing a `Makefile` or `Cargo.toml`, adds a **Project** header pill, dims backup files, and exposes a sortable **Role** column in List view.

`~/.config/strata/plugins/you.backup-marker/manifest.toml`:

```toml
id = "you.backup-marker"
name = "Backup Marker"
version = "0.1.0"
api_version = 3
description = "Dims .bak and .tmp files inside project folders and adds a sortable Role column."
kinds = ["annotations"]

[annotations]
priority = 10
ancestor_markers = ["Makefile", "Cargo.toml"]

[[annotations.columns]]
id = "role"
title = "Role"
width = 100
min_width = 64
sortable = true
default_sort_dir = "asc"
default_sort_rank = 50
auto_show = true
default_after = "name"
```

`~/.config/strata/plugins/you.backup-marker/init.luau`:

```lua
--!strict

local M = {}

function M.annotate_directory(ctx: DirectoryAnnotateCtx): DirectoryAnnotation?
	if not ctx.scope_root then
		return { active = false, items = {} }
	end

	local items: { [string]: ItemAnnotation } = {}
	for _, entry in ctx.entries do
		if not entry.is_dir then
			local tail = string.lower(string.sub(entry.name, -4))
			if tail == ".bak" or tail == ".tmp" then
				items[entry.name] = {
					badge = { tone = "muted", style = "dot" },
					dimmed = true,
					cells = {
						role = { text = "Backup", tone = "muted", muted = true, sort_rank = 90 },
					},
					a11y_label = "Backup file",
				}
			end
		end
	end

	return {
		active = true,
		header_badges = {
			{ id = "workspace", text = "Project", icon = "strata-folder", tone = "neutral" },
		},
		items = items,
	}
end

return M
```

> For a full production example with `strata.process.run`, `scope = "ancestor_root"`, `scope_epoch` caching, `watch_root_paths`, and customizable hex color settings, inspect [`data/plugins/strata.git-status/`](../../data/plugins/strata.git-status/).

### Recipe B: Sidebar section plugin (`api_version >= 3`)

This plugin adds a collapsible **SERVERS** section to Strata's sidebar driven by a user-editable `object_list` setting in **Settings → Plugins**, with one-click `sftp://` navigation and a **Copy address** context-menu action.

`~/.config/strata/plugins/you.quick-servers/manifest.toml`:

```toml
id = "you.quick-servers"
name = "Quick Servers"
version = "0.1.0"
api_version = 3
description = "Adds a configurable list of SFTP servers to the sidebar."
kinds = ["sidebar"]
capabilities = ["clipboard"]

[sidebar]
priority = 20

[[sidebar.sections]]
id = "servers"
title = "SERVERS"
default_collapsed = false
hide_when_empty = false
claim_mounted_shares = true

[defaults]
servers = []

[[settings_schema]]
key = "servers"
label = "SFTP servers"
description = "Servers displayed in the SERVERS sidebar section"
section = "Servers"
type = "object_list"
item_fields = [
    { key = "label", label = "Name", type = "string", placeholder = "Build box" },
    { key = "host", label = "Host", type = "string", placeholder = "192.168.1.50" },
    { key = "user", label = "Username", type = "string", placeholder = "deploy" },
]
```

`~/.config/strata/plugins/you.quick-servers/init.luau`:

```lua
--!strict

local M = {}

function M.sidebar_items(_ctx: SidebarRefreshCtx): SidebarSnapshot?
	local raw = strata.config.get("servers")
	local items: { SidebarItem } = {}

	if type(raw) == "table" then
		for idx, entry in raw :: { any } do
			if type(entry) == "table" then
				local host = if type(entry.host) == "string" then string.match(entry.host, "^%s*(.-)%s*$") else ""
				if host and host ~= "" then
					local user = if type(entry.user) == "string" then string.match(entry.user, "^%s*(.-)%s*$") else ""
					local raw_label = if type(entry.label) == "string"
						then string.match(entry.label, "^%s*(.-)%s*$")
						else ""
					local label = if raw_label and raw_label ~= "" then raw_label else host
					local uri = if user and user ~= ""
						then string.format("sftp://%s@%s/", user, host)
						else string.format("sftp://%s/", host)

					table.insert(items, {
						id = string.format("srv:%d", idx),
						label = label,
						subtitle = uri,
						icon = "terminal",
						uri = uri,
						actions = {
							{ id = "open", label = "Connect", icon = "network", kind = "open_uri", uri = uri },
							{ id = "copy", label = "Copy address", icon = "copy", kind = "copy_text", text = uri },
						},
					})
				end
			end
		end
	end

	return {
		sections = {
			{
				id = "servers",
				empty_text = "Add servers in Settings → Plugins",
				items = items,
			},
		},
	}
end

return M
```

> Remember: `M.sidebar_items` cannot call `strata.clipboard.copy` directly (to prevent background clipboard hijacking). Use declarative `kind = "copy_text"` actions or return `copy_text` from user-initiated `M.on_sidebar_action`. For a full Unix-socket LocalAPI example, inspect [`strata.tailscale-sftp`](https://github.com/lgse/strata-extras/tree/main/plugins/strata.tailscale-sftp) in the community list.

---

## Step 7: Calling external CLI tools safely (`strata.process.run`)

If your plugin needs an external decoder or CLI tool (for example `jq`, `exiftool`, `openssl`, `magick`, or `git`):

1. Add `"process"` to `capabilities` in `manifest.toml`.
2. Add a `[process]` allowlist naming every program the plugin may run. It is required: a manifest with the `process` capability and no program list is refused.

   ```toml
   [process]
   scope = "active_file"
   allowed_programs = ["jq"]
   ```

3. Use the `"{file}"` placeholder in `args`—Strata binds only the active preview file read-only at `/input/<sanitized_name>` inside `bwrap` and rewrites `"{file}"` automatically.
4. Always wrap `strata.process.run` in `pcall(...)` so your plugin degrades gracefully when `bwrap` or the CLI tool is not installed:

```lua
local ok, out = pcall(strata.process.run, {
	program = "jq",
	args = { "-r", "keys | join(\", \")", "{file}" },
	timeout_ms = 2000,
})
if ok and not out.timed_out and out.exit_code == 0 then
	strata.log.info("Top-level keys: " .. out.stdout)
else
	-- Fall back to pure-Luau parsing (e.g., strata.json.decode)
end
```

---

## Step 8: Checklist before sharing your plugin

- [ ] Starts every `.luau` file with `--!strict` and passes `luau-lsp analyze --platform=standard --definitions=types/strata.d.luau`.
- [ ] Requests only the minimum `capabilities` needed (`strata.file.*` and `copyable = true` info rows need none).
- [ ] Returns `nil` cleanly from `M.preview` / `M.open` / `M.can_preview` when a file does not match your format.
- [ ] Styles UI chrome with semantic color tokens (never hardcoded hex colors) and tests both light and dark Strata themes.
- [ ] Uses `tooltip` only on icon-only `ui.button` controls.
- [ ] Assigns stable `key` strings to inputs, scroll regions, canvases, and list rows so focus and scroll state survive re-renders.
- [ ] Wraps `strata.process.run` / `strata.unix_http.get` calls in `pcall(...)` with clean fallbacks.

Continue to the **[Luau Plugin Reference Guide](reference.md)** for the complete manifest, UI, host API, and sandbox specification.
