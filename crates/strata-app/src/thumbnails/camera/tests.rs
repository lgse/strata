// SPDX-License-Identifier: MIT

use std::io::Cursor;

use strata_preview::sandbox::Cancellation;
use strata_test_support::PrivateContext;

use super::{download_icon, fetch, fetch_icon_bytes, read_icon, render_bytes};

fn sample_png() -> Vec<u8> {
    let mut png = Vec::new();
    image::RgbaImage::from_pixel(32, 24, image::Rgba([20, 120, 220, 255]))
        .write_to(&mut Cursor::new(&mut png), image::ImageFormat::Png)
        .expect("png");
    png
}

#[test]
fn camera_icon_size_limit_cancellation_and_missing_fallback() {
    let ctx = PrivateContext::new();
    ctx.with_thread_default(|| {
        let within = gio::MemoryInputStream::from_bytes(&glib::Bytes::from_owned(vec![0xab; 16]));
        assert_eq!(
            ctx.block_on(read_icon(&within, 16)).expect("exact").len(),
            16
        );
        let over = gio::MemoryInputStream::from_bytes(&glib::Bytes::from_owned(vec![0xab; 17]));
        assert!(
            ctx.block_on(read_icon(&over, 16))
                .unwrap_err()
                .contains("size limit")
        );

        let cancel = Cancellation::default();
        cancel.cancel();
        let uri = "gphoto2://camera/DCIM/IMG_0001.JPG";
        assert!(
            ctx.block_on(fetch(uri, &cancel))
                .unwrap_err()
                .contains("cancelled")
        );
        assert!(
            ctx.block_on(fetch_icon_bytes(&gio::File::for_uri(uri), &cancel))
                .unwrap_err()
                .contains("cancelled")
        );
        assert!(
            render_bytes(&sample_png(), &cancel)
                .unwrap_err()
                .contains("cancelled")
        );

        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("photo.png");
        std::fs::write(&path, sample_png()).expect("png");
        assert!(
            ctx.block_on(download_icon(&gio::File::for_path(&path)))
                .unwrap_err()
                .contains("did not provide a thumbnail")
        );
    })
    .expect("thread default context");
}
