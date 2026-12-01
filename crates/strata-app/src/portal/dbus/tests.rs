// SPDX-License-Identifier: MIT

use std::{
    ffi::{OsStr, OsString},
    future::Future,
};

use glib::{Variant, VariantDict, VariantTy, variant::ObjectPath};
use strata_test_support::PrivateContext;

use super::*;
use crate::portal::default_save_folder;

const HANDLE: &str = "/org/freedesktop/portal/desktop/request/1_42/t1";

fn run_async<T>(f: impl Future<Output = T>) -> T {
    let ctx = PrivateContext::new();
    ctx.with_thread_default(|| ctx.block_on(f)).unwrap()
}

fn handle(path: &str) -> Variant {
    ObjectPath::try_from(path).unwrap().to_variant()
}
fn call(h: Variant, parent: &str, title: Variant, opts: Variant) -> Variant {
    Variant::tuple_from_iter([
        h,
        "org.example.App".to_variant(),
        parent.to_variant(),
        title,
        opts,
    ])
}
fn opts(entries: &[(&str, Variant)]) -> Variant {
    let d = VariantDict::new(None);
    for (k, v) in entries {
        d.insert_value(k, v);
    }
    d.end()
}
fn bytes(raw: &[u8]) -> Variant {
    let mut t = raw.to_vec();
    t.push(0);
    Variant::array_from_fixed_array(&t)
}
fn params(o: Variant) -> CallParams {
    unpack_call(&call(handle(HANDLE), "", "".to_variant(), o)).unwrap()
}
fn is_invalid<T>(r: &Result<T, PortalError>) -> bool {
    matches!(r, Err(PortalError::InvalidArgument(_)))
}

#[test]
fn unpack_call_open_and_save_requests_and_malformed_variants() {
    let p = unpack_call(&call(
        handle(HANDLE),
        "wayland:abc",
        "Pick".to_variant(),
        opts(&[]),
    ))
    .unwrap();
    assert_eq!(
        (
            p.token.as_str(),
            p.app_id.as_str(),
            p.parent.as_deref(),
            p.title.as_str()
        ),
        (HANDLE, "org.example.App", Some("wayland:abc"), "Pick")
    );
    let four = Variant::tuple_from_iter([
        handle(HANDLE),
        "app".to_variant(),
        "".to_variant(),
        "Pick".to_variant(),
    ]);
    for v in [
        four,
        call(HANDLE.to_variant(), "", "Pick".to_variant(), opts(&[])),
        call(
            handle("/org/freedesktop/portal/desktop"),
            "",
            "Pick".to_variant(),
            opts(&[]),
        ),
        call(handle(HANDLE), "", 7u32.to_variant(), opts(&[])),
    ] {
        assert!(is_invalid(&unpack_call(&v)));
    }

    let def = run_async(build_open_request(params(opts(&[])))).unwrap();
    assert!(
        def.title == "Open Files"
            && def.accept_label == "Open"
            && def.modal
            && def.initial_directory == default_save_folder()
    );

    let folder = tempfile::tempdir().unwrap();
    let raw_filters: Vec<RawFilter> = vec![
        (
            "Images".into(),
            vec![(0, "*.png".into()), (1, "image/jpeg".into())],
        ),
        ("Text".into(), vec![(0, "*.txt".into())]),
    ];
    let raw_choices: Vec<RawChoice> = vec![
        (
            "readonly".into(),
            "Read only".into(),
            Vec::new(),
            "true".into(),
        ),
        (
            "encoding".into(),
            "Encoding".into(),
            vec![("utf8".into(), "UTF-8".into())],
            "utf8".into(),
        ),
    ];
    let req = run_async(build_open_request(params(opts(&[
        ("accept_label", "Attach".to_variant()),
        ("modal", false.to_variant()),
        ("multiple", true.to_variant()),
        ("directory", true.to_variant()),
        ("current_filter", raw_filters[1].to_variant()),
        ("filters", raw_filters.to_variant()),
        ("choices", raw_choices.to_variant()),
        (
            "current_folder",
            bytes(folder.path().as_os_str().as_bytes()),
        ),
    ]))))
    .unwrap();
    assert!(req.accept_label == "Attach" && !req.modal && req.initial_directory == folder.path());
    assert_eq!(
        req.kind,
        ChooserKind::Open {
            directory: true,
            multiple: true
        }
    );
    assert!(
        req.filters.len() == 2
            && req.current_filter.as_ref() == Some(&req.filters[1])
            && req.choices.len() == 2
    );

    for (k, v) in [
        ("modal", "yes".to_variant()),
        (
            "filters",
            vec![("Odd".to_owned(), vec![(2u32, "x".to_owned())])].to_variant(),
        ),
        (
            "filters",
            vec![("Bad".to_owned(), vec![(0u32, "*a*b*c*".to_owned())])].to_variant(),
        ),
        ("current_filter", Vec::<RawFilter>::new().to_variant()),
        ("choices", "x".to_variant()),
        ("current_folder", "/tmp".to_variant()),
        ("current_folder", bytes(b"/tmp\0/x")),
        ("current_folder", bytes(&[b'a'; MAX_STRING_BYTES + 1])),
    ] {
        assert!(
            is_invalid(&run_async(build_open_request(params(opts(&[(k, v)]))))),
            "{k}"
        );
    }

    let raw = [b'/', b't', b'm', b'p', b'/', b'n', 0xff];
    assert_eq!(
        decode_c_bytes(&bytes(&raw), "p"),
        Ok(OsStr::from_bytes(&raw).to_os_string())
    );
    assert_eq!(
        decode_c_bytes(&Variant::array_from_fixed_array(b"plain"), "p"),
        Ok(OsString::from("plain"))
    );
    let d = VariantDict::new(Some(&opts(&[
        ("t", bytes(b"")),
        ("e", Variant::array_from_fixed_array(&[] as &[u8])),
    ])));
    for k in ["t", "e", "absent"] {
        assert_eq!(lookup_bytestring_path(&d, k), Ok(None));
    }

    let names = |list: &[&[u8]]| {
        Variant::array_from_iter_with_type(VariantTy::BYTE_STRING, list.iter().map(|r| bytes(r)))
    };
    let sf = run_async(build_save_files_request(params(opts(&[(
        "files",
        names(&[b"b.txt", b"a\xff"]),
    )]))))
    .unwrap();
    assert_eq!(
        sf.kind,
        ChooserKind::SaveFiles {
            names: vec![
                OsString::from("b.txt"),
                OsStr::from_bytes(b"a\xff").to_os_string()
            ]
        }
    );
    for v in [
        names(&[]),
        names(&[b"../escape"]),
        "a.txt".to_variant(),
        names(&[b"a\0b"]),
    ] {
        assert!(is_invalid(&run_async(build_save_files_request(params(
            opts(&[("files", v)])
        )))));
    }

    let s1 = run_async(build_save_file_request(params(opts(&[
        ("current_name", "report.txt".to_variant()),
        (
            "current_folder",
            bytes(folder.path().as_os_str().as_bytes()),
        ),
    ]))))
    .unwrap();
    assert!(
        s1.title == "Save File"
            && s1.accept_label == "Save"
            && s1.initial_directory == folder.path()
    );
    assert_eq!(
        s1.kind,
        ChooserKind::SaveFile {
            current_name: Some(OsString::from("report.txt"))
        }
    );
    assert!(is_invalid(&run_async(build_save_file_request(params(
        opts(&[("current_name", "x".repeat(256).to_variant())])
    )))));
}

#[test]
fn replies_encode_response_codes_and_optional_results() {
    let (code, res) = cancelled_reply().get::<(u32, VariantDict)>().unwrap();
    assert_eq!((code, res.end().n_children()), (1, 0));

    let (code, res) = ok_reply(SelectedResult {
        uris: vec!["file:///tmp/a".into()],
        ..SelectedResult::default()
    })
    .get::<(u32, VariantDict)>()
    .unwrap();
    assert_eq!(
        (code, res.lookup::<Vec<String>>("uris").unwrap()),
        (0, Some(vec!["file:///tmp/a".into()]))
    );
    assert!(
        ["choices", "current_filter", "writable"]
            .iter()
            .all(|k| !res.contains(k))
    );

    let f = PortalFileFilter {
        label: "Text".into(),
        rules: vec![
            FilterRule::Pattern("*.txt".into()),
            FilterRule::MimeType("text/plain".into()),
        ],
    };
    let (_, res) = ok_reply(SelectedResult {
        uris: vec!["file:///tmp/a".into()],
        choices: vec![("encoding".into(), "utf8".into())],
        current_filter: Some(f.clone()),
        writable: Some(false),
    })
    .get::<(u32, VariantDict)>()
    .unwrap();
    assert_eq!(
        res.lookup::<Vec<(String, String)>>("choices").unwrap(),
        Some(vec![("encoding".into(), "utf8".into())])
    );
    assert_eq!(
        parse_raw_filter(res.lookup::<RawFilter>("current_filter").unwrap().unwrap()),
        Ok(f)
    );
    assert_eq!(res.lookup::<bool>("writable").unwrap(), Some(false));
}
