// SPDX-License-Identifier: MIT

use std::{ffi::OsString, os::unix::ffi::OsStringExt, time::Duration};

use super::{
    Action, DEFAULT_WAIT_READY_MS, Invocation, ParseError, Target, USAGE, effective_system_dark,
    format_help, parse,
};

fn args(list: &[&str]) -> Vec<OsString> {
    list.iter().map(OsString::from).collect()
}

fn inv(
    target: Target,
    wait_ms: Option<u64>,
    system_dark: Option<bool>,
    rune_args: &[&str],
) -> Action {
    Action::Run(Invocation {
        target,
        wait_ready: wait_ms.map(Duration::from_millis),
        system_dark,
        rune_args: rune_args.iter().map(|s| (*s).to_owned()).collect(),
    })
}

#[test]
fn parse_targets_flags_headless_guard_and_theme() {
    assert_eq!(parse(&[]), Err(ParseError::Empty));
    assert_eq!(
        (parse(&args(&["--help"])), parse(&args(&["--", "--help"]))),
        (Ok(Action::Help), Ok(Action::Help))
    );
    let help = format_help();
    assert!(help.starts_with(USAGE) && help.contains("--snap") && help.contains("--theme"));

    let d = Some(DEFAULT_WAIT_READY_MS);
    let cases: &[(&[&str], Action)] = &[
        (
            &["--snap", "o.png"],
            inv(Target::CurrentDir, d, None, &["--snap", "o.png"]),
        ),
        (
            &["/tmp/f", "--tree", "o.json"],
            inv(
                Target::Directory("/tmp/f".into()),
                d,
                None,
                &["--tree", "o.json"],
            ),
        ),
        (
            &["--plain", "--list-scenes"],
            inv(Target::Plain, d, None, &["--list-scenes"]),
        ),
        (
            &["--no-wait-ready", "--snap", "o.png"],
            inv(Target::CurrentDir, None, None, &["--snap", "o.png"]),
        ),
        (
            &["--wait-ready-ms=750", "--", "--first-pixels"],
            inv(Target::CurrentDir, Some(750), None, &["--first-pixels"]),
        ),
        (
            &["--theme", "light", "--theme", "dark", "--snap", "o.png"],
            inv(
                Target::CurrentDir,
                d,
                Some(true),
                &["--theme", "light", "--theme", "dark", "--snap", "o.png"],
            ),
        ),
    ];
    for (input, exp) in cases {
        assert_eq!(parse(&args(input)).as_ref(), Ok(exp), "{input:?}");
    }

    let dir = OsString::from_vec(b"/tmp/caf\xe9".to_vec());
    assert_eq!(
        parse(&[dir.clone(), "--list-scenes".into()]),
        Ok(inv(Target::Directory(dir), d, None, &["--list-scenes"]))
    );
    assert!(matches!(
        parse(&["--snap".into(), OsString::from_vec(b"o-\xff.png".to_vec())]),
        Err(ParseError::Usage(_))
    ));
    assert_eq!(
        (
            effective_system_dark(Some(false), false),
            effective_system_dark(Some(false), true)
        ),
        (Some(false), None)
    );

    for ok in [
        &["--trace", "t.jsonl"][..],
        &["--video", "d.mp4"],
        &["--native", "--trace", "t.jsonl"],
        &["--window-script", "s.json"],
    ] {
        assert!(matches!(parse(&args(ok)), Ok(Action::Run(_))));
    }
    for bad in [
        &["/tmp/f", "--plain", "--snap", "o.png"][..],
        &["--wait-ready-ms", "0", "--snap", "o.png"],
        &["--wait-ready-ms", "600001", "--snap", "o.png"],
        &["/tmp/f"],
        &["--theme", "light"],
        &["--native"],
        &["--"],
    ] {
        assert!(
            matches!(parse(&args(bad)), Err(ParseError::Usage(_))),
            "{bad:?}"
        );
    }
}
