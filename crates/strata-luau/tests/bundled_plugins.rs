// SPDX-License-Identifier: MIT

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};

use serde_json::{Map, Value, json};
use strata_luau::{
    HostError, HostResult, PluginHostBridge, PluginLoadOptions, PluginManager, ProcessRunOutput,
    ProcessRunRequest, ThemeInfo,
};
use strata_plugin_ir::{
    BadgeTone, CanvasOp, Capability, ImageSource, PanelCtx, PluginFindStatus, PluginHealth,
    PluginKind, PluginPreviewOutput, PluginSource, PreviewCtx, PreviewFileInfo, SimplePreview,
    ViewNode,
};

fn bundled_plugins_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../data/plugins")
}

fn file_info(name: &str, mime: &str, size: u64) -> PreviewFileInfo {
    PreviewFileInfo {
        path: format!("/fixtures/{name}"),
        name: name.to_owned(),
        stem: name.split('.').next().unwrap_or(name).to_owned(),
        extension: name.rsplit_once('.').map(|(_, ext)| ext.to_owned()),
        mime: mime.to_owned(),
        size,
        modified_unix: Some(1_735_689_600),
        is_symlink: false,
    }
}

fn preview_ctx(file: PreviewFileInfo, config: Map<String, Value>) -> PreviewCtx {
    PreviewCtx {
        file,
        config,
        ..PreviewCtx::default()
    }
}

fn no_cancel() -> Arc<AtomicBool> {
    Arc::new(AtomicBool::new(false))
}

type ProcessHandler = Box<dyn Fn(&ProcessRunRequest) -> HostResult<ProcessRunOutput> + Send + Sync>;

struct FixtureHost {
    bytes: Vec<u8>,
    clipboard: Mutex<Vec<String>>,
    process_calls: Mutex<Vec<ProcessRunRequest>>,
    process_handler: Option<ProcessHandler>,
    theme: ThemeInfo,
}

impl FixtureHost {
    fn new(bytes: Vec<u8>) -> Self {
        Self {
            bytes,
            clipboard: Mutex::new(Vec::new()),
            process_calls: Mutex::new(Vec::new()),
            process_handler: None,
            theme: ThemeInfo::default(),
        }
    }

    fn with_process(
        mut self,
        handler: impl Fn(&ProcessRunRequest) -> HostResult<ProcessRunOutput> + Send + Sync + 'static,
    ) -> Self {
        self.process_handler = Some(Box::new(handler));
        self
    }

    fn with_theme(mut self, theme: ThemeInfo) -> Self {
        self.theme = theme;
        self
    }

    fn clipboard_entries(&self) -> Vec<String> {
        self.clipboard
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    fn recorded_processes(&self) -> Vec<ProcessRunRequest> {
        self.process_calls
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }
}

impl PluginHostBridge for FixtureHost {
    fn file_read_text(
        &self,
        _plugin_id: &str,
        _file_path: &str,
        max_bytes: usize,
    ) -> HostResult<String> {
        let len = self.bytes.len().min(max_bytes);
        Ok(String::from_utf8_lossy(&self.bytes[..len]).into_owned())
    }

    fn file_read_bytes(
        &self,
        _plugin_id: &str,
        _file_path: &str,
        offset: u64,
        len: usize,
    ) -> HostResult<Vec<u8>> {
        let start = (offset as usize).min(self.bytes.len());
        let end = start.saturating_add(len).min(self.bytes.len());
        Ok(self.bytes[start..end].to_vec())
    }

    fn clipboard_copy(&self, _plugin_id: &str, text: &str) -> HostResult<()> {
        self.clipboard
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(text.to_owned());
        Ok(())
    }

    fn process_run(
        &self,
        _plugin_id: &str,
        request: ProcessRunRequest,
    ) -> HostResult<ProcessRunOutput> {
        self.process_calls
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(request.clone());
        match &self.process_handler {
            Some(handler) => handler(&request),
            None => Err(HostError::Unsupported("process_run".to_owned())),
        }
    }

    fn theme_info(&self) -> ThemeInfo {
        self.theme.clone()
    }
}

fn enable_all_options() -> BTreeMap<String, PluginLoadOptions> {
    [
        "strata.font-preview",
        "strata.farbfeld-preview",
        "strata.cert-preview",
        "strata.git-status",
        "strata.hex-inspector",
        "strata.sqlite-preview",
        "strata.tailscale-sftp",
    ]
    .into_iter()
    .map(|id| {
        (
            id.to_owned(),
            PluginLoadOptions {
                enabled: Some(true),
                override_builtin: None,
                config_overrides: Map::new(),
            },
        )
    })
    .collect()
}

fn load_bundled_manager(host: Arc<dyn PluginHostBridge>) -> PluginManager {
    let mut manager = PluginManager::new(host);
    let errors = manager.discover_dirs(
        &[(bundled_plugins_root(), PluginSource::Bundled)],
        &enable_all_options(),
    );
    assert!(errors.is_empty(), "bundled discovery errors: {errors:?}");
    manager
}

fn collect_code_blocks<'a>(node: &'a ViewNode, out: &mut Vec<(&'a str, Option<&'a str>)>) {
    match node {
        ViewNode::CodeBlock { code, language, .. } => {
            out.push((code.as_str(), language.as_deref()));
        }
        ViewNode::Row { children, .. }
        | ViewNode::Col { children, .. }
        | ViewNode::Stack { children, .. }
        | ViewNode::Box { children, .. }
        | ViewNode::Scroll { children, .. }
        | ViewNode::Grid { children, .. } => {
            for child in children {
                collect_code_blocks(child, out);
            }
        }
        _ => {}
    }
}

fn first_code_block(node: &ViewNode) -> (&str, Option<&str>) {
    let mut blocks = Vec::new();
    collect_code_blocks(node, &mut blocks);
    blocks
        .into_iter()
        .next()
        .expect("expected at least one CodeBlock in panel")
}

fn collect_texts<'a>(node: &'a ViewNode, out: &mut Vec<&'a str>) {
    match node {
        ViewNode::Text { text, .. } => out.push(text.as_str()),
        ViewNode::Badge { label, .. } => out.push(label.as_str()),
        ViewNode::InfoRow { label, value, .. } => {
            out.push(label.as_str());
            out.push(value.as_str());
        }
        ViewNode::Row { children, .. }
        | ViewNode::Col { children, .. }
        | ViewNode::Stack { children, .. }
        | ViewNode::Box { children, .. }
        | ViewNode::Scroll { children, .. }
        | ViewNode::Grid { children, .. } => {
            for child in children {
                collect_texts(child, out);
            }
        }
        _ => {}
    }
}

fn find_selectable_text_by_key<'a>(
    node: &'a ViewNode,
    target_key: &str,
) -> Option<(&'a str, bool)> {
    match node {
        ViewNode::Text {
            props,
            text,
            selectable,
            ..
        } if props.events.key.as_deref() == Some(target_key) => Some((text.as_str(), *selectable)),
        ViewNode::Row { children, .. }
        | ViewNode::Col { children, .. }
        | ViewNode::Stack { children, .. }
        | ViewNode::Box { children, .. }
        | ViewNode::Scroll { children, .. }
        | ViewNode::Grid { children, .. } => children
            .iter()
            .find_map(|child| find_selectable_text_by_key(child, target_key)),
        _ => None,
    }
}

fn find_canvas(node: &ViewNode) -> Option<&[CanvasOp]> {
    match node {
        ViewNode::Canvas { ops, .. } => Some(ops.as_slice()),
        ViewNode::Row { children, .. }
        | ViewNode::Col { children, .. }
        | ViewNode::Stack { children, .. }
        | ViewNode::Box { children, .. }
        | ViewNode::Scroll { children, .. }
        | ViewNode::Grid { children, .. } => children.iter().find_map(find_canvas),
        _ => None,
    }
}

fn find_dropdown(node: &ViewNode) -> Option<(&str, Vec<&str>)> {
    match node {
        ViewNode::Dropdown { value, options, .. } => Some((
            value.as_str(),
            options.iter().map(|o| o.value.as_str()).collect(),
        )),
        ViewNode::Row { children, .. }
        | ViewNode::Col { children, .. }
        | ViewNode::Stack { children, .. }
        | ViewNode::Box { children, .. }
        | ViewNode::Scroll { children, .. }
        | ViewNode::Grid { children, .. } => children.iter().find_map(find_dropdown),
        _ => None,
    }
}

fn find_button_disabled(node: &ViewNode, target_label: &str) -> Option<bool> {
    match node {
        ViewNode::Button {
            label: Some(label),
            disabled,
            ..
        } if label == target_label => Some(*disabled),
        ViewNode::Row { children, .. }
        | ViewNode::Col { children, .. }
        | ViewNode::Stack { children, .. }
        | ViewNode::Box { children, .. }
        | ViewNode::Scroll { children, .. }
        | ViewNode::Grid { children, .. } => children
            .iter()
            .find_map(|c| find_button_disabled(c, target_label)),
        _ => None,
    }
}

fn expect_simple(out: PluginPreviewOutput) -> SimplePreview {
    match out {
        PluginPreviewOutput::Simple(simple) => simple,
        other => panic!("expected Simple preview, got {other:?}"),
    }
}

fn build_synthetic_sfnt(magic: u32) -> Vec<u8> {
    let tables: [(&[u8; 4], Vec<u8>); 4] = [
        (b"head", build_head_table(1000, -100, -250, 900, 850)),
        (b"hhea", build_hhea_table(800, -200, 50)),
        (b"maxp", build_maxp_table(256)),
        (
            b"name",
            build_name_table(&[
                (1, "Strata Sans"),
                (2, "Regular"),
                (4, "Strata Sans Regular"),
                (5, "Version 2.1"),
            ]),
        ),
    ];

    let mut out = Vec::new();
    out.extend_from_slice(&magic.to_be_bytes());
    out.extend_from_slice(&(tables.len() as u16).to_be_bytes());
    out.extend_from_slice(&64_u16.to_be_bytes());
    out.extend_from_slice(&2_u16.to_be_bytes());
    out.extend_from_slice(&0_u16.to_be_bytes());

    let mut offset = (12 + tables.len() * 16) as u32;
    for (tag, data) in &tables {
        out.extend_from_slice(*tag);
        out.extend_from_slice(&0_u32.to_be_bytes());
        out.extend_from_slice(&offset.to_be_bytes());
        out.extend_from_slice(&(data.len() as u32).to_be_bytes());
        offset += data.len() as u32;
    }
    for (_, data) in &tables {
        out.extend_from_slice(data);
    }
    out
}

fn build_head_table(upm: u16, x_min: i16, y_min: i16, x_max: i16, y_max: i16) -> Vec<u8> {
    let mut buf = vec![0_u8; 54];
    buf[0..4].copy_from_slice(&0x0001_0000_u32.to_be_bytes());
    buf[4..8].copy_from_slice(&0x0002_0000_u32.to_be_bytes());
    buf[18..20].copy_from_slice(&upm.to_be_bytes());
    buf[36..38].copy_from_slice(&x_min.to_be_bytes());
    buf[38..40].copy_from_slice(&y_min.to_be_bytes());
    buf[40..42].copy_from_slice(&x_max.to_be_bytes());
    buf[42..44].copy_from_slice(&y_max.to_be_bytes());
    buf
}

fn build_hhea_table(ascender: i16, descender: i16, line_gap: i16) -> Vec<u8> {
    let mut buf = vec![0_u8; 36];
    buf[0..4].copy_from_slice(&0x0001_0000_u32.to_be_bytes());
    buf[4..6].copy_from_slice(&ascender.to_be_bytes());
    buf[6..8].copy_from_slice(&descender.to_be_bytes());
    buf[8..10].copy_from_slice(&line_gap.to_be_bytes());
    buf
}

fn build_maxp_table(num_glyphs: u16) -> Vec<u8> {
    let mut buf = vec![0_u8; 6];
    buf[0..4].copy_from_slice(&0x0001_0000_u32.to_be_bytes());
    buf[4..6].copy_from_slice(&num_glyphs.to_be_bytes());
    buf
}

fn build_name_table(entries: &[(u16, &str)]) -> Vec<u8> {
    let storage_offset = (6 + entries.len() * 12) as u16;
    let mut table = Vec::new();
    table.extend_from_slice(&0_u16.to_be_bytes());
    table.extend_from_slice(&(entries.len() as u16).to_be_bytes());
    table.extend_from_slice(&storage_offset.to_be_bytes());

    let mut strings = Vec::new();
    for &(name_id, text) in entries {
        let encoded: Vec<u8> = text.encode_utf16().flat_map(u16::to_be_bytes).collect();
        let str_off = strings.len() as u16;
        let str_len = encoded.len() as u16;
        strings.extend_from_slice(&encoded);

        table.extend_from_slice(&3_u16.to_be_bytes());
        table.extend_from_slice(&1_u16.to_be_bytes());
        table.extend_from_slice(&0x0409_u16.to_be_bytes());
        table.extend_from_slice(&name_id.to_be_bytes());
        table.extend_from_slice(&str_len.to_be_bytes());
        table.extend_from_slice(&str_off.to_be_bytes());
    }
    table.extend_from_slice(&strings);
    table
}

fn build_synthetic_woff2() -> Vec<u8> {
    let mut buf = vec![0_u8; 48];
    buf[0..4].copy_from_slice(b"wOF2");
    buf[4..8].copy_from_slice(b"OTTO");
    buf[12..14].copy_from_slice(&9_u16.to_be_bytes());
    buf[16..20].copy_from_slice(&32_768_u32.to_be_bytes());
    buf[24..26].copy_from_slice(&1_u16.to_be_bytes());
    buf[26..28].copy_from_slice(&0_u16.to_be_bytes());
    buf
}

fn build_synthetic_der_cert() -> Vec<u8> {
    // Minimal valid ASN.1 DER X.509 v3: SEQUENCE -> TBS SEQUENCE -> [0] INTEGER 2 (v3).
    vec![
        0x30, 0x09, 0x30, 0x07, 0xA0, 0x03, 0x02, 0x01, 0x02, 0x02, 0x00,
    ]
}

fn build_synthetic_pem_cert() -> Vec<u8> {
    b"-----BEGIN CERTIFICATE-----\nMAkwB6ADAgECAgA=\n-----END CERTIFICATE-----\n".to_vec()
}

fn build_synthetic_sqlite_header() -> Vec<u8> {
    let mut buf = vec![0_u8; 100];
    buf[0..16].copy_from_slice(b"SQLite format 3\0");
    buf[16..18].copy_from_slice(&4096_u16.to_be_bytes());
    buf[18] = 2; // WAL
    buf[19] = 2;
    buf[28..32].copy_from_slice(&12_u32.to_be_bytes());
    buf[44..48].copy_from_slice(&4_u32.to_be_bytes());
    buf[56..60].copy_from_slice(&1_u32.to_be_bytes()); // UTF-8
    buf[60..64].copy_from_slice(&7_u32.to_be_bytes());
    buf[96..100].copy_from_slice(&3_045_001_u32.to_be_bytes()); // 3.45.1
    buf
}

fn mock_sqlite_host(header: Vec<u8>) -> Arc<FixtureHost> {
    Arc::new(FixtureHost::new(header).with_process(|req| {
        assert_eq!(req.program, "sqlite3");
        assert!(req.args.iter().any(|a| a == "-readonly"));
        assert!(req.args.iter().any(|a| a == "-json"));
        let sql = req.args.last().map(String::as_str).unwrap_or("");
        let stdout = if sql.contains("sqlite_master") {
            r#"[
                {"name":"users","type":"table","sql":"CREATE TABLE users (id INTEGER PRIMARY KEY, name TEXT, bio TEXT)"},
                {"name":"posts","type":"table","sql":"CREATE TABLE posts (id INTEGER PRIMARY KEY, title TEXT)"}
            ]"#
            .to_owned()
        } else if sql.contains("\"users\"") && sql.contains("OFFSET 10") {
            r#"[{"id":11,"name":"PageTwoUser","bio":"hello"}]"#.to_owned()
        } else if sql.contains("\"users\"") {
            let mut rows = Vec::new();
            for i in 1..=11 {
                let rowid_part = if sql.contains("rowid") {
                    format!(r#""rowid":{i},"#)
                } else {
                    String::new()
                };
                rows.push(format!(
                    r#"{{{rowid_part}"id":{i},"name":"Alice{i}","bio":null}}"#
                ));
            }
            format!("[{}]", rows.join(","))
        } else if sql.contains("\"posts\"") {
            r#"[{"id":100,"title":"Hello Strata"}]"#.to_owned()
        } else {
            "[]".to_owned()
        };
        Ok(ProcessRunOutput {
            exit_code: 0,
            stdout,
            stdout_bytes: None,
            stderr: String::new(),
            timed_out: false,
        })
    }))
}

#[test]
fn discovers_and_validates_all_bundled_plugins() {
    let host = Arc::new(FixtureHost::new(Vec::new()));
    let mut default_mgr = PluginManager::new(Arc::clone(&host) as Arc<dyn PluginHostBridge>);
    let errs = default_mgr.discover_dirs(
        &[(bundled_plugins_root(), PluginSource::Bundled)],
        &BTreeMap::new(),
    );
    assert!(errs.is_empty(), "unexpected manifest errors: {errs:?}");
    let default_descs = default_mgr.descriptors();
    assert_eq!(default_descs.len(), 7);
    for desc in &default_descs {
        assert_eq!(desc.source, PluginSource::Bundled);
        assert!(!desc.override_builtin);
        assert!(!desc.manifest.settings_schema.is_empty());
        if desc.manifest.id == "strata.git-status" {
            assert_eq!(desc.health, PluginHealth::Active);
            assert_eq!(desc.manifest.api_version, 2);
            assert!(desc.manifest.default_enabled);
            assert!(desc.enabled);
            assert_eq!(desc.manifest.kinds, vec![PluginKind::Annotations]);
            assert_eq!(desc.manifest.capabilities, vec![Capability::Process]);
        } else if desc.manifest.id == "strata.tailscale-sftp" {
            assert_eq!(desc.health, PluginHealth::Disabled);
            assert_eq!(desc.manifest.api_version, 3);
            assert!(!desc.manifest.default_enabled);
            assert!(!desc.enabled);
            assert_eq!(desc.manifest.kinds, vec![PluginKind::Sidebar]);
            assert_eq!(
                desc.manifest.capabilities,
                vec![Capability::UnixHttp, Capability::Clipboard]
            );
        } else {
            assert_eq!(desc.health, PluginHealth::Disabled);
            assert_eq!(desc.manifest.api_version, 1);
            assert!(!desc.manifest.default_enabled);
            assert!(!desc.enabled);
            assert_eq!(desc.manifest.kinds, vec![PluginKind::Preview]);
        }
    }

    let active_mgr = load_bundled_manager(host);
    let loaded_ids: Vec<String> = active_mgr
        .descriptors()
        .into_iter()
        .map(|d| {
            assert_eq!(
                d.health,
                PluginHealth::Active,
                "plugin {} failed to load: {:?}",
                d.manifest.id,
                d.health
            );
            d.manifest.id
        })
        .collect();
    assert_eq!(
        loaded_ids,
        [
            "strata.cert-preview",
            "strata.farbfeld-preview",
            "strata.font-preview",
            "strata.git-status",
            "strata.hex-inspector",
            "strata.sqlite-preview",
            "strata.tailscale-sftp",
        ]
    );

    assert_eq!(
        active_mgr.matching_plugins(&file_info("sprite.ff", "image/x-farbfeld", 1024)),
        vec!["strata.farbfeld-preview"]
    );

    assert_eq!(
        active_mgr.matching_plugins(&file_info("inter.ttf", "font/ttf", 1024)),
        vec!["strata.font-preview"]
    );
    assert_eq!(
        active_mgr.matching_plugins(&file_info("site.crt", "application/pkix-cert", 512)),
        vec!["strata.cert-preview"]
    );
    assert_eq!(
        active_mgr.matching_plugins(&file_info("firmware.bin", "application/octet-stream", 4096)),
        vec!["strata.hex-inspector"]
    );
    assert_eq!(
        active_mgr.matching_plugins(&file_info("app.sqlite3", "application/vnd.sqlite3", 8192)),
        vec!["strata.sqlite-preview"]
    );
}

#[test]
fn font_preview_parses_sfnt_with_fallback_rgba_and_magick_png() {
    let ttf = build_synthetic_sfnt(0x0001_0000);
    let file = file_info("strata-sans.ttf", "font/ttf", ttf.len() as u64);

    let mut mgr = load_bundled_manager(Arc::new(FixtureHost::new(ttf.clone())));
    let simple = expect_simple(
        mgr.open_preview(
            "strata.font-preview",
            &preview_ctx(file.clone(), Map::new()),
            no_cancel(),
        )
        .expect("font preview"),
    );
    assert!(simple.badges.iter().any(|b| b.label == "TrueType"));
    assert!(simple.badges.iter().any(|b| b.label == "Regular"));
    assert!(
        simple
            .info
            .iter()
            .any(|row| row.label == "FAMILY" && row.value == "Strata Sans")
    );
    assert!(
        simple
            .info
            .iter()
            .any(|row| row.label == "GLYPHS" && row.value == "256")
    );
    assert!(
        simple
            .info
            .iter()
            .any(|row| row.label == "UNITS / EM" && row.value == "1000")
    );
    match simple.image.expect("RGBA fallback expected").source {
        ImageSource::Rgba {
            width,
            height,
            bytes,
        } => {
            assert_eq!((width, height), (360, 132));
            assert_eq!(bytes.len(), (width * height * 4) as usize);
        }
        other => panic!("expected Rgba fallback, got {other:?}"),
    }

    let host_magick = Arc::new(FixtureHost::new(ttf).with_process(|req| {
        if req.program == "magick" {
            Ok(ProcessRunOutput {
                exit_code: 0,
                stdout: "data:image/png;base64,iVBORw0KGgo=".to_owned(),
                stdout_bytes: None,
                stderr: String::new(),
                timed_out: false,
            })
        } else {
            Err(HostError::Unsupported(req.program.clone()))
        }
    }));
    let mut mgr_magick = load_bundled_manager(host_magick);
    let magick_simple = expect_simple(
        mgr_magick
            .open_preview(
                "strata.font-preview",
                &preview_ctx(file.clone(), Map::new()),
                no_cancel(),
            )
            .expect("magick preview"),
    );
    match magick_simple.image.expect("PNG image expected").source {
        ImageSource::PngBytes(bytes) => assert_eq!(&bytes[..4], b"\x89PNG"),
        other => panic!("expected PngBytes, got {other:?}"),
    }

    let mut cfg = Map::new();
    cfg.insert("render_mode".into(), json!("metadata_only"));
    cfg.insert("show_metrics".into(), json!(false));
    let meta_only = expect_simple(
        mgr_magick
            .open_preview("strata.font-preview", &preview_ctx(file, cfg), no_cancel())
            .expect("metadata_only preview"),
    );
    assert!(meta_only.image.is_none());
    assert!(!meta_only.info.iter().any(|row| row.label == "GLYPHS"));
}

#[test]
fn font_preview_handles_otf_woff2_and_malformed_input() {
    let otf = build_synthetic_sfnt(0x4F54_544F); // OTTO
    let mut mgr_otf = load_bundled_manager(Arc::new(FixtureHost::new(otf.clone())));
    let otf_simple = expect_simple(
        mgr_otf
            .open_preview(
                "strata.font-preview",
                &preview_ctx(
                    file_info("display.otf", "font/otf", otf.len() as u64),
                    Map::new(),
                ),
                no_cancel(),
            )
            .expect("otf preview"),
    );
    assert!(otf_simple.badges.iter().any(|b| b.label == "OpenType CFF"));

    let woff2 = build_synthetic_woff2();
    let mut mgr_woff2 = load_bundled_manager(Arc::new(FixtureHost::new(woff2.clone())));
    let woff2_simple = expect_simple(
        mgr_woff2
            .open_preview(
                "strata.font-preview",
                &preview_ctx(
                    file_info("icons.woff2", "font/woff2", woff2.len() as u64),
                    Map::new(),
                ),
                no_cancel(),
            )
            .expect("woff2 preview"),
    );
    assert!(woff2_simple.badges.iter().any(|b| b.label == "WOFF2"));
    assert!(
        woff2_simple
            .badges
            .iter()
            .any(|b| b.label == "OpenType CFF")
    );

    let mut mgr_bad = load_bundled_manager(Arc::new(FixtureHost::new(b"not a font".to_vec())));
    let fallback = mgr_bad
        .open_preview(
            "strata.font-preview",
            &preview_ctx(file_info("broken.ttf", "font/ttf", 10), Map::new()),
            no_cancel(),
        )
        .expect("malformed font fallback");
    assert_eq!(fallback, PluginPreviewOutput::Fallback);
}

#[test]
fn cert_preview_parses_openssl_and_copies_fingerprint() {
    let pem_bytes = build_synthetic_pem_cert();
    let file = file_info(
        "server.crt",
        "application/pkix-cert",
        pem_bytes.len() as u64,
    );

    let openssl_stdout = "\
subject=CN = example.org, O = Strata Test
issuer=CN = Strata Root CA
notBefore=Jan  1 00:00:00 2025 GMT
notAfter=Dec 31 23:59:59 2035 GMT
serial=01AB23CD
SHA256 Fingerprint=AA:BB:CC:DD:EE:FF
X509v3 Subject Alternative Name:
    DNS:example.org, DNS:www.example.org
";
    let host = Arc::new(FixtureHost::new(pem_bytes).with_process(move |req| {
        assert_eq!(req.program, "openssl");
        assert!(req.args.iter().any(|a| a == "-sha256"));
        Ok(ProcessRunOutput {
            exit_code: 0,
            stdout: openssl_stdout.to_owned(),
            stdout_bytes: None,
            stderr: String::new(),
            timed_out: false,
        })
    }));
    let mut mgr = load_bundled_manager(Arc::clone(&host) as Arc<dyn PluginHostBridge>);

    let mut cfg = Map::new();
    cfg.insert("show_extensions".into(), json!(true));
    let simple = expect_simple(
        mgr.open_preview("strata.cert-preview", &preview_ctx(file, cfg), no_cancel())
            .expect("cert preview"),
    );
    assert!(simple.badges.iter().any(|b| b.label == "X.509"));
    assert!(simple.badges.iter().any(|b| b.label == "PEM"));
    assert!(
        simple
            .badges
            .iter()
            .any(|b| b.label == "Valid" && b.tone == BadgeTone::Success)
    );
    assert!(simple.info.iter().any(|r| {
        r.label == "SHA256 FINGERPRINT"
            && r.value == "AA:BB:CC:DD:EE:FF"
            && r.monospace
            && r.copyable
    }));
    assert!(
        simple
            .info
            .iter()
            .any(|r| r.label == "EXTENSIONS" && r.value.contains("DNS:example.org"))
    );

    let copy_action = simple
        .actions
        .iter()
        .find(|a| a.action.handler == "copy_fingerprint")
        .expect("copy_fingerprint action expected");
    mgr.on_action(
        "strata.cert-preview",
        &copy_action.action.handler,
        copy_action.action.payload.clone().unwrap_or(Value::Null),
        &PanelCtx::default(),
    )
    .expect("copy action");
    assert_eq!(host.clipboard_entries(), vec!["AA:BB:CC:DD:EE:FF"]);
}

#[test]
fn cert_preview_detects_expired_der_and_pure_luau_fallback() {
    let der_bytes = build_synthetic_der_cert();
    let der_file = file_info("old.der", "application/pkix-cert", der_bytes.len() as u64);

    let expired_host = Arc::new(FixtureHost::new(der_bytes.clone()).with_process(|req| {
        assert!(req.args.iter().any(|a| a == "DER"));
        assert!(req.args.iter().any(|a| a == "-sha1"));
        Ok(ProcessRunOutput {
            exit_code: 0,
            stdout: "subject=CN = old.example\nnotBefore=Jan  1 00:00:00 2019 GMT\nnotAfter=Jan  1 00:00:00 2020 GMT\nSHA1 Fingerprint=11:22:33\n".to_owned(),
            stdout_bytes: None,
            stderr: String::new(),
            timed_out: false,
        })
    }));
    let mut expired_mgr = load_bundled_manager(expired_host);
    let mut cfg = Map::new();
    cfg.insert("fingerprint_hash".into(), json!("sha1"));
    let expired = expect_simple(
        expired_mgr
            .open_preview(
                "strata.cert-preview",
                &preview_ctx(der_file, cfg),
                no_cancel(),
            )
            .expect("expired DER cert"),
    );
    assert!(expired.badges.iter().any(|b| b.label == "DER"));
    assert!(
        expired
            .badges
            .iter()
            .any(|b| b.label == "Expired" && b.tone == BadgeTone::Danger)
    );

    let pem_bytes = build_synthetic_pem_cert();
    let mut fb_mgr = load_bundled_manager(Arc::new(FixtureHost::new(pem_bytes.clone())));
    let fb = expect_simple(
        fb_mgr
            .open_preview(
                "strata.cert-preview",
                &preview_ctx(
                    file_info(
                        "ca.pem",
                        "application/x-x509-ca-cert",
                        pem_bytes.len() as u64,
                    ),
                    Map::new(),
                ),
                no_cancel(),
            )
            .expect("pure-Luau PEM fallback"),
    );
    assert!(
        fb.info
            .iter()
            .any(|r| r.label == "X.509 VERSION" && r.value == "v3")
    );
    assert!(
        fb.info
            .iter()
            .any(|r| r.label == "PEM BLOCKS" && r.value == "1")
    );
    assert!(!fb.notices.is_empty());

    let mut bad_mgr = load_bundled_manager(Arc::new(FixtureHost::new(b"not a cert".to_vec())));
    let bad = bad_mgr
        .open_preview(
            "strata.cert-preview",
            &preview_ctx(file_info("bad.pem", "text/plain", 10), Map::new()),
            no_cancel(),
        )
        .expect("bad cert fallback");
    assert_eq!(bad, PluginPreviewOutput::Fallback);
}

#[test]
fn hex_inspector_pages_and_switches_views_and_handles_empty_files() {
    let mut bin = vec![0x20_u8; 1024];
    bin[0x10..0x1C].copy_from_slice(b"STRATA_MAGIC");
    bin[0x200..0x20A].copy_from_slice(b"PAGE_TWO!!");

    let mut mgr = load_bundled_manager(Arc::new(FixtureHost::new(bin.clone())));
    let file = file_info("firmware.bin", "application/octet-stream", bin.len() as u64);

    let PluginPreviewOutput::Panel(panel) = mgr
        .open_preview(
            "strata.hex-inspector",
            &preview_ctx(file, Map::new()),
            no_cancel(),
        )
        .expect("hex open")
    else {
        panic!("expected Panel output");
    };
    assert!(panel.searchable);
    assert!(panel.header_details.iter().any(|d| d == "Page 1/2"));
    let canvas_ops = find_canvas(&panel.node).expect("histogram canvas expected");
    assert!(
        canvas_ops
            .iter()
            .filter(|op| matches!(op, CanvasOp::Rect { .. }))
            .count()
            >= 16
    );
    let (offsets_col, offsets_sel) =
        find_selectable_text_by_key(&panel.node, "hex-col-offset-text").expect("offset column");
    let (hex_col, hex_sel) =
        find_selectable_text_by_key(&panel.node, "hex-col-hex-text").expect("hex column");
    let (ascii_col, ascii_sel) =
        find_selectable_text_by_key(&panel.node, "hex-col-ascii-text").expect("ascii column");
    assert!(offsets_sel && hex_sel && ascii_sel);
    assert!(offsets_col.contains("00000010"));
    assert!(hex_col.contains("53 54 52 41"));
    assert!(!hex_col.contains("STRATA_MAGIC"));
    assert!(!hex_col.contains("00000010"));
    assert!(ascii_col.contains("STRATA_MAGIC"));
    assert!(!ascii_col.contains("00000010"));
    assert!(!ascii_col.contains('|'));

    let page2 = mgr
        .on_action(
            "strata.hex-inspector",
            "next_page",
            Value::Null,
            &PanelCtx::default(),
        )
        .expect("next_page")
        .expect("render");
    assert!(page2.header_details.iter().any(|d| d == "Page 2/2"));
    let (page2_ascii, _) =
        find_selectable_text_by_key(&page2.node, "hex-col-ascii-text").expect("page 2 ascii");
    assert!(page2_ascii.contains("PAGE_TWO!!"));

    let back_start = mgr
        .on_action(
            "strata.hex-inspector",
            "jump_start",
            Value::Null,
            &PanelCtx::default(),
        )
        .expect("jump_start")
        .expect("render");
    assert!(back_start.header_details.iter().any(|d| d == "Page 1/2"));

    let hex_only = mgr
        .on_action(
            "strata.hex-inspector",
            "set_view",
            json!("hex"),
            &PanelCtx::default(),
        )
        .expect("set_view hex")
        .expect("render");
    assert!(find_selectable_text_by_key(&hex_only.node, "hex-col-hex-text").is_some());
    assert!(find_selectable_text_by_key(&hex_only.node, "hex-col-ascii-text").is_none());

    let ascii_only = mgr
        .on_action(
            "strata.hex-inspector",
            "set_view",
            json!({ "value": "ascii" }),
            &PanelCtx::default(),
        )
        .expect("set_view ascii")
        .expect("render");
    assert!(find_selectable_text_by_key(&ascii_only.node, "hex-col-hex-text").is_none());
    let (ascii_only_text, _) =
        find_selectable_text_by_key(&ascii_only.node, "hex-col-ascii-text").expect("ascii only");
    assert!(ascii_only_text.contains("STRATA_MAGIC"));

    // Empty file renders gracefully with clear notice
    let mut empty_mgr = load_bundled_manager(Arc::new(FixtureHost::new(Vec::new())));
    let PluginPreviewOutput::Panel(empty_panel) = empty_mgr
        .open_preview(
            "strata.hex-inspector",
            &preview_ctx(
                file_info("empty.bin", "application/octet-stream", 0),
                Map::new(),
            ),
            no_cancel(),
        )
        .expect("empty bin open")
    else {
        panic!("expected Panel output for empty file");
    };
    let mut texts = Vec::new();
    collect_texts(&empty_panel.node, &mut texts);
    assert!(texts.contains(&"Empty file"));
}

#[test]
fn hex_inspector_find_and_live_config_change() {
    let mut bin = vec![0x00_u8; 512];
    bin[0x10..0x1C].copy_from_slice(b"STRATA_MAGIC");
    bin[0x40..0x4C].copy_from_slice(b"STRATA_MAGIC");

    let mut mgr = load_bundled_manager(Arc::new(FixtureHost::new(bin.clone())));
    let file = file_info("rom.bin", "application/octet-stream", bin.len() as u64);
    mgr.open_preview(
        "strata.hex-inspector",
        &preview_ctx(file, Map::new()),
        no_cancel(),
    )
    .expect("hex open");

    let (status, _) = mgr
        .on_find("strata.hex-inspector", "STRATA_MAGIC", &PanelCtx::default())
        .expect("on_find");
    assert_eq!(
        status,
        Some(PluginFindStatus {
            current: Some(1),
            total: 2
        })
    );

    let (step_fwd, _) = mgr
        .on_find_step("strata.hex-inspector", true, &PanelCtx::default())
        .expect("on_find_step forward");
    assert_eq!(
        step_fwd,
        Some(PluginFindStatus {
            current: Some(2),
            total: 2
        })
    );

    let (step_back, _) = mgr
        .on_find_step("strata.hex-inspector", false, &PanelCtx::default())
        .expect("on_find_step backward");
    assert_eq!(
        step_back,
        Some(PluginFindStatus {
            current: Some(1),
            total: 2
        })
    );

    // Hex byte search for "STRATA" = 53 54 52 41 54 41
    let (hex_status, _) = mgr
        .on_find(
            "strata.hex-inspector",
            "53 54 52 41 54 41",
            &PanelCtx::default(),
        )
        .expect("hex pattern find");
    assert_eq!(
        hex_status,
        Some(PluginFindStatus {
            current: Some(1),
            total: 2
        })
    );

    mgr.on_find_end("strata.hex-inspector", &PanelCtx::default())
        .expect("on_find_end");

    let mut cfg = Map::new();
    cfg.insert("show_histogram".into(), json!(false));
    cfg.insert("uppercase_hex".into(), json!(false));
    cfg.insert("bytes_per_row".into(), json!("8"));
    cfg.insert("extra_column".into(), json!("binary"));
    mgr.update_config("strata.hex-inspector", cfg)
        .expect("update_config");
    let updated = mgr
        .render_panel("strata.hex-inspector", &PanelCtx::default())
        .expect("render after config change");
    assert!(find_canvas(&updated.node).is_none());
    assert!(updated.header_details.iter().any(|d| d == "8 B/row"));
    let (offsets_col, _) =
        find_selectable_text_by_key(&updated.node, "hex-col-offset-text").expect("offset column");
    let (hex_col, _) =
        find_selectable_text_by_key(&updated.node, "hex-col-hex-text").expect("hex column");
    let (bin_col, bin_sel) =
        find_selectable_text_by_key(&updated.node, "hex-col-extra-text").expect("binary column");
    assert!(bin_sel);
    assert!(offsets_col.contains("00000010"));
    assert!(hex_col.contains("53 54"));
    assert!(bin_col.contains("01010011")); // 'S' = 0x53
}

#[test]
fn sqlite_preview_browses_tables_schema_pagination_and_config() {
    let header = build_synthetic_sqlite_header();
    let db_file = file_info("app.sqlite3", "application/vnd.sqlite3", 49_152);
    let host = mock_sqlite_host(header);
    let mut mgr = load_bundled_manager(Arc::clone(&host) as Arc<dyn PluginHostBridge>);

    assert!(
        mgr.can_preview("strata.sqlite-preview", &db_file)
            .expect("can_preview valid sqlite")
    );

    let mut cfg = Map::new();
    cfg.insert("max_rows".into(), json!(10));
    let PluginPreviewOutput::Panel(panel) = mgr
        .open_preview(
            "strata.sqlite-preview",
            &preview_ctx(db_file, cfg),
            no_cancel(),
        )
        .expect("sqlite open")
    else {
        panic!("expected Panel output");
    };
    let (selected, options) = find_dropdown(&panel.node).expect("table dropdown expected");
    assert_eq!(selected, "users");
    assert_eq!(options, vec!["users", "posts"]);
    let (rows_text, _) = first_code_block(&panel.node);
    assert!(rows_text.contains("Alice1"));
    assert!(rows_text.contains("NULL"));

    let next = mgr
        .on_action(
            "strata.sqlite-preview",
            "next_page",
            Value::Null,
            &PanelCtx::default(),
        )
        .expect("next_page")
        .expect("render");
    assert!(first_code_block(&next.node).0.contains("PageTwoUser"));

    let prev = mgr
        .on_action(
            "strata.sqlite-preview",
            "prev_page",
            Value::Null,
            &PanelCtx::default(),
        )
        .expect("prev_page")
        .expect("render");
    assert!(first_code_block(&prev.node).0.contains("Alice1"));

    let posts = mgr
        .on_action(
            "strata.sqlite-preview",
            "select_table",
            json!("posts"),
            &PanelCtx::default(),
        )
        .expect("select_table posts")
        .expect("render");
    assert_eq!(
        find_dropdown(&posts.node).map(|(sel, _)| sel),
        Some("posts")
    );
    assert!(first_code_block(&posts.node).0.contains("Hello Strata"));

    let schema = mgr
        .on_action(
            "strata.sqlite-preview",
            "set_view",
            json!("schema"),
            &PanelCtx::default(),
        )
        .expect("set_view schema")
        .expect("render");
    assert_eq!(first_code_block(&schema.node).1, Some("sql"));
    assert!(
        first_code_block(&schema.node)
            .0
            .contains("CREATE TABLE posts")
    );

    mgr.on_action(
        "strata.sqlite-preview",
        "copy_ddl",
        Value::Null,
        &PanelCtx::default(),
    )
    .expect("copy_ddl");
    assert_eq!(
        host.clipboard_entries(),
        vec!["CREATE TABLE posts (id INTEGER PRIMARY KEY, title TEXT);"]
    );

    mgr.on_action(
        "strata.sqlite-preview",
        "set_view",
        json!("rows"),
        &PanelCtx::default(),
    )
    .expect("set_view rows");
    mgr.on_action(
        "strata.sqlite-preview",
        "select_table",
        json!("users"),
        &PanelCtx::default(),
    )
    .expect("select_table users");
    let mut updated_cfg = Map::new();
    updated_cfg.insert("max_rows".into(), json!(10));
    updated_cfg.insert("show_rowids".into(), json!(true));
    updated_cfg.insert("null_display".into(), json!("(empty)"));
    mgr.update_config("strata.sqlite-preview", updated_cfg)
        .expect("update_config");
    let re_rendered = mgr
        .render_panel("strata.sqlite-preview", &PanelCtx::default())
        .expect("render_panel");
    let (updated_rows, _) = first_code_block(&re_rendered.node);
    assert!(updated_rows.contains("rowid"));
    assert!(updated_rows.contains("(empty)"));
    assert!(!host.recorded_processes().is_empty());
}

#[test]
fn sqlite_preview_rejects_non_sqlite_db_and_falls_back_without_cli() {
    let non_sqlite_file = file_info("other.db", "application/octet-stream", 26);
    let mut non_sqlite_mgr = load_bundled_manager(Arc::new(FixtureHost::new(
        b"Berkeley DB or random data".to_vec(),
    )));
    assert!(
        !non_sqlite_mgr
            .can_preview("strata.sqlite-preview", &non_sqlite_file)
            .expect("can_preview")
    );
    let fallback = non_sqlite_mgr
        .open_preview(
            "strata.sqlite-preview",
            &preview_ctx(non_sqlite_file, Map::new()),
            no_cancel(),
        )
        .expect("non-sqlite fallback");
    assert_eq!(fallback, PluginPreviewOutput::Fallback);

    let header = build_synthetic_sqlite_header();
    let db_file = file_info("app.sqlite3", "application/vnd.sqlite3", 49_152);
    let mut no_cli_mgr = load_bundled_manager(Arc::new(FixtureHost::new(header)));
    let PluginPreviewOutput::Panel(fb_panel) = no_cli_mgr
        .open_preview(
            "strata.sqlite-preview",
            &preview_ctx(db_file, Map::new()),
            no_cancel(),
        )
        .expect("sqlite header-only fallback")
    else {
        panic!("expected Panel header-only summary");
    };
    let mut texts = Vec::new();
    collect_texts(&fb_panel.node, &mut texts);
    assert!(texts.contains(&"4096 B"));
    assert!(texts.contains(&"UTF-8"));
    assert!(texts.contains(&"WAL"));
    assert!(texts.contains(&"3.45.1"));
}

#[test]
fn sqlite_preview_pagination_exact_boundary_cli_separator_and_utf8_truncation() {
    let header = build_synthetic_sqlite_header();
    let db_file = file_info("-dash.sqlite3", "application/vnd.sqlite3", 4096);
    let long_utf8 = "日本語テスト文字列".repeat(8); // 72 chars (> 40)

    let host = Arc::new(FixtureHost::new(header).with_process(move |req| {
        // Verify "--" terminates CLI flags before the database path.
        assert_eq!(req.args.first().map(String::as_str), Some("-readonly"));
        assert_eq!(req.args.get(1).map(String::as_str), Some("-json"));
        assert_eq!(req.args.get(2).map(String::as_str), Some("--"));
        let sql = req.args.get(4).map(String::as_str).unwrap_or("");
        let stdout = if sql.contains("sqlite_master") {
            r#"[{"name":"audit\"log","type":"table","sql":"CREATE TABLE \"audit\"\"log\" (note TEXT)"}]"#
                .to_owned()
        } else {
            assert!(
                sql.contains("\"audit\"\"log\""),
                "special table name must be double-quote escaped, got: {sql}"
            );
            // Return exactly max_rows (10) rows including long multi-byte UTF-8 and an unpaired surrogate.
            let mut rows = Vec::new();
            rows.push(format!(r#"{{"note":"{long_utf8}"}}"#));
            rows.push(r#"{"note":"bad\uD800surrogate"}"#.to_owned());
            for i in 3..=10 {
                rows.push(format!(r#"{{"note":"row-{i}"}}"#));
            }
            format!("[{}]", rows.join(","))
        };
        Ok(ProcessRunOutput {
            exit_code: 0,
            stdout,
            stdout_bytes: None,
            stderr: String::new(),
            timed_out: false,
        })
    }));

    let mut mgr = load_bundled_manager(host);
    let mut cfg = Map::new();
    cfg.insert("max_rows".into(), json!(10));
    let PluginPreviewOutput::Panel(panel) = mgr
        .open_preview(
            "strata.sqlite-preview",
            &preview_ctx(db_file, cfg),
            no_cancel(),
        )
        .expect("sqlite open")
    else {
        panic!("expected Panel output");
    };

    // Exactly max_rows returned (not max_rows + 1) => no next page, Next button disabled.
    assert_eq!(find_button_disabled(&panel.node, "Next"), Some(true));
    let (rows_text, _) = first_code_block(&panel.node);
    assert!(rows_text.contains('…'));
    assert!(rows_text.contains("bad\u{FFFD}surrogate"));
}

#[test]
fn font_preview_utf8_sanitization_head_version_theme_tokens_and_magick_hardening() {
    // Build a font with:
    // - no nameID 5 (should preserve head version "2.000")
    // - long multi-byte UTF-8 license (> 140 chars)
    // - unpaired UTF-16BE surrogate in family name
    // - MacRoman raw high byte 0xA9 in subfamily
    let long_license = "許可ライセンス文言".repeat(25);
    let mut name_table = Vec::new();
    let entries_count: u16 = 3;
    let storage_offset = 6 + entries_count * 12;
    name_table.extend_from_slice(&0_u16.to_be_bytes());
    name_table.extend_from_slice(&entries_count.to_be_bytes());
    name_table.extend_from_slice(&storage_offset.to_be_bytes());

    let mut strings = Vec::new();
    // 1) Family (nameID 1, Windows UTF-16BE) with an unpaired high surrogate 0xD800
    let mut family_bytes = Vec::new();
    for u in [b'A' as u16, 0xD800_u16, b'Z' as u16] {
        family_bytes.extend_from_slice(&u.to_be_bytes());
    }
    let fam_off = strings.len() as u16;
    strings.extend_from_slice(&family_bytes);
    for v in [3_u16, 1, 0x0409, 1, family_bytes.len() as u16, fam_off] {
        name_table.extend_from_slice(&v.to_be_bytes());
    }

    // 2) Subfamily (nameID 2, MacRoman platform 1) containing high byte 0xA9
    let mac_bytes = b"Reg\xA9ular";
    let mac_off = strings.len() as u16;
    strings.extend_from_slice(mac_bytes);
    for v in [1_u16, 0, 0, 2, mac_bytes.len() as u16, mac_off] {
        name_table.extend_from_slice(&v.to_be_bytes());
    }

    // 3) License (nameID 13, Windows UTF-16BE) with > 140 multi-byte characters
    let lic_bytes: Vec<u8> = long_license
        .encode_utf16()
        .flat_map(u16::to_be_bytes)
        .collect();
    let lic_off = strings.len() as u16;
    strings.extend_from_slice(&lic_bytes);
    for v in [3_u16, 1, 0x0409, 13, lic_bytes.len() as u16, lic_off] {
        name_table.extend_from_slice(&v.to_be_bytes());
    }
    name_table.extend_from_slice(&strings);

    let tables: [(&[u8; 4], Vec<u8>); 2] = [
        (b"head", build_head_table(1000, 0, -200, 800, 800)),
        (b"name", name_table),
    ];
    let mut ttf = Vec::new();
    ttf.extend_from_slice(&0x0001_0000_u32.to_be_bytes());
    ttf.extend_from_slice(&(tables.len() as u16).to_be_bytes());
    ttf.extend_from_slice(&32_u16.to_be_bytes());
    ttf.extend_from_slice(&1_u16.to_be_bytes());
    ttf.extend_from_slice(&0_u16.to_be_bytes());
    let mut off = (12 + tables.len() * 16) as u32;
    for (tag, data) in &tables {
        ttf.extend_from_slice(*tag);
        ttf.extend_from_slice(&0_u32.to_be_bytes());
        ttf.extend_from_slice(&off.to_be_bytes());
        ttf.extend_from_slice(&(data.len() as u32).to_be_bytes());
        off += data.len() as u32;
    }
    for (_, data) in &tables {
        ttf.extend_from_slice(data);
    }

    let custom_theme = ThemeInfo {
        is_light: false,
        name: "custom".to_owned(),
        tokens: BTreeMap::from([
            ("surface".to_owned(), "#123456".to_owned()),
            ("text_base".to_owned(), "#abcdef".to_owned()),
            ("accent".to_owned(), "#fedcba".to_owned()),
        ]),
    };

    let host = Arc::new(
        FixtureHost::new(ttf.clone())
            .with_theme(custom_theme.clone())
            .with_process(|req| {
                // Verify ImageMagick hardening & theme token colors
                assert!(req.args.iter().any(|a| a == "#123456"));
                assert!(req.args.iter().any(|a| a == "#abcdef"));
                assert!(req.args.iter().any(|a| a == "./-evil.ttf"));
                assert!(req.args.iter().any(|a| a == "label:\\@secret %%d"));
                Err(HostError::Unsupported("force fallback rgba".to_owned()))
            }),
    );
    let mut mgr = load_bundled_manager(host);
    let mut file = file_info("-evil.ttf", "font/ttf", ttf.len() as u64);
    file.path = "-evil.ttf".to_owned();
    let mut cfg = Map::new();
    cfg.insert("sample_text".into(), json!("@secret %d"));

    let simple = expect_simple(
        mgr.open_preview("strata.font-preview", &preview_ctx(file, cfg), no_cancel())
            .expect("font preview"),
    );

    assert!(
        simple
            .info
            .iter()
            .any(|r| r.label == "FAMILY" && r.value == "A\u{FFFD}Z")
    );
    assert!(
        simple
            .info
            .iter()
            .any(|r| r.label == "STYLE" && r.value == "Reg\u{FFFD}ular")
    );
    assert!(
        simple
            .info
            .iter()
            .any(|r| r.label == "VERSION" && r.value == "2.000")
    );
    let lic_row = simple
        .info
        .iter()
        .find(|r| r.label == "LICENSE")
        .expect("license row");
    assert!(lic_row.value.ends_with('…'));
    assert_eq!(lic_row.value.chars().count(), 141);

    // Verify RGBA fallback pixel banner used the custom theme tokens (#fedcba top bar, #123456 bg)
    match simple.image.expect("rgba fallback").source {
        ImageSource::Rgba { width, bytes, .. } => {
            assert_eq!(&bytes[0..4], &[0xFE, 0xDC, 0xBA, 0xFF]);
            let bg_pixel = (10 * width as usize + 10) * 4;
            assert_eq!(&bytes[bg_pixel..bg_pixel + 4], &[0x12, 0x34, 0x56, 0xFF]);
        }
        other => panic!("expected Rgba fallback, got {other:?}"),
    }
}

#[test]
fn cert_preview_rejects_zero_prefixed_plain_text_and_hardens_dash_paths() {
    // Plain text starting with '0' (0x30) + valid single-byte length (e.g. '0\x05hello' or all '0's)
    // must NOT be misclassified as ASN.1 DER X.509.
    for payload in [
        b"0\x05hello world".as_slice(),
        b"0000000000000000000000000000000000000000000000000000".as_slice(),
    ] {
        let mut mgr = load_bundled_manager(Arc::new(FixtureHost::new(payload.to_vec())));
        let out = mgr
            .open_preview(
                "strata.cert-preview",
                &preview_ctx(
                    file_info(
                        "zeros.der",
                        "application/octet-stream",
                        payload.len() as u64,
                    ),
                    Map::new(),
                ),
                no_cancel(),
            )
            .expect("plain text fallback");
        assert_eq!(out, PluginPreviewOutput::Fallback);
    }

    // Relative path starting with "-" must be prefixed with "./" before passing to openssl -in.
    let pem_bytes = build_synthetic_pem_cert();
    let host = Arc::new(FixtureHost::new(pem_bytes.clone()).with_process(|req| {
        assert_eq!(req.program, "openssl");
        let in_idx = req
            .args
            .iter()
            .position(|a| a == "-in")
            .expect("-in flag expected");
        assert_eq!(
            req.args.get(in_idx + 1).map(String::as_str),
            Some("./-cert.pem")
        );
        Ok(ProcessRunOutput {
            exit_code: 0,
            stdout: "subject=CN = dash.example\nSHA256 Fingerprint=DE:AD\n".to_owned(),
            stdout_bytes: None,
            stderr: String::new(),
            timed_out: false,
        })
    }));
    let mut mgr = load_bundled_manager(host);
    let mut file = file_info(
        "-cert.pem",
        "application/x-x509-ca-cert",
        pem_bytes.len() as u64,
    );
    file.path = "-cert.pem".to_owned();
    let simple = expect_simple(
        mgr.open_preview(
            "strata.cert-preview",
            &preview_ctx(file, Map::new()),
            no_cancel(),
        )
        .expect("dash path cert preview"),
    );
    assert!(
        simple
            .info
            .iter()
            .any(|r| r.label == "SUBJECT" && r.value == "CN = dash.example")
    );
}
