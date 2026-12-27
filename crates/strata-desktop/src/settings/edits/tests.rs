// SPDX-License-Identifier: MIT

use std::time::Duration;

use super::{
    CornerRoundness, MAX_ICONS_THUMBNAIL_SIZE, MIN_ICONS_THUMBNAIL_SIZE, OmarchyVariant,
    Preferences, ThemeAvailability,
};
use crate::{sandbox::MediaPreviewBackend, services::SearchLimits};

#[test]
fn theme_repair_omarchy_migration_and_preference_edits() {
    for (mode, theme, omarchy, exists, exp_mode, exp_theme) in [
        ("system", "unknown-id", true, true, "system", "azure-glow"),
        ("omarchy", "azure-glow", false, true, "theme", "azure-glow"),
        ("bogus", "azure-glow", false, true, "theme", "azure-glow"),
        ("theme", "azure-glow", true, false, "omarchy", "azure-glow"),
    ] {
        let mut p = Preferences {
            mode: mode.into(),
            theme: theme.into(),
            ..Preferences::default()
        };
        p.normalize_theme_selection(
            |id| id == "azure-glow",
            ThemeAvailability {
                omarchy,
                settings_file_exists: exists,
            },
        );
        assert_eq!((p.mode.as_str(), p.theme.as_str()), (exp_mode, exp_theme));
    }

    // Omarchy variant migration keeps Contrast, normalizes Lighter -> Darker, drops default.
    let mut p = Preferences {
        legacy_omarchy_variant: Some(OmarchyVariant::Contrast),
        ..Preferences::default()
    };
    let active = p.migrate_active_omarchy_theme(" tokyo-night ");
    assert_eq!(active, "tokyo-night");
    assert_eq!(p.omarchy_variant(Some(&active)), OmarchyVariant::Contrast);
    assert!(p.legacy_omarchy_variant.is_none());
    assert!(!p.set_omarchy_variant(&active, OmarchyVariant::Contrast));
    assert!(p.set_omarchy_variant(&active, OmarchyVariant::Darker));
    assert!(!p.omarchy_variants.contains_key(&active));

    let mut lighter = Preferences {
        legacy_omarchy_variant: Some(OmarchyVariant::Lighter),
        ..Preferences::default()
    };
    lighter.migrate_active_omarchy_theme("nord");
    assert_eq!(
        lighter.omarchy_variant(Some("nord")),
        OmarchyVariant::Darker
    );

    // Video backend, search limits, and adopt_defaults clamping.
    p.set_hardware_accelerated_video_previews(false);
    assert_eq!(p.hardware_accelerated_video_previews, Some(false));
    assert!(p.set_video_preview_backend(MediaPreviewBackend::VaApi));
    assert!(!p.set_video_preview_backend(MediaPreviewBackend::Software));
    assert_eq!(p.video_preview_backend, "vaapi");

    p.search_time_limit = 0;
    p.search_entry_limit = 50_000;
    assert_eq!(
        p.search_limits(),
        SearchLimits {
            time_budget: None,
            max_entries: Some(50_000)
        }
    );
    p.search_time_limit = 15;
    assert_eq!(p.search_limits().time_budget, Some(Duration::from_secs(15)));

    let mut other = p.clone();
    assert!(!p.adopt_defaults(other.clone()));
    other.sort_key = "size".into();
    other.icons_thumbnail_size = MAX_ICONS_THUMBNAIL_SIZE + 50;
    assert!(p.adopt_defaults(other));
    assert_eq!(
        (p.sort_key.as_str(), p.icons_thumbnail_size),
        ("size", MAX_ICONS_THUMBNAIL_SIZE)
    );
    let mut tiny = p.clone();
    tiny.icons_thumbnail_size = MIN_ICONS_THUMBNAIL_SIZE - 10;
    assert!(p.adopt_defaults(tiny));
    assert_eq!(p.icons_thumbnail_size, MIN_ICONS_THUMBNAIL_SIZE);

    for (list, columns, want) in [
        (Some(40), None, (Some(40), None)),
        (Some(40), Some(28), (Some(40), Some(28))),
        (Some(900), Some(1), (Some(64), Some(16))),
        (None, None, (None, None)),
    ] {
        let mut saved = p.clone();
        (saved.list_thumbnail_size, saved.columns_thumbnail_size) = (list, columns);
        assert!(p.adopt_defaults(saved.clone()));
        assert_eq!((p.list_thumbnail_size, p.columns_thumbnail_size), want);
        assert!(!p.adopt_defaults(saved));
    }
}

#[test]
fn corner_roundness_is_kept_for_one_omarchy_theme_until_it_is_reset() {
    let mut p = Preferences::default();
    let (set, other) = (CornerRoundness::new(40), CornerRoundness::new(0));
    for (roundness, changed) in [
        (Some(set), true),
        (Some(set), false),
        (Some(other), true),
        (None, true),
        (None, false),
    ] {
        assert_eq!(p.set_omarchy_corner_roundness("nord", roundness), changed);
        assert_eq!(p.omarchy_corner_roundness.get("nord").copied(), roundness);
    }
}
