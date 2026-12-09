// SPDX-License-Identifier: MIT

use std::fs;
use std::io::{Read, Write};
use std::os::unix::net::UnixListener;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use strata_desktop::settings::plugins::PluginsConfig;
use strata_plugin_ir::{
    MAX_SIDEBAR_SECTIONS_GLOBAL, PluginDescriptor, PluginHealth, PluginKind, PluginManifest,
    PluginMetrics, PluginSource, SidebarItem, SidebarManifest, SidebarRefreshTrigger,
    SidebarSectionDeclaration, SidebarSectionUpdate, SidebarSnapshot,
};

use super::SidebarPluginStore;
use crate::plugins::PluginService;

fn pump_glib_until(timeout: Duration, mut pred: impl FnMut() -> bool) -> bool {
    let ctx = glib::MainContext::default();
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        while ctx.iteration(false) {}
        if pred() {
            return true;
        }
        thread::sleep(Duration::from_millis(10));
    }
    while ctx.iteration(false) {}
    pred()
}

fn make_sidebar_descriptor(
    id: &str,
    priority: i32,
    sections: Vec<SidebarSectionDeclaration>,
    source: PluginSource,
    default_enabled: bool,
) -> PluginDescriptor {
    PluginDescriptor {
        manifest: PluginManifest {
            id: id.to_owned(),
            name: id.to_owned(),
            version: "1.0.0".to_owned(),
            api_version: 3,
            default_enabled,
            description: String::new(),
            entry: "init.luau".to_owned(),
            kinds: vec![PluginKind::Sidebar],
            capabilities: Vec::new(),
            preview: None,
            annotations: None,
            process: None,
            sidebar: Some(SidebarManifest {
                priority,
                refresh_interval_ms: None,
                sections,
            }),
            unix_http: None,
            defaults: serde_json::Map::new(),
            settings_schema: Vec::new(),
        },
        source,
        dir: Path::new("/tmp/plugin").to_path_buf(),
        health: PluginHealth::Active,
        metrics: PluginMetrics::default(),
        settings: serde_json::Map::new(),
        enabled: true,
        override_builtin: false,
    }
}

fn decl_section(id: &str, title: &str, default_collapsed: bool) -> SidebarSectionDeclaration {
    SidebarSectionDeclaration {
        id: id.to_owned(),
        title: title.to_owned(),
        default_collapsed,
        hide_when_empty: true,
        claim_mounted_shares: false,
    }
}

#[test]
fn store_orders_by_priority_desc_then_id_and_caps_globally() {
    let mut store = SidebarPluginStore::default();
    let mut descriptors = Vec::new();
    for idx in 0..5 {
        let id = format!("acme.p{idx}");
        descriptors.push(make_sidebar_descriptor(
            &id,
            if idx == 3 { 100 } else { 10 },
            vec![decl_section("b", "B", false), decl_section("a", "A", true)],
            PluginSource::User,
            true,
        ));
    }
    let mut cfg = PluginsConfig::default();
    cfg.set_sidebar_section_collapsed("acme.p3", "a".to_owned(), false);

    assert!(store.recompose(&descriptors, &cfg, true));
    let composed = store.sections();
    assert_eq!(composed.len(), MAX_SIDEBAR_SECTIONS_GLOBAL);
    assert_eq!(composed[0].key, "acme.p3:a");
    assert!(!composed[0].collapsed, "saved collapse override applies");
    assert_eq!(composed[1].key, "acme.p3:b");
    assert_eq!(composed[2].key, "acme.p0:a");
    assert!(composed[2].collapsed, "default_collapsed applies");

    // Re-running with identical state does not bump revision.
    let rev = store.rev();
    assert!(!store.recompose(&descriptors, &cfg, true));
    assert_eq!(store.rev(), rev);

    // Globally disabling clears all composed sections.
    assert!(store.recompose(&descriptors, &cfg, false));
    assert!(store.sections().is_empty());
}

#[test]
fn store_applies_snapshot_and_clears_disabled_plugin() {
    let mut store = SidebarPluginStore::default();
    let desc = make_sidebar_descriptor(
        "acme.net",
        50,
        vec![decl_section("peers", "PEERS", false)],
        PluginSource::User,
        true,
    );
    let mut cfg = PluginsConfig::default();
    store.upsert_snapshot(
        "acme.net".to_owned(),
        SidebarSnapshot {
            sections: vec![SidebarSectionUpdate {
                id: "peers".to_owned(),
                items: vec![SidebarItem {
                    id: "host1".to_owned(),
                    label: "Host 1".to_owned(),
                    subtitle: None,
                    icon: None,
                    uri: Some("sftp://host1/".to_owned()),
                    match_uris: Vec::new(),
                    badge: None,
                    disabled: false,
                    actions: Vec::new(),
                }],
                empty_text: None,
                error_text: None,
            }],
        },
    );
    assert!(store.recompose(std::slice::from_ref(&desc), &cfg, true));
    assert_eq!(store.sections()[0].items.len(), 1);
    assert_eq!(store.sections()[0].items[0].id, "host1");

    cfg.set_enabled("acme.net", false);
    assert!(store.recompose(&[desc], &cfg, true));
    assert!(store.sections().is_empty());
}

#[test]
fn service_runs_sidebar_plugin_unix_http_and_blocks_background_clipboard() {
    crate::test_support::in_own_process(
        "plugins::sidebar::tests::service_runs_sidebar_plugin_unix_http_and_blocks_background_clipboard",
        &[],
        || {
            let _ui = crate::startup::UiThread::claim().expect("claim ui");
            service_runs_sidebar_plugin_unix_http_and_blocks_background_clipboard_inner();
        },
    );
}

fn service_runs_sidebar_plugin_unix_http_and_blocks_background_clipboard_inner() {
    let tmp = tempfile::Builder::new()
        .prefix("ssb-")
        .tempdir_in("/tmp")
        .expect("tempdir");
    let sock_path = tmp.path().join("ts.sock");
    let listener = UnixListener::bind(&sock_path).expect("bind test unix socket");
    let server = thread::spawn(move || {
        if let Ok((mut stream, _)) = listener.accept() {
            let mut buf = [0u8; 1024];
            let _ = stream.read(&mut buf);
            let body = r#"{"host":"alpha.ts.net"}"#;
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{body}",
                body.len()
            );
            let _ = stream.write_all(resp.as_bytes());
        }
    });

    let user_dir = tmp.path().join("plugins");
    let plugin_dir = user_dir.join("acme.sb");
    fs::create_dir_all(&plugin_dir).expect("create plugin dir");
    let manifest = format!(
        r#"
id = "acme.sb"
name = "Test Sidebar"
version = "1.0.0"
api_version = 3
kinds = ["sidebar"]
capabilities = ["unix_http", "clipboard"]

[sidebar]
priority = 50

[[sidebar.sections]]
id = "hosts"
title = "HOSTS"

[unix_http]
allowed_sockets = ["{}"]
allowed_paths = ["/status"]
"#,
        sock_path.display()
    );
    fs::write(plugin_dir.join("manifest.toml"), manifest).expect("write manifest");
    let script = format!(
        r#"
local M = {{}}
function M.sidebar_items(ctx)
    local clip_ok = pcall(function()
        strata.clipboard.copy("hijack")
    end)
    local resp = strata.unix_http.get({{
        socket = "{}",
        path = "/status",
    }})
    local data = strata.json.decode(resp.body)
    return {{
        sections = {{
            {{
                id = "hosts",
                items = {{
                    {{
                        id = "h1",
                        label = data.host .. (clip_ok and ":LEAK" or ":SAFE"),
                        uri = "sftp://" .. data.host .. "/",
                    }},
                }},
            }},
        }},
    }}
end
return M
"#,
        sock_path.display()
    );
    fs::write(plugin_dir.join("init.luau"), script).expect("write script");

    let cfg_path = tmp.path().join("plugins.toml");
    let svc = PluginService::new_for_test(user_dir, Vec::new(), cfg_path, false);
    let copied = Arc::new(Mutex::new(Vec::<String>::new()));
    let copied_sink = Arc::clone(&copied);
    svc.set_clipboard_sink_for_test(move |t| copied_sink.lock().unwrap().push(t));

    svc.refresh_sidebar_plugin("acme.sb", SidebarRefreshTrigger::Manual);
    let ok = pump_glib_until(Duration::from_secs(3), || {
        svc.composed_sidebar_sections()
            .first()
            .is_some_and(|sec| !sec.items.is_empty())
    });
    assert!(
        ok,
        "expected sidebar snapshot from unix_http plugin; rev={} sections={:?} descriptors={:?}",
        svc.global_sidebar_rev(),
        svc.composed_sidebar_sections(),
        svc.descriptors()
    );

    let sections = svc.composed_sidebar_sections();
    assert_eq!(sections.len(), 1);
    assert_eq!(sections[0].items[0].label, "alpha.ts.net:SAFE");
    assert!(
        copied.lock().unwrap().is_empty(),
        "background sidebar_items must never write to clipboard"
    );

    // Disabling immediately clears composed sections synchronously.
    svc.set_enabled("acme.sb", false);
    assert!(svc.composed_sidebar_sections().is_empty());

    let _ = server.join();
}

#[test]
fn invoke_sidebar_action_allows_scoped_clipboard_triggers_refresh_and_drops_stale_epoch() {
    crate::test_support::in_own_process(
        "plugins::sidebar::tests::invoke_sidebar_action_allows_scoped_clipboard_triggers_refresh_and_drops_stale_epoch",
        &[],
        || {
            let _ui = crate::startup::UiThread::claim().expect("claim ui");
            invoke_sidebar_action_inner();
        },
    );
}

fn invoke_sidebar_action_inner() {
    let tmp = tempfile::Builder::new()
        .prefix("ssa-")
        .tempdir_in("/tmp")
        .expect("tempdir");
    let user_dir = tmp.path().join("plugins");
    let plugin_dir = user_dir.join("acme.act");
    fs::create_dir_all(&plugin_dir).expect("create plugin dir");
    fs::write(
        plugin_dir.join("manifest.toml"),
        r#"
id = "acme.act"
name = "Action Sidebar"
version = "1.0.0"
api_version = 3
kinds = ["sidebar"]
capabilities = ["clipboard"]

[sidebar]
priority = 40

[[sidebar.sections]]
id = "nodes"
title = "NODES"
"#,
    )
    .expect("write manifest");
    fs::write(
        plugin_dir.join("init.luau"),
        r#"
local M = {}
local count = 0
function M.sidebar_items(ctx)
    count += 1
    local bg_clip_ok = pcall(function()
        strata.clipboard.copy("bg-leak")
    end)
    return {
        sections = {
            {
                id = "nodes",
                items = {
                    {
                        id = "n1",
                        label = ctx.trigger .. ":" .. tostring(count) .. ":" .. (bg_clip_ok and "LEAK" or "DENIED"),
                        actions = {
                            { id = "act", label = "Run", kind = "callback" },
                            { id = "stale", label = "Stale", kind = "callback" },
                        },
                    },
                },
            },
        },
    }
end

function M.on_sidebar_action(ctx)
    if ctx.action_id == "act" then
        strata.clipboard.copy("direct-action-copy")
        return {
            copy_text = "result-action-copy",
            refresh = true,
        }
    end
    if ctx.action_id == "stale" then
        return {
            copy_text = "stale-copy-must-drop",
            refresh = false,
        }
    end
    return nil
end
return M
"#,
    )
    .expect("write script");

    let cfg_path = tmp.path().join("plugins.toml");
    let svc = PluginService::new_for_test(user_dir, Vec::new(), cfg_path, false);
    let copied = Arc::new(Mutex::new(Vec::<String>::new()));
    let copied_sink = Arc::clone(&copied);
    svc.set_clipboard_sink_for_test(move |t| copied_sink.lock().unwrap().push(t));

    // Register a live window inbox so ActionCompleted can target window_id = 42.
    let inbox = crate::slots::Inbox::<crate::App>::new();
    let later = inbox.later();
    svc.register_window(42, later.downgrade());

    // Initial startup refresh runs with clipboard denied.
    assert!(pump_glib_until(Duration::from_secs(3), || {
        svc.composed_sidebar_sections()
            .first()
            .and_then(|s| s.items.first())
            .is_some_and(|i| i.label == "startup:1:DENIED")
    }));
    assert!(copied.lock().unwrap().is_empty());

    // User-initiated on_sidebar_action permits strata.clipboard.copy, delivers ActionCompleted
    // copy_text, and triggers an immediate SidebarRefreshTrigger::Action refresh.
    svc.invoke_sidebar_action("acme.act", "nodes", "n1", "act", 42);
    assert!(pump_glib_until(Duration::from_secs(3), || {
        let clips = copied.lock().unwrap();
        let has_both = clips.iter().any(|c| c == "direct-action-copy")
            && clips.iter().any(|c| c == "result-action-copy");
        let refreshed = svc
            .composed_sidebar_sections()
            .first()
            .and_then(|s| s.items.first())
            .is_some_and(|i| i.label == "action:2:DENIED");
        has_both && refreshed
    }));

    // Stale-epoch ActionCompleted must be dropped: invoke an action then immediately bump
    // sidebar_epoch via reload_plugin before pumping GLib.
    copied.lock().unwrap().clear();
    svc.invoke_sidebar_action("acme.act", "nodes", "n1", "stale", 42);
    svc.reload_plugin("acme.act");
    // Wait until the reload's post-reload refresh completes so any stale ActionCompleted has
    // already been delivered and discarded.
    assert!(pump_glib_until(Duration::from_secs(3), || {
        svc.composed_sidebar_sections()
            .first()
            .and_then(|s| s.items.first())
            .is_some_and(|i| i.label == "config_change:1:DENIED")
    }));
    assert!(
        !copied
            .lock()
            .unwrap()
            .iter()
            .any(|c| c == "stale-copy-must-drop"),
        "stale-epoch ActionCompleted copy_text must be dropped; got {:?}",
        copied.lock().unwrap()
    );
}

#[test]
fn top_level_init_luau_unix_http_is_denied_on_enable() {
    crate::test_support::in_own_process(
        "plugins::sidebar::tests::top_level_init_luau_unix_http_is_denied_on_enable",
        &[],
        || {
            let _ui = crate::startup::UiThread::claim().expect("claim ui");
            top_level_init_luau_unix_http_is_denied_on_enable_inner();
        },
    );
}

fn top_level_init_luau_unix_http_is_denied_on_enable_inner() {
    let tmp = tempfile::Builder::new()
        .prefix("stp-")
        .tempdir_in("/tmp")
        .expect("tempdir");
    let sock_path = tmp.path().join("top.sock");
    let _listener = UnixListener::bind(&sock_path).expect("bind unix socket");

    // Place plugin under bundled_dir with default_enabled = false so it starts disabled and
    // top-level init.luau only executes when set_enabled(true) is called.
    let bundled_dir = tmp.path().join("bundled");
    let user_dir = tmp.path().join("user");
    let plugin_dir = bundled_dir.join("acme.top-http");
    fs::create_dir_all(&plugin_dir).expect("create bundled plugin dir");
    fs::create_dir_all(&user_dir).expect("create user dir");
    fs::write(
        plugin_dir.join("manifest.toml"),
        format!(
            r#"
id = "acme.top-http"
name = "Top Level Unix HTTP"
version = "1.0.0"
api_version = 3
default_enabled = false
kinds = ["sidebar"]
capabilities = ["unix_http"]

[sidebar]
priority = 10

[[sidebar.sections]]
id = "sec"
title = "SEC"

[unix_http]
allowed_sockets = ["{}"]
allowed_paths = ["/status"]
"#,
            sock_path.display()
        ),
    )
    .expect("write manifest");
    fs::write(
        plugin_dir.join("init.luau"),
        format!(
            r#"
-- Must fail closed because no [unix_http] policy is bound during module load.
strata.unix_http.get({{
    socket = "{}",
    path = "/status",
}})
local M = {{}}
function M.sidebar_items(_ctx)
    return {{ sections = {{}} }}
end
return M
"#,
            sock_path.display()
        ),
    )
    .expect("write script");

    let cfg_path = tmp.path().join("plugins.toml");
    let svc = PluginService::new_for_test(user_dir, vec![bundled_dir], cfg_path, false);

    // Starts disabled (Active/Disabled, not Error).
    let initial = svc
        .descriptors()
        .iter()
        .find(|d| d.manifest.id == "acme.top-http")
        .cloned()
        .expect("plugin discovered");
    assert!(matches!(initial.health, PluginHealth::Disabled));

    // Enabling runs top-level init.luau without a bound [unix_http] policy -> fails closed.
    svc.set_enabled("acme.top-http", true);
    let errored = pump_glib_until(Duration::from_secs(3), || {
        svc.descriptors().iter().any(|d| {
            d.manifest.id == "acme.top-http"
                && matches!(
                    &d.health,
                    PluginHealth::Error { message, .. }
                        if message.contains("no active [unix_http] policy")
                            || message.contains("denied")
                )
        })
    });
    assert!(
        errored,
        "top-level init.luau unix_http.get must fail closed on enable; descriptors={:?}",
        svc.descriptors()
    );
}
