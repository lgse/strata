// SPDX-License-Identifier: MIT

use super::*;
use resvg::tiny_skia::{Color, Pixmap};
use std::io::Write;

fn png() -> Vec<u8> {
    let mut img = Pixmap::new(512, 512).expect("pm");
    img.fill(Color::from_rgba8(255, 0, 0, 255));
    img.encode_png().expect("png")
}

fn pkg(path: &Path, fmt: ModelFormat, thumbs: &[Vec<u8>]) {
    let mut z = zip::ZipWriter::new(fs::File::create(path).expect("zip"));
    let opt = zip::write::SimpleFileOptions::default();
    for m in ["3D/3dmodel.model", "3D/Objects/part.model"] {
        z.start_file(m, opt).expect("m");
        z.write_all(b"geometry must never be parsed").expect("g");
    }
    for (i, b) in thumbs.iter().enumerate() {
        let n = if fmt == ModelFormat::FreeCad {
            "thumbnails/Thumbnail.png".into()
        } else {
            format!("Metadata/{i}-thumbnail.png")
        };
        z.start_file(n, opt).expect("t");
        z.write_all(b).expect("b");
    }
    z.finish().expect("f");
}

#[test]
fn embedded_thumbnails_handle_corrupt_uncompressed_ambiguous_and_budget_limits() {
    let dir = tempfile::tempdir().expect("dir");
    let p = dir.path().join("extensionless-target");
    let ok = png();

    for cands in [vec![ok.clone()], vec![b"corrupt".to_vec(), ok.clone()]] {
        pkg(&p, ModelFormat::ThreeMf, &cands);
        let img = thumbnail(&p, ModelFormat::ThreeMf, 256, 256, &|_| {}).expect("emb");
        let (w, h) = crate::sandbox::png_dimensions(&img).expect("d");
        assert!(
            w <= 256
                && h <= 256
                && Pixmap::decode_png(&img)
                    .expect("p")
                    .pixel(0, 0)
                    .expect("x")
                    .red()
                    == 255
        );
    }

    pkg(&p, ModelFormat::ThreeMf, &[ok.clone(), ok.clone()]);
    let mut ar = zip::ZipArchive::new(fs::File::open(&p).expect("o")).expect("z");
    let offs: Vec<_> = [0, 2]
        .into_iter()
        .map(|i| {
            let f = ar.by_index_raw(i).expect("r");
            (
                f.header_start() as usize + 8,
                f.central_header_start() as usize + 10,
            )
        })
        .collect();
    drop(ar);
    let mut bytes = fs::read(&p).expect("r");
    for (l, c) in offs {
        bytes[l..l + 2].copy_from_slice(&0xfffeu16.to_le_bytes());
        bytes[c..c + 2].copy_from_slice(&0xfffeu16.to_le_bytes());
    }
    fs::write(&p, bytes).expect("w");
    assert!(thumbnail(&p, ModelFormat::ThreeMf, 256, 256, &|_| {}).is_ok());

    for bad in [
        vec![],
        vec![b"corrupt".to_vec()],
        vec![ok.clone(), ok.clone()],
    ] {
        pkg(&p, ModelFormat::ThreeMf, &bad);
        assert!(
            thumbnail(&p, ModelFormat::ThreeMf, 256, 256, &|_| {})
                .expect_err("e")
                .contains("no unambiguous usable")
        );
    }
    pkg(&p, ModelFormat::FreeCad, &[ok]);
    assert!(thumbnail(&p, ModelFormat::FreeCad, 256, 256, &|_| {}).is_ok());
    pkg(&p, ModelFormat::FreeCad, &[]);
    assert!(
        thumbnail(&p, ModelFormat::FreeCad, 256, 256, &|_| {})
            .expect_err("e")
            .contains("no usable embedded thumbnail")
    );

    pkg(
        &p,
        ModelFormat::ThreeMf,
        &vec![b"bad".to_vec(); MAX_THUMBNAIL_CANDIDATES + 1],
    );
    assert!(
        Package::open(&p, ModelFormat::ThreeMf)
            .err()
            .expect("c")
            .contains("candidate limit")
    );

    let sized_png = |dim: u32| {
        let mut b = png();
        b[16..20].copy_from_slice(&dim.to_be_bytes());
        b[20..24].copy_from_slice(&dim.to_be_bytes());
        b
    };
    for cands in [
        vec![sized_png(u32::MAX), png()],
        vec![vec![0; MAX_THUMBNAIL_BYTES as usize + 1], png()],
    ] {
        pkg(&p, ModelFormat::ThreeMf, &cands);
        assert!(thumbnail(&p, ModelFormat::ThreeMf, 256, 256, &|_| {}).is_ok());
    }
    let mut over_bytes = vec![vec![0; MAX_THUMBNAIL_BYTES as usize]; 4];
    over_bytes.push(png());
    for (cands, msg) in [
        (vec![sized_png(4096), png()], "pixel budget"),
        (over_bytes, "byte budget"),
    ] {
        pkg(&p, ModelFormat::ThreeMf, &cands);
        assert!(
            thumbnail(&p, ModelFormat::ThreeMf, 256, 256, &|_| {})
                .expect_err("e")
                .contains(msg)
        );
    }
}
