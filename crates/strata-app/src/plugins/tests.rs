// SPDX-License-Identifier: MIT

use std::cell::RefCell;
use std::fs;
use std::io::Cursor;
use std::path::Path;
use std::rc::Rc;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};

use strata_core::model::{EntryKind, FileEntry, Location, MetadataValue};
use strata_desktop::settings::plugins::{PluginsConfig, save_plugins_config};
use strata_kit::look::Look;
use strata_luau::{HostError, PluginHostBridge, ProcessRunRequest, ThemeInfo};
use strata_plugin_ir::{
    PluginDescriptor, PluginHealth, PluginKind, PluginManifest, PluginMetrics, PluginSource,
    PreviewCtx, PreviewFileInfo, PreviewViewportCtx, ProcessScope,
};
use strata_preview::sandbox::plugin_process::ProcessMountScope;

use super::annotations::plugin_column_id;
use super::bridge::{
    HARDENED_GIT_ENV, MAX_CLIPBOARD_BYTES, ProcessPolicyContext, StrataHostBridge, TimerRegistry,
    WorkspaceProcessContext, build_sandbox_process_request,
};
use super::images::{ImageDecodeScope, decode_path_image};
use super::{
    PluginChange, PluginOpenOutcome, PluginService, PluginSessionEvent, Plugins, is_light_look,
    merge_descriptors, theme_info_from_look,
};

pub(super) fn pump_until(timeout: Duration, mut pred: impl FnMut() -> bool) -> bool {
    let ctx = glib::MainContext::default();
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        while ctx.iteration(false) {}
        if pred() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    while ctx.iteration(false) {}
    pred()
}

pub(super) fn write_plugin(root: &Path, folder: &str, manifest: &str, script: &str) {
    let dir = root.join(folder);
    fs::create_dir_all(&dir).expect("create plugin dir");
    fs::write(dir.join("manifest.toml"), manifest).expect("write manifest");
    fs::write(dir.join("init.luau"), script).expect("write script");
}

pub(super) fn file_entry(path: &Path) -> FileEntry {
    let name = path.file_name().expect("file name").to_os_string();
    FileEntry {
        location: Location::local(path.to_path_buf()),
        native_name: name.clone(),
        thumbnail_path: None,
        display_name: name.to_string_lossy().into_owned(),
        kind: EntryKind::File,
        size: MetadataValue::Known(fs::metadata(path).map_or(0, |m| m.len())),
        modified_unix_seconds: MetadataValue::Unknown,
        created_unix_seconds: MetadataValue::Unknown,
        recent_unix_seconds: MetadataValue::Unknown,
        is_hidden: false,
        mode: MetadataValue::Unknown,
        image_dimensions: MetadataValue::Unknown,
        child_count: MetadataValue::Unknown,
        duration_seconds: MetadataValue::Unknown,
        listable: MetadataValue::Unknown,
        recent_uri: None,
    }
}

fn sample_png_bytes(w: u32, h: u32) -> Vec<u8> {
    let mut out = Cursor::new(Vec::new());
    image::DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(
        w,
        h,
        image::Rgba([20, 120, 220, 180]),
    ))
    .write_to(&mut out, image::ImageFormat::Png)
    .expect("encode png");
    out.into_inner()
}

#[test]
fn bridge_reads_files_safely_and_syncs_semantic_theme_tokens() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let file_path = tmp.path().join("sample.txt");
    let other_path = tmp.path().join("secret.txt");
    fs::write(&file_path, "Hello 🌍 world").expect("write sample");
    fs::write(&other_path, "top secret").expect("write other");

    let copied = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let copied_sink = Arc::clone(&copied);
    let theme = Arc::new(RwLock::new(ThemeInfo::default()));
    let timers = Arc::new(TimerRegistry::new());
    let bridge = StrataHostBridge::new(
        Arc::clone(&theme),
        timers,
        Arc::new(move |text| {
            copied_sink.lock().expect("lock").push(text);
        }),
    );

    let path_str = file_path.to_str().expect("utf8 path");
    let other_str = other_path.to_str().expect("utf8 other path");

    assert!(matches!(
        bridge.file_read_text("test.plugin", path_str, 8),
        Err(HostError::Denied(_))
    ));
    assert!(matches!(
        bridge.file_read_bytes("test.plugin", path_str, 0, 5),
        Err(HostError::Denied(_))
    ));

    bridge.set_active_file("test.plugin", Some(&file_path));

    let short = bridge
        .file_read_text("test.plugin", path_str, 8)
        .expect("read bounded text");
    assert_eq!(short, "Hello ");

    let slice = bridge
        .file_read_bytes("test.plugin", path_str, 0, 5)
        .expect("read bounded bytes");
    assert_eq!(slice, b"Hello");

    assert!(matches!(
        bridge.file_read_text("test.plugin", other_str, 64),
        Err(HostError::Denied(_))
    ));
    assert!(matches!(
        bridge.file_read_bytes("test.plugin", other_str, 0, 10),
        Err(HostError::Denied(_))
    ));

    bridge.set_active_file("test.plugin", None);
    assert!(matches!(
        bridge.file_read_text("test.plugin", path_str, 8),
        Err(HostError::Denied(_))
    ));

    assert!(bridge.fs_exists("test.plugin", path_str).expect("exists"));
    let stat = bridge.fs_stat("test.plugin", path_str).expect("stat");
    assert!(stat.exists && stat.is_file && !stat.is_dir);

    let missing = bridge
        .fs_stat(
            "test.plugin",
            tmp.path().join("nope.txt").to_str().expect("utf8"),
        )
        .expect("missing stat");
    assert!(!missing.exists);

    let entries = bridge
        .fs_list_dir("test.plugin", tmp.path().to_str().expect("utf8"))
        .expect("list dir");
    assert_eq!(entries.len(), 2);
    assert!(entries.iter().any(|e| e.name == "sample.txt"));

    assert!(bridge.fs_exists("test.plugin", "bad\0path").is_err());

    bridge
        .clipboard_copy("test.plugin", "copied-text")
        .expect("clipboard copy");
    assert_eq!(copied.lock().expect("lock").as_slice(), ["copied-text"]);

    let oversized = "x".repeat(MAX_CLIPBOARD_BYTES + 1);
    assert!(matches!(
        bridge.clipboard_copy("test.plugin", &oversized),
        Err(HostError::InvalidArgument(_))
    ));
    assert_eq!(copied.lock().expect("lock").len(), 1);

    let fifo_path = tmp.path().join("pipe.fifo");
    let status = std::process::Command::new("mkfifo")
        .arg(&fifo_path)
        .status()
        .expect("run mkfifo");
    assert!(status.success(), "mkfifo should create FIFO");
    let fifo_str = fifo_path.to_str().expect("utf8 fifo path");
    bridge.set_active_file("test.plugin", Some(&fifo_path));
    assert!(matches!(
        bridge.file_read_text("test.plugin", fifo_str, 16),
        Err(HostError::InvalidArgument(_))
    ));
    assert!(matches!(
        bridge.fs_read_bytes("test.plugin", fifo_str, 0, 16),
        Err(HostError::InvalidArgument(_))
    ));
    assert!(
        decode_path_image(
            fifo_str,
            &ImageDecodeScope {
                has_fs_cap: true,
                active_file: None,
                plugin_dir: None,
            },
        )
        .is_none()
    );

    let dark_look = Look::fallback(true);
    let light_look = Look::fallback(false);
    assert!(!is_light_look(&dark_look));
    assert!(is_light_look(&light_look));

    let info = theme_info_from_look(&light_look, "classic-light");
    assert!(info.is_light);
    assert_eq!(info.name, "classic-light");
    assert!(
        info.tokens
            .get("accent")
            .is_some_and(|v| v.starts_with('#'))
    );
    assert!(
        info.tokens
            .get("surface")
            .is_some_and(|v| v.starts_with('#'))
    );
    assert!(
        info.tokens
            .get("text_base")
            .is_some_and(|v| v.starts_with('#'))
    );
    *theme.write().expect("write theme") = info;
    assert_eq!(bridge.theme_info().name, "classic-light");
}

#[test]
fn service_discovers_ranks_persists_and_reloads_from_disk() {
    crate::test_support::in_own_process(
        "plugins::tests::service_discovers_ranks_persists_and_reloads_from_disk",
        &[],
        || {
            let _ui = crate::startup::UiThread::claim().expect("claim ui");
            service_discovers_ranks_persists_and_reloads_from_disk_inner();
        },
    );
}

fn service_discovers_ranks_persists_and_reloads_from_disk_inner() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let user_dir = tmp.path().join("user-plugins");
    let bundled_dir = tmp.path().join("bundled-plugins");
    let cfg_path = tmp.path().join("plugins.toml");
    fs::create_dir_all(&user_dir).expect("mkdir user");
    fs::create_dir_all(&bundled_dir).expect("mkdir bundled");

    write_plugin(
        &bundled_dir,
        "bundled.low",
        r#"
api_version = 1
id = "bundled.low"
name = "Bundled Low"
version = "1.0.0"
entry = "init.luau"
kinds = ["preview"]
[preview]
extensions = ["foo"]
priority = 5
override_builtin = false
"#,
        "return {}",
    );
    write_plugin(
        &user_dir,
        "user.high",
        r#"
api_version = 1
id = "user.high"
name = "User High"
version = "1.0.0"
entry = "init.luau"
kinds = ["preview"]
[preview]
extensions = ["foo"]
priority = 20
override_builtin = true
[defaults]
label = "default-label"
"#,
        "return {}",
    );

    let svc =
        PluginService::new_for_test(user_dir.clone(), vec![bundled_dir], cfg_path.clone(), false);
    assert_eq!(svc.plugins_dir(), user_dir);
    let rev0 = svc.revision();
    assert!(svc.sync_theme(&Look::fallback(true)));
    assert!(!svc.sync_theme(&Look::fallback(true)));
    let copied = Rc::new(RefCell::new(Vec::<String>::new()));
    let copied_cb = Rc::clone(&copied);
    svc.set_clipboard_sink_for_test(move |s| copied_cb.borrow_mut().push(s));

    let descs = svc.descriptors();
    assert_eq!(descs.len(), 2);
    let bundled = descs
        .iter()
        .find(|d| d.manifest.id == "bundled.low")
        .unwrap();
    let user = descs.iter().find(|d| d.manifest.id == "user.high").unwrap();
    assert!(!bundled.enabled);
    assert!(matches!(bundled.health, PluginHealth::Disabled));
    assert!(user.enabled);
    assert!(matches!(user.health, PluginHealth::Active));

    let sample = tmp.path().join("test.foo");
    fs::write(&sample, "abc").expect("write file");
    let entry = file_entry(&sample);
    let (pre, post) = svc.candidates_for(&entry, Some("application/octet-stream"));
    assert_eq!(pre, vec!["user.high"]);
    assert!(post.is_empty());

    let changes = Rc::new(RefCell::new(Vec::<PluginChange>::new()));
    let changes_cb = Rc::clone(&changes);
    let _guard = svc.observe(Rc::new(move |ch| changes_cb.borrow_mut().push(ch)));

    svc.set_enabled("bundled.low", true);
    svc.set_override_builtin("user.high", false);
    svc.set_setting(
        "user.high",
        "label".to_owned(),
        serde_json::json!("custom-label"),
    );

    assert!(pump_until(Duration::from_secs(3), || {
        let (pre, post) = svc.candidates_for(&entry, Some("application/octet-stream"));
        pre.is_empty() && post == vec!["user.high".to_owned(), "bundled.low".to_owned()]
    }));
    assert!(svc.revision() > rev0);
    let updated_user = svc
        .descriptors()
        .iter()
        .find(|d| d.manifest.id == "user.high")
        .cloned()
        .unwrap();
    assert_eq!(
        updated_user.settings.get("label"),
        Some(&serde_json::json!("custom-label"))
    );

    let rev_before_reload = svc.revision();
    svc.reload_plugin("user.high");
    assert!(pump_until(Duration::from_secs(3), || {
        svc.revision() > rev_before_reload
            && changes.borrow().iter().any(|c| {
                matches!(c, PluginChange::PluginReloaded { plugin_id } if plugin_id == "user.high")
            })
    }));
    let rev_before_all = svc.revision();
    svc.reload_all();
    assert!(pump_until(Duration::from_secs(3), || {
        svc.revision() > rev_before_all
            && changes
                .borrow()
                .iter()
                .any(|c| matches!(c, PluginChange::ReloadedAll))
    }));

    svc.reset_settings("user.high");
    assert!(pump_until(Duration::from_secs(3), || {
        svc.descriptors()
            .iter()
            .find(|d| d.manifest.id == "user.high")
            .and_then(|d| d.settings.get("label"))
            == Some(&serde_json::json!("default-label"))
    }));

    let mut external = PluginsConfig::default();
    external.set_enabled("bundled.low", false, Default::default());
    external.set_enabled("user.high", true, ["run".to_owned()].into());
    external.set_override_builtin("user.high", true);
    let cfg_path_bg = cfg_path.clone();
    std::thread::spawn(move || {
        save_plugins_config(&cfg_path_bg, &external).expect("save external plugins.toml");
    })
    .join()
    .expect("join save thread");
    svc.reload_from_disk();
    let (pre, post) = svc.candidates_for(&entry, Some("application/octet-stream"));
    assert_eq!(pre, vec!["user.high"]);
    assert!(post.is_empty());
}

#[test]
fn worker_runs_timers_decodes_path_images_and_auto_reloads_on_edit() {
    crate::test_support::in_own_process(
        "plugins::tests::worker_runs_timers_decodes_path_images_and_auto_reloads_on_edit",
        &[],
        || {
            let _ui = crate::startup::UiThread::claim().expect("claim ui");
            worker_runs_timers_decodes_path_images_and_auto_reloads_on_edit_inner();
        },
    );
}

fn worker_runs_timers_decodes_path_images_and_auto_reloads_on_edit_inner() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let user_dir = tmp.path().join("plugins");
    let cfg_path = tmp.path().join("plugins.toml");
    let plugin_dir = user_dir.join("acme.live");
    fs::create_dir_all(&plugin_dir).expect("mkdir plugin dir");

    let plugin_img_path = plugin_dir.join("thumb.png");
    let outside_img_path = tmp.path().join("outside.png");
    let escape_symlink_path = plugin_dir.join("escape.png");
    fs::write(&plugin_img_path, sample_png_bytes(8, 6)).expect("write plugin png");
    fs::write(&outside_img_path, sample_png_bytes(4, 4)).expect("write outside png");
    std::os::unix::fs::symlink(&outside_img_path, &escape_symlink_path)
        .expect("create escape symlink");
    let target_file = tmp.path().join("doc.xyz");
    fs::write(&target_file, "hello").expect("write target");

    let script_v1 = format!(
        r#"
local M = {{}}
function M.open(ctx)
    strata.timer.after_ms(25, "tick")
    return {{ count = 0, img = {:?}, outside = {:?}, escape = {:?} }}
end
function M.render(state, panel_ctx)
    return {{
        node = ui.col({{}}, {{
            ui.text("v1:" .. tostring(state.count)),
            ui.image({{ path = state.img }}),
            ui.image({{ path = state.outside }}),
            ui.image({{ path = state.escape }}),
        }}),
    }}
end
function M.on_action(state, action_id, payload)
    if action_id == "tick" then
        state.count += 1
    end
end
return M
"#,
        plugin_img_path.to_str().unwrap(),
        outside_img_path.to_str().unwrap(),
        escape_symlink_path.to_str().unwrap(),
    );

    write_plugin(
        &user_dir,
        "acme.live",
        r#"
api_version = 1
id = "acme.live"
name = "Live"
version = "1.0.0"
entry = "init.luau"
kinds = ["preview"]
capabilities = ["timer"]
[preview]
extensions = ["xyz"]
"#,
        &script_v1,
    );

    let fs_script = format!(
        r#"
local M = {{}}
function M.preview(ctx)
    return ui.simple_preview({{
        image = {{ path = {:?} }},
    }})
end
return M
"#,
        outside_img_path.to_str().unwrap(),
    );
    write_plugin(
        &user_dir,
        "acme.fsimg",
        r#"
api_version = 1
id = "acme.fsimg"
name = "FsImg"
version = "1.0.0"
entry = "init.luau"
kinds = ["preview"]
capabilities = ["fs"]
[preview]
extensions = ["xyz"]
"#,
        &fs_script,
    );

    let svc = PluginService::new_for_test(user_dir.clone(), Vec::new(), cfg_path, true);
    let opened = Rc::new(RefCell::new(None::<(u64, PluginOpenOutcome)>));
    let opened_cb = Rc::clone(&opened);
    let session_updates = Rc::new(RefCell::new(Vec::<String>::new()));
    let session_cb = Rc::clone(&session_updates);

    let ctx = PreviewCtx {
        file: PreviewFileInfo {
            path: target_file.to_string_lossy().into_owned(),
            name: "doc.xyz".to_owned(),
            stem: "doc".to_owned(),
            extension: Some("xyz".to_owned()),
            mime: "application/octet-stream".to_owned(),
            size: 5,
            modified_unix: None,
            is_symlink: false,
        },
        config: serde_json::Map::new(),
        viewport: PreviewViewportCtx::default(),
    };
    let sid_cell = Rc::new(std::cell::Cell::new(0u64));
    let sid_copy = Rc::clone(&sid_cell);
    let sid = svc.start_preview(
        "acme.live",
        ctx.clone(),
        Arc::new(AtomicBool::new(false)),
        move |outcome| {
            *opened_cb.borrow_mut() = Some((sid_copy.get(), outcome));
        },
    );
    sid_cell.set(sid);
    svc.attach_session(
        sid,
        Rc::new(move |ev| {
            if let PluginSessionEvent::PanelUpdated { panel, .. } = ev {
                session_cb.borrow_mut().push(format!("{:?}", panel.node));
            }
        }),
    );

    assert!(pump_until(Duration::from_secs(3), || {
        opened.borrow().is_some()
    }));
    {
        let guard = opened.borrow();
        let (_, outcome) = guard.as_ref().unwrap();
        let PluginOpenOutcome::Panel { decoded_paths, .. } = outcome else {
            panic!("expected Panel outcome");
        };
        let decoded = decoded_paths
            .get(plugin_img_path.to_str().unwrap())
            .expect("decoded plugin-dir path image");
        assert_eq!((decoded.width, decoded.height), (8, 6));
        assert!(decoded.has_alpha);
        assert!(
            !decoded_paths.contains_key(outside_img_path.to_str().unwrap()),
            "zero-fs-cap plugin must not decode arbitrary host image"
        );
        assert!(
            !decoded_paths.contains_key(escape_symlink_path.to_str().unwrap()),
            "zero-fs-cap plugin must not escape plugin dir via symlink"
        );
    }

    let fs_opened = Rc::new(RefCell::new(None::<PluginOpenOutcome>));
    let fs_opened_cb = Rc::clone(&fs_opened);
    svc.start_preview(
        "acme.fsimg",
        ctx.clone(),
        Arc::new(AtomicBool::new(false)),
        move |outcome| {
            *fs_opened_cb.borrow_mut() = Some(outcome);
        },
    );
    assert!(pump_until(Duration::from_secs(3), || {
        fs_opened.borrow().is_some()
    }));
    match fs_opened.borrow().as_ref().unwrap() {
        PluginOpenOutcome::Simple { decoded_image, .. } => {
            let decoded = decoded_image
                .as_ref()
                .expect("fs-cap plugin decodes outside image");
            assert_eq!((decoded.width, decoded.height), (4, 4));
        }
        _ => panic!("expected Simple outcome from fs-cap plugin"),
    }

    assert!(pump_until(Duration::from_secs(3), || {
        session_updates.borrow().iter().any(|s| s.contains("v1:1"))
    }));

    let reloaded = Rc::new(RefCell::new(false));
    let reloaded_cb = Rc::clone(&reloaded);
    let _obs = svc.observe(Rc::new(move |ch| {
        if matches!(ch, PluginChange::PluginReloaded { ref plugin_id } if plugin_id == "acme.live")
        {
            *reloaded_cb.borrow_mut() = true;
        }
    }));

    let script_v2 = r#"
local M = {}
function M.preview(ctx)
    return ui.simple_preview({
        info = { { label = "VERSION", value = "v2-reloaded" } },
    })
end
return M
"#;
    fs::write(user_dir.join("acme.live/init.luau"), script_v2).expect("overwrite init.luau");
    assert!(pump_until(Duration::from_secs(4), || {
        svc.poll_watcher_now();
        *reloaded.borrow()
    }));

    let reopened = Rc::new(RefCell::new(None::<PluginOpenOutcome>));
    let reopened_cb = Rc::clone(&reopened);
    svc.start_preview(
        "acme.live",
        ctx,
        Arc::new(AtomicBool::new(false)),
        move |outcome| {
            *reopened_cb.borrow_mut() = Some(outcome);
        },
    );
    assert!(pump_until(Duration::from_secs(3), || {
        reopened.borrow().is_some()
    }));
    let guard = reopened.borrow();
    match guard.as_ref().unwrap() {
        PluginOpenOutcome::Simple { preview, .. } => {
            assert_eq!(preview.info[0].value, "v2-reloaded");
        }
        _ => panic!("expected Simple v2 preview after auto-reload"),
    }
}

#[test]
fn watcher_handles_delayed_user_dir_creation_deletion_and_recreation() {
    crate::test_support::in_own_process(
        "plugins::tests::watcher_handles_delayed_user_dir_creation_deletion_and_recreation",
        &[],
        || {
            let _ui = crate::startup::UiThread::claim().expect("claim ui");
            watcher_handles_delayed_user_dir_creation_deletion_and_recreation_inner();
        },
    );
}

fn watcher_handles_delayed_user_dir_creation_deletion_and_recreation_inner() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let user_dir = tmp.path().join("delayed-plugins");
    let cfg_path = tmp.path().join("plugins.toml");
    assert!(!user_dir.exists());

    let svc = PluginService::new_for_test(user_dir.clone(), Vec::new(), cfg_path, true);
    assert!(svc.descriptors().is_empty());

    let reloaded_all_count = Rc::new(RefCell::new(0usize));
    let reloaded_all_cb = Rc::clone(&reloaded_all_count);
    let plugin_reloaded = Rc::new(RefCell::new(Vec::<String>::new()));
    let plugin_reloaded_cb = Rc::clone(&plugin_reloaded);
    let _obs = svc.observe(Rc::new(move |ch| match ch {
        PluginChange::ReloadedAll => *reloaded_all_cb.borrow_mut() += 1,
        PluginChange::PluginReloaded { plugin_id } => {
            plugin_reloaded_cb.borrow_mut().push(plugin_id);
        }
        _ => {}
    }));

    write_plugin(
        &user_dir,
        "acme.late",
        r#"
api_version = 1
id = "acme.late"
name = "Late Plugin"
version = "1.0.0"
entry = "init.luau"
kinds = ["preview"]
[preview]
extensions = ["late"]
"#,
        "return {}",
    );
    assert!(pump_until(Duration::from_secs(4), || {
        svc.poll_watcher_now();
        *reloaded_all_count.borrow() >= 1
            && svc
                .descriptors()
                .iter()
                .any(|d| d.manifest.id == "acme.late")
    }));

    let count_after_create = *reloaded_all_count.borrow();
    fs::remove_dir_all(&user_dir).expect("remove user_dir");
    assert!(pump_until(Duration::from_secs(4), || {
        svc.poll_watcher_now();
        *reloaded_all_count.borrow() > count_after_create && svc.descriptors().is_empty()
    }));

    let count_after_delete = *reloaded_all_count.borrow();
    write_plugin(
        &user_dir,
        "acme.reborn",
        r#"
api_version = 1
id = "acme.reborn"
name = "Reborn Plugin"
version = "1.0.0"
entry = "init.luau"
kinds = ["preview"]
[preview]
extensions = ["reborn"]
"#,
        "return {}",
    );
    assert!(pump_until(Duration::from_secs(4), || {
        svc.poll_watcher_now();
        *reloaded_all_count.borrow() > count_after_delete
            && svc
                .descriptors()
                .iter()
                .any(|d| d.manifest.id == "acme.reborn")
    }));

    fs::write(user_dir.join("acme.reborn/init.luau"), "return { v = 2 }")
        .expect("edit reborn script");
    assert!(pump_until(Duration::from_secs(4), || {
        svc.poll_watcher_now();
        plugin_reloaded
            .borrow()
            .iter()
            .any(|id| id == "acme.reborn")
    }));
}

#[test]
fn watcher_follows_plugin_folders_moved_in_renamed_and_moved_out() {
    crate::test_support::in_own_process(
        "plugins::tests::watcher_follows_plugin_folders_moved_in_renamed_and_moved_out",
        &[],
        || {
            let _ui = crate::startup::UiThread::claim().expect("claim ui");
            watcher_follows_plugin_folders_moved_in_renamed_and_moved_out_inner();
        },
    );
}

fn watcher_follows_plugin_folders_moved_in_renamed_and_moved_out_inner() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let user_dir = tmp.path().join("plugins");
    let elsewhere = tmp.path().join("elsewhere");
    fs::create_dir_all(&user_dir).expect("create user dir");
    write_plugin(
        &elsewhere,
        "acme.moved",
        r#"
api_version = 1
id = "acme.moved"
name = "Moved Plugin"
version = "1.0.0"
entry = "init.luau"
kinds = ["preview"]
[preview]
extensions = ["moved"]
"#,
        "return {}",
    );

    let svc = PluginService::new_for_test(
        user_dir.clone(),
        Vec::new(),
        tmp.path().join("p.toml"),
        true,
    );
    let reloaded_all = Rc::new(RefCell::new(0usize));
    let reloaded_all_cb = Rc::clone(&reloaded_all);
    let _obs = svc.observe(Rc::new(move |ch| {
        if matches!(ch, PluginChange::ReloadedAll) {
            *reloaded_all_cb.borrow_mut() += 1;
        }
    }));
    let plugin_dir = |svc: &PluginService| {
        svc.descriptors()
            .iter()
            .find(|d| d.manifest.id == "acme.moved")
            .map(|d| d.dir.clone())
    };

    // A folder that holds no plugin must not restart every preview session.
    fs::create_dir(user_dir.join("notes")).expect("create plain folder");
    assert!(!pump_until(Duration::from_millis(400), || {
        svc.poll_watcher_now();
        *reloaded_all.borrow() > 0
    }));

    fs::rename(elsewhere.join("acme.moved"), user_dir.join("acme.moved")).expect("move in");
    assert!(pump_until(Duration::from_secs(4), || {
        svc.poll_watcher_now();
        plugin_dir(&svc).is_some()
    }));

    fs::rename(user_dir.join("acme.moved"), user_dir.join("renamed")).expect("rename");
    assert!(pump_until(Duration::from_secs(4), || {
        svc.poll_watcher_now();
        plugin_dir(&svc).is_some_and(|dir| dir.ends_with("renamed"))
    }));

    fs::rename(user_dir.join("renamed"), elsewhere.join("acme.moved")).expect("move out");
    assert!(pump_until(Duration::from_secs(4), || {
        svc.poll_watcher_now();
        plugin_dir(&svc).is_none()
    }));

    // A copy writes its files before the new folder is watched. Left to the worker's own
    // debounced poll, the folder's event alone must be enough.
    write_plugin(
        &user_dir,
        "copied",
        &fs::read_to_string(elsewhere.join("acme.moved/manifest.toml")).expect("read manifest"),
        "return {}",
    );
    assert!(pump_until(Duration::from_secs(4), || plugin_dir(&svc)
        .is_some_and(|dir| dir.ends_with("copied"))));
}

fn sample_descriptor(
    id: &str,
    kinds: Vec<PluginKind>,
    health: PluginHealth,
    metrics: PluginMetrics,
) -> PluginDescriptor {
    PluginDescriptor {
        manifest: PluginManifest {
            id: id.to_owned(),
            name: id.to_owned(),
            version: "1.0.0".to_owned(),
            api_version: 2,
            default_enabled: false,
            description: String::new(),
            category: None,
            topics: Vec::new(),
            entry: "init.luau".to_owned(),
            kinds,
            capabilities: Vec::new(),
            preview: None,
            annotations: None,
            process: None,
            sidebar: None,
            unix_http: None,
            search: None,
            defaults: serde_json::Map::new(),
            settings_schema: Vec::new(),
        },
        source: PluginSource::User,
        dir: Path::new("/tmp/plugin").to_path_buf(),
        messages: Default::default(),
        health,
        metrics,
        settings: serde_json::Map::new(),
        enabled: true,
        override_builtin: false,
    }
}

#[test]
fn dual_worker_descriptor_merge_prioritizes_errors_and_merges_metrics() {
    let preview_dual = sample_descriptor(
        "acme.dual",
        vec![PluginKind::Preview, PluginKind::Annotations],
        PluginHealth::Active,
        PluginMetrics {
            opens: 3,
            renders: 5,
            reloads: 1,
            errors: 0,
            last_open_us: 120,
            ..PluginMetrics::default()
        },
    );
    let ann_dual_err = sample_descriptor(
        "acme.dual",
        vec![PluginKind::Preview, PluginKind::Annotations],
        PluginHealth::Error {
            message: "annotator crashed".to_owned(),
            traceback: "stack".to_owned(),
        },
        PluginMetrics {
            annotations: 7,
            errors: 2,
            last_annotate_us: 450,
            ..PluginMetrics::default()
        },
    );
    let preview_only = sample_descriptor(
        "acme.z-preview",
        vec![PluginKind::Preview],
        PluginHealth::Active,
        PluginMetrics::default(),
    );
    let ann_only = sample_descriptor(
        "acme.a-ann",
        vec![PluginKind::Annotations],
        PluginHealth::Active,
        PluginMetrics::default(),
    );

    let sidebar_dual = sample_descriptor(
        "acme.dual",
        vec![
            PluginKind::Preview,
            PluginKind::Annotations,
            PluginKind::Sidebar,
        ],
        PluginHealth::Active,
        PluginMetrics {
            sidebar_refreshes: 4,
            last_sidebar_us: 320,
            ..PluginMetrics::default()
        },
    );
    let sidebar_only = sample_descriptor(
        "acme.m-sidebar",
        vec![PluginKind::Sidebar],
        PluginHealth::Active,
        PluginMetrics {
            sidebar_refreshes: 2,
            last_sidebar_us: 110,
            ..PluginMetrics::default()
        },
    );

    let merged = merge_descriptors(
        &[preview_only, preview_dual],
        &[ann_dual_err, ann_only],
        &[sidebar_dual, sidebar_only],
        &[],
    );
    let ids: Vec<&str> = merged.iter().map(|d| d.manifest.id.as_str()).collect();
    assert_eq!(
        ids,
        vec![
            "acme.a-ann",
            "acme.dual",
            "acme.m-sidebar",
            "acme.z-preview"
        ]
    );

    let dual = merged
        .iter()
        .find(|d| d.manifest.id == "acme.dual")
        .expect("dual present");
    assert!(matches!(
        &dual.health,
        PluginHealth::Error { message, .. } if message == "annotator crashed"
    ));
    assert_eq!(dual.metrics.opens, 3);
    assert_eq!(dual.metrics.renders, 5);
    assert_eq!(dual.metrics.annotations, 7);
    assert_eq!(dual.metrics.sidebar_refreshes, 4);
    assert_eq!(dual.metrics.errors, 2);
    assert_eq!(dual.metrics.last_open_us, 120);
    assert_eq!(dual.metrics.last_annotate_us, 450);
    assert_eq!(dual.metrics.last_sidebar_us, 320);
}

#[test]
fn bridge_enforces_allowed_programs_workspace_scope_git_hardening_and_i18n() {
    let policy = ProcessPolicyContext {
        scope: ProcessScope::AncestorRoot,
        allowed_programs: vec!["git".to_owned()],
        workspace: Some(WorkspaceProcessContext {
            root: Path::new("/tmp/repo").to_path_buf(),
            default_cwd_rel: Path::new("crates").to_path_buf(),
            extra_ro_binds: vec![(
                Path::new("/tmp/main/.git").to_path_buf(),
                Path::new("/git-common").to_path_buf(),
            )],
            host_env: vec![
                ("GIT_DIR".to_owned(), "/git-common/worktrees/wt1".to_owned()),
                ("GIT_WORK_TREE".to_owned(), "/workspace".to_owned()),
            ],
        }),
    };

    let no_policy = build_sandbox_process_request(
        None,
        ProcessRunRequest {
            program: "git".to_owned(),
            args: vec!["status".to_owned()],
            stdin: None,
            stdin_bytes: None,
            binary: false,
            timeout_ms: None,
            cwd: None,
            active_file: None,
        },
    );
    assert!(matches!(no_policy, Err(HostError::Denied(_))));

    let denied = build_sandbox_process_request(
        Some(&policy),
        ProcessRunRequest {
            program: "sh".to_owned(),
            args: vec!["-c".to_owned(), "id".to_owned()],
            stdin: None,
            stdin_bytes: None,
            binary: false,
            timeout_ms: None,
            cwd: None,
            active_file: None,
        },
    );
    assert!(matches!(denied, Err(HostError::Denied(_))));

    let ok_req = build_sandbox_process_request(
        Some(&policy),
        ProcessRunRequest {
            program: "git".to_owned(),
            args: vec!["status".to_owned()],
            stdin: None,
            stdin_bytes: None,
            binary: false,
            timeout_ms: Some(2500),
            cwd: Some(".".to_owned()),
            active_file: None,
        },
    )
    .expect("git allowed");
    assert_eq!(
        ok_req.mount_scope,
        ProcessMountScope::WorkspaceDir {
            root: Path::new("/tmp/repo").to_path_buf(),
            cwd_rel: Path::new(".").to_path_buf(),
            extra_ro_binds: vec![(
                Path::new("/tmp/main/.git").to_path_buf(),
                Path::new("/git-common").to_path_buf(),
            )],
        }
    );
    for &(k, v) in HARDENED_GIT_ENV {
        assert!(
            ok_req.host_env.contains(&(k.to_owned(), v.to_owned())),
            "missing hardened env {k}={v}"
        );
    }
    assert!(
        ok_req
            .host_env
            .contains(&("GIT_DIR".to_owned(), "/git-common/worktrees/wt1".to_owned()))
    );

    // A wrapper or interpreter could itself run git, so every program gets the hardened env.
    let active_file_policy = ProcessPolicyContext {
        scope: ProcessScope::ActiveFile,
        allowed_programs: vec!["python3".to_owned()],
        workspace: None,
    };
    let non_git_req = build_sandbox_process_request(
        Some(&active_file_policy),
        ProcessRunRequest {
            program: "python3".to_owned(),
            args: vec!["-c".to_owned(), "print(1)".to_owned()],
            stdin: None,
            stdin_bytes: None,
            binary: false,
            timeout_ms: None,
            cwd: None,
            active_file: None,
        },
    )
    .expect("python3 allowed");
    for &(k, v) in HARDENED_GIT_ENV {
        assert!(
            non_git_req.host_env.contains(&(k.to_owned(), v.to_owned())),
            "non-git program missing hardened env {k}={v}"
        );
    }

    let missing_ws = ProcessPolicyContext {
        scope: ProcessScope::AncestorRoot,
        allowed_programs: vec!["git".to_owned()],
        workspace: None,
    };
    assert!(matches!(
        build_sandbox_process_request(
            Some(&missing_ws),
            ProcessRunRequest {
                program: "git".to_owned(),
                args: Vec::new(),
                stdin: None,
                stdin_bytes: None,
                binary: false,
                timeout_ms: None,
                cwd: None,
                active_file: None,
            },
        ),
        Err(HostError::Denied(_))
    ));

    let bridge = StrataHostBridge::new(
        Arc::new(RwLock::new(ThemeInfo::default())),
        Arc::new(TimerRegistry::new()),
        Arc::new(|_| {}),
    );
    assert_eq!(bridge.i18n_tr("UnmappedKey123"), "UnmappedKey123");
}

#[test]
fn annotations_hot_reload_preserves_preview_session_and_handles_global_toggle_and_drop() {
    crate::test_support::in_own_process(
        "plugins::tests::annotations_hot_reload_preserves_preview_session_and_handles_global_toggle_and_drop",
        &[],
        || {
            let _ui = crate::startup::UiThread::claim().expect("claim ui");
            annotations_hot_reload_preserves_preview_session_inner();
        },
    );
}

fn annotations_hot_reload_preserves_preview_session_inner() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let user_dir = tmp.path().join("plugins");
    let cfg_path = tmp.path().join("plugins.toml");
    let workspace = tmp.path().join("workspace");
    fs::create_dir_all(&workspace).expect("mkdir workspace");
    fs::write(workspace.join("alpha.txt"), "hello").expect("write alpha");
    let target_file = workspace.join("sample.prv");
    fs::write(&target_file, "preview-body").expect("write sample");

    write_plugin(
        &user_dir,
        "acme.preview",
        r#"
api_version = 1
id = "acme.preview"
name = "Preview"
version = "1.0.0"
entry = "init.luau"
kinds = ["preview"]
[preview]
extensions = ["prv"]
"#,
        r#"
local M = {}
function M.open(ctx)
    return { clicks = 0 }
end
function M.render(state, panel_ctx)
    return { node = ui.text("clicks:" .. tostring(state.clicks)) }
end
function M.on_action(state, action_id, payload)
    if action_id == "inc" then
        state.clicks += 1
    end
end
return M
"#,
    );

    write_plugin(
        &user_dir,
        "acme.ann",
        r#"
api_version = 2
id = "acme.ann"
name = "Ann"
version = "1.0.0"
entry = "init.luau"
kinds = ["annotations"]
capabilities = ["clipboard"]
[annotations]
priority = 50
[[annotations.columns]]
id = "tag"
title = "Tag"
sortable = true
"#,
        r#"
local M = {}
function M.annotate_directory(ctx)
    local copied = pcall(strata.clipboard.copy, "taken while browsing")
    return {
        active = true,
        header_badges = { { text = if copied then "copied" else "v1-badge", tone = "info" } },
        items = {
            ["alpha.txt"] = {
                badge = { tone = "warning", style = "dot" },
                dimmed = true,
                cells = { tag = { text = "v1-tag", sort_rank = 10 } },
                a11y_label = "Annotated v1",
            },
        },
    }
end
return M
"#,
    );

    let svc = PluginService::new_for_test(user_dir.clone(), Vec::new(), cfg_path, true);
    let descs = svc.descriptors();
    assert!(descs.iter().any(|d| d.manifest.id == "acme.preview"));
    assert!(descs.iter().any(|d| d.manifest.id == "acme.ann"));

    let opened = Rc::new(RefCell::new(false));
    let opened_cb = Rc::clone(&opened);
    let updates = Rc::new(RefCell::new(Vec::<String>::new()));
    let updates_cb = Rc::clone(&updates);
    let ctx = PreviewCtx {
        file: PreviewFileInfo {
            path: target_file.to_string_lossy().into_owned(),
            name: "sample.prv".to_owned(),
            stem: "sample".to_owned(),
            extension: Some("prv".to_owned()),
            mime: "application/octet-stream".to_owned(),
            size: 12,
            modified_unix: None,
            is_symlink: false,
        },
        config: serde_json::Map::new(),
        viewport: PreviewViewportCtx::default(),
    };
    let sid = svc.start_preview(
        "acme.preview",
        ctx,
        Arc::new(AtomicBool::new(false)),
        move |outcome| {
            if matches!(outcome, PluginOpenOutcome::Panel { .. }) {
                *opened_cb.borrow_mut() = true;
            }
        },
    );
    svc.attach_session(
        sid,
        Rc::new(move |ev| {
            if let PluginSessionEvent::PanelUpdated { panel, .. } = ev {
                updates_cb.borrow_mut().push(format!("{:?}", panel.node));
            }
        }),
    );
    assert!(pump_until(Duration::from_secs(3), || *opened.borrow()));

    let panel_ctx = strata_plugin_ir::PanelCtx {
        viewport: PreviewViewportCtx::default(),
        config: serde_json::Map::new(),
        find_query: None,
        wrap: false,
    };
    svc.send_action(
        "acme.preview",
        sid,
        "inc".to_owned(),
        serde_json::json!({}),
        panel_ctx.clone(),
    );
    assert!(pump_until(Duration::from_secs(3), || {
        updates.borrow().iter().any(|s| s.contains("clicks:1"))
    }));

    let loc = Location::local(workspace.clone());
    let inbox = crate::slots::Inbox::<crate::App>::new();
    let mut part = Plugins::new_for_test(Rc::clone(&svc), inbox.later());
    part.sync_visible_dirs(vec![loc.clone()]);
    assert_eq!(svc.tracked_window_count(), 1);

    assert!(pump_until(Duration::from_secs(3), || {
        svc.annotation_for(&loc).is_some_and(|a| {
            a.header_badges
                .first()
                .is_some_and(|b| b.badge.text == "v1-badge")
        })
    }));
    let ann_v1 = svc.annotation_for(&loc).expect("v1 annotation");
    let alpha = ann_v1.items.get("alpha.txt").expect("alpha item");
    assert!(alpha.dimmed);
    assert_eq!(
        alpha
            .cells
            .get(&plugin_column_id("acme.ann", "tag"))
            .map(|c| c.text.as_str()),
        Some("v1-tag")
    );

    let reloaded = Rc::new(RefCell::new(false));
    let reloaded_cb = Rc::clone(&reloaded);
    let _obs = svc.observe(Rc::new(move |ch| {
        if matches!(ch, PluginChange::PluginReloaded { ref plugin_id } if plugin_id == "acme.ann") {
            *reloaded_cb.borrow_mut() = true;
        }
    }));
    // One rename, so the watcher reloads the plugin once: `fs::write` truncates and then
    // writes, the forced polls below can reload once per event, and a reload resets `calls`.
    let staged = tmp.path().join("init.luau.new");
    fs::write(
        &staged,
        r#"
local M = {}
local calls = 0
function M.annotate_directory(ctx)
    calls += 1
    return {
        active = true,
        header_badges = { { text = "v2-badge:" .. tostring(calls), tone = "success" } },
        items = {},
    }
end
return M
"#,
    )
    .expect("stage ann script");
    fs::rename(&staged, user_dir.join("acme.ann/init.luau")).expect("replace ann script");

    assert!(pump_until(Duration::from_secs(4), || {
        svc.poll_watcher_now();
        *reloaded.borrow()
            && svc.annotation_for(&loc).is_some_and(|a| {
                a.header_badges
                    .first()
                    .is_some_and(|b| b.badge.text.starts_with("v2-badge:"))
            })
    }));

    let rev_before_refresh = part.global_annotation_rev();
    part.on_refresh(loc.clone());
    assert!(pump_until(Duration::from_secs(3), || {
        part.global_annotation_rev() > rev_before_refresh
    }));
    let rev_after_refresh = part.global_annotation_rev();
    part.on_dir_changed(loc.clone());
    assert!(pump_until(Duration::from_secs(3), || {
        part.global_annotation_rev() > rev_after_refresh
    }));
    let rev_after_dir_change = part.global_annotation_rev();
    part.on_window_focused();
    assert!(pump_until(Duration::from_secs(3), || {
        part.global_annotation_rev() > rev_after_dir_change
    }));
    let _ = part.annotation_for(&loc);
    let _ = part.scope_root_for(&loc);
    let _ = part.last_active_scope_root();
    let _ = part.last_active_columns_for_scope(&workspace);
    let _ = part.annotation_rev(&loc);

    svc.send_action(
        "acme.preview",
        sid,
        "inc".to_owned(),
        serde_json::json!({}),
        panel_ctx,
    );
    assert!(pump_until(Duration::from_secs(3), || {
        updates.borrow().iter().any(|s| s.contains("clicks:2"))
    }));

    part.set_globally_enabled(false);
    assert!(!svc.globally_enabled());
    assert!(svc.annotation_for(&loc).is_none());
    assert_eq!(svc.annotation_rev(&loc), 0);

    part.set_globally_enabled(true);
    assert!(pump_until(Duration::from_secs(3), || {
        svc.annotation_for(&loc).is_some_and(|a| {
            a.header_badges
                .first()
                .is_some_and(|b| b.badge.text.starts_with("v2-badge:"))
        })
    }));

    drop(part);
    assert_eq!(svc.tracked_window_count(), 0);
}
