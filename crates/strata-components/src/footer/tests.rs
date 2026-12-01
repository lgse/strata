// SPDX-License-Identifier: MIT

//! Unit tests for the footer's count (`app/shortcut-reference`, Footer status).

use super::count::*;

fn listing() -> Listing {
    Listing {
        total: 5,
        files: 3,
        folders: 2,
        selected: None,
        filter: None,
    }
}

fn selected(count: usize, d: Option<SelectionDetails>) -> Option<Selected> {
    Some(Selected {
        count,
        details: d,
        single: None,
    })
}

fn single(entry: SingleSelection) -> Option<Selected> {
    let d = if entry.is_directory {
        details(0, 1, 0, 0)
    } else {
        details(
            1,
            0,
            usize::from(entry.size.is_some()),
            entry.size.unwrap_or(0),
        )
    };
    Some(Selected {
        count: 1,
        details: Some(d),
        single: Some(entry),
    })
}

fn details(files: usize, folders: usize, known_files: usize, known_bytes: u64) -> SelectionDetails {
    SelectionDetails {
        files,
        folders,
        known_files,
        known_bytes,
    }
}

fn count(l: &Listing) -> Count {
    summary(l, &CountWords::default())
}

#[test]
fn with_nothing_selected_the_count_reads_n_items_described_by_the_breakdown() {
    let c = count(&listing());
    assert_eq!(c.text, "5 items");
    assert_eq!(c.description, "3 files, 2 folders");
    let empty = Listing::default();
    assert_eq!(count(&empty).text, "0 items");
    let one = Listing {
        total: 1,
        files: 1,
        ..Listing::default()
    };
    assert_eq!(count(&one).text, "1 item");
    assert_eq!(count(&one).description, "1 file, 0 folders");
}

#[test]
fn a_selection_lists_folders_then_files_with_the_selected_files_size() {
    let mut l = listing();
    l.selected = selected(3, Some(details(2, 1, 2, 64_000_000)));
    let c = count(&l);
    assert_eq!(c.text, "1 folder, 2 files selected (64.0 MB)");
    assert_eq!(
        c.description,
        "3 of 5 items selected. Size includes selected files only; folder contents are not counted."
    );
}

#[test]
fn unknown_sizes_read_incomplete_or_unavailable_and_folders_alone_have_no_size() {
    let mut l = listing();
    l.selected = selected(2, Some(details(2, 0, 1, 3)));
    assert_eq!(
        count(&l).text,
        "2 files selected (3 B known; size incomplete)"
    );
    l.selected = selected(1, Some(details(1, 0, 0, 0)));
    assert_eq!(count(&l).text, "1 file selected (size unavailable)");
    l.selected = selected(2, Some(details(0, 2, 0, 0)));
    assert_eq!(count(&l).text, "2 folders selected");
}

#[test]
fn selecting_every_item_shows_the_breakdown_without_a_size() {
    let mut l = listing();
    l.selected = selected(5, Some(details(3, 2, 3, 10)));
    assert_eq!(count(&l).text, "2 folders, 3 files selected");
}

#[test]
fn past_the_detailed_limit_the_count_names_only_how_many_are_selected() {
    let l = Listing {
        total: 200,
        files: 200,
        folders: 0,
        selected: selected(65, Some(details(65, 0, 65, 1))),
        filter: None,
    };
    assert_eq!(count(&l).text, "65 items selected");
    let l = Listing {
        selected: selected(64, Some(details(64, 0, 64, 1))),
        ..l
    };
    assert_eq!(count(&l).text, "64 files selected (1 B)");
    let l = Listing {
        selected: selected(3, None),
        ..l
    };
    assert_eq!(count(&l).text, "3 items selected");
}

#[test]
fn displayed_results_count_themselves_whatever_is_selected_and_a_pending_search_keeps_the_directory()
 {
    let mut l = listing();
    l.filter = Some(FilterCounts {
        files: 1,
        folders: 0,
        displayed: true,
    });
    l.selected = selected(1, Some(details(1, 0, 1, 5)));
    let c = count(&l);
    assert_eq!(c.text, "1 item");
    assert_eq!(c.description, "1 file, 0 folders");
    l.filter = Some(FilterCounts::default());
    l.filter.as_mut().unwrap().displayed = true;
    assert_eq!(count(&l).text, "0 items");
    // Typed, not reported back: still the directory (and its selection).
    l.filter.as_mut().unwrap().displayed = false;
    l.selected = None;
    assert_eq!(count(&l).text, "5 items");
}

#[test]
fn sizes_read_as_glib_writes_them() {
    assert_eq!(decimal_size(3), "3 B");
    assert_eq!(decimal_size(1_500), "1.5 kB");
    assert_eq!(decimal_size(64_000_000), "64.0 MB");
}

#[test]
fn the_words_are_the_hosts() {
    let words = CountWords {
        items: std::rc::Rc::new(|n| format!("{n} entries")),
        ..CountWords::default()
    };
    assert_eq!(summary(&listing(), &words).text, "5 entries");
}

#[test]
fn a_single_selected_entry_names_itself_with_size_and_optional_modified_date() {
    let mut l = listing();
    l.selected = single(SingleSelection {
        name: "README.md".to_owned(),
        is_directory: false,
        size: Some(803),
        modified: Some("Aug 24, 15:45".to_owned()),
    });
    let c = count(&l);
    assert_eq!(c.text, "README.md (803 B) — Aug 24, 15:45");
    assert_eq!(c.parts(), Some(("README.md", " (803 B) — Aug 24, 15:45")));
    assert_eq!(
        c.description,
        "1 of 5 items selected. Size includes selected files only; folder contents are not counted."
    );

    // List view omits the modified date.
    l.selected = single(SingleSelection {
        name: "README.md".to_owned(),
        is_directory: false,
        size: Some(803),
        modified: None,
    });
    let list_c = count(&l);
    assert_eq!(list_c.text, "README.md (803 B)");
    assert_eq!(list_c.parts(), Some(("README.md", " (803 B)")));

    // Unavailable file size and empty or em-dash date placeholder.
    for placeholder in [String::new(), "—".to_owned()] {
        l.selected = single(SingleSelection {
            name: "broken".to_owned(),
            is_directory: false,
            size: None,
            modified: Some(placeholder),
        });
        let broken = count(&l);
        assert_eq!(broken.text, "broken (size unavailable)");
        assert_eq!(broken.parts(), Some(("broken", " (size unavailable)")));
    }

    // Single folder omits size, keeps modified date when provided, and omits em-dash placeholder.
    l.selected = single(SingleSelection {
        name: "Projects".to_owned(),
        is_directory: true,
        size: Some(4096),
        modified: Some("3w ago".to_owned()),
    });
    let folder_c = count(&l);
    assert_eq!(folder_c.text, "Projects — 3w ago");
    assert_eq!(folder_c.parts(), Some(("Projects", " — 3w ago")));

    for modified in [None, Some("—".to_owned())] {
        l.selected = single(SingleSelection {
            name: "Projects".to_owned(),
            is_directory: true,
            size: None,
            modified,
        });
        let bare_folder = count(&l);
        assert_eq!(bare_folder.text, "Projects");
        assert_eq!(bare_folder.parts(), None);
    }

    // Selecting the sole item in a 1-item folder still names the item instead of "1 file selected".
    let sole_file = Listing {
        total: 1,
        files: 1,
        folders: 0,
        selected: single(SingleSelection {
            name: "only.txt".to_owned(),
            is_directory: false,
            size: Some(4),
            modified: Some("Just now".to_owned()),
        }),
        filter: None,
    };
    let sole_file_count = count(&sole_file);
    assert_eq!(sole_file_count.text, "only.txt (4 B) — Just now");
    assert_eq!(
        sole_file_count.description,
        "1 of 1 item selected. Size includes selected files only; folder contents are not counted."
    );

    let sole_folder = Listing {
        total: 1,
        files: 0,
        folders: 1,
        selected: single(SingleSelection {
            name: "only_dir".to_owned(),
            is_directory: true,
            size: None,
            modified: Some("Just now".to_owned()),
        }),
        filter: None,
    };
    assert_eq!(count(&sole_folder).text, "only_dir — Just now");

    // Selecting all items in a multi-item folder keeps the whole-listing breakdown.
    let two_files = Listing {
        total: 2,
        files: 2,
        folders: 0,
        selected: selected(2, Some(details(2, 0, 2, 16))),
        filter: None,
    };
    assert_eq!(count(&two_files).text, "2 files selected");

    let mixed_two = Listing {
        total: 2,
        files: 1,
        folders: 1,
        selected: selected(2, Some(details(1, 1, 1, 8))),
        filter: None,
    };
    assert_eq!(count(&mixed_two).text, "1 folder, 1 file selected");
}

#[test]
fn the_english_words_group_digits() {
    let l = Listing {
        total: 1_234,
        files: 1_234,
        ..Listing::default()
    };
    assert_eq!(count(&l).text, "1,234 items");
    assert_eq!(count(&l).description, "1,234 files, 0 folders");
}

mod bar_layout {
    use rune::{Cx, El, Env, Runtime, Tx, col, el};
    use strata_kit::look::{Look, LookParams};

    use crate::collection::keyboard::RangeKind;
    use crate::filter_bar::{
        self, Flash,
        chord::{self, ChordMap, ChordOption, ChordState},
    };
    use crate::footer::{Count, FilterMark, Footer, FooterLabels, ReferenceState};
    use crate::progress_dock::jobs::{JobRow, JobStatus, Jobs, JobsState};

    struct BarScene {
        look: Look,
        reference: ReferenceState,
        clipboard: bool,
        tenxer: bool,
        range: Option<RangeKind>,
        mark: Option<FilterMark>,
        hit: Option<String>,
        count: Option<Count>,
        flash: Flash,
        chord: ChordState<()>,
        jobs_state: JobsState,
        job_rows: Vec<JobRow>,
    }

    impl BarScene {
        fn full_tenxer(text_size: u16, range: RangeKind) -> Self {
            let mut chord = ChordState::new();
            chord.arm(ChordMap {
                mark: "g-".into(),
                name: "g-".into(),
                options: vec![ChordOption::mention("h", "Home")],
            });
            Self {
                look: Look::fallback(true).with_params(&LookParams {
                    text_size,
                    ..LookParams::default()
                }),
                reference: ReferenceState::default(),
                clipboard: true,
                tenxer: true,
                range: Some(range),
                mark: None,
                hit: None,
                count: Some(Count {
                    text: "2 folders selected".into(),
                    suffix: None,
                    description: "2 of 5 items selected".into(),
                }),
                flash: Flash::new(),
                chord,
                jobs_state: JobsState::default(),
                job_rows: Vec::new(),
            }
        }
    }

    fn mount(scene: BarScene, viewport: (f32, f32)) -> Runtime<BarScene> {
        fn view(s: &BarScene, _: &mut Cx<BarScene>) -> El {
            let mut layer = Vec::new();
            let jobs = Jobs::new(
                "footer-jobs",
                |s: &BarScene| &s.jobs_state,
                |s: &mut BarScene| &mut s.jobs_state,
                |s: &BarScene| &s.job_rows,
            )
            .build(s, &s.look, &mut layer);
            let footer = Footer::new("footer")
                .shortcuts(Some((
                    |s: &BarScene| &s.reference,
                    |s: &mut BarScene| &mut s.reference,
                )))
                .clipboard(s.clipboard)
                .tenxer(s.tenxer)
                .mark(s.mark.clone())
                .current_hit(s.hit.clone())
                .range(s.range)
                .flash(filter_bar::flash(&s.look, "footer-flash", &s.flash))
                .chord(chord::pill(&s.look, "footer-chord", &s.chord))
                .jobs(jobs)
                .count(s.count.clone())
                .labels(FooterLabels::default())
                .build(s, &s.look);
            let body = col()
                .w_full()
                .h_full()
                .child(el().w_full().grow(1.0).min_h(0.0))
                .children(footer);
            rune_kit::root(body, layer)
        }

        let mut rt = Runtime::new(scene, view, viewport, Env::new(true, 1.0));
        rt.frame(0.0);
        rt.frame(1.0 / 60.0);
        rt
    }

    fn rect_of(rt: &Runtime<BarScene>, key: &str) -> [f32; 4] {
        rt.elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some(key))
            .unwrap_or_else(|| panic!("expected element keyed {key}"))
            .target
    }

    fn label_of(rt: &Runtime<BarScene>, key: &str) -> Option<String> {
        rt.elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some(key))
            .and_then(|e| e.label)
    }

    fn assert_ordered_and_contained(
        rt: &Runtime<BarScene>,
        keys: &[&str],
        viewport_w: f32,
        tag: &str,
    ) {
        let elements = rt.elements();
        let footer_idx = elements
            .iter()
            .position(|e| e.key.as_deref() == Some("footer"))
            .expect("expected element keyed footer");
        let footer = elements[footer_idx].target;
        assert!(
            footer[0] >= -0.5 && footer[0] + footer[2] <= viewport_w + 0.5,
            "{tag}: footer {footer:?} overflows viewport width {viewport_w}"
        );
        let mut prev_right = footer[0] - 0.5;
        for &key in keys {
            let r = rect_of(rt, key);
            assert!(
                r[0] >= footer[0] - 0.5 && r[0] + r[2] <= footer[0] + footer[2] + 0.5,
                "{tag}: {key} {r:?} overflows footer {footer:?}"
            );
            assert!(
                r[0] + 0.5 >= prev_right,
                "{tag}: {key} {r:?} overlaps previous item ending at {prev_right}"
            );
            prev_right = r[0] + r[2];
        }
        // Every descendant inside the footer (including unkeyed inner text nodes) stays within
        // its parent and within the footer bounds.
        for (idx, el) in elements.iter().enumerate() {
            if idx == footer_idx {
                continue;
            }
            let mut cur = el.parent;
            let mut in_footer = false;
            while let Some(p) = cur {
                if p == footer_idx {
                    in_footer = true;
                    break;
                }
                cur = elements[p].parent;
            }
            if !in_footer {
                continue;
            }
            let r = el.target;
            assert!(
                r[0] >= footer[0] - 0.5 && r[0] + r[2] <= footer[0] + footer[2] + 0.5,
                "{tag}: descendant {:?} (text={:?}) {r:?} overflows footer {footer:?}",
                el.key,
                el.text
            );
            if let Some(p) = el.parent {
                let pr = elements[p].target;
                assert!(
                    r[0] >= pr[0] - 0.5 && r[0] + r[2] <= pr[0] + pr[2] + 0.5,
                    "{tag}: descendant {:?} (text={:?}) {r:?} overflows parent {:?} {pr:?}",
                    el.key,
                    el.text,
                    elements[p].key
                );
            }
        }
    }

    fn assert_not_cut(rt: &Runtime<BarScene>, key: &str, tag: &str) {
        let elements = rt.elements();
        let idx = elements
            .iter()
            .position(|e| e.key.as_deref() == Some(key))
            .unwrap_or_else(|| panic!("expected element keyed {key}"));
        assert!(
            !elements[idx].text_cut,
            "{tag}: {key} text was unexpectedly cut"
        );
        for el in elements.iter().filter(|e| e.parent == Some(idx)) {
            assert!(
                !el.text_cut,
                "{tag}: child text {:?} of {key} was unexpectedly cut",
                el.text
            );
        }
    }

    fn click_center(rt: &mut Runtime<BarScene>, key: &str) {
        let r = rect_of(rt, key);
        let x = r[0] + r[2] / 2.0;
        let y = r[1] + r[3] / 2.0;
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(1.0 / 60.0);
    }

    #[test]
    fn narrow_large_text_footer_contains_all_items_and_preserves_modal_indicators() {
        let all_keys = [
            "footer-shortcuts",
            "footer-clipboard",
            "footer-range",
            "footer-count",
            "footer-chord-pill",
            "footer-tenxer",
        ];
        for (text_size, range) in [
            (24_u16, RangeKind::Select),
            (33, RangeKind::Select),
            (33, RangeKind::Unset),
            (48, RangeKind::Select),
        ] {
            let tag = format!("640x480 text_size={text_size} range={range:?}");
            // Wide baseline at the same text_size gives natural unshrunk indicator widths.
            let wide = mount(BarScene::full_tenxer(text_size, range), (2400.0, 760.0));
            let base_range_w = rect_of(&wide, "footer-range")[2];
            let base_chord_w = rect_of(&wide, "footer-chord-pill")[2];
            let base_tenxer_w = rect_of(&wide, "footer-tenxer")[2];

            let mut narrow = mount(BarScene::full_tenxer(text_size, range), (640.0, 480.0));
            assert_ordered_and_contained(&narrow, &all_keys, 640.0, &tag);

            // High-priority modal indicators keep their full unshrunk widths.
            for (key, base_w) in [
                ("footer-range", base_range_w),
                ("footer-chord-pill", base_chord_w),
                ("footer-tenxer", base_tenxer_w),
            ] {
                let w = rect_of(&narrow, key)[2];
                assert!(
                    (w - base_w).abs() <= 0.5,
                    "{tag}: high-priority {key} shrunk from {base_w} to {w}"
                );
                assert_not_cut(&narrow, key, &tag);
            }

            // Accessible names stay intact even when lower-priority pills/buttons shrink.
            assert_eq!(
                label_of(&narrow, "footer-shortcuts").as_deref(),
                Some("F1 Shortcuts")
            );
            assert_eq!(
                label_of(&narrow, "footer-clipboard").as_deref(),
                Some("Files on clipboard")
            );

            // Lower-priority items remain positive width and F1 Shortcuts stays clickable.
            assert!(
                rect_of(&narrow, "footer-count")[2] > 0.0,
                "{tag}: footer-count should remain visible instead of collapsing to 0 px"
            );
            let shortcuts_rect = rect_of(&narrow, "footer-shortcuts");
            assert!(
                shortcuts_rect[2] > 0.0 && shortcuts_rect[3] > 0.0,
                "{tag}: footer-shortcuts must have positive hit area: {shortcuts_rect:?}"
            );
            assert!(!narrow.state.reference.is_open());
            click_center(&mut narrow, "footer-shortcuts");
            assert!(
                narrow.state.reference.is_open(),
                "{tag}: clicking truncated footer-shortcuts must open the shortcut reference"
            );
            click_center(&mut narrow, "footer-shortcuts");
            assert!(
                !narrow.state.reference.is_open(),
                "{tag}: clicking truncated footer-shortcuts again must close it"
            );
        }
    }

    #[test]
    fn narrow_large_text_footer_with_flash_hit_mark_and_jobs_stays_contained() {
        let mut scene = BarScene::full_tenxer(33, RangeKind::Select);
        scene.hit =
            Some("nested/deep/folder/structure/very-long-search-hit-filename-example.txt".into());
        scene.mark = Some(FilterMark::Search("long-search-query".into()));
        let mut tx = Tx::default();
        scene.flash.show("Copied 12 files to clipboard", &mut tx);
        scene.job_rows = vec![JobRow::new(1, "Compress archive", JobStatus::Running, 0.0)];

        let wide = mount(
            {
                let mut s = BarScene::full_tenxer(33, RangeKind::Select);
                s.hit = scene.hit.clone();
                s.mark = scene.mark.clone();
                s.flash = scene.flash.clone();
                s.job_rows = scene.job_rows.clone();
                s
            },
            (2800.0, 760.0),
        );
        let base_range_w = rect_of(&wide, "footer-range")[2];
        let base_jobs_w = rect_of(&wide, "footer-jobs")[2];
        let base_chord_w = rect_of(&wide, "footer-chord-pill")[2];
        let base_tenxer_w = rect_of(&wide, "footer-tenxer")[2];

        let mut narrow = mount(scene, (640.0, 480.0));
        let keys = [
            "footer-shortcuts",
            "footer-hit",
            "footer-clipboard",
            "footer-mark",
            "footer-range",
            "footer-flash",
            "footer-count",
            "footer-jobs",
            "footer-chord-pill",
            "footer-tenxer",
        ];
        assert_ordered_and_contained(&narrow, &keys, 640.0, "640x480 all-items text_size=33");

        for (key, base_w) in [
            ("footer-range", base_range_w),
            ("footer-jobs", base_jobs_w),
            ("footer-chord-pill", base_chord_w),
            ("footer-tenxer", base_tenxer_w),
        ] {
            let w = rect_of(&narrow, key)[2];
            assert!(
                (w - base_w).abs() <= 0.5,
                "all-items 640x480: high-priority {key} shrunk from {base_w} to {w}"
            );
            assert_not_cut(&narrow, key, "all-items 640x480");
        }

        click_center(&mut narrow, "footer-shortcuts");
        assert!(narrow.state.reference.is_open());
    }

    #[test]
    fn desktop_default_text_size_keeps_every_footer_badge_untruncated() {
        let keys = [
            "footer-shortcuts",
            "footer-clipboard",
            "footer-range",
            "footer-count",
            "footer-chord-pill",
            "footer-tenxer",
        ];
        let baseline = mount(
            BarScene::full_tenxer(13, RangeKind::Select),
            (2400.0, 760.0),
        );
        let desktop = mount(
            BarScene::full_tenxer(13, RangeKind::Select),
            (1200.0, 760.0),
        );
        assert_ordered_and_contained(&desktop, &keys, 1200.0, "1200x760 text_size=13");

        for key in keys {
            let base_w = rect_of(&baseline, key)[2];
            let desk_w = rect_of(&desktop, key)[2];
            assert!(
                (desk_w - base_w).abs() <= 0.5,
                "1200x760 default text: {key} unexpectedly shrunk from {base_w} to {desk_w}"
            );
            assert_not_cut(&desktop, key, "1200x760 default text");
        }

        // Spacer separates left button from the right-aligned badge group.
        let shortcuts = rect_of(&desktop, "footer-shortcuts");
        let clipboard = rect_of(&desktop, "footer-clipboard");
        assert!(
            clipboard[0] - (shortcuts[0] + shortcuts[2]) > 200.0,
            "1200x760 default text: expected wide spacer between left and right groups, got shortcuts={shortcuts:?} clipboard={clipboard:?}"
        );
    }

    fn drawn_rect_of(rt: &Runtime<BarScene>, key: &str) -> Option<[f32; 4]> {
        rt.elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some(key))
            .map(|e| e.rect)
    }

    #[test]
    fn toggling_tenxer_pill_with_animations_never_overlaps_footer_count() {
        let mut scene = BarScene::full_tenxer(13, RangeKind::Select);
        scene.look.animations = true;
        scene.tenxer = false;
        scene.range = None;
        scene.chord = ChordState::new();
        scene.count = Some(Count {
            text: "alpha_folder — Nov 14, 2023".into(),
            suffix: Some(" — Nov 14, 2023".into()),
            description: "1 of 5 items selected".into(),
        });

        let mut rt = mount(scene, (1200.0, 760.0));
        rt.set_system_reduced_motion(false);
        assert!(rt.state.look.animations);
        let initial_count = drawn_rect_of(&rt, "footer-count").expect("initial footer-count");

        // Toggle 10xer mode ON in an animated commit and inspect drawn rects across the full
        // transition window (~650 ms at 60 fps).
        rt.update(|s, tx| {
            s.tenxer = true;
            tx.animated();
        });
        for step in 0..40 {
            rt.frame(if step == 0 { 0.0 } else { 1.0 / 60.0 });
            let clip = drawn_rect_of(&rt, "footer-clipboard").expect("footer-clipboard mounted");
            let count = drawn_rect_of(&rt, "footer-count").expect("footer-count mounted");
            let tenxer = drawn_rect_of(&rt, "footer-tenxer").expect("footer-tenxer mounted");
            assert!(
                count[0] < initial_count[0],
                "enable frame {step}: footer-count {count:?} should shift left from {initial_count:?}"
            );
            assert!(
                clip[0] + clip[2] <= count[0],
                "enable frame {step}: footer-clipboard {clip:?} overlaps footer-count {count:?}"
            );
            assert!(
                count[0] + count[2] <= tenxer[0],
                "enable frame {step}: footer-count {count:?} overlaps footer-tenxer {tenxer:?}"
            );
        }

        // Toggle 10xer mode OFF in an animated commit: count must never cross over a lingering
        // exiting 10X pill or collide with sibling right-aligned badges.
        rt.update(|s, tx| {
            s.tenxer = false;
            tx.animated();
        });
        for step in 0..40 {
            rt.frame(if step == 0 { 0.0 } else { 1.0 / 60.0 });
            let clip = drawn_rect_of(&rt, "footer-clipboard").expect("footer-clipboard mounted");
            let count = drawn_rect_of(&rt, "footer-count").expect("footer-count mounted");
            assert!(
                (count[0] - initial_count[0]).abs() <= 0.5,
                "disable frame {step}: footer-count {count:?} should return to {initial_count:?}"
            );
            assert!(
                clip[0] + clip[2] <= count[0],
                "disable frame {step}: footer-clipboard {clip:?} overlaps footer-count {count:?}"
            );
            if let Some(tenxer) = drawn_rect_of(&rt, "footer-tenxer") {
                assert!(
                    count[0] + count[2] <= tenxer[0],
                    "disable frame {step}: footer-count {count:?} overlaps exiting footer-tenxer {tenxer:?}"
                );
            }
        }
    }

    #[test]
    fn narrow_single_file_footer_middle_elides_filename_and_preserves_metadata_suffix() {
        use super::{CountWords, Listing, Selected, SingleSelection, summary};

        let name = "a_very_long_filename_for_testing_narrow_footer_ellipsizing_end.txt";
        let listing = Listing {
            total: 4,
            files: 4,
            folders: 0,
            selected: Some(Selected {
                count: 1,
                details: None,
                single: Some(SingleSelection {
                    name: name.to_owned(),
                    is_directory: false,
                    size: Some(15),
                    modified: Some("Nov 14, 2023".to_owned()),
                }),
            }),
            filter: None,
        };
        let count = summary(&listing, &CountWords::default());
        assert_eq!(count.parts(), Some((name, " (15 B) — Nov 14, 2023")));

        let make_scene = || {
            let mut scene = BarScene::full_tenxer(13, RangeKind::Select);
            scene.tenxer = false;
            scene.range = None;
            scene.chord = ChordState::new();
            scene.clipboard = true;
            scene.count = Some(count.clone());
            scene
        };

        // At 420x320 with F1 Shortcuts + Files on clipboard, the filename middle-elides while
        // the size and date suffix stays completely uncut and inside footer bounds.
        let narrow = mount(make_scene(), (420.0, 320.0));
        assert_ordered_and_contained(
            &narrow,
            &["footer-shortcuts", "footer-clipboard", "footer-count"],
            420.0,
            "420x320 single-file footer",
        );
        let elements = narrow.elements();
        let name_el = elements
            .iter()
            .find(|e| e.key.as_deref() == Some("footer-count-name"))
            .expect("footer-count-name");
        let suffix_el = elements
            .iter()
            .find(|e| e.key.as_deref() == Some("footer-count-suffix"))
            .expect("footer-count-suffix");
        assert!(
            name_el.text_cut,
            "long filename should middle-elide on 420x320 viewport"
        );
        assert!(
            !suffix_el.text_cut,
            "metadata suffix should stay intact while filename elides"
        );
        assert_eq!(suffix_el.text.as_deref(), Some(" (15 B) — Nov 14, 2023"));

        // AccessKit exposes one clean status node with the full combined name and no child labels.
        let a11y = narrow.accessibility_tree();
        let status_node = a11y
            .nodes
            .iter()
            .find(|(_, n)| n.author_id() == Some("footer-count"))
            .map(|(_, n)| n)
            .expect("footer-count status node");
        assert_eq!(status_node.role(), rune::accesskit::Role::Status);
        assert_eq!(status_node.label(), Some(count.text.as_str()));
        assert!(
            status_node.children().is_empty(),
            "inner filename and suffix spans must stay hidden from AccessKit"
        );
        assert!(
            a11y.nodes.iter().all(|(_, n)| !matches!(
                n.author_id(),
                Some("footer-count-name" | "footer-count-suffix")
            )),
            "a11y_hidden inner spans must not appear in the accessibility tree"
        );

        // Even when squeezed narrower than the suffix itself, footer-count clips cleanly without
        // visually overflowing its box or pushing siblings out of the footer.
        let cramped = mount(make_scene(), (180.0, 320.0));
        let footer = rect_of(&cramped, "footer");
        let count_rect = rect_of(&cramped, "footer-count");
        assert!(
            count_rect[0] >= footer[0] - 0.5
                && count_rect[0] + count_rect[2] <= footer[0] + footer[2] + 0.5,
            "cramped footer-count {count_rect:?} overflows footer {footer:?}"
        );
        let cramped_suffix = cramped
            .elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some("footer-count-suffix"))
            .expect("cramped footer-count-suffix");
        assert!(
            cramped_suffix.visible[0] + cramped_suffix.visible[2]
                <= count_rect[0] + count_rect[2] + 0.5,
            "cramped suffix visible bounds {:?} must stay clipped inside footer-count {count_rect:?}",
            cramped_suffix.visible
        );
    }
}
