// SPDX-License-Identifier: MIT

use rune::Key;
use strata_components::media_player::{MediaKeys, MediaState};
use strata_core::model::Location;
use strata_desktop::{
    keys::{Binding, Key as Dk, Map, Modifiers, bindings},
    settings::KeymapOverrides,
};
use strata_fs::services::PreviewContent;

use super::{media_state as state, wait_media as shows, *};
use crate::{
    commands::{On, run},
    host::offscreen::Offscreen,
    preview::{
        media::{MEDIA_KEY, START_DECODER},
        session,
    },
    shell,
    startup::{self, UiThread},
    test_support::in_own_process,
};

fn open_pair(h: &mut Offscreen, mode: &'static str, tenxer: bool) -> (Recorded, tempfile::TempDir) {
    START_DECODER.set(Some(video_10s));
    h.runtime().update(move |a, _| {
        shell::saved(a).change(|s| {
            s.tenxer_mode = tenxer;
            s.single_click_previews = false;
            s.show_thumbnails = false;
        });
        let _ = a.window.thumbnails_mut().set_enabled(false);
        shell::live_keys(a).follow(shell::preferences(a));
    });
    while h.turn() {}
    let p = Recorded::default();
    install(h, &p);
    let dir = listed_with(
        h,
        &[
            ("alpha.mp4", MP4),
            ("beta.mp4", MP4),
            ("notes.txt", "plain\n"),
        ],
    );
    set_probed(h, &["alpha.mp4", "beta.mp4"], &[]);
    switch_view(h, mode);
    disable_auto_preview(h);
    select(h, &Location::local(dir.path().join("alpha.mp4")));
    focus_view(h);
    if tenxer {
        ch(h, "i");
    } else {
        space(h);
    }
    p.wait_for(h, 0);
    p.answer_as(
        0,
        "video/mp4",
        sandboxed(dir.path().join("alpha.mp4"), false),
    );
    shows(
        h,
        |s| s.has_frame() && s.clip().name == "alpha.mp4" && s.clip().has_next,
        "alpha",
    );
    (p, dir)
}
fn answer_step(h: &mut Offscreen, p: &Recorded, i: usize, exp: &str) {
    answer_media(h, p, i, exp, "video/mp4", false);
    shows(h, |s| s.has_frame() && s.clip().name == exp, exp);
}
fn selected_name(h: &Offscreen) -> Option<String> {
    session::selected_entry(h.app()).1.map(|e| e.display_name)
}
fn focus_frame(h: &mut Offscreen) {
    focus_key(h, &format!("{MEDIA_KEY}-frame"));
    assert!(focused_key(h).is_some_and(|k| k.starts_with(MEDIA_KEY)));
}
fn toggle_settings_tenxer(h: &mut Offscreen) {
    h.runtime().update(|a, tx| {
        run(a, "settings", On::Focus, tx);
    });
    wait_until(h, |h| has_element_key(h, "settings-switch-tenxer"));
    focus_key(h, "settings-switch-tenxer");
    space(h);
    esc(h);
}

hosted_test!(tenxer_media_step_keys_views_keymap_and_guards, |h| {
    let (p, dir) = open_pair(&mut h, "columns", true);
    let mut req = 1;

    for (mode, vk) in [
        ("columns", crate::columns::VIEW),
        ("list", crate::list::VIEW),
        ("icons", crate::icons::VIEW),
    ] {
        switch_view(&mut h, mode);
        focus_view(&mut h);
        press(&mut h, Key::Text(">".into()), SHIFT);
        answer_step(&mut h, &p, req, "beta.mp4");
        req += 1;
        assert_eq!(
            (selected_name(&h).as_deref(), focused_key(&h).as_deref()),
            (Some("beta.mp4"), Some(vk))
        );
        press(&mut h, Key::Text("<".into()), SHIFT);
        answer_step(&mut h, &p, req, "alpha.mp4");
        req += 1;
        assert_eq!(
            (selected_name(&h).as_deref(), focused_key(&h).as_deref()),
            (Some("alpha.mp4"), Some(vk))
        );
        press(&mut h, Key::Text("<".into()), SHIFT);
        assert_eq!(
            (p.count(), selected_name(&h).as_deref()),
            (req, Some("alpha.mp4"))
        );
    }

    switch_view(&mut h, "columns");
    focus_view(&mut h);
    ch(&mut h, "g");
    assert!(h.app().tenxer.armed.is_some());
    press(&mut h, Key::Text(">".into()), SHIFT);
    assert!(h.app().tenxer.armed.is_none() && p.count() == req);
    ch(&mut h, "/");
    assert!(h.app().tenxer.prompt.focused());
    press(&mut h, Key::Text(">".into()), SHIFT);
    assert_eq!(p.count(), req);
    esc(&mut h);

    h.runtime().update(|a, _| {
        shell::saved(a).change(|s| {
            let mut o = KeymapOverrides::default();
            o.set_bindings(
                Map::Tenxer,
                bindings::TENXER_MEDIA_PREVIOUS,
                vec![Binding::new(Dk::bracketleft, Modifiers::empty())],
            );
            o.set_bindings(
                Map::Tenxer,
                bindings::TENXER_MEDIA_NEXT,
                vec![Binding::new(Dk::bracketright, Modifiers::empty())],
            );
            s.keymap = o;
        });
        shell::live_keys(a).follow(shell::preferences(a));
    });
    while h.turn() {}
    press(&mut h, Key::Text(">".into()), SHIFT);
    assert_eq!(p.count(), req);
    ch(&mut h, "]");
    answer_step(&mut h, &p, req, "beta.mp4");
    req += 1;
    focus_frame(&mut h);
    ch(&mut h, "[");
    answer_step(&mut h, &p, req, "alpha.mp4");
    req += 1;

    select(&mut h, &Location::local(dir.path().join("notes.txt")));
    p.wait_for(&mut h, req);
    p.answer_as(
        req,
        "text/plain",
        PreviewContent::Text {
            content: "plain\n".into(),
            truncated: false,
        },
    );
    wait_until(&mut h, |h| {
        matches!(h.app().preview.viewer, Viewer::Code(_))
    });
    focus_view(&mut h);
    ch(&mut h, "]");
    ch(&mut h, "[");
    assert_eq!(selected_name(&h).as_deref(), Some("notes.txt"));
    ch(&mut h, "i");
    assert!(!crate::preview::is_open(h.app()));
    ch(&mut h, "]");
    assert_eq!(selected_name(&h).as_deref(), Some("notes.txt"));
});

#[test]
fn live_and_sibling_tenxer_toggle_syncs_open_media_player_keys() {
    in_own_process(
        &format!(
            "{MODULE}::media_tenxer::live_and_sibling_tenxer_toggle_syncs_open_media_player_keys"
        ),
        &[],
        || {
            let ui = UiThread::claim().unwrap();
            let mut first = Offscreen::new(ui, startup::load_settings());
            let mut second = Offscreen::new(ui, shell::share_settings(first.app()));
            disable_thumbnails_and_auto_preview(&mut first);

            let (p, _dir) = open_pair(&mut second, "columns", false);
            assert_eq!(
                state(&second).map(MediaState::keys),
                Some(&MediaKeys::default_map())
            );

            focus_frame(&mut second);
            let m0 = state(&second).unwrap().muted();
            ch(&mut second, "m");
            press(&mut second, Key::Text(">".into()), SHIFT);
            assert!(state(&second).unwrap().muted() == m0 && p.count() == 1);

            for (exp, act) in [
                (&MediaKeys::tenxer(), true),
                (&MediaKeys::default_map(), false),
            ] {
                press(&mut second, Key::Command('m'), CTRL_SHIFT);
                assert_eq!(state(&second).map(MediaState::keys), Some(exp));
                if act {
                    ch(&mut second, "m");
                    assert_ne!(state(&second).unwrap().muted(), m0);
                    press(&mut second, Key::Text(">".into()), SHIFT);
                    answer_step(&mut second, &p, 1, "beta.mp4");
                }
            }
            for exp in [&MediaKeys::tenxer(), &MediaKeys::default_map()] {
                toggle_settings_tenxer(&mut second);
                assert_eq!(state(&second).map(MediaState::keys), Some(exp));
            }

            for (exp, toggled) in [
                (&MediaKeys::tenxer(), true),
                (&MediaKeys::default_map(), false),
            ] {
                press(&mut first, Key::Command('m'), CTRL_SHIFT);
                second
                    .runtime()
                    .update(|a, tx| assert!(shell::follow_another_window(a, tx)));
                while second.turn() {}
                assert_eq!(state(&second).map(MediaState::keys), Some(exp));
                focus_frame(&mut second);
                let before = state(&second).unwrap().muted();
                ch(&mut second, "m");
                assert_eq!(state(&second).unwrap().muted() != before, toggled);
            }

            focus_view(&mut second);
            let n = p.count();
            press(&mut second, Key::Text(">".into()), SHIFT);
            press(&mut second, Key::Text("<".into()), SHIFT);
            assert_eq!(p.count(), n);
        },
    );
}
