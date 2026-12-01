// SPDX-License-Identifier: MIT

use std::{
    io::{Read, Write},
    net::TcpListener,
    sync::mpsc,
};

use rune::{Key, Mods};
use serde_json::{Value, json};

use super::{open_req, run_chooser, start_url_download_from_name};
use crate::{
    chooser::download::DownloadProgress,
    host::offscreen::Offscreen,
    test_support::{
        PATIENCE,
        view::{all, idle, press},
    },
};

fn find_key<'a>(tree: &'a Value, key: &str) -> Option<&'a Value> {
    all(tree, &|n| n["key"] == key).into_iter().next()
}

fn has_spinner(h: &Offscreen) -> bool {
    let els = h.runtime_ref().elements();
    let Some(anchor) = els
        .iter()
        .find(|e| !e.exiting && e.key.as_deref() == Some("chooser-download"))
    else {
        return false;
    };
    let prefix = format!("{}/", anchor.path);
    els.iter()
        .any(|e| !e.exiting && e.path.starts_with(&prefix) && e.key.as_deref() == Some("d0"))
}

fn set_progress(h: &mut Offscreen, p: DownloadProgress) {
    h.runtime()
        .update(move |a, _| a.chooser.active.as_mut().unwrap().download_progress = Some(p));
    idle(h);
}

fn assert_spinner(h: &Offscreen) {
    let tree = h.tree();
    assert!(find_key(&tree, "chooser-download-ring").is_none() && has_spinner(h));
    let inds = all(find_key(&tree, "chooser-download").unwrap(), &|n| {
        n["role"] == "progress-indicator"
    });
    assert_eq!(inds.len(), 1);
    assert!(inds[0]["range"].is_null());
}

fn assert_ring(h: &Offscreen, pct: f64, val: &str) {
    let tree = h.tree();
    let ring = find_key(&tree, "chooser-download-ring").unwrap();
    assert_eq!(
        (&ring["role"], &ring["name"], &ring["value"], &ring["range"]),
        (
            &json!("progress-indicator"),
            &json!("Download progress"),
            &json!(val),
            &json!([pct, 0.0, 100.0, null])
        )
    );
    assert!(!has_spinner(h));
}

fn partial_http_server(headers: &'static str, chunk: Vec<u8>) -> (String, mpsc::Sender<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        if let Ok((mut s, _)) = listener.accept() {
            let _ = s.read(&mut [0u8; 1024]);
            let _ = s.write_all(headers.as_bytes());
            let _ = s.write_all(&chunk);
            let _ = s.flush();
            let _ = rx.recv();
        }
    });
    (format!("http://127.0.0.1:{port}/sample.bin"), tx)
}

#[test]
fn download_progress_ring_clamping_and_http_content_length_switching() {
    run_chooser(
        "download_progress::download_progress_ring_clamping_and_http_content_length_switching",
        "",
        |dir| (open_req(dir, false, false), None),
        |mut h, _, _| {
            let mut p = DownloadProgress::for_url("http://127.0.0.1/archive.tar");
            set_progress(&mut h, p.clone());
            assert_spinner(&h);

            for (done, pct, label) in [
                (0, 0.0, "0% downloaded"),
                (50, 50.0, "50% downloaded"),
                (100, 100.0, "100% downloaded"),
            ] {
                p.update(done, Some(100));
                set_progress(&mut h, p.clone());
                assert_ring(&h, pct, label);
            }
            for (bad, pct) in [
                (f64::NAN, 0.0),
                (-0.25, 0.0),
                (f64::INFINITY, 0.0),
                (1.5, 100.0),
            ] {
                let mut inv = p.clone();
                inv.fraction = Some(bad);
                set_progress(&mut h, inv);
                assert_eq!(
                    find_key(&h.tree(), "chooser-download-ring").unwrap()["range"],
                    json!([pct, 0.0, 100.0, null])
                );
            }
            p.update(4096, None);
            set_progress(&mut h, p);
            assert_spinner(&h);
            h.runtime()
                .update(|a, _| a.chooser.active.as_mut().unwrap().download_progress = None);
            idle(&mut h);

            let half = 256 * 1024;
            let (known_url, rel_known) = partial_http_server(
                "HTTP/1.1 200 OK\r\nContent-Length: 524288\r\n\r\n",
                vec![b'a'; half],
            );
            let _c1 = start_url_download_from_name(&mut h, &known_url);
            assert!(h.run_until(PATIENCE, |h| {
                find_key(&h.tree(), "chooser-download-ring")
                    .is_some_and(|n| n["value"] == "50% downloaded")
            }));
            assert_ring(&h, 50.0, "50% downloaded");
            press(&mut h, Key::Escape, Mods::default());
            let _ = rel_known.send(());

            let mut chunk = format!("{half:x}\r\n").into_bytes();
            chunk.extend(std::iter::repeat_n(b'b', half));
            chunk.extend_from_slice(b"\r\n");
            let (unk_url, rel_unk) = partial_http_server(
                "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n",
                chunk,
            );
            let _c2 = start_url_download_from_name(&mut h, &unk_url);
            assert!(h.run_until(PATIENCE, |h| {
                h.app()
                    .chooser
                    .active
                    .as_ref()
                    .and_then(|a| a.download_progress.as_ref())
                    .and_then(|dp| dp.status.as_deref())
                    .is_some_and(|s| s.contains("downloaded"))
            }));
            assert_spinner(&h);
            press(&mut h, Key::Escape, Mods::default());
            let _ = rel_unk.send(());
        },
    );
}
