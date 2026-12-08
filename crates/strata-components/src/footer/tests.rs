// SPDX-License-Identifier: MIT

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

fn sel(count: usize, d: Option<(usize, usize, usize, u64)>) -> Option<Selected> {
    Some(Selected {
        count,
        details: d.map(
            |(files, folders, known_files, known_bytes)| SelectionDetails {
                files,
                folders,
                known_files,
                known_bytes,
            },
        ),
        single: None,
    })
}

fn single(name: &str, dir: bool, size: Option<u64>, modified: Option<&str>) -> Option<Selected> {
    let d = if dir {
        SelectionDetails {
            files: 0,
            folders: 1,
            known_files: 0,
            known_bytes: 0,
        }
    } else {
        SelectionDetails {
            files: 1,
            folders: 0,
            known_files: usize::from(size.is_some()),
            known_bytes: size.unwrap_or(0),
        }
    };
    Some(Selected {
        count: 1,
        details: Some(d),
        single: Some(SingleSelection {
            name: name.into(),
            is_directory: dir,
            size,
            modified: modified.map(str::to_owned),
        }),
    })
}

fn count(l: &Listing) -> Count {
    summary(l, &CountWords::default())
}

#[test]
fn count_summary_covers_empty_selection_limits_filters_single_entry_and_formatting() {
    for (l, want_t, want_d) in [
        (listing(), "5 items", "3 files, 2 folders"),
        (Listing::default(), "0 items", "0 files, 0 folders"),
        (
            Listing {
                total: 1,
                files: 1,
                ..Listing::default()
            },
            "1 item",
            "1 file, 0 folders",
        ),
        (
            Listing {
                total: 1_234,
                files: 1_234,
                ..Listing::default()
            },
            "1,234 items",
            "1,234 files, 0 folders",
        ),
    ] {
        let c = count(&l);
        assert_eq!((c.text.as_str(), c.description.as_str()), (want_t, want_d));
    }
    assert_eq!(
        (
            decimal_size(3).as_str(),
            decimal_size(1_500).as_str(),
            decimal_size(64_000_000).as_str()
        ),
        ("3 B", "1.5 kB", "64.0 MB")
    );
    let custom = CountWords {
        items: std::rc::Rc::new(|n| format!("{n} entries")),
        ..CountWords::default()
    };
    assert_eq!(summary(&listing(), &custom).text, "5 entries");

    for (s, want) in [
        (
            sel(3, Some((2, 1, 2, 64_000_000))),
            "1 folder, 2 files selected (64.0 MB)",
        ),
        (
            sel(2, Some((2, 0, 1, 3))),
            "2 files selected (3 B known; size incomplete)",
        ),
        (
            sel(1, Some((1, 0, 0, 0))),
            "1 file selected (size unavailable)",
        ),
        (sel(2, Some((0, 2, 0, 0))), "2 folders selected"),
        (sel(5, Some((3, 2, 3, 10))), "2 folders, 3 files selected"),
        (sel(3, None), "3 items selected"),
    ] {
        let mut l = listing();
        l.selected = s;
        assert_eq!(count(&l).text, want);
    }
    let big = |n| Listing {
        total: 200,
        files: 200,
        folders: 0,
        selected: sel(n, Some((n, 0, n, 1))),
        filter: None,
    };
    assert_eq!(count(&big(65)).text, "65 items selected");
    assert_eq!(count(&big(64)).text, "64 files selected (1 B)");

    // Filter displayed overrides selection; pending falls back to directory.
    let mut l = listing();
    l.filter = Some(FilterCounts {
        files: 1,
        folders: 0,
        displayed: true,
    });
    l.selected = sel(1, Some((1, 0, 1, 5)));
    assert_eq!(count(&l).text, "1 item");
    l.filter.as_mut().unwrap().displayed = false;
    l.selected = None;
    assert_eq!(count(&l).text, "5 items");

    for (s, want_t, want_p) in [
        (
            single("README.md", false, Some(803), Some("Aug 24, 15:45")),
            "README.md (803 B) — Aug 24, 15:45",
            Some(("README.md", " (803 B) — Aug 24, 15:45")),
        ),
        (
            single("README.md", false, Some(803), None),
            "README.md (803 B)",
            Some(("README.md", " (803 B)")),
        ),
        (
            single("broken", false, None, Some("—")),
            "broken (size unavailable)",
            Some(("broken", " (size unavailable)")),
        ),
        (
            single("Projects", true, Some(4096), Some("3w ago")),
            "Projects — 3w ago",
            Some(("Projects", " — 3w ago")),
        ),
        (single("Projects", true, None, Some("—")), "Projects", None),
    ] {
        let mut l = listing();
        l.selected = s;
        let c = count(&l);
        assert_eq!((c.text.as_str(), c.parts()), (want_t, want_p));
    }
    let sole = Listing {
        total: 1,
        files: 0,
        folders: 1,
        selected: single("only_dir", true, None, Some("Just now")),
        filter: None,
    };
    assert_eq!(count(&sole).text, "only_dir — Just now");
}

mod bar_layout {
    use rune::{Cx, El, Env, Runtime, Tx, col, el};
    use strata_kit::look::{Look, LookParams};

    use crate::collection::keyboard::RangeKind;
    use crate::filter_bar::{
        self, Flash,
        chord::{self, ChordMap, ChordOption, ChordState},
    };
    use crate::footer::{Count, FilterMark, Footer, FooterLabels, ReferenceState, SortIndicator};
    use crate::progress_dock::jobs::{JobRow, JobStatus, Jobs, JobsState};

    struct BarScene {
        look: Look,
        reference: ReferenceState,
        tenxer: bool,
        range: Option<RangeKind>,
        mark: Option<FilterMark>,
        hit: Option<String>,
        count: Option<Count>,
        sort_indicator: Option<SortIndicator>,
        flash: Flash,
        chord: ChordState<()>,
        jobs_state: JobsState,
        job_rows: Vec<JobRow>,
    }

    impl BarScene {
        fn new(text_size: u16, tenxer: bool) -> Self {
            let mut chord = ChordState::new();
            if tenxer {
                chord.arm(ChordMap {
                    mark: "g-".into(),
                    name: "g-".into(),
                    options: vec![ChordOption::mention("h", "Home")],
                });
            }
            Self {
                look: Look::fallback(true).with_params(&LookParams {
                    text_size,
                    ..LookParams::default()
                }),
                reference: ReferenceState::default(),
                tenxer,
                range: tenxer.then_some(RangeKind::Select),
                mark: None,
                hit: None,
                count: Some(Count {
                    text: "2 folders selected".into(),
                    suffix: None,
                    description: "2 of 5 items selected".into(),
                }),
                sort_indicator: None,
                flash: Flash::new(),
                chord,
                jobs_state: JobsState::default(),
                job_rows: Vec::new(),
            }
        }
    }

    fn mount(scene: BarScene, vp: (f32, f32)) -> Runtime<BarScene> {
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
                .clipboard(true)
                .tenxer(s.tenxer)
                .mark(s.mark.clone())
                .current_hit(s.hit.clone())
                .range(s.range)
                .flash(filter_bar::flash(&s.look, "footer-flash", &s.flash))
                .chord(chord::pill(&s.look, "footer-chord", &s.chord))
                .jobs(jobs)
                .count(s.count.clone())
                .sort_indicator(s.sort_indicator.clone())
                .labels(FooterLabels::default())
                .build(s, &s.look);
            rune_kit::root(
                col()
                    .w_full()
                    .h_full()
                    .child(el().w_full().grow(1.0).min_h(0.0))
                    .children(footer),
                layer,
            )
        }
        let mut rt = Runtime::new(scene, view, vp, Env::new(true, 1.0));
        rt.frame(0.0);
        rt.frame(1.0 / 60.0);
        rt
    }

    fn find(rt: &Runtime<BarScene>, key: &str) -> rune::ElementInfo {
        rt.elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some(key))
            .expect(key)
    }

    fn assert_ordered(rt: &Runtime<BarScene>, keys: &[&str], vp_w: f32) {
        let f = find(rt, "footer").target;
        assert!(f[0] >= -0.5 && f[0] + f[2] <= vp_w + 0.5);
        let mut prev = f[0] - 0.5;
        for &k in keys {
            let r = find(rt, k).target;
            assert!(
                r[0] >= f[0] - 0.5 && r[0] + r[2] <= f[0] + f[2] + 0.5 && r[0] + 0.5 >= prev,
                "{k}"
            );
            prev = r[0] + r[2];
        }
    }

    #[test]
    fn footer_containment_priority_tenxer_animation_and_single_file_elision() {
        // 1. Desktop & narrow all-items preserve order, containment, priority indicators, and shortcuts toggle.
        let mut s = BarScene::new(33, true);
        s.hit = Some("nested/deep/very-long-search-hit-filename.txt".into());
        s.mark = Some(FilterMark::Search("long-search-query".into()));
        s.flash.show("Copied 12 files", &mut Tx::default());
        s.job_rows = vec![JobRow::new(1, "Compress", JobStatus::Running, 0.0)];
        let mut narrow = mount(s, (640.0, 480.0));
        assert_ordered(
            &narrow,
            &[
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
            ],
            640.0,
        );
        for k in [
            "footer-range",
            "footer-jobs",
            "footer-chord-pill",
            "footer-tenxer",
        ] {
            assert!(!find(&narrow, k).text_cut, "{k}");
        }
        assert_eq!(
            find(&narrow, "footer-shortcuts").label.as_deref(),
            Some("F1 Shortcuts")
        );
        let r = find(&narrow, "footer-shortcuts").target;
        for want in [true, false] {
            let (x, y) = (r[0] + r[2] / 2.0, r[1] + r[3] / 2.0);
            narrow.pointer_move(x, y);
            narrow.pointer_down(x, y);
            narrow.pointer_up(x, y);
            narrow.frame(1.0 / 60.0);
            assert_eq!(narrow.state.reference.is_open(), want);
        }

        // 2. Toggling animated tenxer pill never overlaps count.
        let mut a = BarScene::new(13, false);
        a.look.animations = true;
        a.count = Some(Count {
            text: "alpha_folder — Nov 14, 2023".into(),
            suffix: Some(" — Nov 14, 2023".into()),
            description: "1 of 5".into(),
        });
        let mut rt = mount(a, (1200.0, 760.0));
        rt.set_system_reduced_motion(false);
        let x0 = find(&rt, "footer-count").rect[0];
        for enable in [true, false] {
            rt.update(|s, tx| {
                s.tenxer = enable;
                tx.animated();
            });
            for step in 0..40 {
                rt.frame(if step == 0 { 0.0 } else { 1.0 / 60.0 });
                let (clip, cnt) = (
                    find(&rt, "footer-clipboard").rect,
                    find(&rt, "footer-count").rect,
                );
                assert!(clip[0] + clip[2] <= cnt[0]);
                if enable {
                    let tx = find(&rt, "footer-tenxer").rect;
                    assert!(cnt[0] < x0 && cnt[0] + cnt[2] <= tx[0]);
                } else {
                    assert!((cnt[0] - x0).abs() <= 0.5);
                }
            }
        }

        // 3. Single file middle-elides name, preserves suffix, exposes Status a11y, and stays contained when cramped.
        let count = super::count(&super::Listing {
            total: 4,
            files: 4,
            folders: 0,
            selected: super::single(
                "a_very_long_filename_for_testing_narrow_footer_ellipsizing_end.txt",
                false,
                Some(15),
                Some("Nov 14, 2023"),
            ),
            filter: None,
        });
        let make = || {
            let mut s = BarScene::new(13, false);
            s.count = Some(count.clone());
            s
        };
        let n = mount(make(), (420.0, 320.0));
        assert_ordered(
            &n,
            &["footer-shortcuts", "footer-clipboard", "footer-count"],
            420.0,
        );
        let (ne, se) = (
            find(&n, "footer-count-name"),
            find(&n, "footer-count-suffix"),
        );
        assert!(
            ne.text_cut && !se.text_cut && se.text.as_deref() == Some(" (15 B) — Nov 14, 2023")
        );
        let a11y = n.accessibility_tree();
        let st = &a11y
            .nodes
            .iter()
            .find(|(_, n)| n.author_id() == Some("footer-count"))
            .unwrap()
            .1;
        assert_eq!(
            (st.role(), st.label(), st.children().is_empty()),
            (
                rune::accesskit::Role::Status,
                Some(count.text.as_str()),
                true
            )
        );
        let cr = mount(make(), (180.0, 320.0));
        let (f, c, cs) = (
            find(&cr, "footer").target,
            find(&cr, "footer-count").target,
            find(&cr, "footer-count-suffix").visible,
        );
        assert!(c[0] + c[2] <= f[0] + f[2] + 0.5 && cs[0] + cs[2] <= c[0] + c[2] + 0.5);
    }

    #[test]
    fn footer_sort_indicator_renders_sibling_across_word_orders_without_changing_count() {
        for (indicator, expect_prefix, expect_suffix) in [
            (
                SortIndicator {
                    prefix: "Sorted by ".into(),
                    field: "Git status".into(),
                    suffix: String::new(),
                    accessible: "Sorted by Git status".into(),
                },
                true,
                false,
            ),
            (
                SortIndicator {
                    prefix: String::new(),
                    field: "Git ステータス".into(),
                    suffix: "で並べ替え".into(),
                    accessible: "Git ステータスで並べ替え".into(),
                },
                false,
                true,
            ),
        ] {
            let mut s = BarScene::new(13, false);
            s.sort_indicator = Some(indicator.clone());
            let rt = mount(s, (800.0, 320.0));

            // Sibling footer-count stays intact alongside footer-sort.
            assert_eq!(
                find(&rt, "footer-count").label.as_deref(),
                Some("2 folders selected")
            );
            let has_key = |k: &str| {
                rt.elements()
                    .iter()
                    .any(|e| !e.exiting && e.key.as_deref() == Some(k))
            };
            assert!(has_key("footer-sort"));
            assert_eq!(has_key("footer-sort-prefix"), expect_prefix);
            assert!(has_key("footer-sort-field"));
            assert_eq!(has_key("footer-sort-suffix"), expect_suffix);
            assert_eq!(
                find(&rt, "footer-sort-field").text.as_deref(),
                Some(indicator.field.as_str())
            );

            let a11y = rt.accessibility_tree();
            let node = &a11y
                .nodes
                .iter()
                .find(|(_, n)| n.author_id() == Some("footer-sort"))
                .expect("footer-sort a11y node")
                .1;
            assert_eq!(
                (node.role(), node.label(), node.children().is_empty()),
                (
                    rune::accesskit::Role::Status,
                    Some(indicator.accessible.as_str()),
                    true
                )
            );
        }
    }
}
