--!strict
-- Bundled Strata Git Status annotations plugin (`api_version = 2`).
-- Requires only `capabilities = ["process"]` (no host `fs` capability).

local porcelain = require("./porcelain")

local M = {}

local MAX_CACHE_ENTRIES = 4
local DEFAULT_TIMEOUT_MS = 4000
local MIN_TIMEOUT_MS = 500
local MAX_TIMEOUT_MS = 10000

type StateSpec = {
	tone: AnnotationTone,
	color_key: string?,
	icon: string?,
	label_key: string,
	label_fallback: string?,
	a11y_key: string,
	dimmed: boolean,
	muted_cell: boolean,
}

type RenderStyle = {
	badge_style: ItemBadgeStyle,
	colors: { [number]: string },
	clean_repo_color: string?,
}

type CacheEntry = {
	scope_root: string,
	scope_epoch: number,
	show_ignored: boolean,
	status: porcelain.RepoStatus,
}

local STATE_SPECS: { [number]: StateSpec } = {
	[porcelain.RANK_CONFLICT] = {
		tone = "danger",
		color_key = "conflict_color",
		icon = "strata-kit-exclamation",
		label_key = "Conflict",
		a11y_key = "Git: Conflict",
		dimmed = false,
		muted_cell = false,
	},
	[porcelain.RANK_MODIFIED] = {
		tone = "warning",
		color_key = "modified_color",
		icon = "strata-pencil",
		label_key = "git_status.modified",
		label_fallback = "Modified",
		a11y_key = "Git: Modified",
		dimmed = false,
		muted_cell = false,
	},
	[porcelain.RANK_STAGED] = {
		tone = "info",
		color_key = "staged_color",
		icon = "strata-check",
		label_key = "Staged",
		a11y_key = "Git: Staged",
		dimmed = false,
		muted_cell = false,
	},
	[porcelain.RANK_NEW] = {
		tone = "success",
		color_key = "new_color",
		icon = "strata-plus",
		label_key = "New",
		a11y_key = "Git: New",
		dimmed = false,
		muted_cell = false,
	},
	[porcelain.RANK_RENAMED] = {
		tone = "info",
		color_key = "renamed_color",
		icon = "strata-arrow-right",
		label_key = "Renamed",
		a11y_key = "Git: Renamed",
		dimmed = false,
		muted_cell = false,
	},
	[porcelain.RANK_IGNORED] = {
		tone = "muted",
		color_key = nil,
		icon = nil,
		label_key = "Ignored",
		a11y_key = "Git: Ignored",
		dimmed = true,
		muted_cell = true,
	},
}

-- Bounded LRU cache (most-recently-used at index 1) keyed by (scope_root, scope_epoch, show_ignored).
local repo_cache: { CacheEntry } = {}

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

local function cfg_hex_color(cfg: JsonObject, key: string): string?
	local v = cfg[key]
	if type(v) ~= "string" then
		return nil
	end
	local trimmed = string.match(v, "^%s*(.-)%s*$")
	if trimmed and (string.match(trimmed, "^#%x%x%x%x%x%x$") or string.match(trimmed, "^#%x%x%x%x%x%x%x%x$")) then
		return string.lower(trimmed)
	end
	return nil
end

local function build_render_style(cfg: JsonObject): RenderStyle
	local chip_style = cfg_string(cfg, "chip_style", "icons")
	local badge_style: ItemBadgeStyle = if chip_style == "dots" then "dot" else "icon"
	local colors: { [number]: string } = {}
	for rank, spec in STATE_SPECS do
		if spec.color_key then
			local custom = cfg_hex_color(cfg, spec.color_key)
			if custom then
				colors[rank] = custom
			end
		end
	end
	return {
		badge_style = badge_style,
		colors = colors,
		clean_repo_color = cfg_hex_color(cfg, "clean_repo_color"),
	}
end

local function cfg_timeout_ms(cfg: JsonObject): number
	local v = cfg["timeout_ms"]
	if type(v) == "number" and v == v then
		local clamped = math.floor(v)
		if clamped < MIN_TIMEOUT_MS then
			return MIN_TIMEOUT_MS
		end
		if clamped > MAX_TIMEOUT_MS then
			return MAX_TIMEOUT_MS
		end
		return clamped
	end
	return DEFAULT_TIMEOUT_MS
end

local function cache_get(scope_root: string, scope_epoch: number, show_ignored: boolean): porcelain.RepoStatus?
	for i, entry in repo_cache do
		if entry.scope_root == scope_root and entry.scope_epoch == scope_epoch and entry.show_ignored == show_ignored then
			if i > 1 then
				table.remove(repo_cache, i)
				table.insert(repo_cache, 1, entry)
			end
			return entry.status
		end
	end
	return nil
end

local function cache_put(scope_root: string, scope_epoch: number, show_ignored: boolean, status: porcelain.RepoStatus)
	for i = #repo_cache, 1, -1 do
		if repo_cache[i].scope_root == scope_root then
			table.remove(repo_cache, i)
		end
	end
	table.insert(repo_cache, 1, {
		scope_root = scope_root,
		scope_epoch = scope_epoch,
		show_ignored = show_ignored,
		status = status,
	})
	while #repo_cache > MAX_CACHE_ENTRIES do
		table.remove(repo_cache)
	end
end

local function run_git_status(show_ignored: boolean, timeout_ms: number): string?
	local args: { string } = {
		"-C",
		"{root}",
		"--no-optional-locks",
		"-c",
		"safe.directory=*",
		"-c",
		"core.fsmonitor=false",
		"-c",
		"core.untrackedCache=false",
		"-c",
		"core.hooksPath=/dev/null",
		"-c",
		"core.pager=cat",
		"-c",
		"core.quotePath=false",
		"-c",
		"core.attributesFile=/dev/null",
		"-c",
		"protocol.ext.allow=never",
		"status",
		"--porcelain=v2",
		"--branch",
		"-z",
		"--untracked-files=normal",
		if show_ignored then "--ignored=matching" else "--ignored=no",
	}

	local ok, out = pcall(strata.process.run, {
		program = "git",
		args = args,
		timeout_ms = timeout_ms,
	})
	if not ok or not out or out.timed_out or out.exit_code ~= 0 then
		return nil
	end
	return out.stdout
end

local function detect_operation_state(present_watch_paths: { string }): string?
	local present: { [string]: boolean } = {}
	for _, rel in present_watch_paths do
		present[rel] = true
	end
	if present[".git/MERGE_HEAD"] then
		return "merge"
	end
	if present[".git/REBASE_HEAD"] or present[".git/rebase-merge"] or present[".git/rebase-apply"] then
		return "rebase"
	end
	if present[".git/CHERRY_PICK_HEAD"] then
		return "cherry-pick"
	end
	if present[".git/REVERT_HEAD"] then
		return "revert"
	end
	return nil
end

local function build_header_badges(
	branch: porcelain.BranchInfo,
	present_watch_paths: { string }
): { HeaderBadge }
	local head = branch.head
	local oid = branch.oid
	if not head and not oid then
		return {}
	end

	local detached = (head == "(detached)") or (not head)
	local base_label: string
	if not detached and head then
		base_label = head
	elseif oid and oid ~= "(initial)" and #oid >= 7 then
		base_label = string.sub(oid, 1, 7)
	elseif oid and oid ~= "(initial)" and #oid > 0 then
		base_label = oid
	else
		base_label = "HEAD"
	end

	local op_state = detect_operation_state(present_watch_paths)
	local text = if op_state then base_label .. " · " .. strata.i18n.tr(op_state) else base_label
	local tone: AnnotationTone = if detached or op_state then "warning" else "neutral"

	return {
		{
			id = "branch",
			text = text,
			icon = "strata-git-branch",
			tone = tone,
			copy_text = base_label,
		},
	}
end

local function build_clean_repo_annotation(style: RenderStyle, repo_a11y: string): ItemAnnotation
	return {
		badge = {
			tone = "neutral",
			color = style.clean_repo_color,
			style = style.badge_style,
			icon = "strata-git-branch",
		},
		a11y_label = repo_a11y,
	}
end

local function build_state_annotation(
	rank: number,
	is_rollup: boolean,
	style: RenderStyle
): ItemAnnotation?
	local spec = STATE_SPECS[rank]
	if not spec then
		return nil
	end

	local tone = spec.tone
	local custom_color = style.colors[rank]
	local label = strata.i18n.tr(spec.label_key)
	if spec.label_fallback and label == spec.label_key then
		label = spec.label_fallback
	end

	local cell: ColumnCell = {
		text = label,
		tone = tone,
		color = custom_color,
		muted = spec.muted_cell,
		sort_rank = rank,
	}

	if spec.dimmed then
		return {
			dimmed = true,
			cells = { status = cell },
			a11y_label = strata.i18n.tr(spec.a11y_key),
		}
	end

	local badge: ItemBadge
	if is_rollup then
		badge = {
			tone = tone,
			color = custom_color,
			style = "dot",
		}
	else
		badge = {
			tone = tone,
			color = custom_color,
			style = style.badge_style,
			icon = spec.icon,
		}
	end

	return {
		badge = badge,
		name_tone = tone,
		name_color = custom_color,
		cells = { status = cell },
		a11y_label = strata.i18n.tr(spec.a11y_key),
	}
end

local function add_clean_repo_badges(
	items: { [string]: ItemAnnotation },
	matched_children: { string },
	style: RenderStyle
)
	if #matched_children == 0 then
		return
	end
	local repo_a11y = strata.i18n.tr("Git repository")
	for _, child_name in matched_children do
		if items[child_name] == nil then
			items[child_name] = build_clean_repo_annotation(style, repo_a11y)
		end
	end
end

local function populate_dir_items(
	status: porcelain.RepoStatus,
	ctx: DirectoryAnnotateCtx,
	show_ignored: boolean,
	style: RenderStyle
): { [string]: ItemAnnotation }
	local rel_dir = porcelain.normalize_rel_dir(ctx.rel_dir)
	local items: { [string]: ItemAnnotation } = {}

	-- Direct dirty/ignored entries and rolled-up folders in this directory (O(dirty)).
	local dir_map = status.by_dir[rel_dir]
	if dir_map then
		for name, entry_status in dir_map do
			local ann = build_state_annotation(entry_status.rank, entry_status.is_rollup, style)
			if ann then
				items[name] = ann
			end
		end
	end

	-- Inherit status when navigating inside a collapsed untracked or ignored directory.
	local inherited_rank: number? = nil
	if porcelain.matches_dir_prefix(rel_dir, status.untracked_dir_prefixes) then
		inherited_rank = porcelain.RANK_NEW
	elseif show_ignored and porcelain.matches_dir_prefix(rel_dir, status.ignored_dir_prefixes) then
		inherited_rank = porcelain.RANK_IGNORED
	end

	if inherited_rank then
		for _, entry in ctx.entries do
			if items[entry.name] == nil then
				local ann = build_state_annotation(inherited_rank, false, style)
				if ann then
					items[entry.name] = ann
				end
			end
		end
	end

	return items
end

function M.annotate_directory(ctx: DirectoryAnnotateCtx): DirectoryAnnotation?
	local style = build_render_style(ctx.config)
	local show_ignored = cfg_bool(ctx.config, "show_ignored", true)
	local show_branch_pill = cfg_bool(ctx.config, "show_branch_pill", true)
	local show_clean_repo_badges = cfg_bool(ctx.config, "show_clean_repo_badges", true)

	-- Parent directories outside any Git repo: never spawn `git`; only emit
	-- clean-repo chips for direct child directories containing `.git`.
	if not ctx.scope_root then
		local items: { [string]: ItemAnnotation } = {}
		if show_clean_repo_badges then
			add_clean_repo_badges(items, ctx.matched_children, style)
		end
		return {
			active = false,
			header_badges = {},
			items = items,
		}
	end

	local scope_root = ctx.scope_root
	local status = cache_get(scope_root, ctx.scope_epoch, show_ignored)
	if not status then
		local stdout = run_git_status(show_ignored, cfg_timeout_ms(ctx.config))
		if not stdout then
			return nil
		end
		status = porcelain.parse(stdout)
		cache_put(scope_root, ctx.scope_epoch, show_ignored, status)
	end

	local items = populate_dir_items(status, ctx, show_ignored, style)

	-- Clean nested repos / submodules inside this directory still receive subtle repo chips.
	if show_clean_repo_badges then
		add_clean_repo_badges(items, ctx.matched_children, style)
	end

	local header_badges: { HeaderBadge } = if show_branch_pill
		then build_header_badges(status.branch, ctx.present_watch_paths)
		else {}

	return {
		active = true,
		header_badges = header_badges,
		items = items,
	}
end

return M
