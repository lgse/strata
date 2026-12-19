// SPDX-License-Identifier: MIT

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use strata_plugin_ir::{
    PluginHealth, PluginKind, PluginSource, SidebarActionCtx, SidebarActionKind, SidebarRefreshCtx,
    SidebarRefreshTrigger,
};

use crate::error::{HostError, HostResult, LuauError};
use crate::host_bridge::{NoopHostBridge, PluginHostBridge, UnixHttpGetRequest, UnixHttpResponse};
use crate::json_decode::{MAX_JSON_DEPTH, MAX_JSON_INPUT_BYTES, MAX_JSON_VALUES};

use super::PluginManager;

fn write_plugin(dir: &Path, manifest: &str, script: &str) {
    fs::create_dir_all(dir).expect("mkdir plugin");
    fs::write(dir.join("manifest.toml"), manifest).expect("write manifest");
    fs::write(dir.join("init.luau"), script).expect("write script");
}

struct SidebarMockHost {
    requests: Mutex<Vec<UnixHttpGetRequest>>,
    response_body: Mutex<String>,
    sleep_duration: Mutex<Duration>,
    cancel_next: AtomicBool,
}

impl Default for SidebarMockHost {
    fn default() -> Self {
        Self {
            requests: Mutex::new(Vec::new()),
            response_body: Mutex::new(r#"{"peers":[{"id":"p1","name":"box-1"}]}"#.to_owned()),
            sleep_duration: Mutex::new(Duration::ZERO),
            cancel_next: AtomicBool::new(false),
        }
    }
}

impl PluginHostBridge for SidebarMockHost {
    fn unix_http_get(
        &self,
        _plugin_id: &str,
        request: UnixHttpGetRequest,
    ) -> HostResult<UnixHttpResponse> {
        self.requests.lock().expect("lock").push(request);
        let delay = *self.sleep_duration.lock().expect("lock");
        if !delay.is_zero() {
            thread::sleep(delay);
        }
        if self.cancel_next.load(Ordering::Relaxed) {
            return Err(HostError::Cancelled);
        }
        Ok(UnixHttpResponse {
            status: 200,
            body: self.response_body.lock().expect("lock").clone(),
            truncated: false,
        })
    }
}

#[test]
fn sidebar_items_and_action_hooks_update_metrics_and_use_unix_http_and_json() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let host = Arc::new(SidebarMockHost::default());

    write_plugin(
        &tmp.path().join("acme.peers"),
        r#"
        id = "acme.peers"
        name = "Peers"
        version = "1.0.0"
        api_version = 3
        kinds = ["sidebar"]
        capabilities = ["unix_http", "clipboard"]

        [sidebar]
        priority = 20
        refresh_interval_ms = 30000

        [[sidebar.sections]]
        id = "peers"
        title = "PEERS"

        [unix_http]
        allowed_sockets = ["/run/demo/daemon.sock"]
        allowed_paths = ["/v0/status"]

        [defaults]
        user = "alice"
        "#,
        r#"
        local M = {}

        function M.sidebar_items(ctx)
            local resp = strata.unix_http.get({
                socket = "/run/demo/daemon.sock",
                path = "/v0/status",
                host = "local-daemon.sock",
            })
            local data = strata.json.decode(resp.body)
            local user = strata.config.get("user")
            local items = {}
            for i, peer in ipairs(data.peers) do
                items[i] = {
                    id = peer.id,
                    label = peer.name .. " (" .. ctx.trigger .. ")",
                    uri = "sftp://" .. user .. "@" .. peer.name .. ".ts.net/",
                    actions = {
                        { id = "copy", label = "Copy", kind = "copy_text", text = peer.name },
                        { id = "ping", label = "Ping", kind = "callback" },
                    },
                }
            end
            return {
                sections = {
                    { id = "peers", items = items },
                },
            }
        end

        function M.on_sidebar_action(ctx)
            return {
                refresh = true,
                copy_text = ctx.section_id .. ":" .. ctx.item_id .. ":" .. ctx.action_id,
                open_uri = "sftp://box-1.ts.net/",
            }
        end

        return M
        "#,
    );

    let mut mgr = PluginManager::new(host.clone());
    mgr.load_plugin_dir(
        &tmp.path().join("acme.peers"),
        PluginSource::User,
        true,
        serde_json::Map::new(),
    )
    .expect("load sidebar plugin");

    let snap = mgr
        .sidebar_items(
            "acme.peers",
            &SidebarRefreshCtx {
                trigger: SidebarRefreshTrigger::Manual,
            },
            Arc::new(AtomicBool::new(false)),
        )
        .expect("sidebar_items")
        .expect("some snapshot");

    assert_eq!(snap.sections.len(), 1);
    let item = &snap.sections[0].items[0];
    assert_eq!(item.id, "p1");
    assert_eq!(item.label, "box-1 (manual)");
    assert_eq!(item.uri.as_deref(), Some("sftp://alice@box-1.ts.net/"));
    assert_eq!(item.actions.len(), 2);
    assert_eq!(
        item.actions[0].kind,
        SidebarActionKind::CopyText {
            text: "box-1".into()
        }
    );

    let reqs = host.requests.lock().expect("lock");
    assert_eq!(reqs.len(), 1);
    assert_eq!(reqs[0].socket, "/run/demo/daemon.sock");
    assert_eq!(reqs[0].path, "/v0/status");
    assert_eq!(reqs[0].host.as_deref(), Some("local-daemon.sock"));
    assert_eq!(reqs[0].timeout_ms, Some(2_000));
    drop(reqs);

    let action_res = mgr
        .on_sidebar_action(
            "acme.peers",
            &SidebarActionCtx {
                section_id: "peers".into(),
                item_id: "p1".into(),
                action_id: "ping".into(),
            },
            Arc::new(AtomicBool::new(false)),
        )
        .expect("on_sidebar_action")
        .expect("some action result");
    assert!(action_res.refresh);
    assert_eq!(action_res.copy_text.as_deref(), Some("peers:p1:ping"));
    assert_eq!(action_res.open_uri.as_deref(), Some("sftp://box-1.ts.net/"));

    let desc = mgr.descriptor("acme.peers").expect("descriptor");
    assert_eq!(desc.health, PluginHealth::Active);
    assert_eq!(desc.metrics.sidebar_refreshes, 1);
    assert_eq!(desc.metrics.actions, 1);
    assert_eq!(desc.metrics.errors, 0);
}

#[test]
fn unix_http_enforces_capability_host_validation_call_limit_and_wall_clock_clamping() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let host = Arc::new(SidebarMockHost::default());

    // Plugin without unix_http capability must be denied.
    write_plugin(
        &tmp.path().join("acme.nocap"),
        r#"
        id = "acme.nocap"
        name = "NoCap"
        version = "1.0.0"
        api_version = 3
        kinds = ["sidebar"]

        [sidebar]
        [[sidebar.sections]]
        id = "sec"
        title = "SEC"
        "#,
        r#"
        local M = {}
        function M.sidebar_items(_)
            local ok, err = pcall(strata.unix_http.get, {
                socket = "/run/demo/daemon.sock",
                path = "/v0/status",
            })
            assert(not ok, "expected capability denial")
            assert(string.find(tostring(err), "unix_http", 1, true), "expected cap name in err")
            return { sections = { { id = "sec", items = {} } } }
        end
        return M
        "#,
    );

    // Plugin testing invalid host, timeout clamping, wall-clock clamping, and 4-call cap.
    write_plugin(
        &tmp.path().join("acme.limits"),
        r#"
        id = "acme.limits"
        name = "Limits"
        version = "1.0.0"
        api_version = 3
        kinds = ["sidebar"]
        capabilities = ["unix_http"]

        [sidebar]
        [[sidebar.sections]]
        id = "sec"
        title = "SEC"

        [unix_http]
        allowed_sockets = ["/run/demo/daemon.sock"]
        allowed_paths = ["/v0/status"]
        "#,
        r#"
        local M = {}
        function M.sidebar_items(_)
            local bad_ok = pcall(strata.unix_http.get, {
                socket = "/run/demo/daemon.sock",
                path = "/v0/status",
                host = "evil\r\nX-Injected: 1",
            })
            assert(not bad_ok, "invalid host must fail before bridge")

            -- Call 1..4 should succeed; timeouts are clamped to 100..=5000 and wall clock.
            strata.unix_http.get({ socket = "/run/demo/daemon.sock", path = "/v0/status", timeout_ms = 5 })
            strata.unix_http.get({ socket = "/run/demo/daemon.sock", path = "/v0/status", timeout_ms = 99999 })
            strata.unix_http.get({ socket = "/run/demo/daemon.sock", path = "/v0/status" })
            strata.unix_http.get({ socket = "/run/demo/daemon.sock", path = "/v0/status", timeout_ms = 5000 })

            local fifth_ok, fifth_err = pcall(strata.unix_http.get, {
                socket = "/run/demo/daemon.sock",
                path = "/v0/status",
            })
            assert(not fifth_ok, "5th call must be rejected by per-hook limiter")
            assert(string.find(tostring(fifth_err), "exceeded maximum unix_http calls", 1, true))
            return { sections = { { id = "sec", items = {} } } }
        end
        return M
        "#,
    );

    let mut mgr =
        PluginManager::new(host.clone()).with_sidebar_wall_clock_budget(Duration::from_millis(750));
    mgr.load_plugin_dir(
        &tmp.path().join("acme.nocap"),
        PluginSource::User,
        true,
        serde_json::Map::new(),
    )
    .expect("load nocap");
    mgr.load_plugin_dir(
        &tmp.path().join("acme.limits"),
        PluginSource::User,
        true,
        serde_json::Map::new(),
    )
    .expect("load limits");

    mgr.sidebar_items(
        "acme.nocap",
        &SidebarRefreshCtx::default(),
        Arc::new(AtomicBool::new(false)),
    )
    .expect("nocap handled denial cleanly");
    assert!(host.requests.lock().expect("lock").is_empty());

    mgr.sidebar_items(
        "acme.limits",
        &SidebarRefreshCtx::default(),
        Arc::new(AtomicBool::new(false)),
    )
    .expect("limits test passed");

    let reqs = host.requests.lock().expect("lock");
    assert_eq!(reqs.len(), 4);
    assert_eq!(reqs[0].timeout_ms, Some(100));
    let clamped = reqs[1].timeout_ms.expect("clamped timeout_ms");
    // Remaining wall clock is <= 750ms, so 99999ms (clamped to 5000ms) is further clamped to <= 750ms.
    assert!(
        (1..=750).contains(&clamped),
        "expected timeout clamped to wall clock <= 750ms, got {clamped}"
    );
    drop(reqs);

    // Per-hook limiter resets cleanly on the next invocation.
    mgr.sidebar_items(
        "acme.limits",
        &SidebarRefreshCtx::default(),
        Arc::new(AtomicBool::new(false)),
    )
    .expect("second invocation resets limiter");
    assert_eq!(host.requests.lock().expect("lock").len(), 8);
}

#[test]
fn unix_http_pauses_cpu_budget_and_propagates_cancellation_out_of_pcall() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let host = Arc::new(SidebarMockHost::default());
    *host.sleep_duration.lock().expect("lock") = Duration::from_millis(60);

    write_plugin(
        &tmp.path().join("acme.slow"),
        r#"
        id = "acme.slow"
        name = "Slow"
        version = "1.0.0"
        api_version = 3
        kinds = ["sidebar"]
        capabilities = ["unix_http"]

        [sidebar]
        [[sidebar.sections]]
        id = "sec"
        title = "SEC"

        [unix_http]
        allowed_sockets = ["/run/demo/daemon.sock"]
        allowed_paths = ["/v0/status"]
        "#,
        r#"
        local M = {}
        function M.sidebar_items(_)
            local ok, resp = pcall(strata.unix_http.get, {
                socket = "/run/demo/daemon.sock",
                path = "/v0/status",
            })
            if not ok then
                return { sections = { { id = "sec", error_text = tostring(resp) } } }
            end
            return { sections = { { id = "sec", items = { { id = "ok", label = "Done" } } } } }
        end
        return M
        "#,
    );

    // CPU budget (25ms) < host sleep (60ms) < wall-clock budget (1000ms): must succeed because CPU pauses during I/O.
    let mut mgr = PluginManager::new(host.clone())
        .with_sidebar_budget(Duration::from_millis(25))
        .with_sidebar_wall_clock_budget(Duration::from_millis(1_000));
    mgr.load_plugin_dir(
        &tmp.path().join("acme.slow"),
        PluginSource::User,
        true,
        serde_json::Map::new(),
    )
    .expect("load slow");

    let snap = mgr
        .sidebar_items(
            "acme.slow",
            &SidebarRefreshCtx::default(),
            Arc::new(AtomicBool::new(false)),
        )
        .expect("CPU pause allows slow I/O")
        .expect("snapshot");
    assert_eq!(snap.sections[0].items[0].id, "ok");

    // HostError::Cancelled must escape pcall and leave plugin health Active.
    *host.sleep_duration.lock().expect("lock") = Duration::ZERO;
    host.cancel_next.store(true, Ordering::Relaxed);
    let err = mgr
        .sidebar_items(
            "acme.slow",
            &SidebarRefreshCtx::default(),
            Arc::new(AtomicBool::new(false)),
        )
        .expect_err("cancelled must not be swallowed by pcall");
    assert!(matches!(err, LuauError::Cancelled { .. }), "got: {err}");
    let desc = mgr.descriptor("acme.slow").expect("descriptor");
    assert_eq!(desc.health, PluginHealth::Active);
    assert_eq!(desc.metrics.errors, 0);
}

#[test]
fn streaming_json_decode_handles_semantics_and_enforces_size_depth_and_value_limits() {
    let tmp = tempfile::tempdir().expect("tempdir");

    write_plugin(
        &tmp.path().join("acme.json"),
        r#"
        id = "acme.json"
        name = "Json"
        version = "1.0.0"
        api_version = 3
        kinds = ["sidebar"]

        [sidebar]
        [[sidebar.sections]]
        id = "sec"
        title = "SEC"
        "#,
        &format!(
            r#"
        local M = {{}}
        function M.sidebar_items(_)
            -- Basic types, Unicode, 1-indexed sparse array with null, duplicate keys last-wins
            local obj = strata.json.decode('{{"n":42,"big":9007199254740991,"f":1.5,"b":true,"nil_v":null,"u":"\\u00e9t\\u00e9","arr":[10,null,30],"dup":1,"dup":2,"drop":1,"drop":null}}')
            assert(obj.n == 42)
            assert(obj.big == 9007199254740991)
            assert(obj.f == 1.5)
            assert(obj.b == true)
            assert(obj.nil_v == nil)
            assert(obj.u == "été")
            assert(obj.arr[1] == 10 and obj.arr[2] == nil and obj.arr[3] == 30)
            assert(obj.dup == 2)
            assert(obj.drop == nil)

            -- Top-level null -> nil
            assert(strata.json.decode("null") == nil)

            -- Invalid JSON & trailing garbage
            assert(not pcall(strata.json.decode, "{{invalid"))
            assert(not pcall(strata.json.decode, "{{}} trailing"))

            -- Depth boundary: MAX_JSON_DEPTH containers allowed, MAX_JSON_DEPTH + 1 rejected
            local ok_depth = string.rep("[", {MAX_JSON_DEPTH}) .. "1" .. string.rep("]", {MAX_JSON_DEPTH})
            local d_ok = pcall(strata.json.decode, ok_depth)
            assert(d_ok, "expected depth {MAX_JSON_DEPTH} to succeed")

            local bad_depth = string.rep("[", {MAX_JSON_DEPTH} + 1) .. "1" .. string.rep("]", {MAX_JSON_DEPTH} + 1)
            local d_bad, d_err = pcall(strata.json.decode, bad_depth)
            assert(not d_bad, "expected depth > {MAX_JSON_DEPTH} to fail")
            assert(string.find(tostring(d_err), "depth", 1, true))

            -- Input byte limit (> 4 MiB)
            local huge = '"' .. string.rep("a", {MAX_JSON_INPUT_BYTES}) .. '"'
            local s_ok, s_err = pcall(strata.json.decode, huge)
            assert(not s_ok, "expected >4MiB JSON to fail")
            assert(string.find(tostring(s_err), "maximum size", 1, true))

            -- Value count limit (> MAX_JSON_VALUES)
            local many = "[" .. string.rep("1,", {MAX_JSON_VALUES}) .. "1]"
            local v_ok, v_err = pcall(strata.json.decode, many)
            assert(not v_ok, "expected >MAX_JSON_VALUES to fail")
            assert(string.find(tostring(v_err), "value count", 1, true))

            return {{ sections = {{ {{ id = "sec", items = {{ {{ id = "ok", label = "JSON OK" }} }} }} }} }}
        end
        return M
        "#
        ),
    );

    let mut mgr = PluginManager::new(Arc::new(NoopHostBridge));
    mgr.load_plugin_dir(
        &tmp.path().join("acme.json"),
        PluginSource::User,
        true,
        serde_json::Map::new(),
    )
    .expect("load json plugin");

    let snap = mgr
        .sidebar_items(
            "acme.json",
            &SidebarRefreshCtx::default(),
            Arc::new(AtomicBool::new(false)),
        )
        .expect("json decode tests passed")
        .expect("snapshot");
    assert_eq!(snap.sections[0].items[0].label, "JSON OK");
}

#[test]
fn streaming_json_decode_honors_interrupt_budget_without_pausing() {
    let tmp = tempfile::tempdir().expect("tempdir");

    write_plugin(
        &tmp.path().join("acme.json_budget"),
        r#"
        id = "acme.json_budget"
        name = "JsonBudget"
        version = "1.0.0"
        api_version = 3
        kinds = ["sidebar"]

        [sidebar]
        [[sidebar.sections]]
        id = "sec"
        title = "SEC"
        "#,
        r#"
        local payload = "[" .. string.rep("1,", 50000) .. "1]"
        local M = {}
        function M.sidebar_items(_)
            local ok, res = pcall(strata.json.decode, payload)
            return { sections = { { id = "sec", error_text = tostring(ok) .. tostring(res) } } }
        end
        return M
        "#,
    );

    let mut mgr =
        PluginManager::new(Arc::new(NoopHostBridge)).with_sidebar_budget(Duration::from_nanos(1));
    mgr.load_plugin_dir(
        &tmp.path().join("acme.json_budget"),
        PluginSource::User,
        true,
        serde_json::Map::new(),
    )
    .expect("load json_budget plugin");

    let err = mgr
        .sidebar_items(
            "acme.json_budget",
            &SidebarRefreshCtx::default(),
            Arc::new(AtomicBool::new(false)),
        )
        .expect_err("tiny CPU budget must abort streaming json.decode even inside pcall");
    assert!(
        matches!(err, LuauError::InterruptTimeout { .. }),
        "expected InterruptTimeout, got: {err}"
    );
}

#[test]
fn discovery_for_sidebar_kind_skips_invalid_manifests_without_duplication() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let root = tmp.path().join("plugins");

    write_plugin(
        &root.join("acme.preview"),
        r#"
        id = "acme.preview"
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
        &root.join("acme.sidebar"),
        r#"
        id = "acme.sidebar"
        name = "Sidebar"
        version = "1.0.0"
        api_version = 3
        kinds = ["sidebar"]
        [sidebar]
        [[sidebar.sections]]
        id = "main"
        title = "MAIN"
        "#,
        "return { sidebar_items = function() return nil end }",
    );
    write_plugin(&root.join("acme.broken"), "id = [broken", "return {}");

    let roots = vec![(root, PluginSource::User)];

    let mut sidebar_mgr = PluginManager::new(Arc::new(NoopHostBridge));
    let sidebar_errs =
        sidebar_mgr.discover_dirs_for_kind(Some(PluginKind::Sidebar), &roots, &BTreeMap::new());
    assert!(
        sidebar_errs.is_empty(),
        "sidebar worker must not duplicate invalid manifest errors"
    );
    let sidebar_ids: Vec<String> = sidebar_mgr
        .descriptors()
        .into_iter()
        .map(|d| d.manifest.id)
        .collect();
    assert_eq!(sidebar_ids, vec!["acme.sidebar"]);

    let mut preview_mgr = PluginManager::new(Arc::new(NoopHostBridge));
    let preview_errs =
        preview_mgr.discover_dirs_for_kind(Some(PluginKind::Preview), &roots, &BTreeMap::new());
    assert_eq!(
        preview_errs.len(),
        1,
        "preview worker still owns invalid manifest reporting"
    );
}
