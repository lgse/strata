// SPDX-License-Identifier: MIT

use mlua::{Lua, Value};
use strata_plugin_ir::{
    MAX_SEARCH_LOCATION_BYTES, MAX_SEARCH_PATH_BYTES, MAX_SEARCH_RESULTS, MAX_SEARCH_SNIPPET_BYTES,
};

use super::parse_search_response;

#[test]
fn parses_valid_results_and_nil() {
    let lua = Lua::new();
    let val: Value = lua
        .load(
            r#"
            return {
                results = {
                    {
                        path = "/home/alice/.notes/v1..2.md",
                        location = "line 3",
                        snippet = "hello\n\tworld",
                        is_directory = false,
                    },
                    {
                        path = "/home/alice/docs",
                        location = "",
                        snippet = "",
                        is_directory = true,
                    },
                    { path = "/home/alice/plain.txt" },
                },
            }
            "#,
        )
        .eval()
        .expect("eval");
    let resp = parse_search_response(&val)
        .expect("parse")
        .expect("some response");
    assert_eq!(resp.results.len(), 3);
    assert_eq!(resp.results[0].path, "/home/alice/.notes/v1..2.md");
    assert_eq!(resp.results[0].location.as_deref(), Some("line 3"));
    assert_eq!(resp.results[0].snippet.as_deref(), Some("hello\n\tworld"));
    assert!(!resp.results[0].is_directory);
    assert_eq!(resp.results[1].location, None);
    assert_eq!(resp.results[1].snippet, None);
    assert!(resp.results[1].is_directory);
    assert_eq!(resp.results[2].location, None);
    assert_eq!(resp.results[2].snippet, None);
    assert!(!resp.results[2].is_directory);

    let bare: Value = lua
        .load(r#"return { { path = "/tmp/one" } }"#)
        .eval()
        .expect("eval bare");
    let bare_resp = parse_search_response(&bare)
        .expect("parse bare")
        .expect("some bare");
    assert_eq!(bare_resp.results.len(), 1);
    assert_eq!(bare_resp.results[0].path, "/tmp/one");

    assert!(parse_search_response(&Value::Nil).expect("nil").is_none());
}

#[test]
fn rejects_wrong_shapes_non_table_entries_and_too_many_results() {
    let lua = Lua::new();
    let non_table: Value = lua.load(r#"return "not a table""#).eval().expect("eval");
    assert!(parse_search_response(&non_table).is_err());

    let bad_results: Value = lua
        .load(r#"return { results = "nope" }"#)
        .eval()
        .expect("eval");
    assert!(parse_search_response(&bad_results).is_err());

    let entry_not_table: Value = lua
        .load(r#"return { results = { { path = "/ok" }, "bad" } }"#)
        .eval()
        .expect("eval");
    assert!(parse_search_response(&entry_not_table).is_err());

    let too_many: Value = lua
        .load(format!(
            r#"
            local results = {{}}
            for i = 1, {} do
                results[i] = {{ path = "/p" .. i }}
            end
            return {{ results = results }}
            "#,
            MAX_SEARCH_RESULTS + 1
        ))
        .eval()
        .expect("eval");
    let err = parse_search_response(&too_many).expect_err("too many must fail");
    assert!(
        err.to_string().contains(&MAX_SEARCH_RESULTS.to_string()),
        "expected limit in error, got: {err}"
    );
}

#[test]
fn rejects_bad_paths_locations_snippets_and_is_directory() {
    let lua = Lua::new();
    let cases = vec![
        ("missing path", r#"return { results = { {} } }"#.to_owned()),
        (
            "empty path",
            r#"return { results = { { path = "" } } }"#.to_owned(),
        ),
        (
            "relative path",
            r#"return { results = { { path = "relative/file" } } }"#.to_owned(),
        ),
        (
            "path with NUL",
            r#"return { results = { { path = "/bad\0path" } } }"#.to_owned(),
        ),
        (
            "path with newline",
            r#"return { results = { { path = "/bad\npath" } } }"#.to_owned(),
        ),
        (
            "path with '..' component",
            r#"return { results = { { path = "/home/alice/../bob/secret" } } }"#.to_owned(),
        ),
        (
            "path with trailing '..'",
            r#"return { results = { { path = "/home/alice/.." } } }"#.to_owned(),
        ),
        (
            "path with '.' component",
            r#"return { results = { { path = "/home/./alice" } } }"#.to_owned(),
        ),
        (
            "path with bidi override",
            r#"return { results = { { path = "/home/alice/\u{202E}fdp.exe" } } }"#.to_owned(),
        ),
        (
            "path with right-to-left mark",
            r#"return { results = { { path = "/home/alice/no\u{200F}tes.md" } } }"#.to_owned(),
        ),
        (
            "location with bidi isolate",
            r#"return { results = { { path = "/ok", location = "line \u{2066}3" } } }"#.to_owned(),
        ),
        (
            "oversized path",
            format!(
                r#"return {{ results = {{ {{ path = "/" .. string.rep("a", {}) }} }} }}"#,
                MAX_SEARCH_PATH_BYTES
            ),
        ),
        (
            "oversized location",
            format!(
                r#"return {{ results = {{ {{ path = "/ok", location = string.rep("l", {}) }} }} }}"#,
                MAX_SEARCH_LOCATION_BYTES + 1
            ),
        ),
        (
            "location with control char",
            r#"return { results = { { path = "/ok", location = "a\x1bb" } } }"#.to_owned(),
        ),
        (
            "oversized snippet",
            format!(
                r#"return {{ results = {{ {{ path = "/ok", snippet = string.rep("s", {}) }} }} }}"#,
                MAX_SEARCH_SNIPPET_BYTES + 1
            ),
        ),
        (
            "snippet with NUL",
            r#"return { results = { { path = "/ok", snippet = "a\0b" } } }"#.to_owned(),
        ),
        (
            "non-boolean is_directory",
            r#"return { results = { { path = "/ok", is_directory = "yes" } } }"#.to_owned(),
        ),
        (
            "non-string location",
            r#"return { results = { { path = "/ok", location = 42 } } }"#.to_owned(),
        ),
    ];

    for (label, src) in cases {
        let val: Value = lua.load(&src).eval().expect("eval");
        let err = parse_search_response(&val)
            .err()
            .unwrap_or_else(|| panic!("case '{label}' must be rejected"));
        assert!(
            matches!(err, crate::error::LuauError::ViewNodeLowering { .. }),
            "expected lowering error for '{label}', got: {err}"
        );
    }
}

#[test]
fn strips_control_and_bidi_chars_except_newline_and_tab_from_snippet() {
    let lua = Lua::new();
    let val: Value = lua
        .load(r#"return { results = { { path = "/ok", snippet = "a\x1bb\x07c\nd\te\u{202E}f\u{200B}g" } } }"#)
        .eval()
        .expect("eval");
    let resp = parse_search_response(&val)
        .expect("parse")
        .expect("some response");
    assert_eq!(
        resp.results[0].snippet.as_deref(),
        Some("abc\nd\tef\u{200B}g")
    );

    let control_only: Value = lua
        .load(r#"return { results = { { path = "/ok", snippet = "\x07\x1b" } } }"#)
        .eval()
        .expect("eval");
    let resp = parse_search_response(&control_only)
        .expect("parse")
        .expect("some response");
    assert_eq!(resp.results[0].snippet, None);
}
