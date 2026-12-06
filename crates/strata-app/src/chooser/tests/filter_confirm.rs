// SPDX-License-Identifier: MIT

use rune::{Key, Mods, Tx};
use strata_core::model::Location;

use super::{
    MODULE, active, chooser_request, click_node_by_key, ctrl, finish_uris, key, open_req,
    spawn_chooser, type_text,
};
use crate::{
    App,
    chooser::ChooserPrompt,
    filter,
    host::offscreen::Offscreen,
    portal::{ChooserKind, local_uri},
    shell,
    startup::UiThread,
    test_support::{
        PATIENCE, fixture, in_own_process,
        view::{idle, press},
    },
};

fn focus_view(h: &mut Offscreen) {
    let view = shell::view_focus(h.app()).unwrap();
    h.runtime()
        .update(move |_: &mut App, tx: &mut Tx| tx.focus(view, true));
    idle(h);
}
fn hits_ready(a: &App, n: usize) -> bool {
    filter::targets::selected(a).is_some()
        && filter::footer_counts(a).is_some_and(|c| c.displayed && c.files + c.folders == n)
}
fn run_prompt(h: &mut Offscreen, k: &str, query: &str, expected: usize) {
    focus_view(h);
    key(h, Key::Text(k.into()));
    type_text(h, query);
    key(h, Key::Enter);
    assert!(h.run_until(PATIENCE, |h| hits_ready(h.app(), expected)
        && filter::targets::under_cursor(h.app()).is_some()));
    idle(h);
}
fn set_dir_only(h: &mut Offscreen, on: bool) {
    h.runtime().update(move |a, _| {
        a.chooser
            .active
            .as_ref()
            .unwrap()
            .source
            .directory_only
            .set(on)
    });
}
fn sorted(mut uris: Vec<String>) -> Vec<String> {
    uris.sort();
    uris
}

#[test]
fn chooser_filter_multi_confirm_directory_policy_and_save_overwrite() {
    in_own_process(
        &format!(
            "{MODULE}::filter_confirm::chooser_filter_multi_confirm_directory_policy_and_save_overwrite"
        ),
        &[],
        || {
            let ui = UiThread::claim().expect("UI thread");
            let folder = fixture();
            for (f, c) in [("alpha.log", "a"), ("beta.log", "b"), ("gamma.log", "c")] {
                std::fs::write(folder.path().join(f), c).unwrap();
            }

            // 1. 10xer `f`/`s` Space multi-fill across Columns/List/Icons and Enter/`o`/Accept.
            for (mode, k, query, hits, by) in [
                ("columns", "f", ".log", 3, 0u8),
                ("list", "f", ".log", 3, 1),
                ("icons", "s", ".txt", 4, 2),
            ] {
                let (mut h, chosen) = spawn_chooser(
                    ui,
                    mode,
                    "tenxer_mode = true\n",
                    open_req(folder.path(), false, true),
                    None,
                );
                run_prompt(&mut h, k, query, hits);
                let first = filter::targets::under_cursor(h.app()).unwrap().1.location;
                key(&mut h, Key::Text(" ".into()));
                let second = filter::targets::under_cursor(h.app()).unwrap().1.location;
                key(&mut h, Key::Text(" ".into()));
                assert!(first != second && filter::targets::selected(h.app()).unwrap().len() == 2);
                match by {
                    0 => key(&mut h, Key::Enter),
                    1 => key(&mut h, Key::Text("o".into())),
                    _ => click_node_by_key(&mut h, "chooser-accept"),
                }
                let expected = sorted(vec![
                    local_uri(first.native_path().unwrap()).unwrap(),
                    local_uri(second.native_path().unwrap()).unwrap(),
                ]);
                assert_eq!(sorted(finish_uris(&mut h, &chosen)), expected, "{mode}/{k}");
            }

            // 2. 10xer `f` visual range & Default Ctrl+F Shift+Down both submit all selected hits.
            for tenxer in [true, false] {
                let (mut h, chosen) = spawn_chooser(
                    ui,
                    if tenxer { "columns" } else { "list" },
                    if tenxer { "tenxer_mode = true\n" } else { "" },
                    open_req(folder.path(), false, true),
                    None,
                );
                if tenxer {
                    run_prompt(&mut h, "f", ".log", 3);
                    key(&mut h, Key::Text("v".into()));
                    key(&mut h, Key::Text("j".into()));
                } else {
                    focus_view(&mut h);
                    press(&mut h, Key::Text("f".into()), ctrl());
                    type_text(&mut h, ".log");
                    assert!(h.run_until(PATIENCE, |h| hits_ready(h.app(), 3)));
                    key(&mut h, Key::Down);
                    let shift = Mods {
                        shift: true,
                        ..Default::default()
                    };
                    press(&mut h, Key::Down, shift);
                }
                let sel = filter::targets::selected(h.app()).unwrap();
                assert_eq!(sel.len(), 2);
                let expected = sorted(
                    sel.iter()
                        .map(|e| local_uri(e.location.native_path().unwrap()).unwrap())
                        .collect(),
                );
                key(&mut h, Key::Enter);
                assert_eq!(sorted(finish_uris(&mut h, &chosen)), expected);
            }

            // 3. Directory-only policy: Ctrl+F refuses files; 10xer `f` enters folders and refuses file hits on Enter/`o`.
            {
                let (mut h, chosen) = spawn_chooser(
                    ui,
                    "columns",
                    "",
                    open_req(folder.path(), true, false),
                    None,
                );
                set_dir_only(&mut h, false);
                focus_view(&mut h);
                press(&mut h, Key::Text("f".into()), ctrl());
                type_text(&mut h, "todo");
                assert!(h.run_until(PATIENCE, |h| hits_ready(h.app(), 1)));
                set_dir_only(&mut h, true);
                key(&mut h, Key::Enter);
                assert!(
                    chosen.borrow().is_none()
                        && active(&h).error.as_deref() == Some("Choose folders only")
                );
            }
            {
                let (mut h, chosen) = spawn_chooser(
                    ui,
                    "list",
                    "tenxer_mode = true\n",
                    open_req(folder.path(), true, false),
                    None,
                );
                run_prompt(&mut h, "f", "documents", 1);
                key(&mut h, Key::Enter);
                assert!(
                    h.run_until(PATIENCE, |h| h.app().browser().active_location()
                        == Some(Location::local(folder.path().join("documents"))))
                );
                assert!(chosen.borrow().is_none());

                set_dir_only(&mut h, false);
                run_prompt(&mut h, "f", "notes", 1);
                set_dir_only(&mut h, true);
                for k in [Key::Enter, Key::Text("o".into())] {
                    h.runtime()
                        .update(|a, _| a.chooser.active.as_mut().unwrap().clear_error());
                    key(&mut h, k);
                    assert!(
                        chosen.borrow().is_none()
                            && active(&h).error.as_deref() == Some("Choose folders only")
                    );
                }
            }

            // 4. SaveFile 10xer `f` + `o` fills Name and triggers Overwrite prompt.
            {
                let req = chooser_request(
                    folder.path().to_path_buf(),
                    ChooserKind::SaveFile {
                        current_name: Some("draft.txt".into()),
                    },
                    vec![],
                );
                let (mut h, chosen) = spawn_chooser(ui, "list", "tenxer_mode = true\n", req, None);
                run_prompt(&mut h, "f", "todo", 1);
                key(&mut h, Key::Text("o".into()));
                assert!(h.run_until(PATIENCE, |h| matches!(
                    h.app().chooser_dialog.prompt,
                    Some(ChooserPrompt::Overwrite(_))
                )));
                assert!(chosen.borrow().is_none() && active(&h).name.text == "todo.txt");
                if let Some(ChooserPrompt::Overwrite(dest)) = &h.app().chooser_dialog.prompt {
                    assert_eq!(dest.paths, [folder.path().join("todo.txt")]);
                }
            }

            // 5. SaveFile 10xer Columns with an open child folder: `o` enters with a load cursor; `Enter` saves.
            {
                let req = chooser_request(
                    folder.path().to_path_buf(),
                    ChooserKind::SaveFile {
                        current_name: Some("draft.txt".into()),
                    },
                    vec![],
                );
                let (mut h, chosen) =
                    spawn_chooser(ui, "columns", "tenxer_mode = true\n", req, None);
                let documents = Location::local(folder.path().join("documents"));
                focus_view(&mut h);
                key(&mut h, Key::Text("j".into()));
                assert_eq!(
                    h.app()
                        .browser()
                        .focused_entry()
                        .map(|e| e.display_name)
                        .as_deref(),
                    Some("documents")
                );
                h.app().browser().show_child(0, documents.clone());
                assert!(h.run_until(PATIENCE, |h| {
                    h.app().browser().active_depth() == Some(0)
                        && h.app()
                            .browser()
                            .column_entry_counts(1)
                            .is_some_and(|c| c.total == 3)
                        && h.app().browser().selected_positions(1).is_empty()
                }));
                idle(&mut h);
                key(&mut h, Key::Text("o".into()));
                assert!(h.run_until(PATIENCE, |h| {
                    h.app().columns.active_depth() == 1
                        && h.app()
                            .browser()
                            .focused_entry()
                            .is_some_and(|e| e.display_name == "notes.txt")
                }));
                assert!(
                    chosen.borrow().is_none()
                        && h.app().browser().selection_is_load_cursor()
                        && h.app().browser().filled_entries(1).is_empty()
                );
                key(&mut h, Key::Text("j".into()));
                assert!(h.app().browser().selected_positions(1).is_empty());

                key(&mut h, Key::Text("h".into()));
                assert!(h.run_until(PATIENCE, |h| {
                    h.app().columns.active_depth() == 0
                        && h.app().browser().location_at(1).is_none()
                }));
                h.app().browser().show_child(0, documents);
                assert!(h.run_until(PATIENCE, |h| {
                    h.app().browser().active_depth() == Some(0)
                        && h.app()
                            .browser()
                            .column_entry_counts(1)
                            .is_some_and(|c| c.total == 3)
                }));
                idle(&mut h);
                key(&mut h, Key::Enter);
                assert_eq!(
                    finish_uris(&mut h, &chosen),
                    [local_uri(&folder.path().join("draft.txt")).unwrap()]
                );
            }
        },
    );
}
