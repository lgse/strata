// SPDX-License-Identifier: MIT

use super::*;
use crate::test_support::PrivateContext;

#[derive(Debug, PartialEq)]
enum Resolved<'a> {
    Text(&'a str),
    Image,
    Media,
    Pdf,
    Unsupported,
}

const BINARY_DATA: &[u8] = &[0, 159, 146, 150, 0, 255, 0, 1];
const PNG_HEADER: &[u8] = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR\0\0\0\x01\0\0\0\x01";
const STATIC_WEBP: &[u8] = b"RIFF\x16\0\0\0WEBPVP8X\x0a\0\0\0\x10\0\0\0\x01\0\0\x01\0\0";
const ANIMATED_WEBP: &[u8] = b"RIFF\x16\0\0\0WEBPVP8X\x0a\0\0\0\x12\0\0\0\x01\0\0\x01\0\0";

#[test]
fn preview_families_follow_content_magic_and_respect_operation_fences() {
    with_default_main_context(|provider, ctx| {
        let dir = tempfile::tempdir().expect("dir");
        let activity = crate::services::file_activity::begin(
            crate::services::file_activity::OperationScope::default(),
        );

        // Uncertain/subclassed names resolve without sandbox; operation fences block reads.
        for (name, bytes, fenced, ok) in [
            (
                "some notes",
                b"hello\n".as_slice(),
                false,
                Ok(Resolved::Text("hello\n")),
            ),
            ("some data", BINARY_DATA, false, Ok(Resolved::Unsupported)),
            (
                "fenced data",
                BINARY_DATA,
                true,
                Err(crate::services::file_activity::HELD_FOR_OPERATION),
            ),
        ] {
            let p = dir.path().join(name);
            fs::write(&p, bytes).expect("w");
            let _f = fenced.then(|| activity.fence([p.clone()]));
            let ev = load_until_first_event(
                provider,
                ctx,
                preview_request(crate::model::Location::local(&p), name),
                move |_, _, _, _, _| panic!("{name} hit sandbox"),
            );
            let got = match ev.as_slice() {
                [
                    PreviewEvent::Ready(Preview {
                        content: PreviewContent::Text { content, .. },
                        ..
                    }),
                ] => Ok(Resolved::Text(content)),
                [
                    PreviewEvent::Ready(Preview {
                        content: PreviewContent::Unsupported,
                        ..
                    }),
                ] => Ok(Resolved::Unsupported),
                [PreviewEvent::Failed { message, .. }] => Err(message.as_str()),
                other => panic!("{other:?}"),
            };
            assert_eq!(got, ok, "{name}");
        }

        // A program shows its icon; without one, its details stand beside the plain message.
        let held = crate::services::file_activity::HELD_FOR_OPERATION;
        for (name, icon, expected) in [
            ("Setup.EXE", Ok(()), Ok(Resolved::Image)),
            ("bare.exe", Err("no icon"), Ok(Resolved::Unsupported)),
            ("moving.exe", Err(held), Err(held)),
        ] {
            let p = dir.path().join(name);
            fs::write(&p, [b"MZ".as_slice(), BINARY_DATA].concat()).expect("w");
            let ev = load_until_first_event(
                provider,
                ctx,
                preview_request(crate::model::Location::local(&p), name),
                move |_, op, _, _, _| {
                    assert!(matches!(op, ParseOperation::ThumbnailExecutable));
                    icon.map(|()| parse_output(vec![], 0, 0))
                        .map_err(str::to_owned)
                },
            );
            let got = match ev.as_slice() {
                [PreviewEvent::Ready(preview)] => match preview.content {
                    PreviewContent::Rasterized { .. } => Ok(Resolved::Image),
                    PreviewContent::Unsupported => Ok(Resolved::Unsupported),
                    ref other => panic!("{name}: {other:?}"),
                },
                [PreviewEvent::Failed { message, .. }] => Err(message.as_str()),
                other => panic!("{name}: {other:?}"),
            };
            assert_eq!(got, expected, "{name}");
        }

        // Magic bytes win over misleading extensions across text, image, RAW, media, PDF, UTF-16, and WebP.
        for (name, bytes, expected) in [
            (
                "notes.png",
                b"just notes\n".as_slice(),
                Resolved::Text("just notes\n"),
            ),
            (
                "stream.h264",
                b"\x00\x00\x00\x01\x67\x64\x00\x0c\xac\xd9\x41\x41",
                Resolved::Media,
            ),
            (
                "app.ts",
                b"const x = 1;\n",
                Resolved::Text("const x = 1;\n"),
            ),
            (
                "backup.zip",
                b"not archive\n",
                Resolved::Text("not archive\n"),
            ),
            ("README.md", PNG_HEADER, Resolved::Image),
            (
                "paper.txt",
                b"%PDF-1.4\n1 0 obj\n<< /Type /Catalog >>\nendobj\n",
                Resolved::Pdf,
            ),
            (
                "icon.svg",
                b"<svg xmlns=\"http://www.w3.org/2000/svg\"/>",
                Resolved::Image,
            ),
            ("data.json", BINARY_DATA, Resolved::Unsupported),
            (
                "wide.txt",
                b"\xff\xfeh\x00i\x00\n\x00",
                Resolved::Text("hi\n"),
            ),
            (
                "DSCF0001.RAF",
                b"FUJIFILMCCD-RAW 0201FF383501\0",
                Resolved::Image,
            ),
            ("still.webp", STATIC_WEBP, Resolved::Image),
            ("loop.png", ANIMATED_WEBP, Resolved::Media),
        ] {
            let p = dir.path().join(name);
            fs::write(&p, bytes).expect("w");
            let req = PreviewRequest {
                render_document: true,
                ..preview_request(crate::model::Location::local(&p), name)
            };
            let ev = load_until_first_event(provider, ctx, req, move |_, op, _, _, _| {
                assert!(if name.ends_with(".RAF") {
                    matches!(op, ParseOperation::PreviewRaw)
                } else {
                    matches!(
                        op,
                        ParseOperation::PreviewImage | ParseOperation::PreviewPdf(_)
                    )
                });
                Ok(parse_output(vec![], 0, 0))
            });
            let [PreviewEvent::Ready(preview)] = ev.as_slice() else {
                panic!("{name}: {ev:?}")
            };
            let got = match &preview.content {
                PreviewContent::Text { content, .. } => Resolved::Text(content),
                PreviewContent::Rasterized { .. } => Resolved::Image,
                PreviewContent::SandboxedMedia { .. } => Resolved::Media,
                PreviewContent::Pdf { .. } => Resolved::Pdf,
                PreviewContent::Unsupported => Resolved::Unsupported,
                other => panic!("{other:?}"),
            };
            assert_eq!(got, expected, "{name}");
        }
    });

    // Direct text reads respect operation fences.
    let dir = tempfile::tempdir().expect("dir");
    let p = dir.path().join("notes.txt");
    fs::write(&p, "notes").expect("w");
    let file = gio::File::for_path(&p);
    let read = || PrivateContext::new().block_on(read_text(&file, Some(&p), 64));
    let activity = crate::services::file_activity::begin(
        crate::services::file_activity::OperationScope::default(),
    );
    let fence = activity.fence([dir.path().to_owned()]);
    assert_eq!(
        read().expect_err("fenced").message(),
        crate::services::file_activity::HELD_FOR_OPERATION
    );
    drop(fence);
    assert_eq!(read().expect("ok").0, "notes");
}
