--!strict
-- Pure-Luau Tailscale LocalAPI status parser, peer filter, sorter, and RFC 3986
-- SFTP URI builder for the bundled `strata.tailscale-sftp` sidebar plugin.

local M = {}

M.SECTION_ID = "tailscale"

export type TranslateFn = (key: string) -> string

export type DeviceOverride = {
	device: string,
	username: string?,
	port: number?,
	path: string?,
	hidden: boolean,
}

export type PluginConfig = {
	default_username: string,
	default_path: string,
	default_port: number,
	address_mode: string,
	show_offline: boolean,
	show_self: boolean,
	ssh_only: boolean,
	tag_filter: { [string]: boolean },
	has_tag_filter: boolean,
	sort_by: string,
	device_overrides: { DeviceOverride },
}

type SortableItem = {
	item: SidebarItem,
	disabled: boolean,
	sort_label: string,
}

local DEFAULT_PORT = 22
local MAX_ITEM_ID_BYTES = 64
local MAX_SIDEBAR_URI_BYTES = 1024
local MAX_MATCH_URIS = 4

local function trim(raw: string): string
	return (string.match(raw, "^%s*(.-)%s*$") or "")
end

function M.tr_fallback(tr_fn: TranslateFn?, key: string, fallback: string?): string
	local translated = if tr_fn then tr_fn(key) else key
	if type(translated) ~= "string" or #translated == 0 then
		return fallback or key
	end
	if fallback and translated == key then
		return fallback
	end
	return translated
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
	if type(v) == "string" then
		return v
	end
	return default
end

local function valid_port(raw: any): number?
	if type(raw) ~= "number" or raw ~= raw then
		return nil
	end
	local p = math.floor(raw)
	if p >= 1 and p <= 65535 then
		return p
	end
	return nil
end

local function parse_tag_filter(raw: any): ({ [string]: boolean }, boolean)
	local set: { [string]: boolean } = {}
	local has_any = false
	if type(raw) ~= "table" then
		return set, false
	end
	for _, entry in raw do
		if type(entry) == "string" then
			local normalized = string.lower(trim(entry))
			if #normalized > 0 then
				set[normalized] = true
				has_any = true
			end
		end
	end
	return set, has_any
end

local function parse_device_overrides(raw: any): { DeviceOverride }
	local out: { DeviceOverride } = {}
	if type(raw) ~= "table" then
		return out
	end
	for _, entry in raw do
		if type(entry) == "table" and type(entry.device) == "string" then
			local device = string.lower(trim(entry.device))
			device = (string.gsub(device, "%.+$", ""))
			if #device > 0 then
				local username: string? = nil
				if type(entry.username) == "string" then
					local u = trim(entry.username)
					if #u > 0 then
						username = u
					end
				end
				local path: string? = nil
				if type(entry.path) == "string" then
					local p = trim(entry.path)
					if #p > 0 then
						path = p
					end
				end
				table.insert(out, {
					device = device,
					username = username,
					port = valid_port(entry.port),
					path = path,
					hidden = entry.hidden == true,
				})
			end
		end
	end
	return out
end

function M.parse_config(raw_cfg: JsonObject?): PluginConfig
	local cfg: JsonObject = if type(raw_cfg) == "table" then raw_cfg else {}
	local tag_set, has_tags = parse_tag_filter(cfg["tag_filter"])
	local address_mode = cfg_string(cfg, "address_mode", "magic_dns")
	if address_mode ~= "tailscale_ip" then
		address_mode = "magic_dns"
	end
	local sort_by = cfg_string(cfg, "sort_by", "online_then_name")
	if sort_by ~= "name" then
		sort_by = "online_then_name"
	end
	return {
		default_username = cfg_string(cfg, "default_username", ""),
		default_path = cfg_string(cfg, "default_path", "/"),
		default_port = valid_port(cfg["default_port"]) or DEFAULT_PORT,
		address_mode = address_mode,
		show_offline = cfg_bool(cfg, "show_offline", true),
		show_self = cfg_bool(cfg, "show_self", false),
		ssh_only = cfg_bool(cfg, "ssh_only", false),
		tag_filter = tag_set,
		has_tag_filter = has_tags,
		sort_by = sort_by,
		device_overrides = parse_device_overrides(cfg["device_overrides"]),
	}
end

local function percent_encode_unreserved(raw: string): string
	local no_nul = string.gsub(raw, "%z", "")
	return (string.gsub(no_nul, "[^A-Za-z0-9%-%.%_%~]", function(ch: string): string
		return string.format("%%%02X", string.byte(ch))
	end))
end

local function is_valid_ipv4(ip: string): boolean
	local a, b, c, d = string.match(ip, "^(%d+)%.(%d+)%.(%d+)%.(%d+)$")
	if not a or not b or not c or not d then
		return false
	end
	for _, oct in { a, b, c, d } do
		if #oct > 1 and string.sub(oct, 1, 1) == "0" then
			return false
		end
		local n = tonumber(oct)
		if n == nil or n > 255 then
			return false
		end
	end
	return true
end

local function count_ipv6_groups(part: string, allow_ipv4_tail: boolean): number?
	if #part == 0 then
		return 0
	end
	if string.sub(part, 1, 1) == ":" or string.sub(part, -1) == ":" then
		return nil
	end
	local tokens: { string } = {}
	local start_idx = 1
	while true do
		local colon = string.find(part, ":", start_idx, true)
		if colon then
			table.insert(tokens, string.sub(part, start_idx, colon - 1))
			start_idx = colon + 1
		else
			table.insert(tokens, string.sub(part, start_idx))
			break
		end
	end
	local groups = 0
	for i, tok in tokens do
		if allow_ipv4_tail and i == #tokens and string.find(tok, ".", 1, true) ~= nil then
			if not is_valid_ipv4(tok) then
				return nil
			end
			groups += 2
		else
			if #tok < 1 or #tok > 4 or string.match(tok, "^%x+$") == nil then
				return nil
			end
			groups += 1
		end
	end
	return groups
end

local function is_valid_ipv6(ip: string): boolean
	if #ip < 2 or string.find(ip, ":", 1, true) == nil then
		return false
	end
	if string.match(ip, "^[0-9A-Fa-f:%.]+$") == nil or string.find(ip, ":::", 1, true) ~= nil then
		return false
	end
	local dbl_start, dbl_end = string.find(ip, "::", 1, true)
	if dbl_start and dbl_end then
		if string.find(ip, "::", dbl_end + 1, true) ~= nil then
			return false
		end
		local left = string.sub(ip, 1, dbl_start - 1)
		local right = string.sub(ip, dbl_end + 1)
		local left_groups = count_ipv6_groups(left, false)
		local right_groups = count_ipv6_groups(right, true)
		return left_groups ~= nil and right_groups ~= nil and (left_groups + right_groups) < 8
	end
	local total = count_ipv6_groups(ip, true)
	return total == 8
end

local function is_valid_dns_host(host: string): boolean
	if #host == 0 then
		return false
	end
	local first = string.sub(host, 1, 1)
	if first == "-" or first == "." or string.find(host, "..", 1, true) ~= nil then
		return false
	end
	return string.match(host, "^[A-Za-z0-9%.%-]+$") ~= nil
end

local function strip_dns_name(raw: any): string?
	if type(raw) ~= "string" then
		return nil
	end
	local cleaned = string.gsub(trim(raw), "%.+$", "")
	if not is_valid_dns_host(cleaned) then
		return nil
	end
	return cleaned
end

local function extract_ips(raw_ips: any): (string?, string?, { string })
	local ipv4: string? = nil
	local ipv6: string? = nil
	local all: { string } = {}
	if type(raw_ips) ~= "table" then
		return nil, nil, all
	end
	for _, entry in raw_ips do
		if type(entry) == "string" then
			local ip = trim(entry)
			if is_valid_ipv4(ip) then
				if not ipv4 then
					ipv4 = ip
				end
				table.insert(all, ip)
			elseif is_valid_ipv6(ip) then
				if not ipv6 then
					ipv6 = ip
				end
				table.insert(all, ip)
			end
		end
	end
	return ipv4, ipv6, all
end

local function encode_username(raw: string?): string?
	if type(raw) ~= "string" then
		return nil
	end
	local trimmed = trim(raw)
	if #trimmed == 0 or string.sub(trimmed, 1, 1) == "-" then
		return nil
	end
	-- Reject control characters, NUL, and userinfo delimiters forbidden by
	-- Strata's URI validator (prevents inline password/auth_params smuggling).
	if string.match(trimmed, "[%z\1-\31\127:;/@]") ~= nil then
		return nil
	end
	return percent_encode_unreserved(trimmed)
end

function M.normalize_remote_path(raw: string?): string
	if type(raw) ~= "string" then
		return "/"
	end
	local cleaned = trim((string.gsub(raw, "%z", "")))
	if #cleaned == 0 or cleaned == "/" then
		return "/"
	end
	local segments: { string } = {}
	for segment in string.gmatch(cleaned, "[^/]+") do
		if segment == "." then
			-- Skip current-directory markers.
		elseif segment == ".." then
			if #segments > 0 then
				table.remove(segments)
			end
		else
			table.insert(segments, percent_encode_unreserved(segment))
		end
	end
	if #segments == 0 then
		return "/"
	end
	return "/" .. table.concat(segments, "/")
end

export type SftpUriSpec = {
	dns_name: string?,
	tailscale_ips: { string }?,
	address_mode: string?,
	username: string?,
	port: number?,
	path: string?,
}

local function format_sftp_uri(
	host: string,
	is_v6: boolean,
	userinfo: string?,
	port_suffix: string,
	path: string
): string?
	local authority_host = if is_v6 then "[" .. host .. "]" else host
	local uri = if userinfo
		then "sftp://" .. userinfo .. "@" .. authority_host .. port_suffix .. path
		else "sftp://" .. authority_host .. port_suffix .. path
	if #uri > MAX_SIDEBAR_URI_BYTES then
		return nil
	end
	return uri
end

function M.build_sftp_uri(spec: SftpUriSpec): string?
	local dns_host = strip_dns_name(spec.dns_name)
	local ipv4, ipv6 = extract_ips(spec.tailscale_ips)

	local host: string? = nil
	local is_v6 = false
	if spec.address_mode == "tailscale_ip" then
		if ipv4 then
			host = ipv4
		elseif ipv6 then
			host = ipv6
			is_v6 = true
		elseif dns_host then
			host = dns_host
		end
	else
		if dns_host then
			host = dns_host
		elseif ipv4 then
			host = ipv4
		elseif ipv6 then
			host = ipv6
			is_v6 = true
		end
	end

	if not host then
		return nil
	end

	local userinfo = encode_username(spec.username)
	local port = valid_port(spec.port)
	local port_suffix = if port and port ~= DEFAULT_PORT then ":" .. tostring(port) else ""
	local path = M.normalize_remote_path(spec.path)
	return format_sftp_uri(host, is_v6, userinfo, port_suffix, path)
end

local function build_match_uris(
	primary_uri: string,
	dns_host: string?,
	ipv4: string?,
	ipv6: string?,
	spec: SftpUriSpec
): { string }?
	local userinfo = encode_username(spec.username)
	local port = valid_port(spec.port)
	local port_suffix = if port and port ~= DEFAULT_PORT then ":" .. tostring(port) else ""
	local path = M.normalize_remote_path(spec.path)

	local candidates: { { host: string, is_v6: boolean } } = {}
	if dns_host then
		table.insert(candidates, { host = dns_host, is_v6 = false })
	end
	if ipv4 then
		table.insert(candidates, { host = ipv4, is_v6 = false })
	end
	if ipv6 then
		table.insert(candidates, { host = ipv6, is_v6 = true })
	end

	local matches: { string } = {}
	local seen: { [string]: boolean } = { [primary_uri] = true }
	for _, entry in candidates do
		if #matches >= MAX_MATCH_URIS then
			break
		end
		local alt = format_sftp_uri(entry.host, entry.is_v6, userinfo, port_suffix, path)
		if alt and not seen[alt] then
			seen[alt] = true
			table.insert(matches, alt)
		end
	end
	if #matches == 0 then
		return nil
	end
	return matches
end

function M.os_icon(raw_os: any): string
	if type(raw_os) ~= "string" then
		return "network"
	end
	local lower = string.lower(trim(raw_os))
	if lower == "linux" or lower == "freebsd" or lower == "openbsd" then
		return "terminal"
	elseif lower == "macos" or lower == "windows" then
		return "monitor"
	elseif lower == "ios" or lower == "android" then
		return "smartphone"
	end
	return "network"
end

local function is_mullvad_exit_node(peer: { [string]: any }): boolean
	if type(peer.Tags) == "table" then
		for _, tag in peer.Tags do
			if type(tag) == "string" and string.lower(trim(tag)) == "tag:mullvad-exit-node" then
				return true
			end
		end
	end
	if type(peer.DNSName) == "string" then
		local lower = string.lower(trim(peer.DNSName))
		if string.sub(lower, -15) == ".mullvad.ts.net" or string.sub(lower, -16) == ".mullvad.ts.net." then
			return true
		end
	end
	return false
end

local function matches_tag_filter(peer: { [string]: any }, filter: { [string]: boolean }): boolean
	if type(peer.Tags) ~= "table" then
		return false
	end
	for _, tag in peer.Tags do
		if type(tag) == "string" then
			local normalized = string.lower(trim(tag))
			if filter[normalized] then
				return true
			end
		end
	end
	return false
end

local function has_ssh_host_keys(peer: { [string]: any }): boolean
	local keys = peer.sshHostKeys
	return type(keys) == "table" and #keys >= 1
end

local function find_device_override(
	overrides: { DeviceOverride },
	short_dns: string?,
	full_dns: string?,
	host_name: string?,
	ips: { string }
): DeviceOverride?
	if #overrides == 0 then
		return nil
	end
	local candidates: { [string]: boolean } = {}
	if short_dns and #short_dns > 0 then
		candidates[string.lower(short_dns)] = true
	end
	if full_dns and #full_dns > 0 then
		candidates[string.lower(full_dns)] = true
	end
	if host_name and #host_name > 0 then
		candidates[string.lower(host_name)] = true
	end
	for _, ip in ips do
		candidates[string.lower(ip)] = true
	end

	for _, ov in overrides do
		if candidates[ov.device] then
			return ov
		end
	end
	return nil
end

local function sanitize_item_id(raw: any): string?
	if type(raw) ~= "string" then
		return nil
	end
	local trimmed = trim(raw)
	if #trimmed == 0 then
		return nil
	end
	local cleaned = string.gsub(trimmed, "[^A-Za-z0-9._:%-]", "-")
	cleaned = string.sub(cleaned, 1, MAX_ITEM_ID_BYTES)
	if #cleaned == 0 then
		return nil
	end
	return cleaned
end

local function build_subtitle(
	primary_ip: string?,
	raw_os: any,
	status_text: string
): string
	local parts: { string } = {}
	if primary_ip and #primary_ip > 0 then
		table.insert(parts, primary_ip)
	end
	if type(raw_os) == "string" then
		local os_trimmed = trim(raw_os)
		if #os_trimmed > 0 then
			table.insert(parts, os_trimmed)
		end
	end
	table.insert(parts, status_text)
	return table.concat(parts, " · ")
end

local function build_peer_actions(
	disabled: boolean,
	primary_ip: string?,
	sftp_uri: string,
	tr_fn: TranslateFn?
): { SidebarItemAction }
	local actions: { SidebarItemAction } = {}
	if disabled then
		table.insert(actions, {
			id = "connect_anyway",
			label = M.tr_fallback(tr_fn, "Connect anyway", "Connect anyway"),
			icon = "network",
			kind = "open_uri",
			uri = sftp_uri,
		})
	end
	if primary_ip then
		table.insert(actions, {
			id = "copy_ip",
			label = M.tr_fallback(tr_fn, "Copy Tailscale IP", "Copy Tailscale IP"),
			icon = "copy",
			kind = "copy_text",
			text = primary_ip,
		})
	end
	table.insert(actions, {
		id = "copy_sftp",
		label = M.tr_fallback(tr_fn, "Copy SFTP address", "Copy SFTP address"),
		icon = "symlink",
		kind = "copy_text",
		text = sftp_uri,
	})
	table.insert(actions, {
		id = "refresh",
		label = M.tr_fallback(tr_fn, "Refresh", "Refresh"),
		icon = "refresh",
		kind = "refresh",
	})
	return actions
end

local function build_peer_item(
	peer: { [string]: any },
	map_key: string?,
	cfg: PluginConfig,
	tr_fn: TranslateFn?
): SortableItem?
	if peer.ShareeNode == true or is_mullvad_exit_node(peer) then
		return nil
	end

	local dns_host = strip_dns_name(peer.DNSName)
	local short_dns: string? = if dns_host then string.match(dns_host, "^([^%.]+)") else nil
	local host_name: string? = nil
	if type(peer.HostName) == "string" then
		local trimmed_host = trim(peer.HostName)
		if #trimmed_host > 0 then
			host_name = trimmed_host
		end
	end
	local ipv4, ipv6, all_ips = extract_ips(peer.TailscaleIPs)
	local primary_ip = ipv4 or ipv6

	local ov = find_device_override(cfg.device_overrides, short_dns, dns_host, host_name, all_ips)
	if (ov and ov.hidden) or (cfg.has_tag_filter and not matches_tag_filter(peer, cfg.tag_filter)) then
		return nil
	end
	if cfg.ssh_only and not has_ssh_host_keys(peer) then
		return nil
	end

	local expired = peer.Expired == true
	local is_online = (peer.Online == true) and not expired
	if not cfg.show_offline and not is_online then
		return nil
	end

	local uri_spec: SftpUriSpec = {
		dns_name = peer.DNSName,
		tailscale_ips = all_ips,
		address_mode = cfg.address_mode,
		username = if ov and ov.username then ov.username else cfg.default_username,
		port = if ov and ov.port then ov.port else cfg.default_port,
		path = if ov and ov.path then ov.path else cfg.default_path,
	}
	local sftp_uri = M.build_sftp_uri(uri_spec)
	if not sftp_uri then
		return nil
	end
	local match_uris = build_match_uris(sftp_uri, dns_host, ipv4, ipv6, uri_spec)

	local item_id = sanitize_item_id(peer.ID)
		or sanitize_item_id(map_key)
		or sanitize_item_id(primary_ip)
		or sanitize_item_id(dns_host)
	local label = short_dns or host_name or primary_ip
	if not item_id or not label then
		return nil
	end

	local status_key = if expired then "Expired" elseif is_online then "Online" else "Offline"
	local status_text = M.tr_fallback(tr_fn, status_key, status_key)
	local disabled = not is_online

	local item: SidebarItem = {
		id = item_id,
		label = label,
		subtitle = build_subtitle(primary_ip, peer.OS, status_text),
		icon = M.os_icon(peer.OS),
		uri = sftp_uri,
		match_uris = match_uris,
		badge = {
			dot = true,
			tone = if is_online then "success" else "muted",
		},
		disabled = disabled,
		actions = build_peer_actions(disabled, primary_ip, sftp_uri, tr_fn),
	}

	return {
		item = item,
		disabled = disabled,
		sort_label = string.lower(label),
	}
end

function M.build_section(
	status: { [string]: any },
	raw_cfg: JsonObject?,
	tr_fn: TranslateFn?
): SidebarSectionUpdate
	local cfg = M.parse_config(raw_cfg)
	local entries: { SortableItem } = {}

	if cfg.show_self and type(status.Self) == "table" then
		local self_entry = build_peer_item(status.Self, "self", cfg, tr_fn)
		if self_entry then
			table.insert(entries, self_entry)
		end
	end

	if type(status.Peer) == "table" then
		for map_key, peer in status.Peer do
			if type(peer) == "table" then
				local key_str: string? = if type(map_key) == "string" then map_key else nil
				local built = build_peer_item(peer, key_str, cfg, tr_fn)
				if built then
					table.insert(entries, built)
				end
			end
		end
	end

	table.sort(entries, function(a: SortableItem, b: SortableItem): boolean
		if cfg.sort_by == "online_then_name" and a.disabled ~= b.disabled then
			return not a.disabled
		end
		if a.sort_label ~= b.sort_label then
			return a.sort_label < b.sort_label
		end
		if a.item.label ~= b.item.label then
			return a.item.label < b.item.label
		end
		return a.item.id < b.item.id
	end)

	local items: { SidebarItem } = {}
	for _, entry in entries do
		table.insert(items, entry.item)
	end

	return {
		id = M.SECTION_ID,
		items = items,
	}
end

return M
