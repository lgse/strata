// SPDX-License-Identifier: MIT

use std::path::Path;

use rune::{Key, Mods, Tx};

use super::{MODULE, active, chooser_request, ctrl, key, open_req, pat_filter, spawn_chooser};
use crate::{
    App,
    chooser::{ChooserPrompt, NAME_KEY},
    host::offscreen::Offscreen,
    portal::{ChooserKind, ChooserRequest, DestinationCheck, PortalChoice},
    shell,
    startup::UiThread,
    test_support::{
        fixture, in_own_process,
        view::{idle, press},
    },
};

fn focused_key(h: &mut Offscreen) -> Option<String> {
    h.runtime().presented_focus_key().map(str::to_owned)
}
fn focus_key(h: &mut Offscreen, k: &'static str) {
    h.runtime()
        .update(move |_: &mut App, tx: &mut Tx| tx.focus(k, true));
    idle(h);
}
fn shift() -> Mods {
    Mods {
        shift: true,
        ..Default::default()
    }
}
fn save_with_options(dir: &Path) -> ChooserRequest {
    let mut req = chooser_request(
        dir.to_path_buf(),
        ChooserKind::SaveFile {
            current_name: Some("report.draft.pdf".into()),
        },
        vec![pat_filter("PDF", "*.pdf"), pat_filter("All files", "*")],
    );
    req.choices = vec![
        PortalChoice {
            id: "encoding".into(),
            label: "Encoding".into(),
            pairs: vec![
                ("utf8".into(), "UTF-8".into()),
                ("latin1".into(), "ISO-8859-1".into()),
            ],
            initial_selection: "utf8".into(),
        },
        PortalChoice {
            id: "embed".into(),
            label: "Embed fonts".into(),
            pairs: vec![],
            initial_selection: "true".into(),
        },
    ];
    req
}

fn check_cycle(h: &mut Offscreen, view: &'static str, stops: &[&str], stem_end: Option<usize>) {
    focus_key(h, view);
    press(h, Key::Tab, shift());
    assert_eq!(focused_key(h).as_deref(), Some(view));
    for stop in stops {
        key(h, Key::Tab);
        let cur = focused_key(h);
        assert_ne!(cur.as_deref(), Some("chooser-cancel"));
        assert_ne!(cur.as_deref(), Some("chooser-accept"));
        assert_eq!(cur.as_deref(), Some(*stop));
        if let Some(end) = stem_end.filter(|_| *stop == NAME_KEY) {
            let a = active(h);
            assert!(a.name.focused && (a.name.anchor, a.name.focus) == (0, end));
        }
    }
    if let Some(mid) = stops.get(1..stops.len().saturating_sub(1)) {
        for stop in mid.iter().rev() {
            press(h, Key::Tab, shift());
            assert_eq!(focused_key(h).as_deref(), Some(*stop));
        }
    }
    press(h, Key::Tab, shift());
    assert_eq!(focused_key(h).as_deref(), Some(view));
    assert!(!h.app().chooser.name_focused());
}

#[test]
fn tenxer_chooser_tab_cycles_and_yields_while_default_mode_visits_actions() {
    in_own_process(
        &format!(
            "{MODULE}::tenxer_tab::tenxer_chooser_tab_cycles_and_yields_while_default_mode_visits_actions"
        ),
        &[],
        || {
            let ui = UiThread::claim().expect("UI thread");
            let folder = fixture();

            // 1. SaveFile with filters/choices: cycle, stem select, header/sidebar jumps, and modal/overlay yields.
            {
                let (mut h, chosen) = spawn_chooser(
                    ui,
                    "list",
                    "tenxer_mode = true\n",
                    save_with_options(folder.path()),
                    None,
                );
                let view = shell::view_focus(h.app()).unwrap();
                let stops = [
                    "header-sidebar-toggle",
                    NAME_KEY,
                    "chooser-filter-trigger",
                    "chooser-choice-0-encoding-trigger",
                    "chooser-choice-1-embed",
                ];
                check_cycle(&mut h, view, &stops, Some(12));

                key(&mut h, Key::Tab);
                press(&mut h, Key::Tab, shift());
                assert_eq!(focused_key(&mut h).as_deref(), Some(view));
                focus_key(&mut h, "header-appearance");
                key(&mut h, Key::Tab);
                assert_eq!(focused_key(&mut h).as_deref(), Some(NAME_KEY));
                for mods in [Mods::default(), shift()] {
                    focus_key(&mut h, "sidebar-place-home");
                    press(&mut h, Key::Tab, mods);
                    assert_eq!(focused_key(&mut h).as_deref(), Some(view));
                }

                // Yields to Ctrl+L, 10xer `g ` prompt, Appearance popover, filter dropdown, and Overwrite modal.
                press(&mut h, Key::Text("l".into()), ctrl());
                key(&mut h, Key::Tab);
                assert!(
                    h.app().location.is_editing()
                        && focused_key(&mut h).as_deref() != Some(NAME_KEY)
                );
                key(&mut h, Key::Escape);

                focus_key(&mut h, view);
                key(&mut h, Key::Text("g".into()));
                key(&mut h, Key::Text(" ".into()));
                key(&mut h, Key::Tab);
                assert!(h.app().tenxer.prompt.focused());
                key(&mut h, Key::Escape);

                focus_key(&mut h, "header-appearance");
                key(&mut h, Key::Enter);
                key(&mut h, Key::Tab);
                assert_eq!(
                    <crate::appearance::Appearance as crate::slots::Part>::keyboard(h.app()),
                    Some(crate::commands::Holds::Popover)
                );
                key(&mut h, Key::Escape);

                h.app_mut().chooser.active.as_mut().unwrap().filter_open = true;
                idle(&mut h);
                key(&mut h, Key::Tab);
                assert!(active(&h).filter_open);
                h.app_mut().chooser.active.as_mut().unwrap().filter_open = false;

                let existing = folder.path().join("report.draft.pdf");
                h.app_mut()
                    .chooser_dialog
                    .open(ChooserPrompt::Overwrite(DestinationCheck {
                        paths: vec![existing.clone()],
                        existing: vec![existing],
                    }));
                idle(&mut h);
                key(&mut h, Key::Tab);
                assert!(
                    h.app().chooser_dialog.prompt.is_some()
                        && focused_key(&mut h).as_deref() != Some(view)
                );
                assert!(chosen.borrow().is_none());
            }

            // 2. Open+read-only, Folder, Folder+choice, and Confined folder cycles.
            let mut fc = open_req(folder.path(), true, false);
            fc.choices = vec![PortalChoice {
                id: "ext".into(),
                label: "Auto ext".into(),
                pairs: vec![],
                initial_selection: "true".into(),
            }];
            for (req, stops) in [
                (
                    open_req(folder.path(), false, false),
                    &["header-sidebar-toggle", NAME_KEY, "chooser-read-only"][..],
                ),
                (
                    open_req(folder.path(), true, false),
                    &["header-sidebar-toggle"],
                ),
                (fc, &["header-sidebar-toggle", "chooser-choice-0-ext"]),
            ] {
                let (mut h, chosen) = spawn_chooser(ui, "list", "tenxer_mode = true\n", req, None);
                let view = shell::view_focus(h.app()).unwrap();
                check_cycle(&mut h, view, stops, None);
                assert!(chosen.borrow().is_none());
            }
            {
                let (mut h, chosen) = spawn_chooser(
                    ui,
                    "list",
                    "tenxer_mode = true\n",
                    open_req(folder.path(), true, false),
                    Some(folder.path().to_path_buf()),
                );
                let view = shell::view_focus(h.app()).unwrap();
                focus_key(&mut h, view);
                key(&mut h, Key::Tab);
                assert!(
                    focused_key(&mut h)
                        .as_deref()
                        .is_some_and(|k| k.starts_with("location-") || k.starts_with("header-"))
                );
                key(&mut h, Key::Tab);
                assert!(focused_key(&mut h).as_deref() == Some(view) && chosen.borrow().is_none());
            }

            // 3. Default mode Tab visits Cancel and Accept.
            {
                let (mut h, chosen) = spawn_chooser(
                    ui,
                    "list",
                    "tenxer_mode = false\n",
                    save_with_options(folder.path()),
                    None,
                );
                let visited: Vec<_> = (0..16)
                    .filter_map(|_| {
                        key(&mut h, Key::Tab);
                        focused_key(&mut h)
                    })
                    .collect();
                assert!(
                    visited.iter().any(|k| k == "chooser-cancel")
                        && visited.iter().any(|k| k == "chooser-accept")
                );
                assert!(chosen.borrow().is_none());
            }
        },
    );
}
