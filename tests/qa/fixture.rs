// SPDX-License-Identifier: MIT

use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File},
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::{Command, Output},
    sync::Mutex,
    time::{Duration, SystemTime},
};

use serde::Deserialize;
use serde_json::{Map, Value};

use crate::REPOSITORY;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Manifest {
    mtime: i64,
    trees: BTreeMap<String, Value>,
    pub(crate) preferences: OrderedMap,
    pub(crate) portal_offer_marker: String,
    pub(crate) environment: BTreeMap<String, String>,
    pub(crate) layouts: BTreeMap<String, Layout>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Layout {
    pub(crate) layouts: String,
    pub(crate) group: u8,
    pub(crate) caps_lock: bool,
    pub(crate) variants: String,
}

/// Keeps document order, so `settings.toml` lists preferences as the manifest does.
#[derive(Clone, Debug, Default)]
pub(crate) struct OrderedMap(pub(crate) Vec<(String, Value)>);

impl OrderedMap {
    pub(crate) fn update(&mut self, key: &str, value: Value) {
        match self.0.iter_mut().find(|(existing, _)| existing == key) {
            Some(entry) => entry.1 = value,
            None => self.0.push((key.to_owned(), value)),
        }
    }
}

impl<'de> Deserialize<'de> for OrderedMap {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Visitor;
        impl<'de> serde::de::Visitor<'de> for Visitor {
            type Value = OrderedMap;
            fn expecting(&self, formatter: &mut std::fmt::Formatter) -> std::fmt::Result {
                formatter.write_str("an object")
            }
            fn visit_map<A: serde::de::MapAccess<'de>>(
                self,
                mut map: A,
            ) -> Result<OrderedMap, A::Error> {
                let mut entries = Vec::new();
                while let Some(entry) = map.next_entry::<String, Value>()? {
                    entries.push(entry);
                }
                Ok(OrderedMap(entries))
            }
        }
        deserializer.deserialize_map(Visitor)
    }
}

pub(crate) fn manifest() -> Manifest {
    let path = Path::new(REPOSITORY).join("tests/fixtures/harness.json");
    let text = fs::read_to_string(&path).expect("the harness manifest should be readable");
    serde_json::from_str(&text).expect("the harness manifest should parse")
}

pub(crate) fn pin_times(path: &Path, mtime: SystemTime) {
    if path.is_dir() {
        let mut children: Vec<PathBuf> = fs::read_dir(path)
            .expect("the fixture directory should be listable")
            .map(|entry| entry.expect("the fixture entry should be readable").path())
            .collect();
        children.sort();
        for child in children {
            pin_times(&child, mtime);
        }
    }
    File::open(path)
        .and_then(|file| {
            file.set_times(fs::FileTimes::new().set_accessed(mtime).set_modified(mtime))
        })
        .expect("the fixture time should be pinned");
}

pub(crate) fn listing(root: &Path) -> String {
    fn walk(root: &Path, directory: &Path, lines: &mut Vec<String>) {
        let Ok(entries) = fs::read_dir(directory) else {
            return;
        };
        let mut paths: Vec<PathBuf> = entries.flatten().map(|entry| entry.path()).collect();
        paths.sort();
        for path in paths {
            let relative = path
                .strip_prefix(root)
                .unwrap_or(&path)
                .display()
                .to_string();
            if path.is_symlink() {
                let target = fs::read_link(&path).unwrap_or_default();
                lines.push(format!("{relative} -> {}", target.display()));
            } else if path.is_dir() {
                lines.push(format!("{relative}/"));
                walk(root, &path, lines);
            } else {
                let size = fs::metadata(&path).map_or(0, |metadata| metadata.len());
                lines.push(format!("{relative} ({size} bytes)"));
            }
        }
    }
    let mut lines = Vec::new();
    walk(root, root, &mut lines);
    lines.join("\n")
}

pub(crate) static FIXED_FIXTURES: Mutex<()> = Mutex::new(());

pub(crate) fn fixed_fixture_name(root: &str) -> Option<&str> {
    let name = root.strip_prefix("/tmp/")?;
    (!name.is_empty() && !name.contains('/') && name != "." && name != "..").then_some(name)
}

pub(crate) fn expand_tree(tree: &Value, manifest: &Manifest) -> Result<Value, String> {
    match tree {
        Value::String(name) => manifest
            .trees
            .get(name)
            .cloned()
            .ok_or_else(|| format!("no fixture tree {name:?} in the manifest")),
        Value::Object(_) => expand_directory(tree),
        other => Err(format!(
            "tree is a manifest tree name or a tree, not {other}"
        )),
    }
}

pub(crate) fn expand_directory(directory: &Value) -> Result<Value, String> {
    let Value::Object(entries) = directory else {
        return Err("a fixture directory must be an object".to_owned());
    };
    let mut expanded = Map::new();
    for (name, value) in entries {
        let child = match value {
            Value::Object(_) => expand_directory(value)?,
            Value::String(_) => value.clone(),
            Value::Array(parts) => Value::String(file_parts(name, parts)?),
            _ => {
                return Err(format!(
                    "fixture {name} must be a file's text or a directory"
                ));
            }
        };
        for (expanded_name, number) in numbered(name)? {
            let contents = match (&child, number) {
                (Value::String(text), Some(number)) => {
                    Value::String(text.replace("{}", &number.to_string()))
                }
                (other, _) => other.clone(),
            };
            expanded.insert(expanded_name, contents);
        }
    }
    Ok(Value::Object(expanded))
}

fn file_parts(name: &str, parts: &[Value]) -> Result<String, String> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Repeat {
        repeat: String,
        from: u32,
        to: u32,
    }
    let mut text = String::new();
    for part in parts {
        match part {
            Value::String(part) => text.push_str(part),
            other => {
                let repeat: Repeat = serde_json::from_value(other.clone()).map_err(|error| {
                    format!("fixture {name}: a part is text or a repeat: {error}")
                })?;
                for number in repeat.from..=repeat.to {
                    text.push_str(&repeat.repeat.replace("{}", &number.to_string()));
                }
            }
        }
    }
    Ok(text)
}

pub(crate) fn expand_name(name: &str) -> Result<Vec<String>, String> {
    Ok(numbered(name)?.into_iter().map(|(name, _)| name).collect())
}

pub(crate) fn numbered(name: &str) -> Result<Vec<(String, Option<u32>)>, String> {
    let range = name.split_once('{').and_then(|(prefix, rest)| {
        let (range, suffix) = rest.split_once('}')?;
        let (first, last) = range.split_once("..")?;
        Some((prefix, first, last.parse::<u32>().ok()?, suffix))
    });
    let Some((prefix, first, last, suffix)) = range else {
        return Ok(vec![(name.to_owned(), None)]);
    };
    let start: u32 = first
        .parse()
        .map_err(|_| format!("fixture {name}: the range must be numeric"))?;
    Ok((start..=last)
        .map(|number| {
            (
                format!("{prefix}{number:0width$}{suffix}", width = first.len()),
                Some(number),
            )
        })
        .collect())
}

pub(crate) fn fixture_time(manifest: &Manifest) -> SystemTime {
    SystemTime::UNIX_EPOCH + Duration::from_secs(manifest.mtime.unsigned_abs())
}

const DEFAULT_GIT_BRANCH: &str = "strata-next";
const GIT_FIXTURE_DATE: &str = "1700000000 +0000";
const GIT_CONFLICT_BRANCH: &str = "__strata_qa_conflict_theirs";

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(crate) struct GitRepoFixture {
    #[serde(default = "default_repo_path")]
    pub(crate) path: String,
    #[serde(default = "default_repo_branch")]
    pub(crate) branch: String,
    #[serde(default)]
    pub(crate) committed: BTreeMap<String, String>,
    #[serde(default)]
    pub(crate) staged: BTreeMap<String, String>,
    #[serde(default)]
    pub(crate) modified: BTreeMap<String, String>,
    #[serde(default)]
    pub(crate) renamed: Vec<(String, String)>,
    #[serde(default)]
    pub(crate) untracked: BTreeMap<String, String>,
    #[serde(default)]
    pub(crate) ignored_patterns: Vec<String>,
    #[serde(default)]
    pub(crate) ignored_files: BTreeMap<String, String>,
    #[serde(default)]
    pub(crate) conflicts: BTreeMap<String, ConflictContent>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(untagged)]
pub(crate) enum ConflictContent {
    Tuple(String, String, String),
    Named(ConflictNamed),
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(crate) struct ConflictNamed {
    pub(crate) base: String,
    pub(crate) ours: String,
    pub(crate) theirs: String,
}

impl ConflictContent {
    pub(crate) fn parts(&self) -> (&str, &str, &str) {
        match self {
            Self::Tuple(base, ours, theirs) => (base, ours, theirs),
            Self::Named(named) => (&named.base, &named.ours, &named.theirs),
        }
    }
}

fn default_repo_path() -> String {
    ".".to_owned()
}

fn default_repo_branch() -> String {
    DEFAULT_GIT_BRANCH.to_owned()
}

/// Validates a non-empty relative POSIX path with no traversal, backslashes, or NUL bytes.
pub(crate) fn validate_relative_path(path: &str) -> Result<(), String> {
    if path.is_empty()
        || path.starts_with('/')
        || path.ends_with('/')
        || path.contains('\\')
        || path.contains('\0')
    {
        return Err(format!("invalid relative path {path:?}"));
    }
    if path
        .split('/')
        .any(|segment| segment.is_empty() || segment == "." || segment == "..")
    {
        return Err(format!("invalid relative path {path:?}"));
    }
    Ok(())
}

fn validate_repo_file_path(path: &str) -> Result<(), String> {
    validate_relative_path(path)?;
    if path.split('/').any(|segment| segment == ".git") {
        return Err(format!("git_repo file path cannot touch .git: {path:?}"));
    }
    Ok(())
}

fn validate_branch_name(branch: &str) -> Result<(), String> {
    let invalid = branch.is_empty()
        || branch.starts_with('-')
        || branch.starts_with('/')
        || branch.ends_with('/')
        || branch.ends_with(".lock")
        || branch.contains("..")
        || branch.contains("@{")
        || branch.contains('\\')
        || branch.contains('\0')
        || branch.chars().any(|ch| {
            ch.is_whitespace() || ch.is_control() || matches!(ch, '~' | '^' | ':' | '?' | '*' | '[')
        });
    if invalid || branch.split('/').any(str::is_empty) {
        return Err(format!("invalid git branch name {branch:?}"));
    }
    Ok(())
}

impl GitRepoFixture {
    pub(crate) fn check(&self) -> Result<(), String> {
        self.check_location_and_branch()?;
        self.check_file_paths()?;
        self.check_renamed()?;
        self.check_ignored_patterns()?;
        self.check_conflicts()
    }

    fn check_location_and_branch(&self) -> Result<(), String> {
        if self.path != "." {
            validate_repo_file_path(&self.path)?;
        }
        validate_branch_name(&self.branch)?;
        if !self.conflicts.is_empty() && self.branch == GIT_CONFLICT_BRANCH {
            return Err(format!(
                "git_repo branch {GIT_CONFLICT_BRANCH:?} is reserved when conflicts are present"
            ));
        }
        Ok(())
    }

    fn check_file_paths(&self) -> Result<(), String> {
        for path in self
            .committed
            .keys()
            .chain(self.staged.keys())
            .chain(self.modified.keys())
            .chain(self.untracked.keys())
            .chain(self.ignored_files.keys())
            .chain(self.conflicts.keys())
        {
            validate_repo_file_path(path)?;
        }
        Ok(())
    }

    fn check_renamed(&self) -> Result<(), String> {
        for (from, to) in &self.renamed {
            validate_repo_file_path(from)?;
            validate_repo_file_path(to)?;
            if from == to {
                return Err(format!(
                    "git_repo renamed source and target match: {from:?}"
                ));
            }
        }
        Ok(())
    }

    fn check_ignored_patterns(&self) -> Result<(), String> {
        for pattern in &self.ignored_patterns {
            if pattern.contains(['\n', '\r', '\0']) {
                return Err(format!("invalid gitignore pattern {pattern:?}"));
            }
        }
        Ok(())
    }

    fn check_conflicts(&self) -> Result<(), String> {
        let other_paths: BTreeSet<&str> = self
            .committed
            .keys()
            .chain(self.staged.keys())
            .chain(self.modified.keys())
            .chain(self.untracked.keys())
            .chain(self.ignored_files.keys())
            .map(String::as_str)
            .chain(
                self.renamed
                    .iter()
                    .flat_map(|(from, to)| [from.as_str(), to.as_str()]),
            )
            .collect();
        for (path, conflict) in &self.conflicts {
            if other_paths.contains(path.as_str()) {
                return Err(format!(
                    "git_repo conflict {path:?} overlaps another file entry"
                ));
            }
            let (base, ours, theirs) = conflict.parts();
            if ours == theirs || ours == base || theirs == base {
                return Err(format!(
                    "git_repo conflict {path:?} needs distinct base, ours, and theirs contents"
                ));
            }
        }
        Ok(())
    }
}

pub(crate) fn seed_git_repo(
    fixture_root: &Path,
    spec: &GitRepoFixture,
    mtime: SystemTime,
) -> Result<(), String> {
    spec.check()?;
    let repo_dir = if spec.path == "." {
        fixture_root.to_path_buf()
    } else {
        fixture_root.join(&spec.path)
    };
    fs::create_dir_all(&repo_dir)
        .map_err(|error| format!("cannot create {}: {error}", repo_dir.display()))?;
    let default_branch = format!("init.defaultBranch={}", spec.branch);
    run_git(&repo_dir, &["-c", &default_branch, "init", "--quiet"])?;
    commit_initial(&repo_dir, spec)?;
    if !spec.conflicts.is_empty() {
        seed_conflicts(&repo_dir, &spec.branch, &spec.conflicts)?;
    }
    apply_working_tree(&repo_dir, spec)?;
    pin_git_working_tree(&repo_dir, fixture_root, mtime)?;
    if !spec.conflicts.is_empty() {
        verify_conflicts(&repo_dir, &spec.conflicts)?;
    }
    Ok(())
}

fn commit_initial(repo_dir: &Path, spec: &GitRepoFixture) -> Result<(), String> {
    let mut paths = BTreeSet::new();
    for (path, contents) in &spec.committed {
        write_fixture_file(&repo_dir.join(path), contents)?;
        paths.insert(path.clone());
    }
    if !spec.ignored_patterns.is_empty() {
        let mut ignore = spec
            .committed
            .get(".gitignore")
            .cloned()
            .unwrap_or_default();
        if !ignore.is_empty() && !ignore.ends_with('\n') {
            ignore.push('\n');
        }
        for pattern in &spec.ignored_patterns {
            ignore.push_str(pattern);
            ignore.push('\n');
        }
        write_fixture_file(&repo_dir.join(".gitignore"), &ignore)?;
        paths.insert(".gitignore".to_owned());
    }
    for (path, conflict) in &spec.conflicts {
        write_fixture_file(&repo_dir.join(path), conflict.parts().0)?;
        paths.insert(path.clone());
    }
    if paths.is_empty() {
        return run_git(
            repo_dir,
            &["commit", "--quiet", "--allow-empty", "-m", "Initial commit"],
        );
    }
    let mut args = vec!["add", "--"];
    args.extend(paths.iter().map(String::as_str));
    run_git(repo_dir, &args)?;
    run_git(repo_dir, &["commit", "--quiet", "-m", "Initial commit"])
}

fn seed_conflicts(
    repo_dir: &Path,
    branch: &str,
    conflicts: &BTreeMap<String, ConflictContent>,
) -> Result<(), String> {
    run_git(
        repo_dir,
        &["checkout", "--quiet", "-b", GIT_CONFLICT_BRANCH],
    )?;
    commit_conflict_side(repo_dir, conflicts, false, "Conflict theirs")?;
    run_git(repo_dir, &["checkout", "--quiet", branch])?;
    commit_conflict_side(repo_dir, conflicts, true, "Conflict ours")?;
    let merge = git_output(repo_dir, &["merge", "--no-edit", GIT_CONFLICT_BRANCH])?;
    if merge.status.success() {
        return Err("git_repo conflicts merged cleanly instead of producing UU entries".to_owned());
    }
    run_git(repo_dir, &["branch", "-D", "--quiet", GIT_CONFLICT_BRANCH])
}

fn commit_conflict_side(
    repo_dir: &Path,
    conflicts: &BTreeMap<String, ConflictContent>,
    ours: bool,
    message: &str,
) -> Result<(), String> {
    let mut args = vec!["add", "--"];
    for (path, conflict) in conflicts {
        let (_, ours_text, theirs_text) = conflict.parts();
        let text = if ours { ours_text } else { theirs_text };
        write_fixture_file(&repo_dir.join(path), text)?;
        args.push(path.as_str());
    }
    run_git(repo_dir, &args)?;
    run_git(repo_dir, &["commit", "--quiet", "-m", message])
}

fn verify_conflicts(
    repo_dir: &Path,
    conflicts: &BTreeMap<String, ConflictContent>,
) -> Result<(), String> {
    let status = git_output(repo_dir, &["status", "--porcelain=v2", "-z"])?;
    if !status.status.success() {
        return Err(format!(
            "git status failed: {}",
            String::from_utf8_lossy(&status.stderr).trim()
        ));
    }
    let unmerged: BTreeSet<String> = status
        .stdout
        .split(|byte| *byte == 0)
        .filter_map(|entry| std::str::from_utf8(entry).ok())
        .filter(|entry| entry.starts_with("u UU "))
        .filter_map(|entry| entry.splitn(11, ' ').nth(10))
        .map(str::to_owned)
        .collect();
    for path in conflicts.keys() {
        if !unmerged.contains(path) {
            return Err(format!(
                "git_repo conflict {path:?} did not produce a u UU entry"
            ));
        }
    }
    Ok(())
}

fn apply_working_tree(repo_dir: &Path, spec: &GitRepoFixture) -> Result<(), String> {
    for (from, to) in &spec.renamed {
        let target = repo_dir.join(to);
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent)
                .map_err(|error| format!("cannot create {}: {error}", parent.display()))?;
        }
        run_git(repo_dir, &["mv", "--", from, to])?;
    }
    for (path, contents) in &spec.staged {
        write_fixture_file(&repo_dir.join(path), contents)?;
        run_git(repo_dir, &["add", "--", path])?;
    }
    for (path, contents) in spec
        .modified
        .iter()
        .chain(&spec.untracked)
        .chain(&spec.ignored_files)
    {
        write_fixture_file(&repo_dir.join(path), contents)?;
    }
    Ok(())
}

fn write_fixture_file(path: &Path, contents: &str) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|error| format!("cannot create {}: {error}", parent.display()))?;
    }
    fs::write(path, contents)
        .map_err(|error| format!("cannot write {}: {error}", path.display()))?;
    fs::set_permissions(path, fs::Permissions::from_mode(0o644))
        .map_err(|error| format!("cannot chmod {}: {error}", path.display()))
}

fn pin_git_working_tree(
    repo_dir: &Path,
    fixture_root: &Path,
    mtime: SystemTime,
) -> Result<(), String> {
    pin_non_git_times(repo_dir, mtime)?;
    let mut current = repo_dir.parent();
    while let Some(ancestor) = current {
        if !ancestor.starts_with(fixture_root) {
            break;
        }
        set_entry_mtime(ancestor, mtime)?;
        if ancestor == fixture_root {
            break;
        }
        current = ancestor.parent();
    }
    Ok(())
}

fn pin_non_git_times(path: &Path, mtime: SystemTime) -> Result<(), String> {
    if path.is_dir() {
        let mut children: Vec<PathBuf> = fs::read_dir(path)
            .map_err(|error| format!("cannot read {}: {error}", path.display()))?
            .map(|entry| entry.map(|entry| entry.path()))
            .collect::<Result<Vec<_>, _>>()
            .map_err(|error| format!("cannot read {}: {error}", path.display()))?;
        children.sort();
        for child in children {
            if child.file_name().is_some_and(|name| name == ".git") {
                continue;
            }
            pin_non_git_times(&child, mtime)?;
        }
    }
    set_entry_mtime(path, mtime)
}

fn set_entry_mtime(path: &Path, mtime: SystemTime) -> Result<(), String> {
    File::open(path)
        .and_then(|file| {
            file.set_times(fs::FileTimes::new().set_accessed(mtime).set_modified(mtime))
        })
        .map_err(|error| format!("cannot pin mtime for {}: {error}", path.display()))
}

fn git_output(repo_dir: &Path, args: &[&str]) -> Result<Output, String> {
    Command::new("git")
        .current_dir(repo_dir)
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_AUTHOR_NAME", "StrataQA")
        .env("GIT_AUTHOR_EMAIL", "qa@example.com")
        .env("GIT_COMMITTER_NAME", "StrataQA")
        .env("GIT_COMMITTER_EMAIL", "qa@example.com")
        .env("GIT_AUTHOR_DATE", GIT_FIXTURE_DATE)
        .env("GIT_COMMITTER_DATE", GIT_FIXTURE_DATE)
        .args([
            "-c",
            "user.name=StrataQA",
            "-c",
            "user.email=qa@example.com",
            "-c",
            "core.autocrlf=false",
            "-c",
            "core.hooksPath=/dev/null",
            "-c",
            "merge.conflictStyle=merge",
        ])
        .args(args)
        .output()
        .map_err(|error| format!("cannot run git {args:?}: {error}"))
}

fn run_git(repo_dir: &Path, args: &[&str]) -> Result<(), String> {
    let output = git_output(repo_dir, args)?;
    if output.status.success() {
        return Ok(());
    }
    let stderr = String::from_utf8_lossy(&output.stderr);
    let stdout = String::from_utf8_lossy(&output.stdout);
    Err(format!(
        "git {args:?} failed ({}): {}{}",
        output.status,
        stderr.trim(),
        if stdout.trim().is_empty() {
            String::new()
        } else {
            format!(" {}", stdout.trim())
        }
    ))
}
