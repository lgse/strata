// SPDX-License-Identifier: MIT

use std::{fs, path::Path};

use strata_components::{
    context_menu::{Item, MenuIntent, MenuModel},
    contract::{EntryId, Rect},
};
use strata_core::model::Location;
use strata_desktop::services::templates::{TemplateCatalog, add_template};

use super::{Request, id_of, items};
use crate::{
    host::offscreen::Offscreen,
    test_support::{
        PATIENCE, fixture, hosted,
        view::{field, idle},
    },
};

fn open_menu(h: &mut Offscreen, entry: Option<EntryId>) {
    h.runtime().update(move |app, tx| {
        crate::menus::open(
            app,
            Request {
                depth: 0,
                entry,
                anchor: Rect::new(20.0, 20.0, 0.0, 0.0),
            },
            tx,
        )
    });
    while h.turn() {}
}

fn new_document(m: &MenuModel) -> Option<&Item> {
    items(m).find(|i| &*i.action == "new-document")
}

fn labels(item: &Item) -> Vec<&str> {
    item.submenu.as_ref().map_or_else(Vec::new, |sections| {
        sections
            .iter()
            .flat_map(|s| s.items.iter().map(|i| i.label.as_str()))
            .collect()
    })
}

fn child<'a>(item: &'a Item, label: &str) -> &'a Item {
    item.submenu
        .iter()
        .flatten()
        .flat_map(|s| s.items.iter())
        .find(|i| i.label == label)
        .unwrap_or_else(|| panic!("no {label:?} in {:?}", labels(item)))
}

/// Chooses the template labelled `label` the way a click on the open menu does.
fn choose(h: &mut Offscreen, label: &str) {
    let model = h.app().menu.state.model().expect("an open menu").clone();
    let action = child(new_document(&model).expect("New Document"), label)
        .action
        .clone();
    h.runtime().update(move |app, tx| {
        let target = app.menu.state.close().expect("an open menu");
        super::super::chosen(app, MenuIntent::Activate { target, action }, tx);
    });
    idle(h);
}

fn renaming(h: &mut Offscreen, name: &str) {
    assert!(
        h.run_until(PATIENCE, |h| field(h).is_some_and(|(v, f)| f && v == name)),
        "expected the inline rename on {name:?}, got {:?}",
        field(h)
    );
    h.runtime().update(crate::rename::cancel);
    idle(h);
}

fn use_templates(h: &mut Offscreen, dir: Option<&Path>) {
    let catalog = TemplateCatalog::new(dir.map(Path::to_path_buf));
    h.runtime().update(move |app, _| app.menu.catalog = catalog);
}

#[test]
fn new_document_lists_templates_and_creates_named_copies() {
    hosted(
        "menus::tests::templates",
        "new_document_lists_templates_and_creates_named_copies",
        |mut host| {
            let (folder, store, sources) = (
                fixture(),
                tempfile::tempdir().unwrap(),
                tempfile::tempdir().unwrap(),
            );
            let (root, store) = (folder.path(), store.path());
            for (name, bytes) in [
                ("Report.docx", &b"styled report"[..]),
                ("Formal.odt", b"dear sir"),
            ] {
                fs::write(sources.path().join(name), bytes).unwrap();
            }
            add_template(store, &sources.path().join("Report.docx")).unwrap();

            host.app().open(Location::local(root));
            assert!(host.run_until(PATIENCE, |h| {
                h.app().browser().column_entry_counts(0).is_some()
            }));
            idle(&mut host);

            // No templates: neither menu offers New Document.
            use_templates(&mut host, None);
            open_menu(&mut host, None);
            assert!(new_document(host.app().menu.state.model().unwrap()).is_none());
            host.runtime().update(|app, _| {
                app.menu.state.close();
            });

            // Stored templates stay out of the menus until templates are turned on.
            use_templates(&mut host, Some(store));
            open_menu(&mut host, None);
            assert!(new_document(host.app().menu.state.model().unwrap()).is_none());
            host.runtime().update(|app, _| {
                app.menu.state.close();
                crate::shell::saved(app).change(|p| p.document_templates = true);
            });

            // The background and item menus both list the store right after New File.
            let todo = id_of(&host, root, "todo.txt");
            for entry in [None, Some(todo)] {
                open_menu(&mut host, entry);
                let model = host.app().menu.state.model().unwrap();
                let shown: Vec<_> = items(model).map(|i| &*i.action).collect();
                let after = shown.iter().position(|a| *a == "new-file").unwrap() + 1;
                assert_eq!(shown[after], "new-document", "{shown:?}");
                let menu = new_document(model).unwrap();
                assert_eq!(labels(menu), ["Report.docx"]);
                host.runtime().update(|app, _| {
                    app.menu.state.close();
                });
            }

            // A template added while the window is open is listed the next time the menu opens.
            add_template(store, &sources.path().join("Formal.odt")).unwrap();
            let catalog = host.app().menu.catalog.clone();
            assert!(host.run_until(PATIENCE, |_| catalog.templates().len() == 2));
            open_menu(&mut host, None);
            let menu = new_document(host.app().menu.state.model().unwrap()).unwrap();
            assert_eq!(labels(menu), ["Formal.odt", "Report.docx"]);
            host.runtime().update(|app, _| {
                app.menu.state.close();
            });

            // Choosing a template copies it under its own name, then numbers the next copy.
            for (label, name, bytes) in [
                ("Report.docx", "Report.docx", &b"styled report"[..]),
                ("Report.docx", "Report (1).docx", &b"styled report"[..]),
                ("Formal.odt", "Formal.odt", &b"dear sir"[..]),
            ] {
                open_menu(&mut host, None);
                choose(&mut host, label);
                renaming(&mut host, name);
                assert_eq!(fs::read(root.join(name)).unwrap(), bytes);
            }
            assert_eq!(
                fs::read(store.join("Report.docx")).unwrap(),
                b"styled report"
            );
        },
    );
}
