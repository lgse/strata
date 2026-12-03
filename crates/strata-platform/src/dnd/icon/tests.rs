// SPDX-License-Identifier: MIT

use super::*;

#[test]
fn pixel_conversion_padding_and_validation() {
    assert_eq!(bgra_premultiplied(&[255, 0, 0, 128]), [0, 0, 128, 128]);
    assert_eq!(bgra_premultiplied(&[10, 20, 30, 255]), [30, 20, 10, 255]);
    assert_eq!(bgra_premultiplied(&[10, 20, 30, 0]), [0, 0, 0, 0]);

    let mut px = vec![128, 64, 32, 128, 10, 20, 30, 255, 50, 60, 70, 0];
    unpremultiply_srgb(&mut px);
    assert_eq!(px, [255, 128, 64, 128, 10, 20, 30, 255, 0, 0, 0, 0]);
    assert_eq!(bgra_premultiplied(&px[0..4]), [32, 64, 128, 128]);

    let img = DragImage::new(vec![255u8; 3 * 5 * 4], 3, 5)
        .unwrap()
        .scale(2.0);
    let (w, h, buf, hot) = buffer_for(&img, 2);
    assert_eq!((w, h, buf.len(), hot), (4, 6, 4 * 6 * 4, (1, 1)));
    assert_eq!((&buf[0..4], &buf[12..16]), (&[255; 4][..], &[0; 4][..]));

    assert!(DragImage::new(vec![0u8; 15], 2, 2).is_none());
    assert!(DragImage::new(Vec::new(), 0, 0).is_none());
}

#[test]
fn snapshot_renders_transparent_background_and_straight_rgba() {
    fn view(_: &(), _: &mut Cx<()>) -> El {
        rune::el()
            .size(32.0, 32.0)
            .center()
            .child(rune::el().size(16.0, 16.0).fill(rune::Color {
                r: 1.0,
                g: 0.25,
                b: 0.5,
                a: 0.5,
            }))
    }
    let img = DragIcon::snapshot((), view, (32.0, 32.0), 1.0, true)
        .hotspot(10.0, 12.0)
        .produce()
        .expect("snapshot rendered");
    let (w, h) = img.size();
    let px = |x: u32, y: u32| -> [u8; 4] {
        let i = ((y * w + x) * 4) as usize;
        img.rgba[i..i + 4].try_into().unwrap()
    };
    for (x, y) in [(0, 0), (w - 1, 0), (0, h - 1), (w - 1, h - 1)] {
        assert_eq!(px(x, y), [0, 0, 0, 0], "corner ({x}, {y})");
    }
    let c = px(w / 2, h / 2);
    assert!(c[3].abs_diff(128) <= 3 && c[0] >= 245, "center {c:?}");
    assert_eq!(img.hotspot, (10.0, 12.0));
}

#[test]
fn cpu_fallback_renders_snapshot_without_gpu_or_panic() {
    fn translucent(_: &(), _: &mut Cx<()>) -> El {
        rune::el()
            .size(32.0, 32.0)
            .center()
            .child(rune::el().size(16.0, 16.0).fill(rune::Color {
                r: 1.0,
                g: 0.25,
                b: 0.5,
                a: 0.5,
            }))
    }
    fn blurred(_: &(), _: &mut Cx<()>) -> El {
        rune::el().size(32.0, 32.0).center().child(
            rune::el()
                .size(16.0, 16.0)
                .fill(rune::Color {
                    r: 0.2,
                    g: 0.6,
                    b: 1.0,
                    a: 1.0,
                })
                .blur(4.0),
        )
    }

    let img = render_with_gpu(
        None,
        (),
        translucent,
        SnapshotFrame {
            size: (32.0, 32.0),
            scale: 2.0,
            dark: true,
        },
    )
    .expect("CPU fallback rendered translucent snapshot")
    .hotspot(10.0, 12.0);
    let (w, h) = img.size();
    assert_eq!((w, h), (64, 64));
    let px = |x: u32, y: u32| -> [u8; 4] {
        let i = ((y * w + x) * 4) as usize;
        img.rgba[i..i + 4].try_into().unwrap()
    };
    for (x, y) in [(0, 0), (w - 1, 0), (0, h - 1), (w - 1, h - 1)] {
        assert_eq!(px(x, y), [0, 0, 0, 0], "corner ({x}, {y})");
    }
    let c = px(w / 2, h / 2);
    // `rune::Color` components are linear; sRGB-encoded (1.0, 0.25, 0.5) ≈ (255, 137, 187).
    assert!(
        c[3].abs_diff(128) <= 3
            && c[0] >= 245
            && c[1].abs_diff(137) <= 4
            && c[2].abs_diff(187) <= 4,
        "center {c:?}"
    );
    assert_eq!(img.hotspot, (10.0, 12.0));

    let degraded = render_with_gpu(
        None,
        (),
        blurred,
        SnapshotFrame {
            size: (32.0, 32.0),
            scale: 1.0,
            dark: true,
        },
    )
    .expect("CPU fallback degraded blurred snapshot");
    assert_eq!(degraded.size(), (32, 32));
    assert!(degraded.rgba.as_chunks::<4>().0.iter().any(|p| p[3] > 0));
}
