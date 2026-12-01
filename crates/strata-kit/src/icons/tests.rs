// SPDX-License-Identifier: MIT

use std::collections::BTreeSet;

use super::*;

fn sets() -> Vec<IconSet> {
    let mut sets = vec![PLACEHOLDER];
    sets.extend(catalogs());
    sets.push(catppuccin::LATTE);
    sets
}

#[test]
fn every_name_resolves_in_every_catalog() {
    for set in sets() {
        for &name in IconName::ALL {
            let icon = (set.icon)(name);
            assert!(
                !icon.body.is_empty() && icon.view > 0.0,
                "{}: {name:?} has an empty icon",
                set.name
            );
        }
    }
}

#[test]
fn every_icon_in_a_catalog_is_found_by_its_name() {
    for set in sets() {
        let mut names = BTreeSet::new();
        for icon in set.all {
            assert!(names.insert(icon.name), "{}: {} twice", set.name, icon.name);
            let found =
                (set.named)(icon.name).unwrap_or_else(|| panic!("{}: {}", set.name, icon.name));
            assert!(
                std::ptr::eq(found, icon),
                "{}: {} finds another icon",
                set.name,
                icon.name
            );
        }
        assert!((set.named)("no-such-icon").is_none(), "{}", set.name);
    }
}

#[test]
fn the_placeholder_draws_each_name_with_its_own_icon() {
    for &name in IconName::ALL {
        let icon = (PLACEHOLDER.icon)(name);
        assert_eq!(icon.name, name.id());
    }
    let ids: BTreeSet<_> = IconName::ALL.iter().map(|n| n.id()).collect();
    assert_eq!(ids.len(), IconName::ALL.len(), "ids are unique");
}

/// Strata's three catalogs: Theme colors and both Brand flavours.
fn k3_sets() -> [IconSet; 3] {
    [lucide::SET, catppuccin::MOCHA, catppuccin::LATTE]
}

fn is_catppuccin(icon: &Icon) -> bool {
    icon.name.starts_with("strata-ctp-")
}

fn names_its_colours(icon: &Icon) -> bool {
    ["fill=\"#", "stroke=\"#", "stop-color=\"#"]
        .iter()
        .any(|p| icon.body.contains(p))
}

const OWN_COLOURS_UNDER_THEME: [&str; 2] = ["strata-ctp-humans", "strata-ctp-poetry-lock"];

#[test]
fn a_semantic_icon_is_the_catalogs_own_icon_by_its_name() {
    for set in k3_sets() {
        for &name in IconName::ALL {
            let icon = (set.icon)(name);
            let found = (set.named)(icon.name).expect("in the catalog");
            assert!(std::ptr::eq(found, icon), "{}: {name:?}", set.name);
        }
    }
}

#[test]
fn a_semantic_id_finds_the_semantic_icon() {
    for set in k3_sets() {
        for &name in IconName::ALL {
            let found = (set.named)(name.id()).expect("an id resolves");
            assert!(
                std::ptr::eq(found, (set.icon)(name)),
                "{}: {}",
                set.name,
                name.id()
            );
        }
    }
}

#[test]
fn unknown_keys_find_nothing_so_components_fall_back() {
    for set in k3_sets() {
        for key in [
            "",
            "strata-ctp-no-such",
            "STRATA-FOLDER",
            "Folder",
            "kit-close",
        ] {
            assert!((set.named)(key).is_none(), "{}: {key:?}", set.name);
        }
    }
}

#[test]
fn file_icon_colours_leave_interface_and_lucide_icons_alone() {
    let [theme, mocha, latte] = k3_sets();
    for ((t, m), l) in theme.all.iter().zip(mocha.all).zip(latte.all) {
        assert_eq!(
            (t.name, m.name),
            (l.name, l.name),
            "the catalogs hold the same icons"
        );
        if !is_catppuccin(t) {
            assert!(t.body == m.body && m.body == l.body, "{}", t.name);
        }
    }
    for &name in IconName::ALL {
        let bodies = k3_sets().map(|set| (set.icon)(name).body);
        assert!(bodies.iter().all(|b| *b == bodies[0]), "{name:?}");
        assert!(
            !is_catppuccin((theme.icon)(name)),
            "{name:?} draws a Lucide icon"
        );
    }
}

#[test]
fn brand_icons_paint_their_own_colours_and_the_rest_take_the_tint() {
    for set in [catppuccin::MOCHA, catppuccin::LATTE] {
        for icon in set.all.iter().filter(|i| is_catppuccin(i)) {
            assert!(names_its_colours(icon), "{}: {}", set.name, icon.name);
            assert!(
                !icon.body.contains("currentColor"),
                "{}: {}",
                set.name,
                icon.name
            );
        }
    }
    for icon in lucide::SET.all {
        let own = OWN_COLOURS_UNDER_THEME.contains(&icon.name);
        assert_eq!(names_its_colours(icon), own, "{}", icon.name);
    }
}

#[test]
fn mocha_and_latte_differ_on_every_file_icon() {
    let pairs = catppuccin::MOCHA.all.iter().zip(catppuccin::LATTE.all);
    let file_icons: Vec<_> = pairs.filter(|(m, _)| is_catppuccin(m)).collect();
    assert!(!file_icons.is_empty());
    for (m, l) in file_icons {
        assert_ne!(m.body, l.body, "{}", m.name);
    }
}

#[test]
fn a_dark_background_gets_mocha_and_a_light_one_latte() {
    use crate::theme::bundled_theme;
    let flavour = |id: &str| {
        let theme = bundled_theme(id).expect("bundled");
        catppuccin::for_background(theme.dark_background()).name
    };
    assert_eq!(flavour("catppuccin-mocha"), "catppuccin-mocha");
    assert_eq!(flavour("catppuccin-latte"), "catppuccin-latte");
    assert_eq!(
        catppuccin::SET.name,
        catppuccin::MOCHA.name,
        "Mocha is the default"
    );
}

#[test]
fn every_single_colour_icon_paints() {
    for icon in lucide::SET.all.iter().filter(|i| !names_its_colours(i)) {
        let coverage = rune::text::icon_coverage(icon, 16);
        assert!(
            coverage.iter().any(|&c| c > 0),
            "{} draws nothing",
            icon.name
        );
    }
}

#[test]
fn single_colour_icons_honour_stroke_miterlimit_on_paths_and_groups() {
    let default_limit = Icon {
        name: "miter-default",
        view: 24.0,
        body: r#"<path d="M8 22L12 6L16 22" stroke="currentColor" stroke-width="2" fill="none"/>"#,
    };
    let path_limit = Icon {
        name: "miter-path",
        view: 24.0,
        body: r#"<path d="M8 22L12 6L16 22" stroke="currentColor" stroke-width="2" stroke-miterlimit="10" fill="none"/>"#,
    };
    let group_limit = Icon {
        name: "miter-group",
        view: 24.0,
        body: r#"<g stroke="currentColor" stroke-width="2" stroke-miterlimit="10" fill="none"><path d="M8 22L12 6L16 22"/></g>"#,
    };
    let bevelled = rune::text::icon_coverage(&default_limit, 96);
    let pointed = rune::text::icon_coverage(&path_limit, 96);
    let inherited = rune::text::icon_coverage(&group_limit, 96);
    assert_ne!(
        bevelled, pointed,
        "stroke-miterlimit=10 keeps the sharp miter point"
    );
    assert_eq!(
        pointed, inherited,
        "group stroke-miterlimit inherits to child paths"
    );
}

#[test]
fn about_page_icons_resolve_and_strata_logo_takes_theme_tint() {
    let expected = [
        (IconName::Globe, "strata-globe"),
        (IconName::Code, "strata-code-xml"),
        (IconName::Bug, "strata-bug"),
        (IconName::Scale, "strata-scale"),
        (IconName::Open, "strata-external-link"),
        (IconName::StrataLogo, "strata-logo"),
    ];
    for (name, asset) in expected {
        let icon = (lucide::SET.icon)(name);
        assert_eq!(icon.name, asset);
        assert!(
            icon.body.contains("currentColor") && !names_its_colours(icon),
            "{asset} must tint via currentColor"
        );
    }
}

#[test]
fn integration_category_icons_resolve_and_take_theme_tint() {
    let expected = [
        (IconName::Cloud, "strata-cloud"),
        (IconName::Smartphone, "strata-smartphone"),
        (IconName::GitBranch, "strata-git-branch"),
        (IconName::Blocks, "strata-blocks"),
    ];
    for (name, asset) in expected {
        let icon = (lucide::SET.icon)(name);
        assert_eq!(icon.name, asset);
        assert!(
            icon.body.contains("currentColor") && !names_its_colours(icon),
            "{asset} must tint via currentColor"
        );
    }
}

#[test]
fn custom_action_semantic_icons_resolve_and_take_theme_tint() {
    let expected = [
        (IconName::Key, "strata-key"),
        (IconName::Printer, "strata-printer"),
        (IconName::Monitor, "strata-monitor"),
    ];
    for (name, asset) in expected {
        let icon = (lucide::SET.icon)(name);
        assert_eq!(icon.name, asset);
        assert!(
            icon.body.contains("currentColor") && !names_its_colours(icon),
            "{asset} must tint via currentColor"
        );
    }
}

#[test]
fn settings_navigation_icons_resolve_distinctly_and_take_theme_tint() {
    let expected = [
        (IconName::Sliders, "strata-sliders-horizontal"),
        (IconName::Palette, "strata-palette"),
        (IconName::Play, "strata-play"),
        (IconName::Keyboard, "strata-keyboard"),
        (IconName::Blocks, "strata-blocks"),
        (IconName::Downloads, "strata-download"),
        (IconName::Stethoscope, "strata-stethoscope"),
        (IconName::Info, "strata-info"),
    ];
    let mut seen_names = BTreeSet::new();
    let mut seen_bodies = BTreeSet::new();
    for (name, asset) in expected {
        let icon = (lucide::SET.icon)(name);
        assert_eq!(icon.name, asset);
        assert!(
            seen_names.insert(icon.name),
            "settings nav icon {asset} must be unique"
        );
        assert!(
            seen_bodies.insert(icon.body),
            "settings nav icon {asset} must have a distinct SVG body"
        );
        assert!(
            icon.body.contains("currentColor") && !names_its_colours(icon),
            "{asset} must tint via currentColor"
        );
    }
}

fn lower_band_mass(icon: &Icon) -> (u32, u32) {
    const PX: u32 = 24;
    let size = PX as usize;
    let half = size / 2;
    let cov = rune::text::icon_coverage(icon, PX);
    let mut left_mass = 0u32;
    let mut right_mass = 0u32;
    for y in (size * 3) / 4..size {
        for x in 0..size {
            let v = u32::from(cov[y * size + x]);
            if x < half {
                left_mass += v;
            } else {
                right_mass += v;
            }
        }
    }
    (left_mass, right_mass)
}

#[test]
fn corner_down_right_resolves_and_points_opposite_enter() {
    let right = (lucide::SET.icon)(IconName::CornerDownRight);
    let left = (lucide::SET.icon)(IconName::Enter);
    assert_eq!(right.name, "strata-corner-down-right");
    assert_eq!(left.name, "strata-corner-down-left");
    assert!(
        right.body.contains("currentColor") && !names_its_colours(right),
        "strata-corner-down-right must tint via currentColor"
    );

    // Below the horizontal stem, only the lower leg of the arrowhead paints:
    // CornerDownRight sits in the right half, Enter in the left half.
    for set in [lucide::SET, PLACEHOLDER] {
        let (r_left, r_right) = lower_band_mass((set.icon)(IconName::CornerDownRight));
        assert!(
            r_right > 0 && r_left == 0,
            "{}: CornerDownRight arrowhead should paint on the right (left={r_left}, right={r_right})",
            set.name
        );

        let (l_left, l_right) = lower_band_mass((set.icon)(IconName::Enter));
        assert!(
            l_left > 0 && l_right == 0,
            "{}: Enter arrowhead should paint on the left (left={l_left}, right={l_right})",
            set.name
        );
    }
}

#[test]
fn stroke_scale_compensates_grid_and_large_icons_and_monochrome_clip_path_clips() {
    let folder = (lucide::SET.icon)(IconName::Folder);
    let rust = (catppuccin::MOCHA.named)("strata-ctp-rust").expect("catppuccin rust");

    // Interface stays 1.0 up to 64 pt and thins by (64 / size)^0.35 above 64 pt.
    assert_eq!(
        stroke_scale(folder, 16.0, IconStrokeContext::Interface),
        1.0
    );
    assert_eq!(
        stroke_scale(folder, 64.0, IconStrokeContext::Interface),
        1.0
    );
    assert_eq!(stroke_scale(rust, 64.0, IconStrokeContext::Interface), 1.0);
    let large_256 = (64.0_f32 / 256.0).powf(0.35);
    assert!((stroke_scale(folder, 256.0, IconStrokeContext::Interface) - large_256).abs() < 1e-6);

    // Grid halves Lucide and equalizes Catppuccin by 4/3 (2/3 overall), thinning above 64 pt.
    assert_eq!(stroke_scale(folder, 64.0, IconStrokeContext::Grid), 0.5);
    assert!((stroke_scale(rust, 64.0, IconStrokeContext::Grid) - (2.0 / 3.0)).abs() < 1e-6);
    assert!((stroke_scale(folder, 256.0, IconStrokeContext::Grid) - 0.5 * large_256).abs() < 1e-6);
    assert!(
        (stroke_scale(rust, 256.0, IconStrokeContext::Grid) - (2.0 / 3.0) * large_256).abs() < 1e-6
    );

    // Scaled monochrome rasterization measurably thins strokes relative to 1.0x.
    let mass = |scale: f32| -> u64 {
        rune::text::icon_coverage_scaled(folder, 128, scale)
            .into_iter()
            .map(u64::from)
            .sum()
    };
    let unscaled = mass(1.0);
    let grid_64 = mass(stroke_scale(folder, 64.0, IconStrokeContext::Grid));
    let grid_256 = mass(stroke_scale(folder, 256.0, IconStrokeContext::Grid));
    assert!(
        grid_256 < grid_64 && grid_64 < unscaled,
        "expected grid_256 ({grid_256}) < grid_64 ({grid_64}) < unscaled ({unscaled})"
    );

    // Monochrome clip-path actually masks pixels outside the clip region (anomalyco/rune#2859).
    let clipped = Icon {
        name: "clip-test",
        view: 16.0,
        body: r##"<defs><clipPath id="left"><rect x="0" y="0" width="8" height="16"/></clipPath></defs><rect x="0" y="0" width="16" height="16" fill="currentColor" clip-path="url(#left)"/>"##,
    };
    let cov = rune::text::icon_coverage(&clipped, 32);
    let mut left_sum = 0u64;
    let mut right_sum = 0u64;
    for y in 0..32usize {
        for x in 0..32usize {
            let v = u64::from(cov[y * 32 + x]);
            if x < 16 {
                left_sum += v;
            } else {
                right_sum += v;
            }
        }
    }
    assert!(
        left_sum > 0 && right_sum == 0,
        "left={left_sum}, right={right_sum}"
    );
}
