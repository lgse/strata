// SPDX-License-Identifier: MIT

use std::collections::BTreeSet;

use super::*;

fn has_brand_color(icon: &Icon) -> bool {
    ["fill=\"#", "stroke=\"#", "stop-color=\"#"]
        .iter()
        .any(|p| icon.body.contains(p))
}

fn halves(icon: &Icon, size: usize, y0: usize) -> (u64, u64) {
    let c = rune::text::icon_coverage(icon, size as u32);
    let (mut l, mut r) = (0u64, 0u64);
    for y in y0..size {
        for x in 0..size {
            if x < size / 2 {
                l += u64::from(c[y * size + x]);
            } else {
                r += u64::from(c[y * size + x]);
            }
        }
    }
    (l, r)
}

#[test]
fn catalogs_resolve_icons_and_separate_brand_colours() {
    let mut all_sets = vec![PLACEHOLDER, catppuccin::LATTE];
    all_sets.extend(catalogs());
    assert_eq!(
        IconName::ALL
            .iter()
            .map(|n| n.id())
            .collect::<BTreeSet<_>>()
            .len(),
        IconName::ALL.len()
    );
    for set in &all_sets {
        for &name in IconName::ALL {
            let icon = (set.icon)(name);
            assert!(
                !icon.body.is_empty() && icon.view > 0.0,
                "{}: {name:?}",
                set.name
            );
        }
        let mut seen = BTreeSet::new();
        for icon in set.all {
            assert!(seen.insert(icon.name) && std::ptr::eq((set.named)(icon.name).unwrap(), icon));
        }
        for bad in ["", "strata-ctp-no-such", "STRATA-FOLDER"] {
            assert!((set.named)(bad).is_none());
        }
    }
    let sets = [lucide::SET, catppuccin::MOCHA, catppuccin::LATTE];
    for set in sets {
        for &name in IconName::ALL {
            let icon = (set.icon)(name);
            assert!(
                std::ptr::eq((set.named)(icon.name).unwrap(), icon)
                    && std::ptr::eq((set.named)(name.id()).unwrap(), icon)
            );
        }
    }
    for ((t, m), l) in sets[0].all.iter().zip(sets[1].all).zip(sets[2].all) {
        assert_eq!((t.name, m.name), (l.name, l.name));
        if t.name.starts_with("strata-ctp-") {
            assert!(
                m.body != l.body
                    && has_brand_color(m)
                    && !m.body.contains("currentColor")
                    && has_brand_color(l)
            );
        } else {
            assert!(t.body == m.body && m.body == l.body);
        }
        assert_eq!(
            has_brand_color(t),
            ["strata-ctp-humans", "strata-ctp-poetry-lock"].contains(&t.name)
        );
    }
    assert_eq!(
        (
            catppuccin::for_background(true).name,
            catppuccin::for_background(false).name,
            catppuccin::SET.name
        ),
        (
            "catppuccin-mocha",
            "catppuccin-latte",
            catppuccin::MOCHA.name
        )
    );
}

#[test]
fn rendering_miterlimit_stroke_scale_and_monochrome_clip_path() {
    for icon in lucide::SET.all.iter().filter(|i| !has_brand_color(i)) {
        assert!(
            rune::text::icon_coverage(icon, 16).iter().any(|&c| c > 0),
            "{}",
            icon.name
        );
    }
    let cov = |body| {
        rune::text::icon_coverage(
            &Icon {
                name: "x",
                view: 24.0,
                body,
            },
            96,
        )
    };
    let bevel =
        cov(r#"<path d="M8 22L12 6L16 22" stroke="currentColor" stroke-width="2" fill="none"/>"#);
    let sharp = cov(
        r#"<path d="M8 22L12 6L16 22" stroke="currentColor" stroke-width="2" stroke-miterlimit="10" fill="none"/>"#,
    );
    let group = cov(
        r#"<g stroke="currentColor" stroke-width="2" stroke-miterlimit="10" fill="none"><path d="M8 22L12 6L16 22"/></g>"#,
    );
    assert!(bevel != sharp && sharp == group);

    for set in [lucide::SET, PLACEHOLDER] {
        let (rl, rr) = halves((set.icon)(IconName::CornerDownRight), 24, 18);
        let (ll, lr) = halves((set.icon)(IconName::Enter), 24, 18);
        assert!(rr > 0 && rl == 0 && ll > 0 && lr == 0);
    }

    let folder = (lucide::SET.icon)(IconName::Folder);
    let rust = (catppuccin::MOCHA.named)("strata-ctp-rust").unwrap();
    let large = (64.0_f32 / 256.0).powf(0.35);
    for (icon, px, ctx, want) in [
        (folder, 16.0, IconStrokeContext::Interface, 1.0),
        (folder, 256.0, IconStrokeContext::Interface, large),
        (folder, 64.0, IconStrokeContext::Grid, 0.5),
        (rust, 64.0, IconStrokeContext::Grid, 2.0 / 3.0),
        (folder, 256.0, IconStrokeContext::Grid, 0.5 * large),
        (rust, 256.0, IconStrokeContext::Grid, (2.0 / 3.0) * large),
    ] {
        assert!((stroke_scale(icon, px, ctx) - want).abs() < 1e-6);
    }
    let mass = |s| {
        rune::text::icon_coverage_scaled(folder, 128, s)
            .into_iter()
            .map(u64::from)
            .sum::<u64>()
    };
    let (m1, m64, m256) = (
        mass(1.0),
        mass(stroke_scale(folder, 64.0, IconStrokeContext::Grid)),
        mass(stroke_scale(folder, 256.0, IconStrokeContext::Grid)),
    );
    assert!(m256 < m64 && m64 < m1);

    let clipped = Icon {
        name: "clip",
        view: 16.0,
        body: r##"<defs><clipPath id="left"><rect x="0" y="0" width="8" height="16"/></clipPath></defs><rect x="0" y="0" width="16" height="16" fill="currentColor" clip-path="url(#left)"/>"##,
    };
    let (left, right) = halves(&clipped, 32, 0);
    assert!(left > 0 && right == 0);
}
