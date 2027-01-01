// SPDX-License-Identifier: MIT

use rune::{Key, Mods};
use strata_core::model::{Location, SortDirection, SortKey, ViewPreferences};
use strata_desktop::keys::{Binding, Command, Key as DesktopKey, Map, bindings::*};

use crate::{
    commands::{On, run},
    host::offscreen::Offscreen,
    shell,
    test_support::{
        PATIENCE, folder_of, hosted,
        view::{idle, press},
    },
};

const MODULE: &str = "sort::keys::tests";
const F9: Key = Key::Function(9);

type Sorted = fn(&ViewPreferences) -> bool;

fn bind_f9(host: &mut Offscreen, command: Command, tenxer: bool) {
    host.runtime().update(move |app, tx| {
        shell::saved(app).change(|settings| {
            settings.tenxer_mode = tenxer;
            settings.keymap = Default::default();
            for map in [Map::Default, Map::Tenxer] {
                settings
                    .keymap
                    .set_bindings(map, command, vec![Binding::plain(DesktopKey::F9)]);
            }
        });
        shell::live_keys(app).follow(shell::preferences(app));
        tx.focus(shell::view_focus(app).expect("shown view"), true);
    });
    idle(host);
}

fn prefs(host: &Offscreen) -> ViewPreferences {
    host.app()
        .browser()
        .requested_column_preferences(0)
        .expect("first column")
}

fn ascending_by(prefs: &ViewPreferences, key: SortKey) -> bool {
    (prefs.sort_key, prefs.sort_direction) == (key, SortDirection::Ascending)
}

#[test]
fn default_map_keys_run_every_sort_command_from_the_listing_only() {
    hosted(
        MODULE,
        "default_map_keys_run_every_sort_command_from_the_listing_only",
        |mut host| {
            let folder = folder_of(&["alpha.txt", "beta.txt"]);
            host.app().open(Location::local(folder.path()));
            assert!(host.run_until(PATIENCE, |h| {
                h.app().browser().column_entry_counts(0).is_some()
            }));
            idle(&mut host);

            let shift = Mods {
                shift: true,
                ..Mods::default()
            };
            let before = prefs(&host);
            bind_f9(&mut host, SORT_BY_SIZE, true);
            press(&mut host, F9, Mods::default());
            assert_eq!(prefs(&host), before, "a chord step without its chord");
            bind_f9(&mut host, SORT_BY_SIZE, false);
            press(&mut host, F9, shift);
            assert_eq!(prefs(&host), before, "Shift is another key");

            host.runtime().update(|app, tx| {
                app.browser
                    .select_entries_by_name_at(0, &["alpha.txt".into()]);
                shell::settle(app, tx);
                run(app, "rename", On::Focus, tx);
            });
            idle(&mut host);
            host.runtime()
                .update(|app, tx| assert!(tx.focused() != shell::view_focus(app), "renaming"));
            press(&mut host, F9, Mods::default());
            assert_eq!(prefs(&host), before, "a text field keeps its keys");
            press(&mut host, Key::Escape, Mods::default());

            let cases: [(Command, Sorted); 12] = [
                (SORT_BY_MODIFIED, |p| ascending_by(p, SortKey::Modified)),
                (SORT_BY_SIZE, |p| ascending_by(p, SortKey::Size)),
                (SORT_BY_TYPE, |p| ascending_by(p, SortKey::Type)),
                (SORT_BY_EXTENSION, |p| ascending_by(p, SortKey::Extension)),
                (SORT_BY_CREATED, |p| ascending_by(p, SortKey::Created)),
                (SORT_BY_UNSORTED, |p| ascending_by(p, SortKey::Unsorted)),
                (SORT_BY_NAME, |p| ascending_by(p, SortKey::Name)),
                (SORT_BY_ALPHABETICAL, |p| !p.name_comparison.natural),
                (SORT_BY_NATURAL, |p| p.name_comparison.natural),
                (SORT_BY_CASE_SENSITIVE, |p| p.name_comparison.case_sensitive),
                (SORT_BY_FOLDERS_FIRST, |p| !p.folders_first),
                (SORT_BY_HIDDEN_LAST, |p| p.hidden_last),
            ];
            for (command, sorted) in cases {
                assert!(!sorted(&prefs(&host)), "{} starts undone", command.id());
                bind_f9(&mut host, command, false);
                press(&mut host, F9, Mods::default());
                assert!(
                    host.run_until(PATIENCE, |h| sorted(&prefs(h))),
                    "{}",
                    command.id()
                );
            }
        },
    );
}
