// SPDX-License-Identifier: MIT

use std::sync::Arc;

use strata_components::sidebar::{ItemId, SidebarState};
use strata_core::model::Location;
use strata_kit::icons::IconName;
use strata_plugin_ir::{SidebarActionKind, SidebarItem};

use super::{
    PluginSections, match_mounted_share_uri, resolve_action_icon, resolve_plugin_uri,
    section_heading_key,
};
use crate::plugins::ComposedSidebarSection;

#[test]
fn resolve_plugin_uri_converts_file_and_enforces_local_only() {
    let local = resolve_plugin_uri("file:///tmp/demo/./folder", false).expect("valid file URI");
    assert_eq!(
        local.native_path().unwrap().to_str(),
        Some("/tmp/demo/folder")
    );

    assert!(
        resolve_plugin_uri("file:///tmp/demo/../folder", false).is_none(),
        "file:// path traversal segments must be rejected"
    );

    let local_chooser = resolve_plugin_uri("file:///tmp/demo", true).expect("file in chooser");
    assert_eq!(
        local_chooser.native_path().unwrap().to_str(),
        Some("/tmp/demo")
    );

    let sftp = resolve_plugin_uri("sftp://alice@box.ts.net/home", false).expect("valid sftp");
    assert_eq!(sftp.uri_value(), Some("sftp://alice@box.ts.net/home"));

    assert!(
        resolve_plugin_uri("sftp://alice@box.ts.net/home", true).is_none(),
        "network URIs must be rejected in local_only chooser mode"
    );
    assert!(
        resolve_plugin_uri("sftp://-oProxyCommand=id@box.ts.net/", false).is_none(),
        "SSH flag injection must be rejected"
    );
    assert!(
        resolve_plugin_uri("admin:///etc", false).is_none(),
        "disallowed schemes must be rejected"
    );
}

#[test]
fn normalized_origin_matcher_handles_default_ports_case_dot_user_ipv6_and_prefix() {
    let candidates = vec![
        (
            "dev-sftp-default".to_owned(),
            Location::uri("sftp://alice@Box.TS.Net./"),
        ),
        (
            "dev-sftp-custom".to_owned(),
            Location::uri("sftp://bob@box.ts.net:2222/srv/data"),
        ),
        (
            "dev-sftp-ipv6".to_owned(),
            Location::uri("sftp://[fd7a:115c:a1e0:0000::1]/"),
        ),
    ];

    assert_eq!(
        match_mounted_share_uri("sftp://alice@box.ts.net:22/home/alice", &candidates).as_deref(),
        Some("dev-sftp-default")
    );
    assert_eq!(
        match_mounted_share_uri("sftp://box.ts.net/var", &candidates).as_deref(),
        Some("dev-sftp-default")
    );
    assert_eq!(
        match_mounted_share_uri("sftp://charlie@box.ts.net/", &candidates),
        None
    );
    assert_eq!(
        match_mounted_share_uri("sftp://bob@box.ts.net:2222/srv/data/sub", &candidates).as_deref(),
        Some("dev-sftp-custom")
    );
    assert_eq!(
        match_mounted_share_uri("sftp://bob@box.ts.net:2222/srv/data2", &candidates),
        None
    );
    assert_eq!(
        match_mounted_share_uri("sftp://[FD7A:115C:A1E0::1]:22/etc", &candidates).as_deref(),
        Some("dev-sftp-ipv6")
    );
}

#[test]
fn resolve_action_icon_matches_catalog_and_falls_back_by_kind() {
    assert_eq!(
        resolve_action_icon(Some("copy"), &SidebarActionKind::Refresh),
        IconName::Copy
    );
    assert_eq!(
        resolve_action_icon(Some("unknown-icon-xyz"), &SidebarActionKind::Refresh),
        IconName::Refresh
    );
    assert_eq!(
        resolve_action_icon(None, &SidebarActionKind::CopyText { text: "x".into() }),
        IconName::Copy
    );
}

#[test]
fn plugin_sections_filters_remote_rows_in_chooser_and_tracks_focus_keys() {
    let mut sections = PluginSections::default();
    let mut state = SidebarState::default();
    let composed = Arc::new(vec![ComposedSidebarSection {
        key: "strata.tailscale-sftp:tailscale".to_owned(),
        plugin_id: "strata.tailscale-sftp".to_owned(),
        section_id: "tailscale".to_owned(),
        title: "TAILSCALE".to_owned(),
        priority: 50,
        default_collapsed: false,
        collapsed: false,
        hide_when_empty: true,
        claim_mounted_shares: true,
        has_clipboard_cap: true,
        items: vec![
            SidebarItem {
                id: "peer1".to_owned(),
                label: "peer1".to_owned(),
                subtitle: None,
                icon: Some("terminal".to_owned()),
                uri: Some("sftp://peer1.ts.net/".to_owned()),
                match_uris: vec![
                    "sftp://100.64.0.10/".to_owned(),
                    "sftp://[fd7a:115c:a1e0::10]/".to_owned(),
                ],
                badge: None,
                disabled: false,
                actions: Vec::new(),
            },
            SidebarItem {
                id: "offline".to_owned(),
                label: "offline".to_owned(),
                subtitle: None,
                icon: None,
                uri: Some("sftp://offline.ts.net/".to_owned()),
                match_uris: Vec::new(),
                badge: None,
                disabled: true,
                actions: Vec::new(),
            },
        ],
        empty_text: None,
        error_text: None,
    }]);

    assert!(sections.sync(Arc::clone(&composed), false, &mut state));
    assert_eq!(sections.rows().len(), 1);
    assert_eq!(
        sections.rows()[0].item,
        ItemId::Custom {
            section: "strata.tailscale-sftp:tailscale".to_owned(),
            id: "peer1".to_owned(),
        }
    );
    assert_eq!(
        sections.first_visible_heading_key(false).as_deref(),
        Some(section_heading_key("strata.tailscale-sftp:tailscale").as_str())
    );

    let peer_key = ItemId::Custom {
        section: "strata.tailscale-sftp:tailscale".to_owned(),
        id: "peer1".to_owned(),
    }
    .key(crate::sidebar::KEY);
    let heading_key = section_heading_key("strata.tailscale-sftp:tailscale");
    assert!(sections.shows_key(&heading_key, false, &state));
    assert!(sections.shows_key(&peer_key, false, &state));

    // When collapsed, custom rows are unmounted so shows_key must return false even if current.
    state.set_custom_collapsed("strata.tailscale-sftp:tailscale", true);
    assert!(sections.shows_key(&heading_key, false, &state));
    assert!(!sections.shows_key(&peer_key, false, &state));

    assert!(sections.sync(composed, true, &mut state));
    assert!(sections.rows().is_empty());
    assert!(sections.first_visible_heading_key(true).is_none());
}

#[derive(Clone, Copy)]
pub(in crate::sidebar) struct Shown {
    pub(in crate::sidebar) claim: bool,
    pub(in crate::sidebar) collapsed: bool,
    pub(in crate::sidebar) disabled: bool,
}

pub(in crate::sidebar) const SHOWN: Shown = Shown {
    claim: true,
    collapsed: false,
    disabled: false,
};

const NOT_CLAIMING: [Shown; 3] = [
    Shown {
        claim: false,
        ..SHOWN
    },
    Shown {
        collapsed: true,
        ..SHOWN
    },
    Shown {
        disabled: true,
        ..SHOWN
    },
];

pub(in crate::sidebar) fn one_item_section(
    shown: Shown,
    uri: &str,
    match_uris: &[&str],
) -> Arc<Vec<ComposedSidebarSection>> {
    Arc::new(vec![ComposedSidebarSection {
        key: "you.shares:shares".to_owned(),
        plugin_id: "you.shares".to_owned(),
        section_id: "shares".to_owned(),
        title: "SHARES".to_owned(),
        priority: 50,
        default_collapsed: false,
        collapsed: shown.collapsed,
        hide_when_empty: true,
        claim_mounted_shares: shown.claim,
        has_clipboard_cap: true,
        items: vec![SidebarItem {
            id: "share".to_owned(),
            label: "share".to_owned(),
            subtitle: None,
            icon: None,
            uri: Some(uri.to_owned()),
            match_uris: match_uris.iter().map(|&uri| uri.to_owned()).collect(),
            badge: None,
            disabled: shown.disabled,
            actions: Vec::new(),
        }],
        empty_text: None,
        error_text: None,
    }])
}

#[test]
fn claiming_section_matches_primary_and_alias_uris_and_respects_flag_and_chooser() {
    let mut sections = PluginSections::default();
    let mut state = SidebarState::default();
    let peer = |shown| {
        one_item_section(
            shown,
            "sftp://peer1.ts.net/",
            &["sftp://100.64.0.10/", "sftp://[fd7a:115c:a1e0::10]/"],
        )
    };

    for (case, hidden_row) in NOT_CLAIMING.into_iter().enumerate() {
        sections.sync(peer(hidden_row), false, &mut state);
        assert!(
            !sections.claims_mount(&Location::uri("sftp://peer1.ts.net/"), false),
            "case {case}: the mount would show nowhere"
        );
    }

    sections.sync(peer(NOT_CLAIMING[0]), false, &mut state);
    assert_eq!(
        sections.match_claimed_location(&Location::uri("sftp://alice@peer1.ts.net/"), false),
        None
    );

    sections.sync(peer(SHOWN), false, &mut state);
    assert!(sections.claims_mount(&Location::uri("sftp://peer1.ts.net/"), false));
    assert!(sections.claims_mount(&Location::uri("sftp://alice@peer1.ts.net/"), false));
    assert!(sections.claims_mount(&Location::uri("sftp://100.64.0.10/"), false));
    assert!(sections.claims_mount(&Location::uri("sftp://[fd7a:115c:a1e0::10]/"), false));
    assert!(!sections.claims_mount(&Location::uri("sftp://other.ts.net/"), false));
    assert!(!sections.claims_mount(&Location::local("/mnt/usb"), false));

    let expected = Some(ItemId::Custom {
        section: "you.shares:shares".to_owned(),
        id: "share".to_owned(),
    });
    assert_eq!(
        sections.match_claimed_location(&Location::uri("sftp://alice@100.64.0.10/"), false),
        expected
    );
    assert_eq!(
        sections.match_claimed_location(&Location::uri("sftp://alice@100.64.0.10/var/log"), false),
        None
    );

    assert!(!sections.claims_mount(&Location::uri("sftp://peer1.ts.net/"), true));
}

#[test]
fn claiming_section_takes_a_local_mount_only_at_its_items_exact_folder() {
    let mut sections = PluginSections::default();
    let mut state = SidebarState::default();
    let drive = Location::local("/home/alice/Cloud Drive");

    for uri in [
        "file:///home/alice/Cloud%20Drive",
        "file:///home/alice/Cloud%20Drive/",
    ] {
        sections.sync(one_item_section(SHOWN, uri, &[]), false, &mut state);
        for chooser in [false, true] {
            assert!(sections.claims_mount(&drive, chooser), "{uri} {chooser}");
        }
        for other in [
            "/home/alice",
            "/home/alice/Cloud Drive/Team",
            "/home/alice/Cloud",
        ] {
            assert!(
                !sections.claims_mount(&Location::local(other), false),
                "{uri} must not hide the mount at {other}"
            );
        }
        for (case, hidden_row) in NOT_CLAIMING.into_iter().enumerate() {
            sections.sync(one_item_section(hidden_row, uri, &[]), false, &mut state);
            assert!(
                !sections.claims_mount(&drive, false),
                "case {case}: the mount would show nowhere"
            );
        }
    }
}
