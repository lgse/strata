// SPDX-License-Identifier: MIT

use std::io::Cursor;

use strata_preview::sandbox::Cancellation;

use super::{decode_in_sandbox, download_icon, fetch_icon_bytes, read_icon, render};

fn sample_png() -> Vec<u8> {
    let mut png = Vec::new();
    let image = image::RgbaImage::from_pixel(32, 24, image::Rgba([20, 120, 220, 255]));
    image
        .write_to(&mut Cursor::new(&mut png), image::ImageFormat::Png)
        .expect("encode png");
    png
}

#[test]
fn read_icon_enforces_the_byte_limit() {
    let context = glib::MainContext::new();
    context
        .with_thread_default(|| {
            let within =
                gio::MemoryInputStream::from_bytes(&glib::Bytes::from_owned(vec![0xab; 16]));
            let bytes = context
                .block_on(read_icon(&within, 16))
                .expect("exact limit accepted");
            assert_eq!(bytes.len(), 16);

            let oversized =
                gio::MemoryInputStream::from_bytes(&glib::Bytes::from_owned(vec![0xab; 17]));
            let error = context
                .block_on(read_icon(&oversized, 16))
                .expect_err("oversized icon rejected");
            assert!(error.contains("size limit"), "unexpected error: {error}");
        })
        .expect("thread default context");
}

#[test]
fn cancelled_camera_thumbnail_stops_before_touching_gio_or_sandbox() {
    let context = glib::MainContext::new();
    context
        .with_thread_default(|| {
            let cancellation = Cancellation::default();
            cancellation.cancel();

            let error = context
                .block_on(render("gphoto2://camera/DCIM/IMG_0001.JPG", &cancellation))
                .expect_err("cancelled render");
            assert!(error.contains("cancelled"), "unexpected error: {error}");

            let missing = gio::File::for_uri("gphoto2://camera/DCIM/IMG_0001.JPG");
            let error = context
                .block_on(fetch_icon_bytes(&missing, &cancellation))
                .expect_err("cancelled fetch");
            assert!(error.contains("cancelled"), "unexpected error: {error}");

            let error = context
                .block_on(decode_in_sandbox(sample_png(), cancellation))
                .expect_err("cancelled sandbox decode");
            assert!(error.contains("cancelled"), "unexpected error: {error}");
        })
        .expect("thread default context");
}

#[test]
fn missing_preview_icon_falls_back_cleanly() {
    let context = glib::MainContext::new();
    context
        .with_thread_default(|| {
            let directory = tempfile::tempdir().expect("tempdir");
            let path = directory.path().join("photo.png");
            std::fs::write(&path, sample_png()).expect("write png");
            let file = gio::File::for_path(&path);
            let error = context
                .block_on(download_icon(&file))
                .expect_err("plain local file has no preview::icon");
            assert!(
                error.contains("did not provide a thumbnail"),
                "unexpected error: {error}"
            );
        })
        .expect("thread default context");
}
