// SPDX-License-Identifier: MIT

use std::path::Path;

use super::{MODULE, find, fixture, idle, open, press, seen, text, wait};
use crate::{
    commands::Holds,
    filter::Filter,
    host::offscreen::Offscreen,
    slots::Part,
    test_support::{PATIENCE, hosted},
};

fn fields(host: &Offscreen) -> Vec<(String, String)> {
    find(&host.tree(), &|n| n["role"] == "text-input")
        .into_iter()
        .map(|n| (text(n, "name"), text(n, "value")))
        .collect()
}
fn focused_field(host: &Offscreen) -> bool {
    find(&host.tree(), &|n| n["role"] == "text-input")
        .iter()
        .any(|n| {
            n["states"]
                .as_array()
                .is_some_and(|s| s.iter().any(|st| st == "focused"))
        })
}
fn type_text(host: &mut Offscreen, typed: &str) {
    for ch in typed.chars() {
        press(host, &ch.to_string());
    }
}
fn found_under(folder: &Path, name: &str) -> bool {
    std::fs::read_dir(folder).ok().is_some_and(|es| {
        es.filter_map(Result::ok)
            .any(|e| e.file_name() == name || (e.path().is_dir() && found_under(&e.path(), name)))
    })
}
fn click_key(host: &mut Offscreen, key: &str) {
    let [x, y, w, h] = host
        .runtime()
        .elements()
        .iter()
        .find(|el| !el.exiting && el.key.as_deref() == Some(key))
        .expect(key)
        .visible;
    let (cx, cy) = (x + w / 2.0, y + h / 2.0);
    host.runtime().pointer_move(cx, cy);
    host.runtime().pointer_down(cx, cy);
    host.turn();
    host.runtime().pointer_up(cx, cy);
    idle(host);
}

#[test]
fn columns_filter_view_switch_chrome_dismiss_tab_rename_and_hidden() {
    hosted(
        MODULE,
        "filter::columns_filter_view_switch_chrome_dismiss_tab_rename_and_hidden",
        |mut host| {
            // 1) Ctrl+F persists across Columns <-> Icons, Escape in Icons releases Holds::Filter; sort menu keeps it; chrome closes it.
            let folder = fixture();
            std::fs::write(folder.path().join(".hidden"), "secret-entry.txt\n").expect("hidden");
            std::fs::write(folder.path().join("secret-entry.txt"), "s").expect("secret");
            open(&mut host, folder.path());
            press(&mut host, "End");
            wait(&mut host, "todo", |s| {
                s.focused.as_deref() == Some("todo.txt")
            });
            press(&mut host, "ctrl+f");
            type_text(&mut host, "photo");
            wait(&mut host, "photo", |s| s.panes[0].names() == ["photo.txt"]);

            press(&mut host, "ctrl+2");
            assert!(host.run_until(PATIENCE, |h| seen(h).panes.is_empty()
                && fields(h) == [("Filter icons (Ctrl+F)".into(), "photo".into())]
                && focused_field(h)));
            assert!(
                <Filter as Part>::keyboard(host.app()) == Some(Holds::Filter)
                    && find(&host.tree(), &|n| n["name"] == "Search results").len() == 1
            );
            press(&mut host, "Escape");
            assert!(
                host.run_until(PATIENCE, |h| fields(h).is_empty())
                    && <Filter as Part>::keyboard(host.app()).is_none()
            );

            press(&mut host, "ctrl+1");
            wait(&mut host, "cols", |s| !s.panes.is_empty());
            press(&mut host, "ctrl+f");
            type_text(&mut host, "photo");
            wait(&mut host, "photo", |s| s.panes[0].names() == ["photo.txt"]);
            click_key(&mut host, "columns-sort-0");
            press(&mut host, "Escape");
            assert_eq!(
                fields(&host),
                [("Filter this pane (Ctrl+F)".into(), "photo".into())]
            );
            click_key(&mut host, "header-appearance");
            assert!(host.run_until(PATIENCE, |h| fields(h).is_empty()));
            assert_eq!(
                wait(&mut host, "restored", |s| s.panes[0]
                    .names()
                    .contains(&"todo.txt"))
                .panes[0]
                    .selected(),
                ["todo.txt"]
            );
            press(&mut host, "Escape");

            // 2) F2 + Tab renames filter hit on disk and commits without advancing; Ctrl+. reveals hidden hits.
            press(&mut host, "ctrl+f");
            type_text(&mut host, "t");
            wait(&mut host, "hits", |s| s.panes[0].names().len() > 2);
            press(&mut host, "Down");
            let first = wait(&mut host, "top", |s| s.focused.is_some())
                .focused
                .unwrap();
            press(&mut host, "F2");
            assert!(host.run_until(PATIENCE, |h| {
                fields(h).contains(&("Rename".into(), first.clone()))
            }));
            press(&mut host, "End");
            type_text(&mut host, "x");
            press(&mut host, "Tab");
            let renamed = format!("{first}x");
            assert!(host.run_until(PATIENCE, |_| found_under(folder.path(), &renamed)));
            let after = wait(&mut host, "ren", |s| {
                s.panes[0].names().contains(&renamed.as_str())
            });
            assert!(
                after.focused.as_deref() == Some(renamed.as_str())
                    && after.panes[0].selected() == [renamed.as_str()]
            );
            idle(&mut host);
            assert!(!fields(&host).iter().any(|(n, _)| n == "Rename"));
            press(&mut host, "Escape");

            press(&mut host, "ctrl+f");
            type_text(&mut host, "e");
            wait(&mut host, "report", |s| {
                s.panes[0].names().contains(&"report.md")
            });
            assert!(!seen(&host).panes[0].names().contains(&".hidden.txt"));
            press(&mut host, "ctrl+period");
            wait(&mut host, "hidden", |s| {
                let names = s.panes[0].names();
                names.contains(&".hidden.txt") && names.contains(&"secret-entry.txt")
            });
            idle(&mut host);

            let hidden_op = strata_kit::slots::collection::hidden_opacity(&host.app().look);
            let check_hits = |host: &mut Offscreen, mode: &'static str, detail_key: &str| {
                host.runtime().update(move |a, tx| {
                    let _ = crate::shell::show_view(a, mode, tx);
                });
                idle(host);
                let hits = if mode == "columns" {
                    host.app().columns.listings.shown(0).expect("columns hits")
                } else {
                    host.app().filter.pane.hits().expect("pane hits")
                };
                let id_of = |name: &str| {
                    use strata_components::contract::EntrySource;
                    (0..hits.len())
                        .map(|i| hits.entry(i))
                        .find(|e| e.name == name)
                        .unwrap_or_else(|| panic!("{mode} hits missing {name}"))
                        .id
                        .get()
                };
                let elements = host.runtime_ref().elements();
                for (name, want) in [
                    (".hidden.txt", hidden_op),
                    ("secret-entry.txt", hidden_op),
                    ("report.md", 1.0),
                ] {
                    let needle = format!("/row-{}/", id_of(name));
                    let label_op = elements
                        .iter()
                        .find(|e| {
                            !e.exiting
                                && e.path.contains(&needle)
                                && e.key.as_deref()
                                    == Some(strata_components::collection::element::LABEL)
                        })
                        .unwrap_or_else(|| panic!("{mode} hits missing label for {name}"))
                        .opacity;
                    assert!(
                        (label_op - want).abs() < 1e-4,
                        "{mode} hits label {name}: got {label_op}, want {want}"
                    );
                    let detail_op = elements
                        .iter()
                        .find(|e| {
                            !e.exiting
                                && e.path.contains(&needle)
                                && if detail_key == strata_components::icons_grid::DETAILS {
                                    e.key.as_deref() == Some(detail_key)
                                } else {
                                    e.path.contains(&format!("/{detail_key}/"))
                                        && e.key.as_deref()
                                            == Some(strata_components::collection::element::LABEL)
                                }
                        })
                        .unwrap_or_else(|| panic!("{mode} hits missing {detail_key} for {name}"))
                        .opacity;
                    assert!(
                        (detail_op - want).abs() < 1e-4,
                        "{mode} hits {detail_key} {name}: got {detail_op}, want {want}"
                    );
                }
            };
            check_hits(&mut host, "columns", "detail");
            check_hits(&mut host, "list", "path");
            check_hits(&mut host, "icons", strata_components::icons_grid::DETAILS);
        },
    );
}

#[test]
fn recursive_filter_hits_do_not_inherit_root_plugin_sort_or_annotations() {
    use std::collections::{BTreeMap, HashMap};
    use strata_components::contract::EntrySource;
    use strata_core::model::{Location, SortDirection};
    use strata_plugin_ir::{AnnotationTone, ColumnAlign, ColumnCell, ColumnSortDir};

    use crate::{
        filter::HitsUpdate,
        listing::{Column, Edit, Load, Row},
        plugins::{
            ComposedColumn, ComposedDirectoryAnnotation,
            annotations::compose::ComposedItemAnnotation,
        },
        sort,
    };

    hosted(
        MODULE,
        "filter::recursive_filter_hits_do_not_inherit_root_plugin_sort_or_annotations",
        |mut host| {
            let root = tempfile::tempdir().expect("tempdir");
            let sub = root.path().join("sub");
            std::fs::create_dir(&sub).unwrap();
            std::fs::write(root.path().join("a.rs"), "a").unwrap();
            std::fs::write(root.path().join("z.rs"), "z").unwrap();
            std::fs::write(sub.join("z.rs"), "nested z").unwrap();
            let root_loc = Location::local(root.path());

            open(&mut host, root.path());
            wait(&mut host, "root listed", |s| s.panes[0].names().len() >= 3);
            idle(&mut host);

            // Inject a root-directory annotation that dims and high-ranks `z.rs`.
            let col_id = "plugin:strata.git-status:status";
            let col_def = ComposedColumn {
                column_id: col_id.to_owned(),
                plugin_id: "strata.git-status".to_owned(),
                col_key: "status".to_owned(),
                title: "Git status".to_owned(),
                width: 100,
                min_width: 60,
                align: ColumnAlign::Start,
                sortable: true,
                default_sort_dir: ColumnSortDir::Desc,
                default_sort_rank: Some(20.0),
                auto_show: true,
                default_after: "name".to_owned(),
                plugin_priority: 100,
            };
            let mut cells = BTreeMap::new();
            cells.insert(
                col_id.to_owned(),
                ColumnCell {
                    text: "Ignored".into(),
                    tone: Some(AnnotationTone::Muted),
                    color: None,
                    muted: true,
                    mono: false,
                    sort_rank: Some(90.0),
                    sort_text: None,
                },
            );
            let mut items = BTreeMap::new();
            items.insert(
                "z.rs".to_owned(),
                ComposedItemAnnotation {
                    cells,
                    dimmed: true,
                    ..ComposedItemAnnotation::default()
                },
            );
            host.runtime().update({
                let root_loc = root_loc.clone();
                let root_path = root.path().to_path_buf();
                let col_def = col_def.clone();
                move |app, tx| {
                    app.plugins.set_globally_enabled(true);
                    app.plugins.inject_annotation_for_test(
                        root_loc,
                        Some(root_path),
                        ComposedDirectoryAnnotation {
                            columns: vec![col_def.clone()],
                            header_badges: Vec::new(),
                            items,
                        },
                    );
                    sort::plugin::activate(app, 0, &col_def, SortDirection::Descending, tx);
                }
            });
            idle(&mut host);

            // Sanity: unfiltered root column has `z.rs` ranked first and dimmed.
            let root_col = host.app().columns.shown(0).expect("root col");
            assert_eq!(root_col.entry(0).name, "z.rs");
            let z_root_id = root_col.entry(0).id;
            assert!(crate::columns::row_marks(host.app(), 0, z_root_id).dimmed);

            // Recursive hits: neither plugin sort nor root-directory annotations apply to hits.
            let make_hit = |app: &crate::App, rel: &str, name: &str| -> Row {
                let loc = Location::local(root.path().join(rel));
                let entry = strata_core::model::FileEntry {
                    location: loc.clone(),
                    native_name: name.into(),
                    thumbnail_path: None,
                    display_name: name.into(),
                    kind: strata_core::model::EntryKind::File,
                    size: strata_core::model::MetadataValue::Unknown,
                    modified_unix_seconds: strata_core::model::MetadataValue::Unknown,
                    created_unix_seconds: strata_core::model::MetadataValue::Unknown,
                    recent_unix_seconds: strata_core::model::MetadataValue::Unknown,
                    is_hidden: false,
                    mode: strata_core::model::MetadataValue::Unknown,
                    image_dimensions: strata_core::model::MetadataValue::Unknown,
                    child_count: strata_core::model::MetadataValue::Unknown,
                    duration_seconds: strata_core::model::MetadataValue::Unknown,
                    listable: strata_core::model::MetadataValue::Unknown,
                    recent_uri: None,
                };
                Row::of_with_id(&entry, app.columns.ids.of(&loc))
            };

            let nested_z_id = host
                .app()
                .columns
                .ids
                .of(&Location::local(sub.join("z.rs")));
            host.runtime().update({
                let root_loc = root_loc.clone();
                move |app, tx| {
                    let mut hits = Column::new(root_loc, false, None);
                    hits.apply(Edit::Replace(vec![
                        make_hit(app, "a.rs", "a.rs"),
                        make_hit(app, "sub/z.rs", "z.rs"),
                    ]));
                    hits.set_load(Load::Listed);
                    app.columns
                        .describe_hits(HashMap::from([(nested_z_id, "sub/z.rs".into())]), true);
                    app.columns.show_hits(
                        0,
                        HitsUpdate {
                            hits,
                            clear: true,
                            relocated: None,
                        },
                        tx,
                    );
                    let _ = sort::sync_plugin_sorts(app, false, tx);
                }
            });
            idle(&mut host);

            let shown_rec = host.app().columns.shown(0).expect("recursive hits");
            assert_eq!(shown_rec.entry(0).name, "a.rs");
            assert_eq!(shown_rec.entry(1).name, "z.rs");
            assert!(shown_rec.plugin_sort().is_none());
            assert!(host.app().columns.annotatable_shown(0).is_none());
            assert!(!crate::columns::row_marks(host.app(), 0, nested_z_id).dimmed);

            // Non-recursive hits: keep root-directory plugin sort and annotations.
            host.runtime().update({
                let root_loc = root_loc.clone();
                move |app, tx| {
                    let mut hits = Column::new(root_loc, false, None);
                    hits.apply(Edit::Replace(vec![
                        make_hit(app, "a.rs", "a.rs"),
                        make_hit(app, "z.rs", "z.rs"),
                    ]));
                    hits.set_load(Load::Listed);
                    app.columns.describe_hits(HashMap::new(), false);
                    app.columns.show_hits(
                        0,
                        HitsUpdate {
                            hits,
                            clear: true,
                            relocated: None,
                        },
                        tx,
                    );
                    let _ = sort::sync_plugin_sorts(app, false, tx);
                }
            });
            idle(&mut host);

            let shown_flat = host.app().columns.shown(0).expect("flat hits");
            assert_eq!(shown_flat.entry(0).name, "z.rs");
            assert_eq!(shown_flat.entry(1).name, "a.rs");
            assert!(shown_flat.plugin_sort().is_some());
            assert!(host.app().columns.annotatable_shown(0).is_some());
            assert!(crate::columns::row_marks(host.app(), 0, z_root_id).dimmed);
        },
    );
}
