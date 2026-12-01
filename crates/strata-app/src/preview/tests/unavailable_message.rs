// SPDX-License-Identifier: MIT

use rune::Tx;
use strata_core::model::Location;
use strata_preview::{sandbox::PDF_PASSWORD_PROTECTED, sandbox_helper};

use super::{
    MODULE, disable_auto_preview, focus_view,
    provider::{Recorded, install},
    select, space,
};
use crate::{
    App,
    host::offscreen::Offscreen,
    preview::viewer::Viewer,
    test_support::{PATIENCE, fixture, hosted},
};

fn tree_name_count(node: &serde_json::Value, wanted: &str) -> usize {
    let here = usize::from(node["name"].as_str() == Some(wanted));
    let below = node["children"].as_array().map_or(0, |children| {
        children
            .iter()
            .map(|child| tree_name_count(child, wanted))
            .sum()
    });
    here + below
}

fn preview_message_labels(node: &serde_json::Value) -> Option<Vec<String>> {
    if node["key"].as_str() == Some("preview-message") {
        let mut labels = Vec::new();
        collect_labels(node, &mut labels);
        return Some(labels);
    }
    node["children"]
        .as_array()?
        .iter()
        .find_map(preview_message_labels)
}

fn collect_labels(node: &serde_json::Value, out: &mut Vec<String>) {
    if node["role"].as_str() == Some("label")
        && let Some(name) = node["name"].as_str()
    {
        out.push(name.to_owned());
    }
    if let Some(children) = node["children"].as_array() {
        for child in children {
            collect_labels(child, out);
        }
    }
}

fn wait_for_message(host: &mut Offscreen) {
    let shown = host.run_until(PATIENCE, |host| {
        matches!(host.app().preview.viewer, Viewer::Message { .. })
    });
    assert!(shown, "preview failure renders Viewer::Message");
    while host.turn() {}
}

fn preview_image_helper_produces_no_png(path: &std::path::Path) -> bool {
    let out_dir = tempfile::tempdir().expect("preview helper output directory");
    let output = out_dir.path().join("result.png");
    let args = [
        "preview-image".to_owned(),
        path.to_string_lossy().into_owned(),
        output.to_string_lossy().into_owned(),
        "0".to_owned(),
        "software".to_owned(),
    ];
    sandbox_helper::run(&args).is_err() && !output.exists()
}

#[test]
fn render_failed_omits_duplicate_or_blank_detail_and_keeps_distinct_messages() {
    hosted(
        MODULE,
        "unavailable_message::render_failed_omits_duplicate_or_blank_detail_and_keeps_distinct_messages",
        |mut host| {
            let folder = fixture();
            let files = [
                ("a.bin", "Preview unavailable", None, false),
                ("b.bin", "  Preview unavailable  ", None, false),
                ("c.bin", "preview unavailable", None, false),
                ("d.bin", "", None, false),
                ("e.bin", "   ", None, false),
                (
                    "f.bin",
                    "Permission denied",
                    Some("Permission denied"),
                    false,
                ),
                (
                    "g.pdf",
                    PDF_PASSWORD_PROTECTED,
                    Some(PDF_PASSWORD_PROTECTED),
                    true,
                ),
                (
                    "h.bin",
                    "File is too large to preview",
                    Some("File is too large to preview"),
                    false,
                ),
            ];
            for (name, _, _, _) in files {
                std::fs::write(folder.path().join(name), b"\x00\x01\x02\x03").expect("write file");
            }
            host.app().open(Location::local(folder.path()));
            let counted = |host: &Offscreen| host.app().browser().column_entry_counts(0).is_some();
            assert!(host.run_until(PATIENCE, counted));
            while host.turn() {}
            disable_auto_preview(&mut host);

            let provider = Recorded::default();
            install(&mut host, &provider);

            for (idx, (name, message, expected_detail, expected_can_open)) in
                files.into_iter().enumerate()
            {
                let path = Location::local(folder.path().join(name));
                select(&mut host, &path);
                if idx == 0 {
                    focus_view(&mut host);
                    space(&mut host);
                }
                provider.wait_for(&mut host, idx);
                provider.fail(idx, message);
                wait_for_message(&mut host);

                let Viewer::Message {
                    title,
                    detail,
                    can_open,
                } = &host.app().preview.viewer
                else {
                    panic!("expected Viewer::Message for {name}");
                };
                assert_eq!(title, "Preview unavailable", "title for {name}");
                assert_eq!(
                    detail.as_deref(),
                    expected_detail,
                    "detail for {name} (message={message:?})"
                );
                assert_eq!(*can_open, expected_can_open, "can_open for {name}");

                let tree = host.tree();
                assert_eq!(
                    tree_name_count(&tree, "Preview unavailable"),
                    1,
                    "Preview unavailable must appear once for {name} (message={message:?})"
                );
                let labels = preview_message_labels(&tree).expect("preview-message card");
                match expected_detail {
                    None => assert_eq!(
                        labels,
                        vec!["Preview unavailable"],
                        "redundant/blank message must render only heading for {name}"
                    ),
                    Some(expected) => assert_eq!(
                        labels,
                        vec!["Preview unavailable", expected],
                        "distinct message must render heading and detail for {name}"
                    ),
                }
            }

            // Defense in depth: even a directly constructed duplicate Viewer::Message renders once.
            host.runtime().update(|app: &mut App, _: &mut Tx| {
                app.preview.viewer = Viewer::Message {
                    title: "Preview unavailable".into(),
                    detail: Some("Preview unavailable".into()),
                    can_open: false,
                };
            });
            while host.turn() {}
            let tree = host.tree();
            assert_eq!(tree_name_count(&tree, "Preview unavailable"), 1);
            assert_eq!(
                preview_message_labels(&tree).as_deref(),
                Some(&["Preview unavailable".to_owned()][..])
            );
        },
    );
}

#[test]
fn corrupt_and_lying_extension_image_previews_render_single_preview_unavailable_heading() {
    hosted(
        MODULE,
        "unavailable_message::corrupt_and_lying_extension_image_previews_render_single_preview_unavailable_heading",
        |mut host| {
            let folder = fixture();
            let corrupt_png = folder.path().join("corrupt_hdr.png");
            let lying_png = folder.path().join("lying_ext.png");
            std::fs::write(&corrupt_png, b"\x89PNG\r\n\x1a\nbroken").expect("write corrupt png");
            std::fs::write(&lying_png, b"not really a png\n").expect("write lying png");

            for path in [&corrupt_png, &lying_png] {
                assert!(
                    preview_image_helper_produces_no_png(path),
                    "preview-image helper must fail without output for {}",
                    path.display()
                );
            }

            host.app().open(Location::local(folder.path()));
            let counted = |host: &Offscreen| host.app().browser().column_entry_counts(0).is_some();
            assert!(host.run_until(PATIENCE, counted));
            while host.turn() {}
            disable_auto_preview(&mut host);

            let provider = Recorded::default();
            install(&mut host, &provider);

            for (idx, path) in [&corrupt_png, &lying_png].into_iter().enumerate() {
                select(&mut host, &Location::local(path));
                if idx == 0 {
                    focus_view(&mut host);
                    space(&mut host);
                }
                provider.wait_for(&mut host, idx);
                // Browser sandbox preview worker maps missing PNG output to "Preview unavailable".
                provider.fail(idx, "Preview unavailable");
                wait_for_message(&mut host);

                let Viewer::Message {
                    title,
                    detail,
                    can_open,
                } = &host.app().preview.viewer
                else {
                    panic!("expected Viewer::Message for {}", path.display());
                };
                assert_eq!(title, "Preview unavailable");
                assert_eq!(
                    detail.as_deref(),
                    None,
                    "detail must omit duplicate heading for {}",
                    path.display()
                );
                assert!(!can_open);

                let tree = host.tree();
                assert_eq!(
                    tree_name_count(&tree, "Preview unavailable"),
                    1,
                    "Preview unavailable must appear once for {}",
                    path.display()
                );
                assert_eq!(
                    preview_message_labels(&tree).as_deref(),
                    Some(&["Preview unavailable".to_owned()][..]),
                    "preview-message must render a single label for {}",
                    path.display()
                );
            }

            // Secondary viewer fallbacks (rasterized / PDF / route) share Viewer::unavailable.
            let duplicate = Viewer::unavailable(Some("Preview unavailable".into()), false);
            assert!(matches!(
                duplicate,
                Viewer::Message {
                    ref title,
                    detail: None,
                    can_open: false
                } if title == "Preview unavailable"
            ));
            let distinct = Viewer::unavailable(Some("invalid PNG header".into()), false);
            assert!(matches!(
                distinct,
                Viewer::Message {
                    ref title,
                    detail: Some(ref detail),
                    can_open: false
                } if title == "Preview unavailable" && detail == "invalid PNG header"
            ));
        },
    );
}
