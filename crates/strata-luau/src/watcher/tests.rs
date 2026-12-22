// SPDX-License-Identifier: MIT

use std::fs;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

use strata_plugin_ir::{PluginPreviewOutput, PluginSource, PreviewCtx, PreviewFileInfo};

use crate::host_bridge::NoopHostBridge;
use crate::runtime::{PluginLoadOptions, PluginManager};

use super::{PluginWatcher, is_plugin_source_file};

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
        api_version = 1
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

    let deadline = Instant::now() + Duration::from_secs(3);
    let mut reloaded = false;
    while Instant::now() < deadline {
        if let Some(_ev) = watcher.recv_timeout(Duration::from_millis(100)) {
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

#[test]
fn watcher_recovers_initially_broken_manifest_and_ignores_root_manifest() {
    use std::collections::BTreeMap;
    use strata_plugin_ir::PluginHealth;

    let root = tempfile::tempdir().expect("tempdir");
    let canonical_root = fs::canonicalize(root.path()).expect("canonical root");
    fs::write(root.path().join("manifest.toml"), "id = \"root.stray\"").expect("write root");
    assert_eq!(
        super::find_owning_plugin_dir(&canonical_root.join("init.luau"), &[canonical_root]),
        None
    );

    let broken_dir = root.path().join("broken-dir");
    fs::create_dir_all(&broken_dir).expect("mkdir");
    fs::write(broken_dir.join("manifest.toml"), "id = [broken").expect("write broken");
    fs::write(
        broken_dir.join("init.luau"),
        r#"
        local M = {}
        function M.preview(ctx)
            return ui.simple_preview({ header_details = { "recovered" } })
        end
        return M
        "#,
    )
    .expect("write script");

    let mut manager = PluginManager::new(Arc::new(NoopHostBridge));
    let turned_on = PluginLoadOptions {
        enabled: Some(true),
        ..PluginLoadOptions::default()
    };
    let errs = manager.discover_dirs(
        &[(root.path().to_path_buf(), PluginSource::User)],
        &BTreeMap::from([("acme.recovered".to_owned(), turned_on)]),
    );
    assert_eq!(errs.len(), 1);
    assert!(matches!(
        manager.descriptor("broken-dir").expect("broken").health,
        PluginHealth::Error { .. }
    ));

    let watcher = PluginWatcher::new([root.path().to_path_buf()]).expect("watcher");

    fs::write(
        broken_dir.join("manifest.toml"),
        r#"
        id = "acme.recovered"
        name = "Recovered"
        version = "1.0.0"
        api_version = 1
        kinds = ["preview"]
        [preview]
        extensions = ["demo"]
        "#,
    )
    .expect("fix manifest");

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
            .any(|r| matches!(r, Ok(id) if id == "acme.recovered")),
        "expected acme.recovered reload result, got {applied:?}"
    );
    assert!(manager.descriptor("broken-dir").is_none());
    assert_eq!(
        manager
            .descriptor("acme.recovered")
            .expect("recovered")
            .health,
        PluginHealth::Active
    );
}

#[test]
fn translation_files_reload_a_plugin_and_other_json_does_not() {
    for (path, reloads) in [
        ("acme.live/locales/de.json", true),
        ("acme.live/locales/notes.json.bak", false),
        ("acme.live/data/de.json", false),
        ("acme.live/manifest.toml", true),
    ] {
        assert_eq!(is_plugin_source_file(path.as_ref()), reloads, "{path}");
    }
}
