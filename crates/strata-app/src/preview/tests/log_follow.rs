// SPDX-License-Identifier: MIT

use std::{fs, io::Write, path::Path};

use strata_components::{code_view::CodeState, preview_drawer::PreviewTarget};
use strata_core::model::Location;
use strata_fs::services::LOG_POLL_INTERVAL;

use super::{super::load::TEXT_BYTE_LIMIT, *};
use crate::{host::offscreen::Offscreen, test_support::hosted};

const MODULE: &str = "preview::tests::log_follow";

fn append(path: &Path, text: &str) {
    fs::OpenOptions::new()
        .append(true)
        .open(path)
        .unwrap()
        .write_all(text.as_bytes())
        .unwrap();
}
fn code(h: &Offscreen) -> Option<&CodeState> {
    h.app().preview.viewer.code_state()
}
fn follows(h: &Offscreen) -> bool {
    h.app().preview.loader.log_follow.is_some()
}

#[test]
fn a_previewed_log_follows_appends_without_moving_a_reader_who_scrolled_up() {
    hosted(
        MODULE,
        "a_previewed_log_follows_appends_without_moving_a_reader_who_scrolled_up",
        |mut h| {
            let lines: String = (0..200).map(|i| format!("line {i}\n")).collect();
            let dir = listed_with(&mut h, &[("build.log", &lines), ("notes.txt", "notes\n")]);
            let log = dir.path().join("build.log");
            select(&mut h, &Location::local(&log));
            wait_until(&mut h, |h| {
                follows(h)
                    && code(h).is_some_and(|c| {
                        c.text().as_ref() == lines && c.at_end() && c.scroll_offset() > 0.0
                    })
            });

            append(&log, "line 200\n");
            wait_until(&mut h, |h| {
                code(h).is_some_and(|c| c.text().ends_with("line 199\nline 200\n") && c.at_end())
            });

            upd(&mut h, |a, tx| {
                a.preview.viewer.scroll_code_edge(false, tx);
            });
            wait_until(&mut h, |h| {
                code(h).is_some_and(|c| c.scroll_offset() == 0.0)
            });
            append(&log, "line 201\n");
            wait_until(&mut h, |h| {
                code(h).is_some_and(|c| c.text().ends_with("line 201\n"))
            });
            assert_eq!(code(&h).map(CodeState::scroll_offset), Some(0.0));

            select(&mut h, &Location::local(dir.path().join("notes.txt")));
            wait_until(&mut h, |h| {
                !follows(h) && code(h).is_some_and(|c| c.text().as_ref() == "notes\n")
            });
        },
    );
}

#[test]
fn a_followed_log_that_outgrows_the_limit_says_so() {
    hosted(
        MODULE,
        "a_followed_log_that_outgrows_the_limit_says_so",
        |mut h| {
            let line = format!("{}\n", "x".repeat(1023));
            let lines = line.repeat(TEXT_BYTE_LIMIT / line.len());
            let dir = listed_with(&mut h, &[("build.log", &lines)]);
            let log = dir.path().join("build.log");
            select(&mut h, &Location::local(&log));
            wait_until(&mut h, |h| {
                follows(h) && code(h).is_some_and(|c| c.at_end() && c.scroll_offset() > 0.0)
            });
            let says_limited = |h: &mut Offscreen| {
                h.runtime().elements().iter().any(|e| {
                    e.text
                        .as_deref()
                        .is_some_and(|t| t.contains("Preview limited to the last 1 MB"))
                })
            };
            assert!(!says_limited(&mut h));

            append(&log, "newest\n");
            wait_until(&mut h, |h| {
                code(h).is_some_and(|c| c.text().ends_with("newest\n") && c.at_end())
            });
            assert!(says_limited(&mut h));
        },
    );
}

#[test]
fn a_search_result_line_in_a_log_stays_in_place_of_the_end() {
    hosted(
        MODULE,
        "a_search_result_line_in_a_log_stays_in_place_of_the_end",
        |mut h| {
            let short: String = (1..=400).map(|i| format!("line {i}\n")).collect();
            let pad = "x".repeat(1000);
            let long: String = (1..=1500).map(|i| format!("line {i} {pad}\n")).collect();
            assert!(long.len() > TEXT_BYTE_LIMIT);
            let dir = listed_with(&mut h, &[("short.log", &short), ("long.log", &long)]);
            disable_auto_preview(&mut h);
            for (name, line_200) in [
                ("short.log", "line 200".to_owned()),
                ("long.log", format!("line 200 {pad}")),
            ] {
                let log = dir.path().join(name);
                let location = Location::local(&log);
                upd(&mut h, move |a, tx| {
                    let target = Some(PreviewTarget::Line {
                        line: 200,
                        column: None,
                    });
                    super::super::show_search_file_at(a, location, name.into(), target, tx);
                });
                wait_until(&mut h, |h| follows(h) && code(h).is_some());

                append(&log, "newest\n");
                let start = std::time::Instant::now();
                h.run_until(3 * LOG_POLL_INTERVAL, |_| {
                    start.elapsed() > 2 * LOG_POLL_INTERVAL
                });
                assert_eq!(h.runtime().selected_text(), Some(line_200), "{name}");
                assert!(!code(&h).unwrap().at_end(), "{name}");

                upd(&mut h, |a, tx| {
                    a.preview.viewer.scroll_code_edge(true, tx);
                });
                wait_until(&mut h, |h| {
                    code(h).is_some_and(|c| c.text().ends_with("newest\n") && c.at_end())
                });
            }
        },
    );
}
