// SPDX-License-Identifier: MIT

use std::{
    io::{Read, Write},
    net::TcpListener,
    sync::mpsc,
};

use rune::{Key, Mods, Tx, render::KIND_SEGMENT};
use serde_json::{Value, json};

use super::{chooser_request, run_chooser, start_url_download_from_name};
use crate::{
    App,
    chooser::download::DownloadProgress,
    host::offscreen::Offscreen,
    portal::ChooserKind,
    test_support::{
        PATIENCE,
        view::{all, idle, press},
    },
};

fn open_file_request(
    dir: &std::path::Path,
) -> (crate::portal::ChooserRequest, Option<std::path::PathBuf>) {
    (
        chooser_request(
            dir.to_path_buf(),
            ChooserKind::Open {
                directory: false,
                multiple: false,
            },
            Vec::new(),
        ),
        None,
    )
}

fn find_by_key<'a>(tree: &'a Value, key: &str) -> Option<&'a Value> {
    all(tree, &|node| node["key"] == key).into_iter().next()
}

fn element_by_key(host: &Offscreen, key: &str) -> Option<rune::ElementInfo> {
    host.runtime_ref()
        .elements()
        .into_iter()
        .find(|el| !el.exiting && el.key.as_deref() == Some(key))
}

fn has_spinner_dots_under(host: &Offscreen, ancestor_key: &str) -> bool {
    let elements = host.runtime_ref().elements();
    let Some(ancestor) = elements
        .iter()
        .find(|el| !el.exiting && el.key.as_deref() == Some(ancestor_key))
    else {
        return false;
    };
    let prefix = format!("{}/", ancestor.path);
    elements
        .iter()
        .any(|el| !el.exiting && el.path.starts_with(&prefix) && el.key.as_deref() == Some("d0"))
}

fn ring_segments(host: &Offscreen) -> ([f32; 4], Vec<[f32; 4]>) {
    let ring = element_by_key(host, "chooser-download-ring")
        .expect("chooser-download-ring element mounted");
    let [rx, ry, rw, rh] = ring.rect;
    let segments = host
        .runtime_ref()
        .instances
        .iter()
        .filter(|inst| {
            inst.params[1] == KIND_SEGMENT
                && inst.rect[0] >= rx - 2.0
                && inst.rect[1] >= ry - 2.0
                && inst.rect[0] + inst.rect[2] <= rx + rw + 2.0
                && inst.rect[1] + inst.rect[3] <= ry + rh + 2.0
        })
        .map(|inst| inst.radii)
        .collect();
    (ring.rect, segments)
}

fn set_progress(host: &mut Offscreen, progress: DownloadProgress) {
    host.runtime().update(move |app: &mut App, _: &mut Tx| {
        let active = app.chooser.active.as_mut().expect("active chooser");
        active.download_progress = Some(progress);
    });
    idle(host);
}

fn assert_indeterminate_spinner(host: &Offscreen, context: &str) {
    let tree = host.tree();
    assert!(
        find_by_key(&tree, "chooser-download-ring").is_none(),
        "{context}: must not mount chooser-download-ring"
    );
    assert!(
        has_spinner_dots_under(host, "chooser-download"),
        "{context}: renders indeterminate Spinner"
    );
    let download = find_by_key(&tree, "chooser-download").expect("chooser-download in a11y tree");
    let indicators = all(download, &|n| n["role"] == "progress-indicator");
    assert_eq!(indicators.len(), 1, "{context}: exposes one indicator");
    assert!(
        indicators[0]["range"].is_null(),
        "{context}: indeterminate Spinner exposes no numeric range"
    );
}

fn assert_ring_a11y(host: &Offscreen, expected_percent: f64, expected_value: &str) {
    let tree = host.tree();
    let ring =
        find_by_key(&tree, "chooser-download-ring").expect("chooser-download-ring in a11y tree");
    assert_eq!(ring["role"], "progress-indicator");
    assert_eq!(ring["name"], "Download progress");
    assert_eq!(ring["value"], expected_value);
    assert_eq!(ring["range"], json!([expected_percent, 0.0, 100.0, null]));
    assert!(
        !has_spinner_dots_under(host, "chooser-download"),
        "determinate ring must not render indeterminate Spinner dots"
    );
}

fn assert_invalid_fractions_clamp(
    host: &mut Offscreen,
    base: &DownloadProgress,
    track_count: usize,
    full_count: usize,
) {
    for bad in [f64::NAN, -0.25, f64::NEG_INFINITY, f64::INFINITY] {
        let mut invalid = base.clone();
        invalid.fraction = Some(bad);
        set_progress(host, invalid);
        let tree = host.tree();
        assert_eq!(
            find_by_key(&tree, "chooser-download-ring").expect("ring")["range"],
            json!([0.0, 0.0, 100.0, null]),
            "fraction {bad:?} clamps to 0%"
        );
        let (_, segs) = ring_segments(host);
        assert_eq!(
            segs.len(),
            track_count,
            "fraction {bad:?} paints track only"
        );
        assert!(
            segs.iter().all(|s| s.iter().all(|v| v.is_finite())),
            "segment coordinates stay finite for {bad:?}"
        );
    }
    let mut over = base.clone();
    over.fraction = Some(1.5);
    set_progress(host, over);
    let tree = host.tree();
    assert_eq!(
        find_by_key(&tree, "chooser-download-ring").expect("ring")["range"],
        json!([100.0, 0.0, 100.0, null]),
        "fraction > 1.0 clamps to 100%"
    );
    assert_eq!(
        ring_segments(host).1.len(),
        full_count,
        "fraction > 1.0 paints the same full circle as 1.0"
    );
}

fn partial_http_server(headers: &'static str, first_chunk: Vec<u8>) -> (String, mpsc::Sender<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
    let port = listener.local_addr().expect("local addr").port();
    let (release_tx, release_rx) = mpsc::channel();
    std::thread::spawn(move || {
        if let Ok((mut stream, _)) = listener.accept() {
            let mut buf = [0u8; 1024];
            let _ = stream.read(&mut buf);
            let _ = stream.write_all(headers.as_bytes());
            let _ = stream.write_all(&first_chunk);
            let _ = stream.flush();
            let _ = release_rx.recv();
        }
    });
    (format!("http://127.0.0.1:{port}/sample.bin"), release_tx)
}

#[test]
fn known_size_download_renders_determinate_progress_ring_and_scales_with_fraction() {
    run_chooser(
        "download_progress::known_size_download_renders_determinate_progress_ring_and_scales_with_fraction",
        "",
        open_file_request,
        |mut host, _chosen, _folder| {
            let mut progress = DownloadProgress::for_url("http://127.0.0.1/archive.tar");
            set_progress(&mut host, progress.clone());
            assert_indeterminate_spinner(&host, "initial unknown size");

            // 0%: track only, no arc canvas yet.
            progress.update(0, Some(100));
            set_progress(&mut host, progress.clone());
            assert_ring_a11y(&host, 0.0, "0% downloaded");
            assert!(element_by_key(&host, "chooser-download-ring-track").is_some());
            assert!(element_by_key(&host, "chooser-download-ring-arc").is_none());
            let track_count = ring_segments(&host).1.len();
            assert!(track_count > 0, "track paints circular segments");

            // 50%: clockwise arc from 12 o'clock to 6 o'clock on the right half.
            progress.update(50, Some(100));
            set_progress(&mut host, progress.clone());
            assert_ring_a11y(&host, 50.0, "50% downloaded");
            assert!(element_by_key(&host, "chooser-download-ring-arc").is_some());
            let (rect, half_segments) = ring_segments(&host);
            let half_arc = &half_segments[track_count..];
            let center_x = rect[0] + rect[2] * 0.5;
            assert!(!half_arc.is_empty(), "50% paints arc segments");
            assert!(
                half_arc
                    .iter()
                    .all(|&[ax, _, bx, _]| ax >= center_x - 0.5 && bx >= center_x - 0.5),
                "50% clockwise arc from 12 o'clock stays on the right half"
            );
            assert!(
                half_arc
                    .iter()
                    .any(|&[ax, _, bx, _]| ax > center_x + 1.0 || bx > center_x + 1.0),
                "50% arc sweeps into the right half"
            );

            // 100%: closed full circle covering both halves without 360-degree degeneracy.
            progress.update(100, Some(100));
            set_progress(&mut host, progress.clone());
            assert_ring_a11y(&host, 100.0, "100% downloaded");
            let (rect, full_segments) = ring_segments(&host);
            let full_arc = &full_segments[track_count..];
            let center_x = rect[0] + rect[2] * 0.5;
            assert!(
                full_arc.len() > half_arc.len(),
                "100% arc paints more segments than 50%"
            );
            assert!(
                full_arc
                    .iter()
                    .any(|&[ax, _, bx, _]| ax < center_x - 1.0 || bx < center_x - 1.0),
                "100% arc wraps through the left half"
            );

            assert_invalid_fractions_clamp(&mut host, &progress, track_count, full_segments.len());

            progress.update(4096, None);
            set_progress(&mut host, progress);
            assert_indeterminate_spinner(&host, "reverted to unknown size");
        },
    );
}

#[test]
fn http_url_download_switches_indicator_by_content_length() {
    run_chooser(
        "download_progress::http_url_download_switches_indicator_by_content_length",
        "",
        open_file_request,
        |mut host, _chosen, _folder| {
            // 1. Server with explicit Content-Length pauses halfway: renders determinate ring.
            let half_bytes = 256 * 1024;
            let (known_url, release_known) = partial_http_server(
                "HTTP/1.1 200 OK\r\nContent-Length: 524288\r\n\r\n",
                vec![b'a'; half_bytes],
            );
            let _cancel_known = start_url_download_from_name(&mut host, &known_url);
            let saw_known = host.run_until(PATIENCE, |h| {
                find_by_key(&h.tree(), "chooser-download-ring")
                    .is_some_and(|n| n["value"] == "50% downloaded")
            });
            assert!(
                saw_known,
                "Content-Length download renders chooser-download-ring at 50%"
            );
            assert_ring_a11y(&host, 50.0, "50% downloaded");
            assert!(element_by_key(&host, "chooser-download-ring-arc").is_some());
            press(&mut host, Key::Escape, Mods::default());
            let _ = release_known.send(());

            // 2. Chunked server (no Content-Length) pauses after one chunk: keeps Spinner.
            let mut chunk = format!("{half_bytes:x}\r\n").into_bytes();
            chunk.extend(std::iter::repeat_n(b'b', half_bytes));
            chunk.extend_from_slice(b"\r\n");
            let (unknown_url, release_unknown) = partial_http_server(
                "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n",
                chunk,
            );
            let _cancel_unknown = start_url_download_from_name(&mut host, &unknown_url);
            let saw_unknown = host.run_until(PATIENCE, |h| {
                h.app()
                    .chooser
                    .active
                    .as_ref()
                    .and_then(|a| a.download_progress.as_ref())
                    .and_then(|p| p.status.as_deref())
                    .is_some_and(|s| s.contains("downloaded"))
            });
            assert!(
                saw_unknown,
                "chunked download updates downloaded-size status"
            );
            assert_indeterminate_spinner(&host, "chunked transfer encoding");
            press(&mut host, Key::Escape, Mods::default());
            let _ = release_unknown.send(());
        },
    );
}
