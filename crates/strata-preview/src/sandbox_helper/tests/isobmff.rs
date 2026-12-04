// SPDX-License-Identifier: MIT

use std::io::{self, Read, Seek, SeekFrom, Write};

use crate::sandbox_helper::{image_dimensions, isobmff, render_raw};

fn bx(kind: &[u8; 4], data: &[u8]) -> Vec<u8> {
    [&((data.len() + 8) as u32).to_be_bytes()[..], kind, data].concat()
}

fn ext_bx(kind: &[u8; 4], size: u64) -> Vec<u8> {
    [&1_u32.to_be_bytes()[..], kind, &size.to_be_bytes()].concat()
}

fn ispe(w: u32, h: u32) -> Vec<u8> {
    bx(
        b"ispe",
        &[[0; 4].as_slice(), &w.to_be_bytes(), &h.to_be_bytes()].concat(),
    )
}

fn meta_box(pitm: &[u8], props: &[u8], assoc: &[u8]) -> Vec<u8> {
    [
        vec![0; 4],
        bx(b"pitm", pitm),
        bx(b"iprp", &[bx(b"ipco", props), bx(b"ipma", assoc)].concat()),
    ]
    .concat()
}

fn container(meta: &[u8]) -> Vec<u8> {
    [bx(b"ftyp", b"mif1\0\0\0\0avif"), bx(b"meta", meta)].concat()
}

fn img_meta(w: u32, h: u32, rot: u8) -> Vec<u8> {
    meta_box(
        &[0, 0, 0, 0, 0, 42],
        &[ispe(32, 24), ispe(w, h), bx(b"irot", &[rot])].concat(),
        &[0, 0, 0, 0, 0, 0, 0, 2, 0, 1, 1, 1, 0, 42, 2, 0x82, 3],
    )
}

fn dims(bytes: &[u8]) -> Option<(i32, i32)> {
    isobmff::dimensions(&mut io::Cursor::new(bytes))
}

struct ReadCounter<R> {
    src: R,
    bytes: usize,
}
impl<R: Read> Read for ReadCounter<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = self.src.read(buf)?;
        self.bytes += n;
        Ok(n)
    }
}
impl<R: Seek> Seek for ReadCounter<R> {
    fn seek(&mut self, pos: SeekFrom) -> io::Result<u64> {
        self.src.seek(pos)
    }
}

#[test]
fn isobmff_reads_brands_rotations_widths_and_bounds_malformed_or_sparse_boxes() {
    let dir = tempfile::tempdir().expect("dir");
    let path = dir.path().join("h.img");
    for (brand, rot, exp) in [
        (b"avif", 0, (4000, 3000)),
        (b"heic", 1, (3000, 4000)),
        (b"mif1", 2, (4000, 3000)),
    ] {
        let mut b = container(&img_meta(4000, 3000, rot));
        b[16..20].copy_from_slice(brand);
        std::fs::write(&path, b).expect("w");
        assert_eq!(image_dimensions(&path), Some(exp));
    }

    for flags in [0_u32, 1, 0x0100_0000, 0x0100_0001] {
        let (wide_id, wide_idx) = (flags >> 24 != 0, flags & 1 != 0);
        let prim = if wide_id {
            70_000_u32.to_be_bytes().to_vec()
        } else {
            42_u16.to_be_bytes().to_vec()
        };
        let pitm = [&[u8::from(wide_id), 0, 0, 0][..], &prim].concat();
        let idx: u16 = if wide_idx { 130 } else { 1 };
        let mut props = Vec::new();
        for _ in 1..idx {
            props.extend(bx(b"free", &[]));
        }
        props.extend(ispe(2400, 1600));
        let mut assoc = [&flags.to_be_bytes()[..], &1_u32.to_be_bytes(), &prim, &[2]].concat();
        if wide_idx {
            assoc.extend(&0_u16.to_be_bytes());
            assoc.extend(&(0x8000 | idx).to_be_bytes());
        } else {
            assoc.extend(&[0, 0x80 | idx as u8]);
        }
        assert_eq!(
            dims(&container(&meta_box(&pitm, &props, &assoc))),
            Some((2400, 1600))
        );
    }

    let m = img_meta(1200, 800, 1);
    let ext = [ext_bx(b"meta", m.len() as u64 + 16), m.clone()].concat();
    let mut eof = bx(b"meta", &m);
    eof[..4].fill(0);
    let ftyp = bx(b"ftyp", b"avif\0\0\0\0mif1");
    for mb in [ext, eof] {
        assert_eq!(dims(&[ftyp.as_slice(), &mb].concat()), Some((800, 1200)));
    }

    let valid = container(&img_meta(4000, 3000, 0));
    for end in [0, 16, valid.len() - 1] {
        assert!(dims(&valid[..end]).is_none());
    }
    for (w, h, r) in [(0, 3000, 0), (u32::MAX, 3000, 0), (4000, 3000, 4)] {
        assert!(dims(&container(&img_meta(w, h, r))).is_none());
    }
    let props = [ispe(4000, 3000), bx(b"clap", &[0; 32])].concat();
    for assoc in [
        vec![0, 0, 0, 0, 0, 0, 0, 1, 0, 1, 1, 1],
        vec![0, 0, 0, 0, 0, 0, 0, 1, 0, 42, 2, 1, 2],
        vec![0, 0, 0, 0, 0, 0, 0, 1, 0, 42, 2, 1, 1],
        vec![2, 0, 0, 0, 0, 0, 0, 1, 0, 42, 1, 1],
    ] {
        assert!(dims(&container(&meta_box(&[0, 0, 0, 0, 0, 42], &props, &assoc))).is_none());
    }
    for sz in [2, u64::MAX] {
        assert!(dims(&[ftyp.as_slice(), &ext_bx(b"meta", sz)].concat()).is_none());
    }

    let mut sparse = tempfile::tempfile().expect("t");
    let mdat = 3 * 1024 * 1024 * 1024;
    sparse.write_all(&ftyp).expect("w");
    sparse.write_all(&ext_bx(b"mdat", mdat)).expect("w");
    sparse
        .seek(SeekFrom::Start(ftyp.len() as u64 + mdat))
        .expect("s");
    sparse
        .write_all(&bx(b"meta", &img_meta(4000, 3000, 0)))
        .expect("w");
    let mut rc = ReadCounter {
        src: sparse,
        bytes: 0,
    };
    assert!(isobmff::dimensions(&mut rc) == Some((4000, 3000)) && rc.bytes < 1024);

    let mut huge = tempfile::tempfile().expect("t");
    huge.write_all(&ftyp).expect("w");
    huge.write_all(&ext_bx(b"meta", 8 * 1024 * 1024))
        .expect("w");
    huge.set_len(8 * 1024 * 1024 + ftyp.len() as u64)
        .expect("l");
    let mut rc = ReadCounter {
        src: huge,
        bytes: 0,
    };
    assert!(isobmff::dimensions(&mut rc).is_none() && rc.bytes < 1024);

    let avif = dir.path().join("big.avif");
    std::fs::write(&avif, container(&img_meta(20_000, 20_000, 0))).expect("w");
    assert!(
        render_raw(&avif, 800)
            .expect_err("cap")
            .contains("decoded frame budget")
    );
}
