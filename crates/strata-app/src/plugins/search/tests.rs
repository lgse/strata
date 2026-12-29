// SPDX-License-Identifier: MIT

use std::fs;
use std::io::{Read, Write};
use std::os::unix::net::UnixListener;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use super::SearchOutcome;
use crate::plugins::PluginService;

fn pump_glib_until(timeout: Duration, mut pred: impl FnMut() -> bool) -> bool {
    let ctx = glib::MainContext::default();
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        while ctx.iteration(false) {}
        if pred() {
            return true;
        }
        thread::sleep(Duration::from_millis(10));
    }
    while ctx.iteration(false) {}
    pred()
}

fn write_search_plugin(user_dir: &std::path::Path, sock_path: &std::path::Path, script: &str) {
    let plugin_dir = user_dir.join("acme.search");
    fs::create_dir_all(&plugin_dir).expect("create plugin dir");
    let manifest = format!(
        r#"
id = "acme.search"
name = "Test Search"
version = "1.0.0"
api_version = 4
kinds = ["search"]
capabilities = ["unix_http"]

[search]
label = "Test Docs"

[unix_http]
allowed_sockets = ["{}"]
allowed_paths = ["/query"]
"#,
        sock_path.display()
    );
    fs::write(plugin_dir.join("manifest.toml"), manifest).expect("write manifest");
    fs::write(plugin_dir.join("init.luau"), script).expect("write script");
}

#[test]
fn service_runs_search_provider_unix_http_and_returns_results() {
    crate::test_support::in_own_process(
        "plugins::search::tests::service_runs_search_provider_unix_http_and_returns_results",
        &[],
        || {
            let _ui = crate::startup::UiThread::claim().expect("claim ui");
            let tmp = tempfile::Builder::new()
                .prefix("sss-")
                .tempdir_in("/tmp")
                .expect("tempdir");
            let sock_path = tmp.path().join("docs.sock");
            let listener = UnixListener::bind(&sock_path).expect("bind test unix socket");
            let server = thread::spawn(move || {
                if let Ok((mut stream, _)) = listener.accept() {
                    let mut buf = [0u8; 1024];
                    let _ = stream.read(&mut buf);
                    let body = r#"{"results":[{"path":"/tmp/docs/budget.pdf","location":"page 4","snippet":"quarterly budget"}]}"#;
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{body}",
                        body.len()
                    );
                    let _ = stream.write_all(resp.as_bytes());
                }
            });

            let user_dir = tmp.path().join("plugins");
            let script = format!(
                r#"
local M = {{}}
function M.search(query)
    local resp = strata.unix_http.get({{
        socket = "{}",
        path = "/query",
    }})
    return strata.json.decode(resp.body)
end
return M
"#,
                sock_path.display()
            );
            write_search_plugin(&user_dir, &sock_path, &script);

            let cfg_path = tmp.path().join("plugins.toml");
            let svc = PluginService::new_for_test(user_dir, Vec::new(), cfg_path, false);
            let providers = svc.search_providers();
            assert_eq!(providers.len(), 1);
            assert_eq!(providers[0].id, "acme.search");
            assert_eq!(providers[0].label, "Test Docs");

            let outcome: Arc<Mutex<Option<SearchOutcome>>> = Arc::new(Mutex::new(None));
            let sink = Arc::clone(&outcome);
            svc.request_search("acme.search", "budget", move |result| {
                *sink.lock().unwrap() = Some(result);
            });
            let answered =
                pump_glib_until(Duration::from_secs(3), || outcome.lock().unwrap().is_some());
            assert!(answered, "expected a search provider answer");
            let result = outcome.lock().unwrap().take().expect("outcome");
            let response = match result {
                SearchOutcome::Results(response) => response,
                other => panic!("expected results, got {other:?}"),
            };
            assert_eq!(response.results.len(), 1);
            assert_eq!(response.results[0].path, "/tmp/docs/budget.pdf");
            assert_eq!(response.results[0].location.as_deref(), Some("page 4"));
            assert_eq!(
                response.results[0].snippet.as_deref(),
                Some("quarterly budget")
            );
            assert!(!response.results[0].is_directory);

            let _ = server.join();
        },
    );
}

#[test]
fn service_reports_provider_failures() {
    crate::test_support::in_own_process(
        "plugins::search::tests::service_reports_provider_failures",
        &[],
        || {
            let _ui = crate::startup::UiThread::claim().expect("claim ui");
            let tmp = tempfile::Builder::new()
                .prefix("ssf-")
                .tempdir_in("/tmp")
                .expect("tempdir");
            let sock_path = tmp.path().join("missing.sock");
            let user_dir = tmp.path().join("plugins");
            let script = r#"
local M = {}
function M.search(query)
    return { results = { { path = "relative/not-allowed" } } }
end
return M
"#;
            write_search_plugin(&user_dir, &sock_path, script);
            let cfg_path = tmp.path().join("plugins.toml");
            let svc = PluginService::new_for_test(user_dir, Vec::new(), cfg_path, false);
            let outcome: Arc<Mutex<Option<SearchOutcome>>> = Arc::new(Mutex::new(None));
            let sink = Arc::clone(&outcome);
            svc.request_search("acme.search", "x", move |result| {
                *sink.lock().unwrap() = Some(result);
            });
            let answered =
                pump_glib_until(Duration::from_secs(3), || outcome.lock().unwrap().is_some());
            assert!(answered, "expected a search provider answer");
            assert!(
                matches!(
                    outcome.lock().unwrap().as_ref(),
                    Some(SearchOutcome::Failed(_))
                ),
                "an invalid result must surface as a failure"
            );
        },
    );
}
