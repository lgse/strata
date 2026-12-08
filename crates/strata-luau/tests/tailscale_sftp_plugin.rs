// SPDX-License-Identifier: MIT

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};

use serde_json::{Map, Value, json};
use strata_luau::{
    HostError, HostResult, PluginHostBridge, PluginLoadOptions, PluginManager, UnixHttpGetRequest,
    UnixHttpResponse,
};
use strata_plugin_ir::{
    AnnotationTone, Capability, PluginHealth, PluginKind, PluginSource, SettingFieldKind,
    SidebarActionKind, SidebarItem, SidebarRefreshCtx, SidebarRefreshTrigger, SidebarSectionUpdate,
};

const PLUGIN_ID: &str = "strata.tailscale-sftp";
const PRIMARY_SOCK: &str = "/run/tailscale/tailscaled.sock";
const FALLBACK_SOCK: &str = "/var/run/tailscale/tailscaled.sock";
const STATUS_PATH: &str = "/localapi/v0/status";

type HttpHandler = Box<dyn Fn(&UnixHttpGetRequest) -> HostResult<UnixHttpResponse> + Send + Sync>;

struct MockTailscaleHost {
    calls: Mutex<Vec<UnixHttpGetRequest>>,
    handler: HttpHandler,
    tr_prefix: Option<String>,
}

impl MockTailscaleHost {
    fn new(
        handler: impl Fn(&UnixHttpGetRequest) -> HostResult<UnixHttpResponse> + Send + Sync + 'static,
    ) -> Self {
        Self {
            calls: Mutex::new(Vec::new()),
            handler: Box::new(handler),
            tr_prefix: None,
        }
    }

    fn with_tr_prefix(mut self, prefix: &str) -> Self {
        self.tr_prefix = Some(prefix.to_owned());
        self
    }

    fn calls(&self) -> Vec<UnixHttpGetRequest> {
        self.calls
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }
}

impl PluginHostBridge for MockTailscaleHost {
    fn unix_http_get(
        &self,
        plugin_id: &str,
        request: UnixHttpGetRequest,
    ) -> HostResult<UnixHttpResponse> {
        assert_eq!(plugin_id, PLUGIN_ID);
        self.calls
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(request.clone());
        (self.handler)(&request)
    }

    fn i18n_tr(&self, key: &str) -> String {
        match &self.tr_prefix {
            Some(prefix) => format!("{prefix}{key}"),
            None => key.to_owned(),
        }
    }
}

fn bundled_plugins_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../data/plugins")
}

fn no_cancel() -> Arc<AtomicBool> {
    Arc::new(AtomicBool::new(false))
}

fn load_tailscale_plugin(
    host: Arc<MockTailscaleHost>,
    config_overrides: Map<String, Value>,
) -> PluginManager {
    let mut opts = BTreeMap::new();
    opts.insert(
        PLUGIN_ID.to_owned(),
        PluginLoadOptions {
            enabled: Some(true),
            override_builtin: None,
            config_overrides,
        },
    );
    let mut mgr = PluginManager::new(host);
    let errs = mgr.discover_dirs_for_kind(
        Some(PluginKind::Sidebar),
        &[(bundled_plugins_root(), PluginSource::Bundled)],
        &opts,
    );
    assert!(errs.is_empty(), "plugin load errors: {errs:?}");
    let desc = mgr
        .descriptor(PLUGIN_ID)
        .expect("tailscale plugin should be registered");
    assert_eq!(desc.health, PluginHealth::Active);
    mgr
}

fn refresh_section(mgr: &mut PluginManager) -> SidebarSectionUpdate {
    let ctx = SidebarRefreshCtx {
        trigger: SidebarRefreshTrigger::Startup,
    };
    let snapshot = mgr
        .sidebar_items(PLUGIN_ID, &ctx, no_cancel())
        .expect("sidebar_items should succeed")
        .expect("sidebar_items should return snapshot");
    assert_eq!(snapshot.sections.len(), 1);
    let section = snapshot
        .sections
        .into_iter()
        .next()
        .expect("tailscale section present");
    assert_eq!(section.id, "tailscale");
    section
}

fn ok_json_response(payload: &Value) -> HostResult<UnixHttpResponse> {
    Ok(UnixHttpResponse {
        status: 200,
        body: payload.to_string(),
        truncated: false,
    })
}

fn find_item<'a>(section: &'a SidebarSectionUpdate, id: &str) -> &'a SidebarItem {
    section
        .items
        .iter()
        .find(|item| item.id == id)
        .unwrap_or_else(|| {
            let ids: Vec<&str> = section.items.iter().map(|i| i.id.as_str()).collect();
            panic!("item '{id}' not found in {ids:?}")
        })
}

fn config_map(value: Value) -> Map<String, Value> {
    value.as_object().cloned().expect("expected JSON object")
}

#[test]
fn manifest_discovery_and_schema_contract() {
    let host = Arc::new(MockTailscaleHost::new(|_| {
        Err(HostError::NotFound("unused".to_owned()))
    }));
    let mut mgr = PluginManager::new(host);
    let errs = mgr.discover_dirs_for_kind(
        Some(PluginKind::Sidebar),
        &[(bundled_plugins_root(), PluginSource::Bundled)],
        &BTreeMap::new(),
    );
    assert!(errs.is_empty(), "discovery errors: {errs:?}");

    let desc = mgr
        .descriptor(PLUGIN_ID)
        .expect("tailscale manifest discovered");
    assert_eq!(desc.source, PluginSource::Bundled);
    assert_eq!(desc.health, PluginHealth::Disabled);
    assert!(!desc.enabled);

    let m = &desc.manifest;
    assert_eq!(m.id, PLUGIN_ID);
    assert_eq!(m.name, "Tailscale SFTP");
    assert_eq!(m.version, "0.1.0");
    assert_eq!(m.api_version, 3);
    assert!(!m.default_enabled);
    assert_eq!(m.kinds, vec![PluginKind::Sidebar]);
    assert_eq!(
        m.capabilities,
        vec![Capability::UnixHttp, Capability::Clipboard]
    );

    let sidebar = m.sidebar.as_ref().expect("[sidebar] section");
    assert_eq!(sidebar.priority, 50);
    assert_eq!(sidebar.refresh_interval_ms, Some(30_000));
    assert_eq!(sidebar.sections.len(), 1);
    assert_eq!(sidebar.sections[0].id, "tailscale");
    assert_eq!(sidebar.sections[0].title, "TAILSCALE");
    assert!(!sidebar.sections[0].default_collapsed);
    assert!(sidebar.sections[0].hide_when_empty);

    let unix_http = m.unix_http.as_ref().expect("[unix_http] policy");
    assert_eq!(unix_http.allowed_sockets, vec![PRIMARY_SOCK, FALLBACK_SOCK]);
    assert_eq!(unix_http.allowed_paths, vec![STATUS_PATH]);

    let schema_keys: Vec<&str> = m.settings_schema.iter().map(|f| f.key.as_str()).collect();
    assert_eq!(
        schema_keys,
        vec![
            "default_username",
            "default_path",
            "default_port",
            "address_mode",
            "show_offline",
            "show_self",
            "ssh_only",
            "tag_filter",
            "sort_by",
            "device_overrides",
        ]
    );

    let overrides_field = m
        .settings_schema
        .iter()
        .find(|f| f.key == "device_overrides")
        .expect("device_overrides schema field present");
    match &overrides_field.kind {
        SettingFieldKind::ObjectList { item_fields } => {
            let subkeys: Vec<&str> = item_fields.iter().map(|f| f.key.as_str()).collect();
            assert_eq!(
                subkeys,
                vec!["device", "username", "port", "path", "hidden"]
            );
        }
        other => panic!("expected ObjectList for device_overrides, got {other:?}"),
    }
}

#[test]
fn renders_online_offline_expired_peers_with_os_icons_badges_actions_and_sorting() {
    let payload = json!({
        "BackendState": "Running",
        "Self": {
            "ID": "nSelf",
            "HostName": "local-box",
            "DNSName": "local-box.tail1.ts.net.",
            "OS": "linux",
            "TailscaleIPs": ["100.64.0.1"],
            "Online": true
        },
        "Peer": {
            "nodekey:z": {
                "ID": "nLinux",
                "HostName": "z-server",
                "DNSName": "z-server.tail1.ts.net.",
                "OS": "linux",
                "TailscaleIPs": ["100.64.0.10", "fd7a:115c:a1e0::10"],
                "Online": true,
                "Expired": false
            },
            "nodekey:m": {
                "ID": "nMac",
                "HostName": "Alpha-Mac",
                "DNSName": "Alpha-Mac.tail1.ts.net.",
                "OS": "macOS",
                "TailscaleIPs": ["100.64.0.11"],
                "Online": true
            },
            "nodekey:w": {
                "ID": "nWin",
                "HostName": "win-desk",
                "DNSName": "win-desk.tail1.ts.net.",
                "OS": "windows",
                "TailscaleIPs": ["100.64.0.12"],
                "Online": false
            },
            "nodekey:i": {
                "ID": "nPhone",
                "HostName": "iphone",
                "DNSName": "iphone.tail1.ts.net.",
                "OS": "iOS",
                "TailscaleIPs": ["100.64.0.13"],
                "Online": true,
                "Expired": true
            },
            "nodekey:a": {
                "ID": "nAndroid",
                "HostName": "pixel",
                "DNSName": "pixel.tail1.ts.net.",
                "OS": "android",
                "TailscaleIPs": ["100.64.0.14"]
            },
            "nodekey:b": {
                "ID": "nBsd",
                "HostName": "bsd-gw",
                "DNSName": "bsd-gw.tail1.ts.net.",
                "OS": "FreeBSD",
                "TailscaleIPs": ["100.64.0.15"],
                "Online": true
            },
            "nodekey:o": {
                "ID": "nOther",
                "HostName": "nas",
                "DNSName": "nas.tail1.ts.net.",
                "OS": "illumos",
                "TailscaleIPs": [],
                "Online": true
            }
        }
    });

    let host = Arc::new(MockTailscaleHost::new(move |_| ok_json_response(&payload)));
    let mut mgr = load_tailscale_plugin(Arc::clone(&host), Map::new());
    let section = refresh_section(&mut mgr);
    assert!(section.error_text.is_none());

    // Online non-expired first (case-insensitive label ASC), then offline/expired (label ASC).
    let labels: Vec<&str> = section.items.iter().map(|i| i.label.as_str()).collect();
    assert_eq!(
        labels,
        vec![
            "Alpha-Mac",
            "bsd-gw",
            "nas",
            "z-server",
            "iphone",
            "pixel",
            "win-desk",
        ]
    );

    let linux = find_item(&section, "nLinux");
    assert_eq!(linux.icon.as_deref(), Some("terminal"));
    assert_eq!(
        linux.subtitle.as_deref(),
        Some("100.64.0.10 · linux · Online")
    );
    assert_eq!(linux.uri.as_deref(), Some("sftp://z-server.tail1.ts.net/"));
    assert!(!linux.disabled);
    let badge = linux.badge.as_ref().expect("status dot badge");
    assert!(badge.dot);
    assert_eq!(badge.tone, AnnotationTone::Success);
    let action_ids: Vec<&str> = linux.actions.iter().map(|a| a.id.as_str()).collect();
    assert_eq!(action_ids, vec!["copy_ip", "copy_sftp", "refresh"]);
    assert_eq!(linux.actions[0].icon.as_deref(), Some("copy"));
    assert_eq!(
        linux.actions[0].kind,
        SidebarActionKind::CopyText {
            text: "100.64.0.10".to_owned()
        }
    );
    assert_eq!(linux.actions[1].icon.as_deref(), Some("symlink"));
    assert_eq!(
        linux.actions[1].kind,
        SidebarActionKind::CopyText {
            text: "sftp://z-server.tail1.ts.net/".to_owned()
        }
    );
    assert_eq!(linux.actions[2].icon.as_deref(), Some("refresh"));
    assert_eq!(linux.actions[2].kind, SidebarActionKind::Refresh);

    assert_eq!(find_item(&section, "nMac").icon.as_deref(), Some("monitor"));
    assert_eq!(
        find_item(&section, "nBsd").icon.as_deref(),
        Some("terminal")
    );
    assert_eq!(find_item(&section, "nWin").icon.as_deref(), Some("monitor"));
    assert_eq!(
        find_item(&section, "nPhone").icon.as_deref(),
        Some("smartphone")
    );
    assert_eq!(
        find_item(&section, "nAndroid").icon.as_deref(),
        Some("smartphone")
    );

    // Peer with DNS only (no IPs) uses fallback icon, omits copy_ip, keeps copy_sftp & refresh.
    let other = find_item(&section, "nOther");
    assert_eq!(other.icon.as_deref(), Some("network"));
    assert_eq!(other.subtitle.as_deref(), Some("illumos · Online"));
    let other_actions: Vec<&str> = other.actions.iter().map(|a| a.id.as_str()).collect();
    assert_eq!(other_actions, vec!["copy_sftp", "refresh"]);

    // Expired peer (even with Online = true) is disabled with muted dot and Connect anyway action.
    let expired = find_item(&section, "nPhone");
    assert!(expired.disabled);
    assert_eq!(
        expired.subtitle.as_deref(),
        Some("100.64.0.13 · iOS · Expired")
    );
    assert_eq!(
        expired.badge.as_ref().expect("expired badge").tone,
        AnnotationTone::Muted
    );
    assert_eq!(expired.actions[0].id, "connect_anyway");
    assert_eq!(expired.actions[0].icon.as_deref(), Some("network"));
    assert_eq!(
        expired.actions[0].kind,
        SidebarActionKind::OpenUri {
            uri: "sftp://iphone.tail1.ts.net/".to_owned()
        }
    );

    // Peer with omitted `Online` is treated as offline.
    let android = find_item(&section, "nAndroid");
    assert!(android.disabled);
    assert_eq!(
        android.subtitle.as_deref(),
        Some("100.64.0.14 · android · Offline")
    );
    assert_eq!(android.actions[0].id, "connect_anyway");

    // Switching sort_by = "name" sorts strictly by label regardless of online status.
    mgr.update_config(PLUGIN_ID, config_map(json!({ "sort_by": "name" })))
        .expect("update sort_by config");
    let by_name = refresh_section(&mut mgr);
    let name_labels: Vec<&str> = by_name.items.iter().map(|i| i.label.as_str()).collect();
    assert_eq!(
        name_labels,
        vec![
            "Alpha-Mac",
            "bsd-gw",
            "iphone",
            "nas",
            "pixel",
            "win-desk",
            "z-server",
        ]
    );
}

#[test]
fn filters_sharee_mullvad_offline_self_ssh_tags_and_overrides() {
    let payload = json!({
        "BackendState": "Running",
        "Self": {
            "ID": "nSelf",
            "HostName": "my-laptop",
            "DNSName": "my-laptop.tail1.ts.net.",
            "OS": "linux",
            "TailscaleIPs": ["100.64.0.1"],
            "Online": true,
            "Tags": ["tag:dev"],
            "sshHostKeys": ["ssh-ed25519 AAAAself"]
        },
        "Peer": {
            "k1": {
                "ID": "nSharee",
                "HostName": "funnel-ingress",
                "DNSName": "funnel.tail1.ts.net.",
                "OS": "linux",
                "TailscaleIPs": ["100.64.0.2"],
                "Online": true,
                "ShareeNode": true,
                "Tags": ["tag:server"],
                "sshHostKeys": ["ssh-ed25519 AAAA"]
            },
            "k2": {
                "ID": "nMullvadTag",
                "HostName": "se-got-wg-001",
                "DNSName": "se-got.tail1.ts.net.",
                "OS": "linux",
                "TailscaleIPs": ["100.64.0.3"],
                "Online": true,
                "Tags": ["TAG:MULLVAD-EXIT-NODE", "tag:server"],
                "sshHostKeys": ["ssh-ed25519 AAAA"]
            },
            "k3": {
                "ID": "nMullvadDns",
                "HostName": "us-nyc-wg-001",
                "DNSName": "us-nyc-wg-001.mullvad.ts.net.",
                "OS": "linux",
                "TailscaleIPs": ["100.64.0.4"],
                "Online": true,
                "Tags": ["tag:server"],
                "sshHostKeys": ["ssh-ed25519 AAAA"]
            },
            "k4": {
                "ID": "nServerOnline",
                "HostName": "prod-api",
                "DNSName": "prod-api.tail1.ts.net.",
                "OS": "linux",
                "TailscaleIPs": ["100.64.0.5"],
                "Online": true,
                "Tags": ["tag:server"],
                "sshHostKeys": ["ssh-ed25519 AAAAprod"]
            },
            "k5": {
                "ID": "nServerNoSsh",
                "HostName": "db-box",
                "DNSName": "db-box.tail1.ts.net.",
                "OS": "linux",
                "TailscaleIPs": ["100.64.0.6"],
                "Online": true,
                "Tags": ["tag:server"]
            },
            "k6": {
                "ID": "nServerOffline",
                "HostName": "backup-box",
                "DNSName": "backup-box.tail1.ts.net.",
                "OS": "linux",
                "TailscaleIPs": ["100.64.0.7"],
                "Online": false,
                "Tags": ["tag:server"],
                "sshHostKeys": ["ssh-ed25519 AAAAbackup"]
            },
            "k7": {
                "ID": "nServerExpired",
                "HostName": "old-box",
                "DNSName": "old-box.tail1.ts.net.",
                "OS": "linux",
                "TailscaleIPs": ["100.64.0.8"],
                "Online": true,
                "Expired": true,
                "Tags": ["tag:server"],
                "sshHostKeys": ["ssh-ed25519 AAAAold"]
            },
            "k8": {
                "ID": "nHidden",
                "HostName": "secret-box",
                "DNSName": "secret-box.tail1.ts.net.",
                "OS": "linux",
                "TailscaleIPs": ["100.64.0.9"],
                "Online": true,
                "Tags": ["tag:server"],
                "sshHostKeys": ["ssh-ed25519 AAAAsecret"]
            }
        }
    });

    let host = Arc::new(MockTailscaleHost::new(move |_| ok_json_response(&payload)));
    let mut mgr = load_tailscale_plugin(
        Arc::clone(&host),
        config_map(json!({
            "default_username": "ops",
            "default_port": 2200,
            "default_path": "/srv",
            "show_offline": false,
            "show_self": true,
            "ssh_only": true,
            "tag_filter": ["  TAG:Server  ", "tag:dev"],
            "device_overrides": [
                { "device": "   ", "hidden": true },
                { "device": "100.64.0.9", "hidden": true },
                { "device": "PROD-API", "username": "deploy", "port": 0, "path": "/var/www" },
                { "device": "my-laptop.tail1.ts.net", "username": "me", "port": 2222, "path": "/home/me" }
            ]
        })),
    );

    let section = refresh_section(&mut mgr);
    let ids: Vec<&str> = section.items.iter().map(|i| i.id.as_str()).collect();
    assert_eq!(ids, vec!["nSelf", "nServerOnline"]);

    // port = 0 in override inherits default_port (2200).
    let prod = find_item(&section, "nServerOnline");
    assert_eq!(
        prod.uri.as_deref(),
        Some("sftp://deploy@prod-api.tail1.ts.net:2200/var/www")
    );

    // Explicit override port = 2222 wins over default_port.
    let self_item = find_item(&section, "nSelf");
    assert_eq!(
        self_item.uri.as_deref(),
        Some("sftp://me@my-laptop.tail1.ts.net:2222/home/me")
    );
}

#[test]
fn builds_rfc3986_sftp_uris_and_never_uses_hostname_as_uri_host() {
    let payload = json!({
        "BackendState": "Running",
        "Peer": {
            "k_v6": {
                "ID": "nV6Only",
                "HostName": "ipv6 box",
                "DNSName": "",
                "OS": "linux",
                "TailscaleIPs": ["fd7a:115c:a1e0::1"],
                "Online": true
            },
            "k_ip_fallback": {
                "ID": "nNoDns",
                "HostName": "My Laptop With Spaces",
                "DNSName": "",
                "OS": "macOS",
                "TailscaleIPs": ["100.64.0.25", "fd7a:115c:a1e0::25"],
                "Online": true
            },
            "k_unresolvable": {
                "ID": "nHostNameOnly",
                "HostName": "Unresolvable Name",
                "DNSName": "",
                "OS": "linux",
                "TailscaleIPs": [],
                "Online": true
            },
            "k_dns": {
                "ID": "node/with spaces?bad",
                "HostName": "encode-host",
                "DNSName": "encode-host.tail1.ts.net.",
                "OS": "openbsd",
                "TailscaleIPs": ["100.64.0.30"],
                "Online": true
            }
        }
    });

    let host = Arc::new(MockTailscaleHost::new(move |_| ok_json_response(&payload)));
    let mut mgr = load_tailscale_plugin(
        Arc::clone(&host),
        config_map(json!({
            "default_username": "alice smith",
            "default_path": "srv/my data/./skip/../logs",
            "default_port": 22,
            "device_overrides": [
                {
                    "device": "My Laptop With Spaces",
                    "username": "-oProxyCommand=id",
                    "port": 2222,
                    "path": "   "
                }
            ]
        })),
    );

    let section = refresh_section(&mut mgr);
    // Unresolvable peer (HostName only, empty DNSName & empty TailscaleIPs) must be skipped.
    assert_eq!(section.items.len(), 3);
    assert!(section.items.iter().all(|i| i.id != "nHostNameOnly"));

    // IPv6 literal is bracketed; username & path are percent-encoded; default port 22 omitted.
    let v6 = find_item(&section, "nV6Only");
    assert_eq!(v6.label, "ipv6 box");
    assert_eq!(
        v6.uri.as_deref(),
        Some("sftp://alice%20smith@[fd7a:115c:a1e0::1]/srv/my%20data/logs")
    );

    // Blank DNSName falls back to IPv4 (never HostName); leading '-' username is rejected;
    // blank override path inherits default_path; custom port 2222 appended.
    let no_dns = find_item(&section, "nNoDns");
    assert_eq!(no_dns.label, "My Laptop With Spaces");
    assert_eq!(
        no_dns.uri.as_deref(),
        Some("sftp://100.64.0.25:2222/srv/my%20data/logs")
    );

    // Unsafe peer ID characters are sanitized into valid ASCII [A-Za-z0-9._:-].
    let dns = find_item(&section, "node-with-spaces-bad");
    assert_eq!(dns.icon.as_deref(), Some("terminal"));
    assert_eq!(
        dns.uri.as_deref(),
        Some("sftp://alice%20smith@encode-host.tail1.ts.net/srv/my%20data/logs")
    );

    // Switch to address_mode = "tailscale_ip" and blank default_path -> normalizes to "/".
    mgr.update_config(
        PLUGIN_ID,
        config_map(json!({
            "address_mode": "tailscale_ip",
            "default_username": "ops+dev%1",
            "default_path": "   ",
            "default_port": 22
        })),
    )
    .expect("update address_mode config");
    let ip_section = refresh_section(&mut mgr);
    let dns_ip_mode = find_item(&ip_section, "node-with-spaces-bad");
    assert_eq!(
        dns_ip_mode.uri.as_deref(),
        Some("sftp://ops%2Bdev%251@100.64.0.30/")
    );
}

#[test]
fn socket_fallback_only_on_not_found_and_no_double_stall_on_timeout_or_http_error() {
    // Case 1: primary NotFound -> falls back to /var/run/tailscale/tailscaled.sock.
    let fallback_host = Arc::new(MockTailscaleHost::new(|req| {
        assert_eq!(req.path, STATUS_PATH);
        assert_eq!(req.host.as_deref(), Some("local-tailscaled.sock"));
        assert_eq!(req.timeout_ms, Some(2000));
        if req.socket == PRIMARY_SOCK {
            Err(HostError::NotFound(PRIMARY_SOCK.to_owned()))
        } else if req.socket == FALLBACK_SOCK {
            ok_json_response(&json!({
                "BackendState": "Running",
                "Peer": {
                    "k1": {
                        "ID": "nFallback",
                        "HostName": "fallback-box",
                        "DNSName": "fallback-box.tail1.ts.net.",
                        "OS": "linux",
                        "TailscaleIPs": ["100.64.0.99"],
                        "Online": true
                    }
                }
            }))
        } else {
            panic!("unexpected socket: {}", req.socket)
        }
    }));
    let mut mgr = load_tailscale_plugin(Arc::clone(&fallback_host), Map::new());
    let section = refresh_section(&mut mgr);
    assert_eq!(section.items.len(), 1);
    assert_eq!(section.items[0].id, "nFallback");
    let sockets: Vec<String> = fallback_host
        .calls()
        .into_iter()
        .map(|c| c.socket)
        .collect();
    assert_eq!(sockets, vec![PRIMARY_SOCK, FALLBACK_SOCK]);

    // Case 2: both sockets NotFound -> hides cleanly (empty items, no error_text).
    let missing_host = Arc::new(MockTailscaleHost::new(|req| {
        Err(HostError::NotFound(req.socket.clone()))
    }));
    let mut mgr = load_tailscale_plugin(Arc::clone(&missing_host), Map::new());
    let section = refresh_section(&mut mgr);
    assert!(section.items.is_empty());
    assert!(section.error_text.is_none());
    assert_eq!(missing_host.calls().len(), 2);

    // Case 3: primary timeout must NOT probe fallback socket (exactly 1 call).
    let timeout_host = Arc::new(MockTailscaleHost::new(|_| {
        Err(HostError::OperationFailed(
            "connection timed out".to_owned(),
        ))
    }));
    let mut mgr = load_tailscale_plugin(Arc::clone(&timeout_host), Map::new());
    let section = refresh_section(&mut mgr);
    assert!(section.items.is_empty());
    assert_eq!(
        section.error_text.as_deref(),
        Some("Tailscale status unavailable")
    );
    assert_eq!(timeout_host.calls().len(), 1);
    assert_eq!(timeout_host.calls()[0].socket, PRIMARY_SOCK);

    // Case 4: primary HTTP 500 must NOT probe fallback socket (exactly 1 call).
    let http500_host = Arc::new(MockTailscaleHost::new(|_| {
        Ok(UnixHttpResponse {
            status: 500,
            body: "internal error".to_owned(),
            truncated: false,
        })
    }));
    let mut mgr = load_tailscale_plugin(Arc::clone(&http500_host), Map::new());
    let section = refresh_section(&mut mgr);
    assert!(section.items.is_empty());
    assert_eq!(
        section.error_text.as_deref(),
        Some("Tailscale status unavailable")
    );
    assert_eq!(http500_host.calls().len(), 1);
}

#[test]
fn handles_permission_truncation_invalid_json_backend_states_and_null_peers() {
    let cases: Vec<(HostResult<UnixHttpResponse>, Option<&str>)> = vec![
        (
            Err(HostError::Denied("permission denied on socket".to_owned())),
            Some("Permission denied reading Tailscale status"),
        ),
        (
            Ok(UnixHttpResponse {
                status: 403,
                body: "forbidden".to_owned(),
                truncated: false,
            }),
            Some("Permission denied reading Tailscale status"),
        ),
        (
            Ok(UnixHttpResponse {
                status: 200,
                body: "{\"BackendState\":\"Running\"".to_owned(),
                truncated: true,
            }),
            Some("Tailscale status response was too large"),
        ),
        (
            Ok(UnixHttpResponse {
                status: 200,
                body: "{not valid json".to_owned(),
                truncated: false,
            }),
            Some("Tailscale status unavailable"),
        ),
        (
            ok_json_response(&json!({ "BackendState": "Stopped", "Peer": null })),
            Some("Tailscale is stopped"),
        ),
        (
            ok_json_response(&json!({ "BackendState": "NeedsLogin", "Peer": null })),
            Some("Tailscale needs login"),
        ),
        (
            ok_json_response(&json!({ "BackendState": "Starting", "Peer": null })),
            Some("Tailscale is starting"),
        ),
        (
            ok_json_response(&json!({ "BackendState": "NoState" })),
            Some("Tailscale is starting"),
        ),
        (
            ok_json_response(&json!({ "BackendState": "InUseOtherUser" })),
            Some("Tailscale status unavailable"),
        ),
        (
            ok_json_response(&json!({ "BackendState": "Running", "Peer": null })),
            None,
        ),
    ];

    for (response, expected_err) in cases {
        let host =
            Arc::new(MockTailscaleHost::new(move |_| response.clone()).with_tr_prefix("[tr]"));
        let mut mgr = load_tailscale_plugin(Arc::clone(&host), Map::new());
        let section = refresh_section(&mut mgr);
        assert!(section.items.is_empty());
        assert_eq!(host.calls().len(), 1);
        let expected = expected_err.map(|msg| format!("[tr]{msg}"));
        assert_eq!(section.error_text, expected);
    }
}

#[test]
fn translates_runtime_status_and_action_labels_via_i18n_bridge() {
    let payload = json!({
        "BackendState": "Running",
        "Peer": {
            "k1": {
                "ID": "nOn",
                "DNSName": "on.tail1.ts.net.",
                "OS": "linux",
                "TailscaleIPs": ["100.64.0.1"],
                "Online": true
            },
            "k2": {
                "ID": "nOff",
                "DNSName": "off.tail1.ts.net.",
                "OS": "linux",
                "TailscaleIPs": ["100.64.0.2"],
                "Online": false
            },
            "k3": {
                "ID": "nExp",
                "DNSName": "exp.tail1.ts.net.",
                "OS": "linux",
                "TailscaleIPs": ["100.64.0.3"],
                "Online": true,
                "Expired": true
            }
        }
    });

    let host =
        Arc::new(MockTailscaleHost::new(move |_| ok_json_response(&payload)).with_tr_prefix("L:"));
    let mut mgr = load_tailscale_plugin(Arc::clone(&host), Map::new());
    let section = refresh_section(&mut mgr);

    let on = find_item(&section, "nOn");
    assert_eq!(
        on.subtitle.as_deref(),
        Some("100.64.0.1 · linux · L:Online")
    );
    let on_labels: Vec<&str> = on.actions.iter().map(|a| a.label.as_str()).collect();
    assert_eq!(
        on_labels,
        vec!["L:Copy Tailscale IP", "L:Copy SFTP address", "L:Refresh"]
    );

    let off = find_item(&section, "nOff");
    assert_eq!(
        off.subtitle.as_deref(),
        Some("100.64.0.2 · linux · L:Offline")
    );
    assert_eq!(off.actions[0].label, "L:Connect anyway");

    let exp = find_item(&section, "nExp");
    assert_eq!(
        exp.subtitle.as_deref(),
        Some("100.64.0.3 · linux · L:Expired")
    );
    assert_eq!(exp.actions[0].label, "L:Connect anyway");
}
