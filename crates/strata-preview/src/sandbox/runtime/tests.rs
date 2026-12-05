// SPDX-License-Identifier: MIT

use std::{
    collections::HashMap,
    ffi::OsString,
    os::unix::ffi::OsStringExt,
    path::{Path, PathBuf},
};

use super::{
    ALLOWED_RUNTIME_ROOTS, BuildConfig, GDK_PIXBUF_MODULE_FILE_VARIABLE, PATH_VARIABLE,
    PRLIMIT_VARIABLE, ROOT_VARIABLE, Runtime, resolve,
};

fn resolve_with(vars: &[(&str, &str)]) -> Runtime {
    let map: HashMap<_, _> = vars.iter().map(|(k, v)| (*k, OsString::from(v))).collect();
    resolve(
        BuildConfig::embedded(),
        |n| map.get(n).cloned(),
        None,
        |_| None,
    )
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
    let bad_utf8 = resolve(
        BuildConfig::embedded(),
        |n| {
            (n == ROOT_VARIABLE || n == PATH_VARIABLE)
                .then(|| OsString::from_vec(vec![b'/', b'u', 0xff]))
        },
        None,
        |_| None,
    );
    assert_eq!(bad_utf8, emb);
}

#[test]
fn unconfigured_store_executables_infer_store_root_tools_and_prlimit() {
    let nix_exe = Path::new("/nix/store/abc-strata/bin/strata");
    let gnu_exe = Path::new("/gnu/store/xyz-strata/bin/strata");
    let tools = |name: &str| match name {
        "prlimit" => Some(PathBuf::from("/nix/store/111-util-linux/bin/prlimit")),
        "ffmpeg" => Some(PathBuf::from("/nix/store/222-ffmpeg/bin/ffmpeg")),
        "ffprobe" => Some(PathBuf::from("/nix/store/222-ffmpeg/bin/ffprobe")),
        "magick" => Some(PathBuf::from("/nix/store/333-imagemagick/bin/magick")),
        "convert" => Some(PathBuf::from("/usr/bin/convert")),
        "dcraw" => Some(PathBuf::from("/gnu/store/444-dcraw/bin/dcraw")),
        _ => None,
    };

    // Unconfigured Nix store executable infers /nix/store and only tools inside that store.
    let nix = resolve(BuildConfig::default(), |_| None, Some(nix_exe), tools);
    assert_eq!(nix.root, "/nix/store");
    assert_eq!(nix.prlimit, "/nix/store/111-util-linux/bin/prlimit");
    let nix_dirs: Vec<_> = nix.tool_directories().collect();
    assert_eq!(
        nix_dirs,
        [
            Path::new("/nix/store/222-ffmpeg/bin"),
            Path::new("/nix/store/333-imagemagick/bin"),
        ]
    );
    assert!(nix_dirs.iter().all(|dir| dir.starts_with(&nix.root)));
    assert!(Path::new(&nix.prlimit).starts_with(&nix.root));

    // Unconfigured Guix store executable infers /gnu/store and ignores /nix/store tools.
    let gnu_tools = |name: &str| match name {
        "prlimit" => Some(PathBuf::from("/gnu/store/111-util-linux/bin/prlimit")),
        "ffmpeg" => Some(PathBuf::from("/nix/store/222-ffmpeg/bin/ffmpeg")),
        "dcraw" => Some(PathBuf::from("/gnu/store/444-dcraw/bin/dcraw")),
        _ => None,
    };
    let gnu = resolve(BuildConfig::default(), |_| None, Some(gnu_exe), gnu_tools);
    assert_eq!(gnu.root, "/gnu/store");
    assert_eq!(gnu.prlimit, "/gnu/store/111-util-linux/bin/prlimit");
    assert_eq!(
        gnu.tool_directories().collect::<Vec<_>>(),
        [Path::new("/gnu/store/444-dcraw/bin")]
    );

    // Lookalike prefixes, FHS binaries, and unavailable executable retain /usr defaults.
    for exe in [
        None,
        Some(Path::new("/usr/bin/strata")),
        Some(Path::new("/nix/store-extra/abc-strata/bin/strata")),
        Some(Path::new("/nix/store2/abc-strata/bin/strata")),
        Some(Path::new("/gnu/storefront/xyz-strata/bin/strata")),
        Some(Path::new("/nix/store")),
        Some(Path::new("/nix/store/../usr/bin/strata")),
    ] {
        let rt = resolve(BuildConfig::default(), |_| None, exe, tools);
        assert_eq!(rt.root, "/usr", "{exe:?}");
        assert_eq!(rt.path, "/usr/bin", "{exe:?}");
        assert_eq!(rt.prlimit, "/usr/bin/prlimit", "{exe:?}");
    }

    // Explicit build-time root takes precedence over executable inference.
    let built = resolve(
        BuildConfig {
            root: Some("/usr"),
            path: Some("/usr/local/bin"),
            prlimit: Some("/usr/local/bin/prlimit"),
            gdk_pixbuf_module_file: None,
        },
        |_| None,
        Some(nix_exe),
        tools,
    );
    assert_eq!(built.root, "/usr");
    assert_eq!(built.path, "/usr/local/bin");
    assert_eq!(built.prlimit, "/usr/local/bin/prlimit");

    // Explicit launch-time overrides take precedence over inferred store paths.
    let lookup_map = |vars: &[(&str, &str)]| {
        let map: HashMap<_, _> = vars.iter().map(|(k, v)| (*k, OsString::from(v))).collect();
        move |n: &str| map.get(n).cloned()
    };
    let custom_path = resolve(
        BuildConfig::default(),
        lookup_map(&[(PATH_VARIABLE, "/nix/store/custom/bin")]),
        Some(nix_exe),
        tools,
    );
    assert_eq!(custom_path.root, "/nix/store");
    assert_eq!(custom_path.path, "/nix/store/custom/bin");
    assert_eq!(custom_path.prlimit, "/nix/store/111-util-linux/bin/prlimit");

    let custom_prlimit = resolve(
        BuildConfig::default(),
        lookup_map(&[(PRLIMIT_VARIABLE, "/nix/store/custom/bin/prlimit")]),
        Some(nix_exe),
        tools,
    );
    assert_eq!(custom_prlimit.root, "/nix/store");
    assert_eq!(
        custom_prlimit.path,
        "/nix/store/222-ffmpeg/bin:/nix/store/333-imagemagick/bin"
    );
    assert_eq!(custom_prlimit.prlimit, "/nix/store/custom/bin/prlimit");

    let custom_root = resolve(
        BuildConfig::default(),
        lookup_map(&[(ROOT_VARIABLE, "/usr")]),
        Some(nix_exe),
        tools,
    );
    assert_eq!(custom_root.root, "/usr");
    assert_eq!(custom_root.path, "/usr/bin");
    assert_eq!(custom_root.prlimit, "/usr/bin/prlimit");
}
