--!strict
-- Bundled Strata Farbfeld (.ff) Image Preview plugin (Tier 1 Simple Preview, pure Luau).
-- Format spec: 8-byte ASCII "farbfeld" + u32 BE width + u32 BE height + w*h*8 bytes of 16-bit BE RGBA.

local M = {}

local MAGIC = "farbfeld"
local HEADER_BYTES = 16
local BYTES_PER_PIXEL = 8
local MAX_HEADER_EDGE = 65535
local MAX_ROW_CHUNK_BYTES = 512 * 1024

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

local function compute_output_dims(width: number, height: number, max_edge: number): (number, number, boolean)
	if width <= max_edge and height <= max_edge then
		return width, height, false
	end
	local scale = max_edge / math.max(width, height)
	local out_w = math.max(1, math.floor(width * scale + 0.5))
	local out_h = math.max(1, math.floor(height * scale + 0.5))
	return out_w, out_h, true
end

local function decode_full_res(
	width: number,
	height: number,
	force_opaque: boolean
): (buffer, boolean, boolean)
	local rgba = buffer.create(width * height * 4)
	local row_bytes = width * BYTES_PER_PIXEL
	local rows_per_chunk = math.max(1, math.floor(MAX_ROW_CHUNK_BYTES / row_bytes))
	local has_alpha = false
	local truncated = false
	local dst_off = 0

	local y = 0
	while y < height do
		local count = math.min(rows_per_chunk, height - y)
		local byte_offset = HEADER_BYTES + y * row_bytes
		local expected = count * row_bytes
		local ok, chunk = pcall(strata.file.read_bytes, byte_offset, expected)
		if not ok or not chunk then
			truncated = true
			break
		end
		local chunk_len = buffer.len(chunk)
		if chunk_len < expected then
			truncated = true
		end
		local full_pixels = math.floor(chunk_len / BYTES_PER_PIXEL)
		local max_pixels = count * width
		local pixels = math.min(full_pixels, max_pixels)

		for p = 0, pixels - 1 do
			local src = p * BYTES_PER_PIXEL
			local r = buffer.readu8(chunk, src)
			local g = buffer.readu8(chunk, src + 2)
			local b = buffer.readu8(chunk, src + 4)
			local a = buffer.readu8(chunk, src + 6)
			if a < 255 then
				has_alpha = true
			end
			buffer.writeu8(rgba, dst_off, r)
			buffer.writeu8(rgba, dst_off + 1, g)
			buffer.writeu8(rgba, dst_off + 2, b)
			buffer.writeu8(rgba, dst_off + 3, if force_opaque then 255 else a)
			dst_off += 4
		end
		if pixels < max_pixels then
			dst_off += (max_pixels - pixels) * 4
			break
		end
		y += count
	end

	return rgba, has_alpha, truncated
end

local function decode_downsampled(
	width: number,
	height: number,
	out_w: number,
	out_h: number,
	force_opaque: boolean
): (buffer, boolean, boolean)
	local rgba = buffer.create(out_w * out_h * 4)
	local row_bytes = width * BYTES_PER_PIXEL
	local has_alpha = false
	local truncated = false

	-- Precompute horizontal source pixel indices for fast row sampling.
	local x_map = table.create(out_w, 0)
	for ox = 0, out_w - 1 do
		local sx = math.min(width - 1, math.floor((ox * width) / out_w))
		x_map[ox + 1] = sx * BYTES_PER_PIXEL
	end

	local dst_off = 0
	for oy = 0, out_h - 1 do
		local sy = math.min(height - 1, math.floor((oy * height) / out_h))
		local byte_offset = HEADER_BYTES + sy * row_bytes
		local ok, row_buf = pcall(strata.file.read_bytes, byte_offset, row_bytes)
		if not ok or not row_buf then
			truncated = true
			dst_off += out_w * 4
		else
			local row_len = buffer.len(row_buf)
			if row_len < row_bytes then
				truncated = true
			end
			for ox = 1, out_w do
				local src = x_map[ox]
				if src + 7 < row_len then
					local r = buffer.readu8(row_buf, src)
					local g = buffer.readu8(row_buf, src + 2)
					local b = buffer.readu8(row_buf, src + 4)
					local a = buffer.readu8(row_buf, src + 6)
					if a < 255 then
						has_alpha = true
					end
					buffer.writeu8(rgba, dst_off, r)
					buffer.writeu8(rgba, dst_off + 1, g)
					buffer.writeu8(rgba, dst_off + 2, b)
					buffer.writeu8(rgba, dst_off + 3, if force_opaque then 255 else a)
				end
				dst_off += 4
			end
		end
	end

	return rgba, has_alpha, truncated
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

	local out_w, out_h, downsampled = compute_output_dims(width, height, max_edge)
	local rgba, has_alpha, truncated
	if downsampled then
		rgba, has_alpha, truncated = decode_downsampled(width, height, out_w, out_h, force_opaque)
	else
		rgba, has_alpha, truncated = decode_full_res(width, height, force_opaque)
	end

	local expected_bytes = HEADER_BYTES + width * height * BYTES_PER_PIXEL
	if ctx.file.size > 0 and ctx.file.size < expected_bytes then
		truncated = true
	end

	local badges: { PreviewBadge } = {
		{ label = "Farbfeld", tone = "accent" },
		{ label = "16-bit RGBA", tone = "muted" },
	}
	if has_alpha then
		table.insert(badges, {
			label = if force_opaque then "Alpha (opaque view)" else "Alpha",
			tone = if force_opaque then "warning" else "success",
		})
	else
		table.insert(badges, { label = "Opaque", tone = "muted" })
	end
	if downsampled then
		table.insert(badges, { label = "Downsampled", tone = "muted" })
	end

	local info: { InfoEntry } = {}
	if show_metadata then
		table.insert(info, {
			label = "DIMENSIONS",
			value = string.format("%d × %d px", width, height),
			copyable = true,
		})
		if downsampled then
			table.insert(info, {
				label = "PREVIEW",
				value = string.format("%d × %d px", out_w, out_h),
			})
		end
		table.insert(info, {
			label = "BIT DEPTH",
			value = "16-bit/channel RGBA (64 bpp)",
		})
		table.insert(info, {
			label = "PIXEL COUNT",
			value = format_int(width * height),
		})
		table.insert(info, {
			label = "RAW DATA",
			value = format_bytes(expected_bytes),
		})
		table.insert(info, {
			label = "TRANSPARENCY",
			value = if not has_alpha
				then "Opaque"
				elseif force_opaque then "Has alpha (rendered opaque)"
				else "Alpha preserved",
		})
	end

	local notices: { string } = {}
	if truncated then
		table.insert(notices, "File ended before all pixel rows could be read; showing partial image.")
	end
	if downsampled then
		table.insert(
			notices,
			string.format("Downsampled from %d × %d to %d × %d for preview.", width, height, out_w, out_h)
		)
	end

	local caption = string.format("%d × %d · 16-bit RGBA", width, height)

	return ui.simple_preview({
		image = {
			rgba = {
				width = out_w,
				height = out_h,
				bytes = rgba,
			},
			fit = "contain",
			zoomable = true,
			caption = caption,
		},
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
