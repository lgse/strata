--!strict

local pem = require("./pem")

local M = {}

local MONTHS: { [string]: number } = {
	Jan = 1,
	Feb = 2,
	Mar = 3,
	Apr = 4,
	May = 5,
	Jun = 6,
	Jul = 7,
	Aug = 8,
	Sep = 9,
	Oct = 10,
	Nov = 11,
	Dec = 12,
}

type OpenSslDetails = {
	subject: string?,
	issuer: string?,
	not_before: string?,
	not_after: string?,
	serial: string?,
	fingerprint: string?,
	fingerprint_label: string?,
	extensions: { string },
}

local function trim(s: string): string
	local out = string.gsub(s, "^%s+", "")
	out = string.gsub(out, "%s+$", "")
	return out
end

-- Fills the %{name} placeholders of a translated message.
local function fill(message: string, values: { [string]: string | number }): string
	local filled = string.gsub(message, "%%{([%w_]+)}", function(name: string): string
		local value = values[name]
		return if type(value) == "number" then string.format("%d", value) else (value or "%{" .. name .. "}")
	end)
	return filled
end

local function cfg_string(cfg: JsonObject, key: string, default: string): string
	local v = cfg[key]
	if type(v) == "string" and #v > 0 then
		return v
	end
	return default
end

local function cfg_bool(cfg: JsonObject, key: string, default: boolean): boolean
	local v = cfg[key]
	if type(v) == "boolean" then
		return v
	end
	return default
end

-- Parses OpenSSL UTC timestamp strings such as "Jan  5 12:30:00 2028 GMT".
local function parse_openssl_time(date_str: string?): number?
	if not date_str then
		return nil
	end
	local mon_s, day_s, hour_s, min_s, sec_s, year_s =
		string.match(date_str, "^(%a+)%s+(%d+)%s+(%d+):(%d+):(%d+)%s+(%d+)")
	if not mon_s then
		return nil
	end
	local month = MONTHS[mon_s]
	local day = tonumber(day_s)
	local hour = tonumber(hour_s)
	local min = tonumber(min_s)
	local sec = tonumber(sec_s)
	local year = tonumber(year_s)
	if not month or not day or not hour or not min or not sec or not year then
		return nil
	end
	local ok, ts = pcall(os.time, {
		year = year,
		month = month,
		day = day,
		hour = hour,
		min = min,
		sec = sec,
	})
	if ok and type(ts) == "number" then
		return ts
	end
	return nil
end

local function validity_badge(not_before: string?, not_after: string?): PreviewBadge?
	local ok_now, now = pcall(os.time)
	if not ok_now or type(now) ~= "number" then
		return nil
	end
	local nb = parse_openssl_time(not_before)
	local na = parse_openssl_time(not_after)
	if na and now > na then
		return { label = strata.i18n.tr("Expired"), tone = "danger" }
	end
	if nb and now < nb then
		return { label = strata.i18n.tr("Not yet valid"), tone = "warning" }
	end
	if na then
		local remaining_days = (na - now) / 86400
		if remaining_days <= 30 then
			return { label = strata.i18n.tr("Expiring soon"), tone = "warning" }
		end
		return { label = strata.i18n.tr("Valid"), tone = "success" }
	end
	return nil
end

local function parse_openssl_output(stdout: string): OpenSslDetails
	local details: OpenSslDetails = {
		extensions = {},
	}
	local in_ext = false
	for raw_line in string.gmatch(stdout, "[^\r\n]+") do
		local line = trim(raw_line)
		local subj = string.match(line, "^subject%s*=%s*(.+)$")
		local iss = string.match(line, "^issuer%s*=%s*(.+)$")
		local nb = string.match(line, "^notBefore%s*=%s*(.+)$")
		local na = string.match(line, "^notAfter%s*=%s*(.+)$")
		local serial = string.match(line, "^serial%s*=%s*(.+)$")
		local fp_label, fp_val = string.match(line, "^([A-Za-z0-9%-]+)%s+[Ff]ingerprint%s*=%s*(.+)$")

		if subj then
			details.subject = trim(subj)
			in_ext = false
		elseif iss then
			details.issuer = trim(iss)
			in_ext = false
		elseif nb then
			details.not_before = trim(nb)
			in_ext = false
		elseif na then
			details.not_after = trim(na)
			in_ext = false
		elseif serial then
			details.serial = trim(serial)
			in_ext = false
		elseif fp_label and fp_val then
			details.fingerprint_label = string.upper(fp_label)
			details.fingerprint = trim(fp_val)
			in_ext = false
		elseif string.find(line, "X509v3", 1, true) then
			table.insert(details.extensions, line)
			in_ext = true
		elseif in_ext and #line > 0 then
			table.insert(details.extensions, line)
		end
	end
	return details
end

local function safe_cli_path(path: string): string
	if string.sub(path, 1, 1) == "-" then
		return "./" .. path
	end
	return path
end

local function run_openssl(
	file_path: string,
	inform: string,
	hash_alg: string,
	show_extensions: boolean
): OpenSslDetails?
	local digest_flag = if hash_alg == "sha1" then "-sha1" else "-sha256"
	local args: { string } = {
		"x509",
		"-inform",
		inform,
		"-in",
		safe_cli_path(file_path),
		"-noout",
		"-subject",
		"-issuer",
		"-dates",
		"-serial",
		"-fingerprint",
		digest_flag,
	}
	if show_extensions then
		table.insert(args, "-ext")
		table.insert(args, "subjectAltName,keyUsage,extendedKeyUsage,basicConstraints")
	end

	local ok, out = pcall(strata.process.run, {
		program = "openssl",
		args = args,
		timeout_ms = 3000,
	})
	if not ok or not out or out.exit_code ~= 0 or out.timed_out or #out.stdout == 0 then
		return nil
	end
	local parsed = parse_openssl_output(out.stdout)
	if not parsed.subject and not parsed.issuer and not parsed.fingerprint then
		return nil
	end
	return parsed
end

local function summarize_block_labels(blocks: { pem.PemBlock }): string
	local counts: { [string]: number } = {}
	local order: { string } = {}
	for _, blk in blocks do
		if not counts[blk.label] then
			counts[blk.label] = 1
			table.insert(order, blk.label)
		else
			counts[blk.label] += 1
		end
	end
	local parts: { string } = {}
	for _, label in order do
		local c = counts[label]
		if c > 1 then
			table.insert(parts, string.format("%s ×%d", label, c))
		else
			table.insert(parts, label)
		end
	end
	return table.concat(parts, ", ")
end

function M.preview(ctx: PreviewCtx): SimplePreview?
	local ok_read, raw = pcall(strata.file.read_bytes, 0, 262144)
	if not ok_read or not raw or buffer.len(raw) == 0 then
		return nil
	end

	local structure = pem.inspect(raw)
	if not structure then
		return nil
	end

	local hash_alg = cfg_string(ctx.config, "fingerprint_hash", "sha256")
	local show_extensions = cfg_bool(ctx.config, "show_extensions", false)
	local show_pem_details = cfg_bool(ctx.config, "show_pem_details", true)

	local badges: { PreviewBadge } = {}
	if structure.has_certificate then
		table.insert(badges, { label = "X.509", tone = "accent" })
	end
	table.insert(badges, { label = structure.encoding, tone = "muted" })
	if structure.has_private_key then
		table.insert(badges, { label = strata.i18n.tr("Private Key"), tone = "warning" })
	end

	local details: OpenSslDetails? = nil
	if structure.has_certificate then
		details = run_openssl(ctx.file.path, structure.encoding, hash_alg, show_extensions)
	end

	local info: { InfoEntry } = {}
	local notices: { string } = {}
	local actions: { SimpleAction } = {}
	local header_details: { string } = { structure.encoding }

	if details then
		local status_badge = validity_badge(details.not_before, details.not_after)
		if status_badge then
			table.insert(badges, status_badge)
			table.insert(header_details, status_badge.label)
		end

		if details.subject then
			table.insert(info, { label = strata.i18n.tr("SUBJECT"), value = details.subject, copyable = true })
		end
		if details.issuer then
			table.insert(info, { label = strata.i18n.tr("ISSUER"), value = details.issuer, copyable = true })
		end
		if details.not_before then
			table.insert(info, {
				label = strata.i18n.tr("VALID FROM"),
				value = details.not_before,
				monospace = true,
			})
		end
		if details.not_after then
			table.insert(info, {
				label = strata.i18n.tr("VALID UNTIL"),
				value = details.not_after,
				monospace = true,
			})
		end
		if details.serial then
			table.insert(info, {
				label = strata.i18n.tr("SERIAL"),
				value = details.serial,
				monospace = true,
				copyable = true,
			})
		end
		if details.fingerprint then
			local fp_label = fill(strata.i18n.tr("%{algorithm} FINGERPRINT"), {
				algorithm = details.fingerprint_label or string.upper(hash_alg),
			})
			table.insert(info, {
				label = fp_label,
				value = details.fingerprint,
				monospace = true,
				copyable = true,
			})
			table.insert(actions, {
				label = strata.i18n.tr("Copy fingerprint"),
				icon = "strata-copy",
				handler = "copy_fingerprint",
				payload = details.fingerprint,
			})
		end
		if show_extensions and #details.extensions > 0 then
			table.insert(info, {
				label = strata.i18n.tr("EXTENSIONS"),
				value = table.concat(details.extensions, " · "),
				monospace = true,
			})
		end
	elseif structure.has_certificate then
		table.insert(badges, { label = strata.i18n.tr("Header Summary"), tone = "muted" })
		table.insert(
			notices,
			strata.i18n.tr("OpenSSL was unavailable; showing pure-Luau PEM/ASN.1 structural summary.")
		)
	else
		table.insert(notices, strata.i18n.tr("No X.509 certificate block found; showing PEM container summary."))
	end

	if show_pem_details or not details then
		if structure.x509_version then
			table.insert(info, {
				label = strata.i18n.tr("X.509 VERSION"),
				value = structure.x509_version,
				monospace = true,
			})
		end
		if structure.encoding == "PEM" then
			table.insert(info, {
				label = strata.i18n.tr("PEM BLOCKS"),
				value = tostring(#structure.blocks),
				monospace = true,
			})
			table.insert(info, {
				label = strata.i18n.tr("BLOCK TYPES"),
				value = summarize_block_labels(structure.blocks),
			})
			table.insert(
				header_details,
				fill(strata.i18n.tr("%{count} PEM block(s)"), { count = #structure.blocks })
			)
		end
		if structure.der_size > 0 then
			table.insert(info, {
				label = strata.i18n.tr("DER SIZE"),
				value = string.format("%d B", structure.der_size),
				monospace = true,
			})
		end
	end

	return ui.simple_preview({
		header_details = header_details,
		badges = badges,
		info = info,
		notices = notices,
		actions = actions,
	})
end

function M.on_action(_state: any, action_id: string, payload: JsonValue?)
	if action_id == "copy_fingerprint" and type(payload) == "string" and #payload > 0 then
		pcall(strata.clipboard.copy, payload)
	end
end

return M
