// SPDX-License-Identifier: MIT

use std::path::PathBuf;

use super::*;

fn added(depth: usize, path: &str) -> Visit {
    Visit::Added {
        depth,
        location: Location::local(PathBuf::from(path)),
    }
}

#[test]
fn visits_record_local_columns_once_per_load_and_drop_non_local_or_reset() {
    let non_local = Visit::Added {
        depth: 0,
        location: Location::uri("trash:///"),
    };
    let cases: [(&str, Vec<Visit>, &[&str]); 7] = [
        (
            "lists",
            vec![added(0, "/home/me"), Visit::Loaded(0)],
            &["/home/me"],
        ),
        ("before load", vec![added(0, "/home/me")], &[]),
        (
            "other column",
            vec![added(1, "/home/me/a"), Visit::Loaded(0), Visit::Loaded(1)],
            &["/home/me/a"],
        ),
        (
            "once per load",
            vec![added(0, "/home/me"), Visit::Loaded(0), Visit::Loaded(0)],
            &["/home/me"],
        ),
        (
            "truncated",
            vec![
                added(0, "/home/me"),
                added(1, "/home/me/a"),
                Visit::Truncated(1),
                Visit::Loaded(1),
                Visit::Loaded(0),
            ],
            &["/home/me"],
        ),
        (
            "reset",
            vec![added(0, "/home/me"), Visit::Reset, Visit::Loaded(0)],
            &[],
        ),
        ("non-local", vec![non_local, Visit::Loaded(0)], &[]),
    ];
    for (case, visits, expected) in cases {
        let mut recorder = Visits::default();
        let recorded: Vec<PathBuf> = visits
            .into_iter()
            .filter_map(|v| recorder.handle(v))
            .collect();
        let want: Vec<PathBuf> = expected.iter().map(PathBuf::from).collect();
        assert_eq!(recorded, want, "{case}");
    }
}
