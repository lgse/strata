--!strict
-- Bundled Strata Tailscale SFTP sidebar plugin (`api_version = 3`).
-- Queries tailscaled's read-only LocalAPI over an allowlisted Unix domain socket
-- and builds navigable `sftp://` sidebar rows with OS icons and status badges.

local tailscale = require("./tailscale")

local M = {}

local PRIMARY_SOCKET = "/run/tailscale/tailscaled.sock"
local FALLBACK_SOCKET = "/var/run/tailscale/tailscaled.sock"
local STATUS_PATH = "/localapi/v0/status"
local STATUS_HOST = "local-tailscaled.sock"
local REQUEST_TIMEOUT_MS = 2000

local function tr(key: string): string
	return tailscale.tr_fallback(strata.i18n.tr, key, key)
end

local function empty_snapshot(): SidebarSnapshot
	return {
		sections = {
			{
				id = tailscale.SECTION_ID,
				items = {},
			},
		},
	}
end

local function error_snapshot(message: string): SidebarSnapshot
	return {
		sections = {
			{
				id = tailscale.SECTION_ID,
				items = {},
				error_text = message,
			},
		},
	}
end

local function is_not_found_error(err: any): boolean
	local msg = string.lower(tostring(err))
	return string.find(msg, "not found", 1, true) ~= nil
		or string.find(msg, "no such file", 1, true) ~= nil
end

local function is_permission_error(err: any): boolean
	local msg = string.lower(tostring(err))
	return string.find(msg, "permission denied", 1, true) ~= nil
		or string.find(msg, "denied:", 1, true) ~= nil
		or string.find(msg, "eacces", 1, true) ~= nil
		or string.find(msg, "eperm", 1, true) ~= nil
end

local function query_socket(socket_path: string): (boolean, any)
	return pcall(strata.unix_http.get, {
		socket = socket_path,
		path = STATUS_PATH,
		host = STATUS_HOST,
		timeout_ms = REQUEST_TIMEOUT_MS,
	})
end

local function fetch_status_response(): (UnixHttpResponse?, string?)
	local ok, res = query_socket(PRIMARY_SOCKET)
	if not ok then
		if is_not_found_error(res) then
			ok, res = query_socket(FALLBACK_SOCKET)
		else
			if is_permission_error(res) then
				return nil, "permission"
			end
			return nil, "unavailable"
		end
	end

	if not ok then
		if is_not_found_error(res) then
			return nil, "not_found"
		end
		if is_permission_error(res) then
			return nil, "permission"
		end
		return nil, "unavailable"
	end

	return res :: UnixHttpResponse, nil
end

function M.sidebar_items(_ctx: SidebarRefreshCtx): SidebarSnapshot?
	local resp, err_kind = fetch_status_response()
	if not resp then
		if err_kind == "not_found" then
			return empty_snapshot()
		elseif err_kind == "permission" then
			return error_snapshot(tr("Permission denied reading Tailscale status"))
		end
		return error_snapshot(tr("Tailscale status unavailable"))
	end

	if resp.truncated then
		strata.log.warn("Tailscale LocalAPI status response exceeded size limit and was truncated")
		return error_snapshot(tr("Tailscale status response was too large"))
	end

	if resp.status == 403 then
		return error_snapshot(tr("Permission denied reading Tailscale status"))
	end
	if resp.status ~= 200 then
		return error_snapshot(tr("Tailscale status unavailable"))
	end

	local decode_ok, status = pcall(strata.json.decode, resp.body)
	if not decode_ok or type(status) ~= "table" then
		return error_snapshot(tr("Tailscale status unavailable"))
	end

	local backend_state = status.BackendState
	if backend_state == "Stopped" then
		return error_snapshot(tr("Tailscale is stopped"))
	elseif backend_state == "NeedsLogin" then
		return error_snapshot(tr("Tailscale needs login"))
	elseif backend_state == "Starting" or backend_state == "NoState" then
		return error_snapshot(tr("Tailscale is starting"))
	elseif backend_state ~= "Running" then
		return error_snapshot(tr("Tailscale status unavailable"))
	end

	local cfg = strata.config.get()
	local section = tailscale.build_section(status, cfg, tr)
	return {
		sections = { section },
	}
end

return M
