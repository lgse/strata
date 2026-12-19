--!strict

local json = require("./json")

type SqliteHeader = {
	page_size: number,
	page_count: number,
	journal_mode: string,
	encoding: string,
	schema_format: number,
	user_version: number,
	sqlite_version: string,
}

type TableMeta = {
	name: string,
	kind: string,
	sql: string,
}

type ViewMode = "rows" | "schema"

type SqliteState = {
	file_path: string,
	file_size: number,
	header: SqliteHeader,
	sqlite_available: boolean,
	tables: { TableMeta },
	selected_table: string?,
	view_mode: ViewMode,
	row_offset: number,
	rows: { { [string]: any } },
	columns: { string },
	has_more: boolean,
	max_rows: number,
	show_rowids: boolean,
	null_display: string,
	query_error: string?,
}

local SQLITE_MAGIC = "SQLite format 3\0"

local M = {}

-- Fills the %{name} placeholders of a translated message.
local function fill(message: string, values: { [string]: string | number }): string
	local filled = string.gsub(message, "%%{([%w_]+)}", function(name: string): string
		local value = values[name]
		return if type(value) == "number" then string.format("%d", value) else (value or "%{" .. name .. "}")
	end)
	return filled
end

local function read_u16_be(buf: buffer, off: number): number
	return buffer.readu8(buf, off) * 256 + buffer.readu8(buf, off + 1)
end

local function read_u32_be(buf: buffer, off: number): number
	local b0 = buffer.readu8(buf, off)
	local b1 = buffer.readu8(buf, off + 1)
	local b2 = buffer.readu8(buf, off + 2)
	local b3 = buffer.readu8(buf, off + 3)
	return ((b0 * 256 + b1) * 256 + b2) * 256 + b3
end

local function parse_sqlite_header(buf: buffer): SqliteHeader?
	if buffer.len(buf) < 100 then
		return nil
	end
	if buffer.readstring(buf, 0, 16) ~= SQLITE_MAGIC then
		return nil
	end

	local raw_page_size = read_u16_be(buf, 16)
	local page_size = if raw_page_size == 1 then 65536 else raw_page_size
	if page_size < 512 or page_size > 65536 then
		return nil
	end

	local write_ver = buffer.readu8(buf, 18)
	local journal_mode = if write_ver == 2 then "WAL" elseif write_ver == 1 then "Rollback" else string.format("v%d", write_ver)

	local page_count = read_u32_be(buf, 28)
	local schema_format = read_u32_be(buf, 44)
	local enc_code = read_u32_be(buf, 56)
	local encoding = if enc_code == 1
		then "UTF-8"
		elseif enc_code == 2 then "UTF-16le"
		elseif enc_code == 3 then "UTF-16be"
		else strata.i18n.tr("Unknown")
	local user_version = read_u32_be(buf, 60)

	local ver_num = read_u32_be(buf, 96)
	local major = math.floor(ver_num / 1000000)
	local minor = math.floor((ver_num % 1000000) / 1000)
	local patch = ver_num % 1000
	local sqlite_version = if ver_num > 0
		then string.format("%d.%d.%d", major, minor, patch)
		else strata.i18n.tr("Unknown")

	return {
		page_size = page_size,
		page_count = page_count,
		journal_mode = journal_mode,
		encoding = encoding,
		schema_format = schema_format,
		user_version = user_version,
		sqlite_version = sqlite_version,
	}
end

local function cfg_max_rows(cfg: JsonObject): number
	local v = cfg["max_rows"]
	if type(v) == "number" then
		return math.max(10, math.min(200, math.floor(v)))
	end
	return 50
end

local function cfg_bool(cfg: JsonObject, key: string, default: boolean): boolean
	local v = cfg[key]
	if type(v) == "boolean" then
		return v
	end
	return default
end

local function cfg_string(cfg: JsonObject, key: string, default: string): string
	local v = cfg[key]
	if type(v) == "string" and #v > 0 then
		return v
	end
	return default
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

local function quote_ident(name: string): string
	return '"' .. string.gsub(name, '"', '""') .. '"'
end

local function run_sqlite_json(file_path: string, sql: string): ({ any }?, boolean, string?)
	local ok, out = pcall(strata.process.run, {
		program = "sqlite3",
		args = { "-readonly", "-json", "--", file_path, sql },
		timeout_ms = 4000,
	})
	if not ok or not out then
		return nil, false, nil
	end
	if out.timed_out then
		return nil, true, strata.i18n.tr("Query timed out.")
	end
	if out.exit_code ~= 0 then
		local msg = if #out.stderr > 0 then out.stderr else strata.i18n.tr("sqlite3 exited with error")
		return nil, true, msg
	end
	local trimmed = string.gsub(out.stdout, "^%s+", "")
	trimmed = string.gsub(trimmed, "%s+$", "")
	if #trimmed == 0 then
		return {}, true, nil
	end
	local decoded, err = json.decode(trimmed)
	if err or type(decoded) ~= "table" then
		return nil, true, err or strata.i18n.tr("failed to parse sqlite3 JSON output")
	end
	return decoded :: { any }, true, nil
end

local function find_table_meta(state: SqliteState, name: string?): TableMeta?
	if not name then
		return nil
	end
	for _, tbl in state.tables do
		if tbl.name == name then
			return tbl
		end
	end
	return nil
end

local function collect_columns(rows: { { [string]: any } }, show_rowids: boolean): { string }
	local seen: { [string]: boolean } = {}
	local cols: { string } = {}
	if show_rowids then
		for _, row in rows do
			if row["rowid"] ~= nil then
				seen["rowid"] = true
				table.insert(cols, "rowid")
				break
			end
		end
	end
	local extras: { string } = {}
	for _, row in rows do
		for k, _ in row do
			if not seen[k] then
				seen[k] = true
				table.insert(extras, k)
			end
		end
	end
	table.sort(extras)
	for _, k in extras do
		table.insert(cols, k)
	end
	return cols
end

local function load_table_rows(state: SqliteState)
	state.rows = {}
	state.columns = {}
	state.has_more = false
	state.query_error = nil

	if not state.sqlite_available or not state.selected_table then
		return
	end

	local meta = find_table_meta(state, state.selected_table)
	local ident = quote_ident(state.selected_table)
	local fetch_limit = state.max_rows + 1
	local use_rowid = state.show_rowids and (not meta or meta.kind == "table")
	local select_cols = if use_rowid then "rowid, *" else "*"
	local sql = string.format("SELECT %s FROM %s LIMIT %d OFFSET %d;", select_cols, ident, fetch_limit, state.row_offset)

	local decoded, available, err = run_sqlite_json(state.file_path, sql)
	if not available then
		state.sqlite_available = false
		return
	end
	-- Retry without rowid if the table is WITHOUT ROWID or a view.
	if err and use_rowid then
		local fallback_sql =
			string.format("SELECT * FROM %s LIMIT %d OFFSET %d;", ident, fetch_limit, state.row_offset)
		decoded, available, err = run_sqlite_json(state.file_path, fallback_sql)
	end
	if err or not decoded then
		state.query_error = err or strata.i18n.tr("Unable to query table rows.")
		return
	end

	local rows: { { [string]: any } } = {}
	for i = 1, #decoded do
		local item = decoded[i]
		if type(item) == "table" then
			table.insert(rows, item :: { [string]: any })
		end
	end

	state.has_more = #rows > state.max_rows
	while #rows > state.max_rows do
		table.remove(rows)
	end

	state.rows = rows
	state.columns = collect_columns(rows, state.show_rowids)
end

local function utf8_char_len(text: string): number
	return utf8.len(text) or #text
end

local function truncate_utf8(text: string, max_chars: number, suffix: string): string
	local char_len = utf8.len(text)
	if char_len then
		if char_len <= max_chars then
			return text
		end
		local cut = utf8.offset(text, max_chars + 1)
		if cut then
			return string.sub(text, 1, cut - 1) .. suffix
		end
		return text
	end
	if #text <= max_chars then
		return text
	end
	local cut = max_chars
	while cut > 0 do
		local b = string.byte(text, cut + 1)
		if not b or b < 0x80 or b >= 0xC0 then
			break
		end
		cut -= 1
	end
	return string.sub(text, 1, cut) .. suffix
end

local function format_cell(val: any, null_display: string): string
	if val == nil or val == json.NULL then
		return null_display
	end
	local s = tostring(val)
	s = string.gsub(s, "[\r\n\t]+", " ")
	if utf8_char_len(s) > 40 then
		return truncate_utf8(s, 39, "…")
	end
	return s
end

local function pad_right(text: string, width: number): string
	local pad = width - utf8_char_len(text)
	if pad <= 0 then
		return text
	end
	return text .. string.rep(" ", pad)
end

local function format_rows_table(state: SqliteState): string
	if #state.rows == 0 then
		return strata.i18n.tr("(no rows)")
	end
	local cols = state.columns
	if #cols == 0 then
		return strata.i18n.tr("(no columns)")
	end

	local widths: { number } = {}
	for i, col in cols do
		widths[i] = math.min(40, math.max(3, utf8_char_len(col)))
	end

	local formatted_rows: { { string } } = {}
	for _, row in state.rows do
		local cells: { string } = {}
		for i, col in cols do
			local text = format_cell(row[col], state.null_display)
			local char_w = utf8_char_len(text)
			if char_w > widths[i] then
				widths[i] = math.min(40, char_w)
			end
			table.insert(cells, text)
		end
		table.insert(formatted_rows, cells)
	end

	local header_cells: { string } = {}
	local sep_cells: { string } = {}
	for i, col in cols do
		table.insert(header_cells, pad_right(col, widths[i]))
		table.insert(sep_cells, string.rep("-", widths[i]))
	end

	local lines: { string } = {
		table.concat(header_cells, " | "),
		table.concat(sep_cells, "-+-"),
	}
	for _, cells in formatted_rows do
		local padded: { string } = {}
		for i, cell in cells do
			table.insert(padded, pad_right(cell, widths[i]))
		end
		table.insert(lines, table.concat(padded, " | "))
	end

	return table.concat(lines, "\n")
end

function M.can_preview(_file: PreviewFileInfo): boolean
	local ok, header = pcall(strata.file.read_bytes, 0, 16)
	if not ok or not header or buffer.len(header) < 16 then
		return false
	end
	return buffer.readstring(header, 0, 16) == SQLITE_MAGIC
end

function M.open(ctx: PreviewCtx): SqliteState?
	local ok_read, header_buf = pcall(strata.file.read_bytes, 0, 100)
	if not ok_read or not header_buf then
		return nil
	end
	local header = parse_sqlite_header(header_buf)
	if not header then
		return nil
	end

	local state: SqliteState = {
		file_path = ctx.file.path,
		file_size = ctx.file.size,
		header = header,
		sqlite_available = false,
		tables = {},
		selected_table = nil,
		view_mode = "rows",
		row_offset = 0,
		rows = {},
		columns = {},
		has_more = false,
		max_rows = cfg_max_rows(ctx.config),
		show_rowids = cfg_bool(ctx.config, "show_rowids", false),
		null_display = cfg_string(ctx.config, "null_display", "NULL"),
		query_error = nil,
	}

	local master_sql =
		"SELECT name, type, sql FROM sqlite_master WHERE type IN ('table', 'view') AND name NOT LIKE 'sqlite_%' ORDER BY type, name;"
	local decoded, available, err = run_sqlite_json(ctx.file.path, master_sql)
	state.sqlite_available = available

	if available and decoded and not err then
		for _, item in decoded do
			if type(item) == "table" then
				local rec = item :: { [string]: any }
				local name = rec["name"]
				if type(name) == "string" and #name > 0 then
					local kind = if type(rec["type"]) == "string" then rec["type"] else "table"
					local ddl = if type(rec["sql"]) == "string" then rec["sql"] else ""
					table.insert(state.tables, {
						name = name,
						kind = kind,
						sql = ddl,
					})
				end
			end
		end
		if #state.tables > 0 then
			state.selected_table = state.tables[1].name
			load_table_rows(state)
		end
	elseif available and err then
		state.query_error = err
	end

	return state
end

local function build_header_summary(state: SqliteState, show_notice: boolean): ViewNode
	local h = state.header
	local items: { ViewNode } = {
		ui.row({ gap = 6, align = "center" }, {
			ui.badge("SQLite 3", { tone = "accent" }),
			ui.badge(h.encoding, { tone = "muted" }),
			ui.badge(h.journal_mode, { tone = "muted" }),
		}),
		ui.info_row(strata.i18n.tr("PAGE SIZE"), string.format("%d B", h.page_size), { monospace = true }),
		ui.info_row(strata.i18n.tr("PAGES"), tostring(h.page_count), { monospace = true }),
		ui.info_row(strata.i18n.tr("TEXT ENCODING"), h.encoding),
		ui.info_row(strata.i18n.tr("JOURNAL MODE"), h.journal_mode),
		ui.info_row(strata.i18n.tr("SQLITE VERSION"), h.sqlite_version, { monospace = true }),
		ui.info_row(strata.i18n.tr("USER VERSION"), tostring(h.user_version), { monospace = true }),
	}
	if show_notice then
		table.insert(
			items,
			ui.text(strata.i18n.tr("Install sqlite3 to browse tables, schemas, and query rows."), {
				color = "text_muted",
			})
		)
	end
	return ui.col({ gap = 8, padding = 12 }, items)
end

function M.render(state: SqliteState, _panel_ctx: PanelCtx): PanelResult
	local h = state.header
	local header_details: { string } = {
		fill(strata.i18n.tr("%{size} B pages"), { size = h.page_size }),
		h.encoding,
	}
	if state.sqlite_available then
		table.insert(header_details, fill(strata.i18n.tr("%{count} table(s)"), { count = #state.tables }))
	end

	if not state.sqlite_available then
		return {
			node = ui.scroll({ axis = "vertical", flex = 1 }, {
				build_header_summary(state, true),
			}),
			header_details = header_details,
		}
	end

	local table_options: { ChoiceOption } = {}
	for _, tbl in state.tables do
		local label = if tbl.kind == "view"
			then fill(strata.i18n.tr("%{name} (view)"), { name = tbl.name })
			else tbl.name
		table.insert(table_options, { value = tbl.name, label = label })
	end

	local toolbar_children: { ViewNode } = {
		ui.dropdown({
			value = state.selected_table or "",
			options = table_options,
			placeholder = strata.i18n.tr("Select table"),
			disabled = #table_options == 0,
			on_change = "select_table",
		}),
		ui.segmented({
			value = state.view_mode,
			options = {
				{ value = "rows", label = strata.i18n.tr("Rows") },
				{ value = "schema", label = strata.i18n.tr("Schema") },
			},
			on_change = "set_view",
		}),
		ui.spacer(1),
	}

	if state.view_mode == "rows" then
		local range_text = if #state.rows > 0
			then fill(strata.i18n.tr("Rows %{first}–%{last}"), {
				first = state.row_offset + 1,
				last = state.row_offset + #state.rows,
			})
			else strata.i18n.tr("0 rows")
		table.insert(
			toolbar_children,
			ui.button({
				label = strata.i18n.tr("Prev"),
				disabled = state.row_offset <= 0,
				on_press = "prev_page",
			})
		)
		table.insert(toolbar_children, ui.text(range_text, { color = "text_muted", monospace = true }))
		table.insert(
			toolbar_children,
			ui.button({
				label = strata.i18n.tr("Next"),
				disabled = not state.has_more,
				on_press = "next_page",
			})
		)
	else
		local active_meta = find_table_meta(state, state.selected_table)
		table.insert(
			toolbar_children,
			ui.button({
				label = strata.i18n.tr("Copy SQL"),
				icon = "strata-copy",
				disabled = not active_meta or #active_meta.sql == 0,
				on_press = "copy_ddl",
			})
		)
	end

	local children: { ViewNode } = {
		ui.row({
			gap = 8,
			padding = { v = 6, h = 10 },
			align = "center",
			bg = "surface_muted",
			border_color = "border_muted",
			border_width = 1,
		}, toolbar_children),
		ui.row({ gap = 6, padding = { v = 2, h = 10 }, align = "center" }, {
			ui.badge("SQLite 3", { tone = "accent" }),
			ui.badge(fill(strata.i18n.tr("%{size} B page"), { size = h.page_size }), { tone = "muted" }),
			ui.badge(h.encoding, { tone = "muted" }),
			ui.badge(h.journal_mode, { tone = "muted" }),
		}),
	}

	if state.query_error then
		table.insert(
			children,
			ui.col({ padding = 12, gap = 6 }, {
				ui.badge(strata.i18n.tr("Query error"), { tone = "danger" }),
				ui.text(state.query_error, { color = "text_muted", monospace = true }),
			})
		)
	elseif #state.tables == 0 then
		table.insert(children, build_header_summary(state, false))
		table.insert(
			children,
			ui.text(strata.i18n.tr("Database contains no user tables or views."), {
				color = "text_muted",
				padding = { v = 4, h = 12 },
			})
		)
	elseif state.view_mode == "schema" then
		local active_meta = find_table_meta(state, state.selected_table)
		local ddl = if active_meta and #active_meta.sql > 0
			then active_meta.sql .. ";"
			else "-- " .. strata.i18n.tr("No SQL definition available.")
		table.insert(
			children,
			ui.scroll({ axis = "both", flex = 1 }, {
				ui.code_block(ddl, {
					language = "sql",
					line_numbers = true,
					wrap = true,
				}),
			})
		)
	else
		table.insert(
			children,
			ui.scroll({ axis = "both", flex = 1 }, {
				ui.code_block(format_rows_table(state), {
					language = "text",
					wrap = false,
					monospace = true,
				}),
			})
		)
	end

	return {
		node = ui.col({ flex = 1, gap = 8 }, children),
		header_details = header_details,
	}
end

function M.on_action(state: SqliteState, action_id: string, payload: JsonValue?)
	if action_id == "select_table" then
		local chosen = extract_string_payload(payload)
		if chosen and find_table_meta(state, chosen) then
			state.selected_table = chosen
			state.row_offset = 0
			load_table_rows(state)
		end
	elseif action_id == "set_view" then
		local mode = extract_string_payload(payload)
		if mode == "rows" or mode == "schema" then
			state.view_mode = mode
		end
	elseif action_id == "prev_page" and state.row_offset > 0 then
		state.row_offset = math.max(0, state.row_offset - state.max_rows)
		load_table_rows(state)
	elseif action_id == "next_page" and state.has_more then
		state.row_offset += state.max_rows
		load_table_rows(state)
	elseif action_id == "copy_ddl" then
		local active_meta = find_table_meta(state, state.selected_table)
		if active_meta and #active_meta.sql > 0 then
			pcall(strata.clipboard.copy, active_meta.sql .. ";")
		end
	end
end

function M.on_config_change(state: SqliteState, config: JsonObject)
	state.max_rows = cfg_max_rows(config)
	state.show_rowids = cfg_bool(config, "show_rowids", false)
	state.null_display = cfg_string(config, "null_display", "NULL")
	if state.sqlite_available and state.selected_table then
		load_table_rows(state)
	end
end

return M
