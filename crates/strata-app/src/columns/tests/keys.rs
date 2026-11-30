// SPDX-License-Identifier: MIT

use super::{
    MODULE, Seen, assert_browser_agrees, fixture, folder_name, hosted, open, press, save_settings,
    wait,
};
use crate::{host::offscreen::Offscreen, test_support::hosted_after};

/// What a scenario waits for after a key. `None` is not checked.
#[derive(Clone, Copy, Default)]
struct Expect {
    focused: Option<&'static str>,
    /// The names selected in the first pane.
    selected: Option<&'static [&'static str]>,
    /// Another pane, and the names selected in it.
    within: Option<(&'static str, &'static [&'static str])>,
    panes: Option<&'static [&'static str]>,
    /// The folder the browser is working in: a scenario's `directory`.
    directory: Option<&'static str>,
}

impl Expect {
    fn met(&self, seen: &Seen, root: &str) -> bool {
        let named = |pane: &'static str| if pane == "$root" { root } else { pane };
        let focused = self
            .focused
            .is_none_or(|name| seen.focused.as_deref() == Some(name));
        let holds = |pane: &str, names: &[&str]| {
            seen.pane(pane).is_some_and(|pane| pane.selected() == names)
        };
        let selected = self.selected.is_none_or(|names| holds(root, names))
            && self.within.is_none_or(|(pane, names)| holds(pane, names));
        let panes = self.panes.is_none_or(|names| {
            let names: Vec<&str> = names.iter().copied().map(named).collect();
            seen.pane_names() == names
        });
        let directory = self
            .directory
            .is_none_or(|name| seen.directory.as_deref() == Some(named(name)));
        focused && selected && panes && directory
    }
}

const NOTHING: Expect = Expect {
    focused: None,
    selected: None,
    within: None,
    panes: None,
    directory: None,
};

const fn focused(name: &'static str) -> Expect {
    NOTHING.on(name)
}

const fn selected(names: &'static [&'static str]) -> Expect {
    NOTHING.with(names)
}

impl Expect {
    const fn on(mut self, name: &'static str) -> Self {
        self.focused = Some(name);
        self
    }

    const fn with(mut self, names: &'static [&'static str]) -> Self {
        self.selected = Some(names);
        self
    }

    const fn within(mut self, pane: &'static str, names: &'static [&'static str]) -> Self {
        self.within = Some((pane, names));
        self
    }

    const fn panes(mut self, names: &'static [&'static str]) -> Self {
        self.panes = Some(names);
        self
    }

    const fn working_in(mut self, pane: &'static str) -> Self {
        self.directory = Some(pane);
        self
    }
}

type Step = (&'static str, Expect);

const ALL: &[&str] = &["archive", "documents", "pictures", "readme.md", "todo.txt"];

/// Every sequence starts from a fresh launch: `archive` focused and selected.
const SEQUENCES: &[(&str, &[Step])] = &[
    (
        "keyboard_navigation/arrow-keys-move-focus (columns-arrows)",
        &[
            ("Down", focused("documents")),
            ("Down", focused("pictures")),
            ("Down", focused("readme.md")),
            ("Down", focused("todo.txt").with(&["todo.txt"])),
            ("Up", focused("readme.md")),
        ],
    ),
    (
        "keyboard_navigation/shift-arrow-extends-selection",
        &[
            ("End", focused("todo.txt")),
            ("Up", focused("readme.md")),
            ("shift+Down", selected(&["readme.md", "todo.txt"])),
            ("shift+Up", selected(&["readme.md"])),
        ],
    ),
    (
        "keyboard_navigation/columns-home-end-mirror",
        &[
            ("Down", focused("documents").panes(&["$root", "documents"])),
            ("End", focused("todo.txt").panes(&["$root"])),
            ("Up", focused("readme.md")),
            ("Up", focused("pictures").panes(&["$root", "pictures"])),
            ("Home", focused("archive").panes(&["$root", "archive"])),
        ],
    ),
    (
        "keyboard_navigation/select-all-selects-every-entry",
        &[("End", focused("todo.txt")), ("ctrl+a", selected(ALL))],
    ),
    (
        "keyboard_navigation/back-then-file-keys-target-focused-folder (Left, and Right back)",
        &[
            ("Down", focused("documents").panes(&["$root", "documents"])),
            (
                "Right",
                focused("notes.txt").within("documents", &["notes.txt"]),
            ),
            (
                "Left",
                focused("documents")
                    .with(&["documents"])
                    .panes(&["$root", "documents"]),
            ),
        ],
    ),
    (
        "escape_selection/escape-only-clears-active-column",
        &[
            // The scenario clicks its way to `notes.txt`; the keys reach the same state.
            ("Down", focused("documents").panes(&["$root", "documents"])),
            (
                "Right",
                focused("notes.txt").within("documents", &["notes.txt"]),
            ),
            (
                "Escape",
                focused("notes.txt")
                    .within("documents", &[])
                    .with(&["documents"])
                    .panes(&["$root", "documents"]),
            ),
        ],
    ),
    (
        "escape_selection/shift-after-escape-starts-on-focused (no-range)",
        &[
            ("Escape", selected(&[]).on("archive")),
            ("shift+Down", selected(&["archive"]).on("archive")),
            (
                "shift+Down",
                selected(&["archive", "documents"]).on("documents"),
            ),
        ],
    ),
    (
        "escape_selection/shift-after-escape-starts-on-focused (had-range)",
        &[
            (
                "shift+Down",
                selected(&["archive", "documents"]).on("documents"),
            ),
            ("Escape", selected(&[]).on("documents")),
            ("shift+Down", selected(&["documents"]).on("documents")),
            (
                "shift+Down",
                selected(&["documents", "pictures"]).on("pictures"),
            ),
        ],
    ),
    (
        "escape_selection/enter-after-escape-opens-folder",
        &[
            ("Down", focused("documents")),
            ("Escape", selected(&[]).on("documents")),
            (
                "Return",
                NOTHING
                    .working_in("documents")
                    .panes(&["$root", "documents"]),
            ),
        ],
    ),
    (
        "selection/home-end-page-move-shift-anchor",
        &[
            ("Down", focused("documents")),
            ("Down", selected(&["pictures"])),
            ("End", selected(&["todo.txt"]).on("todo.txt")),
            ("shift+Home", selected(ALL)),
            ("Home", selected(&["archive"]).on("archive")),
            ("shift+Down", selected(&["archive", "documents"])),
            ("Page_Down", selected(&["todo.txt"]).on("todo.txt")),
            ("shift+Up", selected(&["readme.md", "todo.txt"])),
            ("Home", selected(&["archive"])),
            ("Down", selected(&["documents"])),
            (
                "shift+Page_Down",
                selected(&["documents", "pictures", "readme.md", "todo.txt"]),
            ),
        ],
    ),
];

const AS_THE_GTK_VIEW: &[(&str, &[Step])] = &[
    (
        "Return on a folder whose column mirroring opened lands on its first entry",
        &[
            ("Down", focused("documents").panes(&["$root", "documents"])),
            (
                "Return",
                focused("notes.txt")
                    .within("documents", &["notes.txt"])
                    .working_in("documents"),
            ),
        ],
    ),
    (
        "an arrow at the list's end selects the cursor's entry alone",
        &[
            ("shift+End", selected(ALL).on("todo.txt")),
            ("Down", selected(&["todo.txt"]).on("todo.txt")),
            ("shift+Home", selected(ALL).on("archive")),
            ("Up", selected(&["archive"]).on("archive")),
        ],
    ),
    (
        "a key that leaves the cursor where it is mirrors its folder",
        &[("Home", focused("archive").panes(&["$root", "archive"]))],
    ),
    (
        "Ctrl+A takes the cursor to the last entry",
        &[
            ("Down", focused("documents")),
            ("ctrl+a", selected(ALL).on("todo.txt")),
            ("Up", selected(&["readme.md"]).on("readme.md")),
        ],
    ),
    (
        "Right opens the cursor's folder in place of another folder's column",
        &[
            ("Down", focused("documents").panes(&["$root", "documents"])),
            (
                "shift+Down",
                selected(&["documents", "pictures"])
                    .on("pictures")
                    .panes(&["$root", "documents"]),
            ),
            (
                "Right",
                focused("diagram.txt")
                    .panes(&["$root", "pictures"])
                    .working_in("pictures"),
            ),
        ],
    ),
];

/// Runs each sequence from a fresh launch of the fixture, `archive` focused and selected.
fn run(host: &mut Offscreen, sequences: &[(&str, &[Step])]) {
    for (scenario, steps) in sequences {
        let folder = fixture();
        let root = folder_name(folder.path());
        let launched = open(host, folder.path());
        assert_eq!(launched.focused.as_deref(), Some("archive"), "{scenario}");
        for (step, (key, expect)) in steps.iter().enumerate() {
            let after = format!("{scenario}, step {} ({key})", step + 1);

            press(host, key);

            wait(host, &after, |seen| expect.met(seen, &root));
            assert_browser_agrees(host, &after);
        }
    }
}

/// The G2 harness's `single_click_previews = false` (`tests/fixtures/harness.json`).
fn harness_previews_off() {
    save_settings("mode = \"theme\"\ntheme = \"azure-glow\"\nsingle_click_previews = false\n");
}

#[test]
fn keys_move_as_the_g2_scenarios_expect_and_the_browser_holds_the_result() {
    hosted_after(
        MODULE,
        "keys::keys_move_as_the_g2_scenarios_expect_and_the_browser_holds_the_result",
        harness_previews_off,
        |mut host| run(&mut host, SEQUENCES),
    );
}

#[test]
fn keys_do_what_the_gtk_view_does_where_the_component_differed() {
    hosted(
        "keys::keys_do_what_the_gtk_view_does_where_the_component_differed",
        |mut host| run(&mut host, AS_THE_GTK_VIEW),
    );
}

#[test]
fn a_key_between_open_columns_mirrors_though_the_pointer_moved_last() {
    hosted(
        "keys::a_key_between_open_columns_mirrors_though_the_pointer_moved_last",
        |mut host| {
            let folder = tempfile::tempdir().expect("folder");
            std::fs::create_dir_all(folder.path().join("outer/inner")).expect("folders");
            std::fs::write(folder.path().join("outer/inner/file.txt"), "file").expect("file");
            let root = folder_name(folder.path());
            open(&mut host, folder.path());
            press(&mut host, "Home");
            wait(&mut host, "outer's column", |seen| {
                seen.pane_names() == [root.as_str(), "outer"]
            });
            // The pointer moves over the view, which ends keyboard navigation.
            for at in [(700.0, 500.0), (720.0, 520.0)] {
                host.runtime().pointer_move(at.0, at.1);
                super::idle(&mut host);
            }

            press(&mut host, "Right");

            let entered = wait(&mut host, "inner's column", |seen| {
                seen.pane_names() == [root.as_str(), "outer", "inner"]
            });
            assert_eq!(entered.focused.as_deref(), Some("inner"));
            assert_browser_agrees(&host, "Right into the open column");
        },
    );
}

fn sample_file(
    location: strata_core::model::Location,
    name: &str,
) -> strata_core::model::FileEntry {
    use strata_core::model::{EntryKind, FileEntry, MetadataValue};
    FileEntry {
        location,
        thumbnail_path: None,
        native_name: name.into(),
        display_name: name.to_owned(),
        kind: EntryKind::File,
        size: MetadataValue::Known(5),
        modified_unix_seconds: MetadataValue::Unknown,
        created_unix_seconds: MetadataValue::Unknown,
        recent_unix_seconds: MetadataValue::Unknown,
        recent_uri: None,
        mode: MetadataValue::Known(0o644),
        image_dimensions: MetadataValue::Unknown,
        child_count: MetadataValue::Unknown,
        duration_seconds: MetadataValue::Unknown,
        listable: MetadataValue::Unknown,
        is_hidden: false,
    }
}

#[test]
fn return_into_a_mirrored_column_still_loading_keeps_its_first_entry_across_empty_load_marks() {
    use strata_core::model::Location;

    use crate::{
        App,
        columns::Hands,
        events::{Added, Change, Marks},
        listing::{Edit, Load, Row},
    };

    hosted_after(
        MODULE,
        "keys::return_into_a_mirrored_column_still_loading_keeps_its_first_entry_across_empty_load_marks",
        || save_settings("columns_mirror_selection = false\n"),
        |mut host| {
            let folder = fixture();
            let root = folder_name(folder.path());
            let docs = Location::local(folder.path().join("documents"));
            let notes_entry = sample_file(
                Location::local(folder.path().join("documents/notes.txt")),
                "notes.txt",
            );
            open(&mut host, folder.path());
            press(&mut host, "Down");
            wait(&mut host, "documents focused", |seen| {
                seen.focused.as_deref() == Some("documents")
            });
            host.runtime().update(|app: &mut App, tx| {
                let mut hands = Hands {
                    browser: &app.browser,
                    look: &app.look,
                    tx,
                };
                app.columns.apply(
                    Change::Added(Added {
                        depth: 1,
                        location: docs.clone(),
                        show_hidden: false,
                        active: false,
                        grouping: None,
                        reveal: false,
                        not_responding: false,
                    }),
                    &mut hands,
                );
            });
            super::idle(&mut host);

            press(&mut host, "Return");
            assert_eq!(host.app().columns.active_depth(), 1);

            // `EntriesPublished` and `LoadFinished` can arrive back-to-back with empty marks
            // from before the browser learned the view entered the mirrored column.
            host.runtime().update(|app: &mut App, tx| {
                let row = Row::of(&notes_entry, &app.columns.ids);
                let mut hands = Hands {
                    browser: &app.browser,
                    look: &app.look,
                    tx,
                };
                app.columns.apply(
                    Change::Rows {
                        depth: 1,
                        edit: Edit::Insert(vec![(0, vec![row])]),
                        marks: Some(Marks::default()),
                        grouping: None,
                    },
                    &mut hands,
                );
                app.columns.apply(
                    Change::Loaded {
                        depth: 1,
                        load: Load::Listed,
                        truncated: false,
                        marks: Marks::default(),
                        grouping: None,
                    },
                    &mut hands,
                );
            });
            super::idle(&mut host);

            let seen = super::seen(&host);
            assert_eq!(seen.pane_names(), [root.as_str(), "documents"]);
            assert_eq!(seen.focused.as_deref(), Some("notes.txt"));
            assert_eq!(
                seen.pane("documents").map(super::Pane::selected),
                Some(vec!["notes.txt"])
            );
        },
    );
}

#[test]
fn make_first_column_promotes_focused_column_preserves_right_panes_and_selection_and_records_history()
 {
    hosted(
        "keys::make_first_column_promotes_focused_column_preserves_right_panes_and_selection_and_records_history",
        |mut host| {
            let folder = fixture();
            let root = folder_name(folder.path());
            let nested = folder.path().join("documents/nested");
            std::fs::create_dir(&nested).expect("nested directory");
            std::fs::write(nested.join("deep.txt"), "deep").expect("deep file");

            open(&mut host, folder.path());

            // Alt+Down at the first column does nothing.
            press(&mut host, "alt+Down");
            assert_eq!(super::seen(&host).pane_names(), [root.as_str()]);

            // Descend into documents and mirror nested as column 2.
            press(&mut host, "Down");
            wait(&mut host, "documents mirrored", |seen| {
                seen.focused.as_deref() == Some("documents")
                    && seen.pane_names() == [root.as_str(), "documents"]
            });
            press(&mut host, "Right");
            wait(&mut host, "nested mirrored", |seen| {
                seen.focused.as_deref() == Some("nested")
                    && seen.pane_names() == [root.as_str(), "documents", "nested"]
            });
            // Extend selection across nested + notes.txt in column 1 before promoting.
            press(&mut host, "shift+Down");
            wait(&mut host, "multi-selection in documents", |seen| {
                seen.focused.as_deref() == Some("notes.txt")
                    && seen.pane("documents").map(super::Pane::selected)
                        == Some(vec!["nested", "notes.txt"])
            });

            // Alt+Down makes documents the first column while keeping nested open to its right
            // and preserving the cursor and multi-selection.
            press(&mut host, "alt+Down");
            wait(&mut host, "documents promoted to first column", |seen| {
                seen.pane_names() == ["documents", "nested"]
                    && seen.focused.as_deref() == Some("notes.txt")
                    && seen.pane("documents").map(super::Pane::selected)
                        == Some(vec!["nested", "notes.txt"])
            });
            assert_browser_agrees(&host, "after Alt+Down promotion");

            // Alt+Left restores the full prior strip from history.
            press(&mut host, "alt+Left");
            wait(&mut host, "Alt+Left restores original root strip", |seen| {
                seen.pane_names() == [root.as_str(), "documents", "nested"]
                    && seen.focused.as_deref() == Some("deep.txt")
            });

            // In 10xer mode, Alt+Down does nothing even in a non-root column.
            host.runtime().update(|app: &mut crate::App, _| {
                crate::shell::saved(app).change(|saved| saved.tenxer_mode = true);
                crate::shell::live_keys(app).follow(crate::shell::preferences(app));
            });
            super::idle(&mut host);
            press(&mut host, "alt+Down");
            assert_eq!(
                super::seen(&host).pane_names(),
                [root.as_str(), "documents", "nested"],
                "Alt+Down does nothing in 10xer mode"
            );
        },
    );
}
