// SPDX-License-Identifier: MIT

use std::{
    ffi::OsString,
    os::unix::ffi::OsStringExt,
    path::{Path, PathBuf},
};

use super::*;
use ActionError as E;

const PY_ACT: &str = "schema_version = 1\nid = \"resize-images\"\nname = \"Resize images\"\nicon = \"image\"\nmenu = \"submenu\"\n[when]\nkinds = [\"file\"]\nextensions = [\"png\", \"jpg\"]\n[run]\nruntime = \"python\"\nentrypoint = \"main.py\"\nmode = \"per-item\"\non_error = \"continue\"\n";
const CMD_ACT: &str = "schema_version = 1\nid = \"build-project\"\nname = \"Build project\"\nmenu = \"top\"\n[when]\nkinds = [\"folder\"]\nmin_items = 1\nmax_items = 1\n[run]\nruntime = \"command\"\nprogram = \"make\"\nargs = [\"-C\", \"{path}\"]\nmode = \"per-item\"\nworking_directory = \"parent\"\nconfirm = true\n";
const SH_ACT: &str = "schema_version = 1\nid = \"checksums\"\nname = \"Generate checksums\"\n[when]\n[run]\nruntime = \"bash\"\nentrypoint = \"run.sh\"\n";
const SH_RUN: &str = "runtime = \"bash\"\nentrypoint = \"r.sh\"";

fn m(top: &str, when: &str, run: &str) -> Result<ActionDefinition, ActionError> {
    ActionDefinition::parse(&format!(
        "schema_version = 1\n{top}\n[when]\n{when}\n[run]\n{run}\n"
    ))
}
fn r(run: &str) -> Result<ActionDefinition, ActionError> {
    m("id = \"a1\"\nname = \"Action\"", "kinds = [\"file\"]", run)
}
fn cmd_r(extra: &str) -> Result<ActionDefinition, ActionError> {
    r(&format!("runtime = \"command\"\nprogram = \"c\"\n{extra}"))
}

#[test]
fn parses_round_trips_and_validates_manifests() {
    let py = ActionDefinition::parse(PY_ACT).expect("ok");
    let bash = ActionDefinition::parse(SH_ACT).expect("ok");
    assert_eq!(py.menu, MenuPlacement::Submenu);
    assert_eq!(py.run.script_entrypoint(), Some("main.py"));
    assert_eq!(bash.run.mode, ExecutionMode::WholeSelection);
    let rendered = bash.to_manifest().expect("ok");
    for k in [
        "extensions",
        "mime_types",
        "max_items",
        "description",
        "jobs_panel",
    ] {
        assert!(!rendered.contains(k));
    }
    for def in [py, ActionDefinition::parse(CMD_ACT).expect("ok")] {
        let s = def.to_manifest().expect("ok");
        assert!(s.starts_with(MANIFEST_HEADER) && ActionDefinition::parse(&s).expect("ok") == def);
    }

    let v99 = format!("schema_version = 99\nid = \"a1\"\nname = \"A\"\n[when]\n[run]\n{SH_RUN}\n");
    assert_eq!(
        ActionDefinition::parse(&v99),
        Err(E::UnsupportedSchema { found: 99 })
    );
    for bad in [
        format!("{SH_ACT}jobs_panel = \"sometimes\"\n"),
        format!(
            "schema_version = 1\nid = \"a1\"\nname = \"A\"\nshell = true\n[when]\n[run]\n{SH_RUN}\n"
        ),
        format!(
            "schema_version = 1\nid = \"a1\"\nname = \"A\"\n[when]\n[run]\n{SH_RUN}\n[env]\nF = \"1\"\n"
        ),
    ] {
        assert!(matches!(ActionDefinition::parse(&bad), Err(E::Toml(_))));
    }

    let long_id = "a".repeat(MAX_ACTION_ID_CHARS + 1);
    for id in ["", "-lead", "Upper", "a/b", "..", &long_id] {
        assert_eq!(
            m(&format!("id = \"{id}\"\nname = \"A\""), "", SH_RUN),
            Err(E::InvalidId(id.into()))
        );
    }
    let long_name = "n".repeat(MAX_ACTION_NAME_CHARS + 1);
    for name in ["", " pad", "a\\nb", &long_name] {
        assert_eq!(
            m(&format!("id = \"a1\"\nname = \"{name}\""), "", SH_RUN),
            Err(E::InvalidName)
        );
        assert_eq!(
            m(
                &format!("id = \"a1\"\nname = \"A\"\nsubmenu = \"{name}\""),
                "",
                SH_RUN
            ),
            Err(E::InvalidSubmenu)
        );
    }
    assert_eq!(
        m("id = \"a1\"\nname = \"A\"\nicon = \"../x\"", "", SH_RUN),
        Err(E::InvalidIcon)
    );

    let too_many_ext = (0..=MAX_EXTENSIONS)
        .map(|i| format!("\"e{i}\""))
        .collect::<Vec<_>>()
        .join(",");
    for (when, err) in [
        (
            "extensions = [\".png\"]",
            E::InvalidExtension(".png".into()),
        ),
        (
            "mime_types = [\"image\"]",
            E::InvalidMimeType("image".into()),
        ),
        ("min_items = 0", E::InvalidItemRange),
        ("min_items = 3\nmax_items = 2", E::InvalidItemRange),
        (
            &format!("extensions = [{too_many_ext}]"),
            E::TooManyConditions("extensions"),
        ),
    ] {
        assert_eq!(m("id = \"a1\"\nname = \"A\"", when, SH_RUN), Err(err));
    }

    for ep in ["..", "sub/a.py", "/a.py", "-a.py"] {
        assert_eq!(
            r(&format!("runtime = \"python\"\nentrypoint = \"{ep}\"")),
            Err(E::InvalidEntrypoint(ep.into()))
        );
    }
    for prog in ["", "-rf", "nul\\u0000name"] {
        assert!(matches!(
            r(&format!("runtime = \"command\"\nprogram = \"{prog}\"")),
            Err(E::InvalidProgram(_))
        ));
    }
    assert_eq!(r("runtime = \"python\""), Err(E::MissingEntrypoint));
    assert_eq!(r("runtime = \"command\""), Err(E::MissingProgram));
    assert_eq!(
        r("runtime = \"python\"\nentrypoint = \"a.py\"\nprogram = \"p\""),
        Err(E::UnexpectedProgram)
    );
    assert!(r("runtime = \"bash\"\nentrypoint = \"r.sh\"\nargs = [\"-x\"]").is_err());

    let many_args = vec!["\"x\""; MAX_ARGUMENTS + 1].join(",");
    let long_arg = "x".repeat(MAX_ARGUMENT_CHARS + 1);
    for (extra, err) in [
        ("entrypoint = \"a.py\"", E::UnexpectedEntrypoint),
        (
            "args = [\"{path}\"]\nmode = \"whole-selection\"",
            E::PathTokenInPerItem,
        ),
        (
            "args = [\"{paths}\"]\nmode = \"per-item\"",
            E::PathsTokenInWholeSelection,
        ),
        (
            "args = [\"p-{path}\"]\nmode = \"per-item\"",
            E::InvalidArgument("p-{path}".into()),
        ),
        ("args = [\"{?}\"]", E::InvalidArgument("{?}".into())),
        (&format!("args = [{many_args}]"), E::TooManyArguments),
        (&format!("args = [\"{long_arg}\"]"), E::ArgumentTooLong),
    ] {
        assert_eq!(cmd_r(extra), Err(err));
    }

    let def = cmd_r("args = [\"-f\", \"{parent}\", \"\"]").expect("ok");
    let exp = vec![
        ArgumentToken::Literal("-f".into()),
        ArgumentToken::Parent,
        ArgumentToken::Literal(String::new()),
    ];
    assert_eq!(def.run.argument_tokens(), Ok(exp));
}

#[test]
fn shebangs_matching_argument_expansion_and_id_suggestions() {
    let itp = |p: &str, a: &[&str]| Interpreter {
        program: p.into(),
        arguments: a.iter().map(|s| (*s).into()).collect(),
    };
    for (src, exp) in [
        ("#!/bin/bash\n", Some(itp("/bin/bash", &[]))),
        ("#!/usr/bin/env -S bash -e\n", Some(itp("bash", &["-e"]))),
        (
            "#!/usr/bin/env PYTHONPATH=/tmp python3 -u\n",
            Some(itp("python3", &["-u"])),
        ),
        (
            "#!/usr/bin/python3.12 -B\n",
            Some(itp("/usr/bin/python3.12", &["-B"])),
        ),
        ("#!/usr/bin/env\n", None),
        ("#!/\n", None),
        ("\n#!/bin/bash\n", None),
    ] {
        assert_eq!(interpreter_from_source(src), exp, "{src:?}");
    }
    assert!(!has_shebang("x\n") && has_shebang("#!/bin/sh\r\n"));

    let py = ActionDefinition::parse(PY_ACT).expect("ok");
    assert_eq!(
        py.interpreter_for_source("#!/usr/bin/env python3\n"),
        Ok(Some(itp("python3", &[])))
    );
    assert_eq!(py.interpreter_for_source("print(1)\n"), Ok(None));
    assert_eq!(py.interpreter_for_source("#!/\n"), Err(E::InvalidShebang));
    assert!(matches!(
        py.interpreter_for_source("#!/bin/bash\n"),
        Err(E::ShebangMismatch {
            runtime: ActionRuntime::Python,
            ..
        })
    ));
    let bash = ActionDefinition::parse(SH_ACT).expect("ok");
    assert!(bash.interpreter_for_source("#!/bin/sh\n").is_ok());
    assert!(matches!(
        bash.interpreter_for_source("#!/usr/bin/env python3\n"),
        Err(E::ShebangMismatch {
            runtime: ActionRuntime::Bash,
            ..
        })
    ));
    assert_eq!(
        ActionDefinition::parse(CMD_ACT)
            .expect("ok")
            .interpreter_for_source("#!/usr/bin/perl\n"),
        Ok(None)
    );

    let cond = ActionConditions {
        kinds: vec![InputKind::File],
        extensions: vec!["png".into()],
        mime_types: vec!["image/*".into()],
        min_items: 1,
        max_items: Some(2),
    };
    let png = ActionInput::file("Photo.PNG", Some("image/png"));
    assert!(cond.matches(&[png.clone(), png.clone()]) && !cond.matches(&[]));
    assert!(!cond.matches(&[png.clone(), png.clone(), png.clone()]));
    assert!(!cond.matches(&[png, ActionInput::folder("d")]));
    for bad in [
        ActionInput::file("a.png", Some("application/pdf")),
        ActionInput::file("a.png", None),
        ActionInput::file("a.jpg", Some("image/jpeg")),
    ] {
        assert!(!cond.matches(&[bad]));
    }
    assert_eq!(ActionInput::file(".bashrc", None).extension(), None);
    assert_eq!(
        ActionInput::file("a.TAR.GZ", None).extension().as_deref(),
        Some("gz")
    );
    let raw_in = ActionInput {
        kind: InputKind::File,
        name: OsString::from_vec(b"p\xff.png".to_vec()),
        content_type: Some("image/png".into()),
    };
    assert!(cond.matches(&[raw_in]));

    let parent = Path::new("/home/user/Pic");
    let inputs = [
        PathBuf::from("/home/user/Pic/a b.png"),
        PathBuf::from("/home/user/Pic/-rf"),
    ];
    let toks = [
        ArgumentToken::Literal("-f".into()),
        ArgumentToken::Parent,
        ArgumentToken::Paths,
    ];
    let exp = [
        "-f",
        "/home/user/Pic",
        "/home/user/Pic/a b.png",
        "/home/user/Pic/-rf",
    ]
    .map(OsString::from);
    assert_eq!(expand_arguments(&toks, &inputs, parent).expect("ok"), exp);
    assert_eq!(
        expand_arguments(&[ArgumentToken::Path], &inputs, parent),
        Err(ArgumentTokenError::PathCount(2))
    );
    assert_eq!(
        expand_arguments(&[ArgumentToken::Path], &[PathBuf::from("rel.txt")], parent),
        Err(ArgumentTokenError::RelativePath("rel.txt".into()))
    );

    for (i, e) in [
        ("WebP  (fast)", "webp-fast"),
        ("///", "action"),
        ("2x resize", "2x-resize"),
    ] {
        assert_eq!(suggest_id(i), e);
    }
    assert!(suggest_id(&"n".repeat(200)).len() <= MAX_ACTION_ID_CHARS);
}
