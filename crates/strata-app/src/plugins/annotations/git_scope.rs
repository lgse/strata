// SPDX-License-Identifier: MIT

//! Safe `.git` worktree/submodule gitfile resolution, sandbox bind derivation,
//! and worktree-aware `ScopeWatchSpec` / `present_watch_paths` path mapping.
//!
//! Runs strictly on the background `strata-luau-annotator` worker thread.

use std::collections::HashSet;
use std::ffi::OsStr;
use std::fs::{self, OpenOptions};
use std::io::Read;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Component, Path, PathBuf};

use strata_luau::{DEFAULT_MAX_RECURSIVE_DIRS, ScopeWatchSpec};

const MAX_GITFILE_BYTES: usize = 4096;
const SANDBOX_GIT_DIR: &str = "/gitdir";
const SANDBOX_GIT_COMMON_DIR: &str = "/git-common";
const SANDBOX_WORKSPACE_DIR: &str = "/workspace";

const DENIED_ROOTS: &[&str] = &["/", "/tmp", "/var", "/etc", "/proc", "/sys", "/dev", "/run"];

/// Validated Git metadata directories and derived `bwrap` mount/environment configuration.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ResolvedGitScope {
    /// Canonical `gitdir` (e.g. `<repo>/.git` or `<main>/.git/worktrees/<name>`).
    pub(crate) gitdir: PathBuf,
    /// Canonical `commondir` (equal to `gitdir` for standard repos; main `.git` for worktrees).
    pub(crate) commondir: PathBuf,
    /// Additional host-validated read-only binds `(canonical_host_path, sandbox_abs_path)`.
    pub(crate) extra_ro_binds: Vec<(PathBuf, PathBuf)>,
    /// Host-injected `GIT_DIR` / `GIT_WORK_TREE` / optional `GIT_COMMON_DIR` env vars.
    pub(crate) host_env: Vec<(String, String)>,
}

/// Resolves `<root_canon>/.git` (either a standard `.git/` directory or a validated
/// worktree/submodule `.git` gitfile) into a [`ResolvedGitScope`].
///
/// Returns `None` if `<root_canon>/.git` does not exist or fails any security validation check
/// (fail-closed: never mounts unvalidated external paths).
pub(crate) fn resolve_git_scope(root_canon: &Path) -> Option<ResolvedGitScope> {
    let dot_git = root_canon.join(".git");
    let sym_meta = fs::symlink_metadata(&dot_git).ok()?;
    if sym_meta.is_dir() {
        let gitdir_canon = fs::canonicalize(&dot_git).ok()?;
        if !has_valid_gitdir_layout(&gitdir_canon) {
            return None;
        }
        return Some(ResolvedGitScope {
            commondir: gitdir_canon.clone(),
            gitdir: gitdir_canon,
            extra_ro_binds: Vec::new(),
            host_env: Vec::new(),
        });
    }
    resolve_gitfile_scope(root_canon, &dot_git)
}

/// Returns `true` when a manifest `watch_root_paths` entry targets `.git` or a path inside `.git/`.
pub(crate) fn is_git_watch_path(rel_entry: &str) -> bool {
    rel_entry == ".git" || rel_entry.starts_with(".git/")
}

/// Resolves a manifest `watch_root_paths` relative entry against `scope_root` and an optional
/// [`ResolvedGitScope`].
///
/// Used identically for both `ScopeWatchSpec::match_paths` and `ctx.present_watch_paths` probing:
/// for `.git/<rel>`, resolves against `<gitdir>/<rel>` first and falls back to `<commondir>/<rel>`
/// for shared `packed-refs` and `refs/*` metadata. Returns `None` for `.git` / `.git/*` entries
/// whenever `git_scope` is `None` (fail-closed so rejected `.git` symlinks/gitfiles are never
/// watched or probed).
pub(crate) fn resolve_watch_root_path(
    scope_root: &Path,
    git_scope: Option<&ResolvedGitScope>,
    rel_entry: &str,
) -> Option<PathBuf> {
    if !is_git_watch_path(rel_entry) {
        return Some(scope_root.join(rel_entry));
    }
    let gs = git_scope?;
    if rel_entry == ".git" {
        return Some(gs.gitdir.clone());
    }
    let sub = rel_entry.strip_prefix(".git/")?;
    let primary = gs.gitdir.join(sub);
    if gs.gitdir == gs.commondir || fs::symlink_metadata(&primary).is_ok() {
        return Some(primary);
    }
    if is_commondir_shared_path(sub) {
        return Some(gs.commondir.join(sub));
    }
    Some(primary)
}

/// Builds a generic [`ScopeWatchSpec`] for `scope_root` given optional [`ResolvedGitScope`]
/// and aggregated manifest `watch_root_paths`.
pub(crate) fn build_scope_watch_spec(
    scope_root: &Path,
    git_scope: Option<&ResolvedGitScope>,
    watch_root_paths: &[String],
) -> ScopeWatchSpec {
    let mut builder = WatchSpecBuilder::default();
    if let Some(gs) = git_scope {
        builder.add_git_scope_dirs(gs);
    }
    for rel in watch_root_paths {
        builder.add_watch_entry(scope_root, git_scope, rel);
    }
    builder.finish(scope_root)
}

#[derive(Default)]
struct WatchSpecBuilder {
    non_recursive_dirs: Vec<PathBuf>,
    recursive_dirs: Vec<PathBuf>,
    match_paths: Vec<PathBuf>,
}

impl WatchSpecBuilder {
    fn add_git_scope_dirs(&mut self, gs: &ResolvedGitScope) {
        push_unique(&mut self.non_recursive_dirs, gs.gitdir.clone());
        if gs.commondir != gs.gitdir {
            push_unique(&mut self.non_recursive_dirs, gs.commondir.clone());
        }
        let refs_heads = gs.commondir.join("refs/heads");
        if is_real_dir(&refs_heads) {
            push_unique(&mut self.recursive_dirs, refs_heads);
        }
    }

    fn add_watch_entry(
        &mut self,
        scope_root: &Path,
        git_scope: Option<&ResolvedGitScope>,
        rel: &str,
    ) {
        let Some(resolved) = resolve_watch_root_path(scope_root, git_scope, rel) else {
            return;
        };
        if !is_git_watch_path(rel) {
            self.add_non_git_watch_dirs(&resolved);
        }
        push_unique(&mut self.match_paths, resolved);
    }

    fn add_non_git_watch_dirs(&mut self, resolved: &Path) {
        if let Some(parent) = resolved.parent()
            && is_real_dir(parent)
        {
            push_unique(&mut self.non_recursive_dirs, parent.to_path_buf());
        }
        if is_real_dir(resolved) {
            push_unique(&mut self.non_recursive_dirs, resolved.to_path_buf());
        }
    }

    fn finish(self, scope_root: &Path) -> ScopeWatchSpec {
        ScopeWatchSpec {
            scope_root: scope_root.to_path_buf(),
            non_recursive_dirs: self.non_recursive_dirs,
            recursive_dirs: self.recursive_dirs,
            match_paths: self.match_paths,
            max_recursive_dirs: DEFAULT_MAX_RECURSIVE_DIRS,
        }
    }
}

fn resolve_gitfile_scope(root_canon: &Path, dot_git: &Path) -> Option<ResolvedGitScope> {
    let raw_gitdir = read_gitdir_pointer(dot_git)?;
    let gitdir_abs = resolve_relative(root_canon, &raw_gitdir);
    let gitdir_canon = fs::canonicalize(&gitdir_abs).ok()?;
    if !is_safe_git_dir_location(&gitdir_canon) || !has_valid_gitdir_layout(&gitdir_canon) {
        return None;
    }

    let commondir_file = gitdir_canon.join("commondir");
    if fs::symlink_metadata(&commondir_file).is_ok() {
        let raw_common = read_commondir_pointer(&commondir_file)?;
        let common_abs = resolve_relative(&gitdir_canon, &raw_common);
        let common_canon = fs::canonicalize(&common_abs).ok()?;
        if !is_safe_git_dir_location(&common_canon) || !has_full_common_layout(&common_canon) {
            return None;
        }
        return build_split_mount_layout(&gitdir_canon, &common_canon);
    }

    Some(ResolvedGitScope {
        commondir: gitdir_canon.clone(),
        gitdir: gitdir_canon.clone(),
        extra_ro_binds: vec![(gitdir_canon, PathBuf::from(SANDBOX_GIT_DIR))],
        host_env: vec![
            ("GIT_DIR".to_owned(), SANDBOX_GIT_DIR.to_owned()),
            ("GIT_WORK_TREE".to_owned(), SANDBOX_WORKSPACE_DIR.to_owned()),
        ],
    })
}

fn build_split_mount_layout(gitdir_canon: &Path, common_canon: &Path) -> Option<ResolvedGitScope> {
    if gitdir_canon.starts_with(common_canon) {
        let rel = gitdir_canon.strip_prefix(common_canon).ok()?;
        if !is_allowed_common_subpath(rel) {
            return None;
        }
        let rel_str = rel.to_str()?;
        return Some(ResolvedGitScope {
            gitdir: gitdir_canon.to_path_buf(),
            commondir: common_canon.to_path_buf(),
            extra_ro_binds: vec![(
                common_canon.to_path_buf(),
                PathBuf::from(SANDBOX_GIT_COMMON_DIR),
            )],
            host_env: vec![
                (
                    "GIT_DIR".to_owned(),
                    format!("{SANDBOX_GIT_COMMON_DIR}/{rel_str}"),
                ),
                ("GIT_WORK_TREE".to_owned(), SANDBOX_WORKSPACE_DIR.to_owned()),
            ],
        });
    }

    Some(ResolvedGitScope {
        gitdir: gitdir_canon.to_path_buf(),
        commondir: common_canon.to_path_buf(),
        extra_ro_binds: vec![
            (gitdir_canon.to_path_buf(), PathBuf::from(SANDBOX_GIT_DIR)),
            (
                common_canon.to_path_buf(),
                PathBuf::from(SANDBOX_GIT_COMMON_DIR),
            ),
        ],
        host_env: vec![
            ("GIT_DIR".to_owned(), SANDBOX_GIT_DIR.to_owned()),
            ("GIT_WORK_TREE".to_owned(), SANDBOX_WORKSPACE_DIR.to_owned()),
            (
                "GIT_COMMON_DIR".to_owned(),
                SANDBOX_GIT_COMMON_DIR.to_owned(),
            ),
        ],
    })
}

fn read_small_regular_nofollow(path: &Path) -> Option<Vec<u8>> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK | libc::O_NOFOLLOW)
        .open(path)
        .ok()?;
    let meta = file.metadata().ok()?;
    if !meta.is_file() || meta.len() > MAX_GITFILE_BYTES as u64 {
        return None;
    }
    let mut buf = Vec::with_capacity((meta.len() as usize).min(MAX_GITFILE_BYTES));
    file.take(MAX_GITFILE_BYTES as u64 + 1)
        .read_to_end(&mut buf)
        .ok()?;
    if buf.len() > MAX_GITFILE_BYTES || buf.contains(&0) {
        return None;
    }
    Some(buf)
}

fn trim_single_line(bytes: &[u8]) -> Option<&[u8]> {
    let mut trimmed = bytes;
    while matches!(trimmed.last(), Some(b'\n' | b'\r')) {
        trimmed = &trimmed[..trimmed.len() - 1];
    }
    if trimmed.is_empty() || trimmed.iter().any(|&b| b == b'\n' || b == b'\r' || b == 0) {
        return None;
    }
    Some(trimmed)
}

fn read_gitdir_pointer(dot_git: &Path) -> Option<PathBuf> {
    let bytes = read_small_regular_nofollow(dot_git)?;
    let line = trim_single_line(&bytes)?;
    let rest = line.strip_prefix(b"gitdir:")?;
    let trimmed = trim_ascii_horizontal(rest);
    if trimmed.is_empty() {
        return None;
    }
    Some(PathBuf::from(OsStr::from_bytes(trimmed)))
}

fn read_commondir_pointer(commondir_file: &Path) -> Option<PathBuf> {
    let bytes = read_small_regular_nofollow(commondir_file)?;
    let line = trim_single_line(&bytes)?;
    let trimmed = trim_ascii_horizontal(line);
    if trimmed.is_empty() {
        return None;
    }
    Some(PathBuf::from(OsStr::from_bytes(trimmed)))
}

fn trim_ascii_horizontal(mut bytes: &[u8]) -> &[u8] {
    while matches!(bytes.first(), Some(b' ' | b'\t')) {
        bytes = &bytes[1..];
    }
    while matches!(bytes.last(), Some(b' ' | b'\t')) {
        bytes = &bytes[..bytes.len() - 1];
    }
    bytes
}

fn resolve_relative(base: &Path, target: &Path) -> PathBuf {
    if target.is_absolute() {
        target.to_path_buf()
    } else {
        base.join(target)
    }
}

fn is_safe_git_dir_location(canon: &Path) -> bool {
    if is_denied_root(canon) {
        return false;
    }
    let Ok(meta) = fs::metadata(canon) else {
        return false;
    };
    if !meta.is_dir() || meta.uid() != current_euid() {
        return false;
    }
    let Some(parent) = canon.parent() else {
        return false;
    };
    if parent == canon {
        return false;
    }
    let Ok(parent_meta) = fs::metadata(parent) else {
        return false;
    };
    meta.dev() == parent_meta.dev()
}

fn is_denied_root(canon: &Path) -> bool {
    for &root in DENIED_ROOTS {
        let root_path = Path::new(root);
        if canon == root_path {
            return true;
        }
        if let Ok(root_canon) = fs::canonicalize(root_path)
            && canon == root_canon
        {
            return true;
        }
    }
    if let Some(home) = std::env::var_os("HOME") {
        let home_path = PathBuf::from(home);
        if canon == home_path {
            return true;
        }
        if let Ok(home_canon) = fs::canonicalize(&home_path)
            && canon == home_canon
        {
            return true;
        }
    }
    false
}

fn has_valid_gitdir_layout(dir: &Path) -> bool {
    if !is_real_dir(dir) || !is_regular_file(&dir.join("HEAD")) {
        return false;
    }
    if is_regular_file(&dir.join("commondir")) {
        return true;
    }
    is_regular_file(&dir.join("config"))
        && is_real_dir(&dir.join("objects"))
        && is_real_dir(&dir.join("refs"))
}

fn has_full_common_layout(dir: &Path) -> bool {
    is_real_dir(dir)
        && is_regular_file(&dir.join("HEAD"))
        && is_regular_file(&dir.join("config"))
        && is_real_dir(&dir.join("objects"))
        && is_real_dir(&dir.join("refs"))
}

fn is_allowed_common_subpath(rel: &Path) -> bool {
    let mut comps = rel.components();
    let Some(Component::Normal(first)) = comps.next() else {
        return false;
    };
    if first != OsStr::new("worktrees") && first != OsStr::new("modules") {
        return false;
    }
    let mut extra_count = 0usize;
    for comp in comps {
        if !matches!(comp, Component::Normal(_)) {
            return false;
        }
        extra_count += 1;
    }
    extra_count >= 1
}

fn is_commondir_shared_path(sub: &str) -> bool {
    sub == "packed-refs" || sub == "refs" || sub.starts_with("refs/")
}

fn is_regular_file(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| m.is_file())
}

fn is_real_dir(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| m.is_dir())
}

fn push_unique(list: &mut Vec<PathBuf>, path: PathBuf) {
    if !list.contains(&path) {
        list.push(path);
    }
}

/// Collects unique relative watch paths across an iterator of slices, preserving order.
pub(crate) fn merge_watch_root_paths<'a>(
    sources: impl IntoIterator<Item = &'a [String]>,
) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for list in sources {
        for item in list {
            if seen.insert(item.as_str()) {
                out.push(item.clone());
            }
        }
    }
    out
}

#[expect(
    unsafe_code,
    reason = "rustix is optional (qa-only) in strata-app; libc::geteuid is infallible and thread-safe"
)]
fn current_euid() -> u32 {
    // SAFETY: libc::geteuid takes no arguments, accesses no pointers, and is always safe to call.
    unsafe { libc::geteuid() }
}
