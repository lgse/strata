// SPDX-License-Identifier: MIT

use std::{ffi::OsString, io::Cursor};

use image::{ImageFormat, Rgba, RgbaImage};
use rune::{Cx, El, Env, Key, KeyEvent, Mods, Runtime};
use strata_components::viewers::{image::ImageView, layout::MAX_UPSCALE, viewport::Mode};
use strata_core::model::{EntryKind, FileEntry, Location, MetadataValue};
use strata_kit::look::Look;

use super::{IMAGE_KEY, ImageViewer};

const DT: f64 = 1.0 / 60.0;

struct Host {
    viewer: ImageViewer,
    look: Look,
}

fn png_bytes(width: u32, height: u32) -> Vec<u8> {
    let image = RgbaImage::from_pixel(width, height, Rgba([40, 120, 200, 255]));
    let mut bytes = Vec::new();
    image
        .write_to(&mut Cursor::new(&mut bytes), ImageFormat::Png)
        .expect("encode png");
    bytes
}

fn image_entry(name: &str) -> FileEntry {
    FileEntry {
        location: Location::local(format!("/tmp/{name}")),
        thumbnail_path: None,
        native_name: OsString::from(name),
        display_name: name.to_owned(),
        kind: EntryKind::File,
        size: MetadataValue::Unknown,
        modified_unix_seconds: MetadataValue::Unknown,
        created_unix_seconds: MetadataValue::Unknown,
        recent_unix_seconds: MetadataValue::Unknown,
        mode: MetadataValue::Unknown,
        image_dimensions: MetadataValue::Unknown,
        child_count: MetadataValue::Unknown,
        duration_seconds: MetadataValue::Unknown,
        listable: MetadataValue::Unknown,
        is_hidden: false,
        recent_uri: None,
    }
}

fn mount_viewer_with_bytes(
    entry: FileEntry,
    png: &[u8],
    source_size: Option<(u32, u32)>,
    window: (f32, f32),
) -> Runtime<Host> {
    let viewer = ImageViewer::from_png(&entry, png, source_size, None).expect("png");
    let host = Host {
        viewer,
        look: Look::fallback(true),
    };
    let mut rt = Runtime::new(
        host,
        |s: &Host, cx: &mut Cx<Host>| -> El {
            ImageView::new(&s.viewer.viewport, |s: &mut Host| &mut s.viewer.viewport)
                .key(IMAGE_KEY)
                .pixels(&s.viewer.pixels)
                .name(s.viewer.name.clone())
                .size_px(s.viewer.size_px)
                .transparent(s.viewer.has_alpha)
                .build(&s.look, cx)
        },
        window,
        Env::new(false, 1.0),
    );
    rt.frame(DT);
    rt.frame(DT);
    rt
}

fn mount_viewer_with(
    entry: FileEntry,
    width: u32,
    height: u32,
    source_size: Option<(u32, u32)>,
    window: (f32, f32),
) -> Runtime<Host> {
    mount_viewer_with_bytes(entry, &png_bytes(width, height), source_size, window)
}

fn mount_viewer(width: u32, height: u32, window: (f32, f32)) -> Runtime<Host> {
    mount_viewer_with(image_entry("sample.png"), width, height, None, window)
}

#[test]
fn small_image_caps_at_two_x_allows_manual_zoom_and_resets_to_fit_max() {
    let mut rt = mount_viewer(200, 200, (1000.0, 1000.0));
    let expected = Mode::FitMax(MAX_UPSCALE);
    assert_eq!(rt.state.viewer.viewport.default_mode(), expected);
    assert_eq!(rt.state.viewer.viewport.mode(), expected);
    let initial = rt
        .state
        .viewer
        .viewport
        .level()
        .expect("laid-out image level");
    let drawn = rt
        .state
        .viewer
        .viewport
        .drawn()
        .expect("laid-out image drawn size");
    assert!(
        (initial - MAX_UPSCALE).abs() < 1e-4,
        "small 200x200 image caps at 200%, got {initial}"
    );
    assert!(
        (drawn[0] - 400.0).abs() < 0.1 && (drawn[1] - 400.0).abs() < 0.1,
        "small 200x200 image draws at 400x400, got {drawn:?}"
    );

    // Manual zoom in pushes past 200% into Mode::Free.
    rt.update(|_, tx| tx.focus(format!("{IMAGE_KEY}-picture"), true));
    rt.frame(DT);
    rt.key(KeyEvent {
        key: Key::Text("+".into()),
        mods: Mods::default(),
    });
    rt.frame(DT);
    assert_eq!(rt.state.viewer.viewport.mode(), Mode::Free);
    let zoomed_in = rt.state.viewer.viewport.level().expect("zoomed-in level");
    assert!(
        zoomed_in > MAX_UPSCALE,
        "manual zoom in exceeds 200%, got {zoomed_in}"
    );

    // Pressing 0 resets back to Mode::FitMax(2.0) (200%).
    rt.key(KeyEvent {
        key: Key::Text("0".into()),
        mods: Mods::default(),
    });
    rt.frame(DT);
    assert_eq!(rt.state.viewer.viewport.mode(), expected);
    let after_key_reset = rt.state.viewer.viewport.level().expect("key reset level");
    assert!(
        (after_key_reset - MAX_UPSCALE).abs() < 1e-4,
        "key reset returns to 200%, got {after_key_reset}"
    );

    // Switching to 100% (Actual) and resetting restores 200% (FitMax(2.0)).
    rt.state.viewer.viewport.set_mode(Mode::Actual);
    assert!((rt.state.viewer.viewport.level().expect("actual") - 1.0).abs() < 1e-4);
    rt.state.viewer.reset();
    assert_eq!(rt.state.viewer.viewport.mode(), expected);
    assert!((rt.state.viewer.viewport.level().expect("restored") - MAX_UPSCALE).abs() < 1e-4);

    // Zooming out below 200% and calling ImageViewer::reset() also restores Mode::FitMax(2.0).
    rt.state.viewer.viewport.zoom_step(-1);
    assert_eq!(rt.state.viewer.viewport.mode(), Mode::Free);
    assert!(rt.state.viewer.viewport.level().expect("zoomed out") < MAX_UPSCALE);
    rt.state.viewer.reset();
    assert_eq!(rt.state.viewer.viewport.mode(), expected);
    let after_reset = rt.state.viewer.viewport.level().expect("reset level");
    assert!(
        (after_reset - MAX_UPSCALE).abs() < 1e-4,
        "ImageViewer::reset returns to 200%, got {after_reset}"
    );
}

#[test]
fn oversized_image_scales_down_to_fit_and_resets_below_one_to_one() {
    let mut rt = mount_viewer(2000, 2000, (1000.0, 1000.0));
    let expected = Mode::FitMax(MAX_UPSCALE);
    assert_eq!(rt.state.viewer.viewport.default_mode(), expected);
    assert_eq!(rt.state.viewer.viewport.mode(), expected);
    let initial = rt
        .state
        .viewer
        .viewport
        .level()
        .expect("oversized image level");
    let frame = rt.state.viewer.viewport.frame().expect("frame size");
    let drawn = rt.state.viewer.viewport.drawn().expect("drawn size");
    assert!(
        initial < 1.0,
        "oversized 2000x2000 image scales down below 100%, got {initial}"
    );
    assert!(
        drawn[0] <= frame[0] + 0.1 && drawn[1] <= frame[1] + 0.1,
        "oversized image fits frame {frame:?}, got {drawn:?}"
    );

    rt.state.viewer.viewport.zoom_to(2.0, None);
    assert_eq!(rt.state.viewer.viewport.mode(), Mode::Free);
    assert!(rt.state.viewer.viewport.level().expect("zoomed") > 1.0);

    rt.state.viewer.reset();
    assert_eq!(rt.state.viewer.viewport.mode(), expected);
    let reset = rt.state.viewer.viewport.level().expect("reset level");
    assert!(
        (reset - initial).abs() < 1e-4 && reset < 1.0,
        "reset restores scaled-down level {initial}, got {reset}"
    );
}

#[test]
fn gcode_thumbnail_in_image_viewer_stays_capped_at_one_to_one() {
    let rt = mount_viewer_with(
        image_entry("benchy.gcode"),
        200,
        200,
        None,
        (1000.0, 1000.0),
    );
    assert_eq!(rt.state.viewer.viewport.default_mode(), Mode::ScaleDown);
    assert_eq!(rt.state.viewer.viewport.mode(), Mode::ScaleDown);
    let level = rt.state.viewer.viewport.level().expect("gcode level");
    let drawn = rt.state.viewer.viewport.drawn().expect("gcode drawn size");
    assert!((level - 1.0).abs() < 1e-4, "gcode caps at 1x, got {level}");
    assert!(
        (drawn[0] - 200.0).abs() < 0.1 && (drawn[1] - 200.0).abs() < 0.1,
        "gcode draws at 200x200, got {drawn:?}"
    );
}

fn caption_dimensions(rt: &Runtime<Host>) -> Option<String> {
    rt.elements()
        .into_iter()
        .find(|el| el.key.as_deref() == Some("preview-image-dimensions") && !el.exiting)
        .and_then(|el| el.text)
}

fn picture_description(rt: &Runtime<Host>) -> Option<String> {
    rt.accessibility_tree()
        .nodes
        .iter()
        .find(|(_, node)| {
            node.role() == rune::accesskit::Role::Image
                && node.author_id() == Some("preview-image-picture")
        })
        .and_then(|(_, node)| node.description().map(str::to_owned))
}

#[test]
fn downscaled_still_images_report_source_dimensions_and_fit_cleanly() {
    let cases = [
        ("wide_pano.png", (800, 67), (2400, 200), "2400 × 200"),
        ("tall_strip.png", (67, 800), (200, 2400), "200 × 2400"),
    ];

    for (name, (png_w, png_h), source_size, expected) in cases {
        let mut rt = mount_viewer_with(
            image_entry(name),
            png_w,
            png_h,
            Some(source_size),
            (460.0, 620.0),
        );
        assert_eq!(
            caption_dimensions(&rt).as_deref(),
            Some(expected),
            "caption dimensions for {name}"
        );
        assert_eq!(
            picture_description(&rt).as_deref(),
            Some(expected),
            "a11y description for {name}"
        );

        let drawn = rt.state.viewer.viewport.drawn().expect("drawn size");
        let frame = rt.state.viewer.viewport.frame().expect("frame size");
        assert!(
            drawn[0] <= frame[0] + 0.01 && drawn[1] <= frame[1] + 0.01,
            "{name}: FitMax must fit inside frame {frame:?}, got {drawn:?}"
        );
        let expected_ratio = png_w as f32 / png_h as f32;
        let drawn_ratio = drawn[0] / drawn[1];
        assert!(
            (drawn_ratio - expected_ratio).abs() / expected_ratio < 1e-3,
            "{name}: drawn aspect ratio {drawn_ratio} matches rendered raster {expected_ratio}"
        );

        // Zooming in and resetting still work cleanly on the downscaled preview buffer.
        let initial = rt.state.viewer.viewport.level().expect("initial level");
        rt.state.viewer.viewport.zoom_step(1);
        assert!(rt.state.viewer.viewport.level().expect("zoomed") > initial);
        rt.state.viewer.reset();
        let reset = rt.state.viewer.viewport.level().expect("reset level");
        assert!(
            (reset - initial).abs() < 1e-4,
            "{name}: reset returns to initial fit level {initial}, got {reset}"
        );
    }
}

#[test]
fn small_images_and_missing_source_size_fall_back_cleanly() {
    // Small image under 800 px keeps its native source dimensions.
    let small = mount_viewer_with(
        image_entry("small.png"),
        120,
        80,
        Some((120, 80)),
        (600.0, 450.0),
    );
    assert_eq!(caption_dimensions(&small).as_deref(), Some("120 × 80"));
    assert_eq!(picture_description(&small).as_deref(), Some("120 × 80"));

    // Missing source_size falls back to entry.image_dimensions when known.
    let mut with_entry_dims = image_entry("photo.png");
    with_entry_dims.image_dimensions = MetadataValue::Known((1920, 1080));
    let from_entry = mount_viewer_with(with_entry_dims, 800, 450, None, (600.0, 450.0));
    assert_eq!(
        caption_dimensions(&from_entry).as_deref(),
        Some("1920 × 1080")
    );
    assert_eq!(
        picture_description(&from_entry).as_deref(),
        Some("1920 × 1080")
    );

    // SVG / cover without source_size or entry.image_dimensions falls back to decoded PNG size.
    let fallback = mount_viewer_with(image_entry("icon.svg"), 120, 80, None, (600.0, 450.0));
    assert_eq!(caption_dimensions(&fallback).as_deref(), Some("120 × 80"));
    assert_eq!(picture_description(&fallback).as_deref(), Some("120 × 80"));

    // Zero source_size is rejected in favor of the decoded PNG size.
    let zero_source = mount_viewer_with(
        image_entry("zero.png"),
        120,
        80,
        Some((0, 0)),
        (600.0, 450.0),
    );
    assert_eq!(
        caption_dimensions(&zero_source).as_deref(),
        Some("120 × 80")
    );
    assert_eq!(
        picture_description(&zero_source).as_deref(),
        Some("120 × 80")
    );
}

#[test]
fn opaque_tall_image_omits_checkerboard_while_transparent_image_keeps_it() {
    // Opaque RGBA PNG (tall_strip.png downscaled from 200x2400 to 67x800): no checkerboard.
    let opaque = mount_viewer_with(
        image_entry("tall_strip.png"),
        67,
        800,
        Some((200, 2400)),
        (460.0, 620.0),
    );
    assert!(
        !opaque.state.viewer.has_alpha,
        "fully opaque RGBA PNG must not be marked transparent"
    );
    assert!(
        opaque
            .elements()
            .iter()
            .all(|el| el.key.as_deref() != Some("preview-image-picture-checker")),
        "opaque tall image must omit transparency checkerboard"
    );

    // Transparent tall PNG: keeps checkerboard strictly within the image content box.
    let mut transparent_img = RgbaImage::from_pixel(67, 800, Rgba([40, 120, 200, 255]));
    transparent_img.put_pixel(0, 0, Rgba([0, 0, 0, 0]));
    let mut transparent_png = Vec::new();
    transparent_img
        .write_to(&mut Cursor::new(&mut transparent_png), ImageFormat::Png)
        .expect("encode transparent png");
    let transparent = mount_viewer_with_bytes(
        image_entry("tall_alpha.png"),
        &transparent_png,
        Some((200, 2400)),
        (460.0, 620.0),
    );
    assert!(
        transparent.state.viewer.has_alpha,
        "PNG with alpha < 255 must be marked transparent"
    );
    let els = transparent.elements();
    let checker = els
        .iter()
        .find(|el| el.key.as_deref() == Some("preview-image-picture-checker"))
        .expect("transparent PNG mounts checkerboard")
        .rect;
    let content = els
        .iter()
        .find(|el| el.key.as_deref() == Some("preview-image-picture-content"))
        .expect("content rect")
        .rect;
    let eps = 1e-3;
    assert!(
        checker[0] >= content[0] - eps
            && checker[1] >= content[1] - eps
            && checker[0] + checker[2] <= content[0] + content[2] + eps
            && checker[1] + checker[3] <= content[1] + content[3] + eps,
        "checker {checker:?} must stay within content {content:?}"
    );
}
