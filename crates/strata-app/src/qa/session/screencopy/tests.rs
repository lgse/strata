// SPDX-License-Identifier: MIT

use wayland_client::protocol::wl_shm::Format;

use super::{BufferSpec, convert_to_rgba, validate_session_scale};

fn spec(format: Format, width: u32, height: u32, stride: u32) -> BufferSpec {
    BufferSpec {
        format,
        width,
        height,
        stride,
    }
}

#[test]
fn converts_shm_formats_stride_padding_y_invert_and_rejects_invalid_specs() {
    let cases: &[(Format, u32, &[u8], &[u8])] = &[
        (
            Format::Xrgb8888,
            4,
            &[0x11, 0x22, 0x33, 0x42],
            &[0x33, 0x22, 0x11, 0xFF],
        ),
        (
            Format::Argb8888,
            4,
            &[0x11, 0x22, 0x33, 0x80],
            &[0x33, 0x22, 0x11, 0x80],
        ),
        (
            Format::Xbgr8888,
            4,
            &[0x33, 0x22, 0x11, 0x10],
            &[0x33, 0x22, 0x11, 0xFF],
        ),
        (
            Format::Abgr8888,
            4,
            &[0x33, 0x22, 0x11, 0x7F],
            &[0x33, 0x22, 0x11, 0x7F],
        ),
        (
            Format::Bgr888,
            3,
            &[0x33, 0x22, 0x11],
            &[0x33, 0x22, 0x11, 0xFF],
        ),
        (
            Format::Rgb888,
            3,
            &[0x11, 0x22, 0x33],
            &[0x33, 0x22, 0x11, 0xFF],
        ),
    ];
    for &(fmt, stride, raw, expected) in cases {
        assert_eq!(
            convert_to_rgba(raw, spec(fmt, 1, 1, stride), false).unwrap(),
            expected,
            "{fmt:?}"
        );
    }

    // 1x2 with trailing stride padding and y-invert.
    let padded = [
        0xFF, 0x00, 0x00, 0x00, 0xDE, 0xAD, 0xBE, 0xEF, 0x00, 0x00, 0xFF, 0x00, 0xCA, 0xFE, 0xBA,
        0xBE,
    ];
    let s = spec(Format::Xrgb8888, 1, 2, 8);
    let r0 = [0x00, 0x00, 0xFF, 0xFF];
    let r1 = [0xFF, 0x00, 0x00, 0xFF];
    assert_eq!(
        convert_to_rgba(&padded, s, false).unwrap(),
        [r0, r1].concat()
    );
    assert_eq!(
        convert_to_rgba(&padded, s, true).unwrap(),
        [r1, r0].concat()
    );

    for (len, bad) in [
        (12, spec(Format::Xrgb8888, 2, 2, 8)),
        (8, spec(Format::Xrgb8888, 2, 1, 4)),
        (4, spec(Format::Rgb565, 1, 1, 4)),
    ] {
        assert!(convert_to_rgba(&vec![0; len], bad, false).is_err());
    }
    assert!(validate_session_scale(None, 1.0).is_ok());
    assert!(validate_session_scale(Some(1.0), 1.0).is_ok());
    assert!(validate_session_scale(Some(2.0), 1.0).is_err());
}
