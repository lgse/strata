// SPDX-License-Identifier: MIT

use strata_core::model::Location;

use super::{Seen, assert_browser_agrees, fixture, folder_name, idle, open, press, wait};
use crate::{
    App,
    columns::Hands,
    events::{Added, Change, Marks},
    listing::{Edit, Load, Row},
};

#[derive(Clone, Copy, Default)]
struct Ex {
    foc: Option<&'static str>,
    sel: Option<&'static [&'static str]>,
    in_p: Option<(&'static str, &'static [&'static str])>,
    panes: Option<&'static [&'static str]>,
    dir: Option<&'static str>,
}

const ALL: &[&str] = &["archive", "documents", "pictures", "readme.md", "todo.txt"];
const N: Ex = Ex {
    foc: None,
    sel: None,
    in_p: None,
    panes: None,
    dir: None,
};

const fn foc(name: &'static str) -> Ex {
    N.on(name)
}
const fn sel(names: &'static [&'static str]) -> Ex {
    N.with(names)
}

impl Ex {
    const fn on(mut self, n: &'static str) -> Self {
        self.foc = Some(n);
        self
    }
    const fn with(mut self, ns: &'static [&'static str]) -> Self {
        self.sel = Some(ns);
        self
    }
    const fn inp(mut self, p: &'static str, ns: &'static [&'static str]) -> Self {
        self.in_p = Some((p, ns));
        self
    }
    const fn ps(mut self, ns: &'static [&'static str]) -> Self {
        self.panes = Some(ns);
        self
    }
    const fn dir(mut self, p: &'static str) -> Self {
        self.dir = Some(p);
        self
    }
    fn met(&self, s: &Seen, root: &str) -> bool {
        let nm = |p: &'static str| if p == "$r" { root } else { p };
        let has = |p: &str, ns: &[&str]| s.pane(p).is_some_and(|pane| pane.selected() == ns);
        self.foc.is_none_or(|n| s.focused.as_deref() == Some(n))
            && self.sel.is_none_or(|ns| has(root, ns))
            && self.in_p.is_none_or(|(p, ns)| has(p, ns))
            && self
                .panes
                .is_none_or(|ns| s.pane_names() == ns.iter().copied().map(nm).collect::<Vec<_>>())
            && self
                .dir
                .is_none_or(|n| s.directory.as_deref() == Some(nm(n)))
    }
}

const SEQS: &[(&str, &[(&str, Ex)])] = &[
    (
        "ranges",
        &[
            ("End", sel(&["todo.txt"]).on("todo.txt")),
            ("shift+Home", sel(ALL)),
            ("Home", sel(&["archive"]).on("archive")),
            ("shift+Down", sel(&["archive", "documents"])),
            ("Page_Down", sel(&["todo.txt"]).on("todo.txt")),
            ("shift+Up", sel(&["readme.md", "todo.txt"])),
            ("Home", sel(&["archive"])),
            ("Down", sel(&["documents"])),
            (
                "shift+Page_Down",
                sel(&["documents", "pictures", "readme.md", "todo.txt"]),
            ),
        ],
    ),
    (
        "ctrl-a",
        &[
            ("Down", foc("documents")),
            ("ctrl+a", sel(ALL).on("todo.txt")),
            ("Up", sel(&["readme.md"]).on("readme.md")),
        ],
    ),
    (
        "left-right-escape",
        &[
            ("Down", foc("documents").ps(&["$r", "documents"])),
            ("Right", foc("notes.txt").inp("documents", &["notes.txt"])),
            (
                "Escape",
                foc("notes.txt")
                    .inp("documents", &[])
                    .with(&["documents"])
                    .ps(&["$r", "documents"]),
            ),
            (
                "Left",
                foc("documents")
                    .with(&["documents"])
                    .ps(&["$r", "documents"]),
            ),
        ],
    ),
    (
        "shift-enter-escape",
        &[
            ("shift+Down", sel(&["archive", "documents"]).on("documents")),
            ("Escape", sel(&[]).on("documents")),
            ("shift+Down", sel(&["documents"]).on("documents")),
            ("shift+Down", sel(&["documents", "pictures"]).on("pictures")),
            ("Escape", sel(&[]).on("pictures")),
            ("Return", N.dir("pictures").ps(&["$r", "pictures"])),
        ],
    ),
    (
        "return-right-replace",
        &[
            ("Down", foc("documents").ps(&["$r", "documents"])),
            (
                "shift+Down",
                sel(&["documents", "pictures"])
                    .on("pictures")
                    .ps(&["$r", "documents"]),
            ),
            (
                "Right",
                foc("diagram.txt").ps(&["$r", "pictures"]).dir("pictures"),
            ),
            ("Left", foc("pictures")),
            ("Up", foc("documents").ps(&["$r", "documents"])),
            (
                "Return",
                foc("notes.txt")
                    .inp("documents", &["notes.txt"])
                    .dir("documents"),
            ),
        ],
    ),
    ("stay", &[("Home", foc("archive").ps(&["$r", "archive"]))]),
];

#[test]
fn key_sequences_pointer_override_promotion_and_loading_return() {
    crate::test_support::hosted_after(
        super::MODULE,
        "keys::key_sequences_pointer_override_promotion_and_loading_return",
        || {
            super::save_settings(
                "mode = \"theme\"\ntheme = \"azure-glow\"\nsingle_click_previews = false\n",
            )
        },
        |mut host| {
            for (name, steps) in SEQS {
                let folder = fixture();
                let root = folder_name(folder.path());
                assert_eq!(
                    open(&mut host, folder.path()).focused.as_deref(),
                    Some("archive")
                );
                for (i, (key, ex)) in steps.iter().enumerate() {
                    let tag = format!("{name} #{} ({key})", i + 1);
                    press(&mut host, key);
                    wait(&mut host, &tag, |s| ex.met(s, &root));
                    assert_browser_agrees(&host, &tag);
                }
            }

            // Right between open columns mirrors even when pointer moved last.
            let ndir = tempfile::tempdir().expect("dir");
            std::fs::create_dir_all(ndir.path().join("outer/inner")).expect("dirs");
            std::fs::write(ndir.path().join("outer/inner/file.txt"), "file").expect("file");
            let nroot = folder_name(ndir.path());
            open(&mut host, ndir.path());
            press(&mut host, "Home");
            wait(&mut host, "outer", |s| {
                s.pane_names() == [nroot.as_str(), "outer"]
            });
            for (x, y) in [(700.0, 500.0), (720.0, 520.0)] {
                host.runtime().pointer_move(x, y);
                idle(&mut host);
            }
            press(&mut host, "Right");
            assert_eq!(
                wait(&mut host, "inner", |s| s.pane_names()
                    == [nroot.as_str(), "outer", "inner"])
                .focused
                .as_deref(),
                Some("inner")
            );

            // Alt+Down promotes focused column, preserves right panes & selection, records history, disabled in 10xer.
            let folder = fixture();
            let root = folder_name(folder.path());
            let nested = folder.path().join("documents/nested");
            std::fs::create_dir(&nested).expect("nested");
            std::fs::write(nested.join("deep.txt"), "deep").expect("deep");
            open(&mut host, folder.path());
            press(&mut host, "alt+Down");
            assert_eq!(super::seen(&host).pane_names(), [root.as_str()]);
            press(&mut host, "Down");
            wait(&mut host, "docs", |s| {
                s.pane_names() == [root.as_str(), "documents"]
            });
            press(&mut host, "Right");
            wait(&mut host, "nested", |s| {
                s.pane_names() == [root.as_str(), "documents", "nested"]
            });
            press(&mut host, "shift+Down");
            wait(&mut host, "multi", |s| {
                s.pane("documents").map(super::Pane::selected) == Some(vec!["nested", "notes.txt"])
            });

            press(&mut host, "alt+Down");
            wait(&mut host, "promoted", |s| {
                s.pane_names() == ["documents", "nested"]
                    && s.focused.as_deref() == Some("notes.txt")
                    && s.pane("documents").map(super::Pane::selected)
                        == Some(vec!["nested", "notes.txt"])
            });
            assert_browser_agrees(&host, "Alt+Down");
            press(&mut host, "alt+Left");
            wait(&mut host, "back", |s| {
                s.pane_names() == [root.as_str(), "documents", "nested"]
                    && s.focused.as_deref() == Some("deep.txt")
            });

            host.runtime().update(|a: &mut App, _| {
                crate::shell::saved(a).change(|s| s.tenxer_mode = true);
                crate::shell::live_keys(a).follow(crate::shell::preferences(a));
            });
            idle(&mut host);
            press(&mut host, "alt+Down");
            assert_eq!(
                super::seen(&host).pane_names(),
                [root.as_str(), "documents", "nested"]
            );

            // Return into loading mirrored column keeps first entry across empty Load marks.
            let dir2 = fixture();
            let r2 = folder_name(dir2.path());
            let docs = Location::local(dir2.path().join("documents"));
            open(&mut host, &dir2.path().join("documents"));
            let notes = host.app().browser().entry_at(0, 0).expect("notes.txt");
            host.runtime().update(|a: &mut App, _| {
                crate::shell::saved(a).change(|s| {
                    s.tenxer_mode = false;
                    s.columns_mirror_selection = false;
                });
                crate::shell::live_keys(a).follow(crate::shell::preferences(a));
            });
            idle(&mut host);
            open(&mut host, dir2.path());
            press(&mut host, "Down");
            wait(&mut host, "docs", |s| {
                s.focused.as_deref() == Some("documents")
            });
            host.runtime().update(|a: &mut App, tx| {
                let mut h = Hands {
                    browser: &a.browser,
                    look: &a.look,
                    tx,
                };
                a.columns.apply(
                    Change::Added(Added {
                        depth: 1,
                        location: docs.clone(),
                        show_hidden: false,
                        active: false,
                        grouping: None,
                        reveal: false,
                        not_responding: false,
                    }),
                    &mut h,
                );
            });
            idle(&mut host);
            press(&mut host, "Return");
            assert_eq!(host.app().columns.active_depth(), 1);
            host.runtime().update(|a: &mut App, tx| {
                let row = Row::of(&notes, &a.columns.ids);
                let mut h = Hands {
                    browser: &a.browser,
                    look: &a.look,
                    tx,
                };
                a.columns.apply(
                    Change::Rows {
                        depth: 1,
                        edit: Edit::Insert(vec![(0, vec![row])]),
                        marks: Some(Marks::default()),
                        grouping: None,
                    },
                    &mut h,
                );
                a.columns.apply(
                    Change::Loaded {
                        depth: 1,
                        load: Load::Listed,
                        truncated: false,
                        marks: Marks::default(),
                        grouping: None,
                    },
                    &mut h,
                );
            });
            idle(&mut host);
            let s = super::seen(&host);
            assert!(
                s.pane_names() == [r2.as_str(), "documents"]
                    && s.focused.as_deref() == Some("notes.txt")
                    && s.pane("documents").map(super::Pane::selected) == Some(vec!["notes.txt"])
            );
        },
    );
}

#[test]
fn stale_queued_selection_and_added_do_not_desync_active_column() {
    super::hosted(
        "keys::stale_queued_selection_and_added_do_not_desync_active_column",
        |mut host| {
            let dir = fixture();
            let docs = Location::local(dir.path().join("documents"));
            open(&mut host, dir.path());
            press(&mut host, "Down");
            wait(&mut host, "docs mirrored", |s| {
                s.focused.as_deref() == Some("documents") && s.pane("documents").is_some()
            });
            // Advance into column 1 (`documents`).
            press(&mut host, "Right");
            wait(&mut host, "in docs", |s| {
                s.focused.as_deref() == Some("notes.txt")
            });
            assert_eq!(
                (
                    host.app().columns.active_depth(),
                    host.app().browser().active_depth(),
                    host.app().columns.published_active,
                ),
                (1, Some(1), Some(1))
            );

            // Apply a stale Change::Selection for depth 0 while browser.active_depth() is Some(1).
            host.runtime().update(|a: &mut App, tx| {
                let marks = crate::events::marks(&a.browser, 0, &a.columns.ids);
                let mut h = Hands {
                    browser: &a.browser,
                    look: &a.look,
                    tx,
                };
                a.columns.apply(
                    Change::Selection {
                        depth: 0,
                        marks,
                        reveal: false,
                        explicit: false,
                        landed: None,
                    },
                    &mut h,
                );
            });
            idle(&mut host);
            assert_eq!(
                (
                    host.app().columns.active_depth(),
                    host.app().browser().active_depth(),
                    host.app().columns.published_active,
                ),
                (1, Some(1), Some(1))
            );
            assert_browser_agrees(&host, "stale Change::Selection");

            // Also verify a stale Change::Added { active: false } follows live browser.active_depth() == Some(1).
            host.runtime().update(|a: &mut App, tx| {
                let mut h = Hands {
                    browser: &a.browser,
                    look: &a.look,
                    tx,
                };
                a.columns.apply(
                    Change::Added(Added {
                        depth: 1,
                        location: docs,
                        show_hidden: false,
                        active: false,
                        grouping: None,
                        reveal: false,
                        not_responding: false,
                    }),
                    &mut h,
                );
            });
            idle(&mut host);
            assert_eq!(
                (
                    host.app().columns.active_depth(),
                    host.app().browser().active_depth(),
                    host.app().columns.published_active,
                ),
                (1, Some(1), Some(1))
            );
        },
    );
}
