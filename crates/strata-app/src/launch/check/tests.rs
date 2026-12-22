// SPDX-License-Identifier: MIT

use std::{ffi::OsString, path::PathBuf};

use super::{Invocation, Kind, check, parse, report};

type Parsed = Option<Result<Invocation, String>>;

fn arguments(list: &[&str]) -> Vec<OsString> {
    std::iter::once("strata")
        .chain(list.iter().copied())
        .map(OsString::from)
        .collect()
}

fn repository(path: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(path)
}

#[test]
fn parses_only_check_launches() {
    let invocation = |kind, json, directories: &[&str]| -> Parsed {
        Some(Ok(Invocation {
            kind,
            json,
            directories: directories.iter().map(PathBuf::from).collect(),
        }))
    };
    let cases: &[(&[&str], Parsed)] = &[
        (&["/srv/files"], None),
        (&["--portal"], None),
        (
            &["--check-plugin", "a", "b"],
            invocation(Kind::Plugin { load: false }, false, &["a", "b"]),
        ),
        (
            &["--check-integration", "--json", "a"],
            invocation(Kind::Integration, true, &["a"]),
        ),
        (
            &["--check-plugin", "--", "--json"],
            invocation(Kind::Plugin { load: false }, false, &["--json"]),
        ),
        (
            &["--check-plugin"],
            Some(Err("name at least one directory".to_owned())),
        ),
        (
            &["--check-plugin", "--load", "a"],
            invocation(Kind::Plugin { load: true }, false, &["a"]),
        ),
        (
            &["--check-integration", "--load", "a"],
            Some(Err("unknown option --load".to_owned())),
        ),
    ];
    for (list, expected) in cases {
        assert_eq!(&parse(&arguments(list)), expected, "{list:?}");
    }
}

#[test]
fn bundled_entries_pass_and_kinds_are_not_mixed_up() {
    let plugin = repository("data/plugins/strata.git-status");
    let integration = repository("integrations/localsend");
    assert_eq!(
        check(Kind::Plugin { load: false }, &plugin),
        Vec::<String>::new()
    );
    assert_eq!(check(Kind::Integration, &integration), Vec::<String>::new());
    assert_eq!(
        check(Kind::Plugin { load: true }, &plugin),
        Vec::<String>::new()
    );
    assert_eq!(
        check(Kind::Plugin { load: false }, &integration),
        vec!["manifest.toml is missing".to_owned()]
    );
    assert_eq!(
        check(Kind::Integration, &plugin),
        vec!["directory name must be a slug".to_owned()]
    );
    assert_eq!(
        check(Kind::Integration, &repository("README.md")),
        vec!["not a directory".to_owned()]
    );
    // A path that does not end in the entry's name, as `.` inside the entry does not.
    assert_eq!(
        check(Kind::Integration, &integration.join("tests/..")),
        Vec::<String>::new()
    );
}

#[test]
fn integration_problem_of_several_lines_has_no_trailing_whitespace() {
    let root = tempfile::tempdir().expect("temporary directory");
    let entry = root.path().join("example");
    std::fs::create_dir(&entry).expect("create entry");
    std::fs::write(entry.join("catalog.toml"), "id =").expect("write catalog");
    let problems = check(Kind::Integration, &entry);
    assert_eq!(problems.len(), 1, "{problems:?}");
    assert!(problems[0].contains('\n'), "{problems:?}");
    assert_eq!(problems[0], problems[0].trim_end());
}

#[test]
fn reports_text_and_json() {
    let results = vec![
        (PathBuf::from("good"), Vec::new()),
        (
            PathBuf::from("bad"),
            vec!["one".to_owned(), "two\ndetail".to_owned()],
        ),
    ];
    assert_eq!(
        report(&results, false),
        "good: ok\nbad: one\nbad: two\n    detail"
    );
    let json: serde_json::Value =
        serde_json::from_str(&report(&results, true)).expect("valid JSON");
    assert_eq!(
        json,
        serde_json::json!([
            {"path": "good", "ok": true, "problems": []},
            {"path": "bad", "ok": false, "problems": ["one", "two\ndetail"]},
        ])
    );
}
