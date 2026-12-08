// SPDX-License-Identifier: MIT

use std::collections::BTreeMap;

use super::{
    AnnotateTrigger, AnnotationTone, ColumnCell, DirectoryAnnotateCtx, DirectoryAnnotation,
    DirectoryEntryInfo, HeaderBadge, ItemAnnotation, ItemBadge, ItemBadgeStyle, is_valid_hex_color,
    normalize_hex_color,
};

#[test]
fn directory_annotation_and_context_roundtrip_json() {
    let annotation = DirectoryAnnotation {
        active: true,
        header_badges: vec![HeaderBadge {
            id: Some("branch".into()),
            text: "strata-next".into(),
            icon: Some("strata-git-branch".into()),
            tone: AnnotationTone::Neutral,
            color: Some("#7aa2f7".into()),
            copy_text: Some("strata-next".into()),
        }],
        items: BTreeMap::from([(
            "README.md".to_owned(),
            ItemAnnotation {
                badge: Some(ItemBadge {
                    tone: AnnotationTone::Warning,
                    color: Some("#e0af68".into()),
                    style: ItemBadgeStyle::Icon,
                    icon: Some("strata-pencil".into()),
                    label: Some("M".into()),
                }),
                dimmed: false,
                name_tone: Some(AnnotationTone::Warning),
                name_color: Some("#e0af68".into()),
                cells: BTreeMap::from([(
                    "status".to_owned(),
                    ColumnCell {
                        text: "Modified".into(),
                        tone: Some(AnnotationTone::Warning),
                        color: Some("#e0af68".into()),
                        muted: false,
                        mono: false,
                        sort_rank: Some(60.0),
                        sort_text: Some("Modified".into()),
                    },
                )]),
                a11y_label: Some("Git: Modified".into()),
            },
        )]),
        ttl_ms: Some(5_000),
    };

    let json = serde_json::to_string(&annotation).expect("serialize annotation");
    let decoded: DirectoryAnnotation = serde_json::from_str(&json).expect("deserialize annotation");
    assert_eq!(decoded, annotation);

    let ctx = DirectoryAnnotateCtx {
        dir: "/repo/crates".into(),
        scope_root: Some("/repo".into()),
        rel_dir: Some("crates".into()),
        scope_epoch: 4,
        matched_children: vec!["subrepo".into()],
        present_watch_paths: vec![".git/HEAD".into(), ".git/MERGE_HEAD".into()],
        entries: vec![DirectoryEntryInfo {
            name: "README.md".into(),
            is_dir: false,
            is_symlink: false,
            is_hidden: false,
        }],
        entries_truncated: false,
        config: serde_json::Map::from_iter([("chip_style".into(), serde_json::json!("icons"))]),
        trigger: AnnotateTrigger::FsChange,
    };

    let ctx_json = serde_json::to_string(&ctx).expect("serialize ctx");
    assert!(ctx_json.contains("\"fs_change\""));
    let decoded_ctx: DirectoryAnnotateCtx =
        serde_json::from_str(&ctx_json).expect("deserialize ctx");
    assert_eq!(decoded_ctx, ctx);
}

#[test]
fn header_badge_defaults_tone_to_neutral_and_item_badge_defaults_style_to_icon() {
    let badge: HeaderBadge =
        serde_json::from_str(r#"{"text":"main"}"#).expect("deserialize minimal header badge");
    assert_eq!(badge.tone, AnnotationTone::Neutral);
    assert_eq!(badge.id, None);
    assert_eq!(badge.icon, None);
    assert_eq!(badge.copy_text, None);

    let item_badge: ItemBadge =
        serde_json::from_str(r#"{"tone":"danger"}"#).expect("deserialize minimal item badge");
    assert_eq!(item_badge.tone, AnnotationTone::Danger);
    assert_eq!(item_badge.style, ItemBadgeStyle::Icon);
}

#[test]
fn tone_and_style_name_parsers_cover_all_variants_and_reject_unknown() {
    let tones = [
        ("neutral", AnnotationTone::Neutral),
        ("muted", AnnotationTone::Muted),
        ("accent", AnnotationTone::Accent),
        ("info", AnnotationTone::Info),
        ("success", AnnotationTone::Success),
        ("warning", AnnotationTone::Warning),
        ("danger", AnnotationTone::Danger),
    ];
    for (name, expected) in tones {
        assert_eq!(AnnotationTone::from_name(name), Some(expected));
        assert_eq!(expected.as_str(), name);
    }
    assert_eq!(AnnotationTone::from_name("purple"), None);

    assert_eq!(
        ItemBadgeStyle::from_name("icon"),
        Some(ItemBadgeStyle::Icon)
    );
    assert_eq!(ItemBadgeStyle::from_name("dot"), Some(ItemBadgeStyle::Dot));
    assert_eq!(ItemBadgeStyle::from_name("pill"), None);
}

#[test]
fn hex_color_validation_normalizes_and_enforces_alpha_flag() {
    assert_eq!(
        normalize_hex_color(" #AAbbCC ", false),
        Some("#aabbcc".to_owned())
    );
    assert_eq!(normalize_hex_color("#aabbcc80", false), None);
    assert_eq!(
        normalize_hex_color("#AABBCC80", true),
        Some("#aabbcc80".to_owned())
    );
    assert!(!is_valid_hex_color("", true));
    assert!(!is_valid_hex_color("aabbcc", true));
    assert!(!is_valid_hex_color("#abc", true));
    assert!(!is_valid_hex_color("#gggggg", true));
}
