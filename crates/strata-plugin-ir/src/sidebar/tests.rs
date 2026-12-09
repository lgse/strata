// SPDX-License-Identifier: MIT

use crate::annotations::AnnotationTone;
use crate::manifest::{
    validate_unix_http_host, validate_unix_http_path, validate_unix_http_socket_path,
};

use super::{
    MAX_SIDEBAR_URI_BYTES, MAX_UNIX_HTTP_HOST_BYTES, MAX_UNIX_HTTP_PATH_BYTES,
    MAX_UNIX_HTTP_SOCKET_BYTES, SidebarActionCtx, SidebarActionKind, SidebarActionResult,
    SidebarBadge, SidebarItem, SidebarItemAction, SidebarRefreshCtx, SidebarRefreshTrigger,
    SidebarSectionUpdate, SidebarSnapshot, is_valid_sidebar_action_id, is_valid_sidebar_item_id,
    validate_plugin_navigation_uri,
};

#[test]
fn sidebar_ir_roundtrips_json() {
    let snapshot = SidebarSnapshot {
        sections: vec![SidebarSectionUpdate {
            id: "tailscale".into(),
            items: vec![SidebarItem {
                id: "peer:node-1".into(),
                label: "build-box".into(),
                subtitle: Some("100.64.0.1".into()),
                icon: Some("terminal".into()),
                uri: Some("sftp://alice@build-box.ts.net/home/alice".into()),
                match_uris: vec!["sftp://alice@100.64.0.1/home/alice".into()],
                badge: Some(SidebarBadge {
                    tone: AnnotationTone::Success,
                    color: None,
                    text: Some("SSH".into()),
                    dot: true,
                }),
                disabled: false,
                actions: vec![
                    SidebarItemAction {
                        id: "connect".into(),
                        label: "Connect".into(),
                        icon: Some("network".into()),
                        kind: SidebarActionKind::OpenUri {
                            uri: "sftp://build-box.ts.net/".into(),
                        },
                    },
                    SidebarItemAction {
                        id: "copy_ip".into(),
                        label: "Copy IP".into(),
                        icon: Some("copy".into()),
                        kind: SidebarActionKind::CopyText {
                            text: "100.64.0.1".into(),
                        },
                    },
                    SidebarItemAction {
                        id: "refresh".into(),
                        label: "Refresh".into(),
                        icon: Some("refresh".into()),
                        kind: SidebarActionKind::Refresh,
                    },
                    SidebarItemAction {
                        id: "ping".into(),
                        label: "Ping".into(),
                        icon: None,
                        kind: SidebarActionKind::Callback,
                    },
                ],
            }],
            empty_text: None,
            error_text: None,
        }],
    };

    let json = serde_json::to_string(&snapshot).expect("serialize snapshot");
    let decoded: SidebarSnapshot = serde_json::from_str(&json).expect("deserialize snapshot");
    assert_eq!(decoded, snapshot);

    let ctx = SidebarRefreshCtx {
        trigger: SidebarRefreshTrigger::ConfigChange,
    };
    let ctx_json = serde_json::to_string(&ctx).expect("serialize refresh ctx");
    assert_eq!(ctx_json, r#"{"trigger":"config_change"}"#);
    assert_eq!(
        serde_json::from_str::<SidebarRefreshCtx>(&ctx_json).expect("deserialize"),
        ctx
    );

    let act_ctx = SidebarActionCtx {
        section_id: "tailscale".into(),
        item_id: "peer:node-1".into(),
        action_id: "ping".into(),
    };
    let act_json = serde_json::to_string(&act_ctx).expect("serialize action ctx");
    assert_eq!(
        serde_json::from_str::<SidebarActionCtx>(&act_json).expect("deserialize"),
        act_ctx
    );

    let res = SidebarActionResult {
        refresh: true,
        copy_text: Some("100.64.0.1".into()),
        open_uri: Some("sftp://100.64.0.1/".into()),
    };
    let res_json = serde_json::to_string(&res).expect("serialize action result");
    assert_eq!(
        serde_json::from_str::<SidebarActionResult>(&res_json).expect("deserialize"),
        res
    );
}

#[test]
fn validates_item_and_action_ids() {
    assert!(is_valid_sidebar_item_id("peer:node_1-a.b"));
    assert!(!is_valid_sidebar_item_id(""));
    assert!(!is_valid_sidebar_item_id("a/b"));
    assert!(!is_valid_sidebar_item_id(&"a".repeat(65)));

    assert!(is_valid_sidebar_action_id("copy_ip-1.0"));
    assert!(!is_valid_sidebar_action_id(""));
    assert!(!is_valid_sidebar_action_id("bad:id"));
    assert!(!is_valid_sidebar_action_id("bad/id"));
    assert!(!is_valid_sidebar_action_id(&"a".repeat(33)));
}

#[test]
fn navigation_uri_accepts_allowed_schemes_and_ipv6() {
    for valid in [
        "sftp://alice@box.ts.net/srv/data",
        "sftp://box.ts.net:2222/",
        "sftp://[fd7a:115c:a1e0::1]/",
        "sftp://alice@[fd7a:115c:a1e0::1]:2222/home/alice%20dir",
        "smb://nas.local/share",
        "ftp://ftp.example.com:21/pub",
        "ftps://secure.example.com/",
        "dav://cloud.example.com/remote.php/dav",
        "davs://cloud.example.com:443/files",
        "file:///home/user/Documents",
        "file://localhost/tmp/test%20file.txt",
        "file:///",
    ] {
        assert!(
            validate_plugin_navigation_uri(valid).is_ok(),
            "expected valid URI: {valid}"
        );
    }
}

#[test]
fn navigation_uri_rejects_disallowed_schemes_smuggling_and_traversal() {
    let overlong = format!("sftp://host/{}", "a".repeat(MAX_SIDEBAR_URI_BYTES));
    let cases = [
        "",
        "admin:///etc/shadow",
        "nfs://server/export",
        "afp://server/share",
        "javascript:alert(1)",
        "data:text/plain,hi",
        "http://example.com/",
        "https://example.com/",
        "SFTP://box.ts.net/",
        "sftp://host/path?query=1",
        "sftp://host/path#frag",
        "sftp://host/a b",
        "sftp://host/a\\b",
        "sftp://host/a\nb",
        "sftp://host/a\0b",
        "sftp://host/bad%2",
        "sftp://host/bad%zz",
        "sftp://host/nul%00byte",
        "sftp://-oProxyCommand=id@host/",
        "sftp://%2doProxyCommand=id@host/",
        "sftp://user:pass@host/",
        "sftp://user;param@host/",
        "sftp://user%3apass@host/",
        "sftp://user%3Bparam@host/",
        "sftp://user%2fpath@host/",
        "sftp://user%40extra@host/",
        "sftp://a@b@host/",
        "sftp://@host/",
        "sftp://",
        "sftp:///no-host",
        "sftp://-badhost/",
        "sftp://.badhost/",
        "sftp://bad..host/",
        "sftp://fd7a:115c:a1e0::1/",
        "sftp://[fd7a::1%25eth0]/",
        "sftp://[not-ipv6]/",
        "sftp://host:0/",
        "sftp://host:65536/",
        "sftp://host:abc/",
        "sftp://host:/",
        "file://remotehost/etc/passwd",
        "file:///home/user/../etc/passwd",
        "file:///home/user/%2e%2e/etc/passwd",
        "file:///home/user/bad%5cpath",
        "file:///home/user/bad%2fpath",
        &overlong,
    ];
    for invalid in cases {
        assert!(
            validate_plugin_navigation_uri(invalid).is_err(),
            "expected invalid URI to be rejected: {invalid:?}"
        );
    }
}

#[test]
fn unix_http_validators_enforce_socket_path_and_host_invariants() {
    for valid_sock in [
        "/run/tailscale/tailscaled.sock",
        "/var/run/tailscale/tailscaled.sock",
        "/tmp/strata-test/daemon.sock",
    ] {
        assert!(
            validate_unix_http_socket_path(valid_sock).is_ok(),
            "expected valid socket: {valid_sock}"
        );
    }

    let overlong_sock = format!("/run/{}", "a".repeat(MAX_UNIX_HTTP_SOCKET_BYTES));
    for bad_sock in [
        "",
        "@abstract-socket",
        "relative/path.sock",
        "/run/tailscale/",
        "/run//tailscaled.sock",
        "/run/./tailscaled.sock",
        "/run/../tailscaled.sock",
        "/run/has space.sock",
        "/run/has\0nul.sock",
        "/run/has\\backslash.sock",
        "/proc/self/fd/3",
        "/dev/log",
        "/sys/kernel/uevent",
        "/etc/shadow",
        "/usr/lib/foo.sock",
        "/bin/sh",
        "/lib/foo.sock",
        "/lib64/foo.sock",
        "/boot/vmlinuz",
        "/root/daemon.sock",
        "/run/user/1000/bus",
        "/run/user/1000/wayland-0",
        "/run/user/1000/pipewire-0",
        "/run/user/1000/pulse/native",
        "/run/user/1000/gnupg/S.gpg-agent",
        "/run/user/1000/keyring/control",
        "/run/user/1000/gcr/ssh",
        "/tmp/ssh-agent.sock",
        "/run/user/1000/at-spi/bus_0",
        &overlong_sock,
    ] {
        assert!(
            validate_unix_http_socket_path(bad_sock).is_err(),
            "expected socket rejected: {bad_sock:?}"
        );
    }

    for valid_path in ["/", "/localapi/v0/status", "/v1/items_list-2.json"] {
        assert!(
            validate_unix_http_path(valid_path).is_ok(),
            "expected valid path: {valid_path}"
        );
    }
    let overlong_path = format!("/{}", "a".repeat(MAX_UNIX_HTTP_PATH_BYTES));
    for bad_path in [
        "",
        "localapi/v0/status",
        "/localapi/v0/status?all=1",
        "/localapi/v0/status#frag",
        "/localapi/%2e%2e/secret",
        "/localapi/../secret",
        "/localapi/..",
        "/localapi/./status",
        "/localapi/.",
        "/localapi//status",
        "/localapi/status\r\nX-Test: 1",
        "/localapi/with space",
        "/localapi/back\\slash",
        &overlong_path,
    ] {
        assert!(
            validate_unix_http_path(bad_path).is_err(),
            "expected path rejected: {bad_path:?}"
        );
    }

    for valid_host in ["localhost", "local-tailscaled.sock", "daemon_1:8080"] {
        assert!(
            validate_unix_http_host(valid_host).is_ok(),
            "expected valid host: {valid_host}"
        );
    }
    let overlong_host = "a".repeat(MAX_UNIX_HTTP_HOST_BYTES + 1);
    for bad_host in [
        "",
        ":8080",
        "localhost:0",
        "localhost:70000",
        "localhost:abc",
        "bad host",
        "evil\r\nX-Inject: 1",
        "a:b:c",
        &overlong_host,
    ] {
        assert!(
            validate_unix_http_host(bad_host).is_err(),
            "expected host rejected: {bad_host:?}"
        );
    }
}
