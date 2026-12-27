// SPDX-License-Identifier: MIT

use std::path::Path;

use rune::{Key, Mods};
use strata_core::model::Location;
use strata_desktop::settings::folder_views::key_for_location;
use strata_fs::adapters::private_volumes;

use crate::{
    folder_views,
    host::offscreen::Offscreen,
    shell::{self, tabs},
    test_support::{
        PATIENCE, fixture,
        view::{hosted_with, idle, press},
    },
};

const MODULE: &str = "shell::view_modes::tests";
const ON: &str = "remember_folder_view_modes = true\n";

fn shown(host: &Offscreen) -> &'static str {
    let view = shell::shown_view(host.app()).expect("a view");
    ["columns", "icons", "list"]
        .into_iter()
        .find(|mode| (view.shows)(mode))
        .expect("a known view")
}

fn choose(host: &mut Offscreen, key: &str) {
    let ctrl = Mods {
        ctrl: true,
        cmd: true,
        ..Mods::default()
    };
    press(
        host,
        Key::Command(key.chars().next().expect("a digit")),
        ctrl,
    );
    idle(host);
}

fn at(host: &mut Offscreen, folder: &Path) {
    let folder = Location::local(folder);
    let browser = host.app().browser().clone();
    assert!(host.run_until(PATIENCE, |_| {
        browser.active_location().as_ref() == Some(&folder)
    }));
    idle(host);
}

fn visit(host: &mut Offscreen, folder: &Path) {
    host.app().open(Location::local(folder));
    at(host, folder);
}

fn back(host: &mut Offscreen, to: &Path) {
    let alt = Mods {
        alt: true,
        ..Mods::default()
    };
    press(host, Key::Left, alt);
    at(host, to);
}

fn saved_view(host: &Offscreen, folder: &Path) -> Option<&'static str> {
    let key = key_for_location(&Location::local(folder)).expect("a key");
    folder_views::views(host.app()).view(&key).view_mode
}

#[test]
fn a_folder_reopens_in_its_view_and_leaves_the_default_and_other_windows_alone() {
    let name = "a_folder_reopens_in_its_view_and_leaves_the_default_and_other_windows_alone";
    hosted_with(MODULE, "list", ON.into(), name, |mut host| {
        let folder = fixture();
        let (root, documents) = (folder.path(), folder.path().join("documents"));
        let pictures = folder.path().join("pictures");
        let mut second = Offscreen::new(host.ui(), shell::share_settings(host.app()));
        visit(&mut second, &pictures);
        choose(&mut second, "1");
        visit(&mut host, root);
        visit(&mut host, &documents);
        choose(&mut host, "2");

        for _ in 0..5 {
            idle(&mut host);
            idle(&mut second);
        }
        assert_eq!((shown(&host), shown(&second)), ("icons", "columns"));
        assert_eq!(shell::preferences(host.app()).browser_mode, "list");

        back(&mut host, root);
        assert_eq!(shown(&host), "list", "a folder with no view of its own");
        visit(&mut host, &pictures);
        assert_eq!(shown(&host), "columns", "chosen in the other window");
        visit(&mut host, &documents);
        assert_eq!(shown(&host), "icons");

        // Any other setting changed elsewhere leaves each window's view as it is.
        second.runtime().update(|app, _| {
            shell::saved(app).change(|settings| settings.show_hidden = true);
        });
        idle(&mut host);
        assert_eq!(shown(&host), "icons");

        choose(&mut host, "3");
        assert_eq!(saved_view(&host, &documents), None, "equal to the default");
        choose(&mut host, "2");
        host.runtime().update(folder_views::forget_all);
        idle(&mut host);
        assert_eq!(shown(&host), "list");
    });
}

#[test]
fn a_folder_open_before_its_volumes_views_are_read_then_takes_its_own() {
    let name = "a_folder_open_before_its_volumes_views_are_read_then_takes_its_own";
    hosted_with(MODULE, "list", ON.into(), name, |mut host| {
        let (volume, elsewhere) = (fixture(), fixture());
        let store = volume
            .path()
            .join(format!(".strata-{}", rustix::process::geteuid().as_raw()));
        std::fs::create_dir(&store).expect("store");
        std::fs::write(
            store.join("folder-views.toml"),
            "version = 1\n[[folder]]\npath = \"documents\"\nview_mode = \"icons\"\n",
        )
        .expect("saved views");
        let documents = volume.path().join("documents");
        let mut second = Offscreen::new(host.ui(), shell::share_settings(host.app()));
        visit(&mut second, elsewhere.path());
        visit(&mut host, &documents);
        assert_eq!(shown(&host), "list");

        let _unlocked = private_volumes::declare_for_test(volume.path());
        assert!(host.run_until(PATIENCE, |h| shown(h) == "icons"));
        idle(&mut second);
        assert_eq!(shown(&second), "list");
    });
}

fn set_default(host: &mut Offscreen, mode: &'static str) {
    host.runtime()
        .update(|app, tx| super::set_default(app, mode, tx));
    idle(host);
}

#[test]
fn a_new_default_reaches_every_tab_and_window_but_not_folders_with_their_own_view() {
    let name = "a_new_default_reaches_every_tab_and_window_but_not_folders_with_their_own_view";
    hosted_with(MODULE, "columns", ON.into(), name, |mut host| {
        let folder = fixture();
        let (root, documents) = (folder.path(), folder.path().join("documents"));
        let pictures = folder.path().join("pictures");
        let mut second = Offscreen::new(host.ui(), shell::share_settings(host.app()));
        visit(&mut second, &pictures);
        choose(&mut second, "2");
        visit(&mut host, root);
        let first = tabs::shown_tab(host.app());
        let place = Location::local(root);
        host.runtime().update(|app, tx| {
            tabs::open(app, Some(place), 1, tx);
        });
        at(&mut host, root);
        press(&mut host, Key::Down, Mods::default());
        press(&mut host, Key::Right, Mods::default());
        at(&mut host, &documents);

        set_default(&mut second, "list");
        idle(&mut host);
        assert_eq!((shown(&host), shown(&second)), ("list", "icons"));
        host.runtime().update(|app, tx| {
            tabs::show(app, first, tx);
        });
        at(&mut host, root);
        assert_eq!(shown(&host), "list", "a tab hidden during the change");

        set_default(&mut second, "icons");
        idle(&mut host);
        assert_eq!((shown(&host), shown(&second)), ("icons", "icons"));
        assert_eq!(saved_view(&host, &pictures), None, "equal to the default");

        host.runtime()
            .update(|app, tx| super::set_remember(app, false, tx));
        set_default(&mut second, "columns");
        idle(&mut host);
        assert_eq!((shown(&host), shown(&second)), ("columns", "columns"));
    });
}

#[test]
fn stepping_through_columns_stays_in_columns() {
    let name = "stepping_through_columns_stays_in_columns";
    hosted_with(MODULE, "columns", ON.into(), name, |mut host| {
        let folder = fixture();
        let (root, documents) = (folder.path(), folder.path().join("documents"));
        visit(&mut host, &documents);
        choose(&mut host, "2");

        visit(&mut host, root);
        assert_eq!(shown(&host), "columns");
        press(&mut host, Key::Down, Mods::default());
        press(&mut host, Key::Right, Mods::default());
        at(&mut host, &documents);
        assert_eq!(shown(&host), "columns");

        visit(&mut host, root);
        visit(&mut host, &documents);
        assert_eq!(shown(&host), "icons", "opened on its own");
    });
}

#[test]
fn tabs_keep_their_view_and_the_setting_applies_at_once() {
    let name = "tabs_keep_their_view_and_the_setting_applies_at_once";
    hosted_with(MODULE, "list", String::new(), name, |mut host| {
        let folder = fixture();
        let (root, documents) = (folder.path(), folder.path().join("documents"));
        visit(&mut host, root);
        choose(&mut host, "2");
        visit(&mut host, &documents);
        assert_eq!(shown(&host), "icons", "off, one view for every folder");
        assert_eq!(shell::preferences(host.app()).browser_mode, "icons");

        host.runtime()
            .update(|app, tx| super::set_remember(app, true, tx));
        choose(&mut host, "3");
        let first = tabs::shown_tab(host.app());
        let place = Location::local(root);
        host.runtime().update(|app, tx| {
            tabs::open(app, Some(place), 1, tx);
        });
        at(&mut host, root);
        assert_eq!(shown(&host), "icons");
        host.runtime().update(|app, tx| {
            tabs::show(app, first, tx);
        });
        at(&mut host, &documents);
        assert_eq!(shown(&host), "list");

        host.runtime()
            .update(|app, tx| super::set_remember(app, false, tx));
        idle(&mut host);
        assert_eq!(shown(&host), "icons", "back to the one view");
        assert_eq!(saved_view(&host, &documents), Some("list"));
        host.runtime()
            .update(|app, tx| super::set_remember(app, true, tx));
        idle(&mut host);
        assert_eq!(shown(&host), "list");
    });
}
