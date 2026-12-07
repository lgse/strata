--!strict
-- Compact pure-Luau JSON decoder for parsing `sqlite3 -json` output.

local M = {}

-- Distinct sentinel table representing JSON `null` so SQL NULL cells stay distinguishable.
M.NULL = table.freeze({ __strata_json_null = true })

local UTF8_REPLACEMENT = string.char(0xEF, 0xBF, 0xBD)

local function encode_utf8(cp: number): string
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

local ESCAPES: { [string]: string } = {
	['"'] = '"',
	["\\"] = "\\",
	["/"] = "/",
	b = "\b",
	f = "\f",
	n = "\n",
	r = "\r",
	t = "\t",
}

function M.decode(src: string): (any, string?)
	local pos = 1
	local len = #src

	local function skip_ws()
		local _, next_end = string.find(src, "^[ \t\r\n]+", pos)
		if next_end then
			pos = next_end + 1
		end
	end

	local parse_value: (depth: number) -> (any, string?)

	local function parse_string(): (string?, string?)
		pos += 1 -- consume opening quote
		local parts: { string } = {}
		local chunk_start = pos
		while pos <= len do
			local b = string.byte(src, pos)
			if b == 34 then -- '"'
				if pos > chunk_start then
					table.insert(parts, string.sub(src, chunk_start, pos - 1))
				end
				pos += 1
				return table.concat(parts), nil
			elseif b == 92 then -- '\'
				if pos > chunk_start then
					table.insert(parts, string.sub(src, chunk_start, pos - 1))
				end
				pos += 1
				if pos > len then
					return nil, "unterminated string escape"
				end
				local esc = string.sub(src, pos, pos)
				if esc == "u" then
					local hex = string.sub(src, pos + 1, pos + 4)
					local cp = tonumber(hex, 16)
					if #hex ~= 4 or not cp then
						return nil, "invalid unicode escape"
					end
					pos += 5
					if cp >= 0xD800 and cp <= 0xDBFF and string.sub(src, pos, pos + 1) == "\\u" then
						local low_hex = string.sub(src, pos + 2, pos + 5)
						local low = tonumber(low_hex, 16)
						if low and low >= 0xDC00 and low <= 0xDFFF then
							cp = 0x10000 + (cp - 0xD800) * 1024 + (low - 0xDC00)
							pos += 6
						end
					end
					table.insert(parts, encode_utf8(cp))
				else
					local mapped = ESCAPES[esc]
					if not mapped then
						return nil, "unknown escape \\" .. esc
					end
					table.insert(parts, mapped)
					pos += 1
				end
				chunk_start = pos
			else
				pos += 1
			end
		end
		return nil, "unterminated string"
	end

	local function parse_number(): (number?, string?)
		local s_start, s_end = string.find(src, "^%-?%d+%.?%d*[eE]?[%+%-]?%d*", pos)
		if not s_start or not s_end then
			return nil, "invalid number"
		end
		local num_str = string.sub(src, s_start, s_end)
		local num = tonumber(num_str)
		if not num then
			return nil, "malformed number: " .. num_str
		end
		pos = s_end + 1
		return num, nil
	end

	local function parse_array(depth: number): ({ any }?, string?)
		pos += 1 -- consume '['
		local arr: { any } = {}
		skip_ws()
		if string.byte(src, pos) == 93 then -- ']'
			pos += 1
			return arr, nil
		end
		while pos <= len do
			local val, err = parse_value(depth + 1)
			if err then
				return nil, err
			end
			table.insert(arr, val)
			skip_ws()
			local ch = string.byte(src, pos)
			if ch == 93 then
				pos += 1
				return arr, nil
			elseif ch == 44 then -- ','
				pos += 1
				skip_ws()
			else
				return nil, "expected ',' or ']' in array"
			end
		end
		return nil, "unterminated array"
	end

	local function parse_object(depth: number): ({ [string]: any }?, string?)
		pos += 1 -- consume '{'
		local obj: { [string]: any } = {}
		skip_ws()
		if string.byte(src, pos) == 125 then -- '}'
			pos += 1
			return obj, nil
		end
		while pos <= len do
			if string.byte(src, pos) ~= 34 then
				return nil, "expected string key in object"
			end
			local key, kerr = parse_string()
			if kerr or not key then
				return nil, kerr or "invalid object key"
			end
			skip_ws()
			if string.byte(src, pos) ~= 58 then -- ':'
				return nil, "expected ':' after object key"
			end
			pos += 1
			skip_ws()
			local val, verr = parse_value(depth + 1)
			if verr then
				return nil, verr
			end
			obj[key] = val
			skip_ws()
			local ch = string.byte(src, pos)
			if ch == 125 then
				pos += 1
				return obj, nil
			elseif ch == 44 then
				pos += 1
				skip_ws()
			else
				return nil, "expected ',' or '}' in object"
			end
		end
		return nil, "unterminated object"
	end

	parse_value = function(depth: number): (any, string?)
		if depth > 32 then
			return nil, "JSON nesting too deep"
		end
		skip_ws()
		if pos > len then
			return nil, "unexpected end of JSON"
		end
		local b = string.byte(src, pos)
		if b == 34 then
			return parse_string()
		elseif b == 91 then
			return parse_array(depth)
		elseif b == 123 then
			return parse_object(depth)
		elseif b == 116 and string.sub(src, pos, pos + 3) == "true" then
			pos += 4
			return true, nil
		elseif b == 102 and string.sub(src, pos, pos + 4) == "false" then
			pos += 5
			return false, nil
		elseif b == 110 and string.sub(src, pos, pos + 3) == "null" then
			pos += 4
			return M.NULL, nil
		elseif b == 45 or (b >= 48 and b <= 57) then
			return parse_number()
		end
		return nil, string.format("unexpected token at byte %d", pos)
	end

	local value, err = parse_value(0)
	if err then
		return nil, err
	end
	return value, nil
end

return M
