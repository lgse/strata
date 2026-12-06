// SPDX-License-Identifier: MIT

use std::{collections::HashMap, ffi::OsString, os::unix::ffi::OsStringExt, path::Path};

use super::{
    ALLOWED_RUNTIME_ROOTS, ConfigurationProblem, GDK_PIXBUF_MODULE_FILE_VARIABLE, PATH_VARIABLE,
    PRLIMIT_VARIABLE, ROOT_VARIABLE, Runtime, configuration_problem, resolve,
};

fn resolve_with(vars: &[(&str, &str)]) -> Runtime {
    let map: HashMap<_, _> = vars.iter().map(|(k, v)| (*k, OsString::from(v))).collect();
    resolve(|n| map.get(n).cloned())
}

#[test]
fn runtime_overrides_merge_with_embedded_defaults_and_reject_unsafe_values() {
    let emb = Runtime::embedded();
    assert_eq!(resolve_with(&[]), emb);

    let full = resolve_with(&[
        (PATH_VARIABLE, "/nix/store/ffmpeg/bin:/nix/store/magick/bin"),
        (ROOT_VARIABLE, "/nix/store"),
        (PRLIMIT_VARIABLE, "/nix/store/util-linux/bin/prlimit"),
        (
            GDK_PIXBUF_MODULE_FILE_VARIABLE,
            "/nix/store/loaders/loaders.cache",
        ),
    ]);
    assert_eq!(full.root, "/nix/store");
    assert_eq!(full.prlimit, "/nix/store/util-linux/bin/prlimit");
    assert_eq!(
        full.gdk_pixbuf_module_file.as_deref(),
        Some("/nix/store/loaders/loaders.cache")
    );
    let dirs: Vec<_> = full.tool_directories().collect();
    assert_eq!(
        dirs,
        [
            Path::new("/nix/store/ffmpeg/bin"),
            Path::new("/nix/store/magick/bin")
        ]
    );

    let part = resolve_with(&[(ROOT_VARIABLE, "/gnu/store")]);
    assert!(part.root == "/gnu/store" && part.path == emb.path && part.prlimit == emb.prlimit);

    for bad in [
        "",
        "/",
        "/home",
        "/home/alice",
        "/root",
        "/tmp",
        "/run/user/1000",
        "/usr/..",
        "/usr/../home",
        "/nix/store/./..",
        "usr",
        "nix/store",
        "/usrdata",
    ] {
        assert_eq!(
            resolve_with(&[(ROOT_VARIABLE, bad)]).root,
            emb.root,
            "{bad:?}"
        );
    }
    for root in ALLOWED_RUNTIME_ROOTS {
        let nested = format!("{root}/fhs-env/usr");
        assert_eq!(resolve_with(&[(ROOT_VARIABLE, root)]).root, *root);
        assert_eq!(resolve_with(&[(ROOT_VARIABLE, &nested)]).root, nested);
    }
    for bad in [
        "",
        "bin",
        "/usr/bin:",
        ":/usr/bin",
        "/usr/bin:rel",
        "/usr/../bin",
    ] {
        assert_eq!(
            resolve_with(&[(PATH_VARIABLE, bad)]).path,
            emb.path,
            "{bad:?}"
        );
    }
    for bad in ["", "prlimit", "/usr/bin/../bin/prlimit", "usr/bin/prlimit"] {
        let r = resolve_with(&[
            (PRLIMIT_VARIABLE, bad),
            (GDK_PIXBUF_MODULE_FILE_VARIABLE, bad),
        ]);
        assert!(r.prlimit == emb.prlimit && r.gdk_pixbuf_module_file == emb.gdk_pixbuf_module_file);
    }
    let bad_utf8 = resolve(|n| {
        (n == ROOT_VARIABLE || n == PATH_VARIABLE)
            .then(|| OsString::from_vec(vec![b'/', b'u', 0xff]))
    });
    assert_eq!(bad_utf8, emb);
}

#[test]
fn configuration_problem_names_the_missing_runtime_piece() {
    let temp = tempfile::tempdir().expect("tempdir");
    let root = temp.path().join("root");
    let bin = temp.path().join("bin");
    std::fs::create_dir_all(&bin).expect("bin");
    std::fs::create_dir(&root).expect("root");
    let prlimit = bin.join("prlimit");
    std::fs::write(&prlimit, b"#!/bin/sh\n").expect("prlimit");
    let path = bin.display().to_string();
    let runtime = || Runtime {
        path: path.clone(),
        root: root.display().to_string(),
        prlimit: prlimit.display().to_string(),
        gdk_pixbuf_module_file: None,
    };
    assert_eq!(configuration_problem(&runtime(), true), None);
    assert_eq!(configuration_problem(&runtime(), false), None);

    let missing_prlimit = Runtime {
        prlimit: bin.join("missing").display().to_string(),
        ..runtime()
    };
    assert_eq!(
        configuration_problem(&missing_prlimit, true),
        Some(ConfigurationProblem::PrlimitMissing {
            path: missing_prlimit.prlimit.clone(),
        })
    );
    assert_eq!(configuration_problem(&missing_prlimit, false), None);

    let missing_root = Runtime {
        root: temp.path().join("missing-root").display().to_string(),
        ..runtime()
    };
    assert_eq!(
        configuration_problem(&missing_root, true),
        Some(ConfigurationProblem::RootMissing {
            path: missing_root.root.clone(),
        })
    );
}
