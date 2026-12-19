--!strict
-- Only the 16-byte header is parsed in Luau; pixel decoding runs in a sandboxed external tool.

local M = {}

local MAGIC = "farbfeld"
local HEADER_BYTES = 16
local BYTES_PER_PIXEL = 8
local MAX_HEADER_EDGE = 65535
local MAX_FF2PNG_STDIN_BYTES = 16 * 1024 * 1024
local PNG_SIGNATURE = "\137PNG\r\n\26\n"

-- Fills the %{name} placeholders of a translated message.
local function fill(message: string, values: { [string]: string | number }): string
	local filled = string.gsub(message, "%%{([%w_]+)}", function(name: string): string
		local value = values[name]
		return if type(value) == "number" then string.format("%d", value) else (value or "%{" .. name .. "}")
	end)
	return filled
end

local function read_u32_be(buf: buffer, offset: number): number
	local b0 = buffer.readu8(buf, offset)
	local b1 = buffer.readu8(buf, offset + 1)
	local b2 = buffer.readu8(buf, offset + 2)
	local b3 = buffer.readu8(buf, offset + 3)
	return ((b0 * 256 + b1) * 256 + b2) * 256 + b3
end

local function parse_max_edge(cfg: JsonObject): number
	local raw = cfg["max_preview_edge"]
	if type(raw) == "number" then
		return math.max(256, math.min(2048, math.floor(raw)))
	end
	return 1024
end

local function parse_alpha_mode(cfg: JsonObject): string
	local raw = cfg["alpha_mode"]
	if raw == "opaque" or raw == "preserve" then
		return raw
	end
	return "preserve"
end

local function parse_bool(cfg: JsonObject, key: string, default: boolean): boolean
	local raw = cfg[key]
	if type(raw) == "boolean" then
		return raw
	end
	return default
end

local function format_bytes(n: number): string
	if n >= 1024 * 1024 * 1024 then
		return string.format("%.2f GiB", n / (1024 * 1024 * 1024))
	elseif n >= 1024 * 1024 then
		return string.format("%.2f MiB", n / (1024 * 1024))
	elseif n >= 1024 then
		return string.format("%.1f KiB", n / 1024)
	end
	return string.format("%d B", n)
end

local function format_int(n: number): string
	local s = string.format("%d", math.floor(n))
	local out = s
	while true do
		local next_s, k = string.gsub(out, "^(-?%d+)(%d%d%d)", "%1,%2")
		out = next_s
		if k == 0 then
			break
		end
	end
	return out
end

local function is_valid_png(buf: buffer?): boolean
	if not buf or buffer.len(buf) < #PNG_SIGNATURE then
		return false
	end
	return buffer.readstring(buf, 0, #PNG_SIGNATURE) == PNG_SIGNATURE
end

local function try_magick_thumbnail(max_edge: number, force_opaque: boolean): (buffer?, string?)
	local args: { string } = { "farbfeld:{file}" }
	if force_opaque then
		table.insert(args, "-alpha")
		table.insert(args, "off")
	end
	table.insert(args, "-thumbnail")
	table.insert(args, string.format("%dx%d>", max_edge, max_edge))
	table.insert(args, "png:-")

	for _, prog in { "magick", "convert" } do
		local ok, res = pcall(strata.process.run, {
			program = prog,
			args = args,
			binary = true,
			timeout_ms = 5000,
		})
		if ok and res and not res.timed_out and res.exit_code == 0 and is_valid_png(res.stdout_bytes) then
			return res.stdout_bytes, prog
		end
	end
	return nil, nil
end

local function try_ff2png(file_size: number): (buffer?, string?)
	if file_size <= 0 or file_size > MAX_FF2PNG_STDIN_BYTES then
		return nil, nil
	end
	local read_ok, raw = pcall(strata.file.read_bytes, 0, file_size)
	if not read_ok or not raw or buffer.len(raw) < HEADER_BYTES then
		return nil, nil
	end
	local ok, res = pcall(strata.process.run, {
		program = "ff2png",
		args = {},
		stdin = raw,
		binary = true,
		timeout_ms = 5000,
	})
	if ok and res and not res.timed_out and res.exit_code == 0 and is_valid_png(res.stdout_bytes) then
		return res.stdout_bytes, "ff2png"
	end
	return nil, nil
end

function M.can_preview(_file: PreviewFileInfo): boolean
	local ok, header = pcall(strata.file.read_bytes, 0, HEADER_BYTES)
	if not ok or not header or buffer.len(header) < HEADER_BYTES then
		return false
	end
	return buffer.readstring(header, 0, 8) == MAGIC
end

function M.preview(ctx: PreviewCtx): SimplePreview?
	local ok, header = pcall(strata.file.read_bytes, 0, HEADER_BYTES)
	if not ok or not header or buffer.len(header) < HEADER_BYTES then
		return nil
	end
	if buffer.readstring(header, 0, 8) ~= MAGIC then
		return nil
	end

	local width = read_u32_be(header, 8)
	local height = read_u32_be(header, 12)
	if width <= 0 or height <= 0 or width > MAX_HEADER_EDGE or height > MAX_HEADER_EDGE then
		return nil
	end

	local max_edge = parse_max_edge(ctx.config)
	local alpha_mode = parse_alpha_mode(ctx.config)
	local force_opaque = alpha_mode == "opaque"
	local show_metadata = parse_bool(ctx.config, "show_metadata", true)

	local expected_bytes = HEADER_BYTES + width * height * BYTES_PER_PIXEL
	local truncated = ctx.file.size > 0 and ctx.file.size < expected_bytes
	local downsampled = math.max(width, height) > max_edge

	local png_bytes, decoder = try_magick_thumbnail(max_edge, force_opaque)
	if not png_bytes then
		png_bytes, decoder = try_ff2png(ctx.file.size)
		if decoder == "ff2png" then
			downsampled = false
		end
	end

	local badges: { PreviewBadge } = {
		{ label = "Farbfeld", tone = "accent" },
		{ label = "16-bit RGBA", tone = "muted" },
	}
	if decoder then
		table.insert(badges, { label = decoder, tone = "muted" })
	end
	if force_opaque and decoder and decoder ~= "ff2png" then
		table.insert(badges, { label = strata.i18n.tr("Opaque view"), tone = "warning" })
	end
	if downsampled and png_bytes then
		table.insert(badges, { label = strata.i18n.tr("Thumbnail"), tone = "muted" })
	end

	local info: { InfoEntry } = {}
	if show_metadata then
		table.insert(info, {
			label = strata.i18n.tr("DIMENSIONS"),
			value = string.format("%d × %d px", width, height),
			copyable = true,
		})
		table.insert(info, {
			label = strata.i18n.tr("BIT DEPTH"),
			value = strata.i18n.tr("16-bit/channel RGBA (64 bpp)"),
		})
		table.insert(info, {
			label = strata.i18n.tr("PIXEL COUNT"),
			value = format_int(width * height),
		})
		table.insert(info, {
			label = strata.i18n.tr("RAW DATA"),
			value = format_bytes(expected_bytes),
		})
		if decoder then
			table.insert(info, {
				label = strata.i18n.tr("DECODER"),
				value = fill(strata.i18n.tr("%{decoder} (sandboxed)"), { decoder = decoder }),
			})
		end
	end

	local notices: { string } = {}
	if truncated then
		table.insert(notices, strata.i18n.tr("File is smaller than the declared farbfeld header dimensions."))
	end
	if not png_bytes then
		table.insert(
			notices,
			strata.i18n.tr("Install ImageMagick (magick) or farbfeld (ff2png) to render image previews.")
		)
	end

	local image_spec: SimpleImageSpec? = nil
	if png_bytes then
		image_spec = {
			png_bytes = png_bytes,
			fit = "contain",
			zoomable = true,
			caption = string.format("%d × %d · 16-bit RGBA", width, height),
		}
	end

	return ui.simple_preview({
		image = image_spec,
		header_details = {
			string.format("%d × %d", width, height),
			"16-bit RGBA",
			"Farbfeld",
		},
		badges = badges,
		info = info,
		notices = notices,
	})
end

return M
