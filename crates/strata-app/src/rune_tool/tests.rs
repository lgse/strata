// SPDX-License-Identifier: MIT

use std::{ffi::OsString, os::unix::ffi::OsStringExt, time::Duration};

use super::{
    Action, DEFAULT_WAIT_READY_MS, Invocation, ParseError, Target, USAGE, effective_system_dark,
    format_help, parse,
};

fn args(list: &[&str]) -> Vec<OsString> {
    list.iter().map(OsString::from).collect()
}

fn strings(list: &[&str]) -> Vec<String> {
    list.iter().map(|value| (*value).to_owned()).collect()
}

#[test]
fn empty_args_returns_empty_error_and_help_prints_dynamic_flags() {
    assert_eq!(parse(&[]), Err(ParseError::Empty));
    assert_eq!(parse(&args(&["--help"])), Ok(Action::Help));
    assert_eq!(parse(&args(&["-h"])), Ok(Action::Help));
    assert_eq!(parse(&args(&["--", "--help"])), Ok(Action::Help));

    let help = format_help();
    assert!(help.starts_with(USAGE));
    assert!(USAGE.starts_with("usage: strata --rune"));
    for expected in [
        "--snap", "--tree", "--trace", "--video", "--theme", "--size",
    ] {
        assert!(help.contains(expected), "help missing {expected}:\n{help}");
    }
}

#[test]
fn target_defaults_to_cwd_or_accepts_directory_and_plain() {
    assert_eq!(
        parse(&args(&["--snap", "out.png"])),
        Ok(Action::Run(Invocation {
            target: Target::CurrentDir,
            wait_ready: Some(Duration::from_millis(DEFAULT_WAIT_READY_MS)),
            system_dark: None,
            rune_args: strings(&["--snap", "out.png"]),
        }))
    );

    assert_eq!(
        parse(&args(&["/tmp/fixture", "--tree", "out.json", "--settle"])),
        Ok(Action::Run(Invocation {
            target: Target::Directory(OsString::from("/tmp/fixture")),
            wait_ready: Some(Duration::from_millis(DEFAULT_WAIT_READY_MS)),
            system_dark: None,
            rune_args: strings(&["--tree", "out.json", "--settle"]),
        }))
    );

    assert_eq!(
        parse(&args(&["--plain", "--list-scenes"])),
        Ok(Action::Run(Invocation {
            target: Target::Plain,
            wait_ready: Some(Duration::from_millis(DEFAULT_WAIT_READY_MS)),
            system_dark: None,
            rune_args: strings(&["--list-scenes"]),
        }))
    );

    assert!(matches!(
        parse(&args(&["/tmp/fixture", "--plain", "--snap", "out.png"])),
        Err(ParseError::Usage(_))
    ));
}

#[test]
fn wait_ready_controls_and_separator_are_parsed_before_forwarding() {
    assert_eq!(
        parse(&args(&["--no-wait-ready", "--snap", "out.png"])),
        Ok(Action::Run(Invocation {
            target: Target::CurrentDir,
            wait_ready: None,
            system_dark: None,
            rune_args: strings(&["--snap", "out.png"]),
        }))
    );

    assert_eq!(
        parse(&args(&[
            "/tmp/dir",
            "--wait-ready-ms",
            "2500",
            "--",
            "--snap",
            "out.png",
            "--scale",
            "2",
        ])),
        Ok(Action::Run(Invocation {
            target: Target::Directory(OsString::from("/tmp/dir")),
            wait_ready: Some(Duration::from_millis(2500)),
            system_dark: None,
            rune_args: strings(&["--snap", "out.png", "--scale", "2"]),
        }))
    );

    assert_eq!(
        parse(&args(&["--wait-ready-ms=750", "--", "--first-pixels"])),
        Ok(Action::Run(Invocation {
            target: Target::CurrentDir,
            wait_ready: Some(Duration::from_millis(750)),
            system_dark: None,
            rune_args: strings(&["--first-pixels"]),
        }))
    );

    assert_eq!(
        parse(&args(&["--wait-ready-ms", "600000", "--snap", "out.png"])),
        Ok(Action::Run(Invocation {
            target: Target::CurrentDir,
            wait_ready: Some(Duration::from_millis(600_000)),
            system_dark: None,
            rune_args: strings(&["--snap", "out.png"]),
        }))
    );

    for bad in [
        &["--wait-ready-ms"][..],
        &["--wait-ready-ms", "0", "--snap", "out.png"],
        &["--wait-ready-ms", "-5", "--snap", "out.png"],
        &["--wait-ready-ms", "abc", "--snap", "out.png"],
        &["--wait-ready-ms=0", "--snap", "out.png"],
        &["--wait-ready-ms", "600001", "--snap", "out.png"],
        &[
            "--wait-ready-ms",
            "18446744073709551615",
            "--snap",
            "out.png",
        ],
    ] {
        assert!(
            matches!(parse(&args(bad)), Err(ParseError::Usage(_))),
            "expected usage error for {bad:?}"
        );
    }
}

#[test]
fn non_utf8_directory_is_allowed_but_non_utf8_rune_flag_is_rejected() {
    let dir = OsString::from_vec(b"/tmp/caf\xe9".to_vec());
    assert_eq!(
        parse(&[dir.clone(), OsString::from("--list-scenes")]),
        Ok(Action::Run(Invocation {
            target: Target::Directory(dir),
            wait_ready: Some(Duration::from_millis(DEFAULT_WAIT_READY_MS)),
            system_dark: None,
            rune_args: strings(&["--list-scenes"]),
        }))
    );

    let bad_flag = OsString::from_vec(b"out-\xff.png".to_vec());
    assert!(matches!(
        parse(&[OsString::from("--snap"), bad_flag]),
        Err(ParseError::Usage(_))
    ));
}

#[test]
fn headless_guard_accepts_headless_or_explicit_window_flags_and_rejects_bare_runs() {
    for allowed in [
        &["--snap", "out.png"][..],
        &["--tree", "tree.json"],
        &["--html", "out.html"],
        &["--script", "s.json"],
        &["--trace", "trace.jsonl"],
        &["--frames", "10"],
        &["--duration", "auto"],
        &["--out", "frames"],
        &["--video", "demo.mp4"],
        &["--strip", "strip.png"],
        &["--list-scenes"],
        &["--first-pixels"],
        &["--list-windows"],
        &["--desktop", "bg.png"],
        &["--native", "--trace", "t.jsonl"],
        &["--window-script", "s.json"],
        &["--keys", "--snap", "out.png"],
        &["--keys", "bottom-right", "--snap", "out.png"],
    ] {
        assert!(
            matches!(parse(&args(allowed)), Ok(Action::Run(_))),
            "expected allowed launch for {allowed:?}"
        );
    }

    for rejected in [
        &["/tmp/fixture"][..],
        &["--plain"],
        &["--theme", "light"],
        &["--size", "1200x760", "--scale", "2"],
        &["--scene", "--snap"],
        &["--native"],
        &["--native", "--frames", "10"],
        &["--native", "--script", "s.json"],
        &["--"],
    ] {
        assert!(
            matches!(parse(&args(rejected)), Err(ParseError::Usage(_))),
            "expected rejection for {rejected:?}"
        );
    }
}

#[test]
fn theme_flag_extraction_and_pinned_precedence() {
    let light = parse(&args(&["--theme", "light", "--snap", "out.png"]));
    assert_eq!(
        light,
        Ok(Action::Run(Invocation {
            target: Target::CurrentDir,
            wait_ready: Some(Duration::from_millis(DEFAULT_WAIT_READY_MS)),
            system_dark: Some(false),
            rune_args: strings(&["--theme", "light", "--snap", "out.png"]),
        }))
    );

    let overridden = parse(&args(&[
        "--theme", "light", "--theme", "dark", "--snap", "out.png",
    ]));
    assert!(matches!(
        overridden,
        Ok(Action::Run(Invocation {
            system_dark: Some(true),
            ..
        }))
    ));

    // `--scene --theme` does not mistake a value for `--theme`.
    let not_theme = parse(&args(&["--scene", "--theme", "--snap", "out.png"]));
    assert!(matches!(
        not_theme,
        Ok(Action::Run(Invocation {
            system_dark: None,
            ..
        }))
    ));

    assert_eq!(effective_system_dark(Some(false), false), Some(false));
    assert_eq!(effective_system_dark(Some(true), false), Some(true));
    assert_eq!(effective_system_dark(Some(false), true), None);
    assert_eq!(effective_system_dark(None, false), None);
}
