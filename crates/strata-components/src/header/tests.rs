// SPDX-License-Identifier: MIT

use rune::{
    Cx, DecorationMode, El, Env, Key, KeyEvent, Mods, ResizeEdge, Runtime, TiledEdges, Tx,
    WindowManagerState, el,
};
use strata_kit::look::Look;

use super::{Header, HeaderLabels, Shown, WindowAction, WindowButtons, WindowChrome, resize_bands};

#[test]
fn chrome_buttons_frame_resize_bands_and_header_return() {
    let fresh = Shown::new(WindowButtons::default(), &WindowChrome::default());
    assert_eq!(
        (fresh.minimize, fresh.maximize, fresh.close),
        (false, false, true)
    );

    for (can_min, can_max, want) in [
        (None, None, (true, true)),
        (Some(false), Some(false), (false, false)),
        (Some(false), None, (false, true)),
    ] {
        let ch = WindowChrome {
            can_minimize: can_min,
            can_maximize: can_max,
            ..WindowChrome::default()
        };
        let s = Shown::new(WindowButtons::ALL, &ch);
        assert_eq!((s.minimize, s.maximize, s.close), (want.0, want.1, true));
    }

    for (max, fs, mode, tiled, want) in [
        (
            Some(false),
            Some(false),
            DecorationMode::Client,
            Some(TiledEdges::NONE),
            true,
        ),
        (Some(true), Some(false), DecorationMode::Client, None, false),
        (Some(false), Some(true), DecorationMode::Client, None, false),
        (
            Some(false),
            Some(false),
            DecorationMode::Server,
            None,
            false,
        ),
        (
            Some(false),
            Some(false),
            DecorationMode::Client,
            Some(TiledEdges::new(true, false, true, true)),
            false,
        ),
        (None, None, DecorationMode::Unknown, None, true),
    ] {
        let ch = WindowChrome {
            maximized: max,
            fullscreen: fs,
            decoration_mode: mode,
            tiled_edges: tiled,
            ..WindowChrome::default()
        };
        assert_eq!(ch.framed(), want);
    }

    // Resize bands trigger native resize and omit tiled/server/maximized/fullscreen/non-borderless edges.
    struct BandHost {
        borderless: bool,
    }
    fn band_view(h: &BandHost, cx: &mut Cx<BandHost>) -> El {
        resize_bands(
            el().w_full().h_full(),
            h.borderless,
            &WindowChrome::from_cx(cx, true),
        )
    }
    let mut rt = Runtime::new(
        BandHost { borderless: true },
        band_view,
        (400.0, 300.0),
        Env::new(false, 1.0),
    );
    let bands = |rt: &Runtime<BandHost>| -> Vec<String> {
        let mut ks: Vec<_> = rt
            .elements()
            .into_iter()
            .filter(|e| !e.exiting)
            .filter_map(|e| e.key)
            .filter(|k| k.starts_with("window-resize-") && k != "window-resize-frame")
            .collect();
        ks.sort();
        ks
    };
    rt.frame(0.0);
    assert_eq!(bands(&rt).len(), 8);
    rt.pointer_move(398.0, 298.0);
    rt.pointer_down(398.0, 298.0);
    assert_eq!(rt.take_resize_action(), Some(ResizeEdge::SouthEast));
    rt.pointer_up(398.0, 298.0);

    rt.set_window_manager_state(
        WindowManagerState::default()
            .with_decoration_mode(DecorationMode::Client)
            .with_tiled_edges(Some(TiledEdges::new(true, false, true, true))),
    );
    rt.frame(0.0);
    assert_eq!(bands(&rt), ["window-resize-e"]);

    rt.set_window_manager_state(
        WindowManagerState::default().with_decoration_mode(DecorationMode::Server),
    );
    rt.frame(0.0);
    assert!(bands(&rt).is_empty());

    rt.set_window_manager_state(
        WindowManagerState::default().with_decoration_mode(DecorationMode::Client),
    );
    rt.set_maximized(true);
    rt.frame(0.0);
    assert!(bands(&rt).is_empty());
    rt.set_maximized(false);
    rt.set_full_screen(true);
    rt.frame(0.0);
    assert!(bands(&rt).is_empty());
    rt.set_full_screen(false);
    rt.update(|h, _| h.borderless = false);
    rt.frame(0.0);
    assert!(bands(&rt).is_empty());

    // Header replaces duplicate window_buttons and activates each button on Return.
    struct BarHost {
        look: Look,
        actions: Vec<WindowAction>,
        replace_only: bool,
    }
    fn bar_view(h: &BarHost, _: &mut Cx<BarHost>) -> El {
        let labels = HeaderLabels::default();
        let route = |host: &mut BarHost, action, _: &mut Tx| host.actions.push(action);
        let b = Header::new("h", &h.look).window_buttons(
            WindowButtons::ALL,
            &WindowChrome::default(),
            &labels,
            route,
        );
        if h.replace_only {
            b.window_buttons(
                WindowButtons::default(),
                &WindowChrome::default(),
                &labels,
                route,
            )
            .build()
        } else {
            b.build()
        }
    }
    let mut rt = Runtime::new(
        BarHost {
            look: Look::fallback(false),
            actions: Vec::new(),
            replace_only: true,
        },
        bar_view,
        (800.0, 100.0),
        Env::new(false, 1.0),
    );
    rt.frame(0.0);
    let count = |rt: &Runtime<BarHost>, k: &str| {
        rt.elements()
            .iter()
            .filter(|e| !e.exiting && e.key.as_deref() == Some(k))
            .count()
    };
    assert_eq!(
        (
            count(&rt, "h-minimize"),
            count(&rt, "h-maximize"),
            count(&rt, "h-close")
        ),
        (0, 0, 1)
    );
    rt.update(|h, _| h.replace_only = false);
    rt.frame(0.0);
    for (k, want) in [
        ("h-minimize", WindowAction::Minimize),
        ("h-maximize", WindowAction::ToggleMaximize),
        ("h-close", WindowAction::Close),
    ] {
        rt.state.actions.clear();
        rt.update(move |_, tx| tx.focus(k, true));
        rt.frame(0.0);
        rt.key(KeyEvent {
            key: Key::Enter,
            mods: Mods::default(),
        });
        rt.frame(1.0 / 60.0);
        assert_eq!(rt.state.actions, [want]);
    }
}

struct AlignmentHost {
    look: Look,
    trail: crate::location_bar::Trail,
    loc: crate::location_bar::LocationBarState,
    window_buttons: WindowButtons,
}

fn alignment_view(h: &AlignmentHost, cx: &mut Cx<AlignmentHost>) -> El {
    use crate::location_bar::LocationBar;
    use strata_kit::icons::IconName;

    let mut layer = Vec::new();
    let loc = LocationBar::new(
        "location",
        &h.look,
        &h.trail,
        &h.loc,
        |h: &mut AlignmentHost| &mut h.loc,
        |_, _, _| {},
    )
    .build(cx, &mut layer);
    let toggle = super::action(&h.look, IconName::Sidebar, "Compact sidebar")
        .build(&h.look.accent_icon_kit())
        .key("header-sidebar-toggle");
    let settings = super::action(&h.look, IconName::Settings, "Settings")
        .build(&h.look.accent_icon_kit())
        .key("header-settings");
    let bar = Header::new("header", &h.look)
        .leading(toggle)
        .center(loc)
        .action(settings)
        .window_buttons(
            h.window_buttons,
            &WindowChrome::default(),
            &HeaderLabels::default(),
            |_: &mut AlignmentHost, _, _| {},
        )
        .build();
    rune_kit::root(rune::col().w_full().h_full().child(bar), layer)
}

fn mount_alignment(
    frame_density: u8,
    text_size: u16,
    scale: f32,
    window_buttons: WindowButtons,
) -> Runtime<AlignmentHost> {
    use crate::location_bar::{Crumb, LocationBarState, Trail};
    use strata_kit::fonts::{FAMILIES, FONTS};
    use strata_kit::look::LookParams;

    fn unused() -> AlignmentHost {
        unreachable!()
    }
    let look = Look::fallback(false).with_params(&LookParams {
        frame_density,
        text_size,
        ..LookParams::default()
    });
    let host = AlignmentHost {
        look,
        trail: Trail::new(
            vec![Crumb::new("0", "~"), Crumb::new("1", "my-vault")],
            "~/my-vault",
        ),
        loc: LocationBarState::new(),
        window_buttons,
    };
    let mut rt = rune::App::new(rune::AppSpec {
        fonts: FONTS,
        families: FAMILIES,
        ..rune::AppSpec::new("HeaderAlignment", (800.0, 100.0), unused, alignment_view)
    })
    .init(move || host)
    .headless_runtime((800.0, 100.0), Env::new(false, scale));
    rt.frame(0.0);
    rt
}

#[test]
fn breadcrumb_alignment_matches_edit_entry_and_trailing_button_balances_edge_insets() {
    let glyph_y_bands = |rt: &Runtime<AlignmentHost>, scale: f32| -> Vec<(f32, f32)> {
        // Skip the leading sidebar toggle icon (x < 30 pt) and collect the trail/entry glyphs.
        rt.instances
            .iter()
            .filter(|i| {
                i.params[1] == 2.0 && i.rect[0] >= 30.0 * scale && i.rect[0] < 260.0 * scale
            })
            .map(|i| (i.rect[1], i.rect[1] + i.rect[3]))
            .collect()
    };

    let tiled = WindowButtons {
        minimize: false,
        maximize: false,
        close: false,
    };

    for (frame_density, text_size, scale, buttons, rightmost_key) in [
        (0, 13, 1.0, WindowButtons::default(), "header-close"),
        (0, 13, 1.25, WindowButtons::default(), "header-close"),
        (4, 13, 1.0, WindowButtons::default(), "header-close"),
        (4, 13, 1.0, tiled, "header-settings"),
        (0, 12, 1.0, tiled, "header-settings"),
        (0, 16, 1.0, WindowButtons::default(), "header-close"),
    ] {
        let mut rt = mount_alignment(frame_density, text_size, scale, buttons);
        let rightmost = rt
            .elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some(rightmost_key))
            .expect(rightmost_key);
        let top_inset = rightmost.rect[1];
        let right_inset = 800.0 - (rightmost.rect[0] + rightmost.rect[2]);
        assert!(
            (top_inset - right_inset).abs() <= 0.01,
            "density={frame_density} sz={text_size} scale={scale} {rightmost_key}: top={top_inset} right={right_inset}"
        );

        let crumb_y = glyph_y_bands(&rt, scale);
        assert_eq!(crumb_y.len(), 10, "expected 10 glyphs for `~ / my-vault`");

        rt.update(|h, _| {
            let _ = h.loc.begin_edit("~/my-vault");
        });
        rt.frame(0.0);
        let edit_y = glyph_y_bands(&rt, scale);
        // The separator is drawn 1.15 em and the current crumb bold, so compare baselines
        // and skip the separator.
        let baselines = |bands: &[(f32, f32)]| -> Vec<f32> {
            bands
                .iter()
                .enumerate()
                .filter(|(i, _)| *i != 1)
                .map(|(_, b)| b.1)
                .collect()
        };
        assert_eq!(
            baselines(&crumb_y),
            baselines(&edit_y),
            "breadcrumb and edit glyphs must share a baseline (density={frame_density} sz={text_size} scale={scale})"
        );
    }
}

#[test]
fn header_pill_press_consumes_window_drag_activates_on_return_and_only_tips_when_truncated() {
    use strata_kit::icons::IconName;

    struct PillHost {
        look: Look,
        label: String,
        clicks: usize,
    }
    let host = PillHost {
        look: Look::fallback(false),
        label: "strata-next".into(),
        clicks: 0,
    };
    let mut rt = Runtime::new(
        host,
        |h: &PillHost, _: &mut Cx<PillHost>| {
            let pill = super::header_pill(&h.look, "branch-pill", h.label.clone())
                .icon(Some(h.look.icon(IconName::GitBranch)))
                .build_interactive(|h: &mut PillHost, _| h.clicks += 1);
            Header::new("hdr", &h.look).center(pill).build()
        },
        (500.0, 80.0),
        Env::new(false, 1.0),
    );
    rt.frame(0.0);

    let pill = rt
        .elements()
        .into_iter()
        .find(|e| !e.exiting && e.key.as_deref() == Some("branch-pill"))
        .expect("branch-pill");
    let (x, y) = (
        pill.rect[0] + pill.rect[2] * 0.5,
        pill.rect[1] + pill.rect[3] * 0.5,
    );

    // Hovering an untruncated pill produces NO always-on tooltip.
    rt.pointer_move(x, y);
    rt.frame(1.0 / 60.0);
    rt.frame(2.0);
    assert_eq!(rt.help_tooltip(), None);

    // Primary click invokes on_press and does NOT initiate a window drag.
    rt.pointer_down(x, y);
    assert_eq!(rt.take_titlebar_action(), None);
    rt.pointer_up(x, y);
    rt.frame(1.0 / 60.0);
    assert_eq!(rt.state.clicks, 1);

    // Keyboard Return activates the focused pill.
    rt.update(|_, tx| tx.focus("branch-pill", true));
    rt.frame(0.0);
    rt.key(KeyEvent {
        key: Key::Enter,
        mods: Mods::default(),
    });
    rt.frame(1.0 / 60.0);
    assert_eq!(rt.state.clicks, 2);

    // Long label truncates at max_w(180.0) and shows full text on hover.
    let long_branch =
        "feat/very-long-git-branch-name-that-exceeds-the-header-pill-max-width".to_owned();
    rt.update({
        let long_branch = long_branch.clone();
        move |h, _| h.label = long_branch
    });
    rt.frame(1.0 / 60.0);
    let pill = rt
        .elements()
        .into_iter()
        .find(|e| !e.exiting && e.key.as_deref() == Some("branch-pill"))
        .expect("branch-pill");
    rt.pointer_move(
        pill.rect[0] + pill.rect[2] * 0.5,
        pill.rect[1] + pill.rect[3] * 0.5,
    );
    rt.frame(1.0 / 60.0);
    rt.frame(2.0);
    assert_eq!(
        rt.help_tooltip().map(|(t, _)| t),
        Some(long_branch.as_str())
    );
}
