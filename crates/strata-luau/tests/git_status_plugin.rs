// SPDX-License-Identifier: MIT

use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use serde_json::{Map, json};
use strata_luau::{
    HostError, HostResult, LuauError, PluginHostBridge, PluginManager, ProcessRunOutput,
    ProcessRunRequest,
};
use strata_plugin_ir::{
    AnnotationTone, Capability, DirectoryAnnotateCtx, DirectoryEntryInfo, ItemBadgeStyle,
    PluginHealth, PluginManifest, PluginSource, SettingFieldKind,
};
use tempfile::TempDir;

const PLUGIN_ID: &str = "strata.git-status";

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn bundled_plugins_root() -> PathBuf {
    repo_root().join("data/plugins")
}

fn load_en_locale() -> HashMap<String, String> {
    let path = repo_root().join("data/locales/en.json");
    let raw = fs::read_to_string(&path).expect("read data/locales/en.json");
    serde_json::from_str(&raw).expect("parse data/locales/en.json")
}

fn no_cancel() -> Arc<AtomicBool> {
    Arc::new(AtomicBool::new(false))
}

fn entry_file(name: &str) -> DirectoryEntryInfo {
    DirectoryEntryInfo {
        name: name.to_owned(),
        is_dir: false,
        is_symlink: false,
        is_hidden: name.starts_with('.'),
    }
}

fn entry_dir(name: &str) -> DirectoryEntryInfo {
    DirectoryEntryInfo {
        name: name.to_owned(),
        is_dir: true,
        is_symlink: false,
        is_hidden: name.starts_with('.'),
    }
}

fn run_git(repo: &Path, args: &[&str]) -> std::process::Output {
    Command::new("git")
        .arg("-C")
        .arg(repo)
        .args([
            "-c",
            "user.name=Strata Test",
            "-c",
            "user.email=test@example.com",
            "-c",
            "protocol.file.allow=always",
        ])
        .args(args)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_OPTIONAL_LOCKS", "0")
        .output()
        .expect("spawn git")
}

fn git_ok(repo: &Path, args: &[&str]) {
    let out = run_git(repo, args);
    assert!(
        out.status.success(),
        "git {:?} failed: stdout={}, stderr={}",
        args,
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
}

fn write_text(path: &Path, content: &str) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("create parent dirs");
    }
    fs::write(path, content).expect("write fixture file");
}

fn init_repo(dir: &Path, branch: &str) {
    fs::create_dir_all(dir).expect("create repo dir");
    git_ok(dir, &["init", "-b", branch]);
}

type MockProcessFn = Box<dyn Fn(&ProcessRunRequest) -> HostResult<ProcessRunOutput> + Send + Sync>;

struct GitTestHost {
    repo_root: Option<PathBuf>,
    en_locale: HashMap<String, String>,
    calls: AtomicUsize,
    recorded: Mutex<Vec<ProcessRunRequest>>,
    override_process: Option<MockProcessFn>,
}

impl GitTestHost {
    fn real_git(repo_root: PathBuf) -> Self {
        Self {
            repo_root: Some(repo_root),
            en_locale: load_en_locale(),
            calls: AtomicUsize::new(0),
            recorded: Mutex::new(Vec::new()),
            override_process: None,
        }
    }

    fn mocked(
        handler: impl Fn(&ProcessRunRequest) -> HostResult<ProcessRunOutput> + Send + Sync + 'static,
    ) -> Self {
        Self {
            repo_root: None,
            en_locale: load_en_locale(),
            calls: AtomicUsize::new(0),
            recorded: Mutex::new(Vec::new()),
            override_process: Some(Box::new(handler)),
        }
    }

    fn call_count(&self) -> usize {
        self.calls.load(Ordering::SeqCst)
    }

    fn last_request(&self) -> Option<ProcessRunRequest> {
        self.recorded
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .last()
            .cloned()
    }
}

impl PluginHostBridge for GitTestHost {
    fn process_run(
        &self,
        _plugin_id: &str,
        request: ProcessRunRequest,
    ) -> HostResult<ProcessRunOutput> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        self.recorded
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(request.clone());

        if let Some(ref handler) = self.override_process {
            return handler(&request);
        }

        assert_eq!(request.program, "git");
        let root = self
            .repo_root
            .as_ref()
            .expect("real_git host requires repo_root");
        let root_str = root.to_string_lossy().into_owned();
        let rewritten_args: Vec<String> = request
            .args
            .iter()
            .map(|a| a.replace("{root}", &root_str))
            .collect();

        let out = Command::new("git")
            .args(&rewritten_args)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_OPTIONAL_LOCKS", "0")
            .output()
            .map_err(|e| HostError::OperationFailed(e.to_string()))?;

        Ok(ProcessRunOutput {
            exit_code: out.status.code().unwrap_or(-1),
            stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
            stdout_bytes: None,
            stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
            timed_out: false,
        })
    }

    fn i18n_tr(&self, key: &str) -> String {
        self.en_locale
            .get(key)
            .unwrap_or_else(|| panic!("git-status plugin requested unknown en.json key: {key:?}"))
            .clone()
    }
}

fn load_git_manager(host: Arc<dyn PluginHostBridge>) -> PluginManager {
    let mut mgr = PluginManager::new(host);
    let errs = mgr.discover_dirs(
        &[(bundled_plugins_root(), PluginSource::Bundled)],
        &BTreeMap::new(),
    );
    assert!(errs.is_empty(), "discovery errors: {errs:?}");
    mgr
}

fn repo_ctx(
    root: &Path,
    rel_dir: &str,
    scope_epoch: u64,
    entries: Vec<DirectoryEntryInfo>,
) -> DirectoryAnnotateCtx {
    let dir = if rel_dir.is_empty() {
        root.to_path_buf()
    } else {
        root.join(rel_dir)
    };
    DirectoryAnnotateCtx {
        dir: dir.to_string_lossy().into_owned(),
        scope_root: Some(root.to_string_lossy().into_owned()),
        rel_dir: Some(rel_dir.to_owned()),
        scope_epoch,
        entries,
        ..DirectoryAnnotateCtx::default()
    }
}

fn seed_all_seven_states_repo(repo: &Path) {
    init_repo(repo, "strata-next");
    write_text(&repo.join(".gitignore"), "*.log\n");
    write_text(&repo.join("conflict.txt"), "base\n");
    write_text(&repo.join("modified.txt"), "v1\n");
    write_text(&repo.join("staged.txt"), "v1\n");
    write_text(
        &repo.join("renamed_old.txt"),
        "unique rename payload 12345\n",
    );
    write_text(&repo.join("clean.txt"), "untouched\n");
    write_text(&repo.join("rollup_dir/sub_mod.txt"), "v1\n");
    git_ok(repo, &["add", "."]);
    git_ok(repo, &["commit", "-m", "initial"]);

    // Create a divergent branch to trigger a genuine `u UU` merge conflict on conflict.txt.
    git_ok(repo, &["checkout", "-b", "other"]);
    write_text(&repo.join("conflict.txt"), "from other\n");
    git_ok(repo, &["commit", "-am", "other edit"]);

    git_ok(repo, &["checkout", "strata-next"]);
    write_text(&repo.join("conflict.txt"), "from main\n");
    git_ok(repo, &["commit", "-am", "main edit"]);
    let merge = run_git(repo, &["merge", "other"]);
    assert!(!merge.status.success(), "expected merge conflict");

    write_text(&repo.join("modified.txt"), "v2 unstaged\n");
    write_text(&repo.join("staged.txt"), "v2 staged\n");
    git_ok(repo, &["add", "staged.txt"]);
    git_ok(repo, &["mv", "renamed_old.txt", "renamed_new.txt"]);
    write_text(&repo.join("new.txt"), "untracked\n");
    write_text(&repo.join("ignored.log"), "ignored\n");
    write_text(&repo.join("rollup_dir/sub_new.txt"), "new child\n");
    write_text(&repo.join("rollup_dir/sub_mod.txt"), "mod child\n");
}

#[test]
fn all_seven_states_and_folder_rollup() {
    let tmp = TempDir::new().expect("tempdir");
    let repo = tmp.path().join("repo");
    seed_all_seven_states_repo(&repo);

    let host = Arc::new(GitTestHost::real_git(repo.clone()));
    let mut mgr = load_git_manager(Arc::clone(&host) as Arc<dyn PluginHostBridge>);

    let ann = mgr
        .annotate_directory(PLUGIN_ID, &repo_ctx(&repo, "", 1, vec![]), no_cancel())
        .expect("annotate repo root")
        .expect("expected annotation");

    assert!(ann.active);
    assert_eq!(ann.header_badges.len(), 1);
    assert_eq!(ann.header_badges[0].text, "strata-next");
    assert_eq!(ann.header_badges[0].tone, AnnotationTone::Neutral);
    assert_eq!(
        ann.header_badges[0].icon.as_deref(),
        Some("strata-git-branch")
    );
    assert_eq!(
        ann.header_badges[0].copy_text.as_deref(),
        Some("strata-next")
    );

    // Clean tracked file MUST be omitted (O(dirty) emission; default_sort_rank = 20 handles sort).
    assert!(!ann.items.contains_key("clean.txt"));

    let cases = [
        (
            "conflict.txt",
            70.0,
            AnnotationTone::Danger,
            "strata-kit-exclamation",
            "Conflict",
            "Git: Conflict",
        ),
        (
            "modified.txt",
            60.0,
            AnnotationTone::Warning,
            "strata-pencil",
            "Modified",
            "Git: Modified",
        ),
        (
            "staged.txt",
            50.0,
            AnnotationTone::Info,
            "strata-check",
            "Staged",
            "Git: Staged",
        ),
        (
            "new.txt",
            40.0,
            AnnotationTone::Success,
            "strata-plus",
            "New",
            "Git: New",
        ),
        (
            "renamed_new.txt",
            30.0,
            AnnotationTone::Info,
            "strata-arrow-right",
            "Renamed",
            "Git: Renamed",
        ),
    ];

    for (name, rank, tone, icon, label, a11y) in cases {
        let item = ann
            .items
            .get(name)
            .unwrap_or_else(|| panic!("missing annotation for {name}"));
        assert!(!item.dimmed, "{name} should not be dimmed");
        assert_eq!(item.name_tone, Some(tone), "{name} name_tone");
        assert_eq!(item.a11y_label.as_deref(), Some(a11y), "{name} a11y");
        let badge = item.badge.as_ref().expect("badge");
        assert_eq!(badge.tone, tone);
        assert_eq!(badge.style, ItemBadgeStyle::Icon);
        assert_eq!(badge.icon.as_deref(), Some(icon));
        let cell = item.cells.get("status").expect("status cell");
        assert_eq!(cell.text, label);
        assert_eq!(cell.tone, Some(tone));
        assert_eq!(cell.sort_rank, Some(rank));
        assert!(!cell.muted);
    }

    // Ignored file: dimmed, no badge, muted cell, no name_tone.
    let ignored = ann.items.get("ignored.log").expect("ignored.log");
    assert!(ignored.dimmed);
    assert!(ignored.badge.is_none());
    assert!(ignored.name_tone.is_none());
    assert_eq!(ignored.a11y_label.as_deref(), Some("Git: Ignored"));
    let ign_cell = ignored.cells.get("status").expect("ignored cell");
    assert_eq!(ign_cell.text, "Ignored");
    assert!(ign_cell.muted);
    assert_eq!(ign_cell.sort_rank, Some(10.0));

    // Folder worst-child roll-up (Modified 60 beats New 40) renders as a dot.
    let rollup = ann.items.get("rollup_dir").expect("rollup_dir");
    assert_eq!(rollup.name_tone, Some(AnnotationTone::Warning));
    let rbadge = rollup.badge.as_ref().expect("rollup badge");
    assert_eq!(rbadge.style, ItemBadgeStyle::Dot);
    assert_eq!(rbadge.tone, AnnotationTone::Warning);
    assert_eq!(rollup.cells["status"].text, "Modified");
    assert_eq!(rollup.cells["status"].sort_rank, Some(60.0));

    // Verify hardened git flags were passed.
    let req = host.last_request().expect("recorded git request");
    assert!(req.args.iter().any(|a| a == "--no-optional-locks"));
    assert!(req.args.iter().any(|a| a == "core.fsmonitor=false"));
    assert!(req.args.iter().any(|a| a == "core.hooksPath=/dev/null"));
    assert!(req.args.iter().any(|a| a == "protocol.ext.allow=never"));
    assert!(
        !req.args.iter().any(|a| a.starts_with("safe.directory")),
        "git's ownership check stays on: another user's repository runs their configured commands"
    );
    assert!(req.args.iter().any(|a| a == "--ignored=matching"));
}

#[test]
fn deleted_files_and_cross_dir_rename_dual_nul() {
    let tmp = TempDir::new().expect("tempdir");
    let repo = tmp.path().join("repo");
    init_repo(&repo, "main");
    write_text(&repo.join("unstaged_del/a.txt"), "del me\n");
    write_text(&repo.join("staged_del/b.txt"), "rm me\n");
    write_text(
        &repo.join("old_dir/moved.txt"),
        "cross directory move content\n",
    );
    write_text(&repo.join("new_dir/keep.txt"), "keep\n");
    write_text(&repo.join("after_rename.txt"), "after\n");
    git_ok(&repo, &["add", "."]);
    git_ok(&repo, &["commit", "-m", "init"]);

    fs::remove_file(repo.join("unstaged_del/a.txt")).expect("delete unstaged");
    git_ok(&repo, &["rm", "staged_del/b.txt"]);
    git_ok(&repo, &["mv", "old_dir/moved.txt", "new_dir/moved.txt"]);
    write_text(&repo.join("after_rename.txt"), "edited after rename\n");

    let host = Arc::new(GitTestHost::real_git(repo.clone()));
    let mut mgr = load_git_manager(Arc::clone(&host) as Arc<dyn PluginHostBridge>);

    let root_ann = mgr
        .annotate_directory(PLUGIN_ID, &repo_ctx(&repo, "", 1, vec![]), no_cancel())
        .expect("root annotate")
        .expect("root result");

    // `1 .D` rolls up Modified (60) onto parent directory.
    let udel = root_ann.items.get("unstaged_del").expect("unstaged_del");
    assert_eq!(
        udel.badge.as_ref().expect("udel badge").style,
        ItemBadgeStyle::Dot
    );
    assert_eq!(udel.cells["status"].sort_rank, Some(60.0));
    assert_eq!(udel.cells["status"].text, "Modified");

    // `1 D.` rolls up Staged (50) onto parent directory.
    let sdel = root_ann.items.get("staged_del").expect("staged_del");
    assert_eq!(
        sdel.badge.as_ref().expect("sdel badge").style,
        ItemBadgeStyle::Dot
    );
    assert_eq!(sdel.cells["status"].sort_rank, Some(50.0));
    assert_eq!(sdel.cells["status"].text, "Staged");

    // Dual-NUL `2 R.` rolls up source `old_dir` as Staged (50) and target `new_dir` as Renamed (30).
    let old_dir = root_ann.items.get("old_dir").expect("old_dir rolled up");
    assert_eq!(
        old_dir.badge.as_ref().expect("old_dir badge").style,
        ItemBadgeStyle::Dot
    );
    assert_eq!(old_dir.cells["status"].sort_rank, Some(50.0));
    assert_eq!(old_dir.cells["status"].text, "Staged");

    let new_dir = root_ann.items.get("new_dir").expect("new_dir rolled up");
    assert_eq!(
        new_dir.badge.as_ref().expect("new_dir badge").style,
        ItemBadgeStyle::Dot
    );
    assert_eq!(new_dir.cells["status"].sort_rank, Some(30.0));
    assert_eq!(new_dir.cells["status"].text, "Renamed");

    // Records emitted after the dual-NUL rename record must remain aligned.
    let after = root_ann
        .items
        .get("after_rename.txt")
        .expect("after_rename.txt");
    assert_eq!(after.cells["status"].sort_rank, Some(60.0));

    // Inside `new_dir`, `moved.txt` is Renamed; inside `unstaged_del`, deleted `a.txt` is not emitted.
    let new_dir_ann = mgr
        .annotate_directory(
            PLUGIN_ID,
            &repo_ctx(&repo, "new_dir", 1, vec![entry_file("moved.txt")]),
            no_cancel(),
        )
        .expect("new_dir")
        .expect("new_dir ann");
    assert_eq!(
        new_dir_ann.items["moved.txt"].cells["status"].text,
        "Renamed"
    );
    assert!(!new_dir_ann.items.contains_key("keep.txt"));

    let udel_ann = mgr
        .annotate_directory(
            PLUGIN_ID,
            &repo_ctx(&repo, "unstaged_del", 1, vec![]),
            no_cancel(),
        )
        .expect("unstaged_del")
        .expect("unstaged_del ann");
    assert!(!udel_ann.items.contains_key("a.txt"));
}

#[test]
fn untracked_and_ignored_subdir_inheritance() {
    let tmp = TempDir::new().expect("tempdir");
    let repo = tmp.path().join("repo");
    init_repo(&repo, "main");
    write_text(&repo.join(".gitignore"), "target/\n");
    write_text(&repo.join("plugins2/tracked.txt"), "clean\n");
    git_ok(&repo, &["add", "."]);
    git_ok(&repo, &["commit", "-m", "init"]);

    write_text(&repo.join("plugins/a.luau"), "-- new\n");
    write_text(&repo.join("plugins/nested/b.luau"), "-- nested\n");
    write_text(&repo.join("target/debug/app"), "bin\n");

    let host = Arc::new(GitTestHost::real_git(repo.clone()));
    let mut mgr = load_git_manager(Arc::clone(&host) as Arc<dyn PluginHostBridge>);

    let root = mgr
        .annotate_directory(PLUGIN_ID, &repo_ctx(&repo, "", 1, vec![]), no_cancel())
        .expect("root")
        .expect("root ann");
    assert_eq!(root.items["plugins"].cells["status"].text, "New");
    assert!(root.items["target"].dimmed);
    assert_eq!(root.items["target"].cells["status"].text, "Ignored");

    // Navigating inside untracked `plugins/` and `plugins/nested/` marks all children New (40).
    let plugins_ann = mgr
        .annotate_directory(
            PLUGIN_ID,
            &repo_ctx(
                &repo,
                "plugins",
                1,
                vec![entry_file("a.luau"), entry_dir("nested")],
            ),
            no_cancel(),
        )
        .expect("plugins")
        .expect("plugins ann");
    assert_eq!(
        plugins_ann.items["a.luau"].cells["status"].sort_rank,
        Some(40.0)
    );
    assert_eq!(
        plugins_ann.items["nested"].cells["status"].sort_rank,
        Some(40.0)
    );

    let nested_ann = mgr
        .annotate_directory(
            PLUGIN_ID,
            &repo_ctx(&repo, "plugins/nested", 1, vec![entry_file("b.luau")]),
            no_cancel(),
        )
        .expect("plugins/nested")
        .expect("nested ann");
    assert_eq!(nested_ann.items["b.luau"].cells["status"].text, "New");

    // Sibling prefix `plugins2` must NOT falsely match `plugins`.
    let sibling_ann = mgr
        .annotate_directory(
            PLUGIN_ID,
            &repo_ctx(&repo, "plugins2", 1, vec![entry_file("tracked.txt")]),
            no_cancel(),
        )
        .expect("plugins2")
        .expect("plugins2 ann");
    assert!(!sibling_ann.items.contains_key("tracked.txt"));

    // Navigating inside ignored `target/debug` marks all children Ignored (10, dimmed).
    let target_ann = mgr
        .annotate_directory(
            PLUGIN_ID,
            &repo_ctx(&repo, "target/debug", 1, vec![entry_file("app")]),
            no_cancel(),
        )
        .expect("target/debug")
        .expect("target/debug ann");
    let app = target_ann.items.get("app").expect("app ignored");
    assert!(app.dimmed);
    assert!(app.badge.is_none());
    assert_eq!(app.cells["status"].text, "Ignored");
    assert_eq!(app.cells["status"].sort_rank, Some(10.0));
}

#[test]
fn dirty_and_clean_submodules() {
    let tmp = TempDir::new().expect("tempdir");
    let sub_src = tmp.path().join("sub_src");
    let repo = tmp.path().join("repo");

    init_repo(&sub_src, "main");
    write_text(&sub_src.join("lib.rs"), "pub fn v1() {}\n");
    git_ok(&sub_src, &["add", "."]);
    git_ok(&sub_src, &["commit", "-m", "sub init"]);

    init_repo(&repo, "main");
    write_text(&repo.join("README.md"), "root\n");
    git_ok(&repo, &["add", "."]);
    git_ok(&repo, &["commit", "-m", "root init"]);
    git_ok(
        &repo,
        &[
            "submodule",
            "add",
            &sub_src.to_string_lossy(),
            "vendor/clean_sub",
        ],
    );
    git_ok(
        &repo,
        &[
            "submodule",
            "add",
            &sub_src.to_string_lossy(),
            "vendor/dirty_sub",
        ],
    );
    git_ok(&repo, &["commit", "-m", "add submodules"]);

    // Make `dirty_sub` dirty with an untracked file (`S..U`).
    write_text(&repo.join("vendor/dirty_sub/extra.rs"), "// dirty\n");

    let host = Arc::new(GitTestHost::real_git(repo.clone()));
    let mut mgr = load_git_manager(Arc::clone(&host) as Arc<dyn PluginHostBridge>);

    let root = mgr
        .annotate_directory(PLUGIN_ID, &repo_ctx(&repo, "", 1, vec![]), no_cancel())
        .expect("root")
        .expect("root ann");
    assert_eq!(root.items["vendor"].cells["status"].text, "Modified");
    assert_eq!(
        root.items["vendor"]
            .badge
            .as_ref()
            .expect("vendor badge")
            .style,
        ItemBadgeStyle::Dot
    );

    let mut vendor_ctx = repo_ctx(
        &repo,
        "vendor",
        1,
        vec![entry_dir("clean_sub"), entry_dir("dirty_sub")],
    );
    vendor_ctx.matched_children = vec!["clean_sub".into(), "dirty_sub".into()];
    let vendor = mgr
        .annotate_directory(PLUGIN_ID, &vendor_ctx, no_cancel())
        .expect("vendor")
        .expect("vendor ann");

    let dirty = vendor.items.get("dirty_sub").expect("dirty_sub");
    assert_eq!(dirty.cells["status"].text, "Modified");
    assert_eq!(dirty.cells["status"].sort_rank, Some(60.0));
    assert_eq!(
        dirty.badge.as_ref().expect("dirty_sub badge").tone,
        AnnotationTone::Warning
    );

    let clean = vendor.items.get("clean_sub").expect("clean_sub");
    assert!(clean.name_tone.is_none());
    assert!(clean.cells.is_empty());
    let clean_badge = clean.badge.as_ref().expect("clean_sub badge");
    assert_eq!(clean_badge.tone, AnnotationTone::Neutral);
    assert_eq!(clean_badge.icon.as_deref(), Some("strata-git-branch"));
    assert_eq!(clean.a11y_label.as_deref(), Some("Git repository"));

    // Verify staged submodule commit pointer change (`1 M. SC..`) classifies as Staged (50).
    let staged_sub_host = Arc::new(GitTestHost::mocked(|_| {
        Ok(ProcessRunOutput {
            exit_code: 0,
            stdout: concat!(
                "# branch.head main\0",
                "1 M. SC.. 160000 160000 160000 aaaa bbbb sub_ptr\0"
            )
            .to_owned(),
            ..ProcessRunOutput::default()
        })
    }));
    let mut staged_mgr = load_git_manager(staged_sub_host);
    let sub_ann = staged_mgr
        .annotate_directory(PLUGIN_ID, &repo_ctx(&repo, "", 1, vec![]), no_cancel())
        .expect("staged sub")
        .expect("staged sub ann");
    assert_eq!(sub_ann.items["sub_ptr"].cells["status"].text, "Staged");
    assert_eq!(
        sub_ann.items["sub_ptr"].cells["status"].sort_rank,
        Some(50.0)
    );
}

#[test]
fn detached_head_unborn_repo_and_watch_path_states() {
    let tmp = TempDir::new().expect("tempdir");
    let repo = tmp.path().join("repo");
    init_repo(&repo, "strata-next");

    let host = Arc::new(GitTestHost::real_git(repo.clone()));
    let mut mgr = load_git_manager(Arc::clone(&host) as Arc<dyn PluginHostBridge>);

    // Verify manifest never requires `Capability::Fs`.
    let desc = mgr
        .descriptors()
        .into_iter()
        .find(|d| d.manifest.id == PLUGIN_ID)
        .expect("git-status descriptor");
    assert!(!desc.manifest.has_capability(Capability::Fs));
    assert!(desc.manifest.has_capability(Capability::Process));

    // Unborn repository (0 commits): shows branch name in neutral tone.
    let unborn = mgr
        .annotate_directory(PLUGIN_ID, &repo_ctx(&repo, "", 1, vec![]), no_cancel())
        .expect("unborn")
        .expect("unborn ann");
    assert_eq!(unborn.header_badges.len(), 1);
    assert_eq!(unborn.header_badges[0].text, "strata-next");
    assert_eq!(unborn.header_badges[0].tone, AnnotationTone::Neutral);

    // Watch-path operation states without any `Capability::Fs`.
    for (watch_path, expected_suffix) in [
        (".git/MERGE_HEAD", "merge"),
        (".git/REBASE_HEAD", "rebase"),
        (".git/rebase-merge", "rebase"),
        (".git/rebase-apply", "rebase"),
        (".git/CHERRY_PICK_HEAD", "cherry-pick"),
        (".git/REVERT_HEAD", "revert"),
    ] {
        let mut ctx = repo_ctx(&repo, "", 1, vec![]);
        ctx.present_watch_paths = vec![watch_path.to_owned()];
        let ann = mgr
            .annotate_directory(PLUGIN_ID, &ctx, no_cancel())
            .expect("watch state")
            .expect("watch state ann");
        assert_eq!(
            ann.header_badges[0].text,
            format!("strata-next · {expected_suffix}")
        );
        assert_eq!(ann.header_badges[0].tone, AnnotationTone::Warning);
        assert_eq!(
            ann.header_badges[0].copy_text.as_deref(),
            Some("strata-next")
        );
    }

    // Commit and detach HEAD: shows 7-char OID in warning tone.
    write_text(&repo.join("a.txt"), "hello\n");
    git_ok(&repo, &["add", "."]);
    git_ok(&repo, &["commit", "-m", "first"]);
    git_ok(&repo, &["checkout", "--detach", "HEAD"]);

    let rev = run_git(&repo, &["rev-parse", "--short=7", "HEAD"]);
    let short_oid = String::from_utf8_lossy(&rev.stdout).trim().to_owned();
    let detached = mgr
        .annotate_directory(PLUGIN_ID, &repo_ctx(&repo, "", 2, vec![]), no_cancel())
        .expect("detached")
        .expect("detached ann");
    assert_eq!(detached.header_badges[0].text, short_oid);
    assert_eq!(detached.header_badges[0].tone, AnnotationTone::Warning);
    assert_eq!(
        detached.header_badges[0].copy_text.as_deref(),
        Some(short_oid.as_str())
    );
}

#[test]
fn parent_directory_emits_clean_repo_badges_with_zero_git_spawns() {
    let host = Arc::new(GitTestHost::mocked(|_| {
        panic!("parent directory must NEVER invoke git subprocess");
    }));
    let mut mgr = load_git_manager(Arc::clone(&host) as Arc<dyn PluginHostBridge>);

    let mut ctx = DirectoryAnnotateCtx {
        dir: "/workspace/dev".into(),
        scope_root: None,
        rel_dir: None,
        scope_epoch: 0,
        matched_children: vec!["strata".into(), "rune".into()],
        entries: vec![entry_dir("strata"), entry_dir("rune"), entry_dir("notes")],
        ..DirectoryAnnotateCtx::default()
    };

    let ann = mgr
        .annotate_directory(PLUGIN_ID, &ctx, no_cancel())
        .expect("parent dir")
        .expect("parent ann");
    assert!(!ann.active);
    assert!(ann.header_badges.is_empty());
    assert_eq!(host.call_count(), 0);
    assert_eq!(ann.items.len(), 2);
    assert!(!ann.items.contains_key("notes"));

    for repo_name in ["strata", "rune"] {
        let item = ann.items.get(repo_name).expect("repo badge");
        assert!(item.name_tone.is_none());
        assert!(item.cells.is_empty());
        assert_eq!(item.a11y_label.as_deref(), Some("Git repository"));
        let badge = item.badge.as_ref().expect("badge");
        assert_eq!(badge.tone, AnnotationTone::Neutral);
        assert_eq!(badge.style, ItemBadgeStyle::Icon);
        assert_eq!(badge.icon.as_deref(), Some("strata-git-branch"));
    }

    // `chip_style = "dots"` switches clean-repo badge style to Dot.
    ctx.config.insert("chip_style".into(), json!("dots"));
    let dots = mgr
        .annotate_directory(PLUGIN_ID, &ctx, no_cancel())
        .expect("parent dots")
        .expect("parent dots ann");
    assert_eq!(
        dots.items["strata"]
            .badge
            .as_ref()
            .expect("dots badge")
            .style,
        ItemBadgeStyle::Dot
    );
    assert_eq!(host.call_count(), 0);

    // `show_clean_repo_badges = false` suppresses badges cleanly.
    ctx.config
        .insert("show_clean_repo_badges".into(), json!(false));
    let hidden = mgr
        .annotate_directory(PLUGIN_ID, &ctx, no_cancel())
        .expect("parent hidden")
        .expect("parent hidden ann");
    assert!(!hidden.active);
    assert!(hidden.items.is_empty());
    assert_eq!(host.call_count(), 0);
}

#[test]
fn settings_toggles_dots_ignored_branch_pill() {
    let tmp = TempDir::new().expect("tempdir");
    let repo = tmp.path().join("repo");
    init_repo(&repo, "main");
    write_text(&repo.join(".gitignore"), "*.tmp\n");
    write_text(&repo.join("tracked.txt"), "v1\n");
    git_ok(&repo, &["add", "."]);
    git_ok(&repo, &["commit", "-m", "init"]);
    write_text(&repo.join("tracked.txt"), "v2\n");
    write_text(&repo.join("skip.tmp"), "ignored\n");

    let host = Arc::new(GitTestHost::real_git(repo.clone()));
    let mut mgr = load_git_manager(Arc::clone(&host) as Arc<dyn PluginHostBridge>);

    let mut cfg = Map::new();
    cfg.insert("chip_style".into(), json!("dots"));
    cfg.insert("show_ignored".into(), json!(false));
    cfg.insert("show_branch_pill".into(), json!(false));

    let mut ctx = repo_ctx(&repo, "", 1, vec![]);
    ctx.config = cfg;

    let ann = mgr
        .annotate_directory(PLUGIN_ID, &ctx, no_cancel())
        .expect("configured")
        .expect("configured ann");
    assert!(ann.active);
    assert!(ann.header_badges.is_empty());
    assert!(!ann.items.contains_key("skip.tmp"));
    let tracked = ann.items.get("tracked.txt").expect("tracked.txt");
    assert_eq!(
        tracked.badge.as_ref().expect("tracked badge").style,
        ItemBadgeStyle::Dot
    );
    assert!(
        host.last_request()
            .expect("git req")
            .args
            .iter()
            .any(|a| a == "--ignored=no")
    );
}

#[test]
fn repo_epoch_caching_and_invalidation() {
    let tmp = TempDir::new().expect("tempdir");
    let repo = tmp.path().join("repo");
    init_repo(&repo, "main");
    write_text(&repo.join("src/a.rs"), "v1\n");
    write_text(&repo.join("tests/t.rs"), "v1\n");
    git_ok(&repo, &["add", "."]);
    git_ok(&repo, &["commit", "-m", "init"]);
    write_text(&repo.join("src/a.rs"), "v2\n");

    let host = Arc::new(GitTestHost::real_git(repo.clone()));
    let mut mgr = load_git_manager(Arc::clone(&host) as Arc<dyn PluginHostBridge>);

    // 1st call spawns git once.
    let root = mgr
        .annotate_directory(PLUGIN_ID, &repo_ctx(&repo, "", 1, vec![]), no_cancel())
        .expect("call 1")
        .expect("ann 1");
    assert_eq!(root.items["src"].cells["status"].text, "Modified");
    assert_eq!(host.call_count(), 1);

    // 2nd & 3rd calls on subdirs with same (scope_root, scope_epoch) hit VM LRU cache (0 spawns).
    let src = mgr
        .annotate_directory(PLUGIN_ID, &repo_ctx(&repo, "src", 1, vec![]), no_cancel())
        .expect("call 2")
        .expect("ann 2");
    assert_eq!(src.items["a.rs"].cells["status"].text, "Modified");
    let tests = mgr
        .annotate_directory(PLUGIN_ID, &repo_ctx(&repo, "tests", 1, vec![]), no_cancel())
        .expect("call 3")
        .expect("ann 3");
    assert!(tests.items.is_empty());
    assert_eq!(host.call_count(), 1);

    // Mutate repo and bump `scope_epoch` -> refreshes and picks up new change.
    write_text(&repo.join("tests/t.rs"), "v2\n");
    let tests_refreshed = mgr
        .annotate_directory(PLUGIN_ID, &repo_ctx(&repo, "tests", 2, vec![]), no_cancel())
        .expect("call 4")
        .expect("ann 4");
    assert_eq!(
        tests_refreshed.items["t.rs"].cells["status"].text,
        "Modified"
    );
    assert_eq!(host.call_count(), 2);

    // Toggling `show_ignored` with same epoch also misses cache.
    let mut ctx_no_ign = repo_ctx(&repo, "tests", 2, vec![]);
    ctx_no_ign
        .config
        .insert("show_ignored".into(), json!(false));
    let _ = mgr
        .annotate_directory(PLUGIN_ID, &ctx_no_ign, no_cancel())
        .expect("call 5");
    assert_eq!(host.call_count(), 3);
}

#[test]
fn lru_cache_bounds_to_four_repos_and_preserves_spaced_filenames() {
    let host = Arc::new(GitTestHost::mocked(|_| {
        Ok(ProcessRunOutput {
            exit_code: 0,
            stdout: concat!(
                "# branch.head main\0",
                "1 .M N... 100644 100644 100644 aaaa bbbb my folder/ leading space.txt\0"
            )
            .to_owned(),
            ..ProcessRunOutput::default()
        })
    }));
    let mut mgr = load_git_manager(Arc::clone(&host) as Arc<dyn PluginHostBridge>);

    // Fill all 4 LRU slots.
    for i in 1..=4 {
        let p = PathBuf::from(format!("/repo-{i}"));
        let ann = mgr
            .annotate_directory(
                PLUGIN_ID,
                &repo_ctx(&p, "my folder", 1, vec![]),
                no_cancel(),
            )
            .expect("fill cache")
            .expect("ann");
        assert!(ann.items.contains_key(" leading space.txt"));
    }
    assert_eq!(host.call_count(), 4);

    // Re-visiting repo-1 hits cache and promotes it to MRU (making repo-2 LRU).
    let _ = mgr
        .annotate_directory(
            PLUGIN_ID,
            &repo_ctx(Path::new("/repo-1"), "", 1, vec![]),
            no_cancel(),
        )
        .expect("hit repo-1");
    assert_eq!(host.call_count(), 4);

    // Inserting repo-5 evicts repo-2 while keeping repo-1 cached.
    let _ = mgr
        .annotate_directory(
            PLUGIN_ID,
            &repo_ctx(Path::new("/repo-5"), "", 1, vec![]),
            no_cancel(),
        )
        .expect("insert repo-5");
    assert_eq!(host.call_count(), 5);

    let _ = mgr
        .annotate_directory(
            PLUGIN_ID,
            &repo_ctx(Path::new("/repo-1"), "", 1, vec![]),
            no_cancel(),
        )
        .expect("repo-1 still cached");
    assert_eq!(host.call_count(), 5);

    let _ = mgr
        .annotate_directory(
            PLUGIN_ID,
            &repo_ctx(Path::new("/repo-2"), "", 1, vec![]),
            no_cancel(),
        )
        .expect("repo-2 evicted");
    assert_eq!(host.call_count(), 6);
}

#[test]
fn missing_git_timeout_and_cancellation_behavior() {
    let ctx = repo_ctx(Path::new("/fake/repo"), "", 1, vec![]);

    // Missing git / sandbox unavailable: returns None and stays Active.
    let missing_host = Arc::new(GitTestHost::mocked(|_| {
        Err(HostError::Denied("bwrap unavailable".into()))
    }));
    let mut mgr_missing = load_git_manager(missing_host);
    let out = mgr_missing
        .annotate_directory(PLUGIN_ID, &ctx, no_cancel())
        .expect("missing git should not error");
    assert!(out.is_none());
    assert_eq!(plugin_health(&mgr_missing), PluginHealth::Active);

    // Timeout: returns None, stays Active, and does not cache the failure.
    let timeout_host = Arc::new(GitTestHost::mocked(|_| {
        Ok(ProcessRunOutput {
            exit_code: -1,
            stdout: String::new(),
            stdout_bytes: None,
            stderr: "timed out".into(),
            timed_out: true,
        })
    }));
    let mut mgr_timeout = load_git_manager(Arc::clone(&timeout_host) as Arc<dyn PluginHostBridge>);
    assert!(
        mgr_timeout
            .annotate_directory(PLUGIN_ID, &ctx, no_cancel())
            .expect("timeout returns Ok(None)")
            .is_none()
    );
    assert!(
        mgr_timeout
            .annotate_directory(PLUGIN_ID, &ctx, no_cancel())
            .expect("retry after timeout")
            .is_none()
    );
    assert_eq!(timeout_host.call_count(), 2);
    assert_eq!(plugin_health(&mgr_timeout), PluginHealth::Active);

    // Non-zero exit code: returns None and stays Active.
    let err_exit_host = Arc::new(GitTestHost::mocked(|_| {
        Ok(ProcessRunOutput {
            exit_code: 128,
            stdout: String::new(),
            stdout_bytes: None,
            stderr: "fatal: not a git repository".into(),
            timed_out: false,
        })
    }));
    let mut mgr_exit = load_git_manager(err_exit_host);
    assert!(
        mgr_exit
            .annotate_directory(PLUGIN_ID, &ctx, no_cancel())
            .expect("non-zero exit returns Ok(None)")
            .is_none()
    );
    assert_eq!(plugin_health(&mgr_exit), PluginHealth::Active);

    // HostError::Cancelled MUST propagate out of `pcall` as LuauError::Cancelled (never cached)
    // while keeping PluginHealth::Active.
    let cancel_host = Arc::new(GitTestHost::mocked(|_| Err(HostError::Cancelled)));
    let mut mgr_cancel = load_git_manager(cancel_host);
    let err = mgr_cancel
        .annotate_directory(PLUGIN_ID, &ctx, no_cancel())
        .expect_err("cancellation must escape pcall");
    assert!(
        matches!(err, LuauError::Cancelled { .. }),
        "expected LuauError::Cancelled, got {err:?}"
    );
    assert_eq!(plugin_health(&mgr_cancel), PluginHealth::Active);
}

fn plugin_health(mgr: &PluginManager) -> PluginHealth {
    mgr.descriptors()
        .into_iter()
        .find(|d| d.manifest.id == PLUGIN_ID)
        .expect("git-status descriptor")
        .health
}

fn extract_quoted_after(src: &str, needle: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = src;
    while let Some(idx) = rest.find(needle) {
        let after = &rest[idx + needle.len()..];
        if let Some(end) = after.find('"') {
            out.push(after[..end].to_owned());
            rest = &after[end + 1..];
        } else {
            break;
        }
    }
    out
}

#[test]
fn all_i18n_keys_and_manifest_strings_exist_in_en_locale() {
    let en = load_en_locale();
    let plugin_dir = bundled_plugins_root().join(PLUGIN_ID);

    let manifest_raw =
        fs::read_to_string(plugin_dir.join("manifest.toml")).expect("read manifest.toml");
    let manifest = PluginManifest::from_toml_str(&manifest_raw).expect("valid manifest");

    let mut required_keys: Vec<String> = vec![manifest.name.clone(), manifest.description.clone()];
    if let Some(ref annotations) = manifest.annotations {
        for col in &annotations.columns {
            required_keys.push(col.title.clone());
        }
    }
    for field in &manifest.settings_schema {
        required_keys.push(field.label.clone());
        if let Some(ref desc) = field.description {
            required_keys.push(desc.clone());
        }
        if let Some(ref section) = field.section {
            required_keys.push(section.clone());
        }
        if let SettingFieldKind::Enum { ref options } = field.kind {
            for opt in options {
                required_keys.push(opt.label.clone());
                if let Some(ref desc) = opt.description {
                    required_keys.push(desc.clone());
                }
            }
        }
    }

    for file in ["init.luau", "porcelain.luau"] {
        let src = fs::read_to_string(plugin_dir.join(file)).expect("read luau source");
        required_keys.extend(extract_quoted_after(&src, "strata.i18n.tr(\""));
        required_keys.extend(extract_quoted_after(&src, "label_key = \""));
        required_keys.extend(extract_quoted_after(&src, "a11y_key = \""));
    }
    for state_key in ["merge", "rebase", "cherry-pick", "revert"] {
        required_keys.push(state_key.to_owned());
    }

    assert!(!required_keys.is_empty());
    let missing: Vec<&str> = required_keys
        .iter()
        .map(String::as_str)
        .filter(|k| !en.contains_key(*k))
        .collect();
    assert!(
        missing.is_empty(),
        "keys missing from data/locales/en.json: {missing:?}"
    );
}

#[test]
fn custom_status_colors_override_defaults_and_ignore_invalid_hex() {
    let dir = TempDir::new().expect("tempdir");
    let repo = dir.path().join("repo");
    init_repo(&repo, "main");
    write_text(&repo.join("mod.txt"), "v1\n");
    write_text(&repo.join("staged.txt"), "v1\n");
    write_text(&repo.join("old.txt"), "v1\n");
    git_ok(&repo, &["add", "-A"]);
    git_ok(&repo, &["commit", "-m", "init"]);

    write_text(&repo.join("mod.txt"), "v2\n");
    write_text(&repo.join("staged.txt"), "v2\n");
    git_ok(&repo, &["add", "staged.txt"]);
    git_ok(&repo, &["mv", "old.txt", "renamed.txt"]);
    write_text(&repo.join("new.txt"), "untracked\n");

    let host = Arc::new(GitTestHost::real_git(repo.clone()));
    let mut mgr = load_git_manager(host);

    let mut cfg = Map::new();
    cfg.insert("modified_color".to_owned(), json!("#FFAA33"));
    cfg.insert("staged_color".to_owned(), json!("#33ccff"));
    cfg.insert("new_color".to_owned(), json!(""));
    cfg.insert("renamed_color".to_owned(), json!("not-a-hex-color"));
    cfg.insert("clean_repo_color".to_owned(), json!("#8899aa"));

    let mut ctx = repo_ctx(
        &repo,
        "",
        1,
        vec![
            entry_file("mod.txt"),
            entry_file("staged.txt"),
            entry_file("renamed.txt"),
            entry_file("new.txt"),
        ],
    );
    ctx.matched_children = vec!["child_repo".to_owned()];
    ctx.config = cfg;

    let ann = mgr
        .annotate_directory(PLUGIN_ID, &ctx, no_cancel())
        .expect("annotate ok")
        .expect("annotation present");

    assert_eq!(
        ann.items["mod.txt"].name_tone,
        Some(AnnotationTone::Warning)
    );
    assert_eq!(ann.items["mod.txt"].name_color.as_deref(), Some("#ffaa33"));
    assert_eq!(
        ann.items["mod.txt"]
            .badge
            .as_ref()
            .and_then(|b| b.color.as_deref()),
        Some("#ffaa33")
    );
    assert_eq!(
        ann.items["mod.txt"].cells["status"].color.as_deref(),
        Some("#ffaa33")
    );
    assert_eq!(
        ann.items["staged.txt"].name_color.as_deref(),
        Some("#33ccff")
    );
    assert_eq!(ann.items["new.txt"].name_color, None);
    assert_eq!(
        ann.items["new.txt"].name_tone,
        Some(AnnotationTone::Success)
    );
    assert_eq!(ann.items["renamed.txt"].name_color, None);
    assert_eq!(
        ann.items["renamed.txt"].name_tone,
        Some(AnnotationTone::Info)
    );
    assert_eq!(
        ann.items["child_repo"]
            .badge
            .as_ref()
            .and_then(|b| b.color.as_deref()),
        Some("#8899aa")
    );
}
