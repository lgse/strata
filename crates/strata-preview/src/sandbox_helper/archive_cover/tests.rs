// SPDX-License-Identifier: MIT

use super::*;
use std::io::Write;

fn png(w: u32, h: u32) -> Vec<u8> {
    let mut pm = resvg::tiny_skia::Pixmap::new(w, h).expect("pm");
    pm.fill(resvg::tiny_skia::Color::from_rgba8(200, 30, 40, 255));
    pm.encode_png().expect("png")
}

fn pkg(p: &Path, members: &[(&str, &[u8])]) {
    let mut z = zip::ZipWriter::new(fs::File::create(p).expect("zip"));
    for (n, b) in members {
        z.start_file(*n, zip::write::SimpleFileOptions::default())
            .expect("m");
        z.write_all(b).expect("b");
    }
    z.finish().expect("f");
}

#[cfg(not(feature = "rar"))]
#[test]
fn rar_disabled_comic_cover_reports_unsupported_build() {
    let dir = tempfile::tempdir().expect("dir");
    let p = dir.path().join("comic.cbr");
    fs::write(&p, b"not a RAR").expect("w");
    assert_eq!(
        thumbnail(&p, CoverFormat::Cbr).expect_err("d"),
        "RAR support is disabled in this build."
    );
}

#[test]
fn comic_and_epub_covers_resolve_order_scale_and_reject_unsafe_inputs() {
    let dir = tempfile::tempdir().expect("dir");
    let cbz = dir.path().join("comic.cbz");
    let img = png(32, 48);
    pkg(&cbz, &[("page10.png", b"bad"), ("page2.png", &img)]);
    assert_eq!(
        crate::sandbox::png_dimensions(&thumbnail(&cbz, CoverFormat::Cbz).expect("c")),
        Some((32, 48))
    );

    let big = vec![0; MAX_IMAGE_BYTES as usize + 1];
    let mut bomb = img.clone();
    bomb[16..20].copy_from_slice(&u32::MAX.to_be_bytes());
    bomb[20..24].copy_from_slice(&u32::MAX.to_be_bytes());
    for m in [
        &[("page2.png", img.as_slice()), ("page1.png", b"bad")][..],
        &[("page1.png", big.as_slice()), ("page2.png", &img)],
        &[("page1.png", bomb.as_slice())],
    ] {
        pkg(&cbz, m);
        assert!(thumbnail(&cbz, CoverFormat::Cbz).is_err());
    }

    pkg(&cbz, &[("page1.png", &png(512, 768))]);
    assert_eq!(
        crate::sandbox::png_dimensions(&thumbnail(&cbz, CoverFormat::Cbz).expect("t")),
        Some((171, 256))
    );
    assert_eq!(
        crate::sandbox::png_dimensions(&render(&cbz, CoverFormat::Cbz, 800).expect("p")),
        Some((512, 768))
    );

    let epub = dir.path().join("book.epub");
    let ct =
        br#"<container><rootfiles><rootfile full-path="OPS/book.opf"/></rootfiles></container>"#;
    for (pkg_doc, cov) in [
        (br#"<package><metadata><meta name="cover" content="a"/></metadata><manifest><item id="a" href="../Images/c.png" media-type="image/png"/></manifest></package>"#.as_slice(), "Images/c.png"),
        (br#"<package><manifest><item id="a" href="c.png" media-type="image/png" properties="nav cover-image"/></manifest></package>"#.as_slice(), "OPS/c.png"),
        (br#"<package><metadata><meta name="cover" content="a"/></metadata><manifest><item id="a" href="OPS/images/c.png" media-type="image/png"/></manifest></package>"#.as_slice(), "OPS/images/c.png"),
        (br#"<package><manifest><item id="a" href="cover%20art.png" media-type="image/png" properties="cover-image"/></manifest></package>"#.as_slice(), "OPS/cover art.png"),
    ] {
        pkg(&epub, &[("META-INF/container.xml", ct), ("OPS/book.opf", pkg_doc), (cov, &img)]);
        assert_eq!(crate::sandbox::png_dimensions(&thumbnail(&epub, CoverFormat::Epub).expect("e")), Some((32, 48)));
    }
    for bad in [
        br#"<package><manifest><item id="a" href="c.png" media-type="image/png"/></manifest></package>"#.as_slice(),
        br#"<package><manifest><item id="a" href="../../c.png" media-type="image/png" properties="cover-image"/></manifest></package>"#.as_slice(),
    ] {
        pkg(&epub, &[("META-INF/container.xml", ct), ("OPS/book.opf", bad), ("OPS/c.png", &img)]);
        assert!(thumbnail(&epub, CoverFormat::Epub).is_err());
    }
}
