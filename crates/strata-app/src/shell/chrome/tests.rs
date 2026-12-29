// SPDX-License-Identifier: MIT

use rune::{Color, Key, KeyEvent, Mods, PointerButton};
use strata_components::preview_drawer::FILES_KEY;
use strata_core::model::Location;

use super::mouse_history_blocked;
use crate::{
    commands::{self, On},
    host::offscreen::Offscreen,
    shell,
    test_support::{
        PATIENCE, send_key,
        view::{hosted_in, hosted_with, idle},
    },
};

fn center(host: &mut Offscreen, key: &str) -> (f32, f32) {
    let [x, y, w, h] = host
        .runtime()
        .elements()
        .into_iter()
        .find(|e| !e.exiting && e.key.as_deref() == Some(key))
        .expect(key)
        .visible;
    (x + w / 2.0, y + h / 2.0)
}
fn click(host: &mut Offscreen, (x, y): (f32, f32), btn: PointerButton) {
    host.runtime().pointer_move(x, y);
    host.runtime().button_down(x, y, btn);
    host.turn();
    host.runtime().button_up(x, y, btn);
    idle(host);
}
fn esc(host: &mut Offscreen) {
    send_key(
        host,
        KeyEvent {
            key: Key::Escape,
            mods: Mods::default(),
        },
    );
    idle(host);
}
fn wait_loc(host: &mut Offscreen, loc: &Location) {
    assert!(host.run_until(PATIENCE, |h| {
        let b = h.app().browser();
        b.active_location().as_ref() == Some(loc)
            && b.active_depth()
                .and_then(|d| b.column_snapshot(d))
                .is_some_and(|c| !c.loading)
    }));
    idle(host);
}
fn assert_blocked(host: &mut Offscreen, at: (f32, f32), expected: &Location, ctx: &str) {
    assert!(mouse_history_blocked(host.app()), "{ctx}");
    for btn in [PointerButton::Back, PointerButton::Forward] {
        click(host, at, btn);
        assert_eq!(
            host.app().browser().active_location().as_ref(),
            Some(expected),
            "{ctx}"
        );
    }
}

#[test]
fn mouse_history_navigates_across_views_and_is_blocked_by_overlays_and_edits() {
    hosted_in(
        "shell::chrome::tests",
        "columns",
        "mouse_history_navigates_across_views_and_is_blocked_by_overlays_and_edits",
        |mut host| {
            let dir = tempfile::tempdir().expect("tempdir");
            let (ap, bp) = (dir.path().join("alpha"), dir.path().join("beta"));
            std::fs::create_dir(&ap).expect("alpha");
            std::fs::create_dir(&bp).expect("beta");
            std::fs::write(ap.join("note.txt"), b"hello\n").expect("note");
            let (root, alpha, beta) = (
                Location::local(dir.path()),
                Location::local(&ap),
                Location::local(&bp),
            );
            for loc in [&root, &alpha, &beta] {
                host.app().open(loc.clone());
                wait_loc(&mut host, loc);
            }

            for (mode, br, fr) in [
                ("columns", "body-files", "sidebar-scroll"),
                ("list", "header", "body-files"),
                ("icons", "sidebar-scroll", "header"),
            ] {
                host.runtime().update(move |a, tx| {
                    let _ = shell::show_view(a, mode, tx);
                });
                idle(&mut host);
                let at = center(&mut host, br);
                click(&mut host, at, PointerButton::Back);
                wait_loc(&mut host, &alpha);
                let at = center(&mut host, fr);
                click(&mut host, at, PointerButton::Forward);
                wait_loc(&mut host, &beta);
            }

            // Bounds are inert; overlays and active edits block mouse Back/Forward.
            let listing = center(&mut host, "body-files");
            assert!(!host.app().browser().can_go_forward());
            click(&mut host, listing, PointerButton::Forward);
            assert_eq!(host.app().browser().active_location().as_ref(), Some(&beta));

            host.runtime().update(|a, tx| {
                let _ = shell::show_view(a, "list", tx);
            });
            idle(&mut host);
            click(&mut host, listing, PointerButton::Back);
            wait_loc(&mut host, &alpha);
            assert!(host.app().browser().can_go_back() && host.app().browser().can_go_forward());

            for cmd in ["settings", "location"] {
                host.runtime().update(move |a, tx| {
                    let _ = commands::run(a, cmd, On::Focus, tx);
                });
                idle(&mut host);
                assert_blocked(&mut host, listing, &alpha, cmd);
                esc(&mut host);
            }
            let app_btn = center(&mut host, "header-appearance");
            click(&mut host, app_btn, PointerButton::Primary);
            assert_blocked(&mut host, listing, &alpha, "popover");
            esc(&mut host);

            click(&mut host, listing, PointerButton::Secondary);
            assert_blocked(&mut host, listing, &alpha, "menu");
            esc(&mut host);

            let note = Location::local(ap.join("note.txt"));
            host.runtime().update(move |a, tx| {
                a.browser
                    .select_entries_by_location_at(0, std::slice::from_ref(&note));
                shell::settle(a, tx);
                let _ = commands::run(a, "rename", On::Focus, tx);
            });
            idle(&mut host);
            assert_blocked(&mut host, listing, &alpha, "rename");
            esc(&mut host);

            assert!(!mouse_history_blocked(host.app()));
            click(&mut host, listing, PointerButton::Back);
            wait_loc(&mut host, &root);
        },
    );
}

const VIEW_ROOTS: [&str; 3] = ["columns-host", "icons-pane", "list-pane"];
const FRAME_DT: f64 = 1.0 / 60.0;

fn ctrl() -> Mods {
    Mods {
        ctrl: true,
        cmd: true,
        ..Mods::default()
    }
}

fn assert_surface_backing(host: &Offscreen, key: &str, transparent: bool, ctx: &str) {
    let surface = host
        .runtime_ref()
        .elements()
        .into_iter()
        .find(|e| !e.exiting && e.key.as_deref() == Some(key))
        .unwrap_or_else(|| panic!("{ctx}: {key} mounted"));
    if transparent {
        assert_eq!(
            surface.fill,
            Color::TRANSPARENT,
            "{ctx}: {key} no double-composite"
        );
    } else {
        assert_eq!(
            surface.fill,
            host.app().look.kit.c.bg_base,
            "{ctx}: {key} bg_base"
        );
        assert_eq!(surface.fill.a, 1.0, "{ctx}: {key} opaque alpha");
    }
}

fn assert_body_files_fill(host: &Offscreen, transparent: bool, ctx: &str) {
    assert_surface_backing(host, "body-files", transparent, ctx);
}

/// Where the files area and each entry in it are drawn.
fn files_and_entries(host: &Offscreen) -> ([f32; 4], Vec<(String, [f32; 4])>) {
    let elements = host.runtime_ref().elements();
    let files = elements[element_index(host, FILES_KEY)].rect;
    let entries = elements
        .into_iter()
        .filter(|e| !e.exiting)
        .filter_map(|e| Some((e.key?, e.rect)))
        .filter(|(key, _)| key.starts_with("row-") || key.starts_with("line-"))
        .collect();
    (files, entries)
}

fn assert_view_switch_frames(
    host: &mut Offscreen,
    root_key: &str,
    header_key: Option<&str>,
    transparent: bool,
    ctx: &str,
) {
    let mut landed = None;
    for frame in 0..8 {
        host.step_virtual(if frame == 0 { 0.0 } else { FRAME_DT });
        assert_body_files_fill(host, transparent, ctx);
        let drawn = files_and_entries(host);
        assert!(!drawn.1.is_empty(), "{ctx} frame {frame}: entries shown");
        assert_eq!(
            *landed.get_or_insert_with(|| drawn.clone()),
            drawn,
            "{ctx} frame {frame}: the files area must not slide, nor its entries lay out again"
        );
        let elements = host.runtime_ref().elements();
        for key in VIEW_ROOTS {
            let exiting = elements
                .iter()
                .any(|e| e.exiting && e.key.as_deref() == Some(key));
            assert!(
                !exiting,
                "{ctx} frame {frame}: {key} must not linger exiting"
            );
        }
        let root = elements
            .iter()
            .find(|e| !e.exiting && e.key.as_deref() == Some(root_key))
            .unwrap_or_else(|| panic!("{ctx} frame {frame}: {root_key} mounted"));
        assert_eq!(root.opacity, 1.0, "{ctx} frame {frame}: {root_key} opacity");
        if let Some(header) = header_key {
            let bar = elements
                .iter()
                .find(|e| !e.exiting && e.key.as_deref() == Some(header))
                .unwrap_or_else(|| panic!("{ctx} frame {frame}: {header} mounted"));
            assert_eq!(bar.opacity, 1.0, "{ctx} frame {frame}: {header} opacity");
        }
    }
}

fn configure_look(host: &mut Offscreen, transparent: bool, reduce_motion: bool) {
    host.runtime().update(move |app, tx| {
        shell::saved(app).change(|s| s.reduce_motion = reduce_motion);
        shell::saved(app).change_transparency(|t| {
            t.enabled = transparent;
            t.background_transparency = 15;
            t.raised_surface_transparency = 10;
        });
        shell::follow_look(app);
        tx.instant();
    });
    idle(host);
}

#[test]
fn view_switches_never_crossfade_or_drop_opaque_backing() {
    let switches = [
        ('2', "icons-pane", Some("icons-header"), "Columns->Icons"),
        ('3', "list-pane", Some("list-header"), "Icons->List"),
        ('2', "icons-pane", Some("icons-header"), "List->Icons"),
        ('1', "columns-host", None, "Icons->Columns"),
        ('3', "list-pane", Some("list-header"), "Columns->List"),
        ('1', "columns-host", None, "List->Columns"),
    ];
    let cases = [
        ("opaque-animated", false, false),
        ("opaque-reduce-motion", false, true),
        ("transparent-animated", true, false),
    ];

    hosted_with(
        "shell::chrome::tests",
        "columns",
        "transparency_enabled = false\nreduce_motion = false\n".to_owned(),
        "view_switches_never_crossfade_or_drop_opaque_backing",
        |mut host| {
            let dir = tempfile::tempdir().expect("tempdir");
            let child = dir.path().join("documents");
            std::fs::create_dir(&child).expect("documents");
            std::fs::write(child.join("note.txt"), b"hello\n").expect("note");
            std::fs::write(dir.path().join("readme.md"), b"hi\n").expect("readme");
            let root = Location::local(dir.path());
            host.app().open(root.clone());
            wait_loc(&mut host, &root);

            for (label, transparent, reduce_motion) in cases {
                configure_look(&mut host, transparent, reduce_motion);
                assert_body_files_fill(&host, transparent, &format!("{label} at rest"));
                for (digit, root_key, header_key, step) in switches {
                    send_key(
                        &mut host,
                        KeyEvent {
                            key: Key::Command(digit),
                            mods: ctrl(),
                        },
                    );
                    let ctx = format!("{label} {step}");
                    assert_view_switch_frames(&mut host, root_key, header_key, transparent, &ctx);
                }
            }

            // Toggling transparency off restores opaque backing without restart, and opening
            // a child column on a later commit still animates normally.
            configure_look(&mut host, false, false);
            assert_body_files_fill(&host, false, "live toggle transparency off");
            send_key(
                &mut host,
                KeyEvent {
                    key: Key::Enter,
                    mods: Mods::default(),
                },
            );
            let child_loaded = host.run_until(PATIENCE, |h| {
                h.app()
                    .browser()
                    .column_snapshot(1)
                    .is_some_and(|c| !c.loading)
            });
            assert!(child_loaded, "child column loaded after view round-trip");
            assert!(
                host.step_virtual(FRAME_DT),
                "child column entrance still animates after view switch"
            );
        },
    );
}

fn write_overrides(host: &mut Offscreen, toml: &str) {
    let reloads = shell::themes(host.app()).overrides_reload_count();
    let path = strata_core::storage::config_directory().join("overrides.toml");
    std::fs::write(path, toml).expect("overrides.toml");
    assert!(host.run_until(PATIENCE, |h| {
        shell::themes(h.app()).overrides_reload_count() > reloads
    }));
    host.runtime().update(|_, tx| tx.instant());
    idle(host);
}

#[test]
fn floating_cards_show_one_layer_of_the_window_behind_them() {
    hosted_with(
        "shell::chrome::tests",
        "columns",
        "transparency_enabled = false\nreduce_motion = true\n".to_owned(),
        "floating_cards_show_one_layer_of_the_window_behind_them",
        |mut host| {
            let dir = tempfile::tempdir().expect("tempdir");
            std::fs::write(dir.path().join("notes.txt"), b"hi\n").expect("notes");
            let root = Location::local(dir.path());
            host.app().open(root.clone());
            wait_loc(&mut host, &root);
            configure_look(&mut host, true, true);

            let cases = [
                ("no cards", "", false, None),
                ("sidebar only", "sidebar.card.margin = 10\n", true, None),
                ("pane unfilled", "pane.card.radius = 20\n", true, None),
                (
                    "pane filled",
                    "pane.card = { margin = 10, fill = \"#ff000080\" }\n",
                    true,
                    Some("#ff000080"),
                ),
                (
                    "filled, not floating",
                    "pane.card.fill = \"#ff000080\"\n",
                    false,
                    Some("#ff000080"),
                ),
            ];
            for (label, toml, backdrop, fill) in cases {
                write_overrides(&mut host, toml);
                let fill = fill.map_or(Color::TRANSPARENT, |hex| {
                    strata_kit::theme::Rgba8::parse(hex).unwrap().color()
                });
                for (digit, view) in [('1', "columns"), ('2', "icons"), ('3', "list")] {
                    send_key(
                        &mut host,
                        KeyEvent {
                            key: Key::Command(digit),
                            mods: ctrl(),
                        },
                    );
                    idle(&mut host);
                    let ctx = format!("{label}, {view}");
                    let window = host.app().look.kit.c.bg_base;
                    let elements = host.runtime_ref().elements();
                    let elements: Vec<_> = elements.into_iter().filter(|e| !e.exiting).collect();
                    let of = |key| elements.iter().find(|e| e.key.as_deref() == Some(key));
                    let beside = of("body-beside").expect("body").fill;
                    assert_eq!(beside == window, backdrop, "{ctx}: window behind the cards");
                    assert_eq!(of("body-files").expect("files").fill, fill, "{ctx}");
                    let painted = painted_as_window(&host);
                    if !backdrop && fill == Color::TRANSPARENT {
                        assert!(!painted.is_empty(), "{ctx}: the view's own background");
                    } else {
                        assert_eq!(painted, [""; 0], "{ctx}: painted twice");
                    }
                }
            }

            configure_look(&mut host, false, true);
            write_overrides(&mut host, "pane.card.fill = \"#00ff0080\"\n");
            open_text_preview(&mut host, Location::local(dir.path().join("notes.txt")));
            let painted = painted_as_window(&host);
            assert_eq!(painted, [""; 0], "opaque window, text preview");
        },
    );
}

#[test]
fn bars_float_over_the_window_and_strips_in_the_pane_take_their_own_colours() {
    hosted_with(
        "shell::chrome::tests",
        "list",
        "transparency_enabled = false\nreduce_motion = true\n".to_owned(),
        "bars_float_over_the_window_and_strips_in_the_pane_take_their_own_colours",
        |mut host| {
            let dir = tempfile::tempdir().expect("tempdir");
            std::fs::write(dir.path().join("notes.txt"), b"hi\n").expect("notes");
            let root = Location::local(dir.path());
            host.app().open(root.clone());
            wait_loc(&mut host, &root);
            configure_look(&mut host, true, true);

            let red = strata_kit::theme::Rgba8::parse("#ff000080")
                .unwrap()
                .color();
            let cases = [
                ("", [false, false]),
                ("header.card.margin = 10\n", [true, false]),
                ("footer.card.radius = 14\n", [false, true]),
                ("header.card.fill = \"#ff000080\"\n", [false, false]),
            ];
            for (toml, floats) in cases {
                write_overrides(&mut host, toml);
                let window = host.app().look.kit.c.bg_base;
                for (key, floats) in ["header", "footer"].into_iter().zip(floats) {
                    let behind = parent_of(&host, key).fill;
                    let want = if floats { window } else { Color::TRANSPARENT };
                    assert_eq!(behind, want, "{toml:?}: behind the {key}");
                }
                assert!(!painted_as_window(&host).is_empty(), "{toml:?}: the view");
            }
            assert_eq!(element(&host, "header").fill, red);

            let deep = host.app().look.kit.c.bg_deep;
            for (token, key) in [
                ("pane.header", "list-header"),
                ("list.heading", "list-header-backdrop"),
            ] {
                assert_eq!(element(&host, key).fill, deep, "{key}: default");
                write_overrides(
                    &mut host,
                    &format!("[{token}]\nfill = \"#ff000080\"\nborder = \"#ff000080\"\n"),
                );
                let strip = element(&host, key);
                assert_eq!((strip.fill, strip.border_color), (red, Some(red)), "{key}");
            }
        },
    );
}

fn element(host: &Offscreen, key: &str) -> rune::ElementInfo {
    let index = element_index(host, key);
    host.runtime_ref().elements().swap_remove(index)
}

fn parent_of(host: &Offscreen, key: &str) -> rune::ElementInfo {
    let path = element(host, key).path;
    let (parent, _) = path.rsplit_once('/').expect("a parent");
    let mut elements = host.runtime_ref().elements().into_iter();
    elements
        .find(|e| !e.exiting && e.path == parent)
        .unwrap_or_else(|| panic!("{key}: parent {parent}"))
}

fn open_text_preview(host: &mut Offscreen, file: Location) {
    host.runtime().update(move |app, tx| {
        let select = shell::shown_view(app).expect("view").rows.select_only;
        select(app, (0, shell::id_of(app, &file)), tx);
        tx.focus(shell::view_focus(app).expect("focus").to_owned(), true);
    });
    idle(host);
    send_key(
        host,
        KeyEvent {
            key: Key::Text(" ".into()),
            mods: Mods::default(),
        },
    );
    let code = crate::preview::viewer::CODE_KEY;
    assert!(host.run_until(PATIENCE, |h| {
        let mut elements = h.runtime_ref().elements().into_iter();
        elements.any(|e| !e.exiting && e.key.as_deref() == Some(code))
    }));
    idle(host);
}

/// The paths of what is drawn in the pane with the window's background as its fill.
fn painted_as_window(host: &Offscreen) -> Vec<String> {
    let window = host.app().look.kit.c.bg_base;
    let elements = host.runtime_ref().elements().into_iter();
    elements
        .filter(|e| !e.exiting && e.path.contains("body-files") && e.fill == window)
        .map(|e| e.path)
        .collect()
}

fn element_index(host: &Offscreen, key: &str) -> usize {
    host.runtime_ref()
        .elements()
        .into_iter()
        .position(|e| !e.exiting && e.key.as_deref() == Some(key))
        .unwrap_or_else(|| panic!("expected mounted element {key}"))
}

fn focused_key(host: &mut Offscreen) -> Option<String> {
    let mut key = None;
    host.runtime()
        .update(|_, tx| key = tx.focused().map(str::to_owned));
    idle(host);
    key
}

fn has_element(host: &Offscreen, key: &str) -> bool {
    host.runtime_ref()
        .elements()
        .iter()
        .any(|e| !e.exiting && e.key.as_deref() == Some(key))
}

fn show_pinned_dock_card(host: &mut Offscreen) -> strata_components::progress_dock::OpId {
    let mut op_id = 0;
    host.runtime().update(|app, tx| {
        let card = strata_components::progress_dock::NoticeCard {
            icon: strata_kit::icons::IconName::Copy,
            title: "Copy complete".into(),
            text: "20 items copied".into(),
            action: "Complete".into(),
            shown_for: 15.0,
        };
        op_id = crate::transfer::show_notice_card(app, card, |_, _| {}, tx);
    });
    host.step_virtual(0.0);
    let pin = center(host, &format!("dock-card-{op_id}-pin"));
    click(host, pin, PointerButton::Primary);
    op_id
}

fn enqueue_finished_job(host: &mut Offscreen, folder: &std::path::Path, file: &str) {
    use strata_components::progress_dock::jobs::JobStatus;
    use strata_fs::services::{InvocationSource, JobRequest};

    let act_dir = strata_core::storage::config_directory().join("actions/repro-job");
    std::fs::create_dir_all(&act_dir).expect("action dir");
    std::fs::write(
        act_dir.join("action.toml"),
        "schema_version = 1\nid = \"repro-job\"\nname = \"Repro Job\"\nmenu = \"top\"\n\
         [when]\nextensions = [\"txt\"]\n\
         [run]\nruntime = \"command\"\nprogram = \"/bin/sh\"\nargs = [\"-c\", \"printf 'REPRO_OK\\\\n'\"]\n",
    )
    .expect("action.toml");
    host.runtime().update(|app, _| {
        crate::custom_actions::shared_registry(app);
    });
    assert!(host.run_until(PATIENCE, |h| {
        h.app()
            .custom_actions
            .catalog()
            .is_some_and(|c| !c.actions().is_empty())
    }));
    let target = folder.join(file);
    let parent = folder.to_path_buf();
    host.runtime().update(move |app, tx| {
        let action = app.custom_actions.catalog().unwrap().actions()[0].clone();
        assert!(
            crate::custom_actions::shared_jobs(app)
                .enqueue(JobRequest {
                    action,
                    inputs: vec![target],
                    parent,
                    source: InvocationSource::Selection,
                })
                .is_ok()
        );
        app.custom_actions.jobs_state.open(tx);
    });
    assert!(host.run_until(PATIENCE, |h| {
        h.app()
            .custom_actions
            .job_rows
            .first()
            .is_some_and(|r| r.status == JobStatus::Succeeded)
    }));
    idle(host);
}

fn assert_jobs_above_dock(
    host: &mut Offscreen,
    folder: &std::path::Path,
    op_id: strata_components::progress_dock::OpId,
    listing_focus: &str,
) {
    let focus = listing_focus.to_owned();
    host.runtime().update(move |_, tx| tx.focus(focus, true));
    idle(host);
    enqueue_finished_job(host, folder, "sample.txt");

    assert!(
        element_index(host, "dock") < element_index(host, "jobs-list"),
        "modal jobs-list must paint above non-modal progress dock"
    );

    let details_pt = center(host, "jobs-row-1-details");
    click(host, details_pt, PointerButton::Primary);
    assert!(host.app().custom_actions.jobs_state.is_expanded(1));
    assert!(has_element(host, "jobs-row-1-output"));

    let minimize_pt = center(host, "jobs-minimize");
    click(host, minimize_pt, PointerButton::Primary);
    assert!(!host.app().custom_actions.jobs_state.is_open());
    assert!(has_element(host, "dock"));

    let focus = listing_focus.to_owned();
    host.runtime().update(move |app, tx| {
        tx.focus(focus, true);
        app.custom_actions.jobs_state.open(tx);
    });
    idle(host);
    assert!(element_index(host, "dock") < element_index(host, "jobs-list"));
    esc(host);
    assert!(!host.app().custom_actions.jobs_state.is_open());
    assert_eq!(focused_key(host).as_deref(), Some(listing_focus));

    // Re-open Jobs and clear finished job while dock remains mounted underneath.
    host.runtime()
        .update(|app, tx| app.custom_actions.jobs_state.open(tx));
    idle(host);
    let clear_pt = center(host, "jobs-clear");
    click(host, clear_pt, PointerButton::Primary);
    assert!(
        host.app().custom_actions.job_rows.is_empty()
            && !host.app().custom_actions.jobs_state.is_open()
    );

    // Once Jobs closes, the pinned dock card underneath accepts clicks normally.
    let complete_pt = center(host, &format!("dock-card-{op_id}-complete"));
    click(host, complete_pt, PointerButton::Primary);
    assert!(!has_element(host, "dock"));
}

#[test]
fn ambient_progress_dock_stacks_below_jobs_popovers_and_dialogs() {
    hosted_in(
        "shell::chrome::tests",
        "columns",
        "ambient_progress_dock_stacks_below_jobs_popovers_and_dialogs",
        |mut host| {
            let dir = tempfile::tempdir().expect("tempdir");
            std::fs::write(dir.path().join("sample.txt"), b"hello\n").expect("sample");
            let root = Location::local(dir.path());
            host.app().open(root.clone());
            wait_loc(&mut host, &root);

            let listing_focus = shell::view_focus(host.app())
                .expect("view focus")
                .to_owned();
            let op_id = show_pinned_dock_card(&mut host);
            assert_jobs_above_dock(&mut host, dir.path(), op_id, &listing_focus);

            // Interactive overlays (Appearance popover, context menu) and Slot::Dialogs both
            // stack above dock, and Slot::Dialogs stacks above Jobs.
            let _op2 = show_pinned_dock_card(&mut host);
            let appearance_btn = center(&mut host, "header-appearance");
            click(&mut host, appearance_btn, PointerButton::Primary);
            assert!(
                element_index(&host, "dock") < element_index(&host, "appearance-popover"),
                "appearance popover must paint above progress dock"
            );
            esc(&mut host);

            host.runtime().update(|a, tx| {
                let _ = shell::show_view(a, "list", tx);
            });
            idle(&mut host);
            let listing_pt = center(&mut host, "body-files");
            click(&mut host, listing_pt, PointerButton::Secondary);
            assert!(
                element_index(&host, "dock") < element_index(&host, "menu-scrim"),
                "context menu must paint above progress dock"
            );
            esc(&mut host);

            host.runtime().update(|app, tx| {
                app.custom_actions.jobs_state.open(tx);
                crate::error_dialog::show(
                    app,
                    crate::error_dialog::Error::new("Stack check", "Above popovers"),
                );
            });
            idle(&mut host);
            assert!(element_index(&host, "dock") < element_index(&host, "jobs-list"));
            assert!(element_index(&host, "jobs-list") < element_index(&host, "error-dialog"));
        },
    );
}

struct TabSwitchCheck<'a> {
    before_tab: crate::slots::TabKey,
    view_root: &'a str,
    transparent: bool,
    expect_underline_motion: bool,
    ctx: &'a str,
}

fn assert_tab_switch_frames(host: &mut Offscreen, check: &TabSwitchCheck<'_>) {
    let mut underline_moved = false;
    let mut tab_key = String::new();
    for frame in 0..8 {
        let animating = host.step_virtual(if frame == 0 { 0.0 } else { FRAME_DT });
        if frame == 0 {
            let after_tab = shell::tabs::shown_tab(host.app());
            assert_ne!(
                after_tab, check.before_tab,
                "{}: tab must switch",
                check.ctx
            );
            tab_key = format!("tab-{}", after_tab.0);
        }
        if frame == 1 {
            underline_moved = animating;
        }
        assert_surface_backing(host, "window-frame", check.transparent, check.ctx);
        assert_body_files_fill(host, check.transparent, check.ctx);
        let elements = host.runtime_ref().elements();
        let exiting_tab = elements
            .iter()
            .any(|e| e.exiting && e.key.as_deref().is_some_and(|key| key.starts_with("tab-")));
        assert!(
            !exiting_tab,
            "{} frame {frame}: tab-* must not exit-fade",
            check.ctx
        );
        for key in [
            tab_key.as_str(),
            "header",
            "sidebar",
            "body-files",
            check.view_root,
            "footer",
        ] {
            let el = elements
                .iter()
                .find(|e| !e.exiting && e.key.as_deref() == Some(key))
                .unwrap_or_else(|| panic!("{} frame {frame}: {key} mounted", check.ctx));
            assert_eq!(
                el.opacity, 1.0,
                "{} frame {frame}: {key} opacity",
                check.ctx
            );
        }
    }
    if check.expect_underline_motion {
        assert!(
            underline_moved,
            "{}: tab-strip underline must still animate on tab switch",
            check.ctx,
        );
    }
}

fn open_tab(host: &mut Offscreen, loc: &Location, count: usize) {
    send_key(
        host,
        KeyEvent {
            key: Key::Text("t".into()),
            mods: ctrl(),
        },
    );
    assert!(host.run_until(PATIENCE, |h| shell::tabs::tabs(h.app()).len() == count));
    host.app().open(loc.clone());
    wait_loc(host, loc);
}

fn assert_tab_switch_modes(
    host: &mut Offscreen,
    label: &str,
    transparent: bool,
    reduce_motion: bool,
) {
    const MODES: [(char, &str, &str); 3] = [
        ('1', "columns-host", "columns"),
        ('2', "icons-pane", "icons"),
        ('3', "list-pane", "list"),
    ];
    configure_look(host, transparent, reduce_motion);
    assert_surface_backing(host, "window-frame", transparent, label);
    for (digit, view_root, mode_label) in MODES {
        send_key(
            host,
            KeyEvent {
                key: Key::Command(digit),
                mods: ctrl(),
            },
        );
        idle(host);
        // First switch catches up the parked tab to the new view mode; second switches back
        // within the same view mode (where the tab-strip underline still animates).
        for (key, dir_label) in [(Key::PageDown, "next"), (Key::PageUp, "prev")] {
            let before_tab = shell::tabs::shown_tab(host.app());
            send_key(host, KeyEvent { key, mods: ctrl() });
            let ctx = format!("{label} {mode_label} {dir_label}");
            assert_tab_switch_frames(
                host,
                &TabSwitchCheck {
                    before_tab,
                    view_root,
                    transparent,
                    expect_underline_motion: !reduce_motion && dir_label == "prev",
                    ctx: &ctx,
                },
            );
        }
    }
}

#[test]
fn tab_switches_never_crossfade_or_drop_opaque_backing() {
    let cases = [
        ("opaque-animated", false, false),
        ("transparent-animated", true, false),
        ("opaque-reduce-motion", false, true),
    ];

    hosted_with(
        "shell::chrome::tests",
        "columns",
        "transparency_enabled = false\nreduce_motion = false\n".to_owned(),
        "tab_switches_never_crossfade_or_drop_opaque_backing",
        |mut host| {
            let dir = tempfile::tempdir().expect("tempdir");
            let tabs: Vec<Location> = ["alpha", "beta"]
                .into_iter()
                .map(|name| {
                    let folder = dir.path().join(name);
                    let child = folder.join("documents");
                    std::fs::create_dir_all(&child).expect("folder");
                    std::fs::write(child.join("note.txt"), b"hello\n").expect("note");
                    std::fs::write(folder.join("readme.md"), b"hi\n").expect("readme");
                    Location::local(folder)
                })
                .collect();

            host.app().open(tabs[0].clone());
            wait_loc(&mut host, &tabs[0]);
            open_tab(&mut host, &tabs[1], 2);

            for (label, transparent, reduce_motion) in cases {
                assert_tab_switch_modes(&mut host, label, transparent, reduce_motion);
            }

            // Live transparency toggle restores opaque window-frame backing; opening and closing
            // a tab stays solid; in-tab animations still run on a subsequent commit.
            configure_look(&mut host, false, false);
            send_key(
                &mut host,
                KeyEvent {
                    key: Key::Command('1'),
                    mods: ctrl(),
                },
            );
            idle(&mut host);
            assert_surface_backing(&host, "window-frame", false, "live toggle opaque");
            for (ch, ctx) in [("t", "Ctrl+T new tab"), ("w", "Ctrl+W close tab")] {
                let before_tab = shell::tabs::shown_tab(host.app());
                send_key(
                    &mut host,
                    KeyEvent {
                        key: Key::Text(ch.into()),
                        mods: ctrl(),
                    },
                );
                assert_tab_switch_frames(
                    &mut host,
                    &TabSwitchCheck {
                        before_tab,
                        view_root: "columns-host",
                        transparent: false,
                        expect_underline_motion: false,
                        ctx,
                    },
                );
            }
            idle(&mut host);

            send_key(
                &mut host,
                KeyEvent {
                    key: Key::Enter,
                    mods: Mods::default(),
                },
            );
            let child_loaded = host.run_until(PATIENCE, |h| {
                h.app()
                    .browser()
                    .column_snapshot(1)
                    .is_some_and(|c| !c.loading)
            });
            assert!(child_loaded, "child column loaded after tab switches");
            assert!(
                host.step_virtual(FRAME_DT),
                "child column entrance still animates after tab switch"
            );
        },
    );
}

#[test]
fn closing_dialog_over_settings_blocks_clicks_until_fade_settles() {
    hosted_with(
        "shell::chrome::tests",
        "columns",
        "reduce_motion = false\n".to_owned(),
        "closing_dialog_over_settings_blocks_clicks_until_fade_settles",
        |mut host| {
            host.runtime().update(|a, tx| {
                let _ = commands::run(a, "settings", On::Focus, tx);
            });
            idle(&mut host);
            let nav_at = center(&mut host, "settings-nav-theme");

            host.runtime().update(|a, _| {
                crate::error_dialog::show(
                    a,
                    crate::error_dialog::Error::new("Delete failed", "Permission denied"),
                );
            });
            for _ in 0..20 {
                let _ = host.step_virtual(FRAME_DT);
            }
            let has_key = |h: &Offscreen, key: &str| {
                h.runtime_ref()
                    .elements()
                    .iter()
                    .any(|e| !e.exiting && e.key.as_deref() == Some(key))
            };
            let has_shield = |h: &Offscreen| {
                h.runtime_ref().elements().iter().any(|e| {
                    e.key.as_deref() == Some(strata_components::dialog::CLOSING_SHIELD_KEY)
                })
            };
            assert!(has_shield(&host), "shield must arm above open Settings");

            let step_click = |h: &mut Offscreen, (x, y): (f32, f32)| {
                let rt = h.runtime();
                rt.pointer_move(x, y);
                rt.pointer_down(x, y);
                rt.pointer_up(x, y);
                let _ = h.step_virtual(FRAME_DT);
            };
            step_click(&mut host, (10.0, 10.0));
            let _ = host.step_virtual(0.02);
            assert!(
                !has_key(&host, "error-dialog")
                    && host.app().settings_dialog.is_open()
                    && has_shield(&host),
                "closing shield must remain mounted above Settings during exit fade"
            );

            // Mid-fade unrelated non-input rebuilds and clicks on/outside Settings must stay blocked.
            host.runtime().update(|_, _| {});
            let _ = host.step_virtual(FRAME_DT);
            step_click(&mut host, nav_at);
            step_click(&mut host, (10.0, 10.0));
            assert!(
                host.app().settings_dialog.is_open()
                    && has_key(&host, "settings-nav-general")
                    && !has_key(&host, "settings-theme-add"),
                "Settings must stay open and not activate controls mid-fade"
            );

            for _ in 0..35 {
                let _ = host.step_virtual(FRAME_DT);
            }
            assert!(!has_shield(&host), "closing shield unmounts once faded");

            step_click(&mut host, nav_at);
            idle(&mut host);
            assert!(
                has_key(&host, "settings-theme-add"),
                "Settings controls work again after fade settles"
            );
        },
    );
}

#[test]
fn header_plugin_pills_render_follow_active_depth_and_copy_with_notice() {
    use crate::plugins::{ComposedDirectoryAnnotation, annotations::compose::ComposedHeaderBadge};
    use strata_plugin_ir::{AnnotationTone, HeaderBadge};

    hosted_in(
        "shell::chrome::tests",
        "columns",
        "header_plugin_pills_render_follow_active_depth_and_copy_with_notice",
        |mut host| {
            let root = tempfile::tempdir().expect("tempdir");
            let repo = root.path().join("repo");
            std::fs::create_dir(&repo).unwrap();
            std::fs::write(repo.join("README.md"), "hi").unwrap();
            let root_loc = Location::local(root.path());
            let repo_loc = Location::local(&repo);

            host.app().open(root_loc.clone());
            wait_loc(&mut host, &root_loc);
            send_key(
                &mut host,
                KeyEvent {
                    key: Key::Right,
                    mods: Mods::default(),
                },
            );
            wait_loc(&mut host, &repo_loc);

            const PILL_KEY: &str = "header-plugin-pill-strata.git-status-branch";
            host.runtime().update({
                let repo_loc = repo_loc.clone();
                let root_path = repo.clone();
                move |app, _| {
                    app.plugins.set_globally_enabled(true);
                    app.plugins.inject_annotation_for_test(
                        repo_loc,
                        Some(root_path),
                        ComposedDirectoryAnnotation {
                            columns: Vec::new(),
                            header_badges: vec![ComposedHeaderBadge {
                                plugin_id: "strata.git-status".into(),
                                plugin_name: "Git Status".into(),
                                badge: HeaderBadge {
                                    id: Some("branch".into()),
                                    text: "strata-next".into(),
                                    icon: Some("strata-git-branch".into()),
                                    tone: AnnotationTone::Neutral,
                                    color: None,
                                    copy_text: Some("strata-next".into()),
                                },
                            }],
                            items: Default::default(),
                        },
                    );
                }
            });
            idle(&mut host);

            let has_pill = |h: &Offscreen| {
                !crate::test_support::view::all(&h.tree(), &|n| n["key"] == PILL_KEY).is_empty()
            };
            assert!(has_pill(&host));
            assert_ne!(super::header_last(host.app()), PILL_KEY);

            let at = center(&mut host, PILL_KEY);
            click(&mut host, at, PointerButton::Primary);
            let notices = crate::transfer::dock_notices(host.app());
            assert!(
                notices.iter().any(|n| n.text == "Copied “strata-next”"),
                "expected copy notice, got: {:?}",
                notices.iter().map(|n| &n.text).collect::<Vec<_>>()
            );

            host.runtime().update(|_, tx| {
                tx.focus(crate::columns::VIEW, false);
            });
            idle(&mut host);
            send_key(
                &mut host,
                KeyEvent {
                    key: Key::Left,
                    mods: Mods::default(),
                },
            );
            wait_loc(&mut host, &root_loc);
            assert!(!has_pill(&host));
        },
    );
}
