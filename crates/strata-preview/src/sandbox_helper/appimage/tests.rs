// SPDX-License-Identifier: MIT

use std::io::Cursor;

use super::{
    RootEntry, desktop_icon, dir_icon_candidates, embedded_image_offset, icon_name_candidates,
    render_icon, root_entries,
};

fn elf64(sections: &[(u32, u64, u64)], tail: &[u8]) -> Vec<u8> {
    let mut img = vec![0u8; 0x40];
    img[0..6].copy_from_slice(b"\x7fELF\x02\x01");
    img[0x28..0x30].copy_from_slice(&0x40u64.to_le_bytes());
    img[0x3a..0x3c].copy_from_slice(&64u16.to_le_bytes());
    img[0x3c..0x3e].copy_from_slice(&(sections.len() as u16).to_le_bytes());
    for &(k, o, s) in sections {
        let mut hdr = [0u8; 64];
        hdr[4..8].copy_from_slice(&k.to_le_bytes());
        hdr[24..32].copy_from_slice(&o.to_le_bytes());
        hdr[32..40].copy_from_slice(&s.to_le_bytes());
        img.extend_from_slice(&hdr);
    }
    for &(k, o, s) in sections {
        if k != 8 && (o + s) as usize > img.len() {
            img.resize((o + s) as usize, 0);
        }
    }
    img.extend_from_slice(tail);
    img
}

fn entry(name: &str, is_file: bool, link: Option<&str>) -> RootEntry {
    RootEntry {
        name: name.into(),
        is_file,
        symlink_target: link.map(str::to_owned),
    }
}

#[test]
fn elf_offsets_root_entries_icon_candidates_and_rendering() {
    let ok = elf64(
        &[(1, 0x40, 0x200), (8, 0x9000, 0x8000), (1, 0x240, 0x40)],
        b"hsqsrest",
    );
    assert_eq!(embedded_image_offset(&mut Cursor::new(ok)), Some(0x280));
    let mut trunc = elf64(&[(1, 0x40, 0x200)], b"hsqs");
    trunc.truncate(0x40);
    for bad in [
        elf64(&[(1, 0x40, 0x200)], b"nope"),
        b"#!/bin/sh".to_vec(),
        trunc,
    ] {
        assert_eq!(embedded_image_offset(&mut Cursor::new(bad)), None);
    }

    let mut be = vec![0u8; 0x90];
    be[0..6].copy_from_slice(b"\x7fELF\x01\x02");
    be[0x20..0x24].copy_from_slice(&0x34u32.to_be_bytes());
    be[0x2e..0x30].copy_from_slice(&40u16.to_be_bytes());
    be[0x30..0x32].copy_from_slice(&1u16.to_be_bytes());
    be[0x38..0x3c].copy_from_slice(&1u32.to_be_bytes());
    be[0x44..0x48].copy_from_slice(&0x80u32.to_be_bytes());
    be[0x48..0x4c].copy_from_slice(&0x10u32.to_be_bytes());
    be.extend_from_slice(b"hsqs");
    assert_eq!(embedded_image_offset(&mut Cursor::new(be)), Some(0x90));

    let entries = root_entries(
        "Parallel unsquashfs: Using 8 processors\n\
         drwxr-xr-x root/root 60 2026-06-28 12:07 squashfs-root\n\
         lrwxrwxrwx root/root 118 2026-06-28 12:05 squashfs-root/.DirIcon -> /build/KamehaDB.png\n\
         -rw-r--r-- root/root 65074 2026-06-28 12:05 squashfs-root/KamehaDB.png\n\
         -rw-r--r-- root/root 274 2026-06-28 12:05 squashfs-root/KamehaDB.desktop\n\
         -rw-r--r-- root/root 99 2026-06-28 12:05 squashfs-root/usr/share/icons/deep.png\n",
    );
    assert!(
        entries.len() == 3
            && !entries[0].is_file
            && entries[0].symlink_target.as_deref() == Some("/build/KamehaDB.png")
    );

    for (es, exp) in [
        (vec![entry(".DirIcon", true, None)], vec![".DirIcon"]),
        (
            vec![
                entry(".DirIcon", false, Some("/a/AppDir/K.png")),
                entry("K.png", true, None),
            ],
            vec!["K.png"],
        ),
        (
            vec![entry(".DirIcon", false, Some("usr/share/icons/a.png"))],
            vec!["usr/share/icons/a.png"],
        ),
        (
            vec![entry(".DirIcon", false, Some("/build/gone.png"))],
            vec![],
        ),
    ] {
        assert_eq!(dir_icon_candidates(&es), exp);
    }

    assert_eq!(
        desktop_icon(b"[Desktop Entry]\nName=K\nIcon=kamehadb\n").as_deref(),
        Some("kamehadb")
    );
    assert_eq!(desktop_icon(b"[Desktop Entry]\nName=X\n"), None);
    let root = [
        entry("KamehaDB.png", true, None),
        entry("kamehadb.txt", true, None),
    ];
    assert_eq!(icon_name_candidates(&root, "kamehadb"), ["KamehaDB.png"]);
    assert_eq!(
        icon_name_candidates(&root, "icons/app.png"),
        ["icons/app.png"]
    );

    let mut png = Vec::new();
    image::RgbaImage::from_pixel(16, 16, image::Rgba([0x33, 0x66, 0x99, 0xff]))
        .write_to(&mut Cursor::new(&mut png), image::ImageFormat::Png)
        .expect("png");
    let svg = br##"<svg xmlns="http://www.w3.org/2000/svg" width="32" height="32"><rect width="32" height="32" fill="#336699"/></svg>"##;
    assert_eq!(
        crate::sandbox::png_dimensions(&render_icon(&png, 256).expect("p")),
        Some((16, 16))
    );
    assert_eq!(
        crate::sandbox::png_dimensions(&render_icon(svg, 256).expect("s")),
        Some((32, 32))
    );
    assert!(render_icon(b"not an icon", 256).is_err());
}
