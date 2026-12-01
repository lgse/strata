// SPDX-License-Identifier: MIT

use rune::{Key, Mods, WheelEvent};
use strata_components::list_table::{ColumnId, LayoutChange, LayoutWhy};
use strata_core::util::{DateDisplay, DateFormat, modified_date_for_seconds, set_date_format};

use super::LIST;
use crate::{
    host::offscreen::Offscreen,
    list::columns,
    shell,
    test_support::{
        PATIENCE,
        view::{Shape, hosted_with, idle, open, press},
    },
};

const MODULE: &str = "list::tests::tooltips";
const LONG_NAME: &str =
    "extremely-long-filename-that-will-certainly-truncate-in-the-list-name-column.txt";
const UNBROKEN_240: &str = "zzzz_extremely_long_240_char_filename_with_many_underscore_segments_and_numbers_0123456789_0123456789_0123456789_0123456789_0123456789_0123456789_0123456789_0123456789_0123456789_0123456789_0123456789_0123456789_0123456789_0123456789_END.txt";
const LIST_COLS: &str = "date_format = \"iso\"\nbrowser_list_columns = { name = 160, mode = 160, size = 90, type = 120, modified = 150 }\n";
const COLUMNS: Shape = Shape {
    described: "Columns view",
    list: "list-box",
    entry: "list-box-option",
};
const ICONS: Shape = Shape {
    described: "Icons view",
    list: "grid",
    entry: "grid-cell",
};

fn shape_for(mode: &str) -> Shape {
    match mode {
        "columns" => COLUMNS,
        "icons" => ICONS,
        _ => LIST,
    }
}
fn switch_view(host: &mut Offscreen, mode: &'static str) {
    host.runtime().update(move |a, tx| {
        let _ = shell::show_view(a, mode, tx);
    });
    idle(host);
}
fn hover_rect(host: &mut Offscreen, r: [f32; 4]) -> Option<(String, [f32; 4])> {
    let rt = host.runtime();
    rt.pointer_move(r[0] + r[2] * 0.5, r[1] + r[3] * 0.5);
    rt.frame(1.0 / 60.0);
    let delay = rt
        .help_delay
        .max(strata_components::tooltip::ENTRY_DELAY_SECS);
    rt.frame(delay + 0.1);
    rt.help_tooltip().map(|(t, b)| (t.to_owned(), b))
}
fn wait_stationary(host: &mut Offscreen) {
    let wait = host
        .runtime_ref()
        .help_delay
        .max(strata_components::tooltip::ENTRY_DELAY_SECS)
        + 0.15;
    let _ = host.step_virtual(1.0 / 60.0);
    let _ = host.step_virtual(wait);
}
fn modified_0(host: &Offscreen, mode: &str) -> Option<i64> {
    let l = match mode {
        "columns" => host.app().columns.listing(0),
        "icons" => host.app().icons.single.pane.listing(),
        _ => host.app().list.single.pane.listing(),
    };
    l?.row_at(0)?.facts().modified
}
fn set_date_fmt(host: &mut Offscreen, fmt: DateFormat) {
    let mut tx = rune::Tx::default();
    shell::saved(host.app_mut()).change(|s| s.date_format = fmt.as_str().to_owned());
    shell::sync_live_preferences(host.app_mut(), &mut tx);
    let _ = host.turn();
    host.runtime().frame(1.0 / 60.0);
}
fn entry_rect(host: &Offscreen, mode: &str, name: &str) -> [f32; 4] {
    let els = host.elements();
    match mode {
        "icons" => {
            let p = format!(
                "{}/",
                els.iter()
                    .find(|e| e.label.as_deref() == Some(name))
                    .expect("tile")
                    .path
            );
            els.into_iter()
                .find(|e| e.key.as_deref() == Some("icon") && e.path.starts_with(&p))
                .expect("icon")
                .rect
        }
        "list" => {
            els.into_iter()
                .find(|e| e.key.as_deref() == Some("cell-name") && e.label.as_deref() == Some(name))
                .expect("cell")
                .rect
        }
        _ => {
            els.into_iter()
                .find(|e| e.label.as_deref() == Some(name))
                .expect("row")
                .rect
        }
    }
}

#[test]
fn tooltips_dates_hidden_date_omission_wrapping_and_stationary_suppression() {
    hosted_with(
        MODULE,
        "columns",
        LIST_COLS.to_owned(),
        "tooltips_dates_hidden_date_omission_wrapping_and_stationary_suppression",
        |mut host| {
            // 1) Columns & Icons show name + modified date and update live on DateFormat change.
            let dir = tempfile::tempdir().expect("dir");
            std::fs::write(dir.path().join("alpha.txt"), "hello\n").expect("w");
            for mode in ["columns", "icons"] {
                switch_view(&mut host, mode);
                set_date_fmt(&mut host, DateFormat::Iso8601);
                open(&mut host, shape_for(mode), dir.path());
                assert!(host.run_until(PATIENCE, |h| {
                    modified_0(h, mode).is_some()
                        && h.elements()
                            .iter()
                            .any(|e| e.label.as_deref() == Some("alpha.txt"))
                }));
                let (r, m) = (
                    entry_rect(&host, mode, "alpha.txt"),
                    modified_0(&host, mode).expect("mtime"),
                );
                let iso = hover_rect(&mut host, r).expect("iso").0;
                set_date_format(DateFormat::Iso8601);
                assert_eq!(
                    iso,
                    format!(
                        "alpha.txt\n{}",
                        modified_date_for_seconds(m, DateDisplay::Preferred)
                    )
                );
                set_date_fmt(&mut host, DateFormat::Long);
                assert_ne!(hover_rect(&mut host, r).expect("long").0, iso);
            }

            // 2) List omits dates whether Modified column is visible or hidden (including after live DateFormat change).
            switch_view(&mut host, "list");
            set_date_fmt(&mut host, DateFormat::Iso8601);
            let ldir = tempfile::tempdir().expect("ldir");
            std::fs::write(ldir.path().join("a.txt"), "s\n").expect("w");
            std::fs::write(ldir.path().join(LONG_NAME), "l\n").expect("w");
            open(&mut host, LIST, ldir.path());
            assert!(host.run_until(PATIENCE, |h| modified_0(h, "list").is_some()));
            for hide_modified in [false, true] {
                if hide_modified {
                    host.runtime().update(|a, _| {
                        let layout = a
                            .list
                            .layout
                            .with_visible(&ColumnId::new("modified"), false);
                        columns::keep_layout(
                            a,
                            LayoutChange {
                                layout,
                                why: LayoutWhy::Visibility,
                            },
                        );
                    });
                    idle(&mut host);
                    set_date_fmt(&mut host, DateFormat::Long);
                }
                let r_a = entry_rect(&host, "list", "a.txt");
                let r_l = entry_rect(&host, "list", LONG_NAME);
                assert_eq!(hover_rect(&mut host, r_a), None);
                assert_eq!(
                    hover_rect(&mut host, r_l).map(|(t, _)| t).as_deref(),
                    Some(LONG_NAME)
                );
            }

            // 3) 240-char unbroken filename wraps, clamps to wide & narrow viewports, keeps a11y ZWSP-free.
            let udir = tempfile::tempdir().expect("udir");
            std::fs::write(udir.path().join(UNBROKEN_240), "l\n").expect("w");
            host.runtime().set_viewport((1200.0, 760.0), 1.0);
            for _ in 0..4 {
                host.runtime().frame(1.0 / 60.0);
            }
            open(&mut host, LIST, udir.path());
            assert!(host.run_until(PATIENCE, |h| {
                modified_0(h, "list").is_some()
                    && h.elements()
                        .iter()
                        .any(|e| e.label.as_deref() == Some(UNBROKEN_240))
            }));
            let rw = entry_rect(&host, "list", UNBROKEN_240);
            let (shown, bw) = hover_rect(&mut host, rw).expect("wide");
            assert!(
                shown.replace('\u{200B}', "").starts_with(UNBROKEN_240)
                    && bw[0] >= 4.0
                    && bw[0] + bw[2] <= 1196.5
                    && bw[2] <= 441.0
                    && bw[3] > 60.0
            );
            let tree = host.runtime_ref().accessibility_tree();
            let (_, row) = tree
                .nodes
                .iter()
                .find(|(_, n)| n.label() == Some(UNBROKEN_240))
                .expect("a11y");
            assert!(row.description().is_none_or(|d| !d.contains('\u{200B}')));
            host.runtime().pointer_move(0.0, 0.0);
            host.runtime().set_viewport((400.0, 300.0), 1.0);
            for _ in 0..4 {
                host.runtime().frame(1.0 / 60.0);
            }
            let rn = entry_rect(&host, "list", UNBROKEN_240);
            let (shown_n, bn) = hover_rect(&mut host, rn).expect("narrow");
            assert!(
                shown_n.replace('\u{200B}', "").contains("_END.txt")
                    && bn[0] >= 4.0
                    && bn[0] + bn[2] <= 396.5
            );

            // 4) Stationary pointer suppresses tooltips on Columns glide, List nav & wheel scroll, recovers on move.
            switch_view(&mut host, "columns");
            let root = tempfile::tempdir().expect("root");
            let l4 = root.path().join("level-1/level-2/level-3/level-4");
            std::fs::create_dir_all(&l4).expect("nested");
            std::fs::write(l4.join("leaf.txt"), "leaf\n").expect("w");
            open(&mut host, COLUMNS, root.path());
            host.runtime().set_viewport((760.0, 500.0), 1.0);
            idle(&mut host);
            for cols in 2..=5 {
                press(&mut host, Key::Right, Mods::default());
                assert!(host.run_until(PATIENCE, |h| {
                    h.app().columns.open_count() >= cols
                        && h.app()
                            .columns
                            .listing(cols - 1)
                            .and_then(|c| c.row_at(0))
                            .and_then(|r| r.facts().modified)
                            .is_some()
                }));
                idle(&mut host);
            }
            let lr = host
                .elements()
                .into_iter()
                .find(|e| {
                    e.key.as_deref().is_some_and(|k| k.starts_with("row-"))
                        && e.label.as_deref() == Some("leaf.txt")
                        && e.visible[2] > 0.0
                })
                .expect("leaf")
                .rect;
            assert!(
                hover_rect(&mut host, lr)
                    .expect("leaf")
                    .0
                    .starts_with("leaf.txt\n")
            );
            for _ in 0..3 {
                press(&mut host, Key::Left, Mods::default());
            }
            wait_stationary(&mut host);
            assert_eq!(host.runtime_ref().help_tooltip(), None);
            let rec = host
                .elements()
                .into_iter()
                .find(|e| {
                    e.key.as_deref().is_some_and(|k| k.starts_with("row-"))
                        && e.label.as_deref() == Some("level-2")
                        && e.visible[2] > 0.0
                })
                .expect("l2")
                .visible;
            assert!(
                hover_rect(&mut host, rec)
                    .expect("rec")
                    .0
                    .starts_with("level-2\n")
            );

            host.runtime().set_viewport((1200.0, 800.0), 1.0);
            idle(&mut host);
            switch_view(&mut host, "list");
            let dn = "alpha-dir-with-a-long-name-that-truncates-in-list-name-column";
            let inside = "inside-file-with-a-long-name-that-truncates-in-list-name-column.txt";
            let d = tempfile::tempdir().expect("d");
            std::fs::create_dir(d.path().join(dn)).expect("mkdir");
            std::fs::write(d.path().join(dn).join(inside), "in\n").expect("w");
            open(&mut host, LIST, d.path());
            assert!(host.run_until(PATIENCE, |h| modified_0(h, "list").is_some()));
            let dr = entry_rect(&host, "list", dn);
            assert!(hover_rect(&mut host, dr).is_some());
            host.runtime()
                .pointer_down(dr[0] + dr[2] * 0.5, dr[1] + dr[3] * 0.5);
            host.runtime()
                .pointer_up(dr[0] + dr[2] * 0.5, dr[1] + dr[3] * 0.5);
            idle(&mut host);
            press(&mut host, Key::Enter, Mods::default());
            assert!(host.run_until(PATIENCE, |h| {
                modified_0(h, "list").is_some()
                    && h.elements()
                        .iter()
                        .any(|e| e.label.as_deref() == Some(inside))
            }));
            wait_stationary(&mut host);
            assert_eq!(host.runtime_ref().help_tooltip(), None);

            let item = |i: usize| {
                format!("item-{i:02}-long-name-that-truncates-in-the-list-name-column.txt")
            };
            let tall = tempfile::tempdir().expect("tall");
            for i in 0..70 {
                std::fs::write(tall.path().join(item(i)), "x\n").expect("w");
            }
            open(&mut host, LIST, tall.path());
            assert!(host.run_until(PATIENCE, |h| modified_0(h, "list").is_some()));
            let tr = entry_rect(&host, "list", &item(2));
            assert!(hover_rect(&mut host, tr).is_some());
            host.runtime()
                .wheel_event(WheelEvent::new(0.0, -240.0).at(tr[0] + 30.0, tr[1] + tr[3] * 0.5));
            idle(&mut host);
            wait_stationary(&mut host);
            assert_eq!(host.runtime_ref().help_tooltip(), None);
        },
    );
}
