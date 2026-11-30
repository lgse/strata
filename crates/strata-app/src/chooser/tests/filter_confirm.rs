// SPDX-License-Identifier: MIT

use std::path::{Path, PathBuf};

use rune::{Key, Mods, Tx};
use strata_core::model::Location;

use super::{
    ChooserRun, Chosen, chooser_request, click_node_by_key, ctrl, finish_uris, run_chooser,
    run_chooser_with, type_text,
};
use crate::{
    App,
    chooser::ChooserPrompt,
    filter,
    host::offscreen::Offscreen,
    portal::{ChooserKind, ChooserRequest, local_uri},
    shell,
    test_support::{
        PATIENCE,
        view::{idle, press},
    },
};

#[derive(Clone, Copy)]
enum ConfirmBy {
    Enter,
    OpenKey,
    AcceptButton,
}

fn shift() -> Mods {
    Mods {
        shift: true,
        ..Mods::default()
    }
}

fn focus_view(host: &mut Offscreen) {
    let view = shell::view_focus(host.app()).expect("view focus");
    host.runtime().update(move |_: &mut App, tx: &mut Tx| {
        tx.focus(view, true);
    });
    idle(host);
}

fn open_multiple_request(dir: &Path) -> (ChooserRequest, Option<PathBuf>) {
    let kind = ChooserKind::Open {
        directory: false,
        multiple: true,
    };
    (chooser_request(dir.to_path_buf(), kind, Vec::new()), None)
}

fn space(host: &mut Offscreen) {
    press(host, Key::Text(" ".into()), Mods::default());
}

fn hits_ready(app: &App, expected_hits: usize) -> bool {
    filter::targets::selected(app).is_some()
        && filter::footer_counts(app).is_some_and(|counts| {
            counts.displayed && counts.files + counts.folders == expected_hits
        })
}

fn run_tenxer_prompt(host: &mut Offscreen, key: &str, query: &str, expected_hits: usize) {
    focus_view(host);
    press(host, Key::Text(key.to_owned()), Mods::default());
    type_text(host, query);
    press(host, Key::Enter, Mods::default());
    let settled = host.run_until(PATIENCE, |h| {
        hits_ready(h.app(), expected_hits) && filter::targets::under_cursor(h.app()).is_some()
    });
    assert!(
        settled,
        "expected {expected_hits} hits for `{key}` query {query:?}"
    );
    idle(host);
}

fn confirm_action(host: &mut Offscreen, by: ConfirmBy) {
    match by {
        ConfirmBy::Enter => press(host, Key::Enter, Mods::default()),
        ConfirmBy::OpenKey => press(host, Key::Text("o".into()), Mods::default()),
        ConfirmBy::AcceptButton => click_node_by_key(host, "chooser-accept"),
    }
}

fn uri_set(mut uris: Vec<String>) -> Vec<String> {
    uris.sort();
    uris
}

fn assert_tenxer_multi_fill(
    name: &str,
    browser_mode: &str,
    prompt_key: &str,
    query: &str,
    confirm: ConfirmBy,
) {
    run_chooser_with(
        ChooserRun {
            name,
            browser_mode,
            settings_extra: "tenxer_mode = true\n",
        },
        |dir| {
            std::fs::write(dir.join("alpha.log"), "a").expect("alpha");
            std::fs::write(dir.join("beta.log"), "b").expect("beta");
            std::fs::write(dir.join("gamma.log"), "c").expect("gamma");
            open_multiple_request(dir)
        },
        |mut host, chosen: Chosen, _folder| {
            run_tenxer_prompt(&mut host, prompt_key, query, 3);

            // Mark the first two hits with Space; the cursor advances onto the third hit.
            let first = filter::targets::under_cursor(host.app())
                .expect("first hit under cursor")
                .1
                .location;
            space(&mut host);
            let second = filter::targets::under_cursor(host.app())
                .expect("second hit under cursor")
                .1
                .location;
            space(&mut host);
            let third = filter::targets::under_cursor(host.app())
                .expect("third hit under cursor")
                .1
                .location;
            assert_ne!(first, second, "Space advances past first hit");
            assert_ne!(second, third, "Space advances onto third hit");

            let marked = filter::targets::selected(host.app()).expect("active hits");
            assert_eq!(marked.len(), 2, "two hits must be marked before confirming");

            confirm_action(&mut host, confirm);

            let got = uri_set(finish_uris(&mut host, &chosen));
            let expected = uri_set(vec![
                local_uri(first.native_path().expect("first path")).expect("uri"),
                local_uri(second.native_path().expect("second path")).expect("uri"),
            ]);
            assert_eq!(
                got, expected,
                "{name}: confirming must submit all marked hits, not only the cursor hit"
            );
        },
    );
}

#[test]
fn tenxer_f_multi_fill_enter_submits_all_in_columns() {
    assert_tenxer_multi_fill(
        "filter_confirm::tenxer_f_multi_fill_enter_submits_all_in_columns",
        "columns",
        "f",
        ".log",
        ConfirmBy::Enter,
    );
}

#[test]
fn tenxer_f_multi_fill_o_submits_all_in_list() {
    assert_tenxer_multi_fill(
        "filter_confirm::tenxer_f_multi_fill_o_submits_all_in_list",
        "list",
        "f",
        ".log",
        ConfirmBy::OpenKey,
    );
}

#[test]
fn tenxer_f_multi_fill_accept_button_submits_all_in_icons() {
    assert_tenxer_multi_fill(
        "filter_confirm::tenxer_f_multi_fill_accept_button_submits_all_in_icons",
        "icons",
        "f",
        ".log",
        ConfirmBy::AcceptButton,
    );
}

#[test]
fn tenxer_s_multi_fill_enter_submits_nested_hits_in_columns() {
    run_chooser_with(
        ChooserRun {
            name: "filter_confirm::tenxer_s_multi_fill_enter_submits_nested_hits_in_columns",
            browser_mode: "columns",
            settings_extra: "tenxer_mode = true\n",
        },
        open_multiple_request,
        |mut host, chosen: Chosen, _folder| {
            // Fixture has 4 visible `.txt` files across root, `documents/`, and `pictures/`.
            run_tenxer_prompt(&mut host, "s", ".txt", 4);

            let first = filter::targets::under_cursor(host.app())
                .expect("first search hit")
                .1
                .location;
            space(&mut host);
            let second = filter::targets::under_cursor(host.app())
                .expect("second search hit")
                .1
                .location;
            space(&mut host);

            press(&mut host, Key::Enter, Mods::default());

            let got = uri_set(finish_uris(&mut host, &chosen));
            let expected = uri_set(vec![
                local_uri(first.native_path().expect("first path")).expect("uri"),
                local_uri(second.native_path().expect("second path")).expect("uri"),
            ]);
            assert_eq!(
                got, expected,
                "s Enter submits all Space-marked search hits"
            );
        },
    );
}

#[test]
fn tenxer_s_multi_fill_o_submits_nested_hits_in_icons() {
    run_chooser_with(
        ChooserRun {
            name: "filter_confirm::tenxer_s_multi_fill_o_submits_nested_hits_in_icons",
            browser_mode: "icons",
            settings_extra: "tenxer_mode = true\n",
        },
        open_multiple_request,
        |mut host, chosen: Chosen, _folder| {
            run_tenxer_prompt(&mut host, "s", ".txt", 4);

            let first = filter::targets::under_cursor(host.app())
                .expect("first search hit")
                .1
                .location;
            space(&mut host);
            let second = filter::targets::under_cursor(host.app())
                .expect("second search hit")
                .1
                .location;
            space(&mut host);

            press(&mut host, Key::Text("o".into()), Mods::default());

            let got = uri_set(finish_uris(&mut host, &chosen));
            let expected = uri_set(vec![
                local_uri(first.native_path().expect("first path")).expect("uri"),
                local_uri(second.native_path().expect("second path")).expect("uri"),
            ]);
            assert_eq!(got, expected, "s o submits all Space-marked search hits");
        },
    );
}

#[test]
fn ctrl_f_multi_selection_enter_submits_all_hits_in_default_mode() {
    run_chooser_with(
        ChooserRun {
            name: "filter_confirm::ctrl_f_multi_selection_enter_submits_all_hits_in_default_mode",
            browser_mode: "list",
            settings_extra: "",
        },
        |dir| {
            std::fs::write(dir.join("alpha.log"), "a").expect("alpha");
            std::fs::write(dir.join("beta.log"), "b").expect("beta");
            std::fs::write(dir.join("gamma.log"), "c").expect("gamma");
            open_multiple_request(dir)
        },
        |mut host, chosen: Chosen, _folder| {
            focus_view(&mut host);
            press(&mut host, Key::Text("f".into()), ctrl());
            type_text(&mut host, ".log");
            let found = host.run_until(PATIENCE, |h| hits_ready(h.app(), 3));
            assert!(found, "Ctrl+F results arrived");

            // Down enters results selecting the first hit, Shift+Down extends to two hits.
            press(&mut host, Key::Down, Mods::default());
            press(&mut host, Key::Down, shift());
            let selected = filter::targets::selected(host.app()).expect("Ctrl+F hits");
            assert_eq!(selected.len(), 2, "two hits selected via Shift+Down");
            let expected = uri_set(
                selected
                    .iter()
                    .map(|entry| {
                        local_uri(entry.location.native_path().expect("path")).expect("uri")
                    })
                    .collect(),
            );

            press(&mut host, Key::Enter, Mods::default());
            assert_eq!(
                uri_set(finish_uris(&mut host, &chosen)),
                expected,
                "Enter over Ctrl+F multi-selection submits every selected hit"
            );
        },
    );
}

#[test]
fn tenxer_f_visual_range_enter_submits_selected_range() {
    run_chooser_with(
        ChooserRun {
            name: "filter_confirm::tenxer_f_visual_range_enter_submits_selected_range",
            browser_mode: "columns",
            settings_extra: "tenxer_mode = true\n",
        },
        |dir| {
            std::fs::write(dir.join("alpha.log"), "a").expect("alpha");
            std::fs::write(dir.join("beta.log"), "b").expect("beta");
            std::fs::write(dir.join("gamma.log"), "c").expect("gamma");
            open_multiple_request(dir)
        },
        |mut host, chosen: Chosen, _folder| {
            run_tenxer_prompt(&mut host, "f", ".log", 3);

            press(&mut host, Key::Text("v".into()), Mods::default());
            press(&mut host, Key::Text("j".into()), Mods::default());
            let selected = filter::targets::selected(host.app()).expect("visual range hits");
            assert_eq!(selected.len(), 2, "visual range selects two hits");
            let expected = uri_set(
                selected
                    .iter()
                    .map(|entry| {
                        local_uri(entry.location.native_path().expect("path")).expect("uri")
                    })
                    .collect(),
            );

            press(&mut host, Key::Enter, Mods::default());
            assert_eq!(
                uri_set(finish_uris(&mut host, &chosen)),
                expected,
                "Enter over a 10xer visual range in `f` results submits the full range"
            );
        },
    );
}

#[test]
fn ctrl_f_field_enter_routes_through_confirm_file() {
    run_chooser_with(
        ChooserRun {
            name: "filter_confirm::ctrl_f_field_enter_routes_through_confirm_file",
            browser_mode: "columns",
            settings_extra: "",
        },
        |dir| {
            let kind = ChooserKind::Open {
                directory: true,
                multiple: false,
            };
            (chooser_request(dir.to_path_buf(), kind, Vec::new()), None)
        },
        |mut host, chosen: Chosen, _folder| {
            host.runtime().update(|app: &mut App, _: &mut Tx| {
                app.chooser
                    .active
                    .as_ref()
                    .expect("active")
                    .source
                    .directory_only
                    .set(false);
            });
            focus_view(&mut host);
            press(&mut host, Key::Text("f".into()), ctrl());
            type_text(&mut host, "todo");
            let found = host.run_until(PATIENCE, |h| hits_ready(h.app(), 1));
            assert!(found, "Ctrl+F hit arrived");

            host.runtime().update(|app: &mut App, _: &mut Tx| {
                app.chooser
                    .active
                    .as_ref()
                    .expect("active")
                    .source
                    .directory_only
                    .set(true);
            });
            press(&mut host, Key::Enter, Mods::default());
            assert!(chosen.borrow().is_none(), "must not submit a file");
            assert_eq!(
                host.app()
                    .chooser
                    .active
                    .as_ref()
                    .expect("active")
                    .error
                    .as_deref(),
                Some("Choose folders only"),
                "Enter from Ctrl+F field routes through confirm_file"
            );
        },
    );
}

#[test]
fn directory_only_chooser_filter_descends_folders_and_refuses_file_hits() {
    run_chooser(
        "filter_confirm::directory_only_chooser_filter_descends_folders_and_refuses_file_hits",
        "tenxer_mode = true\n",
        |dir| {
            let kind = ChooserKind::Open {
                directory: true,
                multiple: false,
            };
            (chooser_request(dir.to_path_buf(), kind, Vec::new()), None)
        },
        |mut host, chosen: Chosen, folder| {
            // A folder hit in `f` descends on Enter without accepting.
            run_tenxer_prompt(&mut host, "f", "documents", 1);
            press(&mut host, Key::Enter, Mods::default());
            let target = Location::local(folder.path().join("documents"));
            let descended = host.run_until(PATIENCE, |h| {
                h.app().browser().active_location() == Some(target.clone())
            });
            assert!(descended, "Enter on a folder hit descends into it");
            assert!(chosen.borrow().is_none(), "descending must not accept");

            // If a file hit reaches `f` results in a folder-only chooser, confirming with
            // Enter or `o` shows "Choose folders only" instead of silently ignoring or accepting.
            host.runtime().update(|app: &mut App, _: &mut Tx| {
                app.chooser
                    .active
                    .as_ref()
                    .expect("active")
                    .source
                    .directory_only
                    .set(false);
            });
            run_tenxer_prompt(&mut host, "f", "notes", 1);
            // Re-enable directory_only so `allows_entry` matches real folder-only policy while
            // the file hit is already displayed in the filter results.
            host.runtime().update(|app: &mut App, _: &mut Tx| {
                app.chooser
                    .active
                    .as_ref()
                    .expect("active")
                    .source
                    .directory_only
                    .set(true);
            });

            for confirm in [ConfirmBy::Enter, ConfirmBy::OpenKey] {
                host.runtime().update(|app: &mut App, _: &mut Tx| {
                    app.chooser.active.as_mut().expect("active").clear_error();
                });
                confirm_action(&mut host, confirm);
                assert!(chosen.borrow().is_none(), "must not accept a file");
                let error = host
                    .app()
                    .chooser
                    .active
                    .as_ref()
                    .expect("active")
                    .error
                    .as_deref();
                assert_eq!(error, Some("Choose folders only"));
            }
        },
    );
}

#[test]
fn tenxer_save_file_filter_o_fills_name_and_prompts_overwrite() {
    run_chooser(
        "filter_confirm::tenxer_save_file_filter_o_fills_name_and_prompts_overwrite",
        "tenxer_mode = true\n",
        |dir| {
            let kind = ChooserKind::SaveFile {
                current_name: Some("draft.txt".into()),
            };
            (chooser_request(dir.to_path_buf(), kind, Vec::new()), None)
        },
        |mut host, chosen: Chosen, folder| {
            run_tenxer_prompt(&mut host, "f", "todo", 1);
            press(&mut host, Key::Text("o".into()), Mods::default());

            let prompted = host.run_until(PATIENCE, |h| {
                matches!(
                    h.app().chooser_dialog.prompt,
                    Some(ChooserPrompt::Overwrite(_))
                )
            });
            assert!(
                prompted,
                "confirming an existing file hit with `o` prompts overwrite"
            );
            assert!(
                chosen.borrow().is_none(),
                "overwrite prompt holds completion until confirmed"
            );
            let active = host.app().chooser.active.as_ref().expect("active");
            assert_eq!(
                active.name.text, "todo.txt",
                "confirming a file hit in SaveFile fills Name with the hit's filename"
            );
            let Some(ChooserPrompt::Overwrite(dest)) = &host.app().chooser_dialog.prompt else {
                unreachable!("checked above");
            };
            assert_eq!(dest.paths, vec![folder.path().join("todo.txt")]);
        },
    );
}
