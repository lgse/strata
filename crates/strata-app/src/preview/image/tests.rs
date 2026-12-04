// SPDX-License-Identifier: MIT

use std::{io::Cursor, path::PathBuf};

use image::{ImageFormat, Rgba, RgbaImage};
use rune::{Cx, El, Env, Key, KeyEvent, Mods, Runtime};
use strata_components::viewers::{image::ImageView, layout::MAX_UPSCALE, viewport::Mode};
use strata_core::model::{FileEntry, MetadataValue};
use strata_kit::look::Look;

use super::{IMAGE_KEY, ImageViewer};

const DT: f64 = 1.0 / 60.0;
struct Host {
    viewer: ImageViewer,
    look: Look,
}

fn png(w: u32, h: u32, alpha00: u8) -> Vec<u8> {
    let mut img = RgbaImage::from_pixel(w, h, Rgba([40, 120, 200, 255]));
    if alpha00 < 255 {
        img.put_pixel(0, 0, Rgba([0, 0, 0, alpha00]));
    }
    let mut bytes = Vec::new();
    img.write_to(&mut Cursor::new(&mut bytes), ImageFormat::Png)
        .unwrap();
    bytes
}

fn entry(name: &str, dims: MetadataValue<(u32, u32)>) -> FileEntry {
    FileEntry {
        image_dimensions: dims,
        ..crate::preview::tests::file_entry(PathBuf::from(format!("/tmp/{name}")))
    }
}

fn mount(e: FileEntry, bytes: &[u8], src: Option<(u32, u32)>, win: (f32, f32)) -> Runtime<Host> {
    let viewer = ImageViewer::from_png(&e, bytes, src, None).unwrap();
    let mut rt = Runtime::new(
        Host {
            viewer,
            look: Look::fallback(true),
        },
        |s: &Host, cx: &mut Cx<Host>| -> El {
            ImageView::new(&s.viewer.viewport, |s: &mut Host| &mut s.viewer.viewport)
                .key(IMAGE_KEY)
                .pixels(&s.viewer.pixels)
                .name(s.viewer.name.clone())
                .size_px(s.viewer.size_px)
                .transparent(s.viewer.has_alpha)
                .build(&s.look, cx)
        },
        win,
        Env::new(false, 1.0),
    );
    rt.frame(DT);
    rt.frame(DT);
    rt
}

fn dims_and_a11y(rt: &Runtime<Host>) -> (Option<String>, Option<String>) {
    let cap = rt
        .elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some("preview-image-dimensions") && !e.exiting)
        .and_then(|e| e.text);
    let a11y = rt
        .accessibility_tree()
        .nodes
        .iter()
        .find(|(_, n)| {
            n.role() == rune::accesskit::Role::Image
                && n.author_id() == Some("preview-image-picture")
        })
        .and_then(|(_, n)| n.description().map(str::to_owned));
    (cap, a11y)
}

#[test]
fn image_viewport_fit_cap_zoom_reset_dimensions_and_alpha() {
    // 1. Small 200x200 caps at 2x, zooms past 2x, resets via `0` and reset(); big scales <1x; gcode caps 1:1.
    let mut small = mount(
        entry("sample.png", MetadataValue::Unknown),
        &png(200, 200, 255),
        None,
        (1000.0, 1000.0),
    );
    let fit_max = Mode::FitMax(MAX_UPSCALE);
    assert_eq!(
        (
            small.state.viewer.viewport.default_mode(),
            small.state.viewer.viewport.mode()
        ),
        (fit_max, fit_max)
    );
    assert!((small.state.viewer.viewport.level().unwrap() - MAX_UPSCALE).abs() < 1e-4);

    small.update(|_, tx| tx.focus(format!("{IMAGE_KEY}-picture"), true));
    small.frame(DT);
    small.key(KeyEvent {
        key: Key::Text("+".into()),
        mods: Mods::default(),
    });
    small.frame(DT);
    assert!(
        small.state.viewer.viewport.mode() == Mode::Free
            && small.state.viewer.viewport.level().unwrap() > MAX_UPSCALE
    );
    small.key(KeyEvent {
        key: Key::Text("0".into()),
        mods: Mods::default(),
    });
    small.frame(DT);
    assert!(
        small.state.viewer.viewport.mode() == fit_max
            && (small.state.viewer.viewport.level().unwrap() - MAX_UPSCALE).abs() < 1e-4
    );

    small.state.viewer.viewport.set_mode(Mode::Actual);
    assert!((small.state.viewer.viewport.level().unwrap() - 1.0).abs() < 1e-4);
    small.state.viewer.reset();
    assert_eq!(small.state.viewer.viewport.mode(), fit_max);

    let mut big = mount(
        entry("big.png", MetadataValue::Unknown),
        &png(2000, 2000, 255),
        None,
        (1000.0, 1000.0),
    );
    let init = big.state.viewer.viewport.level().unwrap();
    let (fr, dr) = (
        big.state.viewer.viewport.frame().unwrap(),
        big.state.viewer.viewport.drawn().unwrap(),
    );
    assert!(init < 1.0 && dr[0] <= fr[0] + 0.1 && dr[1] <= fr[1] + 0.1);
    big.state.viewer.viewport.zoom_to(2.0, None);
    big.state.viewer.reset();
    assert!((big.state.viewer.viewport.level().unwrap() - init).abs() < 1e-4);

    let gcode = mount(
        entry("benchy.gcode", MetadataValue::Unknown),
        &png(200, 200, 255),
        None,
        (1000.0, 1000.0),
    );
    assert_eq!(
        (
            gcode.state.viewer.viewport.default_mode(),
            gcode.state.viewer.viewport.mode()
        ),
        (Mode::ScaleDown, Mode::ScaleDown)
    );
    assert!((gcode.state.viewer.viewport.level().unwrap() - 1.0).abs() < 1e-4);

    // 2. Dimension fallbacks & aspect ratio preservation across extreme aspect ratios.
    for (name, (w, h), dims, src, exp) in [
        (
            "wide.png",
            (800, 67),
            MetadataValue::Unknown,
            Some((2400, 200)),
            "2400 × 200",
        ),
        (
            "photo.png",
            (800, 450),
            MetadataValue::Known((1920, 1080)),
            None,
            "1920 × 1080",
        ),
        (
            "icon.svg",
            (120, 80),
            MetadataValue::Unknown,
            None,
            "120 × 80",
        ),
        (
            "zero.png",
            (120, 80),
            MetadataValue::Unknown,
            Some((0, 0)),
            "120 × 80",
        ),
    ] {
        let rt = mount(entry(name, dims), &png(w, h, 255), src, (460.0, 620.0));
        assert_eq!(
            dims_and_a11y(&rt),
            (Some(exp.into()), Some(exp.into())),
            "{name}"
        );
        let (dr, fr) = (
            rt.state.viewer.viewport.drawn().unwrap(),
            rt.state.viewer.viewport.frame().unwrap(),
        );
        let ratio = w as f32 / h as f32;
        assert!(
            dr[0] <= fr[0] + 0.01
                && dr[1] <= fr[1] + 0.01
                && ((dr[0] / dr[1]) - ratio).abs() / ratio < 1e-3
        );
    }

    // 3. Opaque omits checkerboard; transparent keeps checkerboard within content box.
    let opaque = mount(
        entry("opaque.png", MetadataValue::Unknown),
        &png(67, 800, 255),
        Some((200, 2400)),
        (460.0, 620.0),
    );
    assert!(
        !opaque.state.viewer.has_alpha
            && opaque
                .elements()
                .iter()
                .all(|e| e.key.as_deref() != Some("preview-image-picture-checker"))
    );
    let trans = mount(
        entry("alpha.png", MetadataValue::Unknown),
        &png(67, 800, 0),
        Some((200, 2400)),
        (460.0, 620.0),
    );
    let els = trans.elements();
    let r = |k: &str| {
        els.iter()
            .find(|e| e.key.as_deref() == Some(k))
            .unwrap()
            .rect
    };
    let (ch, ct) = (
        r("preview-image-picture-checker"),
        r("preview-image-picture-content"),
    );
    assert!(
        trans.state.viewer.has_alpha
            && ch[0] >= ct[0] - 1e-3
            && ch[1] >= ct[1] - 1e-3
            && ch[0] + ch[2] <= ct[0] + ct[2] + 1e-3
            && ch[1] + ch[3] <= ct[1] + ct[3] + 1e-3
    );
}
