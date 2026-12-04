// SPDX-License-Identifier: MIT

use std::path::{Path, PathBuf};

use rune::{Key, KeyEvent, Mods, Tx};
use strata_core::model::Location;
use strata_desktop::settings::{
    folder_views::{FolderViews, key_for_location},
    folder_views_path,
};

use crate::{
    App, folder_views,
    host::offscreen::Offscreen,
    shell,
    test_support::{
        PATIENCE, fixture, hosted_after, send_key,
        view::{Shape, all, idle, open, press, shift, text, wheel_held},
    },
    transfer,
};

const MODULE: &str = "icons::size::tests";
const ICONS: Shape = Shape {
    described: "Icons view",
    list: "grid",
    entry: "grid-cell",
};

fn ctrl_alt() -> Mods {
    Mods {
        ctrl: true,
        cmd: true,
        alt: true,
        ..Mods::default()
    }
}
fn size(host: &Offscreen) -> f32 {
    host.app().icons.size
}
fn saved_size() -> Option<i64> {
    std::fs::read_to_string(strata_core::storage::config_directory().join("settings.toml"))
        .ok()?
        .parse::<toml::Table>()
        .ok()?
        .get("icons_thumbnail_size")?
        .as_integer()
}
fn seed_folder_size(folder: &Path, px: i32) {
    let key = key_for_location(&Location::local(folder)).expect("key");
    let mut views = FolderViews::default();
    views.update(&key, |v| v.icons_size = Some(px));
    let path = folder_views_path();
    std::fs::create_dir_all(path.parent().expect("dir")).expect("mkdir");
    std::fs::write(path, views.to_toml().expect("toml")).expect("w");
}
fn folder_saved(folder: &Path) -> Option<Option<i32>> {
    let (v, _) = FolderViews::parse(&std::fs::read_to_string(folder_views_path()).ok()?).ok()?;
    Some(
        v.view(&key_for_location(&Location::local(folder))?)
            .icons_size,
    )
}
fn assert_notice(host: &Offscreen, px: i32) {
    let want = format!("Thumbnail size: {px}px");
    let notices = transfer::dock_notices(host.app());
    assert!(notices.len() == 1 && notices[0].text == want && !notices[0].check);
    let texts: Vec<_> = all(&host.tree(), &|n| {
        n["role"] == "status"
            && n["key"]
                .as_str()
                .is_some_and(|k| k.starts_with("dock-notice-"))
    })
    .into_iter()
    .map(|n| text(n, "name"))
    .collect();
    assert_eq!(texts, vec![want]);
}

#[test]
fn icons_size_shortcuts_wheel_per_folder_persistence_and_silent_popover() {
    let shown = || -> PathBuf { strata_core::storage::config_directory().join("shown") };
    hosted_after(
        MODULE,
        "icons_size_shortcuts_wheel_per_folder_persistence_and_silent_popover",
        move || {
            let f = strata_core::storage::config_directory().join("settings.toml");
            std::fs::create_dir_all(f.parent().expect("dir")).expect("mkdir");
            std::fs::write(
                f,
                "mode = \"theme\"\ntheme = \"azure-glow\"\nbrowser_mode = \"icons\"\n\
                 remember_folder_views = true\nicons_thumbnail_size = 96\n",
            )
            .expect("settings");
            std::fs::create_dir_all(shown().join("inner")).expect("shown");
            seed_folder_size(&shown(), 160);
        },
        move |mut host| {
            // 1) Pre-saved folder size loads & follows external updates; per-folder zoom stays folder-scoped.
            open(&mut host, ICONS, &shown());
            assert_eq!(size(&host), 160.0);
            seed_folder_size(&shown(), 200);
            assert!(host.run_until(PATIENCE, |h| size(h) == 200.0));

            let folder = fixture();
            open(&mut host, ICONS, folder.path());
            assert_eq!(size(&host), 96.0);
            press(&mut host, Key::Command('='), ctrl_alt());
            press(&mut host, Key::Command('='), ctrl_alt());
            assert!(
                size(&host) == 128.0
                    && host.run_until(PATIENCE, |_| folder_saved(folder.path()) == Some(Some(128)))
                    && saved_size() == Some(96)
            );

            press(&mut host, Key::Command('0'), ctrl_alt());
            assert!(
                size(&host) == 96.0
                    && host.run_until(PATIENCE, |_| folder_saved(folder.path()) == Some(None))
            );

            press(&mut host, Key::Command('='), ctrl_alt());
            open(&mut host, ICONS, &folder.path().join("documents"));
            assert_eq!(size(&host), 96.0);
            open(&mut host, ICONS, folder.path());
            assert_eq!(size(&host), 112.0);

            // 2) forget_all & default change repaint; popover slider & reset stay silent.
            idle(&mut host);
            let mut tx = Tx::default();
            folder_views::forget_all(host.app_mut(), &mut tx);
            let clock = host.runtime().clock;
            assert!(shell::poll(host.app_mut(), clock, &mut tx) && size(&host) == 96.0);
            shell::saved(host.app_mut()).change(|s| s.icons_thumbnail_size = 64);
            assert!(shell::poll(host.app_mut(), clock, &mut tx) && size(&host) == 64.0);

            host.step_virtual(1.5);
            host.runtime()
                .update(|_: &mut App, tx: &mut Tx| tx.focus("icons-thumbnail-size", true));
            idle(&mut host);
            press(&mut host, Key::Enter, Mods::default());
            assert!(host.run_until(PATIENCE, |h| {
                !all(&h.tree(), &|n| n["key"] == "icons-thumbnail-slider").is_empty()
            }));
            let b =
                all(&host.tree(), &|n| n["key"] == "icons-thumbnail-slider")[0]["bounds"].clone();
            let (x, y, w, h) = (
                b[0].as_f64().unwrap() as f32,
                b[1].as_f64().unwrap() as f32,
                b[2].as_f64().unwrap() as f32,
                b[3].as_f64().unwrap() as f32,
            );
            host.runtime().pointer_move(x + w * 0.2, y + h / 2.0);
            host.runtime().pointer_down(x + w * 0.2, y + h / 2.0);
            host.runtime().pointer_move(x + w * 0.75, y + h / 2.0);
            host.runtime().pointer_up(x + w * 0.75, y + h / 2.0);
            idle(&mut host);
            assert!(size(&host) > 64.0 && transfer::dock_notices(host.app()).is_empty());
            host.runtime()
                .update(|_: &mut App, tx: &mut Tx| tx.focus("icons-thumbnail-reset", true));
            idle(&mut host);
            press(&mut host, Key::Enter, Mods::default());
            assert!(size(&host) == 64.0 && transfer::dock_notices(host.app()).is_empty());

            // 3) Global mode: Ctrl+Alt+=/−/0, 10xer +/-/=, Ctrl+Shift+wheel, clamp & notice expiry.
            host.runtime().update(|a, _| {
                shell::saved(a).change(|s| {
                    s.tenxer_mode = true;
                    s.remember_folder_views = false;
                    s.icons_thumbnail_size = 224;
                })
            });
            idle(&mut host);
            for (key, mods, exp) in [
                (Key::Command('='), ctrl_alt(), 256),
                (Key::Command('='), ctrl_alt(), 256),
                (Key::Command('-'), ctrl_alt(), 224),
                (Key::Command('0'), ctrl_alt(), 64),
                (Key::Text("+".into()), shift(), 72),
                (Key::Text("=".into()), Mods::default(), 80),
                (Key::Text("-".into()), Mods::default(), 72),
            ] {
                send_key(&mut host, KeyEvent { key, mods });
                host.step_virtual(0.0);
                assert_eq!(size(&host), exp as f32);
                assert_notice(&host, exp);
            }
            wheel_held(
                &mut host,
                -120.0,
                Mods {
                    ctrl: true,
                    cmd: true,
                    shift: true,
                    ..Mods::default()
                },
            );
            host.step_virtual(0.0);
            assert!(size(&host) == 64.0 && host.run_until(PATIENCE, |_| saved_size() == Some(64)));
            assert_notice(&host, 64);
            host.step_virtual(1.3);
            assert!(transfer::dock_notices(host.app()).is_empty());
        },
    );
}
