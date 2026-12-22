// SPDX-License-Identifier: MIT

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use strata_plugin_ir::{
    AnnotateTrigger, AnnotationTone, DirectoryAnnotateCtx, DirectoryEntryInfo, PluginHealth,
    PluginKind, PluginSource,
};

use crate::error::{HostError, HostResult, LuauError};
use crate::host_bridge::{NoopHostBridge, PluginHostBridge, ProcessRunOutput, ProcessRunRequest};

use super::{PluginLoadOptions, PluginManager};

fn write_plugin(dir: &Path, manifest: &str, script: &str) {
    fs::create_dir_all(dir).expect("mkdir plugin");
    fs::write(dir.join("manifest.toml"), manifest).expect("write manifest");
    fs::write(dir.join("init.luau"), script).expect("write script");
}

struct AnnotateMockHost {
    i18n_calls: AtomicUsize,
    process_calls: Mutex<Vec<ProcessRunRequest>>,
    cancel_on_process: AtomicBool,
    process_sleep: Mutex<Duration>,
}

impl Default for AnnotateMockHost {
    fn default() -> Self {
        Self {
            i18n_calls: AtomicUsize::new(0),
            process_calls: Mutex::new(Vec::new()),
            cancel_on_process: AtomicBool::new(false),
            process_sleep: Mutex::new(Duration::ZERO),
        }
    }
}

impl PluginHostBridge for AnnotateMockHost {
    fn i18n_tr(&self, key: &str) -> String {
        self.i18n_calls.fetch_add(1, Ordering::Relaxed);
        format!("tr:{key}")
    }

    fn process_run(
        &self,
        _plugin_id: &str,
        request: ProcessRunRequest,
    ) -> HostResult<ProcessRunOutput> {
        self.process_calls.lock().expect("lock").push(request);
        let delay = *self.process_sleep.lock().expect("lock");
        if !delay.is_zero() {
            thread::sleep(delay);
        }
        if self.cancel_on_process.load(Ordering::Relaxed) {
            return Err(HostError::Cancelled);
        }
        Ok(ProcessRunOutput {
            exit_code: 0,
            stdout: "ok".into(),
            stdout_bytes: None,
            stderr: String::new(),
            timed_out: false,
        })
    }
}

#[test]
fn kind_filtered_discovery_avoids_duplicate_vms_and_honors_default_enabled() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let bundled = tmp.path().join("bundled");

    write_plugin(
        &bundled.join("strata.prev"),
        r#"
        id = "strata.prev"
        name = "Preview"
        version = "1.0.0"
        api_version = 1
        kinds = ["preview"]
        [preview]
        extensions = ["txt"]
        "#,
        "return {}",
    );
    write_plugin(
        &bundled.join("strata.ann"),
        r#"
        id = "strata.ann"
        name = "Ann"
        version = "1.0.0"
        api_version = 2
        default_enabled = true
        kinds = ["annotations"]
        "#,
        "return { annotate_directory = function() return nil end }",
    );
    write_plugin(
        &bundled.join("strata.dual"),
        r#"
        id = "strata.dual"
        name = "Dual"
        version = "1.0.0"
        api_version = 2
        default_enabled = false
        kinds = ["preview", "annotations"]
        [preview]
        extensions = ["txt"]
        "#,
        "return {}",
    );
    write_plugin(&bundled.join("strata.broken"), "id = [broken", "return {}");

    let roots = vec![(bundled, PluginSource::Bundled)];

    let mut prev_mgr = PluginManager::new(Arc::new(NoopHostBridge));
    let prev_errs =
        prev_mgr.discover_dirs_for_kind(Some(PluginKind::Preview), &roots, &BTreeMap::new());
    assert_eq!(
        prev_errs.len(),
        1,
        "preview worker reports invalid manifest once"
    );
    assert!(prev_mgr.descriptor("strata.prev").is_some());
    assert!(prev_mgr.descriptor("strata.dual").is_some());
    assert!(prev_mgr.descriptor("strata.ann").is_none());
    assert!(prev_mgr.descriptor("strata.broken").is_some());

    let mut ann_mgr = PluginManager::new(Arc::new(NoopHostBridge));
    let ann_errs =
        ann_mgr.discover_dirs_for_kind(Some(PluginKind::Annotations), &roots, &BTreeMap::new());
    assert!(
        ann_errs.is_empty(),
        "annotations worker must not double-report invalid manifests"
    );
    assert!(ann_mgr.descriptor("strata.prev").is_none());
    assert!(ann_mgr.descriptor("strata.broken").is_none());

    let ann_desc = ann_mgr.descriptor("strata.ann").expect("ann loaded");
    assert!(ann_desc.enabled, "bundled default_enabled = true honored");
    assert_eq!(ann_desc.health, PluginHealth::Active);

    let dual_desc = ann_mgr.descriptor("strata.dual").expect("dual loaded");
    assert!(
        !dual_desc.enabled,
        "bundled default_enabled = false honored"
    );
    assert_eq!(dual_desc.health, PluginHealth::Disabled);

    let mut override_mgr = PluginManager::new(Arc::new(NoopHostBridge));
    let opts = BTreeMap::from([(
        "strata.ann".to_owned(),
        PluginLoadOptions {
            enabled: Some(false),
            ..PluginLoadOptions::default()
        },
    )]);
    override_mgr.discover_dirs_for_kind(Some(PluginKind::Annotations), &roots, &opts);
    assert!(!override_mgr.descriptor("strata.ann").expect("ann").enabled);
}

#[test]
fn annotate_directory_passes_ctx_gates_i18n_by_source_and_caps_process_runs() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let bundled_dir = tmp.path().join("bundled/strata.ann");
    let user_dir = tmp.path().join("user/user.ann");

    let script = r#"
        local M = {}
        function M.annotate_directory(ctx)
            assert(ctx.dir == "/repo/crates")
            assert(ctx.scope_root == "/repo")
            assert(ctx.rel_dir == "crates")
            assert(ctx.scope_epoch == 7)
            assert(ctx.trigger == "fs_change")
            assert(ctx.matched_children[1] == "sub")
            assert(ctx.present_watch_paths[1] == ".git/HEAD")
            assert(ctx.entries[1].name == "lib.rs")
            assert(ctx.config.tag == "override")

            -- Run 4 allowed process calls with valid cwd, 5th must be denied.
            for i = 1, 4 do
                local out = strata.process.run({
                    program = "git",
                    args = { "status" },
                    cwd = "crates",
                })
                assert(out.exit_code == 0)
            end
            local ok5, err5 = pcall(strata.process.run, { program = "git", args = {} })
            assert(not ok5 and string.find(tostring(err5), "denied"), "5th run must be denied")

            -- Invalid cwd traversal must fail.
            local ok_bad = pcall(strata.process.run, { program = "git", cwd = "../outside" })
            assert(not ok_bad, "cwd traversal must fail")

            local label = strata.i18n.tr("Modified")
            return {
                active = true,
                header_badges = { { text = label, tone = "warning" } },
                items = {
                    ["lib.rs"] = {
                        badge = { tone = "warning", icon = "strata-pencil" },
                        cells = {
                            status = { text = label, sort_rank = 60 },
                            ghost = { text = "dropped" },
                        },
                    },
                },
                ttl_ms = 2000,
            }
        end
        return M
    "#;

    let manifest = |id: &str| {
        format!(
            r#"
            id = "{id}"
            name = "Ann"
            version = "1.0.0"
            api_version = 2
            default_enabled = true
            kinds = ["annotations"]
            capabilities = ["process"]
            [annotations]
            ancestor_markers = [".git"]
            [[annotations.columns]]
            id = "status"
            title = "Status"
            [process]
            scope = "ancestor_root"
            allowed_programs = ["git"]
            [defaults]
            tag = "default"
            "#
        )
    };
    write_plugin(&bundled_dir, &manifest("strata.ann"), script);
    write_plugin(&user_dir, &manifest("user.ann"), script);

    let host = Arc::new(AnnotateMockHost::default());
    let mut mgr = PluginManager::new(Arc::clone(&host) as Arc<dyn PluginHostBridge>);
    mgr.load_plugin_dir(
        &bundled_dir,
        PluginSource::Bundled,
        true,
        serde_json::Map::new(),
    )
    .expect("load bundled");
    mgr.load_plugin_dir(&user_dir, PluginSource::User, true, serde_json::Map::new())
        .expect("load user");

    let ctx = DirectoryAnnotateCtx {
        dir: "/repo/crates".into(),
        scope_root: Some("/repo".into()),
        rel_dir: Some("crates".into()),
        scope_epoch: 7,
        matched_children: vec!["sub".into()],
        present_watch_paths: vec![".git/HEAD".into()],
        entries: vec![DirectoryEntryInfo {
            name: "lib.rs".into(),
            is_dir: false,
            is_symlink: false,
            is_hidden: false,
        }],
        entries_truncated: false,
        config: serde_json::Map::from_iter([("tag".into(), serde_json::json!("override"))]),
        trigger: AnnotateTrigger::FsChange,
    };

    let bundled_out = mgr
        .annotate_directory("strata.ann", &ctx, Arc::new(AtomicBool::new(false)))
        .expect("bundled annotate")
        .expect("some annotation");
    assert_eq!(bundled_out.header_badges[0].text, "tr:Modified");
    assert_eq!(bundled_out.header_badges[0].tone, AnnotationTone::Warning);
    assert_eq!(bundled_out.items["lib.rs"].cells.len(), 1);
    assert_eq!(host.i18n_calls.load(Ordering::Relaxed), 1);
    assert_eq!(
        mgr.descriptor("strata.ann")
            .expect("bundled descriptor")
            .metrics
            .annotations,
        1
    );

    mgr.annotate_directory("strata.ann", &ctx, Arc::new(AtomicBool::new(false)))
        .expect("second annotate resets process counter");

    let calls = host.process_calls.lock().expect("lock");
    assert_eq!(calls.len(), 8);
    assert_eq!(calls[0].cwd.as_deref(), Some("crates"));
    drop(calls);

    let before_user_i18n = host.i18n_calls.load(Ordering::Relaxed);
    let user_out = mgr
        .annotate_directory("user.ann", &ctx, Arc::new(AtomicBool::new(false)))
        .expect("user annotate")
        .expect("some annotation");
    assert_eq!(user_out.header_badges[0].text, "Modified");
    assert_eq!(
        host.i18n_calls.load(Ordering::Relaxed),
        before_user_i18n,
        "user plugin must not invoke host.i18n_tr"
    );
}

#[test]
fn host_cancellation_cannot_be_swallowed_by_pcall_and_preserves_active_health() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let dir = tmp.path().join("user/cancel.test");
    write_plugin(
        &dir,
        r#"
        id = "cancel.test"
        name = "Cancel"
        version = "1.0.0"
        api_version = 2
        kinds = ["annotations"]
        capabilities = ["process"]
        [process]
        allowed_programs = ["git"]
        "#,
        r#"
        local M = {}
        function M.annotate_directory(ctx)
            -- Attempt to swallow cancellation with pcall and return empty table.
            local ok, res = pcall(strata.process.run, { program = "git", args = { "status" } })
            return { active = true, header_badges = { { text = tostring(ok) } } }
        end
        return M
        "#,
    );

    let host = Arc::new(AnnotateMockHost::default());
    host.cancel_on_process.store(true, Ordering::Relaxed);
    let mut mgr = PluginManager::new(Arc::clone(&host) as Arc<dyn PluginHostBridge>);
    mgr.load_plugin_dir(&dir, PluginSource::User, true, serde_json::Map::new())
        .expect("load");

    let err = mgr
        .annotate_directory(
            "cancel.test",
            &DirectoryAnnotateCtx::default(),
            Arc::new(AtomicBool::new(false)),
        )
        .expect_err("pcall must not swallow HostError::Cancelled");
    assert!(
        matches!(err, LuauError::Cancelled { ref plugin_id } if plugin_id == "cancel.test"),
        "expected Cancelled, got: {err:?}"
    );
    assert_eq!(
        mgr.descriptor("cancel.test")
            .expect("cancel descriptor")
            .health,
        PluginHealth::Active,
        "cancellation must never transition plugin to PluginHealth::Error"
    );
}

#[test]
fn wall_clock_budget_aborts_repeated_paused_host_io_even_inside_pcall() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let dir = tmp.path().join("user/wall.test");
    write_plugin(
        &dir,
        r#"
        id = "wall.test"
        name = "Wall"
        version = "1.0.0"
        api_version = 2
        kinds = ["annotations"]
        capabilities = ["process"]
        [process]
        allowed_programs = ["git"]
        "#,
        r#"
        local M = {}
        function M.annotate_directory(ctx)
            for i = 1, 4 do
                pcall(strata.process.run, { program = "git", args = {} })
            end
            return { active = true }
        end
        return M
        "#,
    );

    let host = Arc::new(AnnotateMockHost::default());
    *host.process_sleep.lock().expect("lock") = Duration::from_millis(35);
    let mut mgr = PluginManager::new(Arc::clone(&host) as Arc<dyn PluginHostBridge>)
        .with_annotate_budget(Duration::from_secs(5))
        .with_annotate_wall_clock_budget(Duration::from_millis(50));
    mgr.load_plugin_dir(&dir, PluginSource::User, true, serde_json::Map::new())
        .expect("load");

    let err = mgr
        .annotate_directory(
            "wall.test",
            &DirectoryAnnotateCtx::default(),
            Arc::new(AtomicBool::new(false)),
        )
        .expect_err("wall-clock budget must abort slow host I/O loop");
    assert!(
        matches!(err, LuauError::InterruptTimeout { .. }),
        "expected InterruptTimeout, got: {err:?}"
    );
}

#[test]
fn a_plugins_own_translations_come_before_the_host_catalog() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let manifest = |id: &str| {
        format!(
            "id = \"{id}\"\nname = \"Own\"\nversion = \"1.0.0\"\napi_version = 2\nkinds = [\"annotations\"]\n[annotations]\nancestor_markers = [\".git\"]\n"
        )
    };
    let script = r#"
        local M = {}
        function M.annotate_directory(ctx)
            return { active = true, header_badges = {
                { id = "own", text = strata.i18n.tr("Modified") },
                { id = "other", text = strata.i18n.tr("Branch") },
            } }
        end
        return M
    "#;
    let host = Arc::new(AnnotateMockHost::default());
    let mut mgr = PluginManager::new(host.clone());
    for (id, source, fallback) in [
        ("strata.own", PluginSource::Bundled, "tr:Branch"),
        ("user.own", PluginSource::User, "Branch"),
    ] {
        let dir = tmp.path().join(id);
        write_plugin(&dir, &manifest(id), script);
        fs::create_dir(dir.join("locales")).expect("create locales");
        fs::write(dir.join("locales/en.json"), r#"{"Modified": "Changed"}"#).expect("write locale");
        mgr.load_plugin_dir(&dir, source, true, Default::default())
            .expect("load plugin");
        let annotation = mgr
            .annotate_directory(
                id,
                &DirectoryAnnotateCtx::default(),
                Arc::new(AtomicBool::new(false)),
            )
            .expect("annotate")
            .expect("some annotation");
        let texts: Vec<&str> = annotation
            .header_badges
            .iter()
            .map(|badge| badge.text.as_str())
            .collect();
        assert_eq!(texts, ["Changed", fallback]);
        let descriptor = mgr.descriptor(id).expect("descriptor");
        assert_eq!(descriptor.messages.get("en", "Modified"), Some("Changed"));
    }
}
