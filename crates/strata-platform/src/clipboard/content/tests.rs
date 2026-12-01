// SPDX-License-Identifier: MIT

use super::{Content, TEXT_TYPES};
use crate::clipboard::Data;

#[test]
fn text_mime_selection_latin1_round_trip_and_first_writer_wins() {
    let latin1 = Content::new().text("café");
    assert_eq!(latin1.mimes().collect::<Vec<_>>(), TEXT_TYPES);
    let (spec, _) = latin1.into_parts();
    let s = spec.writer("STRING").and_then(|w| w.get()).expect("STRING");
    let u = spec
        .writer("UTF8_STRING")
        .and_then(|w| w.get())
        .expect("UTF8");
    assert_eq!(&*s, [b'c', b'a', b'f', 0xe9]);
    assert_eq!(&*u, "café".as_bytes());
    for (mime, bytes) in [("STRING", &*s), ("UTF8_STRING", &*u)] {
        let d = Data {
            mime: mime.into(),
            bytes: bytes.to_vec(),
        };
        assert_eq!(d.text().as_deref(), Some("café"), "{mime}");
    }

    assert_eq!(
        Content::new().text("✓ done").mimes().collect::<Vec<_>>(),
        ["text/plain;charset=utf-8", "UTF8_STRING", "text/plain"]
    );

    let (spec, _) = Content::new()
        .with("text/x-a", "first")
        .with("text/x-a", "second")
        .into_parts();
    assert_eq!(spec.mimes().count(), 1);
    assert_eq!(
        &*spec.writer("text/x-a").and_then(|w| w.get()).unwrap(),
        b"first"
    );

    let img = Data {
        mime: "image/png".into(),
        bytes: b"abc".to_vec(),
    };
    assert_eq!(img.text(), None);
}
