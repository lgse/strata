// SPDX-License-Identifier: MIT

use std::collections::BTreeMap;

use strata_components::{
    contract::EntrySource,
    list_table::{ColumnId, LayoutChange, LayoutWhy},
};
use strata_core::model::Location;
use strata_desktop::settings::{
    ListColumnId, Preferences,
    plugins::{PluginColumnOverride, PluginsConfig},
};
use strata_plugin_ir::{ColumnAlign, ColumnCell, ColumnSortDir};

use crate::{
    list::{
        self,
        columns::{cell_texts, effective_layout, effective_widths, keep_layout, keep_widths},
    },
    plugins::{
        ComposedColumn, ComposedDirectoryAnnotation, annotations::compose::ComposedItemAnnotation,
    },
    shell,
    test_support::view::{Shape, hosted_in, idle, open},
};

const LIST: Shape = Shape {
    described: "List view",
    list: "list",
    entry: "list-item",
};

fn plugin_col(
    plugin_id: &str,
    col_key: &str,
    title: &str,
    priority: i32,
    default_after: &str,
) -> ComposedColumn {
    ComposedColumn {
        column_id: format!("plugin:{plugin_id}:{col_key}"),
        plugin_id: plugin_id.to_owned(),
        col_key: col_key.to_owned(),
        title: title.to_owned(),
        width: 110,
        min_width: 64,
        align: ColumnAlign::Start,
        sortable: true,
        default_sort_dir: ColumnSortDir::Desc,
        default_sort_rank: Some(20.0),
        auto_show: true,
        default_after: default_after.to_owned(),
        plugin_priority: priority,
    }
}

#[test]
fn effective_layout_and_widths_anchor_tie_break_and_honor_overrides() {
    let settings = Preferences::default();
    let high = plugin_col("z.high", "status", "High", 100, "name");
    let low_a = plugin_col("a.low", "col1", "Low A", 10, "name");
    let low_b = plugin_col("b.low", "col2", "Low B", 10, "name");
    let leading = plugin_col("p.lead", "lead", "Lead", 5, "size");

    let mut plugins_cfg = PluginsConfig::default();
    // Override `leading` to sit before the first column (`after = Some("")`) with custom width.
    plugins_cfg.set_column_override(
        "p.lead",
        "lead",
        PluginColumnOverride {
            visible: Some(true),
            width: Some(150),
            after: Some(String::new()),
        },
    );
    // Hide `low_b` explicitly.
    plugins_cfg.set_column_override(
        "b.low",
        "col2",
        PluginColumnOverride {
            visible: Some(false),
            width: None,
            after: None,
        },
    );

    let cols = vec![low_b.clone(), high.clone(), low_a.clone(), leading.clone()];
    let layout = effective_layout(&settings, &cols, &plugins_cfg);
    let order: Vec<&str> = layout.order().iter().map(ColumnId::as_str).collect();
    assert_eq!(
        order[0], "plugin:p.lead:lead",
        "after=\"\" places before first"
    );
    assert_eq!(order[1], "name");
    // Priority DESC then plugin_id ASC right after "name": high(100), low_a(10, a.low), low_b(10, b.low).
    assert_eq!(order[2], "plugin:z.high:status");
    assert_eq!(order[3], "plugin:a.low:col1");
    assert_eq!(order[4], "plugin:b.low:col2");
    assert!(layout.is_visible(&ColumnId::new("plugin:z.high:status")));
    assert!(!layout.is_visible(&ColumnId::new("plugin:b.low:col2")));

    let widths = effective_widths(&settings, false, &cols, &plugins_cfg);
    assert_eq!(
        widths.get(&ColumnId::new("plugin:p.lead:lead")),
        Some(150.0)
    );
    assert_eq!(widths.get(&ColumnId::new("plugin:z.high:status")), None);
}

#[test]
fn keep_layout_widths_reset_and_cell_texts_partition_settings_vs_plugins_toml() {
    hosted_in(
        "list::tests::plugin_columns",
        "list",
        "keep_layout_widths_reset_and_cell_texts_partition_settings_vs_plugins_toml",
        |mut host| {
            let repo = tempfile::tempdir().expect("repo");
            let sub = repo.path().join("sub");
            std::fs::create_dir(&sub).expect("sub");
            std::fs::write(repo.path().join("README.md"), "hi").expect("readme");
            std::fs::write(sub.join("child.rs"), "fn main() {}").expect("child");

            open(&mut host, LIST, repo.path());
            let repo_loc = Location::local(repo.path());
            let git_col = plugin_col("strata.git-status", "status", "Git status", 100, "name");
            let mut cells = BTreeMap::new();
            cells.insert(
                git_col.column_id.clone(),
                ColumnCell {
                    text: "Modified".into(),
                    tone: Some(strata_plugin_ir::AnnotationTone::Warning),
                    color: None,
                    muted: false,
                    mono: false,
                    sort_rank: Some(60.0),
                    sort_text: None,
                },
            );
            let mut items = BTreeMap::new();
            items.insert(
                "README.md".into(),
                ComposedItemAnnotation {
                    cells,
                    ..ComposedItemAnnotation::default()
                },
            );

            host.runtime().update({
                let repo_loc = repo_loc.clone();
                let root = repo.path().to_path_buf();
                let col = git_col.clone();
                move |app, _| {
                    app.plugins.set_globally_enabled(true);
                    app.plugins.inject_annotation_for_test(
                        repo_loc,
                        Some(root),
                        ComposedDirectoryAnnotation {
                            columns: vec![col],
                            header_badges: Vec::new(),
                            items,
                        },
                    );
                    assert!(list::sync_plugin_columns(app));
                }
            });
            idle(&mut host);

            // Drag ghost `cell_texts` includes the visible plugin column text.
            let ghost_cells = {
                let app = host.app();
                let listing = app.list.single.pane.listing().expect("listing");
                let idx = (0..listing.len())
                    .find(|&i| listing.row_at(i).is_some_and(|r| r.name() == "README.md"))
                    .expect("README.md row");
                cell_texts(app, listing, idx, "README.md")
            };
            assert!(
                ghost_cells
                    .iter()
                    .any(|(id, text)| id == "plugin:strata.git-status:status" && text == "Modified"),
                "ghost cells missing plugin column: {ghost_cells:?}"
            );

            // Built-in-only layout and width changes must not write unchanged plugin overrides
            // or bump `ui_revision` in `PluginService`.
            let rev_before_builtin = host.app().plugins.service().ui_revision();
            host.runtime().update(|app, _| {
                let size_id = ColumnId::new("size");
                let modified_id = ColumnId::new("modified");
                let widths = app.list.widths.with(&size_id, 144.0);
                keep_widths(app, widths);
                let next_layout = app.list.layout.with_visible(&modified_id, false);
                keep_layout(
                    app,
                    LayoutChange {
                        layout: next_layout,
                        why: LayoutWhy::Visibility,
                    },
                );
            });
            idle(&mut host);
            assert_eq!(
                host.app().plugins.service().ui_revision(),
                rev_before_builtin,
                "built-in column edits must not bump plugin UI config revision"
            );
            assert!(
                host.app()
                    .plugins
                    .service()
                    .column_override("strata.git-status", "status")
                    .is_none(),
                "built-in column edits must not materialize plugin overrides"
            );

            // Resizing and hiding the plugin column saves only to plugins.toml, not settings.toml.
            let plugin_col_id = ColumnId::new(&git_col.column_id);
            host.runtime().update({
                let plugin_col_id = plugin_col_id.clone();
                move |app, _| {
                    let widths = app.list.widths.with(&plugin_col_id, 172.0);
                    keep_widths(app, widths);
                    let next_layout = app.list.layout.with_visible(&plugin_col_id, false);
                    keep_layout(
                        app,
                        LayoutChange {
                            layout: next_layout,
                            why: LayoutWhy::Visibility,
                        },
                    );
                }
            });
            idle(&mut host);

            let ov = host
                .app()
                .plugins
                .service()
                .column_override("strata.git-status", "status")
                .expect("override stored in plugins.toml");
            assert_eq!(ov.width, Some(172));
            assert_eq!(ov.visible, Some(false));
            // Built-in-only edits while a plugin override already exists also keep ui_revision stable.
            let rev_after_plugin_edit = host.app().plugins.service().ui_revision();
            host.runtime().update(|app, _| {
                let size_id = ColumnId::new("size");
                let widths = app.list.widths.with(&size_id, 160.0);
                keep_widths(app, widths);
                let next_layout = app
                    .list
                    .layout
                    .with_visible(&ColumnId::new("modified"), true);
                keep_layout(
                    app,
                    LayoutChange {
                        layout: next_layout,
                        why: LayoutWhy::Visibility,
                    },
                );
            });
            idle(&mut host);
            assert_eq!(
                host.app().plugins.service().ui_revision(),
                rev_after_plugin_edit,
                "built-in edits must not rewrite unchanged existing plugin overrides"
            );
            // Built-in settings remain free of plugin columns.
            let prefs = shell::preferences(host.app());
            assert_eq!(prefs.list_column_order.len(), ListColumnId::ALL.len());
            assert!(prefs.list_hidden_columns.is_empty());

            // LayoutWhy::Reset clears active plugin overrides and restores defaults.
            host.runtime().update(|app, _| {
                let layout = app.list.layout.clone();
                keep_layout(
                    app,
                    LayoutChange {
                        layout,
                        why: LayoutWhy::Reset,
                    },
                );
            });
            idle(&mut host);
            assert!(
                host.app()
                    .plugins
                    .service()
                    .column_override("strata.git-status", "status")
                    .is_none()
            );
            assert!(host.app().list.layout.is_visible(&plugin_col_id));

            // Anti-flicker: navigating to a same-scope_root subdirectory retains the column
            // before that subdirectory's own annotation arrives.
            let sub_loc = Location::local(&sub);
            let hint_cols = host.app().plugins.columns_for_location(&sub_loc);
            assert_eq!(hint_cols.len(), 1);
            assert_eq!(hint_cols[0].column_id, git_col.column_id);
        },
    );
}
