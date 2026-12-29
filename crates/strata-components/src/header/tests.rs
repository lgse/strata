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

    rt.pointer_move(x, y);
    rt.frame(1.0 / 60.0);
    rt.frame(2.0);
    assert_eq!(rt.help_tooltip(), None);

    rt.pointer_down(x, y);
    assert_eq!(rt.take_titlebar_action(), None);
    rt.pointer_up(x, y);
    rt.frame(1.0 / 60.0);
    assert_eq!(rt.state.clicks, 1);

    rt.update(|_, tx| tx.focus("branch-pill", true));
    rt.frame(0.0);
    rt.key(KeyEvent {
        key: Key::Enter,
        mods: Mods::default(),
    });
    rt.frame(1.0 / 60.0);
    assert_eq!(rt.state.clicks, 2);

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

#[test]
fn a_floating_header_moves_the_window_by_its_margin_too() {
    let mut look = Look::fallback(false);
    look.slots.header.card.margin = Some([20.0, 20.0, 0.0, 20.0]);
    let mut rt = Runtime::new(
        look,
        |look: &Look, _: &mut Cx<Look>| Header::new("hdr", look).build(),
        (500.0, 120.0),
        Env::new(false, 1.0),
    );
    rt.frame(0.0);
    let mut elements = rt.elements().into_iter();
    let bar = elements.find(|e| e.key.as_deref() == Some("hdr"));
    let [x, y, w, h] = bar.expect("header").rect;
    assert_eq!((x, y, w), (20.0, 20.0, 460.0));
    for (place, x, y) in [
        ("bar", x + 50.0, y + h / 2.0),
        ("margin", x + 50.0, y - 6.0),
    ] {
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        rt.pointer_move(x + 16.0, y);
        let action = rt.take_titlebar_action();
        assert_eq!(action, Some(rune::TitlebarAction::Drag), "{place}");
        rt.pointer_up(x + 16.0, y);
        rt.frame(2.0);
    }
}
