// SPDX-License-Identifier: MIT

use std::collections::BTreeMap;
use std::fs;
use std::io::{Read, Write};
use std::os::unix::fs::symlink;
use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock};
use std::thread;
use std::time::{Duration, Instant};

use strata_luau::{HostError, PluginHostBridge, ThemeInfo, UnixHttpGetRequest};
use strata_plugin_ir::{MAX_UNIX_HTTP_BODY_BYTES, MAX_UNIX_HTTP_QUERY_VALUE_BYTES};
use strata_preview::sandbox::Cancellation;

use super::{MAX_UNIX_HTTP_HEADER_BYTES, execute_get};
use crate::plugins::bridge::{StrataHostBridge, TimerRegistry, UnixHttpPolicyContext};

fn make_temp_dir() -> tempfile::TempDir {
    // Keep socket paths short (< 107 bytes) by using a short prefix under /tmp.
    tempfile::Builder::new()
        .prefix("sock-")
        .tempdir_in("/tmp")
        .expect("create tempdir in /tmp")
}

fn spawn_single_response_server(
    response: Vec<u8>,
) -> (tempfile::TempDir, PathBuf, thread::JoinHandle<String>) {
    let dir = make_temp_dir();
    let sock_path = dir.path().join("daemon.sock");
    let listener = UnixListener::bind(&sock_path).expect("bind UnixListener");
    let handle = thread::spawn(move || {
        let (mut stream, _) = listener.accept().expect("accept client");
        let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
        let mut req_buf = vec![0u8; 4096];
        let mut received = Vec::new();
        loop {
            match stream.read(&mut req_buf) {
                Ok(0) => break,
                Ok(n) => {
                    received.extend_from_slice(&req_buf[..n]);
                    if received.windows(4).any(|w| w == b"\r\n\r\n") {
                        break;
                    }
                }
                Err(_) => break,
            }
        }
        let _ = stream.write_all(&response);
        let _ = stream.flush();
        String::from_utf8_lossy(&received).into_owned()
    });
    (dir, sock_path, handle)
}

fn policy_for(socket: &Path, path: &str) -> UnixHttpPolicyContext {
    UnixHttpPolicyContext {
        allowed_sockets: vec![socket.to_string_lossy().into_owned()],
        allowed_paths: vec![path.to_owned()],
    }
}

fn request_for(socket: &Path, path: &str) -> UnixHttpGetRequest {
    UnixHttpGetRequest {
        socket: socket.to_string_lossy().into_owned(),
        path: path.to_owned(),
        query: BTreeMap::new(),
        host: Some("local-daemon.sock".to_owned()),
        timeout_ms: Some(1_000),
    }
}

#[test]
fn content_length_response_and_request_headers() {
    let body = r#"{"BackendState":"Running"}"#;
    let raw = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    );
    let (_dir, sock, server) = spawn_single_response_server(raw.into_bytes());
    let policy = policy_for(&sock, "/localapi/v0/status");
    let req = request_for(&sock, "/localapi/v0/status");

    let resp = execute_get(Some(&policy), &req, &Cancellation::default()).expect("HTTP 200");
    assert_eq!(resp.status, 200);
    assert_eq!(resp.body, body);
    assert!(!resp.truncated);

    let received = server.join().expect("server thread");
    assert!(received.starts_with("GET /localapi/v0/status HTTP/1.1\r\n"));
    assert!(received.contains("Host: local-daemon.sock\r\n"));
    assert!(received.contains("Accept-Encoding: identity\r\n"));
    assert!(received.contains("Connection: close\r\n"));
}

#[test]
fn chunked_transfer_with_extensions_and_trailers() {
    let raw = concat!(
        "HTTP/1.1 200 OK\r\n",
        "Transfer-Encoding: CHUNKED\r\n",
        "\r\n",
        "5;ext=foo\r\n",
        "hello\r\n",
        "6 ; bar=baz\r\n",
        " world\r\n",
        "0;final=1\r\n",
        "X-Trailer: ok\r\n",
        "\r\n",
    );
    let (_dir, sock, server) = spawn_single_response_server(raw.as_bytes().to_vec());
    let policy = policy_for(&sock, "/status");
    let req = request_for(&sock, "/status");

    let resp = execute_get(Some(&policy), &req, &Cancellation::default()).expect("chunked 200");
    assert_eq!(resp.status, 200);
    assert_eq!(resp.body, "hello world");
    assert!(!resp.truncated);
    let _ = server.join();
}

#[test]
fn chunked_rejects_signed_hex_size() {
    let raw =
        "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n+10\r\n0123456789abcdef\r\n0\r\n\r\n";
    let (_dir, sock, server) = spawn_single_response_server(raw.as_bytes().to_vec());
    let policy = policy_for(&sock, "/status");
    let req = request_for(&sock, "/status");

    let err = execute_get(Some(&policy), &req, &Cancellation::default()).unwrap_err();
    assert!(matches!(err, HostError::OperationFailed(_)), "got {err:?}");
    let _ = server.join();
}

#[test]
fn interim_100_continue_skipped_and_101_rejected() {
    let raw_100 = concat!(
        "HTTP/1.1 100 Continue\r\n\r\n",
        "HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok",
    );
    let (_dir1, sock1, s1) = spawn_single_response_server(raw_100.as_bytes().to_vec());
    let resp = execute_get(
        Some(&policy_for(&sock1, "/status")),
        &request_for(&sock1, "/status"),
        &Cancellation::default(),
    )
    .expect("100 then 200");
    assert_eq!(resp.status, 200);
    assert_eq!(resp.body, "ok");
    let _ = s1.join();

    let raw_101 = "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\n\r\n";
    let (_dir2, sock2, s2) = spawn_single_response_server(raw_101.as_bytes().to_vec());
    let err = execute_get(
        Some(&policy_for(&sock2, "/status")),
        &request_for(&sock2, "/status"),
        &Cancellation::default(),
    )
    .unwrap_err();
    assert!(matches!(err, HostError::OperationFailed(_)), "got {err:?}");
    let _ = s2.join();
}

#[test]
fn malformed_status_lines_are_errors() {
    for status in ["20\u{e9} OK", "20", "2x0 OK", "200OK"] {
        let raw = format!("HTTP/1.1 {status}\r\nContent-Length: 0\r\n\r\n");
        let (_dir, sock, server) = spawn_single_response_server(raw.into_bytes());
        let policy = policy_for(&sock, "/v0/status");
        let req = request_for(&sock, "/v0/status");

        let result = execute_get(Some(&policy), &req, &Cancellation::default());

        assert!(
            matches!(result, Err(HostError::OperationFailed(_))),
            "{status:?}: {result:?}"
        );
        server.join().expect("server thread");
    }
}

#[test]
fn status_204_returns_empty_body() {
    let raw = "HTTP/1.1 204 No Content\r\nX-Extra: 1\r\n\r\n";
    let (_dir, sock, server) = spawn_single_response_server(raw.as_bytes().to_vec());
    let resp = execute_get(
        Some(&policy_for(&sock, "/status")),
        &request_for(&sock, "/status"),
        &Cancellation::default(),
    )
    .expect("204");
    assert_eq!(resp.status, 204);
    assert!(resp.body.is_empty());
    assert!(!resp.truncated);
    let _ = server.join();
}

#[test]
fn rejects_transfer_encoding_and_content_length_conflict() {
    let raw = concat!(
        "HTTP/1.1 200 OK\r\n",
        "Transfer-Encoding: chunked\r\n",
        "Content-Length: 5\r\n",
        "\r\n",
        "5\r\nhello\r\n0\r\n\r\n",
    );
    let (_dir, sock, server) = spawn_single_response_server(raw.as_bytes().to_vec());
    let err = execute_get(
        Some(&policy_for(&sock, "/status")),
        &request_for(&sock, "/status"),
        &Cancellation::default(),
    )
    .unwrap_err();
    assert!(matches!(err, HostError::OperationFailed(_)), "got {err:?}");
    let _ = server.join();
}

#[test]
fn rejects_conflicting_duplicate_content_length() {
    let raw = "HTTP/1.1 200 OK\r\nContent-Length: 2\r\nContent-Length: 4\r\n\r\nhello";
    let (_dir, sock, server) = spawn_single_response_server(raw.as_bytes().to_vec());
    let err = execute_get(
        Some(&policy_for(&sock, "/status")),
        &request_for(&sock, "/status"),
        &Cancellation::default(),
    )
    .unwrap_err();
    assert!(matches!(err, HostError::OperationFailed(_)), "got {err:?}");
    let _ = server.join();
}

#[test]
fn rejects_leaf_symlink_and_regular_file_and_reports_not_found() {
    let dir = make_temp_dir();
    let real_sock = dir.path().join("real.sock");
    let _listener = UnixListener::bind(&real_sock).expect("bind real socket");

    let link_sock = dir.path().join("link.sock");
    symlink(&real_sock, &link_sock).expect("create symlink");
    let err = execute_get(
        Some(&policy_for(&link_sock, "/status")),
        &request_for(&link_sock, "/status"),
        &Cancellation::default(),
    )
    .unwrap_err();
    assert!(
        matches!(err, HostError::Denied(_)),
        "expected Denied for symlink, got {err:?}"
    );

    let regular_file = dir.path().join("regular.sock");
    fs::write(&regular_file, b"not a socket").expect("write regular file");
    let err = execute_get(
        Some(&policy_for(&regular_file, "/status")),
        &request_for(&regular_file, "/status"),
        &Cancellation::default(),
    )
    .unwrap_err();
    assert!(
        matches!(err, HostError::Denied(_)),
        "expected Denied for regular file, got {err:?}"
    );

    let missing = dir.path().join("missing.sock");
    let err = execute_get(
        Some(&policy_for(&missing, "/status")),
        &request_for(&missing, "/status"),
        &Cancellation::default(),
    )
    .unwrap_err();
    assert!(
        matches!(err, HostError::NotFound(_)),
        "expected NotFound for missing socket, got {err:?}"
    );
}

#[test]
fn query_is_percent_encoded_after_the_exact_path_match() {
    let (_dir, sock, server) =
        spawn_single_response_server(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\n[]".to_vec());
    let policy = policy_for(&sock, "/v0/search");
    let mut req = request_for(&sock, "/v0/search");
    req.query = BTreeMap::from([
        ("q".to_owned(), "a b&c=d/é".to_owned()),
        ("limit".to_owned(), "20".to_owned()),
    ]);

    let resp = execute_get(Some(&policy), &req, &Cancellation::default()).expect("HTTP 200");
    assert_eq!(resp.body, "[]");
    let received = server.join().expect("server thread");
    assert!(
        received.starts_with("GET /v0/search?limit=20&q=a%20b%26c%3Dd%2F%C3%A9 HTTP/1.1\r\n"),
        "{received}"
    );

    let rejected = [
        ("raw query in path", "/v0/search?q=x", BTreeMap::new()),
        ("percent in path", "/v0/search%3Fq", BTreeMap::new()),
        (
            "oversized value",
            "/v0/search",
            BTreeMap::from([(
                "q".to_owned(),
                "x".repeat(MAX_UNIX_HTTP_QUERY_VALUE_BYTES + 1),
            )]),
        ),
        (
            "CRLF in value",
            "/v0/search",
            BTreeMap::from([("q".to_owned(), "x\r\nHost: evil".to_owned())]),
        ),
    ];
    for (label, path, query) in rejected {
        let req = UnixHttpGetRequest {
            query,
            ..request_for(&sock, path)
        };
        let err = execute_get(Some(&policy), &req, &Cancellation::default()).unwrap_err();
        assert!(
            matches!(err, HostError::InvalidArgument(_)),
            "{label}: {err:?}"
        );
    }

    let mut sub_path = request_for(&sock, "/v0/search/all");
    sub_path.query = BTreeMap::from([("q".to_owned(), "x".to_owned())]);
    let err = execute_get(Some(&policy), &sub_path, &Cancellation::default()).unwrap_err();
    assert!(matches!(err, HostError::Denied(_)), "{err:?}");
}

#[test]
fn policy_enforcement_fails_closed() {
    let dir = make_temp_dir();
    let sock = dir.path().join("daemon.sock");
    let req = request_for(&sock, "/status");

    let err = execute_get(None, &req, &Cancellation::default()).unwrap_err();
    assert!(matches!(err, HostError::Denied(_)));

    let wrong_path_policy = policy_for(&sock, "/other");
    let err = execute_get(Some(&wrong_path_policy), &req, &Cancellation::default()).unwrap_err();
    assert!(matches!(err, HostError::Denied(_)));
}

#[test]
fn rejects_headers_exceeding_32_kib() {
    let mut raw = b"HTTP/1.1 200 OK\r\nX-Pad: ".to_vec();
    raw.resize(MAX_UNIX_HTTP_HEADER_BYTES + 128, b'a');
    raw.extend_from_slice(b"\r\n\r\n");
    let (_dir, sock, server) = spawn_single_response_server(raw);
    let err = execute_get(
        Some(&policy_for(&sock, "/status")),
        &request_for(&sock, "/status"),
        &Cancellation::default(),
    )
    .unwrap_err();
    assert!(matches!(err, HostError::OperationFailed(_)), "got {err:?}");
    let _ = server.join();
}

#[test]
fn body_truncation_at_4_mib_trims_incomplete_utf8_tail() {
    // Place a 4-byte UTF-8 emoji ('🚀' = F0 9F 9A 80) straddling the 4 MiB boundary:
    // bytes [4 MiB - 2 .. 4 MiB + 2]. Truncating at 4 MiB leaves F0 9F at the end,
    // which must be trimmed cleanly to 4 MiB - 2 valid UTF-8 bytes.
    let prefix_len = MAX_UNIX_HTTP_BODY_BYTES - 2;
    let total_len = prefix_len + 4 + 16;
    let dir = make_temp_dir();
    let sock = dir.path().join("big.sock");
    let listener = UnixListener::bind(&sock).expect("bind big socket");
    let server = thread::spawn(move || {
        let (mut stream, _) = listener.accept().expect("accept");
        let mut req_buf = [0u8; 512];
        let _ = stream.read(&mut req_buf);
        let head = format!("HTTP/1.1 200 OK\r\nContent-Length: {total_len}\r\n\r\n");
        let _ = stream.write_all(head.as_bytes());
        let block = vec![b'a'; 64 * 1024];
        let mut remaining = prefix_len;
        while remaining > 0 {
            let chunk = remaining.min(block.len());
            if stream.write_all(&block[..chunk]).is_err() {
                return;
            }
            remaining -= chunk;
        }
        let _ = stream.write_all("🚀".as_bytes());
        let _ = stream.write_all(&[b'z'; 16]);
    });

    let resp = execute_get(
        Some(&policy_for(&sock, "/big")),
        &request_for(&sock, "/big"),
        &Cancellation::default(),
    )
    .expect("truncated 200");
    assert_eq!(resp.status, 200);
    assert!(resp.truncated);
    assert_eq!(resp.body.len(), prefix_len);
    assert!(!resp.body.contains('\u{FFFD}'));
    let _ = server.join();
}

#[test]
fn body_truncation_preserves_multibyte_char_preceding_truncated_utf8_tail() {
    // Place valid 4-byte '🚀' (F0 9F 9A 80) immediately before a 3-byte '€' (E2 82 AC)
    // whose final byte AC crosses the 4 MiB cap: [4 MiB - 6 .. 4 MiB - 2] = '🚀',
    // [4 MiB - 2 .. 4 MiB] = E2 82. Trimming must drop only E2 82 and keep '🚀' intact.
    let ascii_prefix = MAX_UNIX_HTTP_BODY_BYTES - 6;
    let total_len = ascii_prefix + 4 + 3 + 8;
    let dir = make_temp_dir();
    let sock = dir.path().join("utf8-adj.sock");
    let listener = UnixListener::bind(&sock).expect("bind socket");
    let server = thread::spawn(move || {
        let (mut stream, _) = listener.accept().expect("accept");
        let mut req_buf = [0u8; 512];
        let _ = stream.read(&mut req_buf);
        let head = format!("HTTP/1.1 200 OK\r\nContent-Length: {total_len}\r\n\r\n");
        let _ = stream.write_all(head.as_bytes());
        let block = vec![b'a'; 64 * 1024];
        let mut remaining = ascii_prefix;
        while remaining > 0 {
            let chunk = remaining.min(block.len());
            if stream.write_all(&block[..chunk]).is_err() {
                return;
            }
            remaining -= chunk;
        }
        let _ = stream.write_all("🚀€".as_bytes());
        let _ = stream.write_all(&[b'z'; 8]);
    });

    let resp = execute_get(
        Some(&policy_for(&sock, "/utf8")),
        &request_for(&sock, "/utf8"),
        &Cancellation::default(),
    )
    .expect("truncated 200");
    assert_eq!(resp.status, 200);
    assert!(resp.truncated);
    assert_eq!(resp.body.len(), ascii_prefix + 4);
    assert!(resp.body.ends_with('🚀'));
    assert!(!resp.body.contains('\u{FFFD}'));
    let _ = server.join();
}

#[test]
fn slowloris_enforces_single_monotonic_deadline() {
    let dir = make_temp_dir();
    let sock = dir.path().join("slow.sock");
    let listener = UnixListener::bind(&sock).expect("bind slow socket");
    let stop = Arc::new(AtomicBool::new(false));
    let stop_srv = Arc::clone(&stop);
    let server = thread::spawn(move || {
        let (mut stream, _) = listener.accept().expect("accept");
        let mut req_buf = [0u8; 512];
        let _ = stream.read(&mut req_buf);
        let _ = stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 100\r\n\r\n");
        while !stop_srv.load(Ordering::Relaxed) {
            if stream.write_all(b"x").is_err() {
                break;
            }
            thread::sleep(Duration::from_millis(60));
        }
    });

    let mut req = request_for(&sock, "/slow");
    req.timeout_ms = Some(250);
    let start = Instant::now();
    let err = execute_get(
        Some(&policy_for(&sock, "/slow")),
        &req,
        &Cancellation::default(),
    )
    .unwrap_err();
    let elapsed = start.elapsed();
    stop.store(true, Ordering::Relaxed);
    let _ = server.join();

    assert!(matches!(err, HostError::OperationFailed(_)), "got {err:?}");
    assert!(
        elapsed < Duration::from_millis(1_000),
        "slowloris took too long: {elapsed:?}"
    );
}

#[test]
fn cooperative_cancellation_aborts_blocked_read_quickly() {
    let dir = make_temp_dir();
    let sock = dir.path().join("cancel.sock");
    let listener = UnixListener::bind(&sock).expect("bind cancel socket");
    let stop = Arc::new(AtomicBool::new(false));
    let stop_srv = Arc::clone(&stop);
    let server = thread::spawn(move || {
        let (mut stream, _) = listener.accept().expect("accept");
        let mut req_buf = [0u8; 512];
        let _ = stream.read(&mut req_buf);
        while !stop_srv.load(Ordering::Relaxed) {
            thread::sleep(Duration::from_millis(20));
        }
    });

    let flag = Arc::new(AtomicBool::new(false));
    let cancel = Cancellation::from(Arc::clone(&flag));
    let cancel_trigger = thread::spawn(move || {
        thread::sleep(Duration::from_millis(80));
        flag.store(true, Ordering::Release);
    });

    let mut req = request_for(&sock, "/hang");
    req.timeout_ms = Some(4_000);
    let start = Instant::now();
    let err = execute_get(Some(&policy_for(&sock, "/hang")), &req, &cancel).unwrap_err();
    let elapsed = start.elapsed();
    stop.store(true, Ordering::Relaxed);
    let _ = cancel_trigger.join();
    let _ = server.join();

    assert!(matches!(err, HostError::Cancelled), "got {err:?}");
    assert!(
        elapsed < Duration::from_millis(600),
        "cancellation took too long: {elapsed:?}"
    );
}

#[test]
fn bridge_clipboard_guard_blocks_background_and_allows_scoped_action() {
    let copied = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let sink_ref = Arc::clone(&copied);
    let bridge = StrataHostBridge::new(
        Arc::new(RwLock::new(ThemeInfo::default())),
        Arc::new(TimerRegistry::new()),
        Arc::new(move |text| {
            sink_ref.lock().unwrap().push(text);
        }),
    );
    bridge.set_clipboard_allowed(false);

    let err = bridge
        .clipboard_copy("strata.tailscale-sftp", "100.64.0.1")
        .unwrap_err();
    assert!(matches!(err, HostError::Denied(_)));
    assert!(copied.lock().unwrap().is_empty());

    {
        let _guard = bridge.allow_clipboard_scoped();
        bridge
            .clipboard_copy("strata.tailscale-sftp", "100.64.0.1")
            .expect("clipboard allowed inside user action guard");
    }
    assert_eq!(copied.lock().unwrap().as_slice(), &["100.64.0.1"]);

    let err_after = bridge
        .clipboard_copy("strata.tailscale-sftp", "100.64.0.2")
        .unwrap_err();
    assert!(matches!(err_after, HostError::Denied(_)));
}

#[test]
fn bridge_push_unix_http_policy_restores_previous_policy_on_drop() {
    let raw = "HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok";
    let (_dir, sock, server) = spawn_single_response_server(raw.as_bytes().to_vec());
    let bridge = StrataHostBridge::new(
        Arc::new(RwLock::new(ThemeInfo::default())),
        Arc::new(TimerRegistry::new()),
        Arc::new(|_| {}),
    );
    let req = request_for(&sock, "/status");

    assert!(matches!(
        bridge.unix_http_get("acme.sb", req.clone()),
        Err(HostError::Denied(_))
    ));

    {
        let _guard = bridge.push_unix_http_policy("acme.sb", policy_for(&sock, "/status"));
        let resp = bridge
            .unix_http_get("acme.sb", req.clone())
            .expect("scoped policy allows GET");
        assert_eq!(resp.status, 200);
        assert_eq!(resp.body, "ok");
    }

    assert!(matches!(
        bridge.unix_http_get("acme.sb", req),
        Err(HostError::Denied(_))
    ));
    let _ = server.join();
}
