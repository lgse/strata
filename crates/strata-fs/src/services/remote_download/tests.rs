// SPDX-License-Identifier: MIT

use std::os::unix::fs::PermissionsExt;

use super::*;

#[test]
fn url_validation_disposition_sanitization_and_truncation() {
    for (inp, exp) in [
        (
            "  http://files.example.com/a/b.bin?x=1  ",
            Some("http://files.example.com/a/b.bin?x=1"),
        ),
        (
            "HTTPS://EXAMPLE.COM/f.iso",
            Some("HTTPS://EXAMPLE.COM/f.iso"),
        ),
        ("https://", None),
        ("ftp://example.com/file", None),
        ("file:///tmp/x", None),
        ("javascript:alert(1)", None),
        ("https://user:pass@example.com/f", None),
        ("https://user@example.com/f", None),
    ] {
        assert_eq!(remote_file_url(inp), exp.map(str::to_owned), "{inp}");
    }

    for (url, exp) in [
        (
            "https://example.com/a/report%20final.pdf?dl=1",
            Some("report final.pdf"),
        ),
        ("https://example.com/", None),
        ("https://example.com/..%2Fetc", Some("etc")),
    ] {
        assert_eq!(remote_file_name(url), exp.map(str::to_owned), "{url}");
    }

    for (hdr, exp) in [
        (
            "attachment; filename=\"a.txt\"; filename*=UTF-8''%E2%82%AC%20rates.txt",
            Some("€ rates.txt"),
        ),
        (
            "attachment; filename=\"with;semi.txt\"",
            Some("with;semi.txt"),
        ),
        ("attachment; filename=plain.csv", Some("plain.csv")),
        ("attachment", None),
    ] {
        assert_eq!(
            filename_from_disposition(hdr),
            exp.map(str::to_owned),
            "{hdr}"
        );
    }

    for (raw, exp) in [
        ("/etc/passwd", Some("passwd")),
        ("..\\..\\evil.dll", Some("evil.dll")),
        ("..", None),
        ("a\0b", None),
        ("a\nb", None),
    ] {
        assert_eq!(sanitize_file_name(raw), exp.map(str::to_owned), "{raw:?}");
    }

    let unicode = truncate_name(&format!("{}.txt", "€".repeat(100)));
    assert!(unicode.len() <= MAX_NAME_BYTES && unicode.ends_with(".txt"));
    assert_eq!(truncate_name(&"b".repeat(300)).len(), MAX_NAME_BYTES);
}

#[test]
fn downloads_enforce_permissions_disposition_errors_cancel_redirects_and_pruning() {
    let recv_final = |rx: std::sync::mpsc::Receiver<RemoteDownload>| loop {
        match rx.recv_timeout(Duration::from_secs(5)).expect("event") {
            RemoteDownload::Progress { .. } | RemoteDownload::Named(_) => continue,
            ev => break ev,
        }
    };

    let base = crate::test_support::serve_http_once(
        b"HTTP/1.1 200 OK\r\ncontent-length: 6\r\ncontent-disposition: attachment; filename=\"report.pdf\"\r\n\r\nbinary".to_vec(),
    );
    let RemoteDownload::Finished(path) = recv_final(download_remote(
        format!("{base}/ignored"),
        Arc::new(AtomicBool::new(false)),
    )) else {
        panic!("expected finished");
    };
    let dir = path.parent().expect("ok");
    let mode = |p: &Path| fs::metadata(p).expect("ok").permissions().mode() & 0o777;
    assert_eq!((mode(dir), mode(&path)), (0o700, 0o600));
    assert!(
        dir.file_name()
            .expect("ok")
            .to_string_lossy()
            .starts_with(DOWNLOAD_PREFIX)
    );
    assert_eq!(
        (
            path.file_name().expect("ok").to_string_lossy(),
            fs::read_to_string(&path).expect("ok")
        ),
        ("report.pdf".into(), "binary".into())
    );
    let _ = fs::remove_dir_all(dir);

    let base404 = crate::test_support::serve_http_once(
        b"HTTP/1.1 404 Not Found\r\ncontent-length: 0\r\n\r\n".to_vec(),
    );
    assert!(
        matches!(recv_final(download_remote(format!("{base404}/missing"), Arc::new(AtomicBool::new(false)))), RemoteDownload::Failed(m) if m.contains("404"))
    );

    let rx = download_remote(
        "https://example.com/never".into(),
        Arc::new(AtomicBool::new(true)),
    );
    assert!(matches!(rx.recv().expect("ok"), RemoteDownload::Failed(m) if m.contains("cancel")));

    let target = std::net::TcpListener::bind(("127.0.0.1", 0)).expect("ok");
    target.set_nonblocking(true).expect("ok");
    let port = target.local_addr().expect("ok").port();
    let base302 = crate::test_support::serve_http_once(format!("HTTP/1.1 302 Found\r\nLocation: http://127.0.0.1:{port}/private\r\ncontent-length: 0\r\n\r\n").into_bytes());
    assert!(
        matches!(recv_final(download_remote(format!("{base302}/r"), Arc::new(AtomicBool::new(false)))), RemoteDownload::Failed(m) if m.contains("direct file URL"))
    );
    assert!(matches!(target.accept(), Err(e) if e.kind() == std::io::ErrorKind::WouldBlock));

    let tmp = tempfile::tempdir().expect("ok");
    let (fresh, stale, other, stray) = (
        tmp.path().join(format!("{DOWNLOAD_PREFIX}fresh")),
        tmp.path().join(format!("{DOWNLOAD_PREFIX}stale")),
        tmp.path().join("other-app-dir"),
        tmp.path().join(format!("{DOWNLOAD_PREFIX}file")),
    );
    for d in [&fresh, &stale, &other] {
        fs::create_dir(d).expect("ok");
    }
    fs::write(stale.join("body"), b"old").expect("ok");
    fs::write(&stray, b"x").expect("ok");
    let times = fs::FileTimes::new()
        .set_modified(SystemTime::now() - STALE_DOWNLOAD_AGE - Duration::from_secs(60));
    for p in [&stale, &other] {
        fs::File::open(p).expect("ok").set_times(times).expect("ok");
    }
    prune_stale_downloads_in(tmp.path());
    assert!(!stale.exists() && fresh.exists() && other.exists() && stray.exists());
}
