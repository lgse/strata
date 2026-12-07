// SPDX-License-Identifier: MIT

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};

use serde_json::{Map, Value, json};
use strata_luau::{
    HostError, HostResult, PluginHostBridge, PluginLoadOptions, PluginManager, ProcessRunOutput,
    ProcessRunRequest,
};
use strata_plugin_ir::{
    BadgeTone, ImageSource, PluginPreviewOutput, PluginSource, PreviewCtx, PreviewFileInfo,
    PreviewViewportCtx, SimplePreview,
};

type ProcessHandler = Box<dyn Fn(&ProcessRunRequest) -> HostResult<ProcessRunOutput> + Send + Sync>;

struct FarbfeldHost {
    bytes: Vec<u8>,
    process_handler: Option<ProcessHandler>,
    calls: Mutex<Vec<ProcessRunRequest>>,
}

impl FarbfeldHost {
    fn new(bytes: Vec<u8>) -> Self {
        Self {
            bytes,
            process_handler: None,
            calls: Mutex::new(Vec::new()),
        }
    }

    fn with_process(
        mut self,
        handler: impl Fn(&ProcessRunRequest) -> HostResult<ProcessRunOutput> + Send + Sync + 'static,
    ) -> Self {
        self.process_handler = Some(Box::new(handler));
        self
    }

    fn calls(&self) -> Vec<ProcessRunRequest> {
        self.calls
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }
}

impl PluginHostBridge for FarbfeldHost {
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

    fn process_run(
        &self,
        _plugin_id: &str,
        request: ProcessRunRequest,
    ) -> HostResult<ProcessRunOutput> {
        self.calls
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(request.clone());
        match &self.process_handler {
            Some(handler) => handler(&request),
            None => Err(HostError::Unsupported("process_run".into())),
        }
    }
}

fn build_farbfeld_header(width: u32, height: u32) -> Vec<u8> {
    let mut out = Vec::with_capacity(16);
    out.extend_from_slice(b"farbfeld");
    out.extend_from_slice(&width.to_be_bytes());
    out.extend_from_slice(&height.to_be_bytes());
    out
}

fn minimal_png_bytes() -> Vec<u8> {
    vec![
        0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, b'I', b'H', b'D',
        b'R', 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1F,
        0x15, 0xC4, 0x89,
    ]
}

fn load_farbfeld_manager(host: Arc<FarbfeldHost>) -> PluginManager {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../data/plugins");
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
fn farbfeld_uses_sandboxed_magick_thumbnail_with_binary_stdout_and_alpha_option() {
    let mut bytes = build_farbfeld_header(1920, 1080);
    bytes.extend_from_slice(&[0_u8; 32]);
    let fake_png = minimal_png_bytes();
    let png_for_mock = fake_png.clone();

    let host = Arc::new(FarbfeldHost::new(bytes.clone()).with_process(move |req| {
        assert_eq!(req.program, "magick");
        assert!(req.binary, "expected binary=true for PNG stdout");
        assert_eq!(
            req.args.first().map(String::as_str),
            Some("farbfeld:{file}")
        );
        assert_eq!(req.args.last().map(String::as_str), Some("png:-"));
        Ok(ProcessRunOutput {
            exit_code: 0,
            stdout: String::new(),
            stdout_bytes: Some(png_for_mock.clone()),
            stderr: String::new(),
            timed_out: false,
        })
    }));
    let mut mgr = load_farbfeld_manager(Arc::clone(&host));

    let ctx = ff_ctx("hero.ff", 16 + 1920 * 1080 * 8, Map::new());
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

    let img = simple.image.as_ref().expect("thumbnail image");
    assert!(img.zoomable);
    assert_eq!(img.source, ImageSource::PngBytes(fake_png.clone()));
    assert!(simple.badges.iter().any(|b| b.label == "magick"));
    assert!(simple.badges.iter().any(|b| b.label == "Thumbnail"));
    assert!(
        simple
            .info
            .iter()
            .any(|r| r.label == "DIMENSIONS" && r.value == "1920 × 1080 px")
    );
    assert!(
        simple
            .info
            .iter()
            .any(|r| r.label == "DECODER" && r.value == "magick (sandboxed)")
    );

    // Opaque alpha mode passes `-alpha off` and respects `max_preview_edge` & `show_metadata = false`.
    let mut opaque_cfg = Map::new();
    opaque_cfg.insert("alpha_mode".into(), json!("opaque"));
    opaque_cfg.insert("max_preview_edge".into(), json!(512));
    opaque_cfg.insert("show_metadata".into(), json!(false));
    let opaque = expect_simple(
        mgr.open_preview(
            "strata.farbfeld-preview",
            &ff_ctx("hero.ff", 16 + 1920 * 1080 * 8, opaque_cfg),
            Arc::new(AtomicBool::new(false)),
        )
        .expect("opaque preview"),
    );
    assert!(opaque.info.is_empty());
    assert!(
        opaque
            .badges
            .iter()
            .any(|b| b.label == "Opaque view" && b.tone == BadgeTone::Warning)
    );
    let calls = host.calls();
    let second = calls.last().expect("second magick call");
    assert!(second.args.windows(2).any(|w| w == ["-alpha", "off"]));
    assert!(
        second
            .args
            .windows(2)
            .any(|w| w == ["-thumbnail", "512x512>"])
    );
}

#[test]
fn farbfeld_falls_back_to_ff2png_metadata_only_and_rejects_invalid_magic() {
    let mut bytes = build_farbfeld_header(4, 4);
    bytes.extend_from_slice(&[0xFF_u8; 4 * 4 * 8]);
    let fake_png = minimal_png_bytes();
    let png_for_mock = fake_png.clone();
    let expected_stdin = bytes.clone();

    // magick/convert unavailable -> falls back to ff2png with binary stdin
    let host = Arc::new(FarbfeldHost::new(bytes.clone()).with_process(move |req| {
        if req.program == "ff2png" {
            assert!(req.binary);
            assert_eq!(req.stdin_bytes.as_deref(), Some(expected_stdin.as_slice()));
            Ok(ProcessRunOutput {
                exit_code: 0,
                stdout: String::new(),
                stdout_bytes: Some(png_for_mock.clone()),
                stderr: String::new(),
                timed_out: false,
            })
        } else {
            Err(HostError::NotFound(req.program.clone()))
        }
    }));
    let mut mgr = load_farbfeld_manager(host);
    let ff2png_out = expect_simple(
        mgr.open_preview(
            "strata.farbfeld-preview",
            &ff_ctx("icon.ff", bytes.len() as u64, Map::new()),
            Arc::new(AtomicBool::new(false)),
        )
        .expect("ff2png fallback"),
    );
    assert_eq!(
        ff2png_out.image.expect("ff2png image").source,
        ImageSource::PngBytes(fake_png)
    );
    assert!(ff2png_out.badges.iter().any(|b| b.label == "ff2png"));

    // No external decoder available -> clean metadata-only card with notice
    let no_tool_host = Arc::new(FarbfeldHost::new(bytes.clone()));
    let mut no_tool_mgr = load_farbfeld_manager(no_tool_host);
    let meta_only = expect_simple(
        no_tool_mgr
            .open_preview(
                "strata.farbfeld-preview",
                &ff_ctx("icon.ff", bytes.len() as u64, Map::new()),
                Arc::new(AtomicBool::new(false)),
            )
            .expect("metadata only fallback"),
    );
    assert!(meta_only.image.is_none());
    assert!(
        meta_only
            .notices
            .iter()
            .any(|n| n.contains("ImageMagick") && n.contains("ff2png"))
    );

    // Invalid magic falls through cleanly to Strata's next handler
    let bad_host = Arc::new(FarbfeldHost::new(b"not farbfeld data".to_vec()));
    let mut bad_mgr = load_farbfeld_manager(bad_host);
    let bad_ctx = ff_ctx("wrong.ff", 17, Map::new());
    assert!(
        !bad_mgr
            .can_preview("strata.farbfeld-preview", &bad_ctx.file)
            .expect("can_preview invalid")
    );
    assert_eq!(
        bad_mgr
            .open_preview(
                "strata.farbfeld-preview",
                &bad_ctx,
                Arc::new(AtomicBool::new(false)),
            )
            .expect("fallback"),
        PluginPreviewOutput::Fallback
    );
}
