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
    AnnotationTone, Capability, MAX_SIDEBAR_URI_BYTES, PluginHealth, PluginKind, PluginSource,
    SettingFieldKind, SidebarActionKind, SidebarItem, SidebarRefreshCtx, SidebarRefreshTrigger,
    SidebarSectionUpdate, validate_plugin_navigation_uri,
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

fn config_map(value: Value) -> Map<String, Value> {
    value.as_object().cloned().expect("expected JSON object")
}

fn peer(id: &str, host: &str, dns: &str, os: &str, ips: &[&str], online: Option<bool>) -> Value {
    let mut obj = Map::new();
    obj.insert("ID".to_owned(), json!(id));
    obj.insert("HostName".to_owned(), json!(host));
    obj.insert("DNSName".to_owned(), json!(dns));
    obj.insert("OS".to_owned(), json!(os));
    obj.insert("TailscaleIPs".to_owned(), json!(ips));
    if let Some(flag) = online {
        obj.insert("Online".to_owned(), json!(flag));
    }
    Value::Object(obj)
}

fn with_fields(mut base: Value, extra: Value) -> Value {
    let dst = base.as_object_mut().expect("peer object");
    for (k, v) in extra.as_object().expect("extra object") {
        dst.insert(k.clone(), v.clone());
    }
    base
}

fn status_payload(self_node: Option<Value>, peers: Vec<(&str, Value)>) -> Value {
    let mut peer_map = Map::new();
    for (k, v) in peers {
        peer_map.insert(k.to_owned(), v);
    }
    let mut root = Map::new();
    root.insert("BackendState".to_owned(), json!("Running"));
    if let Some(s) = self_node {
        root.insert("Self".to_owned(), s);
    }
    root.insert("Peer".to_owned(), Value::Object(peer_map));
    Value::Object(root)
}

fn ok_json_response(payload: &Value) -> HostResult<UnixHttpResponse> {
    Ok(UnixHttpResponse {
        status: 200,
        body: payload.to_string(),
        truncated: false,
    })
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
    assert_all_uris_valid(&section);
    section
}

fn assert_all_uris_valid(section: &SidebarSectionUpdate) {
    for item in &section.items {
        let uri = item
            .uri
            .as_deref()
            .unwrap_or_else(|| panic!("item '{}' missing validated URI", item.id));
        validate_plugin_navigation_uri(uri)
            .unwrap_or_else(|e| panic!("item '{}' URI '{uri}' invalid: {e}", item.id));
        for alt in &item.match_uris {
            validate_plugin_navigation_uri(alt)
                .unwrap_or_else(|e| panic!("item '{}' match_uri '{alt}' invalid: {e}", item.id));
            assert_ne!(alt, uri, "match_uris must not duplicate primary uri");
        }
        for action in &item.actions {
            match &action.kind {
                SidebarActionKind::OpenUri { uri: open_uri } => {
                    validate_plugin_navigation_uri(open_uri).unwrap_or_else(|e| {
                        panic!("action '{}' URI '{open_uri}' invalid: {e}", action.id)
                    });
                    assert_eq!(open_uri, uri);
                }
                SidebarActionKind::CopyText { text } if action.id == "copy_sftp" => {
                    validate_plugin_navigation_uri(text).unwrap_or_else(|e| {
                        panic!("copy_sftp URI '{text}' invalid for '{}': {e}", item.id)
                    });
                    assert_eq!(text, uri);
                }
                _ => {}
            }
        }
    }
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

fn sample_fleet_payload() -> Value {
    status_payload(
        Some(peer(
            "nSelf",
            "local-box",
            "local-box.tail1.ts.net.",
            "linux",
            &["100.64.0.1"],
            Some(true),
        )),
        vec![
            (
                "k:z",
                peer(
                    "nLinux",
                    "z-server",
                    "z-server.tail1.ts.net.",
                    "linux",
                    &["100.64.0.10", "fd7a:115c:a1e0::10"],
                    Some(true),
                ),
            ),
            (
                "k:m",
                peer(
                    "nMac",
                    "Alpha-Mac",
                    "Alpha-Mac.tail1.ts.net.",
                    "macOS",
                    &["100.64.0.11"],
                    Some(true),
                ),
            ),
            (
                "k:w",
                peer(
                    "nWin",
                    "win-desk",
                    "win-desk.tail1.ts.net.",
                    "windows",
                    &["100.64.0.12"],
                    Some(false),
                ),
            ),
            (
                "k:i",
                with_fields(
                    peer(
                        "nPhone",
                        "iphone",
                        "iphone.tail1.ts.net.",
                        "iOS",
                        &["100.64.0.13"],
                        Some(true),
                    ),
                    json!({ "Expired": true }),
                ),
            ),
            (
                "k:a",
                peer(
                    "nAndroid",
                    "pixel",
                    "pixel.tail1.ts.net.",
                    "android",
                    &["100.64.0.14"],
                    None,
                ),
            ),
            (
                "k:b",
                peer(
                    "nBsd",
                    "bsd-gw",
                    "bsd-gw.tail1.ts.net.",
                    "FreeBSD",
                    &["100.64.0.15"],
                    Some(true),
                ),
            ),
            (
                "k:o",
                peer(
                    "nOther",
                    "nas",
                    "nas.tail1.ts.net.",
                    "illumos",
                    &[],
                    Some(true),
                ),
            ),
        ],
    )
}

fn filter_fleet_payload() -> Value {
    let ssh = json!({ "sshHostKeys": ["ssh-ed25519 AAAA"] });
    let srv_ssh = json!({ "Tags": ["tag:server"], "sshHostKeys": ["ssh-ed25519 AAAA"] });
    status_payload(
        Some(with_fields(
            peer(
                "nSelf",
                "my-laptop",
                "my-laptop.tail1.ts.net.",
                "linux",
                &["100.64.0.1"],
                Some(true),
            ),
            json!({ "Tags": ["tag:dev"], "sshHostKeys": ["ssh-ed25519 AAAA"] }),
        )),
        vec![
            (
                "k1",
                with_fields(
                    peer(
                        "nSharee",
                        "funnel",
                        "funnel.tail1.ts.net.",
                        "linux",
                        &["100.64.0.2"],
                        Some(true),
                    ),
                    with_fields(srv_ssh.clone(), json!({ "ShareeNode": true })),
                ),
            ),
            (
                "k2",
                with_fields(
                    peer(
                        "nMullvadTag",
                        "se-got",
                        "se-got.tail1.ts.net.",
                        "linux",
                        &["100.64.0.3"],
                        Some(true),
                    ),
                    with_fields(
                        ssh.clone(),
                        json!({ "Tags": ["TAG:MULLVAD-EXIT-NODE", "tag:server"] }),
                    ),
                ),
            ),
            (
                "k3",
                with_fields(
                    peer(
                        "nMullvadDns",
                        "us-nyc",
                        "us-nyc.mullvad.ts.net.",
                        "linux",
                        &["100.64.0.4"],
                        Some(true),
                    ),
                    srv_ssh.clone(),
                ),
            ),
            (
                "k4",
                with_fields(
                    peer(
                        "nServerOnline",
                        "prod-api",
                        "prod-api.tail1.ts.net.",
                        "linux",
                        &["100.64.0.5"],
                        Some(true),
                    ),
                    srv_ssh.clone(),
                ),
            ),
            (
                "k5",
                with_fields(
                    peer(
                        "nServerNoSsh",
                        "db-box",
                        "db-box.tail1.ts.net.",
                        "linux",
                        &["100.64.0.6"],
                        Some(true),
                    ),
                    json!({ "Tags": ["tag:server"] }),
                ),
            ),
            (
                "k6",
                with_fields(
                    peer(
                        "nServerOffline",
                        "backup-box",
                        "backup-box.tail1.ts.net.",
                        "linux",
                        &["100.64.0.7"],
                        Some(false),
                    ),
                    srv_ssh.clone(),
                ),
            ),
            (
                "k7",
                with_fields(
                    peer(
                        "nServerExpired",
                        "old-box",
                        "old-box.tail1.ts.net.",
                        "linux",
                        &["100.64.0.8"],
                        Some(true),
                    ),
                    with_fields(srv_ssh.clone(), json!({ "Expired": true })),
                ),
            ),
            (
                "k8",
                with_fields(
                    peer(
                        "nHidden",
                        "secret-box",
                        "secret-box.tail1.ts.net.",
                        "linux",
                        &["100.64.0.9"],
                        Some(true),
                    ),
                    srv_ssh,
                ),
            ),
        ],
    )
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
    assert_eq!(desc.health, PluginHealth::Active);
    assert!(desc.enabled);

    let m = &desc.manifest;
    assert_eq!(
        (m.id.as_str(), m.api_version, m.default_enabled),
        (PLUGIN_ID, 3, true)
    );
    assert_eq!(m.kinds, vec![PluginKind::Sidebar]);
    assert_eq!(
        m.capabilities,
        vec![Capability::UnixHttp, Capability::Clipboard]
    );

    let sidebar = m.sidebar.as_ref().expect("[sidebar] section");
    assert_eq!(
        (sidebar.priority, sidebar.refresh_interval_ms),
        (50, Some(30_000))
    );
    assert_eq!(sidebar.sections.len(), 1);
    assert_eq!(sidebar.sections[0].id, "tailscale");
    assert!(sidebar.sections[0].claim_mounted_shares);
    assert_eq!(sidebar.sections[0].title, "TAILSCALE");
    assert!(!sidebar.sections[0].default_collapsed && sidebar.sections[0].hide_when_empty);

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

    let port_field = m
        .settings_schema
        .iter()
        .find(|f| f.key == "default_port")
        .expect("default_port field");
    assert_eq!(
        port_field.kind,
        SettingFieldKind::Int {
            min: Some(1),
            max: Some(65_535),
            step: Some(1),
            unit: None,
        }
    );

    let overrides_field = m
        .settings_schema
        .iter()
        .find(|f| f.key == "device_overrides")
        .expect("device_overrides field");
    let SettingFieldKind::ObjectList { item_fields } = &overrides_field.kind else {
        panic!("expected ObjectList for device_overrides");
    };
    let subkeys: Vec<&str> = item_fields.iter().map(|f| f.key.as_str()).collect();
    assert_eq!(
        subkeys,
        vec!["device", "username", "port", "path", "hidden"]
    );
    let ov_port = item_fields
        .iter()
        .find(|f| f.key == "port")
        .expect("override port field");
    assert_eq!(
        ov_port.kind,
        SettingFieldKind::Int {
            min: Some(0),
            max: Some(65_535),
            step: Some(1),
            unit: None,
        }
    );
}

#[test]
fn renders_peers_with_os_icons_badges_actions_and_sorting() {
    let payload = sample_fleet_payload();
    let host = Arc::new(MockTailscaleHost::new(move |_| ok_json_response(&payload)));
    let mut mgr = load_tailscale_plugin(Arc::clone(&host), Map::new());
    let section = refresh_section(&mut mgr);
    assert!(section.error_text.is_none());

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
            "win-desk"
        ]
    );

    let linux = find_item(&section, "nLinux");
    assert_eq!(linux.icon.as_deref(), Some("terminal"));
    assert_eq!(
        linux.subtitle.as_deref(),
        Some("100.64.0.10 · linux · Online")
    );
    assert_eq!(linux.uri.as_deref(), Some("sftp://z-server.tail1.ts.net/"));
    assert_eq!(
        linux.match_uris,
        vec!["sftp://100.64.0.10/", "sftp://[fd7a:115c:a1e0::10]/"]
    );
    assert!(!linux.disabled);
    assert_eq!(
        linux.badge.as_ref().expect("badge").tone,
        AnnotationTone::Success
    );
    assert!(linux.badge.as_ref().expect("badge").dot);
    let linux_actions: Vec<&str> = linux.actions.iter().map(|a| a.id.as_str()).collect();
    assert_eq!(linux_actions, vec!["copy_ip", "copy_sftp", "refresh"]);
    assert_eq!(linux.actions[1].icon.as_deref(), Some("symlink"));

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

    let other = find_item(&section, "nOther");
    assert_eq!(other.icon.as_deref(), Some("network"));
    assert_eq!(other.subtitle.as_deref(), Some("illumos · Online"));
    let other_actions: Vec<&str> = other.actions.iter().map(|a| a.id.as_str()).collect();
    assert_eq!(other_actions, vec!["copy_sftp", "refresh"]);

    let expired = find_item(&section, "nPhone");
    assert!(expired.disabled);
    assert_eq!(
        expired.subtitle.as_deref(),
        Some("100.64.0.13 · iOS · Expired")
    );
    assert_eq!(
        expired.badge.as_ref().expect("badge").tone,
        AnnotationTone::Muted
    );
    assert_eq!(expired.actions[0].id, "connect_anyway");

    let omitted_online = find_item(&section, "nAndroid");
    assert!(omitted_online.disabled);
    assert_eq!(
        omitted_online.subtitle.as_deref(),
        Some("100.64.0.14 · android · Offline")
    );
    assert_eq!(omitted_online.actions[0].id, "connect_anyway");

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
            "z-server"
        ]
    );
}

#[test]
fn filters_sharee_mullvad_offline_self_ssh_tags_and_overrides() {
    let payload = filter_fleet_payload();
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
    assert_eq!(
        find_item(&section, "nServerOnline").uri.as_deref(),
        Some("sftp://deploy@prod-api.tail1.ts.net:2200/var/www")
    );
    assert_eq!(
        find_item(&section, "nSelf").uri.as_deref(),
        Some("sftp://me@my-laptop.tail1.ts.net:2222/home/me")
    );
}

#[test]
fn builds_rfc3986_sftp_uris_and_never_uses_hostname_as_uri_host() {
    let payload = status_payload(
        None,
        vec![
            (
                "k_v6",
                peer(
                    "nV6Only",
                    "ipv6 box",
                    "",
                    "linux",
                    &["fd7a:115c:a1e0::1"],
                    Some(true),
                ),
            ),
            (
                "k_fb",
                peer(
                    "nNoDns",
                    "My Laptop With Spaces",
                    "",
                    "macOS",
                    &["100.64.0.25", "fd7a:115c:a1e0::25"],
                    Some(true),
                ),
            ),
            (
                "k_bad",
                peer(
                    "nHostOnly",
                    "Unresolvable Name",
                    "",
                    "linux",
                    &[],
                    Some(true),
                ),
            ),
            (
                "k_dns",
                peer(
                    "node/with spaces?bad",
                    "encode-host",
                    "encode-host.tail1.ts.net.",
                    "openbsd",
                    &["100.64.0.30"],
                    Some(true),
                ),
            ),
        ],
    );
    let host = Arc::new(MockTailscaleHost::new(move |_| ok_json_response(&payload)));
    let mut mgr = load_tailscale_plugin(
        Arc::clone(&host),
        config_map(json!({
            "default_username": "alice smith",
            "default_path": "srv/my data/./skip/../logs",
            "default_port": 22,
            "device_overrides": [{
                "device": "My Laptop With Spaces",
                "username": "-oProxyCommand=id",
                "port": 2222,
                "path": "   "
            }]
        })),
    );

    let section = refresh_section(&mut mgr);
    assert_eq!(section.items.len(), 3);
    assert!(section.items.iter().all(|i| i.id != "nHostOnly"));
    assert_eq!(
        find_item(&section, "nV6Only").uri.as_deref(),
        Some("sftp://alice%20smith@[fd7a:115c:a1e0::1]/srv/my%20data/logs")
    );
    assert_eq!(
        find_item(&section, "nNoDns").uri.as_deref(),
        Some("sftp://100.64.0.25:2222/srv/my%20data/logs")
    );
    let dns = find_item(&section, "node-with-spaces-bad");
    assert_eq!(dns.icon.as_deref(), Some("terminal"));
    assert_eq!(
        dns.uri.as_deref(),
        Some("sftp://alice%20smith@encode-host.tail1.ts.net/srv/my%20data/logs")
    );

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
    assert_eq!(
        find_item(&ip_section, "node-with-spaces-bad")
            .uri
            .as_deref(),
        Some("sftp://ops%2Bdev%251@100.64.0.30/")
    );
}

#[test]
fn hardens_unsafe_usernames_malformed_ipv6_special_paths_and_overlong_uris() {
    let payload = status_payload(
        None,
        vec![
            (
                "k_bad_v6_fb",
                peer(
                    "nBadV6Fallback",
                    "bad-v6-fb",
                    "good-dns.tail1.ts.net.",
                    "linux",
                    &[":::", "1::2::3", "deadbeef:1", ":1", "1:", "fd7a:115c::2"],
                    Some(true),
                ),
            ),
            (
                "k_bad_v6_only",
                peer(
                    "nBadV6Only",
                    "bad-v6-only",
                    "",
                    "linux",
                    &[":::", "1::2::3", "1:2:3:4:5:6:7::8"],
                    Some(true),
                ),
            ),
            (
                "k_colon",
                peer(
                    "nColon",
                    "colon",
                    "colon.tail1.ts.net.",
                    "linux",
                    &["100.64.0.41"],
                    Some(true),
                ),
            ),
            (
                "k_semi",
                peer(
                    "nSemi",
                    "semi",
                    "semi.tail1.ts.net.",
                    "linux",
                    &["100.64.0.42"],
                    Some(true),
                ),
            ),
            (
                "k_slash",
                peer(
                    "nSlash",
                    "slash",
                    "slash.tail1.ts.net.",
                    "linux",
                    &["100.64.0.43"],
                    Some(true),
                ),
            ),
            (
                "k_at",
                peer(
                    "nAt",
                    "at",
                    "at.tail1.ts.net.",
                    "linux",
                    &["100.64.0.44"],
                    Some(true),
                ),
            ),
        ],
    );

    let host = Arc::new(MockTailscaleHost::new(move |_| ok_json_response(&payload)));
    let mut mgr = load_tailscale_plugin(
        Arc::clone(&host),
        config_map(json!({
            "address_mode": "tailscale_ip",
            "default_path": "../../../dir//café\\a?b#c",
            "device_overrides": [
                { "device": "colon", "username": "alice:secret" },
                { "device": "semi", "username": "alice;param=1" },
                { "device": "slash", "username": "alice/sub" },
                { "device": "at", "username": "alice@evil.com" }
            ]
        })),
    );

    let section = refresh_section(&mut mgr);
    // Peer with only malformed IPv6 and blank DNS is skipped cleanly.
    assert!(section.items.iter().all(|i| i.id != "nBadV6Only"));

    // Malformed IPv6 entries are ignored in favor of the valid IPv6 address;
    // special path chars (\, ?, #, UTF-8, //, leading ../) normalize & percent-encode safely.
    let expected_path = "/dir/caf%C3%A9%5Ca%3Fb%23c";
    assert_eq!(
        find_item(&section, "nBadV6Fallback").uri.as_deref(),
        Some(format!("sftp://[fd7a:115c::2]{expected_path}").as_str())
    );

    // Usernames with ':', ';', '/', or '@' omit userinfo so URI remains valid & consistent.
    for (id, ip) in [
        ("nColon", "100.64.0.41"),
        ("nSemi", "100.64.0.42"),
        ("nSlash", "100.64.0.43"),
        ("nAt", "100.64.0.44"),
    ] {
        assert_eq!(
            find_item(&section, id).uri.as_deref(),
            Some(format!("sftp://{ip}{expected_path}").as_str())
        );
    }

    // Overlong (> MAX_SIDEBAR_URI_BYTES) remote path rejects URI cleanly (skips peer).
    let huge_path = format!("/{}", "a".repeat(MAX_SIDEBAR_URI_BYTES));
    mgr.update_config(PLUGIN_ID, config_map(json!({ "default_path": huge_path })))
        .expect("update overlong path");
    let overlong_section = refresh_section(&mut mgr);
    assert!(overlong_section.items.is_empty());
}

#[test]
fn socket_fallback_only_on_not_found_and_no_double_stall() {
    let fallback_host = Arc::new(MockTailscaleHost::new(|req| {
        assert_eq!(req.path, STATUS_PATH);
        assert_eq!(req.host.as_deref(), Some("local-tailscaled.sock"));
        assert_eq!(req.timeout_ms, Some(2000));
        if req.socket == PRIMARY_SOCK {
            Err(HostError::NotFound(PRIMARY_SOCK.to_owned()))
        } else {
            ok_json_response(&status_payload(
                None,
                vec![(
                    "k1",
                    peer(
                        "nFallback",
                        "fb",
                        "fb.tail1.ts.net.",
                        "linux",
                        &["100.64.0.99"],
                        Some(true),
                    ),
                )],
            ))
        }
    }));
    let mut mgr = load_tailscale_plugin(Arc::clone(&fallback_host), Map::new());
    let section = refresh_section(&mut mgr);
    assert_eq!(section.items.len(), 1);
    let sockets: Vec<String> = fallback_host
        .calls()
        .into_iter()
        .map(|c| c.socket)
        .collect();
    assert_eq!(sockets, vec![PRIMARY_SOCK, FALLBACK_SOCK]);

    let missing_host = Arc::new(MockTailscaleHost::new(|req| {
        Err(HostError::NotFound(req.socket.clone()))
    }));
    let mut mgr = load_tailscale_plugin(Arc::clone(&missing_host), Map::new());
    let section = refresh_section(&mut mgr);
    assert!(section.items.is_empty() && section.error_text.is_none());
    assert_eq!(missing_host.calls().len(), 2);

    for (resp, expected_err) in [
        (
            Err(HostError::OperationFailed(
                "connection timed out".to_owned(),
            )),
            "Tailscale status unavailable",
        ),
        (
            Ok(UnixHttpResponse {
                status: 500,
                body: "internal error".to_owned(),
                truncated: false,
            }),
            "Tailscale status unavailable",
        ),
    ] {
        let host = Arc::new(MockTailscaleHost::new(move |_| resp.clone()));
        let mut mgr = load_tailscale_plugin(Arc::clone(&host), Map::new());
        let section = refresh_section(&mut mgr);
        assert!(section.items.is_empty());
        assert_eq!(section.error_text.as_deref(), Some(expected_err));
        assert_eq!(host.calls().len(), 1);
        assert_eq!(host.calls()[0].socket, PRIMARY_SOCK);
    }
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
                body: "{".to_owned(),
                truncated: true,
            }),
            Some("Tailscale status response was too large"),
        ),
        (
            Ok(UnixHttpResponse {
                status: 200,
                body: "{bad json".to_owned(),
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
        assert_eq!(section.error_text, expected_err.map(|m| format!("[tr]{m}")));
    }
}

#[test]
fn translates_runtime_status_and_action_labels_via_i18n_bridge() {
    let payload = status_payload(
        None,
        vec![
            (
                "k1",
                peer(
                    "nOn",
                    "on",
                    "on.tail1.ts.net.",
                    "linux",
                    &["100.64.0.1"],
                    Some(true),
                ),
            ),
            (
                "k2",
                peer(
                    "nOff",
                    "off",
                    "off.tail1.ts.net.",
                    "linux",
                    &["100.64.0.2"],
                    Some(false),
                ),
            ),
            (
                "k3",
                with_fields(
                    peer(
                        "nExp",
                        "exp",
                        "exp.tail1.ts.net.",
                        "linux",
                        &["100.64.0.3"],
                        Some(true),
                    ),
                    json!({ "Expired": true }),
                ),
            ),
        ],
    );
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
    assert_eq!(
        find_item(&section, "nOff").subtitle.as_deref(),
        Some("100.64.0.2 · linux · L:Offline")
    );
    assert_eq!(
        find_item(&section, "nOff").actions[0].label,
        "L:Connect anyway"
    );
    assert_eq!(
        find_item(&section, "nExp").subtitle.as_deref(),
        Some("100.64.0.3 · linux · L:Expired")
    );
    assert_eq!(
        find_item(&section, "nExp").actions[0].label,
        "L:Connect anyway"
    );
}
