// SPDX-License-Identifier: MIT

use strata_core::model::Location;
use strata_preview::{
    sandbox::{self, PDF_PASSWORD_PROTECTED},
    sandbox_helper,
};

use super::{super::viewer, *};
use crate::test_support::view;

fn message_labels(t: &serde_json::Value) -> Vec<String> {
    let msg = view::all(t, &|n| n["key"] == "preview-message")[0];
    view::all(msg, &|n| n["role"] == "label")
        .into_iter()
        .filter_map(|n| n["name"].as_str().map(str::to_owned))
        .collect()
}

hosted_test!(
    unavailable_messages_deduplicate_blank_or_heading_and_verify_corrupt_image_helper,
    |h| {
        let no_sandbox = sandbox::sandbox_unavailable("bwrap was not found");
        let cases = [
            ("a.bin", "Preview unavailable", None, false),
            ("b.bin", "  preview unavailable  ", None, false),
            ("c.bin", "   ", None, false),
            (
                "d.bin",
                "Permission denied",
                Some("Permission denied"),
                false,
            ),
            (
                "e.pdf",
                PDF_PASSWORD_PROTECTED,
                Some(PDF_PASSWORD_PROTECTED),
                true,
            ),
            ("f.pdf", &no_sandbox, Some(&no_sandbox), false),
        ];
        let files: Vec<_> = cases.iter().map(|&(n, _, _, _)| (n, "\x00\x01")).collect();
        let dir = listed_with(&mut h, &files);
        disable_auto_preview(&mut h);

        let p_corrupt = dir.path().join("corrupt.png");
        std::fs::write(&p_corrupt, b"\x89PNG\r\n\x1a\nbroken").unwrap();
        let out_dir = tempfile::tempdir().unwrap();
        let out = out_dir.path().join("result.png");
        let args = [
            "preview-image".into(),
            p_corrupt.to_string_lossy().into_owned(),
            out.to_string_lossy().into_owned(),
            "0".into(),
            "software".into(),
        ];
        assert!(sandbox_helper::run(&args).is_err() && !out.exists());

        let p = Recorded::default();
        install(&mut h, &p);
        for (i, (name, msg, exp_detail, exp_open)) in cases.into_iter().enumerate() {
            select(&mut h, &Location::local(dir.path().join(name)));
            if i == 0 {
                focus_view(&mut h);
                space(&mut h);
            }
            p.wait_for(&mut h, i);
            p.fail(i, msg);
            wait_until(&mut h, |h| {
                matches!(h.app().preview.viewer, Viewer::Message { .. })
            });
            let Viewer::Message {
                title,
                detail,
                can_open,
            } = &h.app().preview.viewer
            else {
                unreachable!()
            };
            assert_eq!(
                (title.as_str(), detail.as_deref(), *can_open),
                ("Preview unavailable", exp_detail, exp_open)
            );
            let t = h.tree();
            let exp: Vec<String> = match exp_detail {
                None => vec!["Preview unavailable".into()],
                Some(d) => vec!["Preview unavailable".into(), d.into()],
            };
            assert_eq!(
                (
                    view::all(&t, &|n| n["name"] == "Preview unavailable").len(),
                    message_labels(&t)
                ),
                (1, exp)
            );
            assert_eq!(
                has_element_key(&h, viewer::DIAGNOSTICS_KEY),
                msg == no_sandbox
            );
        }

        focus_key(&mut h, viewer::DIAGNOSTICS_KEY);
        key(&mut h, Key::Enter);
        wait_until(&mut h, |h| has_element_key(h, "settings-diagnostics-run"));
        assert_eq!(focused_key(&h).as_deref(), Some("settings-nav-diagnostics"));
    }
);
