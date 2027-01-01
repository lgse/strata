// SPDX-License-Identifier: MIT

use rune::{Key, Mods};

use super::{
    Chosen, MODULE, accept_uris, click_node_by_key, key, open_req, spawn_chooser_over, type_text,
};
use crate::{
    chooser::source::ChooserFileSource,
    commands::On,
    filter,
    host::offscreen::Offscreen,
    portal::local_uri,
    shell,
    startup::UiThread,
    test_support::{
        PATIENCE, fixture, in_own_process,
        view::{browser_holds, idle, press},
    },
    transfer,
};
use strata_core::model::Location;

fn click_file(h: &mut Offscreen, path: &std::path::Path) {
    let id = shell::id_of(h.app(), &Location::local(path));
    click_node_by_key(h, &format!("row-{}", id.get()));
}

#[test]
fn transfer_choosers_show_files_without_ever_selecting_one() {
    in_own_process(
        &format!(
            "{MODULE}::transfer_files::transfer_choosers_show_files_without_ever_selecting_one"
        ),
        &[],
        || {
            let ui = UiThread::claim().expect("UI thread");
            let folder = fixture();
            let root = folder.path();
            let spawn = |mode: &str, extra: &str, at: &std::path::Path| -> (Offscreen, Chosen) {
                spawn_chooser_over(
                    ui,
                    mode,
                    extra,
                    open_req(at, true, false),
                    ChooserFileSource::with_remote(),
                )
            };
            let only_files = root.join("pictures");

            for mode in ["columns", "list", "icons"] {
                for extra in ["", "tenxer_mode = true\n"] {
                    let (mut h, chosen) = spawn(mode, extra, &only_files);
                    assert!(h.run_until(PATIENCE, |h| {
                        h.app()
                            .browser()
                            .column_entry_counts(0)
                            .is_some_and(|c| c.total == 2)
                    }));
                    idle(&mut h);
                    let held = browser_holds(&h);
                    assert!(held.0.is_empty(), "{mode}/{extra}: opened on {held:?}");

                    click_file(&mut h, &only_files.join("photo.txt"));
                    let on_photo = (Vec::new(), Some("photo.txt".to_owned()));
                    assert_eq!(browser_holds(&h), on_photo, "{mode}/{extra}: a click");
                    press(&mut h, Key::Home, Mods::default());
                    assert!(browser_holds(&h).0.is_empty(), "{mode}/{extra}: a key");
                    let destination = vec![local_uri(&only_files).unwrap()];
                    assert_eq!(accept_uris(&mut h, &chosen), destination, "{mode}/{extra}");
                }
            }

            let (mut h, chosen) = spawn("list", "", root);
            click_file(&mut h, &root.join("archive"));
            assert_eq!(browser_holds(&h).0, ["archive"]);
            click_file(&mut h, &root.join("todo.txt"));
            assert!(
                browser_holds(&h).0.is_empty(),
                "the file replaces the folder"
            );
            h.runtime().update(|a, _| shell::refresh_worn(a));
            click_file(&mut h, &root.join("readme.md"));
            assert!(browser_holds(&h).0.is_empty(), "after a settings change");
            click_file(&mut h, &root.join("archive"));
            let destination = vec![local_uri(&root.join("archive")).unwrap()];
            assert_eq!(accept_uris(&mut h, &chosen), destination);

            let (mut h, chosen) = spawn("list", "", root);
            press(&mut h, Key::Text("f".into()), super::ctrl());
            type_text(&mut h, "todo");
            assert!(h.run_until(PATIENCE, |h| {
                filter::footer_counts(h.app()).is_some_and(|c| c.displayed && c.files == 1)
            }));
            key(&mut h, Key::Down);
            assert_eq!(
                filter::targets::selected(h.app()).map(|hits| hits.len()),
                Some(0)
            );
            assert_eq!(accept_uris(&mut h, &chosen), vec![local_uri(root).unwrap()]);
        },
    );
}

#[test]
fn commands_in_a_transfer_chooser_take_the_file_under_the_cursor() {
    in_own_process(
        &format!(
            "{MODULE}::transfer_files::commands_in_a_transfer_chooser_take_the_file_under_the_cursor"
        ),
        &[],
        || {
            let ui = UiThread::claim().expect("UI thread");
            for mode in ["columns", "list", "icons"] {
                let folder = fixture();
                let pictures = folder.path().join("pictures");
                let photo = pictures.join("photo.txt");
                let (mut h, _) = spawn_chooser_over(
                    ui,
                    mode,
                    "",
                    open_req(folder.path(), true, false),
                    ChooserFileSource::with_remote(),
                );
                click_file(&mut h, &pictures);
                press(&mut h, Key::Enter, Mods::default());
                let listed = |h: &Offscreen| {
                    let browser = h.app().browser();
                    let depth = browser
                        .active_depth()
                        .filter(|_| browser.active_location() == Some(Location::local(&pictures)));
                    depth.and_then(|depth| browser.column_entry_counts(depth))
                };
                assert!(h.run_until(PATIENCE, |h| listed(h).is_some_and(|c| c.total == 2)));
                idle(&mut h);
                click_file(&mut h, &photo);
                let targets = transfer::selected_entries(h.app(), &On::Focus);
                let names: Vec<_> = targets.iter().map(|e| e.display_name.as_str()).collect();
                assert_eq!(names, ["photo.txt"], "{mode}");
            }
        },
    );
}
