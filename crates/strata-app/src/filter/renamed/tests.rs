// SPDX-License-Identifier: MIT

use std::path::{Path, PathBuf};

use strata_fs::services::SearchItem;

use super::{Renamed, RenamedResult};

const FROM: &str = "/work/c.json";
const TO: &str = "/work/0.md";

fn results(names: &[&str]) -> Vec<SearchItem> {
    names
        .iter()
        .map(|n| SearchItem::for_test(Path::new("/work").join(n), false))
        .collect()
}

fn followed(to: &str) -> Option<Renamed> {
    Some(Renamed {
        from: PathBuf::from(FROM),
        to: PathBuf::from(to),
    })
}

#[test]
fn renamed_result_follows_first_update_and_clear_if_keeps_newer() {
    type Update = (&'static [&'static str], bool, bool);
    let cases: &[(&str, Option<&str>, &[Update])] = &[
        (
            "replaces old",
            Some(TO),
            &[(&["d.txt", "0.md", "a.csv"], true, true)],
        ),
        (
            "waits past pre-rename update",
            Some(TO),
            &[
                (&["d.txt", "c.json", "a.csv"], true, false),
                (&["0.md", "d.txt"], true, true),
            ],
        ),
        (
            "colliding target waits while old stays",
            Some("/work/b.csv"),
            &[(&["a.csv", "b.csv", "c.json", "d.txt"], true, false)],
        ),
        (
            "incomplete waits, complete miss ends",
            Some(TO),
            &[
                (&["d.txt", "a.csv"], false, false),
                (&["d.txt", "a.csv"], true, false),
                (&["d.txt", "0.md", "a.csv"], true, false),
            ],
        ),
        (
            "follows once",
            Some(TO),
            &[(&["0.md", "d.txt"], true, true), (&["0.md"], true, false)],
        ),
        (
            "moved out never follows",
            None,
            &[
                (&["d.txt", "c.json"], true, false),
                (&["d.txt"], true, false),
            ],
        ),
    ];
    for (case, to, updates) in cases {
        let mut pending = RenamedResult::default();
        pending.expect(Path::new(FROM), to.map(Path::new));
        for (i, (names, complete, follows)) in updates.iter().enumerate() {
            let expected = follows.then(|| followed(to.unwrap())).flatten();
            assert_eq!(
                pending.settle(&results(names), *complete),
                expected,
                "{case} #{i}"
            );
        }
    }

    let older = (Path::new("/work/a.csv"), Some(Path::new("/work/a.md")));
    let newer = (Path::new(FROM), Some(Path::new(TO)));
    let mut pending = RenamedResult::default();
    pending.expect(older.0, older.1);
    pending.expect(newer.0, newer.1);
    pending.clear_if(older.0, older.1);
    assert_eq!(
        pending.settle(&results(&["0.md", "d.txt"]), true),
        followed(TO)
    );

    pending.expect(newer.0, newer.1);
    pending.clear_if(newer.0, None);
    assert_eq!(
        pending.settle(&results(&["0.md", "d.txt"]), true),
        followed(TO)
    );

    pending.expect(newer.0, newer.1);
    pending.clear_if(newer.0, newer.1);
    assert_eq!(pending.settle(&results(&["0.md", "d.txt"]), true), None);
}
