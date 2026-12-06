// SPDX-License-Identifier: MIT

use std::path::Path;

use rune::{Key, Mods};
use strata_components::{
    columns::width as col_width,
    preview_drawer::{DrawerRules, SPLIT_KEY, columns_reserved_width},
    sidebar::Step,
};
use strata_core::model::Location;
use strata_desktop::settings::TextSize;

use super::RAIL_RELEASE_MARGIN;
use crate::{
    commands::{On, Outcome, run},
    host::offscreen::Offscreen,
    preview::viewer::Viewer,
    shell,
    test_support::{
        PATIENCE, fixture,
        view::{all, idle, text},
    },
};

macro_rules! layout_test {
    ($name:ident, |$h:ident| $body:block) => {
        #[test]
        fn $name() {
            crate::test_support::hosted("preview::layout::tests", stringify!($name), |mut $h| {
                $body
            });
        }
    };
}

fn settle(h: &mut Offscreen) {
    idle(h);
    for _ in 0..4 {
        h.runtime().frame(1.0 / 60.0);
    }
    idle(h);
}
fn ctrl_b(h: &mut Offscreen) {
    crate::preview::tests::press(
        h,
        Key::Command('b'),
        Mods {
            ctrl: true,
            ..Mods::default()
        },
    );
    settle(h);
}
fn press(h: &mut Offscreen, key: Key) {
    crate::preview::tests::key(h, key);
    settle(h);
}
fn resize(h: &mut Offscreen, size: (f32, f32)) {
    h.runtime().set_viewport(size, 1.0);
    settle(h);
}
fn assert_rail(h: &Offscreen, step: Step, auto: bool) {
    assert_eq!(
        (h.app().sidebar.step(), h.app().sidebar.is_auto_railed()),
        (step, auto)
    );
}
fn toggle_desc(h: &Offscreen) -> String {
    text(
        all(&h.tree(), &|n| n["key"] == "header-sidebar-toggle")[0],
        "description",
    )
}
fn select_entry(h: &mut Offscreen, path: &Path) {
    let loc = Location::local(path);
    h.runtime().update(move |a, tx| {
        (shell::shown_view(a).unwrap().rows.select_only)(a, (0, shell::id_of(a, &loc)), tx);
        tx.focus(shell::view_focus(a).unwrap().to_owned(), true);
    });
    settle(h);
}
fn open_view(h: &mut Offscreen, path: &Path, mode: &'static str, size: (f32, f32)) {
    h.app().open(Location::local(path));
    assert!(h.run_until(
        PATIENCE,
        |h| h.app().browser().column_entry_counts(0).is_some() && h.app().sidebar.is_started()
    ));
    h.runtime().update(move |a, tx| {
        shell::saved(a).change(|s| s.single_click_previews = false);
        if mode == "columns" {
            a.columns.refresh_mirror_preferences(shell::preferences(a));
        } else {
            shell::show_view(a, mode, tx);
        }
    });
    resize(h, size);
}
fn open_preview(h: &mut Offscreen, path: &Path) {
    select_entry(h, path);
    press(h, Key::Text(" ".into()));
    assert!(h.run_until(PATIENCE, |h| h.app().preview.drawer.is_open()
        && (!h.app().preview.viewer.is_empty()
            || matches!(h.app().preview.viewer, Viewer::Code(_)))));
    settle(h);
}
fn toggle_panel(h: &mut Offscreen) {
    h.runtime()
        .update(|a, tx| assert_eq!(run(a, "preview-panel", On::Focus, tx), Outcome::Ran));
    settle(h);
}
fn el_key(h: &mut Offscreen, k: &str) -> rune::ElementInfo {
    h.runtime()
        .elements()
        .into_iter()
        .find(|e| !e.exiting && e.key.as_deref() == Some(k))
        .unwrap()
}
fn col_bounds(h: &Offscreen, name: &str) -> [f32; 4] {
    let t = h.tree();
    let b = &all(&t, &|n| {
        n["description"] == "Columns view" && n["name"] == name
    })[0]["bounds"];
    #[expect(clippy::cast_possible_truncation, reason = "window points")]
    let at = |i: usize| b[i].as_f64().unwrap() as f32;
    [at(0), at(1), at(2), at(3)]
}
fn dblclick_col_edge(h: &mut Offscreen, col: &str) {
    let [x, y, w, hh] = col_bounds(h, col);
    let (ex, ey) = (x + w - 3.0, y + hh / 2.0);
    for _ in 0..2 {
        h.runtime().pointer_move(ex, ey);
        h.runtime().pointer_down(ex, ey);
        h.turn();
        h.runtime().pointer_up(ex, ey);
        h.turn();
    }
    settle(h);
}
fn assert_drawer_bounds(h: &mut Offscreen, vw: f32, min_w: f32) {
    let d = el_key(h, "preview-drawer");
    assert!(
        d.rect[2] >= min_w - 0.5
            && d.visible[2] >= min_w - 0.5
            && d.rect[0] + d.rect[2] <= vw + 0.5
    );
}

layout_test!(
    sidebar_auto_rail_ctrl_b_preview_override_and_release_margin,
    |h| {
        assert!(h.run_until(PATIENCE, |h| h.app().sidebar.is_started()));
        settle(&mut h);
        assert_rail(&h, Step::Full, false);

        // Narrow auto-rails; Ctrl+B cycles Hidden -> Full -> Rail (explicit Rail survives widen).
        resize(&mut h, (680.0, 600.0));
        assert_rail(&h, Step::Rail, true);
        assert_eq!(toggle_desc(&h), "Hide sidebar (Ctrl+B)");
        ctrl_b(&mut h);
        assert_eq!(
            (h.app().sidebar.step(), toggle_desc(&h).as_str()),
            (Step::Hidden, "Show sidebar (Ctrl+B)")
        );
        ctrl_b(&mut h);
        assert_eq!(
            (h.app().sidebar.step(), toggle_desc(&h).as_str()),
            (Step::Full, "Compact sidebar (Ctrl+B)")
        );
        resize(&mut h, (682.0, 600.0));
        assert_rail(&h, Step::Full, false);
        ctrl_b(&mut h);
        assert_rail(&h, Step::Rail, false);
        resize(&mut h, (1440.0, 900.0));
        assert_rail(&h, Step::Rail, false);
        ctrl_b(&mut h);
        ctrl_b(&mut h);

        // Narrow list preview auto-rails, Ctrl+B overrides, close/reopen restores & re-arms; 24px release hysteresis.
        let dir = fixture();
        open_view(&mut h, dir.path(), "list", (640.0, 480.0));
        open_preview(&mut h, &dir.path().join("todo.txt"));
        assert_rail(&h, Step::Rail, true);
        ctrl_b(&mut h);
        ctrl_b(&mut h);
        resize(&mut h, (642.0, 480.0));
        assert_rail(&h, Step::Full, false);
        press(&mut h, Key::Escape);
        press(&mut h, Key::Text(" ".into()));
        assert_rail(&h, Step::Rail, true);
        press(&mut h, Key::Escape);
        assert_rail(&h, Step::Full, false);

        resize(&mut h, (900.0, 480.0));
        open_preview(&mut h, &dir.path().join("todo.txt"));
        let r = &DrawerRules::STRATA;
        let full = h.app().sidebar.full_width();
        let (pt, nt) = (
            full + r.files_min + r.line + h.app().preview.drawer.demand(r),
            full + r.files_min,
        );
        resize(&mut h, (pt - 20.0, 480.0));
        resize(&mut h, (pt + 10.0, 480.0));
        assert_rail(&h, Step::Rail, true);
        resize(&mut h, (pt + RAIL_RELEASE_MARGIN + 4.0, 480.0));
        assert_rail(&h, Step::Full, false);
        resize(&mut h, (nt + 10.0, 480.0));
        assert_rail(&h, Step::Rail, true);
        press(&mut h, Key::Escape);
        assert_rail(&h, Step::Full, false);
        resize(&mut h, (nt - 20.0, 480.0));
        assert_rail(&h, Step::Rail, true);
        resize(&mut h, (nt + 10.0, 480.0));
        assert_rail(&h, Step::Full, false);
    }
);

layout_test!(
    columns_auto_rail_width_cap_and_autofit_keep_drawer_in_bounds,
    |h| {
        let dir = fixture();
        std::fs::write(
            dir.path()
                .join(format!("a_very_long_filename_{}_end.txt", "x".repeat(180))),
            "l\n",
        )
        .unwrap();
        std::fs::write(dir.path().join("Alpha.csv"), "a,b\n1,2\n").unwrap();
        std::fs::create_dir(dir.path().join("tall")).unwrap();
        std::fs::write(dir.path().join("tall/inner.txt"), "i\n").unwrap();
        let root = dir.path().file_name().unwrap().to_str().unwrap().to_owned();
        let r = &DrawerRules::STRATA;
        open_view(&mut h, dir.path(), "columns", (1200.0, 760.0));

        // 1. Tight split with large manual preview clamps autofit to standard column width.
        h.runtime()
            .update(|a, _| a.preview.drawer.set_manual_width(r, 500.0));
        resize(&mut h, (640.0, 600.0));
        let std_w = col_width::drawn(col_width::STANDARD, col_width::scale(&h.app().look));
        assert!(
            el_key(&mut h, SPLIT_KEY).rect[2]
                <= columns_reserved_width(r, std_w, h.app().preview.drawer.manual_width())
                    + shell::sidebar_held_back(h.app())
        );
        dblclick_col_edge(&mut h, &root);
        assert!((col_bounds(&h, &root)[2] - std_w).abs() <= 0.5);
        h.runtime()
            .update(|a, _| a.preview.drawer.set_manual_width(r, 0.0));

        // 2. Small text narrows focused column below files_min; wide column caps demand at files_min; autofit keeps drawer in bounds.
        resize(&mut h, (1200.0, 760.0));
        h.runtime().update(|a, tx| {
            shell::saved(a).change(|s| s.text_size = TextSize::new(10));
            shell::follow_look_tx(a, tx);
        });
        settle(&mut h);
        open_preview(&mut h, &dir.path().join("Alpha.csv"));
        let focused = crate::columns::view(h.app()).fit(h.app(), r).keep_focused;
        let base = h.app().sidebar.full_width() + r.line + h.app().preview.drawer.demand(r);
        assert!(focused > 0.0 && focused < r.files_min - 40.0);
        resize(&mut h, (base + (focused + r.files_min) * 0.5, 760.0));
        assert_rail(&h, Step::Full, false);
        resize(&mut h, (base + focused - 20.0, 760.0));
        assert_rail(&h, Step::Rail, true);

        h.runtime().update(|a, tx| {
            shell::saved(a).change(|s| s.text_size = TextSize::DEFAULT);
            shell::follow_look_tx(a, tx);
        });
        settle(&mut h);
        resize(&mut h, (1200.0, 760.0));
        dblclick_col_edge(&mut h, &root);
        assert!(col_bounds(&h, &root)[2] <= el_key(&mut h, "preview-files").rect[2] + 0.5);
        assert_drawer_bounds(&mut h, 1200.0, r.manual_min);
        resize(&mut h, (1000.0, 760.0));
        assert_drawer_bounds(&mut h, 1000.0, r.hide_below);

        resize(&mut h, (1440.0, 760.0));
        dblclick_col_edge(&mut h, &root);
        let cap =
            h.app().sidebar.full_width() + r.files_min + r.line + h.app().preview.drawer.demand(r);
        assert!(crate::columns::view(h.app()).fit(h.app(), r).keep_focused > r.files_min + 150.0);
        resize(&mut h, (cap + 30.0, 760.0));
        assert_rail(&h, Step::Full, false);
        press(&mut h, Key::Escape);

        // 3. Child column stays in strip; unreserved autofit widens & re-enabling narrows without clobbering saved width.
        resize(&mut h, (1200.0, 760.0));
        let tall = Location::local(dir.path().join("tall"));
        h.runtime().update(move |a, tx| {
            (shell::shown_view(a).unwrap().rows.activate)(a, (0, shell::id_of(a, &tall)), tx)
        });
        assert!(h.run_until(PATIENCE, |h| {
            h.app().browser().column_entry_counts(1).is_some()
        }));
        settle(&mut h);
        dblclick_col_edge(&mut h, &root);
        let (strip, tc) = (el_key(&mut h, "columns-strip").rect, col_bounds(&h, "tall"));
        assert!(tc[0] >= strip[0] - 0.5 && tc[0] + tc[2] <= strip[0] + strip[2] + 0.5);
        open_preview(&mut h, &dir.path().join("Alpha.csv"));
        assert_drawer_bounds(&mut h, 1200.0, r.manual_min);
        press(&mut h, Key::Escape);

        toggle_panel(&mut h);
        dblclick_col_edge(&mut h, &root);
        let (wide, saved) = (
            col_bounds(&h, &root)[2],
            shell::preferences(h.app()).browser_column_width,
        );
        assert!(wide > 850.0 && saved.is_some_and(|w| w > 850));
        select_entry(&mut h, &dir.path().join("tall"));
        toggle_panel(&mut h);
        let narrow = col_bounds(&h, &root)[2];
        assert!(
            narrow <= el_key(&mut h, "preview-files").rect[2] + 0.5
                && narrow < wide - 100.0
                && shell::preferences(h.app()).browser_column_width == saved
        );

        // 4. At extreme text_size=48 on 1200x760, the root column fits inside the strip so
        // its header Filter button stays clickable, without overwriting saved browser_column_width.
        h.runtime().update(|a, tx| {
            shell::saved(a).change(|s| s.text_size = TextSize::new(48));
            shell::follow_look_tx(a, tx);
        });
        settle(&mut h);
        let filter_btn = el_key(&mut h, "columns-filter-0");
        assert!(filter_btn.visible[2] > 0.0);
        let (fx, fy) = (
            filter_btn.visible[0] + filter_btn.visible[2] * 0.5,
            filter_btn.visible[1] + filter_btn.visible[3] * 0.5,
        );
        h.runtime().pointer_move(fx, fy);
        h.runtime().pointer_down(fx, fy);
        h.turn();
        h.runtime().pointer_up(fx, fy);
        settle(&mut h);
        assert!(crate::filter::is_open_in_column(h.app(), 0));
        assert_eq!(shell::preferences(h.app()).browser_column_width, saved);
    }
);

fn open_subdir(h: &mut Offscreen, depth: usize, path: &Path) {
    let loc = Location::local(path);
    h.runtime().update(move |a, tx| {
        (shell::shown_view(a).unwrap().rows.activate)(a, (depth, shell::id_of(a, &loc)), tx)
    });
    assert!(h.run_until(PATIENCE, |h| {
        h.app().browser().column_entry_counts(depth + 1).is_some()
    }));
    settle(h);
}

fn drag_preview_divider(h: &mut Offscreen, dx: f32) {
    let before = el_key(h, "preview-drawer").rect[2];
    let grip = el_key(h, "preview-grip").rect;
    let (x0, y) = (grip[0] + grip[2] * 0.5, grip[1] + grip[3] * 0.5);
    h.runtime().pointer_move(x0, y);
    h.runtime().pointer_down(x0, y);
    h.turn();
    for step in 1..=5 {
        let x = x0 + dx * (step as f32 / 5.0);
        h.runtime().pointer_move(x, y);
        h.runtime().frame(0.15);
    }
    h.runtime().pointer_up(x0 + dx, y);
    settle(h);
    let after = el_key(h, "preview-drawer").rect[2];
    if dx < 0.0 {
        assert!(
            after > before + 20.0,
            "dragging left by {dx} should widen preview ({before} -> {after})"
        );
    } else if dx > 0.0 {
        assert!(
            after < before - 20.0,
            "dragging right by {dx} should narrow preview ({before} -> {after})"
        );
    }
}

fn assert_column_in_strip(h: &mut Offscreen, name: &str, depth: usize) {
    let strip = el_key(h, "columns-strip").rect;
    let col = col_bounds(h, name);
    assert!(
        col[0] >= strip[0] - 0.5 && col[0] + col[2] <= strip[0] + strip[2] + 0.5,
        "{name} column {col:?} clipped outside strip {strip:?}"
    );
    let filter_btn = el_key(h, &format!("columns-filter-{depth}"));
    assert!(
        filter_btn.visible[2] > 0.0,
        "{name} header filter button hidden behind preview"
    );
    let reveal_name = format!("Reveal {name} column");
    assert!(
        all(&h.tree(), &|n| n["name"] == reveal_name).is_empty(),
        "focused column {name} should not mount a reveal overlay"
    );
}

layout_test!(preview_divider_resize_keeps_focused_column_visible, |h| {
    let dir = fixture();
    let gamma = dir.path().join("alpha/beta/gamma");
    std::fs::create_dir_all(&gamma).unwrap();
    let alpha_file = dir.path().join("alpha/inner.txt");
    let gamma_file = gamma.join("deep.txt");
    std::fs::write(&alpha_file, "alpha\n").unwrap();
    std::fs::write(&gamma_file, "gamma\n").unwrap();

    // 1. Two columns (root + alpha): widen 80, narrow 40, widen 140 keeps alpha fully visible.
    open_view(&mut h, dir.path(), "columns", (1200.0, 760.0));
    open_subdir(&mut h, 0, &dir.path().join("alpha"));
    let loc = Location::local(&alpha_file);
    h.runtime().update(move |a, tx| {
        (shell::shown_view(a).unwrap().rows.select_only)(a, (1, shell::id_of(a, &loc)), tx);
        tx.focus(shell::view_focus(a).unwrap().to_owned(), true);
    });
    settle(&mut h);
    press(&mut h, Key::Text(" ".into()));
    assert!(h.run_until(PATIENCE, |h| h.app().preview.drawer.is_open()
        && !h.app().preview.viewer.is_empty()));
    settle(&mut h);

    for dx in [-80.0, 40.0, -140.0] {
        drag_preview_divider(&mut h, dx);
        assert_column_in_strip(&mut h, "alpha", 1);
    }

    // Keyboard resize of the preview divider also keeps the focused column visible.
    let before_keys = el_key(&mut h, "preview-drawer").rect[2];
    h.runtime().update(|a, _| a.preview.drawer.focus_divider());
    settle(&mut h);
    for _ in 0..5 {
        press(&mut h, Key::Left);
    }
    let after_keys = el_key(&mut h, "preview-drawer").rect[2];
    assert!(
        after_keys > before_keys + 20.0,
        "keyboard Left on divider should widen preview ({before_keys} -> {after_keys})"
    );
    assert_column_in_strip(&mut h, "alpha", 1);
    press(&mut h, Key::Escape);

    // 2. Four columns (root -> alpha -> beta -> gamma): widen 80, narrow 40, widen 140 keeps gamma visible.
    h.runtime()
        .update(|a, _| a.preview.drawer.clear_manual_width());
    open_subdir(&mut h, 1, &dir.path().join("alpha/beta"));
    open_subdir(&mut h, 2, &gamma);
    let loc = Location::local(&gamma_file);
    h.runtime().update(move |a, tx| {
        (shell::shown_view(a).unwrap().rows.select_only)(a, (3, shell::id_of(a, &loc)), tx);
        tx.focus(shell::view_focus(a).unwrap().to_owned(), true);
    });
    settle(&mut h);
    press(&mut h, Key::Text(" ".into()));
    assert!(h.run_until(PATIENCE, |h| h.app().preview.drawer.is_open()
        && !h.app().preview.viewer.is_empty()));
    settle(&mut h);

    for dx in [-80.0, 40.0, -140.0] {
        drag_preview_divider(&mut h, dx);
        assert_column_in_strip(&mut h, "gamma", 3);
    }
});
