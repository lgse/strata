// SPDX-License-Identifier: MIT

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use strata_plugin_ir::{PluginHealth, PluginKind, PluginSource};

use crate::error::{HostResult, LuauError};
use crate::host_bridge::{NoopHostBridge, PluginHostBridge, UnixHttpGetRequest, UnixHttpResponse};

use super::PluginManager;

fn write_plugin(dir: &Path, manifest: &str, script: &str) {
    fs::create_dir_all(dir).expect("mkdir plugin");
    fs::write(dir.join("manifest.toml"), manifest).expect("write manifest");
    fs::write(dir.join("init.luau"), script).expect("write script");
}

struct SearchMockHost {
    requests: Mutex<Vec<UnixHttpGetRequest>>,
    response_body: Mutex<String>,
    sleep_duration: Mutex<Duration>,
}

impl Default for SearchMockHost {
    fn default() -> Self {
        Self {
            requests: Mutex::new(Vec::new()),
            response_body: Mutex::new(
                r#"{"results":[{"name":"notes.md","location":"line 3","snippet":"hello"},{"name":"docs","dir":true}]}"#
                    .to_owned(),
            ),
            sleep_duration: Mutex::new(Duration::ZERO),
        }
    }
}

impl PluginHostBridge for SearchMockHost {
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
        Ok(UnixHttpResponse {
            status: 200,
            body: self.response_body.lock().expect("lock").clone(),
            truncated: false,
        })
    }
}

#[test]
fn search_hook_returns_results_updates_metrics_and_uses_unix_http_and_json() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let host = Arc::new(SearchMockHost::default());

    write_plugin(
        &tmp.path().join("acme.search"),
        r#"
        id = "acme.search"
        name = "Search"
        version = "1.0.0"
        api_version = 4
        kinds = ["search"]
        capabilities = ["unix_http"]

        [search]
        label = "Test"

        [unix_http]
        allowed_sockets = ["/run/demo/daemon.sock"]
        allowed_paths = ["/v0/search"]

        [defaults]
        root = "/home/alice"
        "#,
        r#"
        local M = {}

        function M.search(query)
            local resp = strata.unix_http.get({
                socket = "/run/demo/daemon.sock",
                path = "/v0/search",
                query = { q = query, limit = "20" },
                host = "local-daemon.sock",
            })
            local data = strata.json.decode(resp.body)
            local root = strata.config.get("root")
            local results = {}
            for i, rec in ipairs(data.results) do
                results[i] = {
                    path = root .. "/" .. rec.name,
                    location = rec.location,
                    snippet = rec.snippet and (rec.snippet .. " (" .. query .. ")") or nil,
                    is_directory = rec.dir,
                }
            end
            return { results = results }
        end

        return M
        "#,
    );

    let mut mgr = PluginManager::new(host.clone());
    mgr.load_plugin_dir(
        &tmp.path().join("acme.search"),
        PluginSource::User,
        true,
        serde_json::Map::new(),
    )
    .expect("load search plugin");

    let resp = mgr
        .search("acme.search", "needle", Arc::new(AtomicBool::new(false)))
        .expect("search")
        .expect("some response");

    assert_eq!(resp.results.len(), 2);
    let first = &resp.results[0];
    assert_eq!(first.path, "/home/alice/notes.md");
    assert_eq!(first.location.as_deref(), Some("line 3"));
    assert_eq!(first.snippet.as_deref(), Some("hello (needle)"));
    assert!(!first.is_directory);
    let second = &resp.results[1];
    assert_eq!(second.path, "/home/alice/docs");
    assert_eq!(second.location, None);
    assert_eq!(second.snippet, None);
    assert!(second.is_directory);

    let reqs = host.requests.lock().expect("lock");
    assert_eq!(reqs.len(), 1);
    assert_eq!(reqs[0].socket, "/run/demo/daemon.sock");
    assert_eq!(reqs[0].path, "/v0/search");
    assert_eq!(
        reqs[0].query,
        BTreeMap::from([
            ("limit".to_owned(), "20".to_owned()),
            ("q".to_owned(), "needle".to_owned()),
        ])
    );
    assert_eq!(reqs[0].host.as_deref(), Some("local-daemon.sock"));
    assert_eq!(reqs[0].timeout_ms, Some(2_000));
    drop(reqs);

    let desc = mgr.descriptor("acme.search").expect("descriptor");
    assert_eq!(desc.health, PluginHealth::Active);
    assert_eq!(desc.metrics.search_queries, 1);
    assert_eq!(desc.metrics.errors, 0);
}

#[test]
fn search_fails_without_hook_and_returns_none_for_non_search_kind() {
    let tmp = tempfile::tempdir().expect("tempdir");

    write_plugin(
        &tmp.path().join("acme.nohook"),
        r#"
        id = "acme.nohook"
        name = "NoHook"
        version = "1.0.0"
        api_version = 4
        kinds = ["search"]

        [search]
        label = "Test"
        "#,
        "local M = {} return M",
    );

    write_plugin(
        &tmp.path().join("acme.sidebar"),
        r#"
        id = "acme.sidebar"
        name = "Sidebar"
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
        function M.search(_)
            return { results = { { path = "/wrong" } } }
        end
        return M
        "#,
    );

    let mut mgr = PluginManager::new(Arc::new(NoopHostBridge));
    for id in ["acme.nohook", "acme.sidebar"] {
        mgr.load_plugin_dir(
            &tmp.path().join(id),
            PluginSource::User,
            true,
            serde_json::Map::new(),
        )
        .expect("load plugin");
    }

    let missing = mgr
        .search("acme.nohook", "query", Arc::new(AtomicBool::new(false)))
        .expect_err("a search plugin without M.search must fail");
    assert!(
        missing.to_string().contains("defines no M.search"),
        "unexpected error: {missing}"
    );
    let metrics = mgr.descriptor("acme.nohook").expect("descriptor").metrics;
    assert_eq!((metrics.search_queries, metrics.errors), (0, 1));

    let wrong_kind = mgr
        .search("acme.sidebar", "query", Arc::new(AtomicBool::new(false)))
        .expect("non-search plugin is not an error");
    assert!(wrong_kind.is_none());
    assert_eq!(
        mgr.descriptor("acme.sidebar")
            .expect("descriptor")
            .metrics
            .search_queries,
        0
    );
}

#[test]
fn search_enforces_unix_http_capability_allowlist_and_per_hook_limits() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let host = Arc::new(SearchMockHost::default());

    write_plugin(
        &tmp.path().join("acme.nocap"),
        r#"
        id = "acme.nocap"
        name = "NoCap"
        version = "1.0.0"
        api_version = 4
        kinds = ["search"]

        [search]
        label = "NoCap"
        "#,
        r#"
        local M = {}
        function M.search(_)
            local ok, err = pcall(strata.unix_http.get, {
                socket = "/run/demo/daemon.sock",
                path = "/v0/status",
            })
            assert(not ok, "expected capability denial")
            assert(string.find(tostring(err), "unix_http", 1, true), "expected cap name in err")
            return { results = { { path = "/ok" } } }
        end
        return M
        "#,
    );

    write_plugin(
        &tmp.path().join("acme.limits"),
        r#"
        id = "acme.limits"
        name = "Limits"
        version = "1.0.0"
        api_version = 4
        kinds = ["search"]
        capabilities = ["unix_http"]

        [search]
        label = "Limits"

        [unix_http]
        allowed_sockets = ["/run/demo/daemon.sock"]
        allowed_paths = ["/v0/status"]
        "#,
        r#"
        local M = {}
        function M.search(_)
            local bad_ok = pcall(strata.unix_http.get, {
                socket = "/run/demo/daemon.sock",
                path = "/v0/status",
                host = "evil\r\nX-Injected: 1",
            })
            assert(not bad_ok, "invalid host must fail before bridge")
            for _, bad_query in ipairs({ "q=x", { q = 5 }, { "positional" }, { q = "a\nb" } }) do
                local ok, err = pcall(strata.unix_http.get, {
                    socket = "/run/demo/daemon.sock",
                    path = "/v0/status",
                    query = bad_query,
                })
                assert(not ok, "invalid query must fail before bridge")
                assert(string.find(tostring(err), "query", 1, true), tostring(err))
            end

            for _ = 1, 4 do
                strata.unix_http.get({ socket = "/run/demo/daemon.sock", path = "/v0/status" })
            end
            local fifth_ok, fifth_err = pcall(strata.unix_http.get, {
                socket = "/run/demo/daemon.sock",
                path = "/v0/status",
            })
            assert(not fifth_ok, "5th call must be rejected by per-hook limiter")
            assert(string.find(tostring(fifth_err), "exceeded maximum unix_http calls", 1, true))
            return { results = { { path = "/v0/status" } } }
        end
        return M
        "#,
    );

    let mut mgr =
        PluginManager::new(host.clone()).with_search_wall_clock_budget(Duration::from_millis(750));
    for id in ["acme.nocap", "acme.limits"] {
        mgr.load_plugin_dir(
            &tmp.path().join(id),
            PluginSource::User,
            true,
            serde_json::Map::new(),
        )
        .expect("load plugin");
    }

    let resp = mgr
        .search("acme.nocap", "q", Arc::new(AtomicBool::new(false)))
        .expect("nocap handled denial cleanly")
        .expect("some response");
    assert_eq!(resp.results[0].path, "/ok");
    assert!(host.requests.lock().expect("lock").is_empty());

    mgr.search("acme.limits", "q", Arc::new(AtomicBool::new(false)))
        .expect("limits test passed")
        .expect("some response");
    {
        let reqs = host.requests.lock().expect("lock");
        assert_eq!(reqs.len(), 4);
        for req in reqs.iter() {
            assert_eq!(req.path, "/v0/status");
            let timeout = req.timeout_ms.expect("timeout_ms");
            assert!(
                (1..=750).contains(&timeout),
                "expected timeout clamped to wall clock <= 750ms, got {timeout}"
            );
        }
    }

    mgr.search("acme.limits", "q", Arc::new(AtomicBool::new(false)))
        .expect("second invocation resets limiter")
        .expect("some response");
    assert_eq!(host.requests.lock().expect("lock").len(), 8);
}

#[test]
fn search_aborts_on_timeout_and_cancellation() {
    let tmp = tempfile::tempdir().expect("tempdir");

    write_plugin(
        &tmp.path().join("acme.spin"),
        r#"
        id = "acme.spin"
        name = "Spin"
        version = "1.0.0"
        api_version = 4
        kinds = ["search"]

        [search]
        label = "Spin"
        "#,
        r#"
        local M = {}
        function M.search(_)
            while true do end
        end
        return M
        "#,
    );

    let mut mgr =
        PluginManager::new(Arc::new(NoopHostBridge)).with_search_budget(Duration::from_nanos(1));
    mgr.load_plugin_dir(
        &tmp.path().join("acme.spin"),
        PluginSource::User,
        true,
        serde_json::Map::new(),
    )
    .expect("load spin plugin");

    let err = mgr
        .search("acme.spin", "q", Arc::new(AtomicBool::new(false)))
        .expect_err("tiny CPU budget must abort the hook");
    assert!(
        matches!(err, LuauError::InterruptTimeout { .. }),
        "expected InterruptTimeout, got: {err}"
    );
    let desc = mgr.descriptor("acme.spin").expect("descriptor");
    assert!(matches!(desc.health, PluginHealth::Error { .. }));
    assert_eq!(desc.metrics.errors, 1);
    assert_eq!(desc.metrics.search_queries, 0);

    write_plugin(
        &tmp.path().join("acme.cancel"),
        r#"
        id = "acme.cancel"
        name = "Cancel"
        version = "1.0.0"
        api_version = 4
        kinds = ["search"]

        [search]
        label = "Cancel"
        "#,
        r#"
        local M = {}
        function M.search(_)
            while true do end
        end
        return M
        "#,
    );
    let mut cancel_mgr = PluginManager::new(Arc::new(NoopHostBridge));
    cancel_mgr
        .load_plugin_dir(
            &tmp.path().join("acme.cancel"),
            PluginSource::User,
            true,
            serde_json::Map::new(),
        )
        .expect("load cancel plugin");

    let err = cancel_mgr
        .search("acme.cancel", "q", Arc::new(AtomicBool::new(true)))
        .expect_err("cancelled hook must abort");
    assert!(matches!(err, LuauError::Cancelled { .. }), "got: {err}");
    let desc = cancel_mgr.descriptor("acme.cancel").expect("descriptor");
    assert_eq!(desc.health, PluginHealth::Active);
    assert_eq!(desc.metrics.errors, 0);
    assert_eq!(desc.metrics.search_queries, 0);
}

#[test]
fn search_host_io_pauses_cpu_budget() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let host = Arc::new(SearchMockHost::default());
    *host.sleep_duration.lock().expect("lock") = Duration::from_millis(60);

    write_plugin(
        &tmp.path().join("acme.slow"),
        r#"
        id = "acme.slow"
        name = "Slow"
        version = "1.0.0"
        api_version = 4
        kinds = ["search"]
        capabilities = ["unix_http"]

        [search]
        label = "Slow"

        [unix_http]
        allowed_sockets = ["/run/demo/daemon.sock"]
        allowed_paths = ["/v0/status"]
        "#,
        r#"
        local M = {}
        function M.search(_)
            local ok = pcall(strata.unix_http.get, {
                socket = "/run/demo/daemon.sock",
                path = "/v0/status",
            })
            assert(ok, "host call must succeed")
            return { results = { { path = "/slow/ok" } } }
        end
        return M
        "#,
    );

    // 25 ms CPU < 60 ms host sleep < 1 s wall clock: passes only if host I/O pauses the CPU budget.
    let mut mgr = PluginManager::new(host.clone())
        .with_search_budget(Duration::from_millis(25))
        .with_search_wall_clock_budget(Duration::from_millis(1_000));
    mgr.load_plugin_dir(
        &tmp.path().join("acme.slow"),
        PluginSource::User,
        true,
        serde_json::Map::new(),
    )
    .expect("load slow plugin");

    let resp = mgr
        .search("acme.slow", "q", Arc::new(AtomicBool::new(false)))
        .expect("CPU pause allows slow I/O")
        .expect("some response");
    assert_eq!(resp.results[0].path, "/slow/ok");
}

#[test]
fn discover_dirs_for_kind_filters_search_plugins() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let root = tmp.path().join("plugins");

    write_plugin(
        &root.join("acme.search"),
        r#"
        id = "acme.search"
        name = "Search"
        version = "1.0.0"
        api_version = 4
        default_enabled = true
        kinds = ["search"]

        [search]
        label = "Test"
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
        default_enabled = true
        kinds = ["sidebar"]

        [sidebar]
        [[sidebar.sections]]
        id = "sec"
        title = "SEC"
        "#,
        "return {}",
    );
    write_plugin(&root.join("acme.broken"), "id = [broken", "return {}");

    let mut mgr = PluginManager::new(Arc::new(NoopHostBridge));
    let errs = mgr.discover_dirs_for_kind(
        Some(PluginKind::Search),
        &[(root, PluginSource::Bundled)],
        &BTreeMap::new(),
    );
    assert!(
        errs.is_empty(),
        "search worker must not double-report invalid manifests"
    );
    let desc = mgr
        .descriptor("acme.search")
        .expect("search plugin discovered");
    assert_eq!(desc.health, PluginHealth::Active);
    assert_eq!(
        desc.manifest
            .search
            .as_ref()
            .expect("search manifest")
            .label,
        "Test"
    );
    assert!(mgr.descriptor("acme.sidebar").is_none());
    assert!(mgr.descriptor("acme.broken").is_none());
}
