// SPDX-License-Identifier: MIT

use std::{
    process::Command,
    sync::{Arc, mpsc},
    thread,
    time::{Duration, Instant},
};

use super::*;
use crate::services::{MediaPreviewSize, ModelPalette, ModelView, file_activity};

#[test]
fn model_metadata_accepts_only_requested_camera_or_supported_thumbnail() {
    let dir = tempfile::tempdir().expect("dir");
    let path = dir.path().join("result.model");
    let max_t = crate::services::model_preview::MAX_MODEL_TRIANGLES + 1;
    let view = ModelView::FrontLeft;
    for format in [
        ModelFormat::Stl,
        ModelFormat::ThreeMf,
        ModelFormat::FreeCad,
        ModelFormat::Gcode,
    ] {
        let render = ModelRender {
            purpose: crate::services::ModelRenderPurpose::Preview,
            format,
            view,
            size: MediaPreviewSize::new(200, 200),
            palette: ModelPalette::default(),
        };
        let is_stl = format == ModelFormat::Stl;
        let mesh = ModelMesh {
            view,
            encoding: if is_stl {
                ModelEncoding::BinaryStl
            } else {
                ModelEncoding::ThreeMf
            },
            triangles: 2,
        };
        let bad_enc = if is_stl {
            ModelEncoding::ThreeMf
        } else {
            ModelEncoding::AsciiStl
        };
        let js = |m: &ModelMesh| serde_json::to_vec(m).expect("j");
        for (val, exp) in [
            (
                js(&mesh),
                matches!(format, ModelFormat::Stl | ModelFormat::ThreeMf).then_some(Some(mesh)),
            ),
            (b"null".to_vec(), (!is_stl).then_some(None)),
            (
                js(&ModelMesh {
                    view: view.step(1),
                    ..mesh
                }),
                None,
            ),
            (
                js(&ModelMesh {
                    triangles: 0,
                    ..mesh
                }),
                None,
            ),
            (
                js(&ModelMesh {
                    triangles: max_t,
                    ..mesh
                }),
                None,
            ),
            (
                js(&ModelMesh {
                    encoding: bad_enc,
                    ..mesh
                }),
                None,
            ),
            (vec![b' '; 257], None),
        ] {
            std::fs::write(&path, &val).expect("w");
            let r = read_mesh(render, &path);
            match exp {
                Some(e) => assert_eq!(r.expect("ok"), e),
                None => assert!(r.is_err(), "{format:?}"),
            }
        }
    }
}

#[test]
fn thumbnail_cancel_and_timeout_return_while_reaping_is_delayed() {
    for cancel in [false, true] {
        let inp = tempfile::tempdir().expect("in");
        let out = Arc::new(super::super::PrivateOutput::create().expect("out"));
        let out_path = out.path().to_owned();
        let src = inp.path().join("model.stl");
        std::fs::write(&src, b"fixture").expect("w");
        let hold = Arc::new(file_activity::hold([src], || {}).expect("hold"));
        let mut cmd = Command::new("sh");
        cmd.args([
            "-c",
            "printf '{\"child-pid\": %s}\n' \"$$\" >&2; exec sleep 60",
        ]);
        let renderer = super::super::spawn_renderer(&mut cmd).expect("spawn");
        let tok = super::super::Cancellation::default();
        if cancel {
            tok.cancel();
        }
        let (rel, delayed) = mpsc::channel();
        let (tx, rx) = mpsc::channel();
        let fg = thread::spawn(move || {
            let r = wait_with_reaper(
                renderer,
                &tok,
                Duration::ZERO,
                &mut || {},
                (out, hold),
                move || {
                    let _ = delayed.recv();
                },
            );
            let _ = tx.send(r);
        });
        let res = rx.recv_timeout(Duration::from_secs(2));
        let retained = (out_path.exists(), file_activity::in_use_within(inp.path()));
        let _ = rel.send(());
        fg.join().expect("fg");

        let exp = if cancel {
            "Preview cancelled"
        } else {
            "The preview renderer timed out"
        };
        assert!(res.expect("ret").expect_err("err") == exp && retained == (true, true));
        let dl = Instant::now() + Duration::from_secs(2);
        while out_path.exists() || file_activity::in_use_within(inp.path()) {
            assert!(Instant::now() < dl, "cleanup deadline");
            thread::sleep(Duration::from_millis(5));
        }
    }
}
