--!strict
-- Specimen visual renderer: tries bwrap-sandboxed ImageMagick (magick/convert)
-- and falls back cleanly to a pure-Luau RGBA typographic specimen/metrics banner.

local M = {}

local B64_ALPHABET = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/"
local B64_LOOKUP: { [number]: number } = {}
for idx = 1, #B64_ALPHABET do
	B64_LOOKUP[string.byte(B64_ALPHABET, idx)] = idx - 1
end

local function decode_base64(input: string): buffer?
	local clean = string.gsub(input, "%s+", "")
	if #clean == 0 or (#clean % 4) ~= 0 then
		return nil
	end
	local pad = 0
	if string.sub(clean, -2) == "==" then
		pad = 2
	elseif string.sub(clean, -1) == "=" then
		pad = 1
	end
	local out_len = math.floor(#clean / 4) * 3 - pad
	if out_len <= 0 then
		return nil
	end

	local out = buffer.create(out_len)
	local out_pos = 0
	for i = 1, #clean, 4 do
		local c1 = B64_LOOKUP[string.byte(clean, i)]
		local c2 = B64_LOOKUP[string.byte(clean, i + 1)]
		local c3_byte = string.byte(clean, i + 2)
		local c4_byte = string.byte(clean, i + 3)
		local c3 = if c3_byte == 61 then 0 else B64_LOOKUP[c3_byte]
		local c4 = if c4_byte == 61 then 0 else B64_LOOKUP[c4_byte]
		if c1 == nil or c2 == nil or c3 == nil or c4 == nil then
			return nil
		end

		local n = ((c1 * 64 + c2) * 64 + c3) * 64 + c4
		if out_pos < out_len then
			buffer.writeu8(out, out_pos, math.floor(n / 65536) % 256)
			out_pos += 1
		end
		if out_pos < out_len then
			buffer.writeu8(out, out_pos, math.floor(n / 256) % 256)
			out_pos += 1
		end
		if out_pos < out_len then
			buffer.writeu8(out, out_pos, n % 256)
			out_pos += 1
		end
	end
	return out
end

-- Compact 5x7 uppercase/symbol bitmap glyphs for pure-Luau RGBA fallback rendering.
local GLYPHS: { [string]: { number } } = {
	["A"] = { 0x0E, 0x11, 0x11, 0x1F, 0x11, 0x11, 0x11 },
	["B"] = { 0x1E, 0x11, 0x11, 0x1E, 0x11, 0x11, 0x1E },
	["C"] = { 0x0E, 0x11, 0x10, 0x10, 0x10, 0x11, 0x0E },
	["D"] = { 0x1C, 0x12, 0x11, 0x11, 0x11, 0x12, 0x1C },
	["E"] = { 0x1F, 0x10, 0x10, 0x1E, 0x10, 0x10, 0x1F },
	["F"] = { 0x1F, 0x10, 0x10, 0x1E, 0x10, 0x10, 0x10 },
	["G"] = { 0x0E, 0x11, 0x10, 0x17, 0x11, 0x11, 0x0F },
	["H"] = { 0x11, 0x11, 0x11, 0x1F, 0x11, 0x11, 0x11 },
	["I"] = { 0x0E, 0x04, 0x04, 0x04, 0x04, 0x04, 0x0E },
	["J"] = { 0x07, 0x02, 0x02, 0x02, 0x12, 0x12, 0x0C },
	["K"] = { 0x11, 0x12, 0x14, 0x18, 0x14, 0x12, 0x11 },
	["L"] = { 0x10, 0x10, 0x10, 0x10, 0x10, 0x10, 0x1F },
	["M"] = { 0x11, 0x1B, 0x15, 0x15, 0x11, 0x11, 0x11 },
	["N"] = { 0x11, 0x19, 0x15, 0x13, 0x11, 0x11, 0x11 },
	["O"] = { 0x0E, 0x11, 0x11, 0x11, 0x11, 0x11, 0x0E },
	["P"] = { 0x1E, 0x11, 0x11, 0x1E, 0x10, 0x10, 0x10 },
	["Q"] = { 0x0E, 0x11, 0x11, 0x11, 0x15, 0x12, 0x0D },
	["R"] = { 0x1E, 0x11, 0x11, 0x1E, 0x14, 0x12, 0x11 },
	["S"] = { 0x0F, 0x10, 0x10, 0x0E, 0x01, 0x01, 0x1E },
	["T"] = { 0x1F, 0x04, 0x04, 0x04, 0x04, 0x04, 0x04 },
	["U"] = { 0x11, 0x11, 0x11, 0x11, 0x11, 0x11, 0x0E },
	["V"] = { 0x11, 0x11, 0x11, 0x11, 0x11, 0x0A, 0x04 },
	["W"] = { 0x11, 0x11, 0x11, 0x15, 0x15, 0x1B, 0x11 },
	["X"] = { 0x11, 0x11, 0x0A, 0x04, 0x0A, 0x11, 0x11 },
	["Y"] = { 0x11, 0x11, 0x0A, 0x04, 0x04, 0x04, 0x04 },
	["Z"] = { 0x1F, 0x01, 0x02, 0x04, 0x08, 0x10, 0x1F },
	["0"] = { 0x0E, 0x11, 0x13, 0x15, 0x19, 0x11, 0x0E },
	["1"] = { 0x04, 0x0C, 0x04, 0x04, 0x04, 0x04, 0x0E },
	["2"] = { 0x0E, 0x11, 0x01, 0x06, 0x08, 0x10, 0x1F },
	["3"] = { 0x1E, 0x01, 0x01, 0x0E, 0x01, 0x01, 0x1E },
	["4"] = { 0x02, 0x06, 0x0A, 0x12, 0x1F, 0x02, 0x02 },
	["5"] = { 0x1F, 0x10, 0x1E, 0x01, 0x01, 0x11, 0x0E },
	["6"] = { 0x06, 0x08, 0x10, 0x1E, 0x11, 0x11, 0x0E },
	["7"] = { 0x1F, 0x01, 0x02, 0x04, 0x08, 0x08, 0x08 },
	["8"] = { 0x0E, 0x11, 0x11, 0x0E, 0x11, 0x11, 0x0E },
	["9"] = { 0x0E, 0x11, 0x11, 0x0F, 0x01, 0x02, 0x0C },
	["."] = { 0x00, 0x00, 0x00, 0x00, 0x00, 0x0C, 0x0C },
	[","] = { 0x00, 0x00, 0x00, 0x00, 0x04, 0x04, 0x08 },
	["-"] = { 0x00, 0x00, 0x00, 0x1F, 0x00, 0x00, 0x00 },
	[":"] = { 0x00, 0x0C, 0x0C, 0x00, 0x0C, 0x0C, 0x00 },
	["/"] = { 0x01, 0x02, 0x02, 0x04, 0x08, 0x08, 0x10 },
	[" "] = { 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00 },
}

local function fill_rect(
	buf: buffer,
	img_w: number,
	img_h: number,
	x0: number,
	y0: number,
	w: number,
	h: number,
	r: number,
	g: number,
	b: number,
	a: number
)
	local x_start = math.max(0, math.floor(x0))
	local y_start = math.max(0, math.floor(y0))
	local x_end = math.min(img_w - 1, math.floor(x0 + w - 1))
	local y_end = math.min(img_h - 1, math.floor(y0 + h - 1))

	for y = y_start, y_end do
		local row_off = y * img_w * 4
		for x = x_start, x_end do
			local off = row_off + x * 4
			buffer.writeu8(buf, off, r)
			buffer.writeu8(buf, off + 1, g)
			buffer.writeu8(buf, off + 2, b)
			buffer.writeu8(buf, off + 3, a)
		end
	end
end

local function draw_text(
	buf: buffer,
	img_w: number,
	img_h: number,
	text: string,
	start_x: number,
	start_y: number,
	scale: number,
	r: number,
	g: number,
	b: number
)
	local upper = string.upper(text)
	local cursor_x = start_x
	local advance = 6 * scale
	for i = 1, #upper do
		if cursor_x + 5 * scale >= img_w - 12 then
			break
		end
		local ch = string.sub(upper, i, i)
		local bitmap = GLYPHS[ch] or GLYPHS[" "]
		for row = 1, 7 do
			local bits = bitmap[row]
			if bits ~= 0 then
				for col = 0, 4 do
					if bit32.band(bits, bit32.lshift(1, 4 - col)) ~= 0 then
						fill_rect(
							buf,
							img_w,
							img_h,
							cursor_x + col * scale,
							start_y + (row - 1) * scale,
							scale,
							scale,
							r,
							g,
							b,
							255
						)
					end
				end
			end
		end
		cursor_x += advance
	end
end

function M.try_render_magick(
	file_path: string,
	sample_text: string,
	font_size: number,
	is_light: boolean
): buffer?
	local bg = if is_light then "#f6f7f9" else "#181a1f"
	local fg = if is_light then "#1c2026" else "#e6e9ef"
	local clamped_size = math.max(12, math.min(72, math.floor(font_size)))
	local text = string.sub(sample_text, 1, 160)
	local candidates = { "magick", "convert" }

	for _, prog in candidates do
		local ok, out = pcall(strata.process.run, {
			program = prog,
			args = {
				"-background",
				bg,
				"-fill",
				fg,
				"-font",
				file_path,
				"-pointsize",
				tostring(clamped_size),
				"-bordercolor",
				bg,
				"-border",
				"24x20",
				"label:" .. text,
				"inline:png:-",
			},
			timeout_ms = 3000,
		})
		if ok and out and out.exit_code == 0 and not out.timed_out and #out.stdout > 0 then
			local b64 = string.match(out.stdout, "data:image/png;base64,([A-Za-z0-9+/=%s]+)")
			if b64 then
				local decoded = decode_base64(b64)
				if decoded and buffer.len(decoded) >= 8 then
					return decoded
				end
			end
		end
	end
	return nil
end

function M.render_fallback_rgba(
	title: string,
	sample_text: string,
	ascender: number?,
	descender: number?,
	units_per_em: number?,
	is_light: boolean
): RgbaImageData
	local width = 360
	local height = 132
	local buf = buffer.create(width * height * 4)

	local bg_r, bg_g, bg_b = 26, 29, 36
	local fg_r, fg_g, fg_b = 232, 236, 244
	local muted_r, muted_g, muted_b = 138, 148, 166
	local accent_r, accent_g, accent_b = 96, 165, 250
	local rule_r, rule_g, rule_b = 58, 66, 82

	if is_light then
		bg_r, bg_g, bg_b = 244, 246, 250
		fg_r, fg_g, fg_b = 26, 32, 44
		muted_r, muted_g, muted_b = 100, 112, 130
		accent_r, accent_g, accent_b = 37, 99, 235
		rule_r, rule_g, rule_b = 210, 218, 228
	end

	fill_rect(buf, width, height, 0, 0, width, height, bg_r, bg_g, bg_b, 255)
	fill_rect(buf, width, height, 0, 0, width, 4, accent_r, accent_g, accent_b, 255)

	-- Draw typographic metric guide lines (ascender, baseline, descender) scaled to band.
	local band_top = 48
	local band_height = 52
	local upm = if units_per_em and units_per_em > 0 then units_per_em else 1000
	local asc = ascender or math.floor(upm * 0.8)
	local desc = descender or -math.floor(upm * 0.2)
	local span = math.max(1, asc - desc)
	local baseline_y = band_top + math.floor((asc / span) * band_height)
	local asc_y = band_top
	local desc_y = band_top + band_height

	fill_rect(buf, width, height, 14, asc_y, width - 28, 1, rule_r, rule_g, rule_b, 255)
	fill_rect(buf, width, height, 14, baseline_y, width - 28, 1, accent_r, accent_g, accent_b, 255)
	fill_rect(buf, width, height, 14, desc_y, width - 28, 1, rule_r, rule_g, rule_b, 255)

	draw_text(buf, width, height, title, 16, 16, 2, fg_r, fg_g, fg_b)
	draw_text(buf, width, height, sample_text, 16, math.max(band_top + 6, baseline_y - 16), 2, fg_r, fg_g, fg_b)
	draw_text(
		buf,
		width,
		height,
		string.format("UPM %d  ASC %d  DESC %d", upm, asc, desc),
		16,
		height - 18,
		1,
		muted_r,
		muted_g,
		muted_b
	)

	return {
		width = width,
		height = height,
		bytes = buf,
	}
end

return M
