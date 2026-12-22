// SPDX-License-Identifier: MIT

use std::{ffi::OsString, path::PathBuf};

use super::{Invocation, Kind, check, parse, report};

/// What `parse` returns: `None` when the launch is not a check.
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
            invocation(Kind::Plugin, false, &["a", "b"]),
        ),
        (
            &["--check-integration", "--json", "a"],
            invocation(Kind::Integration, true, &["a"]),
        ),
        (
            &["--check-plugin", "--", "--json"],
            invocation(Kind::Plugin, false, &["--json"]),
        ),
        (
            &["--check-plugin"],
            Some(Err("name at least one directory".to_owned())),
        ),
        (
            &["--check-plugin", "--load", "a"],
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
    assert_eq!(check(Kind::Plugin, &plugin), Vec::<String>::new());
    assert_eq!(check(Kind::Integration, &integration), Vec::<String>::new());
    assert_eq!(
        check(Kind::Plugin, &integration),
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
