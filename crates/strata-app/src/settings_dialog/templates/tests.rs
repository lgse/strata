// SPDX-License-Identifier: MIT

use std::{
    fs,
    path::{Path, PathBuf},
    rc::Rc,
    time::Duration,
};

use rune::{Key, Mods};
use serde_json::Value;
use strata_components::contract::Rect;
use strata_core::{i18n::tr, model::Location};
use strata_desktop::services::templates::{TemplateCatalog, add_template};

use super::{ADD_KEY, BROWSE_KEY, EMPTY_KEY, ERROR_KEY, INPUT_KEY, expand_home};
use crate::{
    host::offscreen::Offscreen,
    menus::{self, Request},
    settings_dialog::tests::{click, press, type_text},
    shell,
    test_support::{
        PATIENCE, fixture, hosted,
        view::{self, idle},
    },
};

const TOGGLE_KEY: &str = "settings-switch-document-templates";

/// Well past the catalog's rescan delay, well short of anything else waking the window.
const SOON: Duration = Duration::from_secs(5);

fn shown(host: &Offscreen, key: &str) -> bool {
    !view::all(&host.tree(), &|n| n["key"] == key).is_empty()
}

fn names_shown(host: &Offscreen, name: &str) -> bool {
    !view::all(&host.tree(), &|n: &Value| n["name"] == name).is_empty()
}

fn stored(dir: &Path) -> Vec<String> {
    let mut names: Vec<_> = fs::read_dir(dir)
        .map(|entries| {
            entries
                .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default();
    names.sort();
    names
}

/// Types `path` into the template field and adds it with Enter.
fn enter_path(host: &mut Offscreen, path: &Path) {
    click(host, INPUT_KEY);
    let path = path.to_string_lossy().into_owned();
    host.runtime().update(move |app, _| {
        app.settings_dialog.templates.input.replace_text(path);
    });
    press(host, Key::Enter, Mods::default());
}

fn error_text(host: &mut Offscreen) -> Option<String> {
    host.run_until(PATIENCE, |h| shown(h, ERROR_KEY));
    view::all(&host.tree(), &|n| n["key"] == ERROR_KEY)
        .first()
        .map(|node| view::text(node, "name"))
}

/// The labels under New Document in the folder's right-click menu.
fn new_document_labels(host: &mut Offscreen) -> Vec<String> {
    host.runtime().update(|app, tx| {
        let request = Request {
            depth: 0,
            entry: None,
            anchor: Rect::new(20.0, 20.0, 0.0, 0.0),
        };
        menus::open(app, request, tx);
    });
    idle(host);
    let model = host.app().menu.state.model().expect("an open menu").clone();
    host.runtime().update(|app, _| {
        app.menu.state.close();
    });
    idle(host);
    model
        .sections
        .iter()
        .flat_map(|section| section.items.iter())
        .filter(|item| &*item.action == "new-document")
        .flat_map(|item| item.submenu.iter().flatten())
        .flat_map(|section| section.items.iter().map(|item| item.label.clone()))
        .collect()
}

/// Searches Settings for the Templates section; the query outlives closing Settings.
fn find_templates(host: &mut Offscreen) {
    if host.app().settings_dialog.search.query() != "template" {
        click(host, "settings-search-field");
        type_text(host, "template");
    }
    assert!(host.run_until(PATIENCE, |h| shown(h, TOGGLE_KEY)));
}

#[test]
fn a_leading_tilde_stands_for_home() {
    let home = Path::new("/home/ada");
    for (raw, expanded) in [
        ("~", "/home/ada"),
        ("~/Documents/Report.docx", "/home/ada/Documents/Report.docx"),
        ("/srv/Report.docx", "/srv/Report.docx"),
        ("~ada/Report.docx", "~ada/Report.docx"),
        ("Report~.docx", "Report~.docx"),
    ] {
        assert_eq!(expand_home(raw, home), PathBuf::from(expanded), "{raw:?}");
    }
}

#[test]
fn templates_editor_adds_copies_refuses_non_files_removes_and_follows_the_store() {
    hosted(
        "settings_dialog::templates::tests",
        "templates_editor_adds_copies_refuses_non_files_removes_and_follows_the_store",
        |mut host| {
            let (folder, home, sources) = (
                fixture(),
                tempfile::tempdir().unwrap(),
                tempfile::tempdir().unwrap(),
            );
            let store = home.path().join("templates");
            let report = sources.path().join("Report.docx");
            fs::write(&report, b"styled report").unwrap();
            let catalog = TemplateCatalog::new(Some(store.clone()));
            host.runtime()
                .update(move |app, _| app.menu.catalog = catalog);
            host.app().open(Location::local(folder.path()));
            assert!(host.run_until(PATIENCE, |h| {
                h.app().browser().column_entry_counts(0).is_some()
            }));
            idle(&mut host);

            // Templates start off: Settings offers only the switch.
            click(&mut host, "header-settings");
            find_templates(&mut host);
            assert!(!shell::preferences(host.app()).document_templates);
            assert!(host.run_until(PATIENCE, |h| shown(h, TOGGLE_KEY)));
            assert!(!shown(&host, INPUT_KEY));
            click(&mut host, TOGGLE_KEY);
            assert!(host.run_until(PATIENCE, |h| shown(h, EMPTY_KEY)));

            // A folder or a missing file is refused and stores nothing.
            for refused in [
                sources.path().to_path_buf(),
                sources.path().join("Gone.odt"),
            ] {
                enter_path(&mut host, &refused);
                assert_eq!(error_text(&mut host), Some(tr("This path is not a file.")));
                assert!(stored(&store).is_empty() && shown(&host, EMPTY_KEY));
            }

            // Adding keeps a copy under the file's own name, lists it, and clears the field.
            enter_path(&mut host, &report);
            assert!(
                host.run_until(PATIENCE, |h| names_shown(h, "Report.docx")),
                "the added template was not listed"
            );
            assert!(!shown(&host, ERROR_KEY));
            assert!(host.app().settings_dialog.templates.input.text.is_empty());
            assert_eq!(stored(&store), ["Report.docx"]);
            fs::write(&report, b"edited later").unwrap();
            assert_eq!(
                fs::read(store.join("Report.docx")).unwrap(),
                b"styled report"
            );

            // A template stored by another window is listed soon after, without other input.
            add_template(&store, &report).unwrap();
            assert!(
                host.run_until(SOON, |h| names_shown(h, "Report (1).docx")),
                "a template added elsewhere was not listed"
            );

            // Removing deletes the stored copy and drops its row.
            click(&mut host, "settings-template-remove-1");
            assert!(host.run_until(PATIENCE, |h| !names_shown(h, "Report (1).docx")));
            assert_eq!(stored(&store), ["Report.docx"]);

            // Browse puts the chosen file's path in the field, and Add stores it.
            let letter = sources.path().join("Letter.odt");
            fs::write(&letter, b"dear sir").unwrap();
            let picked = letter.clone();
            host.app_mut().settings_dialog.folder_picker =
                Some(Rc::new(move |_| Ok(Some(picked.clone()))));
            click(&mut host, BROWSE_KEY);
            let typed = letter.to_string_lossy().into_owned();
            assert!(
                host.run_until(PATIENCE, |h| h.app().settings_dialog.templates.input.text
                    == typed),
                "the chosen file did not fill the field"
            );
            click(&mut host, ADD_KEY);
            assert!(host.run_until(PATIENCE, |h| names_shown(h, "Letter.odt")));
            assert_eq!(stored(&store), ["Letter.odt", "Report.docx"]);

            // The menu offers what Settings lists.
            press(&mut host, Key::Escape, Mods::default());
            press(&mut host, Key::Escape, Mods::default());
            assert!(!host.app().settings_dialog.is_open());
            assert_eq!(
                new_document_labels(&mut host),
                ["Letter.odt", "Report.docx"]
            );

            // Turning templates off hides the editor and New Document, and keeps the store.
            for enabled in [false, true] {
                click(&mut host, "header-settings");
                find_templates(&mut host);
                click(&mut host, TOGGLE_KEY);
                assert!(host.run_until(PATIENCE, |h| {
                    shell::preferences(h.app()).document_templates == enabled
                        && shown(h, INPUT_KEY) == enabled
                }));
                assert!(shown(&host, TOGGLE_KEY));
                press(&mut host, Key::Escape, Mods::default());
                press(&mut host, Key::Escape, Mods::default());
                let expected: &[&str] = if enabled {
                    &["Letter.odt", "Report.docx"]
                } else {
                    &[]
                };
                assert_eq!(new_document_labels(&mut host), expected);
                assert_eq!(stored(&store), ["Letter.odt", "Report.docx"]);
            }
        },
    );
}
