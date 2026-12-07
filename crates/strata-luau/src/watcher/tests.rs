// SPDX-License-Identifier: MIT

use std::fs;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

use strata_plugin_ir::{PluginPreviewOutput, PluginSource, PreviewCtx, PreviewFileInfo};

use crate::host_bridge::NoopHostBridge;
use crate::runtime::PluginManager;

use super::PluginWatcher;

#[test]
fn watcher_detects_script_edit_and_reloads_plugin_in_manager() {
    let root = tempfile::tempdir().expect("tempdir");
    let plugin_dir = root.path().join("acme.live");
    fs::create_dir_all(&plugin_dir).expect("mkdir");
    fs::write(
        plugin_dir.join("manifest.toml"),
        r#"
        id = "acme.live"
        name = "Live"
        version = "1.0.0"
        kinds = ["preview"]
        [preview]
        extensions = ["demo"]
        "#,
    )
    .expect("write manifest");
    let script_path = plugin_dir.join("init.luau");
    fs::write(
        &script_path,
        r#"
        local M = {}
        function M.preview(ctx)
            return ui.simple_preview({ header_details = { "v1" } })
        end
        return M
        "#,
    )
    .expect("write v1");

    let mut manager = PluginManager::new(Arc::new(NoopHostBridge));
    manager
        .load_plugin_dir(&plugin_dir, PluginSource::User, true, Default::default())
        .expect("load plugin");

    let watcher = PluginWatcher::new([root.path().to_path_buf()]).expect("watcher");

    // Edit init.luau to v2
    fs::write(
        &script_path,
        r#"
        local M = {}
        function M.preview(ctx)
            return ui.simple_preview({ header_details = { "v2" } })
        end
        return M
        "#,
    )
    .expect("write v2");

    // Wait up to 3s for inotify delivery and apply reload.
    let deadline = Instant::now() + Duration::from_secs(3);
    let mut reloaded = false;
    while Instant::now() < deadline {
        if let Some(_ev) = watcher.recv_timeout(Duration::from_millis(100)) {
            // Drain any extra burst events, then reload via manager directly or apply_pending_reloads.
            let _ = watcher.drain_events();
            manager.reload_plugin("acme.live").expect("reload");
            reloaded = true;
            break;
        }
    }
    assert!(
        reloaded,
        "watcher should emit event for modified .luau file"
    );

    let ctx = PreviewCtx {
        file: PreviewFileInfo {
            path: "/tmp/a.demo".into(),
            name: "a.demo".into(),
            stem: "a".into(),
            extension: Some("demo".into()),
            mime: "application/octet-stream".into(),
            size: 10,
            modified_unix: None,
            is_symlink: false,
        },
        ..PreviewCtx::default()
    };
    let out = manager
        .open_preview("acme.live", &ctx, Arc::new(AtomicBool::new(false)))
        .expect("open v2");
    let PluginPreviewOutput::Simple(simple) = out else {
        panic!("expected Simple preview");
    };
    assert_eq!(simple.header_details, vec!["v2"]);

    // Also verify apply_pending_reloads directly on another write.
    fs::write(
        &script_path,
        r#"
        local M = {}
        function M.preview(ctx)
            return ui.simple_preview({ header_details = { "v3" } })
        end
        return M
        "#,
    )
    .expect("write v3");

    let deadline = Instant::now() + Duration::from_secs(3);
    let mut applied = Vec::new();
    while Instant::now() < deadline {
        let res = watcher.apply_pending_reloads(&mut manager);
        if !res.is_empty() {
            applied = res;
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(
        applied
            .iter()
            .any(|r| matches!(r, Ok(id) if id == "acme.live")),
        "apply_pending_reloads should reload acme.live, got {applied:?}"
    );
    let out3 = manager
        .open_preview("acme.live", &ctx, Arc::new(AtomicBool::new(false)))
        .expect("open v3");
    let PluginPreviewOutput::Simple(simple3) = out3 else {
        panic!("expected Simple preview v3");
    };
    assert_eq!(simple3.header_details, vec!["v3"]);
}
