// SPDX-License-Identifier: MIT

//! GTK's default palette: nine hues, each from lightest to darkest.

use super::super::color_picker::Srgba;

const fn hex(v: u32) -> Srgba {
    Srgba::rgb((v >> 16) as u8, (v >> 8) as u8, v as u8)
}

pub(super) const SHADES: usize = 5;

pub(super) const PALETTE: [[Srgba; SHADES]; 9] = [
    [
        hex(0x99c1f1),
        hex(0x62a0ea),
        hex(0x3584e4),
        hex(0x1c71d8),
        hex(0x1a5fb4),
    ],
    [
        hex(0x8ff0a4),
        hex(0x57e389),
        hex(0x33d17a),
        hex(0x2ec27e),
        hex(0x26a269),
    ],
    [
        hex(0xf9f06b),
        hex(0xf8e45c),
        hex(0xf6d32d),
        hex(0xf5c211),
        hex(0xe5a50a),
    ],
    [
        hex(0xffbe6f),
        hex(0xffa348),
        hex(0xff7800),
        hex(0xe66100),
        hex(0xc64600),
    ],
    [
        hex(0xf66151),
        hex(0xed333b),
        hex(0xe01b24),
        hex(0xc01c28),
        hex(0xa51d2d),
    ],
    [
        hex(0xdc8add),
        hex(0xc061cb),
        hex(0x9141ac),
        hex(0x813d9c),
        hex(0x613583),
    ],
    [
        hex(0xcdab8f),
        hex(0xb5835a),
        hex(0x986a44),
        hex(0x865e3c),
        hex(0x63452c),
    ],
    [
        hex(0xffffff),
        hex(0xf6f5f4),
        hex(0xdeddda),
        hex(0xc0bfbc),
        hex(0x9a9996),
    ],
    [
        hex(0x77767b),
        hex(0x5e5c64),
        hex(0x3d3846),
        hex(0x241f31),
        hex(0x000000),
    ],
];

pub(super) fn contains(color: Srgba) -> bool {
    PALETTE.iter().flatten().any(|c| *c == color)
}

/// GTK's `INTENSITY` test: a light colour takes a dark check mark and crosshair.
pub(super) fn is_light(color: Srgba) -> bool {
    let unit = |b: u8| f32::from(b) / 255.0;
    unit(color.r) * 0.30 + unit(color.g) * 0.59 + unit(color.b) * 0.11 > 0.5
}
