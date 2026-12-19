// SPDX-License-Identifier: MIT

use rune::rune_json::Value;
use rune::{Env, Runtime};
use strata_components::columns::keys::SUBTLE_BADGE;
use strata_components::list_table::{ColumnId, SortDir};
use strata_components::thumbnails::BADGE;
use strata_gallery::scenes::annotations::{self, Mode, data};
use strata_gallery::{Gallery, scenes};
use strata_plugin_ir::ItemBadgeStyle;

const DT: f64 = 1.0 / 60.0;

fn run_scene(setup: fn(&mut Gallery)) -> Runtime<Gallery> {
    let mut g = Gallery::default();
    setup(&mut g);
    let mut rt = strata_gallery::runtime(g, Env::new(rt_dark_of(setup), 1.0));
    rt.frame(0.0);
    for _ in 0..8 {
        rt.frame(DT);
    }
    rt
}

fn rt_dark_of(setup: fn(&mut Gallery)) -> bool {
    let mut g = Gallery::default();
    setup(&mut g);
    g.dark
}

fn find_a11y<'a>(tree: &'a Value, key: &str) -> Option<&'a Value> {
    if tree["key"] == key {
        return Some(tree);
    }
    tree["children"]
        .as_array()?
        .iter()
        .find_map(|child| find_a11y(child, key))
}

fn has_element_key(rt: &Runtime<Gallery>, key: &str) -> bool {
    rt.elements()
        .into_iter()
        .any(|el| !el.exiting && el.key.as_deref() == Some(key))
}

fn click_key(rt: &mut Runtime<Gallery>, key: &str) {
    let info = rt
        .elements()
        .into_iter()
        .find(|el| !el.exiting && el.key.as_deref() == Some(key))
        .unwrap_or_else(|| panic!("expected element key {key}"));
    let cx = info.rect[0] + info.rect[2] * 0.5;
    let cy = info.rect[1] + info.rect[3] * 0.5;
    rt.pointer_down(cx, cy);
    rt.pointer_up(cx, cy);
    for _ in 0..4 {
        rt.frame(DT);
    }
}

#[test]
fn all_annotation_scenes_render_offscreen() {
    let page = scenes::find("annotations").expect("annotations page registered");
    assert!(!page.scenes.is_empty());

    for (name, setup) in annotations::SCENES.iter().chain(annotations::REVIEW.iter()) {
        let rt = run_scene(*setup);
        assert_eq!(rt.state.page, Some("annotations"), "scene {name}");
        assert!(
            has_element_key(&rt, "annotations-page"),
            "scene {name} missing root"
        );
        assert!(
            has_element_key(&rt, "ann-pill-branch"),
            "scene {name} missing header branch pill"
        );
        assert!(
            has_element_key(&rt, "ann-footer-sort"),
            "scene {name} missing footer sort indicator"
        );
    }
}

#[test]
fn matrix_renders_all_eight_states_dot_palette_pills_and_live_previews() {
    let mut rt = run_scene(annotations::SCENES[0].1);

    for spec in data::MATRIX_STATES {
        let key = format!("ann-state-{}", spec.key);
        assert!(has_element_key(&rt, &key), "missing chip state card {key}");
    }
    for (tone_key, _, _) in data::DOT_PALETTE {
        let key = format!("ann-dot-{tone_key}");
        assert!(has_element_key(&rt, &key), "missing dot palette tone {key}");
    }

    // Live ListTable badges and ColumnsView subtle clean-repo badge both render in Matrix mode.
    assert!(
        has_element_key(&rt, BADGE),
        "expected corner chip badges in ListTable preview"
    );
    assert!(
        has_element_key(&rt, SUBTLE_BADGE),
        "expected SubtleBadge in ColumnsView preview"
    );

    // Header pill and Footer sort indicator accessible labels.
    let tree = rt.accessibility_json();
    let branch_pill = find_a11y(&tree, "ann-pill-branch").expect("branch pill in a11y tree");
    assert_eq!(branch_pill["name"], "Git branch strata-next");

    let footer_sort = find_a11y(&tree, "ann-footer-sort").expect("footer sort in a11y tree");
    assert_eq!(footer_sort["name"], "Sorted by Git status");

    // Clicking the interactive header branch pill updates status text.
    click_key(&mut rt, "ann-pill-branch");
    assert_eq!(rt.state.annotations.status, "Copied: strata-next");
}

#[test]
fn toggles_dot_style_views_sorting_and_themes_live() {
    let mut rt = run_scene(annotations::SCENES[0].1);
    assert_eq!(rt.state.annotations.chip_style, ItemBadgeStyle::Icon);

    // Toggle to Dots style via toolbar button.
    click_key(&mut rt, "ann-toggle-style");
    assert_eq!(rt.state.annotations.chip_style, ItemBadgeStyle::Dot);
    assert!(has_element_key(&rt, BADGE));
    assert!(has_element_key(&rt, SUBTLE_BADGE));

    // Switch across Icons, Columns, and List modes and verify badges render cleanly.
    click_key(&mut rt, "ann-mode-icons");
    assert_eq!(rt.state.annotations.mode, Mode::Icons);
    assert!(has_element_key(&rt, BADGE));

    click_key(&mut rt, "ann-mode-columns");
    assert_eq!(rt.state.annotations.mode, Mode::Columns);
    assert!(has_element_key(&rt, SUBTLE_BADGE));

    click_key(&mut rt, "ann-mode-list");
    assert_eq!(rt.state.annotations.mode, Mode::List);
    assert!(has_element_key(&rt, BADGE));

    // Sort by Name updates Footer::sort_indicator.
    rt.update(|g, tx| {
        g.annotations
            .heard_sort(&ColumnId::new("name"), SortDir::Ascending, tx);
    });
    for _ in 0..4 {
        rt.frame(DT);
    }
    let tree = rt.accessibility_json();
    let footer_sort = find_a11y(&tree, "ann-footer-sort").expect("footer sort after resort");
    assert_eq!(footer_sort["name"], "Sorted by Name");

    // Cycle through themes live without panic and verify dark mode flips.
    let initial_dark = rt.state.dark;
    click_key(&mut rt, "ann-cycle-theme");
    assert_ne!(rt.state.dark, initial_dark);
    assert!(has_element_key(&rt, "annotations-page"));
}
