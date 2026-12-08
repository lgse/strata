// SPDX-License-Identifier: MIT

use fontique::{Blob, Collection, CollectionOptions, FontInfoOverride};
use strata_kit::fonts::{FAMILY, JETBRAINS_MONO};

use super::*;

/// A font file holding only a character map that gives each of `chars` its own glyph.
fn font_mapping(chars: &str) -> Vec<u8> {
    let mut codes: Vec<u32> = chars.chars().map(u32::from).collect();
    codes.sort_unstable();
    codes.dedup();
    let groups = u32::try_from(codes.len()).unwrap();

    let mut cmap = Vec::new();
    cmap.extend([0u16, 1, 3, 10].iter().flat_map(|v| v.to_be_bytes()));
    cmap.extend(12u32.to_be_bytes());
    cmap.extend([12u16, 0].iter().flat_map(|v| v.to_be_bytes()));
    cmap.extend([16 + 12 * groups, 0, groups].map(u32::to_be_bytes).concat());
    for (code, glyph) in codes.iter().zip(1u32..) {
        cmap.extend([*code, *code, glyph].map(u32::to_be_bytes).concat());
    }
    let name = [0u8, 0, 0, 0, 0, 6];

    let mut file = Vec::new();
    file.extend(0x0001_0000u32.to_be_bytes());
    file.extend([2u16, 32, 1, 0].iter().flat_map(|v| v.to_be_bytes()));
    let mut offset = 12 + 2 * 16;
    for (tag, table) in [(b"cmap", cmap.as_slice()), (b"name", name.as_slice())] {
        let length = u32::try_from(table.len()).unwrap();
        file.extend(tag);
        file.extend([0, offset, length].map(u32::to_be_bytes).concat());
        offset += length;
    }
    file.extend(cmap);
    file.extend(name);
    file
}

fn probe_over(fonts: &[(&str, Vec<u8>)]) -> Probe {
    let mut collection = Collection::new(CollectionOptions {
        shared: false,
        system_fonts: false,
    });
    for (family, data) in fonts {
        let registered = collection.register_fonts(
            Blob::from(data.clone()),
            Some(FontInfoOverride {
                family_name: Some(family),
                ..FontInfoOverride::default()
            }),
        );
        assert_eq!(registered.len(), 1, "{family} registers");
    }
    Probe::over(collection)
}

#[test]
fn picker_leaves_out_families_that_draw_only_some_letters() {
    let mut probe = probe_over(&[
        (FAMILY, JETBRAINS_MONO.to_vec()),
        ("Logo", font_mapping("omarchy\u{e900}")),
        (
            "Capitals",
            font_mapping("ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789"),
        ),
        ("Thai", font_mapping("\u{e01}\u{e02}\u{e04}0123456789")),
        ("Emoji", font_mapping("\u{1f600}\u{1f601}")),
    ]);

    let offered = probe
        .choices(["Logo", "Thai", "Not Installed", "Capitals", FAMILY, "Emoji"].map(str::to_owned));

    assert_eq!(offered, ["Emoji", FAMILY, "Not Installed", "Thai"]);
}
