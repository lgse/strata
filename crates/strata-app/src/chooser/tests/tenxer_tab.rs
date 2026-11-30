// SPDX-License-Identifier: MIT

use std::path::{Path, PathBuf};

use rune::{Key, Mods, Tx};

use super::{Chosen, chooser_request, ctrl, run_chooser};
use crate::{
    App,
    chooser::{ChooserPrompt, NAME_KEY},
    host::offscreen::Offscreen,
    portal::{
        ChooserKind, ChooserRequest, DestinationCheck, FilterRule, PortalChoice, PortalFileFilter,
    },
    shell,
    test_support::view::{idle, press},
};

fn shift() -> Mods {
    Mods {
        shift: true,
        ..Mods::default()
    }
}

fn tab(host: &mut Offscreen) {
    press(host, Key::Tab, Mods::default());
}

fn shift_tab(host: &mut Offscreen) {
    press(host, Key::Tab, shift());
}

fn focused_key(host: &mut Offscreen) -> Option<String> {
    host.runtime().presented_focus_key().map(str::to_owned)
}

fn focus_key(host: &mut Offscreen, key: &'static str) {
    host.runtime().update(move |_: &mut App, tx: &mut Tx| {
        tx.focus(key, true);
    });
    idle(host);
}

fn save_with_filters_and_choices(dir: &Path) -> (ChooserRequest, Option<PathBuf>) {
    let filters = vec![
        PortalFileFilter {
            label: "PDF".into(),
            rules: vec![FilterRule::Pattern("*.pdf".into())],
        },
        PortalFileFilter {
            label: "All files".into(),
            rules: vec![FilterRule::Pattern("*".into())],
        },
    ];
    let kind = ChooserKind::SaveFile {
        current_name: Some("report.draft.pdf".into()),
    };
    let mut request = chooser_request(dir.to_path_buf(), kind, filters);
    request.choices = vec![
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
            pairs: Vec::new(),
            initial_selection: "true".into(),
        },
    ];
    (request, None)
}

fn open_with_read_only(dir: &Path) -> (ChooserRequest, Option<PathBuf>) {
    let kind = ChooserKind::Open {
        directory: false,
        multiple: false,
    };
    (chooser_request(dir.to_path_buf(), kind, Vec::new()), None)
}

fn folder_without_options(dir: &Path) -> (ChooserRequest, Option<PathBuf>) {
    let kind = ChooserKind::Open {
        directory: true,
        multiple: false,
    };
    (chooser_request(dir.to_path_buf(), kind, Vec::new()), None)
}

fn folder_with_choice(dir: &Path) -> (ChooserRequest, Option<PathBuf>) {
    let (mut request, root_limit) = folder_without_options(dir);
    request.choices = vec![PortalChoice {
        id: "ext".into(),
        label: "Automatic extension".into(),
        pairs: Vec::new(),
        initial_selection: "true".into(),
    }];
    (request, root_limit)
}

fn confined_folder(dir: &Path) -> (ChooserRequest, Option<PathBuf>) {
    let (request, _) = folder_without_options(dir);
    (request, Some(dir.to_path_buf()))
}

fn assert_name_stem_selected(host: &Offscreen, expected_end: usize, context: &str) {
    let active = host.app().chooser.active.as_ref().expect("active chooser");
    assert!(active.name.focused, "{context}: name must be focused");
    assert_eq!(
        (active.name.anchor, active.name.focus),
        (0, expected_end),
        "{context}: only filename stem before last dot must be selected"
    );
}

#[test]
fn tenxer_save_file_tab_cycles_header_name_stem_options_and_never_visits_actions() {
    run_chooser(
        "tenxer_tab::tenxer_save_file_tab_cycles_header_name_stem_options_and_never_visits_actions",
        "tenxer_mode = true\n",
        save_with_filters_and_choices,
        |mut host, chosen: Chosen, _folder| {
            let view = shell::view_focus(host.app()).expect("view focus");
            focus_key(&mut host, view);
            assert_eq!(focused_key(&mut host).as_deref(), Some(view));

            let stops = [
                "header-sidebar-toggle",
                NAME_KEY,
                "chooser-filter-trigger",
                "chooser-choice-0-encoding-trigger",
                "chooser-choice-1-embed",
            ];

            // Two full forward cycles: files -> header -> Name (stem selected) -> options -> files.
            for pass in 0..2 {
                for stop in stops {
                    tab(&mut host);
                    let current = focused_key(&mut host);
                    assert_ne!(current.as_deref(), Some("chooser-cancel"));
                    assert_ne!(current.as_deref(), Some("chooser-accept"));
                    assert_eq!(current.as_deref(), Some(stop), "pass {pass} -> {stop}");
                    if stop == NAME_KEY {
                        assert_name_stem_selected(&host, 12, "forward Tab into Name");
                    }
                }
                tab(&mut host);
                assert_eq!(
                    focused_key(&mut host).as_deref(),
                    Some(view),
                    "pass {pass}: back to files"
                );
            }

            // Shift+Tab from files stays on files and never reaches Cancel or Accept.
            shift_tab(&mut host);
            assert_eq!(focused_key(&mut host).as_deref(), Some(view));

            // Tab forward to the last option, then Shift+Tab backward through options -> Name -> files.
            for stop in stops {
                tab(&mut host);
                assert_eq!(focused_key(&mut host).as_deref(), Some(stop));
            }
            for stop in stops[1..stops.len() - 1].iter().rev() {
                shift_tab(&mut host);
                assert_eq!(focused_key(&mut host).as_deref(), Some(*stop));
                if *stop == NAME_KEY {
                    assert_name_stem_selected(&host, 12, "Shift+Tab back into Name");
                }
            }
            shift_tab(&mut host);
            assert_eq!(
                focused_key(&mut host).as_deref(),
                Some(view),
                "Shift+Tab from Name returns directly to files"
            );
            assert!(
                !host.app().chooser.name_focused(),
                "Name focus flag clears on Shift+Tab back to files"
            );

            // Shift+Tab from header returns to files; Tab from any header button enters Name.
            tab(&mut host);
            assert_eq!(
                focused_key(&mut host).as_deref(),
                Some("header-sidebar-toggle")
            );
            shift_tab(&mut host);
            assert_eq!(focused_key(&mut host).as_deref(), Some(view));

            focus_key(&mut host, "header-appearance");
            tab(&mut host);
            assert_eq!(focused_key(&mut host).as_deref(), Some(NAME_KEY));
            assert_name_stem_selected(&host, 12, "Tab from header-appearance into Name");

            // Tab and Shift+Tab from the sidebar return to files.
            focus_key(&mut host, "sidebar-place-home");
            tab(&mut host);
            assert_eq!(focused_key(&mut host).as_deref(), Some(view));
            focus_key(&mut host, "sidebar-place-home");
            shift_tab(&mut host);
            assert_eq!(focused_key(&mut host).as_deref(), Some(view));

            let active = host.app().chooser.active.as_ref().expect("active");
            assert_eq!(active.name.text, "report.draft.pdf");
            assert!(
                chosen.borrow().is_none(),
                "Tab cycling never accepts or cancels"
            );
        },
    );
}

fn assert_cycle_case(
    name: &str,
    build: fn(&Path) -> (ChooserRequest, Option<PathBuf>),
    stops: &[&str],
) {
    run_chooser(
        name,
        "tenxer_mode = true\n",
        build,
        |mut host, chosen, _| {
            let view = shell::view_focus(host.app()).expect("view focus");
            focus_key(&mut host, view);

            for stop in stops {
                tab(&mut host);
                let current = focused_key(&mut host);
                assert_ne!(current.as_deref(), Some("chooser-cancel"), "{name}");
                assert_ne!(current.as_deref(), Some("chooser-accept"), "{name}");
                assert_eq!(current.as_deref(), Some(*stop), "{name}: forward -> {stop}");
            }
            tab(&mut host);
            assert_eq!(
                focused_key(&mut host).as_deref(),
                Some(view),
                "{name}: forward wraps to files"
            );

            for stop in stops {
                tab(&mut host);
                assert_eq!(focused_key(&mut host).as_deref(), Some(*stop), "{name}");
            }
            if let Some(middle) = stops.get(1..stops.len().saturating_sub(1)) {
                for stop in middle.iter().rev() {
                    shift_tab(&mut host);
                    assert_eq!(
                        focused_key(&mut host).as_deref(),
                        Some(*stop),
                        "{name}: Shift+Tab -> {stop}"
                    );
                }
            }
            shift_tab(&mut host);
            assert_eq!(
                focused_key(&mut host).as_deref(),
                Some(view),
                "{name}: Shift+Tab returns to files"
            );
            assert!(chosen.borrow().is_none(), "{name}: request stays open");
        },
    );
}

#[test]
fn tenxer_open_with_read_only_cycles_header_name_and_read_only() {
    assert_cycle_case(
        "tenxer_tab::tenxer_open_with_read_only_cycles_header_name_and_read_only",
        open_with_read_only,
        &["header-sidebar-toggle", NAME_KEY, "chooser-read-only"],
    );
}

#[test]
fn tenxer_folder_without_options_cycles_files_and_header() {
    assert_cycle_case(
        "tenxer_tab::tenxer_folder_without_options_cycles_files_and_header",
        folder_without_options,
        &["header-sidebar-toggle"],
    );
}

#[test]
fn tenxer_folder_with_choice_cycles_header_and_choice_without_name() {
    assert_cycle_case(
        "tenxer_tab::tenxer_folder_with_choice_cycles_header_and_choice_without_name",
        folder_with_choice,
        &["header-sidebar-toggle", "chooser-choice-0-ext"],
    );
}

#[test]
fn tenxer_confined_chooser_tabs_into_location_header_and_back_to_files() {
    run_chooser(
        "tenxer_tab::tenxer_confined_chooser_tabs_into_location_header_and_back_to_files",
        "tenxer_mode = true\n",
        confined_folder,
        |mut host, chosen, _| {
            let view = shell::view_focus(host.app()).expect("view focus");
            focus_key(&mut host, view);

            tab(&mut host);
            let header_focus = focused_key(&mut host);
            assert!(
                header_focus
                    .as_deref()
                    .is_some_and(|key| key.starts_with("location-") || key.starts_with("header-")),
                "confined chooser Tab lands on a header/location control, got {header_focus:?}"
            );
            tab(&mut host);
            assert_eq!(
                focused_key(&mut host).as_deref(),
                Some(view),
                "next Tab returns to files"
            );
            assert!(chosen.borrow().is_none());
        },
    );
}

#[test]
fn tenxer_chooser_tab_yields_to_location_edit_open_dropdown_and_modal() {
    run_chooser(
        "tenxer_tab::tenxer_chooser_tab_yields_to_location_edit_open_dropdown_and_modal",
        "tenxer_mode = true\n",
        save_with_filters_and_choices,
        |mut host, chosen, folder| {
            let view = shell::view_focus(host.app()).expect("view focus");
            focus_key(&mut host, view);

            // 1. Ctrl+L location editing owns Tab (must not jump to Name).
            press(&mut host, Key::Text("l".into()), ctrl());
            assert!(host.app().location.is_editing());
            tab(&mut host);
            assert!(
                host.app().location.is_editing(),
                "Tab during location edit must not leave location bar"
            );
            assert_ne!(focused_key(&mut host).as_deref(), Some(NAME_KEY));
            press(&mut host, Key::Escape, Mods::default());
            assert!(!host.app().location.is_editing());

            // 2. 10xer `go ›` prompt owns Tab (must not jump to header or Name).
            focus_key(&mut host, view);
            press(&mut host, Key::Text("g".into()), Mods::default());
            press(&mut host, Key::Text(" ".into()), Mods::default());
            assert!(
                host.app().tenxer.prompt.focused(),
                "g Space opens go prompt"
            );
            tab(&mut host);
            assert!(
                host.app().tenxer.prompt.focused(),
                "Tab inside go prompt must not leave prompt"
            );
            assert_ne!(
                focused_key(&mut host).as_deref(),
                Some("header-sidebar-toggle")
            );
            press(&mut host, Key::Escape, Mods::default());
            assert!(!host.app().tenxer.prompt.focused());

            // 3. Appearance popover owns Tab (must not jump to Name or files).
            focus_key(&mut host, "header-appearance");
            press(&mut host, Key::Enter, Mods::default());
            assert_eq!(
                <crate::appearance::Appearance as crate::slots::Part>::keyboard(host.app()),
                Some(crate::commands::Holds::Popover),
                "Enter on header-appearance opens appearance popover"
            );
            tab(&mut host);
            assert_eq!(
                <crate::appearance::Appearance as crate::slots::Part>::keyboard(host.app()),
                Some(crate::commands::Holds::Popover),
                "Tab inside appearance popover keeps popover open"
            );
            assert_ne!(focused_key(&mut host).as_deref(), Some(NAME_KEY));
            assert_ne!(focused_key(&mut host).as_deref(), Some(view));
            press(&mut host, Key::Escape, Mods::default());
            assert_eq!(
                <crate::appearance::Appearance as crate::slots::Part>::keyboard(host.app()),
                None
            );

            // 4. Open filter dropdown owns Tab (must not jump to next choice or files).
            host.app_mut()
                .chooser
                .active
                .as_mut()
                .expect("active")
                .filter_open = true;
            idle(&mut host);
            tab(&mut host);
            assert!(
                host.app()
                    .chooser
                    .active
                    .as_ref()
                    .expect("active")
                    .filter_open,
                "Tab inside open filter dropdown keeps dropdown open"
            );
            assert_ne!(
                focused_key(&mut host).as_deref(),
                Some("chooser-choice-0-encoding-trigger")
            );
            assert_ne!(focused_key(&mut host).as_deref(), Some(view));
            host.app_mut()
                .chooser
                .active
                .as_mut()
                .expect("active")
                .filter_open = false;
            idle(&mut host);

            // 5. Open overwrite confirmation modal owns Tab (must not return to files).
            let existing = folder.path().join("report.draft.pdf");
            host.app_mut()
                .chooser_dialog
                .open(ChooserPrompt::Overwrite(DestinationCheck {
                    paths: vec![existing.clone()],
                    existing: vec![existing],
                }));
            idle(&mut host);
            tab(&mut host);
            assert!(
                host.app().chooser_dialog.prompt.is_some(),
                "Tab keeps overwrite modal open"
            );
            assert_ne!(
                focused_key(&mut host).as_deref(),
                Some(view),
                "Tab inside overwrite modal must not jump back to files"
            );
            assert!(chosen.borrow().is_none());
        },
    );
}

#[test]
fn default_mode_chooser_tab_still_traverses_cancel_and_accept() {
    run_chooser(
        "tenxer_tab::default_mode_chooser_tab_still_traverses_cancel_and_accept",
        "tenxer_mode = false\n",
        save_with_filters_and_choices,
        |mut host, chosen, _| {
            let mut visited = Vec::new();
            for _ in 0..16 {
                tab(&mut host);
                if let Some(key) = focused_key(&mut host) {
                    visited.push(key);
                }
            }
            assert!(
                visited.iter().any(|key| key == "chooser-cancel"),
                "default mode Tab must still visit chooser-cancel: {visited:?}"
            );
            assert!(
                visited.iter().any(|key| key == "chooser-accept"),
                "default mode Tab must still visit chooser-accept: {visited:?}"
            );
            assert!(chosen.borrow().is_none());
        },
    );
}
