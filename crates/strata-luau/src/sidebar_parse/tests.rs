// SPDX-License-Identifier: MIT

use std::collections::HashSet;

use mlua::{Lua, Value};
use strata_plugin_ir::{
    AnnotationTone, MAX_SIDEBAR_ACTIONS_PER_ITEM, MAX_SIDEBAR_BADGE_TEXT_BYTES,
    MAX_SIDEBAR_COPY_TEXT_BYTES, MAX_SIDEBAR_ITEMS_PER_SECTION, MAX_SIDEBAR_LABEL_BYTES,
    MAX_SIDEBAR_STATUS_TEXT_BYTES, MAX_SIDEBAR_SUBTITLE_BYTES, SidebarActionKind,
};

use super::{parse_sidebar_action_result, parse_sidebar_snapshot};

#[test]
fn parses_valid_snapshot_drops_undeclared_sections_and_duplicate_items() {
    let lua = Lua::new();
    let val: Value = lua
        .load(
            r##"
            return {
                sections = {
                    {
                        id = "undeclared",
                        items = { { id = "x", label = "Should be dropped" } },
                    },
                    {
                        id = "tailscale",
                        empty_text = "No\tpeers\x07",
                        items = {
                            {
                                id = "node:1",
                                label = "alpha\nbox\x1b",
                                subtitle = "100.64.0.1\r\nlinux",
                                icon = "terminal",
                                uri = "sftp://alice@alpha.ts.net/",
                                badge = { tone = "success", color = "#00FFAA", dot = true, text = "SSH" },
                                disabled = false,
                                actions = {
                                    { id = "open", label = "Connect", icon = "network", kind = "open_uri", uri = "sftp://alpha.ts.net/" },
                                    { id = "copy", label = "Copy IP", icon = "copy", kind = "copy_text", text = "100.64.0.1\n\t\x1b" },
                                    { id = "ref", label = "Refresh", icon = "refresh", kind = "refresh" },
                                    { id = "cb", label = "Ping", kind = "callback" },
                                    { id = "open", label = "Duplicate action", kind = "refresh" },
                                    { id = "bad/id", label = "Invalid action id", kind = "refresh" },
                                    { id = "bad_uri", label = "Admin", kind = "open_uri", uri = "admin:///etc/shadow" },
                                },
                            },
                            {
                                id = "node:1",
                                label = "duplicate item keeps first",
                            },
                            {
                                id = "bad/item",
                                label = "slash forbidden",
                            },
                            {
                                id = "node:2",
                                label = "offline-box",
                                uri = "admin:///etc/shadow",
                                badge = { tone = "muted" },
                                disabled = true,
                            },
                        },
                    },
                    {
                        id = "tailscale",
                        items = { { id = "dup_sec", label = "duplicate section dropped" } },
                    },
                },
            }
            "##,
        )
        .eval()
        .expect("eval lua");

    let declared = HashSet::from(["tailscale"]);
    let snapshot = parse_sidebar_snapshot(&val, &declared, true)
        .expect("parse snapshot")
        .expect("some snapshot");

    assert_eq!(snapshot.sections.len(), 1);
    let sec = &snapshot.sections[0];
    assert_eq!(sec.id, "tailscale");
    assert_eq!(sec.empty_text.as_deref(), Some("No peers"));
    assert_eq!(sec.items.len(), 2);

    let first = &sec.items[0];
    assert_eq!(first.id, "node:1");
    assert_eq!(first.label, "alpha box");
    assert_eq!(first.subtitle.as_deref(), Some("100.64.0.1  linux"));
    assert_eq!(first.icon.as_deref(), Some("terminal"));
    assert_eq!(first.uri.as_deref(), Some("sftp://alice@alpha.ts.net/"));
    assert!(!first.disabled);
    let badge = first.badge.as_ref().expect("badge");
    assert_eq!(badge.tone, AnnotationTone::Success);
    assert_eq!(badge.color.as_deref(), Some("#00ffaa"));
    assert_eq!(badge.text.as_deref(), Some("SSH"));
    assert!(badge.dot);
    assert_eq!(first.actions.len(), 4);
    assert_eq!(
        first.actions[1].kind,
        SidebarActionKind::CopyText {
            text: "100.64.0.1\n\t".into()
        }
    );

    let second = &sec.items[1];
    assert_eq!(second.id, "node:2");
    assert_eq!(second.uri, None, "disallowed admin:// URI must be stripped");
    assert!(second.disabled);
    assert!(second.badge.as_ref().expect("default dot badge").dot);
}

#[test]
fn enforces_clipboard_capability_and_caps_on_items_actions_and_text() {
    let lua = Lua::new();
    let val: Value = lua
        .load(
            r#"
            local items = {}
            for i = 1, 80 do
                local actions = {}
                for j = 1, 12 do
                    actions[j] = { id = "act_" .. j, label = string.rep("A", 80), kind = "refresh" }
                end
                actions[1] = { id = "copy_no_cap", label = "Copy", kind = "copy_text", text = "secret" }
                items[i] = {
                    id = "item_" .. i,
                    label = string.rep("é", 40),
                    subtitle = string.rep("s", 200),
                    badge = { tone = "info", text = string.rep("b", 40) },
                    actions = actions,
                }
            end
            return {
                sections = {
                    {
                        id = "sec",
                        error_text = string.rep("e", 150),
                        items = items,
                    },
                },
            }
            "#,
        )
        .eval()
        .expect("eval");

    let declared = HashSet::from(["sec"]);
    let snap = parse_sidebar_snapshot(&val, &declared, false)
        .expect("parse")
        .expect("some");
    let sec = &snap.sections[0];
    assert_eq!(sec.items.len(), MAX_SIDEBAR_ITEMS_PER_SECTION);
    assert!(sec.error_text.as_deref().expect("error_text").len() <= MAX_SIDEBAR_STATUS_TEXT_BYTES);

    let item = &sec.items[0];
    assert!(item.label.len() <= MAX_SIDEBAR_LABEL_BYTES);
    assert!(item.label.is_char_boundary(item.label.len()));
    assert!(item.subtitle.as_deref().expect("subtitle").len() <= MAX_SIDEBAR_SUBTITLE_BYTES);
    assert!(
        item.badge
            .as_ref()
            .expect("badge")
            .text
            .as_deref()
            .expect("badge text")
            .len()
            <= MAX_SIDEBAR_BADGE_TEXT_BYTES
    );
    assert_eq!(item.actions.len(), MAX_SIDEBAR_ACTIONS_PER_ITEM);
    assert!(
        item.actions
            .iter()
            .all(|a| !matches!(a.kind, SidebarActionKind::CopyText { .. })),
        "CopyText actions must be dropped without Capability::Clipboard"
    );
}

#[test]
fn parses_action_result_with_clipboard_gating_nul_rejection_and_uri_validation() {
    let lua = Lua::new();
    let val: Value = lua
        .load(
            r#"
            return {
                refresh = true,
                copy_text = "line1\n\tline2\x1b" .. string.rep("x", 3000),
                open_uri = "sftp://box.ts.net/",
            }
            "#,
        )
        .eval()
        .expect("eval");

    let with_cap = parse_sidebar_action_result(&val, true)
        .expect("parse with cap")
        .expect("some");
    assert!(with_cap.refresh);
    let copied = with_cap.copy_text.expect("copy text");
    assert!(copied.starts_with("line1\n\tline2"));
    assert!(!copied.contains('\x1b'));
    assert_eq!(copied.len(), MAX_SIDEBAR_COPY_TEXT_BYTES);
    assert_eq!(with_cap.open_uri.as_deref(), Some("sftp://box.ts.net/"));

    let without_cap = parse_sidebar_action_result(&val, false)
        .expect("parse without cap")
        .expect("some");
    assert!(without_cap.refresh);
    assert_eq!(
        without_cap.copy_text, None,
        "copy_text must be stripped without Capability::Clipboard"
    );

    let nul_and_bad_uri: Value = lua
        .load(
            r#"
            return {
                copy_text = "has\0nul",
                open_uri = "sftp://-oProxyCommand=id@host/",
            }
            "#,
        )
        .eval()
        .expect("eval");
    let sanitized = parse_sidebar_action_result(&nul_and_bad_uri, true)
        .expect("parse")
        .expect("some");
    assert_eq!(sanitized.copy_text, None);
    assert_eq!(sanitized.open_uri, None);
}

#[test]
fn parses_and_sanitizes_match_uris_with_cap_dedup_and_network_filter() {
    let lua = Lua::new();
    let val: Value = lua
        .load(
            r#"
            return {
                sections = {
                    {
                        id = "tailscale",
                        items = {
                            {
                                id = "box",
                                label = "box",
                                uri = "sftp://box.ts.net/",
                                match_uris = {
                                    "sftp://box.ts.net/",
                                    "file:///etc/passwd",
                                    "admin:///root",
                                    "sftp://100.64.0.10/",
                                    "sftp://100.64.0.10/",
                                    "sftp://[fd7a:115c:a1e0::10]/",
                                    "sftp://100.64.0.11/",
                                    "sftp://100.64.0.12/",
                                    "sftp://100.64.0.13/",
                                },
                            },
                        },
                    },
                },
            }
            "#,
        )
        .eval()
        .expect("eval");
    let declared: HashSet<&str> = ["tailscale"].into_iter().collect();
    let snap = parse_sidebar_snapshot(&val, &declared, false)
        .expect("parse")
        .expect("some");
    let item = &snap.sections[0].items[0];
    assert_eq!(
        item.match_uris,
        vec![
            "sftp://100.64.0.10/",
            "sftp://[fd7a:115c:a1e0::10]/",
            "sftp://100.64.0.11/",
            "sftp://100.64.0.12/",
        ]
    );
}
