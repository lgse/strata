// SPDX-License-Identifier: MIT

use super::*;
use std::io::Write;

const UNIT_3MF: &[u8] = br#"<model><resources><object id="1"><mesh><vertices><vertex x="0" y="0" z="0"/><vertex x="1" y="0" z="0"/><vertex x="0" y="1" z="0"/></vertices><triangles><triangle v1="0" v2="1" v3="2"/></triangles></mesh></object></resources><build><item objectid="1"/></build></model>"#;
const OPT: &str = "200x200:00ff00:101010";

fn render(input: &Path, val: &str) -> Result<Vec<u8>, String> {
    let fmt = ModelFormat::for_name(input.as_os_str()).expect("fmt");
    render_reporting(input, &format!("{}:{val}", fmt.argument()), &|_| {}).map(|r| r.png)
}

fn red_png() -> Vec<u8> {
    let mut px = Pixmap::new(8, 8).expect("px");
    px.fill(Color::from_rgba8(255, 0, 0, 255));
    px.encode_png().expect("png")
}

fn write_zip(path: &Path, entries: &[(&str, &[u8])]) {
    let mut z = zip::ZipWriter::new(fs::File::create(path).expect("z"));
    for (n, b) in entries {
        z.start_file(*n, zip::write::SimpleFileOptions::default())
            .expect("f");
        z.write_all(b).expect("w");
    }
    z.finish().expect("fin");
}

#[test]
fn stl_cameras_progress_surfaces_and_budgets() {
    let dir = tempfile::tempdir().expect("dir");
    let path = dir.path().join("m.stl");
    fs::write(&path, "solid s\nvertex 0 0 0\nvertex 4 0 0\nvertex 0 2 1\nvertex 0 0 0\nvertex 0 2 1\nvertex 1 1 3\nendsolid").expect("w");

    let stages = std::cell::RefCell::new(Vec::new());
    let fl = render_reporting(&path, &format!("stl:{OPT}:front-left"), &|s| {
        stages.borrow_mut().push(s)
    })
    .expect("fl");
    let br = render_reporting(&path, &format!("stl:{OPT}:back-right"), &|_| {}).expect("br");
    assert!(
        fl.png != br.png
            && fl.mesh.expect("m").triangles == 2
            && render(&path, &format!("{OPT}:bad")).is_err()
    );
    assert_eq!(
        *stages.borrow(),
        [
            ModelPreviewStage::Reading,
            ModelPreviewStage::Rendering { triangles: 2 },
            ModelPreviewStage::Finishing
        ]
    );

    let trans =
        Pixmap::decode_png(&render(&path, "256x256:cccccc:transparent").expect("t")).expect("p");
    let opaq = Pixmap::decode_png(&render(&path, "256x256:cccccc:202024").expect("o")).expect("p");
    assert!(
        trans.pixels().iter().any(|p| p.alpha() == 0)
            && opaq.pixels().iter().all(|p| p.alpha() == 255)
    );

    let mut bin = vec![0; 134];
    bin[..5].copy_from_slice(b"solid");
    bin[80..84].copy_from_slice(&1u32.to_le_bytes());
    bin[108..112].copy_from_slice(&1.0f32.to_le_bytes());
    bin[124..128].copy_from_slice(&1.0f32.to_le_bytes());
    assert_eq!(stl(&bin).expect("bin").1, ModelEncoding::BinaryStl);
    assert!(stl(b"solid s\nvertex 0 0 0\nvertex NaN 0 0\nvertex 0 1 0\nendsolid").is_err());
    let mut trunc = [0; 84];
    trunc[80..84].copy_from_slice(&2u32.to_le_bytes());
    assert!(stl(&trunc).is_err());
    let mut over = vec![0; 84 + 2_000_001 * 50];
    over[80..84].copy_from_slice(&2_000_001u32.to_le_bytes());
    assert!(stl(&over).expect_err("cap").contains("2 million triangle"));
}

#[test]
fn three_mf_relationships_multipart_fanout_and_raster_budget() {
    let xform = br#"<model><resources><object id="1"><mesh><vertices><vertex x="0" y="0" z="0"/><vertex x="1" y="0" z="0"/><vertex x="0" y="1" z="0"/></vertices><triangles><triangle v1="0" v2="1" v3="2"/></triangles></mesh></object><object id="2"><components><component objectid="1" transform="1 0 0 0 1 0 0 0 1 10 0 0"/></components></object></resources><build><item objectid="2" transform="1 0 0 0 1 0 0 0 1 0 5 0"/></build></model>"#;
    assert_eq!(
        triangles_3mf(xform).expect("xf"),
        vec![[[10., 5., 0.], [11., 5., 0.], [10., 6., 0.]]]
    );
    assert!(triangles_3mf(br#"<model><resources><object id="1"><components><component objectid="1"/></components></object></resources><build><item objectid="1"/></build></model>"#).is_err());
    assert!(
        triangles_3mf(b"<model><build><item objectid=\"1\"/></build></model>")
            .expect_err("miss")
            .contains("missing")
    );

    for (rep, msg) in [
        (
            MAX_MODEL_COMPONENT_REFERENCES + 1,
            "3MF component reference limit exceeded",
        ),
        (
            MAX_MODEL_COMPONENT_REFERENCES / 2,
            "3MF component expansion limit exceeded",
        ),
    ] {
        let xml = format!(
            "<model><resources><object id=\"1\"><components>{}</components></object></resources><build><item objectid=\"1\"/></build></model>",
            "<component objectid=\"1\"/>".repeat(rep)
        );
        assert_eq!(triangles_3mf(xml.as_bytes()).expect_err("fan"), msg);
    }

    let dir = tempfile::tempdir().expect("dir");
    let thumb = red_png();
    let mp = dir.path().join("a.3mf");
    write_zip(
        &mp,
        &[
            ("3D/Objects/p.model", b"x"),
            ("3D/3dmodel.model", b"x"),
            ("Metadata/0-thumbnail.png", &thumb),
        ],
    );
    assert!(render(&mp, OPT).is_ok());
    write_zip(
        &mp,
        &[("3D/Objects/p.model", b"x"), ("3D/3dmodel.model", b"x")],
    );
    assert_eq!(
        render(&mp, OPT).expect_err("mp"),
        "Multipart model detected. Unable to render preview."
    );

    let rels = br#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="m" Type="http://schemas.microsoft.com/3dmanufacturing/2013/01/3dmodel" Target="/Models/r.model"/><Relationship Id="t" Type="http://schemas.microsoft.com/3dmanufacturing/2013/01/metadata/thumbnail" Target="/Metadata/p.png"/></Relationships>"#;
    let rel = dir.path().join("rel.3mf");
    write_zip(&rel, &[("_rels/.rels", rels), ("Models/r.model", UNIT_3MF)]);
    let g = render(&rel, OPT).expect("g");
    write_zip(
        &rel,
        &[
            ("3D/3dmodel.model", UNIT_3MF),
            ("Metadata/thumbnail.png", &thumb),
        ],
    );
    let emb = render(&rel, OPT).expect("e");
    write_zip(
        &rel,
        &[
            ("3D/3dmodel.model", UNIT_3MF),
            ("Metadata/thumbnail.png", b"bad"),
        ],
    );
    let sh = render(&rel, OPT).expect("s");
    assert!(emb != sh && g == sh && sh != render(&rel, "200x200:0000ff:101010").expect("c"));

    let faces = vec![[[0., 0., 0.], [1., 0., 0.], [0., 1., 0.]]; 1000];
    let stages = std::cell::RefCell::new(Vec::new());
    let shading = Shading {
        width: 800,
        height: 800,
        accent: [255; 3],
        surface: [0, 0, 0, 255],
        view: ModelView::default(),
    };
    let err = shade::shade_within(&faces, &shading, 1_000_000, &|st| {
        stages.borrow_mut().push(st)
    })
    .expect_err("cap");
    assert!(
        err.contains("rendering limit") && !stages.borrow().contains(&ModelPreviewStage::Finishing)
    );
}

#[test]
fn threemf_deep_nesting_is_rejected() {
    let xml = "<a>".repeat(1_000);
    assert_eq!(
        triangles_3mf(xml.as_bytes()).expect_err("deep"),
        "3MF XML nesting limit exceeded"
    );
    let at_limit = format!("{}<object id=\"1\"></object>", "<a>".repeat(31));
    assert_ne!(
        triangles_3mf(at_limit.as_bytes()).expect_err("at limit"),
        "3MF XML nesting limit exceeded"
    );
    let over_limit = format!("{}<object id=\"1\"></object>", "<a>".repeat(32));
    assert_eq!(
        triangles_3mf(over_limit.as_bytes()).expect_err("over limit"),
        "3MF XML nesting limit exceeded"
    );
}
