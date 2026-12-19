// SPDX-License-Identifier: MIT

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use strata_plugin_ir::{
    ImageSource, PanelCtx, PluginFindStatus, PluginHealth, PluginKeyEvent, PluginPreviewOutput,
    PluginSource, PreviewCtx, PreviewFileInfo, ViewNode,
};

use crate::error::{HostError, HostResult, LuauError};
use crate::host_bridge::{
    NoopHostBridge, PluginHostBridge, ProcessRunOutput, ProcessRunRequest, ThemeInfo,
};

use super::{PluginLoadOptions, PluginManager};

fn write_plugin(dir: &Path, manifest: &str, script: &str) {
    fs::create_dir_all(dir).expect("mkdir plugin");
    fs::write(dir.join("manifest.toml"), manifest).expect("write manifest");
    fs::write(dir.join("init.luau"), script).expect("write script");
}

fn turned_on(ids: &[&str]) -> BTreeMap<String, PluginLoadOptions> {
    let on = PluginLoadOptions {
        enabled: Some(true),
        ..PluginLoadOptions::default()
    };
    ids.iter()
        .map(|id| ((*id).to_owned(), on.clone()))
        .collect()
}

fn sample_file(name: &str, mime: &str) -> PreviewFileInfo {
    PreviewFileInfo {
        path: format!("/tmp/{name}"),
        name: name.to_owned(),
        stem: name.split('.').next().unwrap_or(name).to_owned(),
        extension: name.rsplit_once('.').map(|(_, ext)| ext.to_owned()),
        mime: mime.to_owned(),
        size: 128,
        modified_unix: Some(1_700_000_000),
        is_symlink: false,
    }
}

struct MockHost {
    file_bytes: Vec<u8>,
    file_text: String,
    clipboard: Mutex<Vec<String>>,
    last_process: Mutex<Option<ProcessRunRequest>>,
}

impl Default for MockHost {
    fn default() -> Self {
        Self {
            file_bytes: vec![0x7f, b'E', b'L', b'F', 0x02, 0x01],
            file_text: "alpha\nbeta\ngamma\n".to_owned(),
            clipboard: Mutex::new(Vec::new()),
            last_process: Mutex::new(None),
        }
    }
}

impl PluginHostBridge for MockHost {
    fn file_read_text(
        &self,
        _plugin_id: &str,
        _file_path: &str,
        max_bytes: usize,
    ) -> HostResult<String> {
        Ok(self.file_text.chars().take(max_bytes).collect())
    }

    fn file_read_bytes(
        &self,
        _plugin_id: &str,
        _file_path: &str,
        offset: u64,
        len: usize,
    ) -> HostResult<Vec<u8>> {
        let start = (offset as usize).min(self.file_bytes.len());
        let end = start.saturating_add(len).min(self.file_bytes.len());
        Ok(self.file_bytes[start..end].to_vec())
    }

    fn clipboard_copy(&self, _plugin_id: &str, text: &str) -> HostResult<()> {
        self.clipboard.lock().expect("lock").push(text.to_owned());
        Ok(())
    }

    fn fs_exists(&self, _plugin_id: &str, path: &str) -> HostResult<bool> {
        Ok(path == "/tmp")
    }

    fn fs_read_text(&self, _plugin_id: &str, path: &str, _max_bytes: usize) -> HostResult<String> {
        Ok(format!("read {path}"))
    }

    fn process_run(
        &self,
        _plugin_id: &str,
        request: ProcessRunRequest,
    ) -> HostResult<ProcessRunOutput> {
        *self.last_process.lock().expect("lock") = Some(request);
        Ok(ProcessRunOutput {
            exit_code: 0,
            stdout: "sandboxed-ok".into(),
            stdout_bytes: None,
            stderr: String::new(),
            timed_out: false,
        })
    }

    fn theme_info(&self) -> ThemeInfo {
        ThemeInfo {
            is_light: true,
            name: "solarized-light".into(),
            tokens: BTreeMap::from([("accent".into(), "#268bd2".into())]),
        }
    }

    fn timer_after_ms(
        &self,
        _plugin_id: &str,
        _delay_ms: u64,
        _action_id: &str,
    ) -> HostResult<u64> {
        Ok(42)
    }

    fn timer_cancel(&self, _plugin_id: &str, timer_id: u64) -> HostResult<()> {
        if timer_id == 42 {
            Ok(())
        } else {
            Err(HostError::NotFound(timer_id.to_string()))
        }
    }
}

#[test]
fn sandbox_blocks_dangerous_globals_and_path_traversal_but_allows_local_require() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let plugin_dir = tmp.path().join("acme.sandbox");
    fs::create_dir_all(&plugin_dir).expect("mkdir");
    fs::write(tmp.path().join("outside.luau"), "return { secret = 1 }").expect("write outside");
    fs::write(plugin_dir.join("helpers.luau"), "return { answer = 42 }").expect("write helper");

    let manifest = r#"
        id = "acme.sandbox"
        name = "Sandbox Test"
        version = "1.0.0"
        api_version = 1
        kinds = ["preview"]
        [preview]
        extensions = ["txt"]
    "#;
    let script = r#"
        local helpers = require("./helpers")
        local M = {}
        function M.preview(ctx)
            assert(io == nil, "io must be nil")
            assert(debug == nil, "debug must be nil")
            assert(os == nil or os.execute == nil, "os.execute must be nil")
            local ok, err = pcall(require, "../outside")
            assert(not ok, "parent require must fail")
            return ui.simple_preview({
                header_details = { tostring(helpers.answer), tostring(err) },
            })
        end
        return M
    "#;
    write_plugin(&plugin_dir, manifest, script);

    let mut mgr = PluginManager::new(Arc::new(NoopHostBridge));
    mgr.load_plugin_dir(&plugin_dir, PluginSource::User, true, Default::default())
        .expect("load sandbox plugin");

    let ctx = PreviewCtx {
        file: sample_file("a.txt", "text/plain"),
        ..PreviewCtx::default()
    };
    let out = mgr
        .open_preview("acme.sandbox", &ctx, Arc::new(AtomicBool::new(false)))
        .expect("preview should pass sandbox assertions");
    let PluginPreviewOutput::Simple(simple) = out else {
        panic!("expected Simple preview");
    };
    assert_eq!(simple.header_details[0], "42");
    assert!(simple.header_details[1].contains("denied"));
}

#[test]
fn enforces_memory_limit_and_records_error_health() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let plugin_dir = tmp.path().join("acme.oom");
    write_plugin(
        &plugin_dir,
        r#"
        id = "acme.oom"
        name = "OOM"
        version = "1.0.0"
        api_version = 1
        kinds = ["preview"]
        [preview]
        extensions = ["bin"]
        "#,
        r#"
        local M = {}
        function M.preview(ctx)
            local chunks = {}
            local block = string.rep("A", 65536)
            for i = 1, 512 do
                chunks[i] = block .. tostring(i)
            end
            return ui.simple_preview({})
        end
        return M
        "#,
    );

    let mut mgr = PluginManager::new(Arc::new(NoopHostBridge)).with_memory_limit(2 * 1024 * 1024);
    mgr.load_plugin_dir(&plugin_dir, PluginSource::User, true, Default::default())
        .expect("load oom");

    let ctx = PreviewCtx {
        file: sample_file("a.bin", "application/octet-stream"),
        ..PreviewCtx::default()
    };
    let err = mgr
        .open_preview("acme.oom", &ctx, Arc::new(AtomicBool::new(false)))
        .expect_err("allocation must hit memory limit");
    assert!(
        matches!(err, LuauError::MemoryLimit { .. }),
        "expected MemoryLimit, got {err:?}"
    );
    let desc = mgr.descriptor("acme.oom").expect("descriptor");
    assert!(matches!(desc.health, PluginHealth::Error { .. }));
}

#[test]
fn enforces_interrupt_timeout_on_infinite_loop() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let plugin_dir = tmp.path().join("acme.spin");
    write_plugin(
        &plugin_dir,
        r#"
        id = "acme.spin"
        name = "Spinner"
        version = "1.0.0"
        api_version = 1
        kinds = ["preview"]
        [preview]
        extensions = ["bin"]
        "#,
        r#"
        local M = {}
        function M.preview(ctx)
            local x = 0
            while true do
                x += 1
            end
        end
        return M
        "#,
    );

    let mut mgr =
        PluginManager::new(Arc::new(NoopHostBridge)).with_open_budget(Duration::from_millis(40));
    mgr.load_plugin_dir(&plugin_dir, PluginSource::User, true, Default::default())
        .expect("load spin");

    let ctx = PreviewCtx {
        file: sample_file("a.bin", "application/octet-stream"),
        ..PreviewCtx::default()
    };
    let err = mgr
        .open_preview("acme.spin", &ctx, Arc::new(AtomicBool::new(false)))
        .expect_err("infinite loop must time out");
    assert!(
        matches!(err, LuauError::InterruptTimeout { .. }),
        "expected InterruptTimeout, got {err:?}"
    );
    assert!(matches!(
        mgr.descriptor("acme.spin").expect("desc").health,
        PluginHealth::Error { .. }
    ));
}

#[test]
fn cancellation_aborts_preview_without_poisoning_plugin_health() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let plugin_dir = tmp.path().join("acme.cancel");
    write_plugin(
        &plugin_dir,
        r#"
        id = "acme.cancel"
        name = "Cancel"
        version = "1.0.0"
        api_version = 1
        kinds = ["preview"]
        [preview]
        extensions = ["bin"]
        "#,
        r#"
        local M = {}
        function M.preview(ctx)
            local n = 0
            for i = 1, 100000000 do
                n += i
            end
            return ui.simple_preview({ header_details = { tostring(n) } })
        end
        return M
        "#,
    );

    let mut mgr =
        PluginManager::new(Arc::new(NoopHostBridge)).with_open_budget(Duration::from_secs(5));
    mgr.load_plugin_dir(&plugin_dir, PluginSource::User, true, Default::default())
        .expect("load cancel");

    let cancel = Arc::new(AtomicBool::new(false));
    let cancel_trigger = Arc::clone(&cancel);
    let handle = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(25));
        cancel_trigger.store(true, Ordering::Relaxed);
    });

    let ctx = PreviewCtx {
        file: sample_file("a.bin", "application/octet-stream"),
        ..PreviewCtx::default()
    };
    let err = mgr
        .open_preview("acme.cancel", &ctx, cancel)
        .expect_err("preview should be cancelled");
    handle.join().expect("join");

    assert!(
        matches!(err, LuauError::Cancelled { .. }),
        "expected Cancelled, got {err:?}"
    );
    assert_eq!(
        mgr.descriptor("acme.cancel").expect("desc").health,
        PluginHealth::Active,
        "cancelled preview must keep plugin Active"
    );
}

#[test]
fn enforces_capabilities_and_allows_scoped_file_without_fs() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let host = Arc::new(MockHost::default());

    let no_caps_dir = tmp.path().join("acme.nocaps");
    write_plugin(
        &no_caps_dir,
        r#"
        id = "acme.nocaps"
        name = "No Caps"
        version = "1.0.0"
        api_version = 1
        kinds = ["preview"]
        [preview]
        extensions = ["elf"]
        "#,
        r#"
        local M = {}
        function M.can_preview(file)
            local hdr = strata.file.read_bytes(0, 4)
            return buffer.readu8(hdr, 0) == 0x7f and buffer.readu8(hdr, 1) == 69
        end
        function M.preview(ctx)
            local ok_clip = pcall(strata.clipboard.copy, "x")
            local ok_fs = pcall(strata.fs.exists, "/etc/passwd")
            local ok_proc = pcall(strata.process.run, { program = "echo" })
            local ok_timer = pcall(strata.timer.after_ms, 10, "tick")
            assert(not ok_clip and not ok_fs and not ok_proc and not ok_timer)
            local lines = strata.file.lines(2)
            local raw = strata.file.read_bytes(0, 4)
            return ui.simple_preview({
                image = { png_bytes = raw, fit = "contain", zoomable = true },
                header_details = { lines[1], lines[2], strata.theme.name() },
            })
        end
        return M
        "#,
    );

    let with_caps_dir = tmp.path().join("acme.withcaps");
    write_plugin(
        &with_caps_dir,
        r#"
        id = "acme.withcaps"
        name = "With Caps"
        version = "1.0.0"
        api_version = 1
        kinds = ["preview"]
        capabilities = ["clipboard", "fs", "process", "timer"]
        [preview]
        extensions = ["elf"]
        [process]
        allowed_programs = ["sqlite3"]
        "#,
        r#"
        local M = {}
        function M.preview(ctx)
            strata.clipboard.copy("copied-val")
            local beside = strata.fs.exists("/tmp")
            local elsewhere = pcall(strata.fs.read_text, "/etc/hostname")
            local out = strata.process.run({ program = "sqlite3", args = { "-version" } })
            local tid = strata.timer.after_ms(50, "refresh")
            strata.timer.cancel(tid)
            return ui.simple_preview({
                header_details = {
                    tostring(beside), tostring(elsewhere), out.stdout, tostring(tid),
                },
            })
        end
        return M
        "#,
    );

    let mut mgr = PluginManager::new(host.clone());
    mgr.load_plugin_dir(&no_caps_dir, PluginSource::User, true, Default::default())
        .expect("load nocaps");
    mgr.load_plugin_dir(&with_caps_dir, PluginSource::User, true, Default::default())
        .expect("load withcaps");

    let file = sample_file("app.elf", "application/x-elf");
    assert!(mgr.can_preview("acme.nocaps", &file).expect("can_preview"));

    let ctx = PreviewCtx {
        file: file.clone(),
        ..PreviewCtx::default()
    };
    let out = mgr
        .open_preview("acme.nocaps", &ctx, Arc::new(AtomicBool::new(false)))
        .expect("nocaps preview");
    let PluginPreviewOutput::Simple(simple) = out else {
        panic!("expected Simple");
    };
    assert_eq!(
        simple.image.expect("img").source,
        ImageSource::PngBytes(vec![0x7f, b'E', b'L', b'F'])
    );
    assert_eq!(
        simple.header_details,
        vec!["alpha", "beta", "solarized-light"]
    );

    let out2 = mgr
        .open_preview("acme.withcaps", &ctx, Arc::new(AtomicBool::new(false)))
        .expect("withcaps preview");
    let PluginPreviewOutput::Simple(simple2) = out2 else {
        panic!("expected Simple 2");
    };
    assert_eq!(
        simple2.header_details,
        vec!["true", "false", "sandboxed-ok", "42"],
        "the fs capability reads beside the previewed file and nowhere else"
    );
    assert_eq!(
        host.clipboard.lock().expect("lock").as_slice(),
        &["copied-val"]
    );
    let proc_req = host
        .last_process
        .lock()
        .expect("lock")
        .clone()
        .expect("process run");
    assert_eq!(proc_req.active_file.as_deref(), Some("/tmp/app.elf"));
}

#[test]
fn interactive_panel_supports_actions_keys_find_config_change_and_close() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let plugin_dir = tmp.path().join("acme.panel");
    write_plugin(
        &plugin_dir,
        r#"
        id = "acme.panel"
        name = "Panel"
        version = "1.0.0"
        api_version = 1
        kinds = ["preview"]
        [preview]
        extensions = ["hex"]
        [defaults]
        bytes_per_row = 16
        "#,
        r#"
        local M = {}
        function M.open(ctx)
            return {
                page = 1,
                bytes_per_row = ctx.config.bytes_per_row,
                query = "",
                match_idx = 0,
                closed = false,
            }
        end
        function M.render(state, panel_ctx)
            return {
                node = ui.text(string.format("p=%d bpr=%d q=%s m=%d", state.page, state.bytes_per_row, state.query, state.match_idx)),
                searchable = true,
                header_details = { "page " .. tostring(state.page) },
            }
        end
        function M.on_action(state, action_id, payload)
            if action_id == "next" then
                state.page += (payload and payload.delta or 1)
            end
        end
        function M.on_key(state, ev)
            if ev.key == "PageDown" then
                state.page += 1
                return true
            end
            return false
        end
        function M.on_find(state, query)
            state.query = query
            state.match_idx = 1
            return { current = 1, total = 3 }
        end
        function M.on_find_step(state, forward)
            state.match_idx += (forward and 1 or -1)
            return { current = state.match_idx, total = 3 }
        end
        function M.on_find_end(state)
            state.query = ""
            state.match_idx = 0
        end
        function M.on_config_change(state, cfg)
            state.bytes_per_row = cfg.bytes_per_row
        end
        function M.on_close(state)
            state.closed = true
        end
        return M
        "#,
    );

    let mut mgr = PluginManager::new(Arc::new(NoopHostBridge));
    mgr.load_plugin_dir(&plugin_dir, PluginSource::User, true, Default::default())
        .expect("load panel");

    let ctx = PreviewCtx {
        file: sample_file("dump.hex", "application/octet-stream"),
        ..PreviewCtx::default()
    };
    let out = mgr
        .open_preview("acme.panel", &ctx, Arc::new(AtomicBool::new(false)))
        .expect("open panel");
    let PluginPreviewOutput::Panel(p0) = out else {
        panic!("expected Panel");
    };
    assert!(p0.searchable);
    assert_text(&p0.node, "p=1 bpr=16 q= m=0");

    let pctx = PanelCtx::default();
    let p1 = mgr
        .on_action(
            "acme.panel",
            "next",
            serde_json::json!({ "delta": 2 }),
            &pctx,
        )
        .expect("on_action")
        .expect("panel");
    assert_text(&p1.node, "p=3 bpr=16 q= m=0");

    let (consumed, p2) = mgr
        .on_key(
            "acme.panel",
            &PluginKeyEvent {
                key: "PageDown".into(),
                ..Default::default()
            },
            &pctx,
        )
        .expect("on_key");
    assert!(consumed);
    assert_text(&p2.expect("panel").node, "p=4 bpr=16 q= m=0");

    let (st1, p3) = mgr
        .on_find("acme.panel", "deadbeef", &pctx)
        .expect("on_find");
    assert_eq!(
        st1,
        Some(PluginFindStatus {
            current: Some(1),
            total: 3
        })
    );
    assert_text(&p3.expect("panel").node, "p=4 bpr=16 q=deadbeef m=1");

    let (st2, _) = mgr
        .on_find_step("acme.panel", true, &pctx)
        .expect("on_find_step");
    assert_eq!(
        st2,
        Some(PluginFindStatus {
            current: Some(2),
            total: 3
        })
    );

    let p4 = mgr
        .on_find_end("acme.panel", &pctx)
        .expect("on_find_end")
        .expect("panel");
    assert_text(&p4.node, "p=4 bpr=16 q= m=0");

    mgr.update_config(
        "acme.panel",
        serde_json::Map::from_iter([("bytes_per_row".into(), serde_json::json!(32))]),
    )
    .expect("update_config");
    let p5 = mgr.render_panel("acme.panel", &pctx).expect("re-render");
    assert_text(&p5.node, "p=4 bpr=32 q= m=0");

    mgr.close_preview("acme.panel");
    assert!(matches!(
        mgr.render_panel("acme.panel", &pctx),
        Err(LuauError::NoActiveSession(_))
    ));
}

#[test]
fn discovery_handles_user_override_error_isolation_and_candidate_ranking() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let bundled = tmp.path().join("bundled");
    let user = tmp.path().join("user");

    write_plugin(
        &bundled.join("acme.shared"),
        r#"
        id = "acme.shared"
        name = "Bundled Shared"
        version = "1.0.0"
        api_version = 1
        kinds = ["preview"]
        [preview]
        extensions = ["dat"]
        priority = 5
        "#,
        "return { preview = function() return ui.simple_preview({ header_details = { 'bundled' } }) end }",
    );
    write_plugin(
        &user.join("acme.shared"),
        r#"
        id = "acme.shared"
        name = "User Shared"
        version = "2.0.0"
        api_version = 1
        kinds = ["preview"]
        [preview]
        extensions = ["dat"]
        priority = 5
        "#,
        "return { preview = function() return ui.simple_preview({ header_details = { 'user' } }) end }",
    );

    write_plugin(
        &user.join("acme.override"),
        r#"
        id = "acme.override"
        name = "Override"
        version = "1.0.0"
        api_version = 1
        kinds = ["preview"]
        [preview]
        extensions = ["dat"]
        priority = 1
        override_builtin = true
        "#,
        "return { preview = function() return nil end }",
    );

    write_plugin(
        &user.join("acme.high"),
        r#"
        id = "acme.high"
        name = "High"
        version = "1.0.0"
        api_version = 1
        kinds = ["preview"]
        [preview]
        extensions = ["dat"]
        priority = 20
        "#,
        "return { preview = function() return nil end }",
    );

    let bad_manifest_dir = user.join("acme.broken_manifest");
    fs::create_dir_all(&bad_manifest_dir).expect("mkdir bad");
    fs::write(bad_manifest_dir.join("manifest.toml"), "id = \"bad id\"\n").expect("write bad");

    write_plugin(
        &user.join("acme.crasher"),
        r#"
        id = "acme.crasher"
        name = "Crasher"
        version = "1.0.0"
        api_version = 1
        kinds = ["preview"]
        [preview]
        extensions = ["dat"]
        "#,
        r#"
        local M = {}
        local function boom()
            error("kaboom inside helper")
        end
        function M.preview(ctx)
            boom()
        end
        return M
        "#,
    );

    let mut mgr = PluginManager::new(Arc::new(NoopHostBridge));
    let errs = mgr.discover_dirs(
        &[(bundled, PluginSource::Bundled), (user, PluginSource::User)],
        &turned_on(&["acme.override", "acme.high", "acme.shared", "acme.crasher"]),
    );
    assert_eq!(
        errs.len(),
        1,
        "only broken manifest should error on discovery"
    );

    let shared_desc = mgr.descriptor("acme.shared").expect("shared");
    assert_eq!(shared_desc.source, PluginSource::User);
    assert_eq!(shared_desc.manifest.version, "2.0.0");

    let broken_desc = mgr
        .descriptor("acme.broken_manifest")
        .expect("broken manifest recorded");
    assert!(matches!(broken_desc.health, PluginHealth::Error { .. }));

    let file = sample_file("sample.dat", "application/octet-stream");
    let ranked = mgr.matching_plugins(&file);
    assert_eq!(
        ranked,
        vec![
            "acme.override".to_owned(),
            "acme.high".to_owned(),
            "acme.shared".to_owned(),
            "acme.crasher".to_owned(),
        ]
    );

    let ctx = PreviewCtx {
        file: file.clone(),
        ..PreviewCtx::default()
    };
    let crash_err = mgr
        .open_preview("acme.crasher", &ctx, Arc::new(AtomicBool::new(false)))
        .expect_err("crasher should fail");
    assert!(matches!(crash_err, LuauError::Runtime { .. }));
    let crash_desc = mgr.descriptor("acme.crasher").expect("crasher desc");
    let PluginHealth::Error { message, traceback } = crash_desc.health else {
        panic!("expected Error health");
    };
    assert!(message.contains("kaboom inside helper"));
    assert!(
        traceback.contains("boom") || message.contains("init.luau"),
        "expected traceback info: msg={message}, tb={traceback}"
    );

    let shared_out = mgr
        .open_preview("acme.shared", &ctx, Arc::new(AtomicBool::new(false)))
        .expect("shared still works");
    let PluginPreviewOutput::Simple(simple) = shared_out else {
        panic!("expected simple");
    };
    assert_eq!(simple.header_details, vec!["user"]);
}

fn assert_text(node: &ViewNode, expected: &str) {
    match node {
        ViewNode::Text { text, .. } => assert_eq!(text, expected),
        other => panic!("expected ViewNode::Text({expected:?}), got {other:?}"),
    }
}

#[test]
fn pcall_and_xpcall_cannot_trap_interrupt_timeout_or_cancellation() {
    let tmp = tempfile::tempdir().expect("tempdir");

    let pcall_dir = tmp.path().join("acme.pcall_spin");
    write_plugin(
        &pcall_dir,
        r#"
        id = "acme.pcall_spin"
        name = "Pcall Spin"
        version = "1.0.0"
        api_version = 1
        kinds = ["preview"]
        [preview]
        extensions = ["bin"]
        "#,
        r#"
        local M = {}
        function M.preview(ctx)
            local ok, err = pcall(function()
                while true do end
            end)
            return ui.simple_preview({ header_details = { tostring(ok), tostring(err) } })
        end
        return M
        "#,
    );

    let xpcall_dir = tmp.path().join("acme.xpcall_spin");
    write_plugin(
        &xpcall_dir,
        r#"
        id = "acme.xpcall_spin"
        name = "Xpcall Spin"
        version = "1.0.0"
        api_version = 1
        kinds = ["preview"]
        [preview]
        extensions = ["bin"]
        "#,
        r#"
        local M = {}
        function M.preview(ctx)
            local ok, err = xpcall(function()
                while true do end
            end, function(e)
                return "swallowed: " .. tostring(e)
            end)
            return ui.simple_preview({ header_details = { tostring(ok), tostring(err) } })
        end
        return M
        "#,
    );

    let mut mgr =
        PluginManager::new(Arc::new(NoopHostBridge)).with_open_budget(Duration::from_millis(40));
    mgr.load_plugin_dir(&pcall_dir, PluginSource::User, true, Default::default())
        .expect("load pcall_spin");
    mgr.load_plugin_dir(&xpcall_dir, PluginSource::User, true, Default::default())
        .expect("load xpcall_spin");

    let ctx = PreviewCtx {
        file: sample_file("a.bin", "application/octet-stream"),
        ..PreviewCtx::default()
    };
    let err1 = mgr
        .open_preview("acme.pcall_spin", &ctx, Arc::new(AtomicBool::new(false)))
        .expect_err("pcall must not trap timeout");
    assert!(
        matches!(err1, LuauError::InterruptTimeout { .. }),
        "expected InterruptTimeout, got {err1:?}"
    );

    let err2 = mgr
        .open_preview("acme.xpcall_spin", &ctx, Arc::new(AtomicBool::new(false)))
        .expect_err("xpcall must not trap timeout");
    assert!(
        matches!(err2, LuauError::InterruptTimeout { .. }),
        "expected InterruptTimeout, got {err2:?}"
    );

    let cancel_dir = tmp.path().join("acme.pcall_cancel");
    write_plugin(
        &cancel_dir,
        r#"
        id = "acme.pcall_cancel"
        name = "Pcall Cancel"
        version = "1.0.0"
        api_version = 1
        kinds = ["preview"]
        [preview]
        extensions = ["bin"]
        "#,
        r#"
        local M = {}
        function M.preview(ctx)
            local ok, err = pcall(function()
                local n = 0
                for i = 1, 100000000 do
                    n += i
                end
            end)
            return ui.simple_preview({ header_details = { tostring(ok), tostring(err) } })
        end
        return M
        "#,
    );
    let mut cancel_mgr =
        PluginManager::new(Arc::new(NoopHostBridge)).with_open_budget(Duration::from_secs(5));
    cancel_mgr
        .load_plugin_dir(&cancel_dir, PluginSource::User, true, Default::default())
        .expect("load pcall_cancel");

    let cancel = Arc::new(AtomicBool::new(false));
    let trigger = Arc::clone(&cancel);
    let handle = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(25));
        trigger.store(true, Ordering::Relaxed);
    });
    let err3 = cancel_mgr
        .open_preview("acme.pcall_cancel", &ctx, cancel)
        .expect_err("pcall must not trap cancellation");
    handle.join().expect("join");
    assert!(
        matches!(err3, LuauError::Cancelled { .. }),
        "expected Cancelled, got {err3:?}"
    );
    assert_eq!(
        cancel_mgr
            .descriptor("acme.pcall_cancel")
            .expect("desc")
            .health,
        PluginHealth::Active
    );
}

#[test]
fn reload_plugin_transitions_in_place_on_broken_manifest_and_recovers_renamed_id() {
    let tmp = tempfile::tempdir().expect("tempdir");
    // Directory name intentionally differs from manifest.id.
    let plugin_dir = tmp.path().join("custom-dir-name");
    let valid_manifest = r#"
        id = "acme.real"
        name = "Real"
        version = "1.0.0"
        api_version = 1
        kinds = ["preview"]
        [preview]
        extensions = ["demo"]
    "#;
    write_plugin(
        &plugin_dir,
        valid_manifest,
        "return { preview = function() return ui.simple_preview({ header_details = { 'ok' } }) end }",
    );

    let mut mgr = PluginManager::new(Arc::new(NoopHostBridge));
    let overrides = serde_json::Map::from_iter([("k".into(), serde_json::json!("v"))]);
    mgr.load_plugin_dir(&plugin_dir, PluginSource::User, true, overrides)
        .expect("load");
    mgr.set_override_builtin("acme.real", Some(true))
        .expect("set override");

    fs::write(plugin_dir.join("manifest.toml"), "id = [broken").expect("break manifest");
    let err = mgr
        .reload_plugin("acme.real")
        .expect_err("broken manifest reload must fail");
    assert!(matches!(err, LuauError::Manifest(_)));
    assert_eq!(
        mgr.descriptors().len(),
        1,
        "must not insert duplicate entry"
    );

    let desc = mgr
        .descriptor("acme.real")
        .expect("acme.real still tracked");
    assert!(matches!(desc.health, PluginHealth::Error { .. }));
    assert!(desc.enabled);
    assert!(desc.override_builtin);
    assert_eq!(desc.metrics.reloads, 1);
    assert_eq!(desc.metrics.errors, 1);
    assert_eq!(desc.settings.get("k"), Some(&serde_json::json!("v")));

    let ctx = PreviewCtx {
        file: sample_file("a.demo", "application/octet-stream"),
        ..PreviewCtx::default()
    };
    assert!(
        mgr.open_preview("acme.real", &ctx, Arc::new(AtomicBool::new(false)))
            .is_err(),
        "stale VM must be dropped when manifest reload fails"
    );

    fs::write(plugin_dir.join("manifest.toml"), valid_manifest).expect("restore manifest");
    mgr.reload_plugin("acme.real").expect("recover");
    let recovered = mgr.descriptor("acme.real").expect("recovered");
    assert_eq!(recovered.health, PluginHealth::Active);
    assert_eq!(recovered.metrics.reloads, 2);

    // A broken manifest registers under its directory name; a good reload must drop that key.
    let root = tmp.path().join("discover-root");
    let broken_dir = root.join("broken-dir");
    fs::create_dir_all(&broken_dir).expect("mkdir");
    fs::write(broken_dir.join("manifest.toml"), "id = \"bad id\"").expect("write broken");
    fs::write(
        broken_dir.join("init.luau"),
        "return { preview = function() return ui.simple_preview({ header_details = { 'fixed' } }) end }",
    )
    .expect("write script");

    let mut mgr2 = PluginManager::new(Arc::new(NoopHostBridge));
    let errs = mgr2.discover_dirs(
        &[(root, PluginSource::User)],
        &turned_on(&["acme.recovered"]),
    );
    assert_eq!(errs.len(), 1);
    assert!(mgr2.descriptor("broken-dir").is_some());

    fs::write(
        broken_dir.join("manifest.toml"),
        r#"
        id = "acme.recovered"
        name = "Recovered"
        version = "1.0.0"
        api_version = 1
        kinds = ["preview"]
        [preview]
        extensions = ["demo"]
        "#,
    )
    .expect("fix manifest");
    mgr2.reload_plugin("broken-dir").expect("reload recovered");
    assert!(mgr2.descriptor("broken-dir").is_none());
    let rec = mgr2
        .descriptor("acme.recovered")
        .expect("new id registered");
    assert_eq!(rec.health, PluginHealth::Active);
    assert_eq!(mgr2.descriptors().len(), 1);
}

#[cfg(unix)]
#[test]
fn symlink_escapes_blocked_for_entry_and_require() {
    use std::os::unix::fs::symlink;

    let tmp = tempfile::tempdir().expect("tempdir");
    let outside = tmp.path().join("outside.luau");
    fs::write(&outside, "return { leaked = true }").expect("write outside");

    let entry_esc_dir = tmp.path().join("acme.entry_esc");
    fs::create_dir_all(&entry_esc_dir).expect("mkdir");
    fs::write(
        entry_esc_dir.join("manifest.toml"),
        r#"
        id = "acme.entry_esc"
        name = "Entry Escape"
        version = "1.0.0"
        api_version = 1
        entry = "link.luau"
        kinds = ["preview"]
        [preview]
        extensions = ["txt"]
        "#,
    )
    .expect("write manifest");
    symlink(&outside, entry_esc_dir.join("link.luau")).expect("symlink entry");

    let mut mgr = PluginManager::new(Arc::new(NoopHostBridge));
    let err = mgr
        .load_plugin_dir(&entry_esc_dir, PluginSource::User, true, Default::default())
        .expect_err("entry symlink outside plugin dir must fail");
    assert!(
        err.to_string().contains("escapes plugin directory"),
        "unexpected error: {err}"
    );
    assert!(matches!(
        mgr.descriptor("acme.entry_esc").expect("desc").health,
        PluginHealth::Error { .. }
    ));

    let req_esc_dir = tmp.path().join("acme.req_esc");
    write_plugin(
        &req_esc_dir,
        r#"
        id = "acme.req_esc"
        name = "Require Escape"
        version = "1.0.0"
        api_version = 1
        kinds = ["preview"]
        [preview]
        extensions = ["txt"]
        "#,
        r#"
        local M = {}
        function M.preview(ctx)
            local ok, err = pcall(require, "./escape_link")
            assert(not ok, "symlink require must fail")
            return ui.simple_preview({ header_details = { tostring(err) } })
        end
        return M
        "#,
    );
    symlink(&outside, req_esc_dir.join("escape_link.luau")).expect("symlink require");

    mgr.load_plugin_dir(&req_esc_dir, PluginSource::User, true, Default::default())
        .expect("load req_esc");
    let ctx = PreviewCtx {
        file: sample_file("a.txt", "text/plain"),
        ..PreviewCtx::default()
    };
    let out = mgr
        .open_preview("acme.req_esc", &ctx, Arc::new(AtomicBool::new(false)))
        .expect("preview runs and asserts require denied");
    let PluginPreviewOutput::Simple(simple) = out else {
        panic!("expected Simple");
    };
    assert!(
        simple.header_details[0].contains("symlink escapes"),
        "got {:?}",
        simple.header_details
    );
}

const HOOKLESS_MANIFEST: &str = r#"
    id = "acme.probe"
    name = "Probe"
    version = "1.0.0"
    api_version = 1
    kinds = ["preview"]
    [preview]
    extensions = ["bin"]
"#;

#[test]
fn entry_and_required_chunks_load_as_source_never_as_bytecode() {
    // Version 1 is one the VM refuses outright, so a regression fails here instead of running
    // unverified bytecode in the test process.
    let bytecode = "\u{1}\u{0}\u{0}";
    let cases = [
        ("entry", bytecode, None),
        ("module", "return require('blob')", Some(bytecode)),
    ];
    for (case, entry, module) in cases {
        let tmp = tempfile::tempdir().expect("tempdir");
        let plugin_dir = tmp.path().join("acme.probe");
        write_plugin(&plugin_dir, HOOKLESS_MANIFEST, entry);
        if let Some(module) = module {
            fs::write(plugin_dir.join("blob.luau"), module).expect("write module");
        }

        let mut mgr = PluginManager::new(Arc::new(NoopHostBridge));
        let err = mgr
            .load_plugin_dir(&plugin_dir, PluginSource::User, true, Default::default())
            .expect_err("a binary chunk is not Luau source")
            .to_string();
        assert!(!err.contains("bytecode"), "{case}: {err}");
    }
}

#[test]
fn module_metatable_never_runs_during_a_hook_lookup() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let plugin_dir = tmp.path().join("acme.probe");
    write_plugin(
        &plugin_dir,
        HOOKLESS_MANIFEST,
        r#"
        return setmetatable({}, {
            __index = function(_, hook)
                error("metatable ran for " .. tostring(hook))
            end,
        })
        "#,
    );
    let mut mgr = PluginManager::new(Arc::new(NoopHostBridge));
    mgr.load_plugin_dir(&plugin_dir, PluginSource::User, true, Default::default())
        .expect("load");

    let ctx = PreviewCtx {
        file: sample_file("a.bin", "application/octet-stream"),
        ..PreviewCtx::default()
    };
    let opened = mgr.open_preview("acme.probe", &ctx, Arc::new(AtomicBool::new(false)));

    assert!(
        matches!(opened, Ok(PluginPreviewOutput::Fallback)),
        "a module with no hooks previews nothing: {opened:?}"
    );
}

#[test]
fn unsupported_api_version_isolates_plugin_and_luau_exposes_api_version() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let root = tmp.path().join("plugins");

    write_plugin(
        &root.join("acme.future"),
        r#"
        id = "acme.future"
        name = "Future Plugin"
        version = "1.0.0"
        api_version = 99
        kinds = ["preview"]
        [preview]
        extensions = ["txt"]
        "#,
        "return { preview = function() return ui.simple_preview({}) end }",
    );

    write_plugin(
        &root.join("acme.current"),
        r#"
        id = "acme.current"
        name = "Current Plugin"
        version = "1.0.0"
        api_version = 1
        kinds = ["preview"]
        [preview]
        extensions = ["txt"]
        "#,
        r#"
        local M = {}
        function M.preview(ctx)
            assert(type(strata.api_version) == "number", "api_version must be a number")
            assert(strata.api_version == 3, "expected strata.api_version == 3")
            return ui.simple_preview({
                header_details = { "api=" .. tostring(strata.api_version) },
            })
        end
        return M
        "#,
    );

    let mut mgr = PluginManager::new(Arc::new(NoopHostBridge));
    let errs = mgr.discover_dirs(
        &[(root, PluginSource::User)],
        &turned_on(&["acme.current", "acme.future"]),
    );
    assert_eq!(
        errs.len(),
        1,
        "only unsupported api_version plugin should error"
    );

    let future_desc = mgr
        .descriptor("acme.future")
        .expect("future plugin recorded in error state");
    let PluginHealth::Error { message, .. } = future_desc.health else {
        panic!("expected Error health for unsupported api_version");
    };
    assert!(
        message.contains("api_version") && message.contains("99"),
        "expected api_version error message, got: {message}"
    );

    let current_desc = mgr
        .descriptor("acme.current")
        .expect("valid sibling plugin loaded");
    assert_eq!(current_desc.health, PluginHealth::Active);
    assert_eq!(current_desc.manifest.api_version, 1);

    let ctx = PreviewCtx {
        file: sample_file("note.txt", "text/plain"),
        ..PreviewCtx::default()
    };
    let out = mgr
        .open_preview("acme.current", &ctx, Arc::new(AtomicBool::new(false)))
        .expect("current plugin preview");
    let PluginPreviewOutput::Simple(simple) = out else {
        panic!("expected Simple preview");
    };
    assert_eq!(simple.header_details, vec!["api=3"]);
}

#[test]
fn manifests_only_lists_plugins_without_running_their_code() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let root = tmp.path().join("plugins");
    write_plugin(
        &root.join("acme.boom"),
        r#"
        id = "acme.boom"
        name = "Boom"
        version = "1.0.0"
        api_version = 1
        kinds = ["preview"]
        [preview]
        extensions = ["boom"]
        "#,
        r#"error("boom")"#,
    );
    let roots = [(root, PluginSource::User)];
    let file = sample_file("a.boom", "application/octet-stream");

    let mut listed = PluginManager::new(Arc::new(NoopHostBridge)).with_manifests_only(true);
    assert!(
        listed
            .discover_dirs(&roots, &turned_on(&["acme.boom"]))
            .is_empty()
    );
    listed
        .reload_plugin("acme.boom")
        .expect("a reload reads the manifest again");
    listed.set_enabled("acme.boom", false).expect("switch off");
    listed.set_enabled("acme.boom", true).expect("switch on");
    let desc = listed.descriptor("acme.boom").expect("listed");
    assert!(desc.enabled);
    assert_eq!(desc.health, PluginHealth::Disabled);
    assert_eq!(desc.metrics.errors, 0, "the entry script never ran");
    assert!(listed.matching_plugins(&file).is_empty());
    assert!(
        !listed
            .can_preview("acme.boom", &file)
            .expect("no hook runs")
    );

    let mut loaded = PluginManager::new(Arc::new(NoopHostBridge));
    assert_eq!(
        loaded
            .discover_dirs(&roots, &turned_on(&["acme.boom"]))
            .len(),
        1
    );
    let desc = loaded.descriptor("acme.boom").expect("listed");
    assert!(
        matches!(&desc.health, PluginHealth::Error { message, .. } if message.contains("boom")),
        "the same folder fails once its entry script runs: {:?}",
        desc.health
    );
}

#[test]
fn a_user_plugin_runs_only_once_turned_on_and_only_with_what_was_allowed() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let root = tmp.path().join("plugins");
    let dir = root.join("acme.tool");
    let manifest = |programs: &str| {
        format!(
            r#"
            id = "acme.tool"
            name = "Tool"
            version = "1.0.0"
            api_version = 1
            kinds = ["preview"]
            capabilities = ["process"]
            [preview]
            extensions = ["demo"]
            [process]
            allowed_programs = [{programs}]
            "#
        )
    };
    write_plugin(
        &dir,
        &manifest(r#""jq""#),
        "return { preview = function() return ui.simple_preview({}) end }",
    );
    let roots = [(root, PluginSource::User)];
    let allowed = |granted: &[&str]| {
        let stored = PluginLoadOptions {
            enabled: Some(true),
            granted: Some(granted.iter().map(|entry| (*entry).to_owned()).collect()),
            ..PluginLoadOptions::default()
        };
        BTreeMap::from([("acme.tool".to_owned(), stored)])
    };
    let discovered = |options: &BTreeMap<String, PluginLoadOptions>| {
        let mut manager = PluginManager::new(Arc::new(NoopHostBridge));
        assert!(manager.discover_dirs(&roots, options).is_empty());
        manager
    };
    let health = |manager: &PluginManager| manager.descriptor("acme.tool").expect("listed").health;

    assert_eq!(
        health(&discovered(&BTreeMap::new())),
        PluginHealth::Disabled,
        "found, never turned on"
    );
    assert_eq!(
        health(&discovered(&allowed(&["run", "process"]))),
        PluginHealth::Disabled,
        "turned on without the program it now names"
    );
    assert_eq!(
        health(&discovered(&allowed(&["process", "process:jq"]))),
        PluginHealth::Disabled,
        "a switch that was turned on for a bundled plugin of this id recorded no consent to run"
    );

    let mut manager = discovered(&allowed(&["run", "process", "process:jq"]));
    assert_eq!(health(&manager), PluginHealth::Active);

    fs::write(dir.join("manifest.toml"), manifest(r#""jq", "curl""#)).expect("grow manifest");
    manager.reload_plugin("acme.tool").expect("reload");
    assert_eq!(
        health(&manager),
        PluginHealth::Disabled,
        "a reloaded manifest that asks for more waits for the user"
    );

    let shown = ["run", "process", "process:jq", "process:curl"];
    manager
        .set_enabled_with_consent(
            "acme.tool",
            true,
            shown.iter().map(|entry| (*entry).to_owned()).collect(),
        )
        .expect("turn on again");
    assert_eq!(health(&manager), PluginHealth::Active);

    fs::write(dir.join("manifest.toml"), "id = [broken").expect("break manifest");
    let mut manager = PluginManager::new(Arc::new(NoopHostBridge));
    assert_eq!(manager.discover_dirs(&roots, &BTreeMap::new()).len(), 1);
    fs::write(dir.join("manifest.toml"), manifest(r#""jq""#)).expect("repair manifest");
    manager.reload_plugin("acme.tool").expect("reload repaired");
    assert_eq!(
        health(&manager),
        PluginHealth::Disabled,
        "a repaired manifest waits to be turned on like any other"
    );
}
