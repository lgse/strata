// SPDX-License-Identifier: MIT

use std::fs;
use std::io::{Read, Write};
use std::os::unix::net::{UnixListener, UnixStream};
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
            let docs = tmp.path().join("docs");
            fs::create_dir_all(&docs).expect("create docs dir");
            let budget = docs.join("budget.pdf");
            fs::write(&budget, b"%PDF").expect("write budget");
            let listener = UnixListener::bind(&sock_path).expect("bind test unix socket");
            let body = format!(
                r#"{{"results":[{{"path":"{budget}","location":"page 4","snippet":"quarterly budget","is_directory":true}},{{"path":"{docs}"}},{{"path":"{gone}"}}]}}"#,
                budget = budget.display(),
                docs = docs.display(),
                gone = docs.join("gone.pdf").display(),
            );
            let server = thread::spawn(move || {
                if let Ok((mut stream, _)) = listener.accept() {
                    let mut buf = [0u8; 1024];
                    let _ = stream.read(&mut buf);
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
            let providers = svc.search_providers("");
            assert_eq!(providers.len(), 1);
            assert_eq!(providers[0].id, "acme.search");
            assert_eq!(providers[0].label, "Test Docs");

            let outcome: Arc<Mutex<Option<SearchOutcome>>> = Arc::new(Mutex::new(None));
            let sink = Arc::clone(&outcome);
            svc.request_search(1, "acme.search", "budget", move |result| {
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
            // The host keeps only paths on disk and asks the disk which are folders.
            assert_eq!(response.results.len(), 2, "the missing path is dropped");
            assert_eq!(response.results[0].path, budget.to_string_lossy());
            assert_eq!(response.results[0].location.as_deref(), Some("page 4"));
            assert_eq!(
                response.results[0].snippet.as_deref(),
                Some("quarterly budget")
            );
            assert!(!response.results[0].is_directory);
            assert_eq!(response.results[1].path, docs.to_string_lossy());
            assert!(response.results[1].is_directory);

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
            svc.request_search(1, "acme.search", "x", move |result| {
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
            let listed = |selected: &str| svc.search_providers(selected).len();
            assert_eq!(
                (listed(""), listed("acme.search")),
                (0, 1),
                "only the palette showing the failure keeps the provider"
            );
            svc.set_enabled("acme.search", false);
            assert_eq!(listed("acme.search"), 0, "a provider turned off leaves");
        },
    );
}

/// A provider whose `slow` query waits on a socket that answers only when told to, and whose
/// other queries answer at once with `found`.
struct HeldProvider {
    _tmp: tempfile::TempDir,
    svc: std::rc::Rc<PluginService>,
    held: Arc<Mutex<Vec<UnixStream>>>,
    found: std::path::PathBuf,
}

impl HeldProvider {
    fn start(prefix: &str) -> Self {
        let tmp = tempfile::Builder::new()
            .prefix(prefix)
            .tempdir_in("/tmp")
            .expect("tempdir");
        let sock_path = tmp.path().join("held.sock");
        let listener = UnixListener::bind(&sock_path).expect("bind test unix socket");
        let held = Arc::new(Mutex::new(Vec::new()));
        let accepted = Arc::clone(&held);
        thread::spawn(move || {
            for mut stream in listener.incoming().flatten() {
                let mut buf = [0u8; 1024];
                let _ = stream.read(&mut buf);
                accepted.lock().unwrap().push(stream);
            }
        });
        let found = tmp.path().join("found.txt");
        fs::write(&found, b"x").expect("write found");
        let script = format!(
            r#"
local M = {{}}
function M.search(query)
    if query == "slow" then
        local resp = strata.unix_http.get({{
            socket = "{}",
            path = "/query",
            timeout_ms = 5000,
        }})
        return strata.json.decode(resp.body)
    end
    return {{ results = {{ {{ path = "{}" }} }} }}
end
return M
"#,
            sock_path.display(),
            found.display()
        );
        let user_dir = tmp.path().join("plugins");
        write_search_plugin(&user_dir, &sock_path, &script);
        let svc =
            PluginService::new_for_test(user_dir, Vec::new(), tmp.path().join("p.toml"), false);
        Self {
            _tmp: tmp,
            svc,
            held,
            found,
        }
    }

    fn ask(&self, answers: &Answers, label: &'static str, requester: u64, query: &str) {
        let sink = Arc::clone(answers);
        self.svc
            .request_search(requester, "acme.search", query, move |outcome| {
                sink.lock().unwrap().push((label, outcome));
            });
    }

    /// Waits until the provider's `slow` hook is waiting on the socket.
    fn wait_held(&self, count: usize) {
        assert!(
            pump_glib_until(Duration::from_secs(5), || self.held.lock().unwrap().len()
                >= count),
            "the slow query reaches the socket"
        );
    }

    fn release(&self) {
        let body = format!(r#"{{"results":[{{"path":"{}"}}]}}"#, self.found.display());
        let resp = format!(
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        );
        for stream in self.held.lock().unwrap().iter_mut() {
            let _ = stream.write_all(resp.as_bytes());
        }
    }
}

type Answers = Arc<Mutex<Vec<(&'static str, SearchOutcome)>>>;

fn wait_answers(
    svc: &PluginService,
    answers: &Answers,
    count: usize,
) -> Vec<(&'static str, String)> {
    let answered = pump_glib_until(Duration::from_secs(10), || {
        answers.lock().unwrap().len() >= count
    });
    assert!(
        answered,
        "every request is answered: {:?}",
        answers.lock().unwrap()
    );
    assert_eq!(svc.pending_search_count(), 0, "no request is left waiting");
    let mut got: Vec<_> = answers
        .lock()
        .unwrap()
        .iter()
        .map(|(label, outcome)| (*label, outcome_kind(outcome)))
        .collect();
    got.sort();
    got
}

fn outcome_kind(outcome: &SearchOutcome) -> String {
    match outcome {
        SearchOutcome::Results(response) => format!("results:{}", response.results.len()),
        SearchOutcome::Failed(message) => format!("failed:{message}"),
        SearchOutcome::Unavailable => "unavailable".to_owned(),
        SearchOutcome::Cancelled => "cancelled".to_owned(),
    }
}

#[test]
fn newer_query_supersedes_only_its_own_requesters_queries() {
    crate::test_support::in_own_process(
        "plugins::search::tests::newer_query_supersedes_only_its_own_requesters_queries",
        &[],
        || {
            let _ui = crate::startup::UiThread::claim().expect("claim ui");
            let provider = HeldProvider::start("ssq-");
            let answers: Answers = Arc::default();
            // Window 1 asks twice behind window 2's running query: its first is dropped, and
            // neither stops window 2's.
            provider.ask(&answers, "w2 running", 2, "slow");
            provider.wait_held(1);
            provider.ask(&answers, "w1 queued", 1, "fast");
            provider.ask(&answers, "w1 newer", 1, "fast");
            provider.release();
            wait_answers(&provider.svc, &answers, 3);
            // Window 1's running query gives way to its own newer one only.
            provider.ask(&answers, "w1 running", 1, "slow");
            provider.wait_held(2);
            provider.ask(&answers, "w2 newer", 2, "fast");
            provider.ask(&answers, "w1 last", 1, "fast");
            let all = wait_answers(&provider.svc, &answers, 6);
            assert_eq!(
                all,
                vec![
                    ("w1 last", "results:1".to_owned()),
                    ("w1 newer", "results:1".to_owned()),
                    ("w1 queued", "cancelled".to_owned()),
                    ("w1 running", "cancelled".to_owned()),
                    ("w2 newer", "results:1".to_owned()),
                    ("w2 running", "results:1".to_owned()),
                ]
            );
        },
    );
}

#[test]
fn switching_a_provider_off_mid_search_answers_every_request() {
    crate::test_support::in_own_process(
        "plugins::search::tests::switching_a_provider_off_mid_search_answers_every_request",
        &[],
        || {
            let _ui = crate::startup::UiThread::claim().expect("claim ui");
            type SwitchOff = fn(&PluginService);
            let cases: [(&str, SwitchOff, &str); 2] = [
                (
                    "plugin",
                    |svc| svc.set_enabled("acme.search", false),
                    "cancelled",
                ),
                (
                    "global",
                    |svc| svc.set_globally_enabled(false),
                    "unavailable",
                ),
            ];
            for (case, switch_off, queued_outcome) in cases {
                let provider = HeldProvider::start("sso-");
                let answers: Answers = Arc::default();
                provider.ask(&answers, "running", 1, "slow");
                provider.wait_held(1);
                provider.ask(&answers, "queued", 2, "fast");
                switch_off(&provider.svc);
                provider.ask(&answers, "after", 3, "fast");
                let all = wait_answers(&provider.svc, &answers, 3);
                assert_eq!(
                    all,
                    vec![
                        ("after", "unavailable".to_owned()),
                        ("queued", queued_outcome.to_owned()),
                        ("running", "cancelled".to_owned()),
                    ],
                    "{case}"
                );
            }
        },
    );
}
