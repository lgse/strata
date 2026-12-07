--!strict
-- Pure-Luau SFNT (TTF/OTF/TTC) and WOFF/WOFF2 binary header & table parser.

export type TableRecord = {
	tag: string,
	offset: number,
	length: number,
	compressed: boolean,
}

export type FontMetadata = {
	format: string,
	flavor: string?,
	family: string?,
	subfamily: string?,
	full_name: string?,
	version: string?,
	copyright: string?,
	license: string?,
	num_tables: number,
	num_glyphs: number?,
	units_per_em: number?,
	ascender: number?,
	descender: number?,
	line_gap: number?,
	bbox: string?,
	woff_version: string?,
	total_sfnt_size: number?,
	compressed_tables: boolean,
}

local M = {}

local function read_u16_be(buf: buffer, off: number): number
	local b0 = buffer.readu8(buf, off)
	local b1 = buffer.readu8(buf, off + 1)
	return b0 * 256 + b1
end

local function read_i16_be(buf: buffer, off: number): number
	local v = read_u16_be(buf, off)
	if v >= 32768 then
		return v - 65536
	end
	return v
end

local function read_u32_be(buf: buffer, off: number): number
	local b0 = buffer.readu8(buf, off)
	local b1 = buffer.readu8(buf, off + 1)
	local b2 = buffer.readu8(buf, off + 2)
	local b3 = buffer.readu8(buf, off + 3)
	return ((b0 * 256 + b1) * 256 + b2) * 256 + b3
end

local function trim_control(s: string): string
	local cleaned = string.gsub(s, "%z", "")
	cleaned = string.gsub(cleaned, "[%c]+", " ")
	cleaned = string.gsub(cleaned, "^%s+", "")
	cleaned = string.gsub(cleaned, "%s+$", "")
	return cleaned
end

local UTF8_REPLACEMENT = string.char(0xEF, 0xBF, 0xBD)

local function encode_utf8_cp(cp: number): string
	if cp < 0 or cp > 0x10FFFF or (cp >= 0xD800 and cp <= 0xDFFF) then
		return UTF8_REPLACEMENT
	elseif cp < 0x80 then
		return string.char(cp)
	elseif cp < 0x800 then
		return string.char(0xC0 + math.floor(cp / 64), 0x80 + (cp % 64))
	elseif cp < 0x10000 then
		return string.char(
			0xE0 + math.floor(cp / 4096),
			0x80 + (math.floor(cp / 64) % 64),
			0x80 + (cp % 64)
		)
	end
	return string.char(
		0xF0 + math.floor(cp / 262144),
		0x80 + (math.floor(cp / 4096) % 64),
		0x80 + (math.floor(cp / 64) % 64),
		0x80 + (cp % 64)
	)
end

local function decode_utf16_be(buf: buffer, start_off: number, byte_len: number): string
	local parts: { string } = {}
	local limit = start_off + byte_len
	if limit > buffer.len(buf) then
		limit = buffer.len(buf)
	end
	local pos = start_off
	while pos + 1 < limit do
		local cp = read_u16_be(buf, pos)
		pos += 2
		if cp >= 0xD800 and cp <= 0xDBFF and pos + 1 < limit then
			local low = read_u16_be(buf, pos)
			if low >= 0xDC00 and low <= 0xDFFF then
				pos += 2
				cp = 0x10000 + (cp - 0xD800) * 1024 + (low - 0xDC00)
			end
		end
		if cp > 0 then
			table.insert(parts, encode_utf8_cp(cp))
		end
	end
	return trim_control(table.concat(parts))
end

local function decode_ascii(buf: buffer, start_off: number, byte_len: number): string
	local avail = buffer.len(buf) - start_off
	if avail <= 0 then
		return ""
	end
	local count = math.min(byte_len, avail)
	local parts: { string } = {}
	for i = 0, count - 1 do
		local b = buffer.readu8(buf, start_off + i)
		if b == 0 then
			continue
		elseif b < 0x80 then
			table.insert(parts, string.char(b))
		else
			table.insert(parts, UTF8_REPLACEMENT)
		end
	end
	return trim_control(table.concat(parts))
end

local function name_priority(platform_id: number, encoding_id: number, language_id: number): number
	if platform_id == 3 and (encoding_id == 1 or encoding_id == 10) then
		return if language_id == 0x0409 then 100 else 70
	end
	if platform_id == 0 then
		return 85
	end
	if platform_id == 1 and encoding_id == 0 then
		return if language_id == 0 then 60 else 40
	end
	return 10
end

local function parse_name_table(buf: buffer, meta: FontMetadata)
	local len = buffer.len(buf)
	if len < 6 then
		return
	end
	local count = read_u16_be(buf, 2)
	local storage_offset = read_u16_be(buf, 4)
	if storage_offset >= len then
		return
	end

	local best_val: { [number]: string } = {}
	local best_prio: { [number]: number } = {}
	local max_records = math.min(count, 256)

	for i = 0, max_records - 1 do
		local rec_off = 6 + i * 12
		if rec_off + 12 > len then
			break
		end
		local platform_id = read_u16_be(buf, rec_off)
		local encoding_id = read_u16_be(buf, rec_off + 2)
		local language_id = read_u16_be(buf, rec_off + 4)
		local name_id = read_u16_be(buf, rec_off + 6)
		local str_len = read_u16_be(buf, rec_off + 8)
		local str_off = storage_offset + read_u16_be(buf, rec_off + 10)

		if str_len > 0 and str_off + str_len <= len then
			local prio = name_priority(platform_id, encoding_id, language_id)
			local prev = best_prio[name_id] or -1
			if prio > prev then
				local decoded = if platform_id == 3 or platform_id == 0
					then decode_utf16_be(buf, str_off, str_len)
					else decode_ascii(buf, str_off, str_len)
				if #decoded > 0 then
					best_val[name_id] = decoded
					best_prio[name_id] = prio
				end
			end
		end
	end

	meta.family = best_val[16] or best_val[1]
	meta.subfamily = best_val[17] or best_val[2]
	meta.full_name = best_val[4]
	meta.version = best_val[5] or meta.version
	meta.copyright = best_val[0]
	meta.license = best_val[13]
end

local function parse_head_table(buf: buffer, meta: FontMetadata)
	if buffer.len(buf) < 44 then
		return
	end
	local upm = read_u16_be(buf, 18)
	if upm > 0 then
		meta.units_per_em = upm
	end
	local x_min = read_i16_be(buf, 36)
	local y_min = read_i16_be(buf, 38)
	local x_max = read_i16_be(buf, 40)
	local y_max = read_i16_be(buf, 42)
	meta.bbox = string.format("[%d, %d, %d, %d]", x_min, y_min, x_max, y_max)
	if not meta.version then
		local major = read_u16_be(buf, 4)
		local minor = math.floor(read_u16_be(buf, 6) * 1000 / 65536 + 0.5)
		meta.version = string.format("%d.%03d", major, minor)
	end
end

local function parse_hhea_table(buf: buffer, meta: FontMetadata)
	if buffer.len(buf) < 10 then
		return
	end
	meta.ascender = read_i16_be(buf, 4)
	meta.descender = read_i16_be(buf, 6)
	meta.line_gap = read_i16_be(buf, 8)
end

local function parse_maxp_table(buf: buffer, meta: FontMetadata)
	if buffer.len(buf) < 6 then
		return
	end
	meta.num_glyphs = read_u16_be(buf, 4)
end

local function flavor_label(magic: number): string?
	if magic == 0x00010000 or magic == 0x74727565 then
		return "TrueType"
	elseif magic == 0x4F54544F then
		return "OpenType CFF"
	end
	return nil
end

local function read_table_bytes(rec: TableRecord, max_len: number): buffer?
	if rec.compressed or rec.length == 0 then
		return nil
	end
	local count = math.min(rec.length, max_len)
	local ok, data = pcall(strata.file.read_bytes, rec.offset, count)
	if not ok or not data or buffer.len(data) == 0 then
		return nil
	end
	return data
end

local function populate_tables(records: { [string]: TableRecord }, meta: FontMetadata)
	local head_rec = records["head"]
	if head_rec then
		local buf = read_table_bytes(head_rec, 64)
		if buf then
			parse_head_table(buf, meta)
		end
	end

	local hhea_rec = records["hhea"]
	if hhea_rec then
		local buf = read_table_bytes(hhea_rec, 40)
		if buf then
			parse_hhea_table(buf, meta)
		end
	end

	local maxp_rec = records["maxp"]
	if maxp_rec then
		local buf = read_table_bytes(maxp_rec, 16)
		if buf then
			parse_maxp_table(buf, meta)
		end
	end

	local name_rec = records["name"]
	if name_rec then
		local buf = read_table_bytes(name_rec, 65536)
		if buf then
			parse_name_table(buf, meta)
		end
	end
end

local function parse_sfnt_at(sfnt_offset: number, collection: boolean): FontMetadata?
	local ok_hdr, header = pcall(strata.file.read_bytes, sfnt_offset, 12)
	if not ok_hdr or not header or buffer.len(header) < 12 then
		return nil
	end
	local sfnt_magic = read_u32_be(header, 0)
	local format_name = flavor_label(sfnt_magic)
	if not format_name then
		return nil
	end

	local num_tables = read_u16_be(header, 4)
	if num_tables == 0 or num_tables > 512 then
		return nil
	end

	local dir_bytes = num_tables * 16
	local ok_dir, dir_buf = pcall(strata.file.read_bytes, sfnt_offset + 12, dir_bytes)
	if not ok_dir or not dir_buf then
		return nil
	end
	local records: { [string]: TableRecord } = {}
	local available = math.floor(buffer.len(dir_buf) / 16)

	for i = 0, available - 1 do
		local off = i * 16
		local tag = buffer.readstring(dir_buf, off, 4)
		local tbl_offset = read_u32_be(dir_buf, off + 8)
		local tbl_length = read_u32_be(dir_buf, off + 12)
		records[tag] = {
			tag = tag,
			offset = tbl_offset,
			length = tbl_length,
			compressed = false,
		}
	end

	local meta: FontMetadata = {
		format = if collection then "TrueType Collection" else format_name,
		flavor = if collection then format_name else nil,
		num_tables = num_tables,
		compressed_tables = false,
	}
	populate_tables(records, meta)
	return meta
end

local function parse_woff(header: buffer): FontMetadata?
	if buffer.len(header) < 44 then
		return nil
	end
	local flavor_magic = read_u32_be(header, 4)
	local num_tables = read_u16_be(header, 12)
	local total_sfnt_size = read_u32_be(header, 16)
	local major_ver = read_u16_be(header, 20)
	local minor_ver = read_u16_be(header, 22)

	local records: { [string]: TableRecord } = {}
	local any_compressed = false
	if num_tables > 0 and num_tables <= 512 then
		local ok_dir, dir_buf = pcall(strata.file.read_bytes, 44, num_tables * 20)
		if ok_dir and dir_buf then
			local available = math.floor(buffer.len(dir_buf) / 20)
			for i = 0, available - 1 do
				local off = i * 20
				local tag = buffer.readstring(dir_buf, off, 4)
				local tbl_offset = read_u32_be(dir_buf, off + 4)
				local comp_len = read_u32_be(dir_buf, off + 8)
				local orig_len = read_u32_be(dir_buf, off + 12)
				local is_comp = comp_len ~= orig_len
				if is_comp then
					any_compressed = true
				end
				records[tag] = {
					tag = tag,
					offset = tbl_offset,
					length = orig_len,
					compressed = is_comp,
				}
			end
		end
	end

	local meta: FontMetadata = {
		format = "WOFF",
		flavor = flavor_label(flavor_magic),
		num_tables = num_tables,
		woff_version = string.format("%d.%d", major_ver, minor_ver),
		total_sfnt_size = total_sfnt_size,
		compressed_tables = any_compressed,
	}
	populate_tables(records, meta)
	return meta
end

local function parse_woff2(header: buffer): FontMetadata?
	if buffer.len(header) < 48 then
		return nil
	end
	local flavor_magic = read_u32_be(header, 4)
	local num_tables = read_u16_be(header, 12)
	local total_sfnt_size = read_u32_be(header, 16)
	local major_ver = read_u16_be(header, 24)
	local minor_ver = read_u16_be(header, 26)

	return {
		format = "WOFF2",
		flavor = flavor_label(flavor_magic),
		num_tables = num_tables,
		woff_version = string.format("%d.%d", major_ver, minor_ver),
		total_sfnt_size = total_sfnt_size,
		compressed_tables = true,
	}
end

function M.parse(): FontMetadata?
	local ok, header = pcall(strata.file.read_bytes, 0, 48)
	if not ok or not header or buffer.len(header) < 12 then
		return nil
	end

	local magic = read_u32_be(header, 0)
	if magic == 0x774F4646 then
		return parse_woff(header)
	elseif magic == 0x774F4632 then
		return parse_woff2(header)
	elseif magic == 0x74746366 then
		if buffer.len(header) < 16 then
			return nil
		end
		local first_offset = read_u32_be(header, 12)
		return parse_sfnt_at(first_offset, true)
	end

	return parse_sfnt_at(0, false)
end

return M
