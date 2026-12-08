// SPDX-License-Identifier: MIT

//! Worker-thread directory snapshot, marker pre-probing, host-side `exclude_paths`
//! expansion, and process-policy context construction for annotation plugins.

use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use strata_plugin_ir::{
    DirectoryEntryInfo, MAX_ANNOTATE_INPUT_ENTRIES, MAX_CHILD_MARKER_PROBES, PluginDescriptor,
    PluginKind, PluginManifest, PluginSource, ProcessScope,
};

use super::git_scope::{ResolvedGitScope, resolve_watch_root_path};
use crate::plugins::bridge::{ProcessPolicyContext, WorkspaceProcessContext};

/// Maximum parent directories walked when probing `[annotations].ancestor_markers`.
const MAX_ANCESTOR_DEPTH: usize = 64;

pub(crate) struct DirSnapshot {
    pub(crate) entries: Vec<DirectoryEntryInfo>,
    pub(crate) entries_truncated: bool,
    pub(crate) direct_subdirs: Vec<String>,
}

pub(crate) struct MatchedPluginScope {
    pub(crate) scope_root: Option<PathBuf>,
    pub(crate) rel_dir: Option<String>,
    pub(crate) matched_children: Vec<String>,
}

pub(crate) fn read_directory_snapshot(canonical_dir: &Path) -> Option<DirSnapshot> {
    let read_dir = fs::read_dir(canonical_dir).ok()?;
    let mut entries = Vec::new();
    let mut entries_truncated = false;
    let mut direct_subdirs = Vec::new();

    for item in read_dir {
        let Ok(entry) = item else {
            continue;
        };
        if entries.len() >= MAX_ANNOTATE_INPUT_ENTRIES {
            entries_truncated = true;
            break;
        }
        let info = inspect_dir_entry(&entry);
        if info.is_dir {
            direct_subdirs.push(info.name.clone());
        }
        entries.push(info);
    }

    entries.sort_by(|a, b| a.name.cmp(&b.name));
    direct_subdirs.sort();
    direct_subdirs.truncate(MAX_CHILD_MARKER_PROBES);
    Some(DirSnapshot {
        entries,
        entries_truncated,
        direct_subdirs,
    })
}

fn inspect_dir_entry(entry: &fs::DirEntry) -> DirectoryEntryInfo {
    let path = entry.path();
    let name = entry.file_name().to_string_lossy().into_owned();
    let is_hidden = name.starts_with('.');
    let sym_meta = fs::symlink_metadata(&path).ok();
    let is_symlink = sym_meta
        .as_ref()
        .is_some_and(|m| m.file_type().is_symlink());
    let is_dir = if is_symlink {
        fs::metadata(&path).is_ok_and(|m| m.is_dir())
    } else {
        sym_meta.as_ref().is_some_and(fs::Metadata::is_dir)
    };
    DirectoryEntryInfo {
        name,
        is_dir,
        is_symlink,
        is_hidden,
    }
}

pub(crate) fn probe_plugin_match(
    canonical_dir: &Path,
    direct_subdirs: &[String],
    desc: &PluginDescriptor,
) -> Option<MatchedPluginScope> {
    let matcher = desc.manifest.annotations.as_ref()?;
    let (scope_root, rel_dir) = find_ancestor_scope_root(canonical_dir, &matcher.ancestor_markers);
    if is_path_excluded(desc, canonical_dir, scope_root.as_deref()) {
        return None;
    }
    let matched_children =
        probe_child_markers(canonical_dir, direct_subdirs, &matcher.child_markers);
    let has_markers = !matcher.ancestor_markers.is_empty() || !matcher.child_markers.is_empty();
    if has_markers && scope_root.is_none() && matched_children.is_empty() {
        return None;
    }
    Some(MatchedPluginScope {
        scope_root,
        rel_dir,
        matched_children,
    })
}

/// Walks upward from `canonical_dir` (stopping at filesystem mount boundaries or `MAX_ANCESTOR_DEPTH`
/// levels) to locate the nearest ancestor containing any marker in `ancestor_markers`.
pub(crate) fn find_ancestor_scope_root(
    canonical_dir: &Path,
    ancestor_markers: &[String],
) -> (Option<PathBuf>, Option<String>) {
    if ancestor_markers.is_empty() {
        return (None, None);
    }
    let Ok(start_dev) = fs::metadata(canonical_dir).map(|m| m.dev()) else {
        return (None, None);
    };
    let mut cur = canonical_dir;
    for _ in 0..=MAX_ANCESTOR_DEPTH {
        let Ok(cur_dev) = fs::metadata(cur).map(|m| m.dev()) else {
            break;
        };
        if cur_dev != start_dev {
            break;
        }
        if has_any_marker(cur, ancestor_markers) {
            let rel = canonical_dir
                .strip_prefix(cur)
                .ok()
                .map(path_to_posix_string)
                .unwrap_or_default();
            return (Some(cur.to_path_buf()), Some(rel));
        }
        let Some(parent) = cur.parent() else {
            break;
        };
        if parent == cur {
            break;
        }
        cur = parent;
    }
    (None, None)
}

fn has_any_marker(dir: &Path, markers: &[String]) -> bool {
    markers
        .iter()
        .any(|marker| fs::symlink_metadata(dir.join(marker)).is_ok())
}

fn path_to_posix_string(rel: &Path) -> String {
    let parts: Vec<String> = rel
        .components()
        .filter_map(|c| match c {
            std::path::Component::Normal(seg) => Some(seg.to_string_lossy().into_owned()),
            _ => None,
        })
        .collect();
    parts.join("/")
}

fn probe_child_markers(
    canonical_dir: &Path,
    direct_subdirs: &[String],
    child_markers: &[String],
) -> Vec<String> {
    if child_markers.is_empty() || direct_subdirs.is_empty() {
        return Vec::new();
    }
    let mut matched = Vec::new();
    for subdir in direct_subdirs.iter().take(MAX_CHILD_MARKER_PROBES) {
        if has_any_marker(&canonical_dir.join(subdir), child_markers) {
            matched.push(subdir.clone());
        }
    }
    matched
}

/// Host-side `exclude_paths_setting` check with `~/` expansion (without exposing `$HOME` to Luau).
pub(crate) fn is_path_excluded(
    desc: &PluginDescriptor,
    canonical_dir: &Path,
    scope_root: Option<&Path>,
) -> bool {
    let Some(setting_key) = desc
        .manifest
        .annotations
        .as_ref()
        .and_then(|a| a.exclude_paths_setting.as_deref())
    else {
        return false;
    };
    let Some(serde_json::Value::Array(items)) = desc.settings.get(setting_key) else {
        return false;
    };
    let home = std::env::var_os("HOME").map(PathBuf::from);
    items.iter().any(|val| {
        let Some(raw) = val.as_str() else {
            return false;
        };
        matches_excluded_prefix(raw, home.as_deref(), canonical_dir, scope_root)
    })
}

/// Returns `true` when an absolute (or `~/`-expanded) exclusion prefix matches `canonical_dir`
/// or `scope_root`. Relative entries are rejected so process CWD never affects matching.
pub(crate) fn matches_excluded_prefix(
    raw: &str,
    home: Option<&Path>,
    canonical_dir: &Path,
    scope_root: Option<&Path>,
) -> bool {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return false;
    }
    let Some(expanded) = expand_tilde(trimmed, home) else {
        return false;
    };
    if !expanded.is_absolute() {
        return false;
    }
    let candidate_canon = fs::canonicalize(&expanded).ok();
    let matches_path = |target: &Path| {
        target.starts_with(&expanded)
            || candidate_canon
                .as_deref()
                .is_some_and(|c| target.starts_with(c))
    };
    matches_path(canonical_dir) || scope_root.is_some_and(matches_path)
}

fn expand_tilde(raw: &str, home: Option<&Path>) -> Option<PathBuf> {
    if raw == "~" {
        return home.map(Path::to_path_buf);
    }
    if let Some(rest) = raw.strip_prefix("~/") {
        return home.map(|h| h.join(rest));
    }
    Some(PathBuf::from(raw))
}

pub(crate) fn collect_present_watch_paths(
    desc: &PluginDescriptor,
    scope_root: Option<&Path>,
    git_scope: Option<&ResolvedGitScope>,
) -> Vec<String> {
    let Some(root) = scope_root else {
        return Vec::new();
    };
    let Some(matcher) = desc.manifest.annotations.as_ref() else {
        return Vec::new();
    };
    let mut present = Vec::new();
    for rel in &matcher.watch_root_paths {
        let Some(resolved) = resolve_watch_root_path(root, git_scope, rel) else {
            continue;
        };
        if fs::symlink_metadata(&resolved).is_ok() {
            present.push(rel.clone());
        }
    }
    present
}

pub(crate) fn build_process_policy_context(
    desc: &PluginDescriptor,
    canonical_dir: &Path,
    scope_root: Option<&Path>,
    git_scope: Option<&ResolvedGitScope>,
) -> ProcessPolicyContext {
    let policy = desc.manifest.process.as_ref();
    let scope = policy.map_or(ProcessScope::ActiveFile, |p| p.scope);
    let allowed_programs = policy
        .map(|p| p.allowed_programs.clone())
        .unwrap_or_default();

    let workspace = match scope {
        ProcessScope::ActiveFile => None,
        ProcessScope::Directory => Some(WorkspaceProcessContext {
            root: canonical_dir.to_path_buf(),
            default_cwd_rel: PathBuf::new(),
            extra_ro_binds: Vec::new(),
            host_env: Vec::new(),
        }),
        ProcessScope::AncestorRoot => scope_root.map(|root| {
            let default_cwd_rel = canonical_dir
                .strip_prefix(root)
                .unwrap_or_else(|_| Path::new(""))
                .to_path_buf();
            let (extra_ro_binds, host_env) = match git_scope {
                Some(gs) => (gs.extra_ro_binds.clone(), gs.host_env.clone()),
                None => (Vec::new(), Vec::new()),
            };
            WorkspaceProcessContext {
                root: root.to_path_buf(),
                default_cwd_rel,
                extra_ro_binds,
                host_env,
            }
        }),
    };

    ProcessPolicyContext {
        scope,
        allowed_programs,
        workspace,
    }
}

pub(crate) fn manifest_exists_for_annotations(
    roots: &[(PathBuf, PluginSource)],
    plugin_id: &str,
) -> bool {
    for (root, _) in roots {
        let Ok(entries) = fs::read_dir(root) else {
            continue;
        };
        for entry in entries.flatten() {
            let manifest_path = entry.path().join("manifest.toml");
            let Ok(content) = fs::read_to_string(&manifest_path) else {
                continue;
            };
            if let Ok(manifest) = PluginManifest::from_toml_str(&content)
                && manifest.id == plugin_id
                && manifest.has_kind(PluginKind::Annotations)
            {
                return true;
            }
        }
    }
    false
}
