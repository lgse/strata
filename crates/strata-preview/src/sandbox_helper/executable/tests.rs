// SPDX-License-Identifier: MIT

use std::io::{Cursor, Write};

use image::{DynamicImage, ImageFormat, Rgba, RgbaImage};

use super::{metadata, render};
use crate::sandbox::executable_metadata::ExecutableMetadata;

const RESOURCES_ADDRESS: u32 = 0x1000;
const RESOURCES_OFFSET: usize = 0x400;
const LINKED: u32 = 1_700_000_000;

type Resource = (u32, u32, Vec<u8>);

fn put(bytes: &mut [u8], offset: usize, value: &[u8]) {
    bytes[offset..offset + value.len()].copy_from_slice(value);
}

fn directory(entries: &[(u32, u32)]) -> Vec<u8> {
    let mut bytes = vec![0; 14];
    bytes.extend((entries.len() as u16).to_le_bytes());
    for (id, target) in entries {
        bytes.extend(id.to_le_bytes());
        bytes.extend(target.to_le_bytes());
    }
    bytes
}

/// One directory per type and per resource, each resource in a single language.
fn resource_section(resources: &[Resource]) -> Vec<u8> {
    const SUBDIRECTORY: u32 = 0x8000_0000;
    let mut kinds: Vec<u32> = resources.iter().map(|(kind, ..)| *kind).collect();
    kinds.dedup();
    let names_start = 16 + 8 * kinds.len();
    let languages_start = names_start + 16 * kinds.len() + 8 * resources.len();
    let leaves_start = languages_start + 24 * resources.len();
    let mut data_start = leaves_start + 16 * resources.len();

    let mut root = Vec::new();
    let mut names = Vec::new();
    let mut languages = Vec::new();
    let mut leaves = Vec::new();
    let mut data = Vec::new();
    let mut index = 0;
    for kind in kinds {
        root.push((kind, SUBDIRECTORY | (names_start + names.len()) as u32));
        let mut entries = Vec::new();
        for (_, id, bytes) in resources.iter().filter(|(other, ..)| *other == kind) {
            entries.push((*id, SUBDIRECTORY | (languages_start + 24 * index) as u32));
            languages.extend(directory(&[(1033, (leaves_start + 16 * index) as u32)]));
            leaves.extend((RESOURCES_ADDRESS + data_start as u32).to_le_bytes());
            leaves.extend((bytes.len() as u32).to_le_bytes());
            leaves.extend([0; 8]);
            data.extend(bytes);
            data_start += bytes.len();
            index += 1;
        }
        names.extend(directory(&entries));
    }
    [directory(&root), names, languages, leaves, data].concat()
}

fn executable(pe32_plus: bool, resources: &[Resource]) -> Vec<u8> {
    let section = resource_section(resources);
    let mut bytes = vec![0; RESOURCES_OFFSET];
    put(&mut bytes, 0, b"MZ");
    put(&mut bytes, 0x3c, &0x80_u32.to_le_bytes());
    put(&mut bytes, 0x80, b"PE\0\0");
    let machine: u16 = if pe32_plus { 0x8664 } else { 0x014c };
    put(&mut bytes, 0x84, &machine.to_le_bytes());
    put(&mut bytes, 0x86, &1_u16.to_le_bytes());
    put(&mut bytes, 0x88, &LINKED.to_le_bytes());
    let optional = 0x98;
    let (magic, directories) = if pe32_plus {
        (0x20b_u16, 112)
    } else {
        (0x10b, 96)
    };
    let optional_bytes = directories + 16 * 8;
    put(&mut bytes, 0x94, &(optional_bytes as u16).to_le_bytes());
    put(&mut bytes, optional, &magic.to_le_bytes());
    put(&mut bytes, optional + 32, &0x1000_u32.to_le_bytes());
    put(&mut bytes, optional + 68, &2_u16.to_le_bytes());
    put(
        &mut bytes,
        optional + directories - 4,
        &16_u32.to_le_bytes(),
    );
    if !resources.is_empty() {
        put(
            &mut bytes,
            optional + directories + 16,
            &RESOURCES_ADDRESS.to_le_bytes(),
        );
    }
    let header = optional + optional_bytes;
    put(&mut bytes, header + 12, &RESOURCES_ADDRESS.to_le_bytes());
    put(
        &mut bytes,
        header + 16,
        &(section.len() as u32).to_le_bytes(),
    );
    put(
        &mut bytes,
        header + 20,
        &(RESOURCES_OFFSET as u32).to_le_bytes(),
    );
    bytes.extend(section);
    bytes
}

fn write(bytes: &[u8]) -> tempfile::NamedTempFile {
    let mut file = tempfile::NamedTempFile::new().expect("file");
    file.write_all(bytes).expect("write");
    file
}

fn encoded(edge: u32, color: [u8; 4], format: ImageFormat) -> Vec<u8> {
    let image = DynamicImage::ImageRgba8(RgbaImage::from_pixel(edge, edge, Rgba(color)));
    let mut bytes = Cursor::new(Vec::new());
    image.write_to(&mut bytes, format).expect("encode");
    bytes.into_inner()
}

/// A bitmap as a resource stores it: doubled height, then an empty transparency mask.
fn icon_bitmap(edge: u32, color: [u8; 4]) -> Vec<u8> {
    let mut bytes = Vec::new();
    bytes.extend(40_u32.to_le_bytes());
    bytes.extend(edge.to_le_bytes());
    bytes.extend((edge * 2).to_le_bytes());
    bytes.extend([1, 0, 32, 0]);
    bytes.extend([0; 24]);
    let [red, green, blue, alpha] = color;
    bytes.extend([blue, green, red, alpha].repeat((edge * edge) as usize));
    bytes.extend(vec![0; (edge.div_ceil(32) * 4 * edge) as usize]);
    bytes
}

fn group(icons: &[(u8, u16)]) -> Vec<u8> {
    let mut bytes = vec![0, 0, 1, 0];
    bytes.extend((icons.len() as u16).to_le_bytes());
    for (edge, id) in icons {
        bytes.extend([*edge, *edge, 0, 0, 1, 0, 32, 0, 0, 0, 0, 0]);
        bytes.extend(id.to_le_bytes());
    }
    bytes
}

fn utf16(text: &str) -> Vec<u8> {
    text.encode_utf16()
        .chain([0])
        .flat_map(u16::to_le_bytes)
        .collect()
}

fn padded(mut bytes: Vec<u8>) -> Vec<u8> {
    bytes.resize(bytes.len().next_multiple_of(4), 0);
    bytes
}

fn version_block(key: &str, text: bool, value: &[u8], children: &[Vec<u8>]) -> Vec<u8> {
    let value_length = if text { value.len() / 2 } else { value.len() };
    let mut bytes = vec![0, 0];
    bytes.extend((value_length as u16).to_le_bytes());
    bytes.extend(u16::from(text).to_le_bytes());
    bytes.extend(utf16(key));
    let mut bytes = padded(bytes);
    bytes.extend(value);
    let mut bytes = padded(bytes);
    bytes.extend(children.concat());
    let length = (bytes.len() as u16).to_le_bytes();
    put(&mut bytes, 0, &length);
    bytes
}

fn version_resource(strings: &[(&str, &str)]) -> Vec<u8> {
    let mut fixed = vec![0; 52];
    put(&mut fixed, 0, &0xfeef_04bd_u32.to_le_bytes());
    put(&mut fixed, 8, &0x0003_0002_u32.to_le_bytes());
    put(&mut fixed, 12, &0x0001_0000_u32.to_le_bytes());
    let strings: Vec<_> = strings
        .iter()
        .map(|(key, value)| version_block(key, true, &utf16(value), &[]))
        .collect();
    let table = version_block("040904b0", true, &[], &strings);
    let info = version_block("StringFileInfo", true, &[], &[table]);
    let translation = version_block("VarFileInfo", true, &[], &[]);
    version_block("VS_VERSION_INFO", false, &fixed, &[translation, info])
}

fn details(bytes: &[u8]) -> ExecutableMetadata {
    let json = metadata(write(bytes).path()).expect("metadata");
    ExecutableMetadata::from_json(&json).expect("valid metadata")
}

const RED: [u8; 4] = [200, 10, 10, 255];
const GREEN: [u8; 4] = [10, 200, 10, 255];
const CLEAR: [u8; 4] = [0, 0, 0, 0];

#[test]
fn icon_is_the_largest_usable_image_of_the_first_group() {
    let png = |edge, color| encoded(edge, color, ImageFormat::Png);
    for (case, icons, groups, want) in [
        (
            "bitmap",
            vec![(1, icon_bitmap(16, RED)), (2, icon_bitmap(48, GREEN))],
            vec![group(&[(16, 1), (48, 2)])],
            Some((48, GREEN)),
        ),
        (
            "256 px PNG, stored as width 0",
            vec![(1, icon_bitmap(48, RED)), (2, png(256, GREEN))],
            vec![group(&[(48, 1), (0, 2)])],
            Some((256, GREEN)),
        ),
        (
            "broken and blank images are passed over",
            vec![
                (1, png(32, RED)),
                (2, b"junk".to_vec()),
                (3, png(64, CLEAR)),
            ],
            vec![group(&[(0, 2), (64, 3), (48, 9), (32, 1)])],
            Some((32, RED)),
        ),
        (
            "second group",
            vec![(1, png(32, RED)), (2, png(64, GREEN))],
            vec![group(&[(32, 1)]), group(&[(64, 2)])],
            Some((32, RED)),
        ),
        ("nothing usable", vec![], vec![group(&[(32, 1)])], None),
        ("no group", vec![(1, png(32, RED))], vec![], None),
    ] {
        let icons = icons.into_iter().map(|(id, bytes)| (3, id, bytes));
        let groups = groups.into_iter().zip(100..).map(|(g, id)| (14, id, g));
        let resources: Vec<Resource> = icons.chain(groups).collect();
        for pe32_plus in [false, true] {
            let file = write(&executable(pe32_plus, &resources));
            let shown = render(file.path(), 256).ok().map(|png| {
                let image = image::load_from_memory(&png).expect("PNG").into_rgba8();
                (image.width(), image.get_pixel(3, 3).0)
            });
            assert_eq!(shown, want, "{case}");
        }
    }
}

#[test]
fn details_come_from_the_headers_and_version_strings() {
    let version = version_resource(&[
        ("CompanyName", "Példa Kft."),
        ("FileDescription", "Árvíztűrő installer"),
        ("FileVersion", "3.2.1 (beta)"),
        ("OriginalFilename", "setup.exe"),
        ("ProductName", "Demo"),
    ]);
    assert_eq!(
        details(&executable(true, &[(16, 1, version)])),
        ExecutableMetadata {
            pe32_plus: true,
            machine: 0x8664,
            subsystem: 2,
            dll: false,
            built: Some(i64::from(LINKED)),
            product_name: Some("Demo".into()),
            file_description: Some("Árvíztűrő installer".into()),
            file_version: Some("3.2.1 (beta)".into()),
            company_name: Some("Példa Kft.".into()),
        }
    );

    let numbered = details(&executable(false, &[(16, 1, version_resource(&[]))]));
    assert_eq!(numbered.file_version.as_deref(), Some("3.2.1.0"));
    assert!(!numbered.pe32_plus && numbered.product_name.is_none());

    let mut dll = executable(true, &[]);
    put(&mut dll, 0x96, &0x2000_u16.to_le_bytes());
    let dll = details(&dll);
    assert!(dll.dll && dll.file_version.is_none());
}

#[test]
fn link_time_is_left_out_when_it_is_not_a_time() {
    let debug_directory = |kind: u32| {
        let mut bytes = executable(true, &[(1, 1, vec![0; 28])]);
        let entry = bytes.len() - 28;
        put(&mut bytes, entry + 12, &kind.to_le_bytes());
        let address = RESOURCES_ADDRESS + (entry - RESOURCES_OFFSET) as u32;
        put(
            &mut bytes,
            0x98 + 112 + 6 * 8,
            &[address.to_le_bytes(), 28_u32.to_le_bytes()].concat(),
        );
        bytes
    };
    let stamped = |stamp: u32| {
        let mut bytes = executable(true, &[]);
        put(&mut bytes, 0x88, &stamp.to_le_bytes());
        bytes
    };
    for (case, bytes, kept) in [
        ("PDB reference", debug_directory(2), true),
        ("reproducible build", debug_directory(16), false),
        ("zero", stamped(0), false),
        ("future", stamped(u32::MAX), false),
    ] {
        assert_eq!(details(&bytes).built.is_some(), kept, "{case}");
    }
}

#[test]
fn damaged_files_never_panic_or_read_as_programs() {
    for bytes in [
        &b""[..],
        b"MZ",
        b"#!/bin/sh\necho not a program\n",
        &[b"MZ".as_slice(), &[0xff; 200]].concat(),
    ] {
        let file = write(bytes);
        assert!(metadata(file.path()).is_err() && render(file.path(), 256).is_err());
    }

    let version = version_resource(&[("ProductName", "Demo")]);
    let icon = encoded(32, RED, ImageFormat::Png);
    let whole = executable(
        true,
        &[(3, 1, icon), (14, 1, group(&[(32, 1)])), (16, 1, version)],
    );
    for length in (0..whole.len()).step_by(7) {
        let file = write(&whole[..length]);
        let _ = (metadata(file.path()), render(file.path(), 256));
    }
    for offset in 0..whole.len() {
        let mut damaged = whole.clone();
        damaged[offset] = 0xff;
        let file = write(&damaged);
        let _ = (metadata(file.path()), render(file.path(), 256));
    }
}
