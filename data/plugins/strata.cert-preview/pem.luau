--!strict
-- Pure-Luau PEM block and ASN.1 DER structural inspector.

export type PemBlock = {
	label: string,
	body_b64: string,
	der_size: number,
}

export type CertStructure = {
	encoding: "PEM" | "DER",
	blocks: { PemBlock },
	has_certificate: boolean,
	has_private_key: boolean,
	der_size: number,
	asn1_valid: boolean,
	x509_version: string?,
}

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
		local c3_b = string.byte(clean, i + 2)
		local c4_b = string.byte(clean, i + 3)
		local c3 = if c3_b == 61 then 0 else B64_LOOKUP[c3_b]
		local c4 = if c4_b == 61 then 0 else B64_LOOKUP[c4_b]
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

-- Parses an ASN.1 DER TLV header starting at 0-based `offset`.
-- Returns (tag, content_offset, content_len) or nil if malformed.
local function read_der_tlv(buf: buffer, offset: number): (number?, number?, number?)
	local total = buffer.len(buf)
	if offset + 2 > total then
		return nil, nil, nil
	end
	local tag = buffer.readu8(buf, offset)
	local len_byte = buffer.readu8(buf, offset + 1)
	if len_byte < 0x80 then
		local content_off = offset + 2
		if content_off + len_byte > total then
			return nil, nil, nil
		end
		return tag, content_off, len_byte
	end
	local num_bytes = len_byte - 0x80
	if num_bytes == 0 or num_bytes > 4 or offset + 2 + num_bytes > total then
		return nil, nil, nil
	end
	local length = 0
	for i = 0, num_bytes - 1 do
		length = length * 256 + buffer.readu8(buf, offset + 2 + i)
	end
	local content_off = offset + 2 + num_bytes
	if content_off + length > total then
		return nil, nil, nil
	end
	return tag, content_off, length
end

-- Validates outer X.509 Certificate SEQUENCE -> TBSCertificate SEQUENCE and extracts version.
local function inspect_asn1_cert(der: buffer): (boolean, string?)
	local outer_tag, outer_off, outer_len = read_der_tlv(der, 0)
	if outer_tag ~= 0x30 or not outer_off or not outer_len then
		return false, nil
	end

	local tbs_tag, tbs_off, tbs_len = read_der_tlv(der, outer_off)
	if tbs_tag ~= 0x30 or not tbs_off or not tbs_len or (tbs_off + tbs_len) > (outer_off + outer_len) then
		return false, nil
	end

	local first_tag, first_off, first_len = read_der_tlv(der, tbs_off)
	if first_tag == 0xA0 and first_off and first_len then
		local int_tag, int_off, int_len = read_der_tlv(der, first_off)
		if int_tag == 0x02 and int_off and int_len == 1 then
			local ver = buffer.readu8(der, int_off)
			return true, string.format("v%d", ver + 1)
		end
	elseif first_tag == 0x02 then
		-- Version field omitted defaults to X.509 v1.
		return true, "v1"
	end

	return true, nil
end

local function parse_pem_blocks(text: string): { PemBlock }
	local blocks: { PemBlock } = {}
	local pos = 1
	while pos <= #text do
		local b_start, b_end, label = string.find(text, "%-%-%-%-%-BEGIN ([A-Z0-9 %-]+)%-%-%-%-%-", pos)
		if not b_start or not b_end or not label then
			break
		end
		local escaped_label = string.gsub(label, "([%-%.%+%[%]%(%)%$%^%%%?%*])", "%%%1")
		local e_start, e_end = string.find(text, "%-%-%-%-%-END " .. escaped_label .. "%-%-%-%-%-", b_end + 1)
		if not e_start or not e_end then
			break
		end
		local body = string.sub(text, b_end + 1, e_start - 1)
		local decoded = decode_base64(body)
		local der_size = if decoded then buffer.len(decoded) else 0
		table.insert(blocks, {
			label = label,
			body_b64 = body,
			der_size = der_size,
		})
		pos = e_end + 1
	end
	return blocks
end

function M.inspect(raw: buffer): CertStructure?
	local total = buffer.len(raw)
	if total == 0 then
		return nil
	end

	local text = buffer.readstring(raw, 0, total)
	if string.find(text, "-----BEGIN ", 1, true) then
		local blocks = parse_pem_blocks(text)
		if #blocks == 0 then
			return nil
		end

		local has_cert = false
		local has_key = false
		local first_cert_b64: string? = nil
		local first_der_size = 0

		for _, blk in blocks do
			if string.find(blk.label, "CERTIFICATE", 1, true) and not string.find(blk.label, "REQUEST", 1, true) then
				has_cert = true
				if not first_cert_b64 then
					first_cert_b64 = blk.body_b64
					first_der_size = blk.der_size
				end
			end
			if string.find(blk.label, "PRIVATE KEY", 1, true) then
				has_key = true
			end
		end

		local asn1_valid = false
		local x509_ver: string? = nil
		if first_cert_b64 then
			local decoded = decode_base64(first_cert_b64)
			if decoded then
				asn1_valid, x509_ver = inspect_asn1_cert(decoded)
				first_der_size = buffer.len(decoded)
			end
		end

		return {
			encoding = "PEM",
			blocks = blocks,
			has_certificate = has_cert,
			has_private_key = has_key,
			der_size = first_der_size,
			asn1_valid = asn1_valid,
			x509_version = x509_ver,
		}
	end

	-- Otherwise check if this is a raw ASN.1 DER X.509 certificate.
	local asn1_valid, x509_ver = inspect_asn1_cert(raw)
	if not asn1_valid then
		return nil
	end

	return {
		encoding = "DER",
		blocks = {},
		has_certificate = true,
		has_private_key = false,
		der_size = total,
		asn1_valid = true,
		x509_version = x509_ver,
	}
end

return M
