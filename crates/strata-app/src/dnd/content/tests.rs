// SPDX-License-Identifier: MIT

use std::{borrow::Cow, collections::HashMap, io::Cursor};

use image::ImageFormat;
use rune::Mods;
use strata_components::contract::dnd::{
    DragPayload, DropActions, DropData, DropItem, DropOffer, DropZone, Dropped, URI_LIST,
};
use strata_core::i18n::tr;
use strata_fs::services::{DroppedFile, WebLink};
use strata_platform::transfer::ReadError;

use super::{CONTENT_TYPES, Content, Got, Reads, lists_the_policy, next_read, offered, read};

const URL: &str = "https://example.com/page";
const NAMED: &str = "application/octet-stream;name=\"photo \\\"one\\\".png\"";
const UNREAD: &[u8] = b"\0unread";
const DATA_U: &[u8] = b"data:image/png;base64,iVBORw0KGgo=\r\n";
const CRED_U: &[u8] = b"https://user:pass@example.com/pic.png\r\n";

fn dropped(items: &[(&str, &[u8])]) -> Dropped {
    let mimes: Vec<Cow<'static, str>> = items.iter().map(|(m, _)| (*m).to_owned().into()).collect();
    let data = items
        .iter()
        .filter(|(_, b)| *b != UNREAD)
        .map(|(m, b)| DropItem::new(*m, b.to_vec()))
        .collect();
    Dropped::new(
        DropOffer::new(mimes, DropActions::COPY),
        DropData::new(data),
        Mods::default(),
    )
}

fn enc(fmt: ImageFormat) -> Vec<u8> {
    let mut b = Cursor::new(Vec::new());
    image::RgbImage::from_pixel(2, 2, image::Rgb([200, 40, 10]))
        .write_to(&mut b, fmt)
        .expect("enc");
    b.into_inner()
}

fn txt(s: &str) -> Option<Content> {
    Some(Content::Save(vec![DroppedFile::text(
        &tr("dropped_text.name"),
        s.into(),
    )]))
}

fn lnk(s: &str) -> Option<Content> {
    Some(Content::Save(vec![DroppedFile::link(
        &WebLink::parse(s).expect("url"),
    )]))
}

#[test]
fn foreign_drop_classification_decoding_charsets_and_read_order() {
    let png = enc(ImageFormat::Png);
    let uris = format!("{URL}\r\n");
    let ub = uris.as_bytes();
    let mixed = format!("{URL}\r\nfile:///tmp/a.txt\r\n");
    let p_png = || {
        Some(Content::Save(vec![DroppedFile::png(
            &tr("pasted_image.name"),
            png.clone(),
        )]))
    };
    let bad = || Some(Content::Unreadable(tr("Unsupported image format")));
    let n_img = |n: &str| {
        Some(Content::Save(vec![
            DroppedFile::image(Some(n), "u", png.clone()).expect("img"),
        ]))
    };

    for (w, items, exp) in [
        (
            "text",
            &[("text/plain;charset=utf-8", &b"Selected words"[..])][..],
            txt("Selected words"),
        ),
        ("text url", &[("text/plain", URL.as_bytes())], lnk(URL)),
        ("empty", &[("text/plain", b"")], Some(Content::Refused)),
        (
            "web url",
            &[(URI_LIST, ub), ("text/plain", b"ignored")],
            lnk(URL),
        ),
        (
            "mixed",
            &[(URI_LIST, mixed.as_bytes()), ("image/png", &png)],
            Some(Content::Refused),
        ),
        ("local", &[(URI_LIST, b"file:///tmp/a.txt\r\n")], None),
        (
            "named",
            &[(NAMED, &png), (URI_LIST, ub)],
            n_img("photo \"one\".png"),
        ),
        ("bad->link", &[(NAMED, b"bad"), (URI_LIST, ub)], lnk(URL)),
        (
            "bad+cred",
            &[
                (URI_LIST, CRED_U),
                ("image/png", b"bad"),
                ("text/plain", CRED_U),
            ],
            bad(),
        ),
        (
            "png+data",
            &[(URI_LIST, DATA_U), ("image/png", &png)],
            p_png(),
        ),
        (
            "svg+png+txt",
            &[
                ("image/svg+xml", UNREAD),
                ("image/png", &png),
                ("text/plain;charset=utf-8", b"c"),
            ],
            p_png(),
        ),
    ] {
        assert_eq!(read(&dropped(items)), exp, "{w}");
    }

    let jpeg = enc(ImageFormat::Jpeg);
    assert_eq!(
        read(&dropped(&[("image/jpeg", &jpeg)])),
        Some(Content::Save(vec![DroppedFile::png(
            &tr("pasted_image.name"),
            super::decode::png_of(&jpeg).expect("png")
        )]))
    );

    let mut local = dropped(&[("text/plain", b"private")]);
    local.data = local.data.local(DragPayload::new(Vec::new(), Vec::new()));
    assert_eq!(read(&local), None);
    let mk_o = |m: &[&'static str]| {
        DropOffer::new(
            m.iter().map(|&s| Cow::Borrowed(s)).collect::<Vec<_>>(),
            DropActions::COPY,
        )
    };
    assert!(
        !offered(&mk_o(&["text/plain"]).local(true))
            && offered(&mk_o(&["image/webp"]))
            && !offered(&mk_o(&[URI_LIST, "text/plain"]))
    );
    let z = || DropZone::<()>::new(|_, _, _| {});
    assert!(lists_the_policy(&z().takes_content(CONTENT_TYPES)) && !lists_the_policy(&z()));

    let big = "application/octet-stream;name=\"big.png\"";
    let too_large = Some(Content::Unreadable(tr("The dropped content is too large")));
    for (items, exp) in [
        (&[(big, &b""[..])][..], too_large),
        (&[(big, &b""[..]), (URI_LIST, ub)], lnk(URL)),
    ] {
        let mut d = dropped(items);
        d.data.items.retain(|i| i.mime != big);
        d.data = d.data.failed(vec![(
            big.into(),
            crate::dnd::adapter::failure_of_p1(&ReadError::TooLarge),
        )]);
        assert_eq!(read(&d), exp);
    }

    let u16le: Vec<u8> = "café".encode_utf16().flat_map(u16::to_le_bytes).collect();
    for (mime, bytes, exp) in [
        (
            "text/plain;charset=ISO-8859-1",
            &b"caf\xe9"[..],
            txt("café"),
        ),
        ("text/plain;charset=UTF-16LE", &u16le, txt("café")),
        (
            "text/plain;charset=utf-8",
            &b"caf\xe9"[..],
            Some(Content::Refused),
        ),
    ] {
        assert_eq!(read(&dropped(&[(mime, bytes)])), exp, "{mime}");
    }
    assert_eq!(
        read(&dropped(&[
            ("text/plain;charset=x-none", b"w"),
            ("text/plain;charset=utf-8", "café".as_bytes())
        ])),
        txt("café")
    );

    struct R {
        off: Vec<&'static str>,
        got: HashMap<String, Vec<u8>>,
    }
    impl Reads for R {
        fn offered(&self) -> Vec<&str> {
            self.off.clone()
        }
        fn got(&self, m: &str) -> Got<'_> {
            self.got.get(m).map_or(Got::Unread, |b| Got::Bytes(b))
        }
        fn local(&self) -> bool {
            false
        }
    }
    let jpeg = enc(ImageFormat::Jpeg);
    let photo = "application/octet-stream;name=\"photo.jpg\"";
    let t = "text/plain;charset=utf-8";
    let br = [URI_LIST, photo, "image/png", t];
    let fl = [URI_LIST, "image/png", t];
    for (mimes, ans, want) in [
        (
            &br[..],
            &[(URI_LIST, ub), (photo, &jpeg)][..],
            &[URI_LIST, photo][..],
        ),
        (
            &br,
            &[(URI_LIST, ub), (photo, b"no"), ("image/png", &png)],
            &[URI_LIST, photo, "image/png"],
        ),
        (&fl, &[(URI_LIST, b"file:///tmp/a.png\r\n")], &[URI_LIST]),
        (
            &fl,
            &[(URI_LIST, DATA_U), ("image/png", &png)],
            &[URI_LIST, "image/png"],
        ),
    ] {
        let map: HashMap<&str, &[u8]> = ans.iter().copied().collect();
        let mut st = R {
            off: mimes.to_vec(),
            got: HashMap::new(),
        };
        let mut ord = Vec::new();
        while let Some(m) = next_read(&st) {
            assert!(ord.len() < mimes.len());
            st.got.insert(
                m.clone(),
                map.get(m.as_str()).copied().unwrap_or_default().to_vec(),
            );
            ord.push(m);
        }
        assert_eq!(ord, want);
    }
}
