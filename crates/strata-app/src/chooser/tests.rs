// SPDX-License-Identifier: MIT

mod download_progress;
mod filter_confirm;
mod sidebar;
mod tenxer_hints;
mod tenxer_tab;

use std::{cell::RefCell, path::PathBuf, rc::Rc};

use rune::{Key, Mods, Tx};
use strata_core::model::{EntryKind, FileEntry, Location, MetadataValue};

use super::{
    NAME_KEY, accept,
    options::{ChoiceControl, build_choices, normalize_portal_filters},
    source::{ChooserFileSource, CompiledFilter, chooser_entry_allowed, glob_matches},
};
use crate::{
    App,
    host::offscreen::Offscreen,
    portal::{
        ChooserKind, ChooserRequest, FilterRule, PortalChoice, PortalError, PortalFileFilter,
        SelectedResult, local_uri,
    },
    startup::{self, UiThread},
    test_support::{
        PATIENCE, fixture, in_own_process,
        view::{idle, press},
    },
};

fn file_entry(path: &str, kind: EntryKind) -> FileEntry {
    let pb = PathBuf::from(path);
    let name = pb.file_name().unwrap_or_default().to_os_string();
    FileEntry {
        location: Location::local(&pb),
        thumbnail_path: None,
        native_name: name.clone(),
        display_name: name.to_string_lossy().into_owned(),
        kind,
        size: MetadataValue::Unknown,
        modified_unix_seconds: MetadataValue::Unknown,
        created_unix_seconds: MetadataValue::Unknown,
        recent_unix_seconds: MetadataValue::Unknown,
        mode: MetadataValue::Unknown,
        image_dimensions: MetadataValue::Unknown,
        child_count: MetadataValue::Unknown,
        duration_seconds: MetadataValue::Unknown,
        listable: MetadataValue::Unknown,
        is_hidden: false,
        recent_uri: None,
    }
}

#[test]
fn glob_patterns_match_as_the_portal_spells_them() {
    for (pattern, name, matches) in [
        ("*.rs", "main.rs", true),
        ("*.rs", "main.txt", false),
        ("**.rs", "main.rs", true),
        ("*", "", true),
        ("?", "", false),
        ("report-[0-9]?.csv", "report-1a.csv", true),
        ("report-[!0-9].csv", "report-3.csv", false),
        ("report-[^0-9].csv", "report-x.csv", true),
        ("[a-c]x", "bx", true),
        ("[a-c]x", "dx", false),
        ("[x-]", "-", true),
        ("[]]", "]", true),
        ("[abc", "[abc", true),
        ("[abc", "a", false),
        ("[ü]", "ü", true),
    ] {
        assert_eq!(
            glob_matches(pattern, name),
            matches,
            "{pattern:?} on {name:?}"
        );
    }
}

#[test]
fn glob_and_mime_filters_match_files_and_keep_directories() {
    let png_filter = CompiledFilter::new(PortalFileFilter {
        label: "PNG images".into(),
        rules: vec![FilterRule::MimeType("image/png".into())],
    });
    let png = file_entry("/tmp/photo.png", EntryKind::File);
    let txt = file_entry("/tmp/readme.txt", EntryKind::File);
    let dir = file_entry("/tmp/pictures", EntryKind::Directory);

    assert!(chooser_entry_allowed(Some(&png_filter), false, None, &png));
    assert!(!chooser_entry_allowed(Some(&png_filter), false, None, &txt));
    assert!(chooser_entry_allowed(Some(&png_filter), false, None, &dir));
    assert!(!chooser_entry_allowed(None, true, None, &png));
    assert!(chooser_entry_allowed(
        None,
        false,
        Some(PathBuf::from("/media/usb").as_path()),
        &file_entry("/media/usb/photo.png", EntryKind::File),
    ));
    assert!(!chooser_entry_allowed(
        None,
        false,
        Some(PathBuf::from("/media/usb").as_path()),
        &png,
    ));
}

#[test]
fn portal_filters_and_choices_normalize_initial_selections() {
    let text = PortalFileFilter {
        label: "Text".into(),
        rules: vec![FilterRule::Pattern("*.txt".into())],
    };
    let extra = PortalFileFilter {
        label: "Images".into(),
        rules: vec![FilterRule::MimeType("image/*".into())],
    };
    let (compiled, selected) = normalize_portal_filters(&[text], Some(&extra));
    assert_eq!(compiled.len(), 2);
    assert_eq!(selected, Some(1));

    let choices = build_choices(&[
        PortalChoice {
            id: "ro".into(),
            label: "Read only".into(),
            pairs: Vec::new(),
            initial_selection: "true".into(),
        },
        PortalChoice {
            id: "enc".into(),
            label: "Encoding".into(),
            pairs: vec![
                ("utf8".into(), "UTF-8".into()),
                ("latin1".into(), "ISO-8859-1".into()),
            ],
            initial_selection: "latin1".into(),
        },
    ]);
    assert_eq!(
        choices.iter().map(ChoiceControl::value).collect::<Vec<_>>(),
        vec![
            ("ro".to_owned(), "true".to_owned()),
            ("enc".to_owned(), "latin1".to_owned()),
        ]
    );
}

const MODULE: &str = "chooser::tests";

fn ctrl() -> Mods {
    Mods {
        ctrl: true,
        ..Mods::default()
    }
}

type Chosen = Rc<RefCell<Option<Result<SelectedResult, PortalError>>>>;

struct ChooserRun<'a> {
    name: &'a str,
    browser_mode: &'a str,
    settings_extra: &'a str,
}

fn run_chooser(
    name: &str,
    settings_extra: &str,
    build_request: impl FnOnce(&std::path::Path) -> (ChooserRequest, Option<PathBuf>),
    body: impl FnOnce(Offscreen, Chosen, tempfile::TempDir),
) {
    run_chooser_with(
        ChooserRun {
            name,
            browser_mode: "list",
            settings_extra,
        },
        build_request,
        body,
    );
}

fn run_chooser_with(
    run: ChooserRun<'_>,
    build_request: impl FnOnce(&std::path::Path) -> (ChooserRequest, Option<PathBuf>),
    body: impl FnOnce(Offscreen, Chosen, tempfile::TempDir),
) {
    in_own_process(&format!("{MODULE}::{}", run.name), &[], || {
        let config_file = strata_core::storage::config_directory().join("settings.toml");
        std::fs::create_dir_all(config_file.parent().expect("config dir")).expect("dir");
        std::fs::write(
            config_file,
            format!(
                "mode = \"theme\"\ntheme = \"azure-glow\"\nbrowser_mode = \"{}\"\n{}",
                run.browser_mode, run.settings_extra
            ),
        )
        .expect("settings");
        let settings = startup::load_settings();
        let ui = UiThread::claim().expect("UI thread");
        let folder = fixture();
        let (request, root_limit) = build_request(folder.path());
        let initial = request.initial_directory.clone();
        let chosen: Chosen = Rc::new(RefCell::new(None));
        let slot = chosen.clone();
        let app = App::new_chooser(
            &ui,
            settings,
            (
                request,
                ChooserFileSource::new(root_limit),
                None,
                Box::new(move |res| {
                    *slot.borrow_mut() = Some(res);
                }),
            ),
        );
        let mut host = Offscreen::from_app(ui, app, (1200.0, 800.0));
        host.app().open(Location::local(&initial));
        let listed = host.run_until(PATIENCE, |host| {
            host.app().browser().column_entry_counts(0).is_some()
        });
        assert!(listed, "initial chooser listing");
        idle(&mut host);
        body(host, chosen, folder);
    });
}

fn type_text(host: &mut Offscreen, text: &str) {
    for ch in text.chars() {
        press(host, Key::Text(ch.to_string()), Mods::default());
    }
}

fn chooser_request(
    initial_directory: PathBuf,
    kind: ChooserKind,
    filters: Vec<PortalFileFilter>,
) -> ChooserRequest {
    let current_filter = filters.first().cloned();
    ChooserRequest {
        token: "chooser-search-test".into(),
        title: "Choose".into(),
        accept_label: "Accept".into(),
        modal: true,
        parent: None,
        parent_size_hint: None,
        initial_directory,
        kind,
        filters,
        current_filter,
        choices: Vec::new(),
    }
}

fn search_and_wait(host: &mut Offscreen, query: &str) {
    press(host, Key::Text("k".into()), ctrl());
    assert!(
        host.app().palette.state().is_open(),
        "Ctrl+K opens global search"
    );
    type_text(host, query);
    let settled = host.run_until(PATIENCE, |host| {
        let state = host.app().palette.state();
        !state.busy() && !state.items().is_empty()
    });
    assert!(settled, "global search results arrived for {query:?}");
}

fn wait_revealed(host: &mut Offscreen, folder: &std::path::Path, focused: &str) {
    let target = Location::local(folder);
    let revealed = host.run_until(PATIENCE, |host| {
        !host.app().palette.state().is_open()
            && host.app().browser().active_location() == Some(target.clone())
            && host
                .app()
                .browser()
                .focused_entry()
                .is_some_and(|entry| entry.display_name == focused)
    });
    assert!(revealed, "revealed {focused:?} in {}", folder.display());
}

fn accept_uris(host: &mut Offscreen, chosen: &Chosen) -> Vec<String> {
    host.runtime().update(|app: &mut App, tx: &mut Tx| {
        accept::accept(app, tx);
    });
    assert!(
        host.run_until(PATIENCE, |_| chosen.borrow().is_some()),
        "chooser request finishes"
    );
    chosen
        .borrow()
        .as_ref()
        .expect("result")
        .as_ref()
        .expect("ok")
        .uris
        .clone()
}

#[test]
fn global_search_enters_a_folder_without_submitting_the_save_name() {
    run_chooser(
        "global_search_enters_a_folder_without_submitting_the_save_name",
        "",
        |dir| {
            let kind = ChooserKind::SaveFile {
                current_name: Some("report.md".into()),
            };
            (chooser_request(dir.to_path_buf(), kind, Vec::new()), None)
        },
        |mut host, chosen, _folder| {
            let destination = crate::launch::home_directory().join("report-archive");
            std::fs::create_dir_all(&destination).expect("search destination");

            host.runtime().update(|app: &mut App, tx: &mut Tx| {
                let active = app.chooser.active.as_mut().expect("active chooser");
                active.name.replace_text("new-report.md");
                active.name.focused = true;
                tx.focus(NAME_KEY, true);
            });
            idle(&mut host);

            search_and_wait(&mut host, "report-archive");
            press(&mut host, Key::Enter, Mods::default());
            let navigated = host.run_until(PATIENCE, |host| {
                !host.app().palette.state().is_open()
                    && host.app().browser().active_location() == Some(Location::local(&destination))
            });
            assert!(navigated, "Enter navigates into the folder hit");
            assert!(chosen.borrow().is_none(), "search must not submit");
            assert_eq!(
                host.app()
                    .chooser
                    .active
                    .as_ref()
                    .expect("active")
                    .name
                    .text,
                "new-report.md",
                "entering a folder keeps the edited Save name"
            );

            let expected = local_uri(&destination.join("new-report.md")).expect("uri");
            assert_eq!(accept_uris(&mut host, &chosen), vec![expected]);
        },
    );
}

#[test]
fn global_search_reveals_filtered_file_without_launching_or_submitting() {
    run_chooser(
        "global_search_reveals_filtered_file_without_launching_or_submitting",
        "search_open_files_directly = true\n",
        |dir| {
            let filter = PortalFileFilter {
                label: "Text".into(),
                rules: vec![FilterRule::Pattern("*.txt".into())],
            };
            let kind = ChooserKind::Open {
                directory: false,
                multiple: false,
            };
            (chooser_request(dir.to_path_buf(), kind, vec![filter]), None)
        },
        |mut host, chosen, _folder| {
            let home = crate::launch::home_directory();
            let reports = home.join("reports");
            std::fs::create_dir_all(&reports).expect("reports dir");
            let txt = reports.join("quarterly.txt");
            std::fs::write(&txt, "summary").expect("txt");
            std::fs::write(reports.join("quarterly.png"), "excluded").expect("png");

            host.app_mut()
                .chooser
                .active
                .as_mut()
                .expect("active")
                .filter_open = true;
            press(&mut host, Key::Text("k".into()), ctrl());
            assert!(
                !host.app().palette.state().is_open(),
                "open dropdown blocks Ctrl+K"
            );
            host.app_mut()
                .chooser
                .active
                .as_mut()
                .expect("active")
                .filter_open = false;

            press(&mut host, Key::Text("k".into()), ctrl());
            assert!(host.app().palette.state().is_open(), "Ctrl+K opens palette");
            press(&mut host, Key::Text("k".into()), ctrl());
            assert!(
                !host.app().palette.state().is_open(),
                "Ctrl+K closes palette"
            );
            press(&mut host, Key::Text("k".into()), ctrl());
            press(&mut host, Key::Escape, Mods::default());
            assert!(
                !host.app().palette.state().is_open(),
                "Escape closes only palette"
            );
            assert!(chosen.borrow().is_none(), "Escape keeps chooser open");

            search_and_wait(&mut host, "reports");
            press(
                &mut host,
                Key::Enter,
                Mods {
                    alt: true,
                    ..Mods::default()
                },
            );
            wait_revealed(&mut host, &home, "reports");

            search_and_wait(&mut host, "quarterly");
            let labels: Vec<&str> = host
                .app()
                .palette
                .state()
                .items()
                .iter()
                .map(|item| item.label.as_str())
                .collect();
            assert!(
                labels.contains(&"quarterly.txt"),
                "matching .txt shown: {labels:?}"
            );
            assert!(
                !labels.contains(&"quarterly.png"),
                "non-matching .png excluded: {labels:?}"
            );

            press(&mut host, Key::Enter, Mods::default());
            wait_revealed(&mut host, &reports, "quarterly.txt");
            assert!(
                chosen.borrow().is_none(),
                "reveal must not submit the request"
            );

            let expected = local_uri(&txt).expect("uri");
            assert_eq!(accept_uris(&mut host, &chosen), vec![expected]);
        },
    );
}

#[test]
fn confined_chooser_does_not_open_global_search() {
    run_chooser(
        "confined_chooser_does_not_open_global_search",
        "",
        |dir| {
            let root = dir.canonicalize().expect("canonical root");
            let kind = ChooserKind::Open {
                directory: true,
                multiple: false,
            };
            (chooser_request(root.clone(), kind, Vec::new()), Some(root))
        },
        |mut host, _chosen, _folder| {
            press(&mut host, Key::Text("k".into()), ctrl());
            assert!(
                !host.app().palette.state().is_open(),
                "a device-confined chooser cannot open global search"
            );
        },
    );
}

fn click_node_by_key(host: &mut Offscreen, key: &str) {
    let tree = host.tree();
    let matches = crate::test_support::view::all(&tree, &|node| node["key"] == key);
    let node = matches
        .first()
        .unwrap_or_else(|| panic!("expected node with key {key:?}"));
    let bounds = &node["bounds"];
    let at = |index: usize| bounds[index].as_f64().expect("a bound");
    #[expect(clippy::cast_possible_truncation, reason = "window points")]
    let (x, y) = ((at(0) + at(2) / 2.0) as f32, (at(1) + at(3) / 2.0) as f32);
    let runtime = host.runtime();
    runtime.pointer_move(x, y);
    runtime.pointer_down(x, y);
    runtime.pointer_up(x, y);
    idle(host);
}

#[test]
fn choice_control_selects_duplicate_label_options_by_index() {
    let mut choices = build_choices(&[PortalChoice {
        id: "enc".into(),
        label: "Encoding".into(),
        pairs: vec![
            ("utf8-lf".into(), "Default".into()),
            ("utf8-crlf".into(), "Default".into()),
        ],
        initial_selection: "utf8-lf".into(),
    }]);
    let control = &mut choices[0];
    control.set_open(true);
    control.choose_index(1);
    assert!(!control.is_open());
    assert_eq!(control.value(), ("enc".to_owned(), "utf8-crlf".to_owned()));

    control.set_open(true);
    control.choose_index(99);
    assert!(!control.is_open());
    assert_eq!(
        control.value(),
        ("enc".to_owned(), "utf8-crlf".to_owned()),
        "out-of-bounds index closes the list without corrupting selection"
    );
}

#[test]
fn duplicate_label_filters_and_choices_resolve_by_index_in_ui() {
    let png_filter = PortalFileFilter {
        label: "Images".into(),
        rules: vec![FilterRule::Pattern("*.png".into())],
    };
    let jpg_filter = PortalFileFilter {
        label: "Images".into(),
        rules: vec![FilterRule::Pattern("*.jpg".into())],
    };
    let jpg_expected = jpg_filter.clone();
    run_chooser(
        "duplicate_label_filters_and_choices_resolve_by_index_in_ui",
        "",
        |dir| {
            std::fs::write(dir.join("photo.png"), "png").expect("png");
            std::fs::write(dir.join("photo.jpg"), "jpg").expect("jpg");
            let mut req = chooser_request(
                dir.to_path_buf(),
                ChooserKind::Open {
                    directory: false,
                    multiple: false,
                },
                vec![png_filter, jpg_filter],
            );
            req.choices = vec![PortalChoice {
                id: "format".into(),
                label: "Format".into(),
                pairs: vec![
                    ("fmt-a".into(), "Default".into()),
                    ("fmt-b".into(), "Default".into()),
                ],
                initial_selection: "fmt-a".into(),
            }];
            (req, None)
        },
        |mut host, chosen, folder| {
            // Initially filter 0 (*.png) is active.
            assert_eq!(
                host.app()
                    .chooser
                    .active
                    .as_ref()
                    .expect("active")
                    .filter_selected,
                Some(0)
            );

            // Open the filter dropdown and click the second "Images" option (option1 -> *.jpg).
            click_node_by_key(&mut host, "chooser-filter-trigger");
            assert!(
                host.app()
                    .chooser
                    .active
                    .as_ref()
                    .expect("active")
                    .filter_open
            );
            click_node_by_key(&mut host, "option1");
            assert_eq!(
                host.app()
                    .chooser
                    .active
                    .as_ref()
                    .expect("active")
                    .filter_selected,
                Some(1),
                "clicking second duplicate-label filter must select index 1"
            );
            let switched = host.run_until(PATIENCE, |host| {
                let names = crate::test_support::view::drawn(host);
                names.iter().any(|n| n == "photo.jpg") && !names.iter().any(|n| n == "photo.png")
            });
            assert!(
                switched,
                "selecting second duplicate-label filter must apply its *.jpg rules"
            );

            // Open the choice dropdown and click the second "Default" option (option1 -> fmt-b).
            click_node_by_key(&mut host, "chooser-choice-0-format-trigger");
            click_node_by_key(&mut host, "option1");
            assert_eq!(
                host.app()
                    .chooser
                    .active
                    .as_ref()
                    .expect("active")
                    .selected_choices(),
                vec![("format".to_owned(), "fmt-b".to_owned())],
                "clicking second duplicate-label choice option must select its option id"
            );

            // Select photo.jpg and accept to confirm Portal SelectedResult carries both values.
            host.runtime().update(|app: &mut App, _: &mut Tx| {
                let active = app.chooser.active.as_mut().expect("active");
                active.name.replace_text("photo.jpg");
                active.filename_edited = true;
            });
            idle(&mut host);
            let uris = accept_uris(&mut host, &chosen);
            assert_eq!(
                uris,
                vec![local_uri(&folder.path().join("photo.jpg")).expect("uri")]
            );
            let borrowed = chosen.borrow();
            let result = borrowed.as_ref().expect("result").as_ref().expect("ok");
            assert_eq!(result.current_filter.as_ref(), Some(&jpg_expected));
            assert_eq!(
                result.choices,
                vec![("format".to_owned(), "fmt-b".to_owned())]
            );
        },
    );
}

#[test]
fn chooser_name_field_honors_structural_escape_alias() {
    run_chooser(
        "chooser_name_field_honors_structural_escape_alias",
        "",
        |dir| {
            let root = dir.canonicalize().expect("canonical root");
            let kind = ChooserKind::SaveFile {
                current_name: Some("report.txt".into()),
            };
            (chooser_request(root, kind, Vec::new()), None)
        },
        |mut host, chosen, _folder| {
            use strata_desktop::keys::{Binding, Key as DesktopKey, Map, bindings::ESCAPE};

            host.runtime().update(|app: &mut App, _| {
                crate::shell::saved(app).change(|s| {
                    s.keymap.set_bindings(
                        Map::Default,
                        ESCAPE,
                        vec![
                            Binding::plain(DesktopKey::Escape),
                            Binding::ctrl(DesktopKey::bracketleft),
                        ],
                    );
                });
            });
            idle(&mut host);

            let focus_name = |host: &mut Offscreen| {
                host.runtime().update(|app: &mut App, tx: &mut Tx| {
                    if let Some(active) = app.chooser.active.as_mut() {
                        active.name.focused = true;
                    }
                    tx.focus(super::NAME_KEY, true);
                });
                idle(host);
                assert_eq!(
                    host.runtime().presented_focus_key(),
                    Some(super::NAME_KEY),
                    "chooser name field holds focus"
                );
            };

            focus_name(&mut host);
            press(&mut host, Key::Escape, ctrl());
            assert!(
                chosen.borrow().is_none(),
                "Ctrl+Escape in chooser name field must not cancel the chooser"
            );

            focus_name(&mut host);
            press(&mut host, Key::Text("[".into()), ctrl());
            assert!(
                matches!(chosen.borrow().as_ref(), Some(Err(_))),
                "structural Escape alias in chooser name field cancels the chooser"
            );
        },
    );
}

#[test]
fn arrow_scope_shortcut_is_ignored_in_file_chooser() {
    run_chooser(
        "arrow_scope_shortcut_is_ignored_in_file_chooser",
        "",
        |dir| {
            let kind = ChooserKind::Open {
                directory: false,
                multiple: false,
            };
            (chooser_request(dir.to_path_buf(), kind, Vec::new()), None)
        },
        |mut host, _chosen, _folder| {
            assert!(!crate::shell::preferences(host.app()).arrow_navigation_scoped);
            press(&mut host, Key::Text("\\".into()), ctrl());
            idle(&mut host);
            assert!(
                !crate::shell::preferences(host.app()).arrow_navigation_scoped,
                "Ctrl+\\ must not toggle arrow_navigation_scoped in file chooser mode"
            );
            let config_file = strata_core::storage::config_directory().join("settings.toml");
            let contents = std::fs::read_to_string(config_file).unwrap_or_default();
            assert!(
                !contents.contains("arrow_navigation_scoped = true"),
                "Ctrl+\\ in file chooser must not persist arrow_navigation_scoped to settings.toml"
            );
        },
    );
}

fn focus_entry_in_view(host: &mut Offscreen, path: &std::path::Path) {
    let location = Location::local(path);
    host.runtime().update(move |app: &mut App, tx: &mut Tx| {
        let id = crate::shell::id_of(app, &location);
        let view = crate::shell::shown_view(app).expect("shown view");
        (view.rows.select_only)(app, (0, id), tx);
        crate::shell::publish(app);
        let key = crate::shell::view_focus(app)
            .expect("view focus")
            .to_owned();
        tx.focus(key, true);
    });
    idle(host);
}

fn finish_uris(host: &mut Offscreen, chosen: &Chosen) -> Vec<String> {
    assert!(
        host.run_until(PATIENCE, |_| chosen.borrow().is_some()),
        "chooser request finishes"
    );
    chosen
        .borrow()
        .as_ref()
        .expect("result")
        .as_ref()
        .expect("ok")
        .uris
        .clone()
}

/// Minimal empty ZIP archive (22-byte End of Central Directory record).
const EMPTY_ZIP: &[u8] = b"PK\x05\x06\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0";

#[test]
fn columns_chooser_enter_accepts_archive_while_space_still_previews() {
    run_chooser_with(
        ChooserRun {
            name: "columns_chooser_enter_accepts_archive_while_space_still_previews",
            browser_mode: "columns",
            settings_extra: "single_click_previews = false\n",
        },
        |dir| {
            std::fs::write(dir.join("bundle.zip"), EMPTY_ZIP).expect("zip fixture");
            let kind = ChooserKind::Open {
                directory: false,
                multiple: false,
            };
            (chooser_request(dir.to_path_buf(), kind, Vec::new()), None)
        },
        |mut host, chosen, folder| {
            let archive = folder.path().join("bundle.zip");
            focus_entry_in_view(&mut host, &archive);

            press(&mut host, Key::Text(" ".into()), Mods::default());
            assert_eq!(
                crate::preview::current_entry(host.app()).map(|e| e.display_name.as_str()),
                Some("bundle.zip"),
                "Space still opens archive quick preview in Columns file chooser"
            );
            assert!(
                chosen.borrow().is_none(),
                "Space quick preview must not submit the file chooser"
            );

            press(&mut host, Key::Escape, Mods::default());
            assert!(
                crate::preview::current_entry(host.app()).is_none(),
                "Escape closes the archive preview"
            );
            assert!(
                chosen.borrow().is_none(),
                "Escape closing preview must keep the file chooser open"
            );

            press(&mut host, Key::Enter, Mods::default());
            let expected = local_uri(&archive).expect("uri");
            assert_eq!(
                finish_uris(&mut host, &chosen),
                vec![expected],
                "Enter on a .zip in Columns file chooser accepts the archive file"
            );
            assert!(
                crate::preview::current_entry(host.app()).is_none(),
                "Enter must not open archive preview in Columns file chooser"
            );
        },
    );
}

#[test]
fn columns_chooser_enter_accepts_skill_archive_with_auto_preview_enabled() {
    run_chooser_with(
        ChooserRun {
            name: "columns_chooser_enter_accepts_skill_archive_with_auto_preview_enabled",
            browser_mode: "columns",
            settings_extra: "single_click_previews = true\n",
        },
        |dir| {
            std::fs::write(dir.join("helper.skill"), EMPTY_ZIP).expect("skill fixture");
            let kind = ChooserKind::Open {
                directory: false,
                multiple: false,
            };
            (chooser_request(dir.to_path_buf(), kind, Vec::new()), None)
        },
        |mut host, chosen, folder| {
            let archive = folder.path().join("helper.skill");
            focus_entry_in_view(&mut host, &archive);

            press(&mut host, Key::Enter, Mods::default());
            let expected = local_uri(&archive).expect("uri");
            assert_eq!(
                finish_uris(&mut host, &chosen),
                vec![expected],
                "Enter on a .skill archive in Columns file chooser accepts the file"
            );
            assert!(
                !crate::preview::owns_focus(host.app()),
                "Enter must not move focus into the archive preview"
            );
        },
    );
}

fn focus_name_field(host: &mut Offscreen) {
    host.runtime().update(|app: &mut App, tx: &mut Tx| {
        if let Some(active) = app.chooser.active.as_mut() {
            active.name.focused = true;
        }
        tx.focus(NAME_KEY, true);
    });
    idle(host);
    assert_eq!(
        host.runtime().presented_focus_key(),
        Some(NAME_KEY),
        "chooser Name field holds focus"
    );
}

fn stall_http_server() -> (String, std::sync::mpsc::Sender<()>) {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind loopback");
    let port = listener.local_addr().expect("local addr").port();
    let (stop_tx, stop_rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        if let Ok((_stream, _)) = listener.accept() {
            let _ = stop_rx.recv();
        }
    });
    (format!("http://127.0.0.1:{port}/slow.txt"), stop_tx)
}

fn start_url_download_from_name(
    host: &mut Offscreen,
    url: &str,
) -> std::sync::Arc<std::sync::atomic::AtomicBool> {
    focus_name_field(host);
    host.runtime().update(|app: &mut App, _: &mut Tx| {
        let active = app.chooser.active.as_mut().expect("active chooser");
        active.name.replace_text(url.to_owned());
        active.filename_edited = true;
    });
    idle(host);
    press(host, Key::Enter, Mods::default());
    let cancel = {
        let active = host.app().chooser.active.as_ref().expect("active chooser");
        assert!(
            active.download_in_progress(),
            "Enter on http:// URL in Name starts a download"
        );
        assert!(active.download_progress.is_some());
        assert!(!active.accept_sensitive);
        active
            .download_cancel
            .clone()
            .expect("download cancel flag")
    };
    assert_eq!(
        host.runtime().presented_focus_key(),
        Some(NAME_KEY),
        "Name stays focused while download is in progress"
    );
    cancel
}

#[test]
fn escape_in_name_dismisses_overlays_and_download_before_cancelling() {
    run_chooser(
        "escape_in_name_dismisses_overlays_and_download_before_cancelling",
        "single_click_previews = false\n",
        |dir| {
            std::fs::write(dir.join("note.txt"), "hello").expect("note fixture");
            let filter = PortalFileFilter {
                label: "Text".into(),
                rules: vec![FilterRule::Pattern("*.txt".into())],
            };
            let kind = ChooserKind::Open {
                directory: false,
                multiple: false,
            };
            (chooser_request(dir.to_path_buf(), kind, vec![filter]), None)
        },
        |mut host, chosen, folder| {
            // 1. Open filter dropdown while Name has focus: Escape closes dropdown only.
            focus_name_field(&mut host);
            host.app_mut()
                .chooser
                .active
                .as_mut()
                .expect("active")
                .filter_open = true;
            press(&mut host, Key::Escape, Mods::default());
            assert!(
                !host
                    .app()
                    .chooser
                    .active
                    .as_ref()
                    .expect("active")
                    .filter_open,
                "Escape in Name closes open filter dropdown"
            );
            assert!(
                chosen.borrow().is_none(),
                "dismissing dropdown keeps chooser open"
            );

            // 2. Open quick preview while Name has focus: Escape closes preview only.
            let note = folder.path().join("note.txt");
            focus_entry_in_view(&mut host, &note);
            press(&mut host, Key::Text(" ".into()), Mods::default());
            assert!(
                crate::preview::current_entry(host.app()).is_some(),
                "Space opens quick preview"
            );
            focus_name_field(&mut host);
            press(&mut host, Key::Escape, Mods::default());
            assert!(
                crate::preview::current_entry(host.app()).is_none(),
                "Escape in Name closes quick preview"
            );
            assert!(
                chosen.borrow().is_none(),
                "closing preview keeps chooser open"
            );

            // 3. Active URL download while Name has focus: Escape stops download only.
            let (url, stop_server) = stall_http_server();
            let cancel_flag = start_url_download_from_name(&mut host, &url);
            press(&mut host, Key::Escape, Mods::default());
            assert!(
                cancel_flag.load(std::sync::atomic::Ordering::SeqCst),
                "Escape in Name signals active download cancellation"
            );
            let active = host.app().chooser.active.as_ref().expect("active");
            assert!(!active.download_in_progress());
            assert!(active.download_progress.is_none());
            assert!(active.accept_sensitive);
            assert!(active.completion.is_some());
            assert!(
                chosen.borrow().is_none(),
                "cancelling download keeps chooser open"
            );
            drop(stop_server);

            // 4. With no overlay or download left, Escape in Name cancels the chooser.
            focus_name_field(&mut host);
            press(&mut host, Key::Escape, Mods::default());
            assert!(
                matches!(
                    chosen.borrow().as_ref(),
                    Some(Err(PortalError::Cancelled(_)))
                ),
                "Escape in Name cancels chooser once nothing remains to dismiss"
            );
        },
    );
}

#[test]
fn escape_in_tenxer_mode_leaves_name_and_cancels_download_before_closing() {
    run_chooser(
        "escape_in_tenxer_mode_leaves_name_and_cancels_download_before_closing",
        "tenxer_mode = true\n",
        |dir| {
            let filter = PortalFileFilter {
                label: "Text".into(),
                rules: vec![FilterRule::Pattern("*.txt".into())],
            };
            let kind = ChooserKind::Open {
                directory: false,
                multiple: false,
            };
            (chooser_request(dir.to_path_buf(), kind, vec![filter]), None)
        },
        |mut host, chosen, _folder| {
            let (url, stop_server) = stall_http_server();
            let cancel_flag = start_url_download_from_name(&mut host, &url);

            // 1. Open dropdown while Name has focus: Escape closes dropdown first.
            host.app_mut()
                .chooser
                .active
                .as_mut()
                .expect("active")
                .filter_open = true;
            press(&mut host, Key::Escape, Mods::default());
            let active = host.app().chooser.active.as_ref().expect("active");
            assert!(!active.filter_open, "Escape closes dropdown first");
            assert!(
                active.name.focused,
                "Name remains focused after dropdown dismiss"
            );
            assert!(active.download_in_progress());
            assert!(chosen.borrow().is_none());

            // 2. Escape in Name leaves Name for the listing without cancelling download or chooser.
            press(&mut host, Key::Escape, Mods::default());
            let view_key = crate::shell::view_focus(host.app());
            assert_eq!(
                host.runtime().presented_focus_key(),
                view_key,
                "focus moves to the listing"
            );
            let active = host.app().chooser.active.as_ref().expect("active");
            assert!(!active.name.focused, "Escape in 10xer mode leaves Name");
            assert!(active.download_in_progress());
            assert!(chosen.borrow().is_none());

            // 3. Escape in listing cancels the active download and keeps chooser open.
            press(&mut host, Key::Escape, Mods::default());
            assert!(cancel_flag.load(std::sync::atomic::Ordering::SeqCst));
            let active = host.app().chooser.active.as_ref().expect("active");
            assert!(!active.download_in_progress());
            assert!(active.accept_sensitive);
            assert!(active.completion.is_some());
            assert!(chosen.borrow().is_none());
            drop(stop_server);

            // 4. Final Escape in listing cancels the chooser request.
            press(&mut host, Key::Escape, Mods::default());
            assert!(
                matches!(
                    chosen.borrow().as_ref(),
                    Some(Err(PortalError::Cancelled(_)))
                ),
                "final Escape in listing cancels chooser"
            );
        },
    );
}

const CHANGED_TRY_AGAIN: &str = "The name or filter changed. Press Open to try again.";

struct BlockedImageJob {
    cancel_flag: std::sync::Arc<std::sync::atomic::AtomicBool>,
    release: std::sync::mpsc::Sender<()>,
    worker_saw_cancelled: std::sync::Arc<std::sync::atomic::AtomicBool>,
    worker_done: std::sync::Arc<std::sync::atomic::AtomicBool>,
    callback_ran: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

fn image_conversion_request(dir: &std::path::Path) -> (ChooserRequest, Option<PathBuf>) {
    std::fs::write(dir.join("converted.png"), "png").expect("png fixture");
    let png_filter = PortalFileFilter {
        label: "PNG images".into(),
        rules: vec![FilterRule::Pattern("*.png".into())],
    };
    let all_filter = PortalFileFilter {
        label: "All files".into(),
        rules: vec![FilterRule::Pattern("*".into())],
    };
    let kind = ChooserKind::Open {
        directory: false,
        multiple: false,
    };
    (
        chooser_request(dir.to_path_buf(), kind, vec![png_filter, all_filter]),
        None,
    )
}

fn start_blocked_image_job(host: &mut Offscreen, output_path: PathBuf) -> BlockedImageJob {
    use std::sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    };

    let (release, wait_rx) = std::sync::mpsc::channel();
    let worker_saw_cancelled = Arc::new(AtomicBool::new(false));
    let worker_done = Arc::new(AtomicBool::new(false));
    let callback_ran = Arc::new(AtomicBool::new(false));

    let saw = worker_saw_cancelled.clone();
    let done_flag = worker_done.clone();
    let ran = callback_ran.clone();
    host.runtime().update(move |app: &mut App, _: &mut Tx| {
        super::image_conversion::image_job(
            app,
            "Converting to PNG…",
            move |cancelled| {
                let _ = wait_rx.recv();
                saw.store(cancelled.is_cancelled(), Ordering::SeqCst);
                done_flag.store(true, Ordering::SeqCst);
                Ok(output_path)
            },
            move |app, path, tx| {
                ran.store(true, Ordering::SeqCst);
                super::download::finish_remote(app, path, tx);
            },
        );
    });
    idle(host);

    let cancel_flag = {
        let active = host.app().chooser.active.as_ref().expect("active chooser");
        assert!(active.download_in_progress(), "image job is in progress");
        assert!(active.download_progress.is_some());
        assert!(!active.accept_sensitive);
        assert!(active.error.is_none());
        active.download_cancel.clone().expect("cancel flag")
    };
    assert!(!cancel_flag.load(Ordering::SeqCst));

    BlockedImageJob {
        cancel_flag,
        release,
        worker_saw_cancelled,
        worker_done,
        callback_ran,
    }
}

fn assert_image_job_cancelled_immediately(
    host: &mut Offscreen,
    chosen: &Chosen,
    job: &BlockedImageJob,
) {
    use std::sync::atomic::Ordering;

    assert!(
        job.cancel_flag.load(Ordering::SeqCst),
        "image job cancellation flag must flip immediately without unblocking the worker"
    );
    let active = host.app().chooser.active.as_ref().expect("active chooser");
    assert!(!active.download_in_progress());
    assert!(active.download_progress.is_none());
    assert!(active.accept_sensitive);
    assert_eq!(active.error.as_deref(), Some(CHANGED_TRY_AGAIN));
    assert!(chosen.borrow().is_none());

    let tree = host.tree();
    assert!(
        !crate::test_support::view::all(&tree, &|node| node["key"] == "chooser-error").is_empty(),
        "footer error alert renders immediately"
    );
    assert!(
        crate::test_support::view::all(&tree, &|node| node["key"] == "chooser-download").is_empty(),
        "image progress widget clears immediately"
    );
}

fn release_cancelled_worker_and_assert_ignored(
    host: &mut Offscreen,
    chosen: &Chosen,
    job: BlockedImageJob,
) {
    use std::{sync::atomic::Ordering, time::Duration};

    job.release.send(()).expect("unblock worker");
    assert!(
        host.run_until(PATIENCE, |_| job.worker_done.load(Ordering::SeqCst)),
        "worker thread exited"
    );
    // Pump past multiple 40 ms poll ticks so any stale callback would have fired.
    host.run_until(Duration::from_millis(120), |_| false);
    idle(host);

    assert!(
        job.worker_saw_cancelled.load(Ordering::SeqCst),
        "worker observed cancellation flag"
    );
    assert!(
        !job.callback_ran.load(Ordering::SeqCst),
        "cancelled worker completion must not invoke callback"
    );
    assert!(
        chosen.borrow().is_none(),
        "late cancelled worker must not accept chooser"
    );
    let active = host.app().chooser.active.as_ref().expect("active chooser");
    assert_eq!(
        active.error.as_deref(),
        Some(CHANGED_TRY_AGAIN),
        "late cancelled worker must not overwrite chooser error"
    );
    assert!(active.accept_sensitive);
    assert!(!active.download_in_progress());
}

#[test]
fn editing_name_during_image_job_cancels_immediately_and_ignores_late_worker() {
    run_chooser(
        "editing_name_during_image_job_cancels_immediately_and_ignores_late_worker",
        "",
        image_conversion_request,
        |mut host, chosen, folder| {
            focus_name_field(&mut host);
            host.runtime().update(|app: &mut App, _: &mut Tx| {
                let active = app.chooser.active.as_mut().expect("active");
                active.name.replace_text("https://example.com/photo.jpg");
                active.filename_edited = true;
            });
            idle(&mut host);

            let job = start_blocked_image_job(&mut host, folder.path().join("converted.png"));

            // Edit Name while the worker is still blocked.
            press(&mut host, Key::Backspace, Mods::default());
            assert_image_job_cancelled_immediately(&mut host, &chosen, &job);

            release_cancelled_worker_and_assert_ignored(&mut host, &chosen, job);
        },
    );
}

#[test]
fn switching_filter_during_image_job_cancels_immediately_and_ignores_late_worker() {
    run_chooser(
        "switching_filter_during_image_job_cancels_immediately_and_ignores_late_worker",
        "",
        image_conversion_request,
        |mut host, chosen, folder| {
            host.runtime().update(|app: &mut App, _: &mut Tx| {
                let active = app.chooser.active.as_mut().expect("active");
                active.name.replace_text("https://example.com/photo.jpg");
                active.filename_edited = true;
            });
            idle(&mut host);

            let job = start_blocked_image_job(&mut host, folder.path().join("converted.png"));

            // Switch from filter 0 (*.png) to filter 1 (*) while the worker is still blocked.
            click_node_by_key(&mut host, "chooser-filter-trigger");
            click_node_by_key(&mut host, "option1");
            assert_eq!(
                host.app()
                    .chooser
                    .active
                    .as_ref()
                    .expect("active")
                    .filter_selected,
                Some(1)
            );
            assert_image_job_cancelled_immediately(&mut host, &chosen, &job);

            release_cancelled_worker_and_assert_ignored(&mut host, &chosen, job);
        },
    );
}

#[test]
fn unchanged_filter_or_name_keeps_running_image_job_and_url_download_intact() {
    run_chooser(
        "unchanged_filter_or_name_keeps_running_image_job_and_url_download_intact",
        "",
        image_conversion_request,
        |mut host, chosen, folder| {
            use std::sync::atomic::Ordering;

            // 1. Editing Name or switching filter must not cancel a remote URL download.
            let (url, stop_server) = stall_http_server();
            let dl_cancel = start_url_download_from_name(&mut host, &url);
            press(&mut host, Key::Backspace, Mods::default());
            assert!(
                !dl_cancel.load(Ordering::SeqCst),
                "editing Name must not cancel a remote URL download"
            );
            click_node_by_key(&mut host, "chooser-filter-trigger");
            click_node_by_key(&mut host, "option1");
            assert!(
                !dl_cancel.load(Ordering::SeqCst),
                "switching filter must not cancel a remote URL download"
            );
            let active = host.app().chooser.active.as_ref().expect("active");
            assert!(active.download_in_progress());
            assert!(active.error.is_none());

            host.runtime().update(|app: &mut App, _: &mut Tx| {
                if let Some(active) = app.chooser.active.as_mut() {
                    active.cancel_download();
                }
            });
            idle(&mut host);
            drop(stop_server);

            // Switch back to filter 0 (*.png) and start an image job.
            click_node_by_key(&mut host, "chooser-filter-trigger");
            click_node_by_key(&mut host, "option0");
            host.runtime().update(|app: &mut App, _: &mut Tx| {
                let active = app.chooser.active.as_mut().expect("active");
                active.name.replace_text("https://example.com/photo.jpg");
                active.filename_edited = true;
            });
            idle(&mut host);

            let output = folder.path().join("converted.png");
            let job = start_blocked_image_job(&mut host, output.clone());

            // 2. Re-selecting the already active filter must not cancel the image job.
            click_node_by_key(&mut host, "chooser-filter-trigger");
            click_node_by_key(&mut host, "option0");
            assert!(
                !job.cancel_flag.load(Ordering::SeqCst),
                "re-selecting the already active filter must not cancel the image job"
            );
            let active = host.app().chooser.active.as_ref().expect("active");
            assert!(active.download_in_progress());
            assert!(active.download_progress.is_some());
            assert!(!active.accept_sensitive);
            assert!(active.error.is_none());

            // 3. No-op Name notification with unchanged text must not cancel the image job.
            host.runtime().update(|app: &mut App, _: &mut Tx| {
                super::state::name_changed(app);
            });
            idle(&mut host);
            assert!(
                !job.cancel_flag.load(Ordering::SeqCst),
                "no-op Name notification with unchanged text must not cancel the image job"
            );
            let active = host.app().chooser.active.as_ref().expect("active");
            assert!(active.download_in_progress());
            assert!(active.download_progress.is_some());
            assert!(!active.accept_sensitive);
            assert!(active.error.is_none());

            // 4. Unblocking that still-active image job completes normally.
            job.release.send(()).expect("unblock job");
            let expected = local_uri(&output).expect("uri");
            assert_eq!(finish_uris(&mut host, &chosen), vec![expected]);
            assert!(job.callback_ran.load(Ordering::SeqCst));
            assert!(!job.worker_saw_cancelled.load(Ordering::SeqCst));
        },
    );
}

#[test]
fn structural_aliases_work_in_chooser_list_dropdown_modal_and_name_field() {
    let png_filter = PortalFileFilter {
        label: "PNG".into(),
        rules: vec![FilterRule::Pattern("*.png".into())],
    };
    let all_filter = PortalFileFilter {
        label: "All".into(),
        rules: vec![FilterRule::Pattern("*".into())],
    };
    run_chooser(
        "structural_aliases_work_in_chooser_list_dropdown_modal_and_name_field",
        "",
        |dir| {
            std::fs::write(dir.join("alpha.png"), "a").expect("alpha");
            std::fs::write(dir.join("beta.png"), "b").expect("beta");
            let req = chooser_request(
                dir.to_path_buf(),
                ChooserKind::SaveFile {
                    current_name: Some("report.png".into()),
                },
                vec![png_filter, all_filter],
            );
            (req, None)
        },
        |mut host, chosen, _folder| {
            use strata_desktop::keys::{
                Binding, Key as DesktopKey, Map,
                bindings::{DOWN, ENTER, ESCAPE, FOCUS_NEXT},
            };

            host.runtime().update(|app: &mut App, _| {
                crate::shell::saved(app).change(|settings| {
                    settings.keymap.set_bindings(
                        Map::Default,
                        ESCAPE,
                        vec![
                            Binding::plain(DesktopKey::Escape),
                            Binding::ctrl(DesktopKey::bracketleft),
                        ],
                    );
                    settings.keymap.set_bindings(
                        Map::Default,
                        DOWN,
                        vec![
                            Binding::plain(DesktopKey::Down),
                            Binding::plain(DesktopKey::j),
                            Binding::ctrl(DesktopKey::j),
                        ],
                    );
                    settings.keymap.set_bindings(
                        Map::Default,
                        FOCUS_NEXT,
                        vec![
                            Binding::plain(DesktopKey::Tab),
                            Binding::plain(DesktopKey::F7),
                        ],
                    );
                    settings.keymap.set_bindings(
                        Map::Default,
                        ENTER,
                        vec![
                            Binding::plain(DesktopKey::Return),
                            Binding::plain(DesktopKey::o),
                        ],
                    );
                });
            });
            idle(&mut host);

            // Plain printable aliases ('o', 'j') type into the SaveFile Name field rather than submitting.
            host.runtime().update(|app: &mut App, tx: &mut Tx| {
                if let Some(active) = app.chooser.active.as_mut() {
                    active.name.replace_text("");
                    active.name.focused = true;
                }
                tx.focus(super::NAME_KEY, true);
            });
            idle(&mut host);
            press(&mut host, Key::Text("o".into()), Mods::default());
            press(&mut host, Key::Text("j".into()), Mods::default());
            assert_eq!(
                host.app()
                    .chooser
                    .active
                    .as_ref()
                    .expect("active")
                    .name
                    .text,
                "oj",
                "plain aliases type literally into chooser Name field"
            );
            assert!(
                chosen.borrow().is_none(),
                "plain 'o' must not submit chooser"
            );

            // Ctrl+J (down alias) navigates the chooser file list.
            host.runtime().update(|app: &mut App, tx: &mut Tx| {
                if let Some(active) = app.chooser.active.as_mut() {
                    active.name.focused = false;
                }
                let view = crate::shell::view_focus(app).expect("view").to_owned();
                tx.focus(view, true);
            });
            idle(&mut host);
            press(&mut host, Key::Home, Mods::default());
            let first = host
                .app()
                .browser()
                .selected_entries()
                .into_iter()
                .map(|e| e.display_name)
                .collect::<Vec<_>>();
            assert_eq!(first.len(), 1, "Home selects the first chooser entry");
            press(&mut host, Key::Command('j'), ctrl());
            let second = host
                .app()
                .browser()
                .selected_entries()
                .into_iter()
                .map(|e| e.display_name)
                .collect::<Vec<_>>();
            assert_eq!(second.len(), 1, "Ctrl+J selects one chooser entry");
            assert_ne!(
                second, first,
                "Ctrl+J moves selection to the next item in chooser file list"
            );

            // Open the chooser filter dropdown modal (chooser/select.rs), navigate with Ctrl+J,
            // and dismiss ONLY the dropdown modal with Ctrl+[ (chooser stays open!).
            click_node_by_key(&mut host, "chooser-filter-trigger");
            assert!(
                host.app()
                    .chooser
                    .active
                    .as_ref()
                    .expect("active")
                    .filter_open,
                "filter dropdown modal opened"
            );
            // After a pointer click, the first Down shows the highlight on option0 and the next moves to option1.
            let before_opt = host.runtime().presented_focus_key().map(str::to_owned);
            press(&mut host, Key::Command('j'), ctrl());
            press(&mut host, Key::Command('j'), ctrl());
            let after_opt = host.runtime().presented_focus_key().map(str::to_owned);
            assert_ne!(
                after_opt, before_opt,
                "Ctrl+J navigates options inside chooser select modal"
            );

            press(&mut host, Key::Command('['), ctrl());
            assert!(
                !host
                    .app()
                    .chooser
                    .active
                    .as_ref()
                    .expect("active")
                    .filter_open,
                "Ctrl+[ dismissed chooser select dropdown modal"
            );
            assert!(
                chosen.borrow().is_none(),
                "dismissing select modal with Ctrl+[ keeps chooser open"
            );

            // F7 (focus_next) moves focus in chooser.
            let before_tab = host.runtime().presented_focus_key().map(str::to_owned);
            press(&mut host, Key::Function(7), Mods::default());
            assert_ne!(
                host.runtime().presented_focus_key().map(str::to_owned),
                before_tab,
                "F7 moves focus in chooser"
            );

            // A second Ctrl+[ cancels the chooser itself.
            press(&mut host, Key::Command('['), ctrl());
            assert!(
                matches!(chosen.borrow().as_ref(), Some(Err(_))),
                "Ctrl+[ cancels the chooser when no modal dropdown is open"
            );
        },
    );
}

#[test]
fn open_chooser_filter_select_dismisses_and_scrolls_listing_on_outside_wheel() {
    let all_filter = PortalFileFilter {
        label: "All files".into(),
        rules: vec![FilterRule::Pattern("*".into())],
    };
    let txt_filter = PortalFileFilter {
        label: "Text files".into(),
        rules: vec![FilterRule::Pattern("*.txt".into())],
    };
    run_chooser(
        "open_chooser_filter_select_dismisses_and_scrolls_listing_on_outside_wheel",
        "",
        |dir| {
            for i in 0..80 {
                std::fs::write(dir.join(format!("item-{i:03}.txt")), "x").expect("file");
            }
            let req = chooser_request(
                dir.to_path_buf(),
                ChooserKind::Open {
                    directory: false,
                    multiple: false,
                },
                vec![all_filter, txt_filter],
            );
            (req, None)
        },
        |mut host, _chosen, _folder| {
            click_node_by_key(&mut host, "chooser-filter-trigger");
            assert!(
                host.app()
                    .chooser
                    .active
                    .as_ref()
                    .expect("active")
                    .filter_open,
                "filter select modal opened"
            );

            let listing = host
                .runtime()
                .elements()
                .into_iter()
                .find(|e| e.key.as_deref() == Some("list"))
                .expect("chooser list viewport");
            let (lx, ly) = (
                listing.rect[0] + listing.rect[2] * 0.5,
                listing.rect[1] + 60.0,
            );
            assert_eq!(
                host.app().list.single.pane.collection().scroll_offset(),
                0.0
            );

            host.runtime().wheel_xy(lx, ly, 0.0, -180.0);
            idle(&mut host);

            assert!(
                !host
                    .app()
                    .chooser
                    .active
                    .as_ref()
                    .expect("active")
                    .filter_open,
                "outside wheel over listing must dismiss chooser filter select"
            );
            assert!(
                host.app().list.single.pane.collection().scroll_offset() > 0.0,
                "outside wheel over listing must forward and scroll the chooser file list"
            );
        },
    );
}
