// SPDX-License-Identifier: MIT

use wayland_client::protocol::wl_shm::Format;

use super::{BufferSpec, convert_to_rgba, validate_session_scale};

#[test]
fn converts_all_supported_shm_formats_to_rgba8() {
    let cases = [
        // (format, stride, raw 2x1 row, expected RGBA8)
        (
            Format::Xrgb8888,
            8,
            vec![0x11, 0x22, 0x33, 0x00, 0xAA, 0xBB, 0xCC, 0x42],
            vec![0x33, 0x22, 0x11, 0xFF, 0xCC, 0xBB, 0xAA, 0xFF],
        ),
        (
            Format::Argb8888,
            8,
            vec![0x11, 0x22, 0x33, 0x80, 0xAA, 0xBB, 0xCC, 0xFF],
            vec![0x33, 0x22, 0x11, 0x80, 0xCC, 0xBB, 0xAA, 0xFF],
        ),
        (
            Format::Xbgr8888,
            8,
            vec![0x33, 0x22, 0x11, 0x00, 0xCC, 0xBB, 0xAA, 0x10],
            vec![0x33, 0x22, 0x11, 0xFF, 0xCC, 0xBB, 0xAA, 0xFF],
        ),
        (
            Format::Abgr8888,
            8,
            vec![0x33, 0x22, 0x11, 0x7F, 0xCC, 0xBB, 0xAA, 0xEE],
            vec![0x33, 0x22, 0x11, 0x7F, 0xCC, 0xBB, 0xAA, 0xEE],
        ),
        (
            Format::Bgr888,
            6,
            vec![0x33, 0x22, 0x11, 0xCC, 0xBB, 0xAA],
            vec![0x33, 0x22, 0x11, 0xFF, 0xCC, 0xBB, 0xAA, 0xFF],
        ),
        (
            Format::Rgb888,
            6,
            vec![0x11, 0x22, 0x33, 0xAA, 0xBB, 0xCC],
            vec![0x33, 0x22, 0x11, 0xFF, 0xCC, 0xBB, 0xAA, 0xFF],
        ),
    ];

    for (format, stride, raw, expected) in cases {
        let spec = BufferSpec {
            format,
            width: 2,
            height: 1,
            stride,
        };
        let rgba = convert_to_rgba(&raw, spec, false).expect("format conversion succeeds");
        assert_eq!(rgba, expected, "format {format:?}");
    }
}

#[test]
fn respects_stride_padding_and_y_invert() {
    // 2x2 image in Xrgb8888 with stride = 12 (4 bytes of trailing padding per row).
    let raw = vec![
        // Row 0 (bottom when y_invert = true): blue, green, + 4 pad bytes
        0xFF, 0x00, 0x00, 0x00, 0x00, 0xFF, 0x00, 0x00, 0xDE, 0xAD, 0xBE, 0xEF,
        // Row 1 (top when y_invert = true): red, white, + 4 pad bytes
        0x00, 0x00, 0xFF, 0x00, 0xFF, 0xFF, 0xFF, 0x00, 0xCA, 0xFE, 0xBA, 0xBE,
    ];
    let spec = BufferSpec {
        format: Format::Xrgb8888,
        width: 2,
        height: 2,
        stride: 12,
    };

    let normal = convert_to_rgba(&raw, spec, false).expect("normal order");
    assert_eq!(
        normal,
        vec![
            0x00, 0x00, 0xFF, 0xFF, 0x00, 0xFF, 0x00, 0xFF, // row 0
            0xFF, 0x00, 0x00, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, // row 1
        ]
    );

    let inverted = convert_to_rgba(&raw, spec, true).expect("y-inverted order");
    assert_eq!(
        inverted,
        vec![
            0xFF, 0x00, 0x00, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, // row 1 moved to top
            0x00, 0x00, 0xFF, 0xFF, 0x00, 0xFF, 0x00, 0xFF, // row 0 moved to bottom
        ]
    );
}

#[test]
fn rejects_invalid_buffer_geometry_and_mismatched_session_scale() {
    let truncated = BufferSpec {
        format: Format::Xrgb8888,
        width: 2,
        height: 2,
        stride: 8,
    };
    assert!(convert_to_rgba(&[0; 12], truncated, false).is_err());

    let narrow_stride = BufferSpec {
        format: Format::Xrgb8888,
        width: 2,
        height: 1,
        stride: 4,
    };
    assert!(convert_to_rgba(&[0; 8], narrow_stride, false).is_err());

    let unsupported = BufferSpec {
        format: Format::Rgb565,
        width: 1,
        height: 1,
        stride: 4,
    };
    assert!(convert_to_rgba(&[0; 4], unsupported, false).is_err());

    assert!(validate_session_scale(None, 1.0).is_ok());
    assert!(validate_session_scale(Some(1.0), 1.0).is_ok());
    assert!(validate_session_scale(Some(2.0), 1.0).is_err());
}
