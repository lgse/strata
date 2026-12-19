--!strict

type ViewMode = "hex" | "ascii" | "both"
type ExtraColumn = "none" | "decimal" | "octal" | "binary"

type HexState = {
	file_size: number,
	page: number,
	offset: number,
	bytes_per_row: number,
	rows_per_page: number,
	uppercase_hex: boolean,
	extra_column: ExtraColumn,
	show_histogram: boolean,
	view_mode: ViewMode,
	page_buf: buffer,
	find_query: string?,
	find_matches: { number },
	find_index: number,
}

type DumpColumns = {
	offsets: string,
	hex: string,
	extra: string?,
	extra_label: string?,
	ascii: string,
}

local M = {}

-- Fills the %{name} placeholders of a translated message.
local function fill(message: string, values: { [string]: string | number }): string
	local filled = string.gsub(message, "%%{([%w_]+)}", function(name: string): string
		local value = values[name]
		return if type(value) == "number" then string.format("%d", value) else (value or "%{" .. name .. "}")
	end)
	return filled
end

local function parse_bytes_per_row(cfg: JsonObject): number
	local raw = cfg["bytes_per_row"]
	local n = if type(raw) == "string" then tonumber(raw) elseif type(raw) == "number" then raw else 16
	if n == 8 or n == 16 or n == 32 then
		return n
	end
	return 16
end

local function parse_rows_per_page(cfg: JsonObject): number
	local raw = cfg["rows_per_page"]
	if type(raw) == "number" then
		local clamped = math.max(16, math.min(128, math.floor(raw)))
		return clamped
	end
	return 32
end

local function parse_bool(cfg: JsonObject, key: string, default: boolean): boolean
	local raw = cfg[key]
	if type(raw) == "boolean" then
		return raw
	end
	return default
end

local function parse_extra_column(cfg: JsonObject): ExtraColumn
	local raw = cfg["extra_column"]
	if raw == "decimal" or raw == "octal" or raw == "binary" or raw == "none" then
		return raw
	end
	return "none"
end

local function page_byte_count(state: HexState): number
	return state.bytes_per_row * state.rows_per_page
end

local function total_pages(state: HexState): number
	if state.file_size <= 0 then
		return 1
	end
	return math.max(1, math.ceil(state.file_size / page_byte_count(state)))
end

local function extract_string_payload(payload: JsonValue?): string?
	if type(payload) == "string" then
		return payload
	end
	if type(payload) == "table" then
		local val = (payload :: { [string]: any }).value
		if type(val) == "string" then
			return val
		end
	end
	return nil
end

local function load_current_page(state: HexState)
	local pages = total_pages(state)
	if state.page < 1 then
		state.page = 1
	elseif state.page > pages then
		state.page = pages
	end
	state.offset = (state.page - 1) * page_byte_count(state)
	if state.file_size <= 0 then
		state.page_buf = buffer.create(0)
		return
	end
	local ok, data = pcall(strata.file.read_bytes, state.offset, page_byte_count(state))
	if ok and data then
		state.page_buf = data
	else
		state.page_buf = buffer.create(0)
	end
end

-- Parses hex byte patterns such as "7f 45 4c 46" or "0xdeadbeef" into a byte string.
local function try_parse_hex_pattern(query: string): string?
	local trimmed = string.gsub(query, "^%s+", "")
	trimmed = string.gsub(trimmed, "%s+$", "")
	if #trimmed < 2 then
		return nil
	end

	local explicit_hex = false
	if string.sub(trimmed, 1, 2) == "0x" or string.sub(trimmed, 1, 2) == "0X" then
		trimmed = string.sub(trimmed, 3)
		explicit_hex = true
	end

	local compact = string.gsub(trimmed, "%s+", "")
	if #compact < 2 or (#compact % 2) ~= 0 then
		return nil
	end
	if not string.match(compact, "^[0-9a-fA-F]+$") then
		return nil
	end
	-- Require 0x prefix, whitespace-separated pairs, or >= 2 byte pairs to avoid matching short ASCII tokens.
	if not explicit_hex and not string.find(trimmed, "%s") and #compact < 4 then
		return nil
	end

	local chars: { string } = {}
	for i = 1, #compact, 2 do
		local b = tonumber(string.sub(compact, i, i + 1), 16)
		if not b then
			return nil
		end
		table.insert(chars, string.char(b))
	end
	return table.concat(chars)
end

local function compute_find_matches(buf: buffer, query: string): { number }
	local len = buffer.len(buf)
	if len == 0 or #query == 0 then
		return {}
	end

	local raw = buffer.readstring(buf, 0, len)
	local found_set: { [number]: boolean } = {}
	local offsets: { number } = {}

	local function add_offset(zero_based: number)
		if not found_set[zero_based] then
			found_set[zero_based] = true
			table.insert(offsets, zero_based)
		end
	end

	local hex_bytes = try_parse_hex_pattern(query)
	if hex_bytes and #hex_bytes > 0 then
		local pos = 1
		while pos <= len do
			local idx = string.find(raw, hex_bytes, pos, true)
			if not idx then
				break
			end
			add_offset(idx - 1)
			pos = idx + 1
		end
	end

	local lower_raw = string.lower(raw)
	local lower_q = string.lower(query)
	local pos = 1
	while pos <= len do
		local idx = string.find(lower_raw, lower_q, pos, true)
		if not idx then
			break
		end
		add_offset(idx - 1)
		pos = idx + 1
	end

	table.sort(offsets)
	return offsets
end

local function refresh_find(state: HexState): FindStatus?
	local q = state.find_query
	if not q or #q == 0 then
		state.find_matches = {}
		state.find_index = 0
		return { total = 0 }
	end
	state.find_matches = compute_find_matches(state.page_buf, q)
	if #state.find_matches > 0 then
		state.find_index = 1
		return { current = 1, total = #state.find_matches }
	end
	state.find_index = 0
	return { total = 0 }
end

local function compute_histogram(buf: buffer): ({ number }, number)
	local buckets: { number } = {}
	for i = 1, 16 do
		buckets[i] = 0
	end
	local byte_counts: { [number]: number } = {}
	local len = buffer.len(buf)
	for i = 0, len - 1 do
		local b = buffer.readu8(buf, i)
		local bucket = math.floor(b / 16) + 1
		buckets[bucket] += 1
		byte_counts[b] = (byte_counts[b] or 0) + 1
	end

	local entropy = 0.0
	if len > 0 then
		local log2 = math.log(2)
		for _, count in byte_counts do
			local p = count / len
			entropy -= p * (math.log(p) / log2)
		end
	end
	return buckets, entropy
end

local function build_histogram_view(buf: buffer): ViewNode
	local buckets, entropy = compute_histogram(buf)
	local max_count = 1
	for i = 1, 16 do
		if buckets[i] > max_count then
			max_count = buckets[i]
		end
	end

	local canvas_w = 320
	local canvas_h = 54
	local pad_x = 8
	local pad_y = 6
	local chart_w = canvas_w - pad_x * 2
	local chart_h = canvas_h - pad_y * 2
	local slot_w = chart_w / 16
	local bar_w = math.max(4, slot_w - 3)

	local ops: { CanvasOp } = {
		ui.draw.rect({
			x = 0,
			y = 0,
			width = canvas_w,
			height = canvas_h,
			fill = "surface_muted",
			radius = 6,
		}),
		ui.draw.line({
			x1 = pad_x,
			y1 = canvas_h - pad_y,
			x2 = canvas_w - pad_x,
			y2 = canvas_h - pad_y,
			stroke = "border_muted",
			stroke_width = 1,
		}),
	}

	for i = 1, 16 do
		local ratio = buckets[i] / max_count
		local bar_h = if buckets[i] > 0 then math.max(3, ratio * chart_h) else 1
		local x = pad_x + (i - 1) * slot_w + 1.5
		local y = canvas_h - pad_y - bar_h
		table.insert(
			ops,
			ui.draw.rect({
				x = x,
				y = y,
				width = bar_w,
				height = bar_h,
				fill = if buckets[i] > 0 then "accent" else "border_muted",
				radius = 2,
			})
		)
	end

	local tone: BadgeTone = if entropy >= 7.2 then "warning" elseif entropy >= 4.0 then "accent" else "muted"

	return ui.col({ gap = 6, padding = { v = 8, h = 10 }, bg = "surface", border_color = "border_muted", border_width = 1, radius = 6 }, {
		ui.row({ align = "center", gap = 8 }, {
			ui.text(strata.i18n.tr("Byte Distribution (0x00–0xFF)"), {
				color = "text_muted",
				font_weight = "semibold",
			}),
			ui.spacer(1),
			ui.badge(
				fill(strata.i18n.tr("Entropy %{value} b/B"), { value = string.format("%.2f", entropy) }),
				{ tone = tone }
			),
		}),
		ui.canvas({
			width = canvas_w,
			height = canvas_h,
			ops = ops,
		}),
	})
end

local function format_binary_byte(b: number): string
	local bits = table.create(8, "0")
	local v = b
	for i = 8, 1, -1 do
		if (v % 2) == 1 then
			bits[i] = "1"
		end
		v = math.floor(v / 2)
	end
	return table.concat(bits)
end

local function format_extra_byte(b: number, kind: ExtraColumn): string
	if kind == "decimal" then
		return string.format("%3d", b)
	elseif kind == "octal" then
		return string.format("%03o", b)
	else
		return format_binary_byte(b)
	end
end

local function extra_column_label(kind: ExtraColumn): string?
	if kind == "decimal" then
		return strata.i18n.tr("DECIMAL")
	elseif kind == "octal" then
		return strata.i18n.tr("OCTAL")
	elseif kind == "binary" then
		return strata.i18n.tr("BINARY")
	end
	return nil
end

local function format_columns(state: HexState): DumpColumns?
	local len = buffer.len(state.page_buf)
	if len == 0 then
		return nil
	end

	local bpr = state.bytes_per_row
	local addr_fmt = if state.uppercase_hex then "%08X" else "%08x"
	local byte_fmt = if state.uppercase_hex then "%02X" else "%02x"
	local active_match: number? = if state.find_index >= 1 and state.find_index <= #state.find_matches
		then state.find_matches[state.find_index]
		else nil

	local offset_lines: { string } = {}
	local hex_lines: { string } = {}
	local extra_lines: { string } = {}
	local ascii_lines: { string } = {}
	local want_extra = state.extra_column ~= "none"

	local row_start = 0
	while row_start < len do
		local row_end = math.min(len, row_start + bpr)
		local marker = if active_match and active_match >= row_start and active_match < row_end
			then ">"
			else " "
		table.insert(offset_lines, marker .. string.format(addr_fmt, state.offset + row_start))

		local hex_parts: { string } = {}
		local extra_parts: { string } = {}
		local ascii_parts: { string } = {}

		for col = 0, bpr - 1 do
			if col > 0 and (col % 8) == 0 then
				table.insert(hex_parts, "")
			end
			local idx = row_start + col
			if idx < row_end then
				local b = buffer.readu8(state.page_buf, idx)
				table.insert(hex_parts, string.format(byte_fmt, b))
				if want_extra then
					table.insert(extra_parts, format_extra_byte(b, state.extra_column))
				end
				if b >= 32 and b <= 126 then
					table.insert(ascii_parts, string.char(b))
				else
					table.insert(ascii_parts, ".")
				end
			else
				table.insert(hex_parts, "  ")
				table.insert(ascii_parts, " ")
			end
		end

		table.insert(hex_lines, table.concat(hex_parts, " "))
		if want_extra then
			table.insert(extra_lines, table.concat(extra_parts, " "))
		end
		table.insert(ascii_lines, table.concat(ascii_parts))

		row_start += bpr
	end

	return {
		offsets = table.concat(offset_lines, "\n"),
		hex = table.concat(hex_lines, "\n"),
		extra = if want_extra then table.concat(extra_lines, "\n") else nil,
		extra_label = extra_column_label(state.extra_column),
		ascii = table.concat(ascii_lines, "\n"),
	}
end

local function build_dump_column(key: string, heading: string, content: string, color: string): ViewNode
	return ui.col({ key = key, gap = 6, align = "start" }, {
		ui.text(heading, {
			color = "text_muted",
			font_size = 11,
			font_weight = "semibold",
			monospace = true,
			wrap = false,
		}),
		ui.text(content, {
			key = key .. "-text",
			color = color,
			monospace = true,
			selectable = true,
			wrap = false,
		}),
	})
end

local function build_split_dump(state: HexState): ViewNode
	local cols = format_columns(state)
	if not cols then
		return ui.text(strata.i18n.tr("(no bytes in page)"), { color = "text_muted", monospace = true, padding = 12 })
	end

	local row_children: { ViewNode } = {
		build_dump_column("hex-col-offset", " " .. strata.i18n.tr("OFFSET"), cols.offsets, "text_muted"),
	}

	if state.view_mode == "hex" or state.view_mode == "both" then
		table.insert(row_children, ui.separator({ vertical = true }))
		table.insert(row_children, build_dump_column("hex-col-hex", "HEX", cols.hex, "text_base"))
	end

	if cols.extra and cols.extra_label then
		table.insert(row_children, ui.separator({ vertical = true }))
		table.insert(row_children, build_dump_column("hex-col-extra", cols.extra_label, cols.extra, "text_base"))
	end

	if state.view_mode == "ascii" or state.view_mode == "both" then
		table.insert(row_children, ui.separator({ vertical = true }))
		table.insert(row_children, build_dump_column("hex-col-ascii", "ASCII", cols.ascii, "text_base"))
	end

	return ui.row({
		key = "hex-columns",
		gap = 12,
		padding = 10,
		align = "stretch",
		bg = "surface",
		border_color = "border_muted",
		border_width = 1,
		radius = 8,
	}, row_children)
end

function M.open(ctx: PreviewCtx): HexState?
	local state: HexState = {
		file_size = ctx.file.size,
		page = 1,
		offset = 0,
		bytes_per_row = parse_bytes_per_row(ctx.config),
		rows_per_page = parse_rows_per_page(ctx.config),
		uppercase_hex = parse_bool(ctx.config, "uppercase_hex", true),
		extra_column = parse_extra_column(ctx.config),
		show_histogram = parse_bool(ctx.config, "show_histogram", true),
		view_mode = "both",
		page_buf = buffer.create(0),
		find_query = nil,
		find_matches = {},
		find_index = 0,
	}
	load_current_page(state)
	return state
end

function M.render(state: HexState, _panel_ctx: PanelCtx): PanelResult
	local pages = total_pages(state)
	local off_fmt = if state.uppercase_hex then "0x%08X" else "0x%08x"
	local page_label = fill(strata.i18n.tr("Page %{page} / %{pages}"), { page = state.page, pages = pages })
		.. " · "
		.. string.format(off_fmt, state.offset)

	local toolbar = ui.row({
		gap = 8,
		padding = { v = 6, h = 10 },
		align = "center",
		bg = "surface_muted",
		border_color = "border_muted",
		border_width = 1,
	}, {
		ui.button({
			label = strata.i18n.tr("Start"),
			variant = "ghost",
			disabled = state.page <= 1,
			on_press = "jump_start",
		}),
		ui.button({
			label = strata.i18n.tr("Prev"),
			disabled = state.page <= 1,
			on_press = "prev_page",
		}),
		ui.text(page_label, { color = "text_muted", monospace = true }),
		ui.button({
			label = strata.i18n.tr("Next"),
			disabled = state.page >= pages,
			on_press = "next_page",
		}),
		ui.spacer(1),
		ui.segmented({
			value = state.view_mode,
			options = {
				{ value = "hex", label = "Hex" },
				{ value = "ascii", label = "ASCII" },
				{ value = "both", label = strata.i18n.tr("Both") },
			},
			on_change = "set_view",
		}),
	})

	local body_children: { ViewNode } = { toolbar }

	if state.file_size == 0 and buffer.len(state.page_buf) == 0 then
		table.insert(
			body_children,
			ui.col({ padding = 16, gap = 8 }, {
				ui.badge(strata.i18n.tr("Empty file"), { tone = "muted" }),
				ui.text(strata.i18n.tr("This file contains 0 bytes."), { color = "text_muted" }),
			})
		)
	else
		if state.show_histogram and buffer.len(state.page_buf) > 0 then
			table.insert(body_children, build_histogram_view(state.page_buf))
		end

		if state.find_query and #state.find_query > 0 then
			local match_text = if #state.find_matches > 0
				then fill(strata.i18n.tr("Match %{current} / %{total} at %{offset}"), {
					current = state.find_index,
					total = #state.find_matches,
					offset = string.format(off_fmt, state.offset + state.find_matches[state.find_index]),
				})
				else strata.i18n.tr("No matches in current page")
			table.insert(
				body_children,
				ui.row({ gap = 8, padding = { v = 4, h = 10 }, align = "center", bg = "surface" }, {
					ui.badge(strata.i18n.tr("Find"), { tone = "accent" }),
					ui.text(match_text, { color = "text_muted", monospace = true }),
				})
			)
		end

		table.insert(
			body_children,
			ui.scroll({ axis = "both", flex = 1 }, {
				build_split_dump(state),
			})
		)
	end

	return {
		node = ui.col({ flex = 1, gap = 8 }, body_children),
		header_details = {
			string.format("%d B", state.file_size),
			fill(strata.i18n.tr("Page %{page}/%{pages}"), { page = state.page, pages = pages }),
			fill(strata.i18n.tr("%{count} B/row"), { count = state.bytes_per_row }),
		},
		searchable = true,
	}
end

function M.on_action(state: HexState, action_id: string, payload: JsonValue?)
	local pages = total_pages(state)
	if action_id == "prev_page" and state.page > 1 then
		state.page -= 1
		load_current_page(state)
		refresh_find(state)
	elseif action_id == "next_page" and state.page < pages then
		state.page += 1
		load_current_page(state)
		refresh_find(state)
	elseif action_id == "jump_start" and state.page ~= 1 then
		state.page = 1
		load_current_page(state)
		refresh_find(state)
	elseif action_id == "set_view" then
		local mode = extract_string_payload(payload)
		if mode == "hex" or mode == "ascii" or mode == "both" then
			state.view_mode = mode
		end
	end
end

function M.on_find(state: HexState, query: string): FindStatus?
	state.find_query = query
	return refresh_find(state)
end

function M.on_find_step(state: HexState, forward: boolean): FindStatus?
	local total = #state.find_matches
	if total == 0 then
		return { total = 0 }
	end
	if forward then
		state.find_index = (state.find_index % total) + 1
	else
		state.find_index = if state.find_index <= 1 then total else state.find_index - 1
	end
	return { current = state.find_index, total = total }
end

function M.on_find_end(state: HexState)
	state.find_query = nil
	state.find_matches = {}
	state.find_index = 0
end

function M.on_config_change(state: HexState, config: JsonObject)
	local prev_bpr = state.bytes_per_row
	local prev_rpp = state.rows_per_page
	state.bytes_per_row = parse_bytes_per_row(config)
	state.rows_per_page = parse_rows_per_page(config)
	state.uppercase_hex = parse_bool(config, "uppercase_hex", true)
	state.extra_column = parse_extra_column(config)
	state.show_histogram = parse_bool(config, "show_histogram", true)
	if state.bytes_per_row ~= prev_bpr or state.rows_per_page ~= prev_rpp then
		load_current_page(state)
		refresh_find(state)
	end
end

return M
