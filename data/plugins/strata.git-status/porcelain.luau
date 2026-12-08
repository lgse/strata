--!strict
-- Pure-Luau Git `status --porcelain=v2 --branch -z` parser and worst-child folder roll-up.

export type BranchInfo = {
	oid: string?,
	head: string?,
	upstream: string?,
	ahead: number?,
	behind: number?,
}

export type DirEntryStatus = {
	rank: number,
	is_rollup: boolean,
}

export type DirStatusMap = { [string]: { [string]: DirEntryStatus } }

export type RepoStatus = {
	branch: BranchInfo,
	by_dir: DirStatusMap,
	untracked_dir_prefixes: { string },
	ignored_dir_prefixes: { string },
}

local M = {}

M.RANK_IGNORED = 10
M.RANK_CLEAN = 20
M.RANK_RENAMED = 30
M.RANK_NEW = 40
M.RANK_STAGED = 50
M.RANK_MODIFIED = 60
M.RANK_CONFLICT = 70

local function next_record(src: string, pos: number): (string?, number)
	local len = #src
	if pos > len then
		return nil, pos
	end
	local nul = string.find(src, "\0", pos, true)
	if nul then
		return string.sub(src, pos, nul - 1), nul + 1
	end
	return string.sub(src, pos, len), len + 1
end

-- Skips `count` space-delimited header fields and returns the remainder verbatim
-- so paths containing spaces (including leading spaces) are preserved intact.
local function skip_fields(record: string, count: number): string?
	local pos = 1
	for _ = 1, count do
		local sp = string.find(record, " ", pos, true)
		if not sp then
			return nil
		end
		pos = sp + 1
	end
	return string.sub(record, pos)
end

local function strip_trailing_slash(path: string): string
	local len = #path
	while len > 0 and string.sub(path, len, len) == "/" do
		len -= 1
	end
	return string.sub(path, 1, len)
end

function M.normalize_rel_dir(raw: string?): string
	if not raw or raw == "" or raw == "." then
		return ""
	end
	local s = raw
	while string.sub(s, 1, 2) == "./" do
		s = string.sub(s, 3)
	end
	while string.sub(s, 1, 1) == "/" do
		s = string.sub(s, 2)
	end
	s = strip_trailing_slash(s)
	if s == "." then
		return ""
	end
	return s
end

function M.matches_dir_prefix(rel_dir: string, prefixes: { string }): boolean
	if #rel_dir == 0 then
		return false
	end
	for _, prefix in prefixes do
		if rel_dir == prefix then
			return true
		end
		local plen = #prefix
		if #rel_dir > plen and string.sub(rel_dir, 1, plen) == prefix and string.sub(rel_dir, plen + 1, plen + 1) == "/" then
			return true
		end
	end
	return false
end

local function split_parent_name(path: string): (string, string)
	local last_slash: number? = nil
	local start = 1
	while true do
		local idx = string.find(path, "/", start, true)
		if not idx then
			break
		end
		last_slash = idx
		start = idx + 1
	end
	if not last_slash then
		return "", path
	end
	return string.sub(path, 1, last_slash - 1), string.sub(path, last_slash + 1)
end

local function record_entry(
	by_dir: DirStatusMap,
	parent_dir: string,
	name: string,
	rank: number,
	is_rollup: boolean
)
	if #name == 0 then
		return
	end
	local dir_map = by_dir[parent_dir]
	if not dir_map then
		dir_map = {}
		by_dir[parent_dir] = dir_map
	end
	local existing = dir_map[name]
	if not existing then
		dir_map[name] = { rank = rank, is_rollup = is_rollup }
	elseif rank > existing.rank then
		existing.rank = rank
		existing.is_rollup = is_rollup
	elseif rank == existing.rank and not is_rollup then
		existing.is_rollup = false
	end
end

local function rollup_ancestors(by_dir: DirStatusMap, path: string, rank: number)
	if rank < M.RANK_RENAMED then
		return
	end
	local parent, _ = split_parent_name(path)
	while #parent > 0 do
		local grandparent, dir_name = split_parent_name(parent)
		record_entry(by_dir, grandparent, dir_name, rank, true)
		parent = grandparent
	end
end

local function classify_tracked(rec_type: string, xy: string, sub: string): number?
	if #xy < 2 then
		return nil
	end
	-- Submodule records encode `S<c><m><u>`: dirty worktree (`M`) or untracked
	-- content (`U`) always classifies as Modified; commit change (`C`) follows XY.
	if string.sub(sub, 1, 1) == "S" then
		local sub_m = string.sub(sub, 3, 3)
		local sub_u = string.sub(sub, 4, 4)
		if sub_m == "M" or sub_u == "U" then
			return M.RANK_MODIFIED
		end
	end

	local x = string.sub(xy, 1, 1)
	local y = string.sub(xy, 2, 2)
	if y ~= "." then
		return M.RANK_MODIFIED
	end
	if rec_type == "2" and x == "R" then
		return M.RANK_RENAMED
	end
	if x ~= "." then
		return M.RANK_STAGED
	end
	return nil
end

local function parse_header(record: string, branch: BranchInfo)
	local oid = string.match(record, "^# branch%.oid (.+)$")
	if oid then
		branch.oid = oid
		return
	end
	local head = string.match(record, "^# branch%.head (.+)$")
	if head then
		branch.head = head
		return
	end
	local upstream = string.match(record, "^# branch%.upstream (.+)$")
	if upstream then
		branch.upstream = upstream
		return
	end
	local ahead_s, behind_s = string.match(record, "^# branch%.ab %+(%d+) %-(%d+)$")
	if ahead_s and behind_s then
		branch.ahead = tonumber(ahead_s)
		branch.behind = tonumber(behind_s)
	end
end

local function parse_ordinary(record: string, by_dir: DirStatusMap)
	local xy = string.sub(record, 3, 4)
	local sub = string.sub(record, 6, 9)
	local path = skip_fields(record, 8)
	if not path or #path == 0 then
		return
	end
	local rank = classify_tracked("1", xy, sub)
	if not rank then
		return
	end
	local x = string.sub(xy, 1, 1)
	local y = string.sub(xy, 2, 2)
	local deleted_from_worktree = (y == "D") or (x == "D" and y == ".")
	if not deleted_from_worktree then
		local parent, name = split_parent_name(path)
		record_entry(by_dir, parent, name, rank, false)
	end
	rollup_ancestors(by_dir, path, rank)
end

local function parse_rename_copy(record: string, orig_path: string?, by_dir: DirStatusMap)
	local xy = string.sub(record, 3, 4)
	local sub = string.sub(record, 6, 9)
	local path = skip_fields(record, 9)
	local x = string.sub(xy, 1, 1)
	local y = string.sub(xy, 2, 2)

	local new_parent = ""
	if path and #path > 0 then
		local rank = classify_tracked("2", xy, sub)
		if rank then
			local parent, name = split_parent_name(path)
			new_parent = parent
			if y ~= "D" then
				record_entry(by_dir, parent, name, rank, false)
			end
			rollup_ancestors(by_dir, path, rank)
		end
	end

	-- Cross-directory renames remove `<origPath>` from its source directory; roll up
	-- the source ancestor chain as Staged so the old directory reflects the staged move.
	if x == "R" and orig_path and #orig_path > 0 then
		local orig_parent, _ = split_parent_name(orig_path)
		if #orig_parent > 0 and orig_parent ~= new_parent then
			rollup_ancestors(by_dir, orig_path, M.RANK_STAGED)
		end
	end
end

local function parse_unmerged(record: string, by_dir: DirStatusMap)
	local path = skip_fields(record, 10)
	if not path or #path == 0 then
		return
	end
	local parent, name = split_parent_name(path)
	record_entry(by_dir, parent, name, M.RANK_CONFLICT, false)
	rollup_ancestors(by_dir, path, M.RANK_CONFLICT)
end

local function parse_prefixed_entry(
	record: string,
	rank: number,
	by_dir: DirStatusMap,
	dir_prefixes: { string }
)
	if string.sub(record, 2, 2) ~= " " then
		return
	end
	local raw_path = string.sub(record, 3)
	if #raw_path == 0 then
		return
	end
	local is_dir = string.sub(raw_path, -1) == "/"
	local clean_path = if is_dir then strip_trailing_slash(raw_path) else raw_path
	if #clean_path == 0 then
		return
	end
	if is_dir then
		table.insert(dir_prefixes, clean_path)
	end
	local parent, name = split_parent_name(clean_path)
	record_entry(by_dir, parent, name, rank, false)
	rollup_ancestors(by_dir, clean_path, rank)
end

function M.parse(stdout: string): RepoStatus
	local branch: BranchInfo = {}
	local by_dir: DirStatusMap = {}
	local untracked_dir_prefixes: { string } = {}
	local ignored_dir_prefixes: { string } = {}

	local pos = 1
	while true do
		local rec, next_pos = next_record(stdout, pos)
		pos = next_pos
		if not rec then
			break
		end
		if #rec == 0 then
			continue
		end
		local tag = string.sub(rec, 1, 1)
		if tag == "#" then
			parse_header(rec, branch)
		elseif tag == "1" then
			parse_ordinary(rec, by_dir)
		elseif tag == "2" then
			-- Porcelain v2 `-z` emits rename/copy records as two NUL-terminated fields.
			local orig_path, after_orig = next_record(stdout, pos)
			pos = after_orig
			parse_rename_copy(rec, orig_path, by_dir)
		elseif tag == "u" then
			parse_unmerged(rec, by_dir)
		elseif tag == "?" then
			parse_prefixed_entry(rec, M.RANK_NEW, by_dir, untracked_dir_prefixes)
		elseif tag == "!" then
			parse_prefixed_entry(rec, M.RANK_IGNORED, by_dir, ignored_dir_prefixes)
		end
	end

	return {
		branch = branch,
		by_dir = by_dir,
		untracked_dir_prefixes = untracked_dir_prefixes,
		ignored_dir_prefixes = ignored_dir_prefixes,
	}
end

return M
