// SPDX-License-Identifier: MIT

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use serde_json::{Map, Value, json};
use strata_luau::{HostError, HostResult, PluginHostBridge, PluginLoadOptions, PluginManager};
use strata_plugin_ir::{
    BadgeTone, ImageSource, PluginPreviewOutput, PluginSource, PreviewCtx, PreviewFileInfo,
    PreviewViewportCtx, SimplePreview,
};

struct BytesHost {
    bytes: Vec<u8>,
}

impl PluginHostBridge for BytesHost {
    fn file_read_bytes(
        &self,
        _plugin_id: &str,
        _file_path: &str,
        offset: u64,
        len: usize,
    ) -> HostResult<Vec<u8>> {
        let start = usize::try_from(offset).unwrap_or(self.bytes.len());
        if start >= self.bytes.len() {
            return Ok(Vec::new());
        }
        let end = start.saturating_add(len).min(self.bytes.len());
        Ok(self.bytes[start..end].to_vec())
    }

    fn file_read_text(
        &self,
        _plugin_id: &str,
        _file_path: &str,
        _max_bytes: usize,
    ) -> HostResult<String> {
        Err(HostError::InvalidArgument("binary fixture".into()))
    }
}

fn build_farbfeld(width: u32, height: u32, pixels: &[[u16; 4]]) -> Vec<u8> {
    let mut out = Vec::with_capacity(16 + pixels.len() * 8);
    out.extend_from_slice(b"farbfeld");
    out.extend_from_slice(&width.to_be_bytes());
    out.extend_from_slice(&height.to_be_bytes());
    for &[r, g, b, a] in pixels {
        out.extend_from_slice(&r.to_be_bytes());
        out.extend_from_slice(&g.to_be_bytes());
        out.extend_from_slice(&b.to_be_bytes());
        out.extend_from_slice(&a.to_be_bytes());
    }
    out
}

fn load_farbfeld_manager(bytes: Vec<u8>) -> PluginManager {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../data/plugins");
    let host = Arc::new(BytesHost { bytes });
    let mut mgr = PluginManager::new(host);
    let mut overrides = BTreeMap::new();
    overrides.insert(
        "strata.farbfeld-preview".to_owned(),
        PluginLoadOptions {
            enabled: Some(true),
            override_builtin: None,
            config_overrides: Map::new(),
        },
    );
    let errs = mgr.discover_dirs(&[(dir, PluginSource::Bundled)], &overrides);
    assert!(errs.is_empty(), "unexpected manifest errors: {errs:?}");
    mgr
}

fn ff_ctx(name: &str, size: u64, config: Map<String, Value>) -> PreviewCtx {
    PreviewCtx {
        file: PreviewFileInfo {
            path: format!("/fixtures/{name}"),
            name: name.to_owned(),
            stem: name.trim_end_matches(".ff").to_owned(),
            extension: Some("ff".to_owned()),
            mime: "image/x-farbfeld".to_owned(),
            size,
            modified_unix: Some(1_733_500_000),
            is_symlink: false,
        },
        config,
        viewport: PreviewViewportCtx::default(),
    }
}

fn expect_simple(out: PluginPreviewOutput) -> SimplePreview {
    match out {
        PluginPreviewOutput::Simple(simple) => simple,
        other => panic!("expected SimplePreview, got {other:?}"),
    }
}

#[test]
fn farbfeld_decodes_16bit_rgba_and_respects_alpha_mode() {
    // 2x2 image: opaque red, semi-transparent green, blue, transparent white
    let pixels = [
        [0xFFFF, 0x0000, 0x0000, 0xFFFF],
        [0x0000, 0x8080, 0x0000, 0x8000],
        [0x0000, 0x0000, 0xFFFF, 0xFFFF],
        [0xFFFF, 0xFFFF, 0xFFFF, 0x0000],
    ];
    let bytes = build_farbfeld(2, 2, &pixels);
    let mut mgr = load_farbfeld_manager(bytes.clone());

    let ctx = ff_ctx("sample.ff", bytes.len() as u64, Map::new());
    assert!(
        mgr.can_preview("strata.farbfeld-preview", &ctx.file)
            .expect("can_preview")
    );

    let simple = expect_simple(
        mgr.open_preview(
            "strata.farbfeld-preview",
            &ctx,
            Arc::new(AtomicBool::new(false)),
        )
        .expect("preview"),
    );
    let img = simple.image.as_ref().expect("decoded image");
    assert!(img.zoomable);
    match &img.source {
        ImageSource::Rgba {
            width,
            height,
            bytes: rgba,
        } => {
            assert_eq!((*width, *height), (2, 2));
            assert_eq!(
                rgba.as_slice(),
                &[
                    255, 0, 0, 255, // red
                    0, 128, 0, 128, // semi-transparent green
                    0, 0, 255, 255, // blue
                    255, 255, 255, 0, // transparent white
                ]
            );
        }
        other => panic!("expected Rgba output, got {other:?}"),
    }
    assert!(
        simple
            .badges
            .iter()
            .any(|b| b.label == "Alpha" && b.tone == BadgeTone::Success)
    );
    assert!(
        simple
            .info
            .iter()
            .any(|r| r.label == "DIMENSIONS" && r.value == "2 × 2 px")
    );

    // Force opaque mode keeps RGB while forcing alpha = 255.
    let mut opaque_cfg = Map::new();
    opaque_cfg.insert("alpha_mode".into(), json!("opaque"));
    opaque_cfg.insert("show_metadata".into(), json!(false));
    let opaque = expect_simple(
        mgr.open_preview(
            "strata.farbfeld-preview",
            &ff_ctx("sample.ff", bytes.len() as u64, opaque_cfg),
            Arc::new(AtomicBool::new(false)),
        )
        .expect("opaque preview"),
    );
    assert!(opaque.info.is_empty());
    match &opaque.image.expect("opaque image").source {
        ImageSource::Rgba { bytes: rgba, .. } => {
            assert_eq!(rgba[3], 255);
            assert_eq!(rgba[7], 255);
            assert_eq!(rgba[15], 255);
        }
        other => panic!("expected Rgba output, got {other:?}"),
    }
}

#[test]
fn farbfeld_downsamples_large_images_reports_truncation_and_rejects_invalid_magic() {
    // 512x256 opaque image downsampled to max_preview_edge = 256 -> 256x128
    let pixels = vec![[0x4000, 0x8000, 0xC000, 0xFFFF]; 512 * 256];
    let bytes = build_farbfeld(512, 256, &pixels);
    let mut mgr = load_farbfeld_manager(bytes.clone());

    let mut cfg = Map::new();
    cfg.insert("max_preview_edge".into(), json!(256));
    let simple = expect_simple(
        mgr.open_preview(
            "strata.farbfeld-preview",
            &ff_ctx("wide.ff", bytes.len() as u64, cfg),
            Arc::new(AtomicBool::new(false)),
        )
        .expect("downsampled preview"),
    );
    match &simple.image.expect("downsampled image").source {
        ImageSource::Rgba {
            width,
            height,
            bytes: rgba,
        } => {
            assert_eq!((*width, *height), (256, 128));
            assert_eq!(rgba.len(), 256 * 128 * 4);
            assert_eq!(&rgba[0..4], &[0x40, 0x80, 0xC0, 0xFF]);
        }
        other => panic!("expected Rgba output, got {other:?}"),
    }
    assert!(simple.badges.iter().any(|b| b.label == "Downsampled"));
    assert!(simple.badges.iter().any(|b| b.label == "Opaque"));
    assert!(
        simple
            .notices
            .iter()
            .any(|n| n.contains("Downsampled from 512 × 256 to 256 × 128"))
    );

    // Truncated farbfeld renders partial image with a clear notice.
    let truncated_bytes = build_farbfeld(4, 4, &[[0xFFFF, 0x0000, 0x0000, 0xFFFF]; 2]);
    let mut trunc_mgr = load_farbfeld_manager(truncated_bytes.clone());
    let trunc = expect_simple(
        trunc_mgr
            .open_preview(
                "strata.farbfeld-preview",
                &ff_ctx("partial.ff", truncated_bytes.len() as u64, Map::new()),
                Arc::new(AtomicBool::new(false)),
            )
            .expect("truncated preview"),
    );
    assert!(trunc.notices.iter().any(|n| n.contains("partial image")));

    // Non-farbfeld .ff falls back cleanly.
    let mut bad_mgr = load_farbfeld_manager(b"not farbfeld data".to_vec());
    let bad_ctx = ff_ctx("wrong.ff", 17, Map::new());
    assert!(
        !bad_mgr
            .can_preview("strata.farbfeld-preview", &bad_ctx.file)
            .expect("can_preview invalid")
    );
    let out = bad_mgr
        .open_preview(
            "strata.farbfeld-preview",
            &bad_ctx,
            Arc::new(AtomicBool::new(false)),
        )
        .expect("fallback");
    assert_eq!(out, PluginPreviewOutput::Fallback);
}
