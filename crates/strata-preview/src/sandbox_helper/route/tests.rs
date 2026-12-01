// SPDX-License-Identifier: MIT

use super::*;

fn append_crc(b: &mut Vec<u8>) {
    let mut crc = 0u16;
    for &x in b.iter() {
        crc ^= u16::from(x);
        for _ in 0..8 {
            crc = if crc & 1 != 0 {
                (crc >> 1) ^ 0xa001
            } else {
                crc >> 1
            };
        }
    }
    b.extend(crc.to_le_bytes());
}

fn fit_bytes() -> Vec<u8> {
    let mut data = vec![
        0x40, 0, 0, 20, 0, 4, 0, 4, 0x85, 1, 4, 0x85, 2, 2, 0x84, 78, 4, 0x86,
    ];
    for (lat, lon, alt, enh) in [
        (0i32, 0i32, 2500u16, 2475u32),
        (0, 11930, 2600, u32::MAX),
        (i32::MAX, i32::MAX, u16::MAX, u32::MAX),
        (10000, 10000, u16::MAX, u32::MAX),
    ] {
        data.push(0);
        data.extend(lat.to_le_bytes());
        data.extend(lon.to_le_bytes());
        data.extend(alt.to_le_bytes());
        data.extend(enh.to_le_bytes());
    }
    let mut b = [
        vec![12, 0x20, 0, 0],
        (data.len() as u32).to_le_bytes().to_vec(),
        b".FIT".to_vec(),
        data,
    ]
    .concat();
    append_crc(&mut b);
    b
}

fn draw(bytes: &[u8], fmt: RouteFormat) -> RoutePreview {
    render::draw(&parse(bytes, fmt).expect("parse"), ModelPalette::default()).expect("draw")
}

#[test]
fn gpx_kml_fit_parsing_limits_projection_and_validation() {
    let gpx = parse(br#"<gpx><trk><trkseg><trkpt lat="0" lon="0"><ele>-5</ele></trkpt><trkpt lat="0" lon="0.001"><ele>0</ele></trkpt><trkpt lat="NaN" lon="0"/><trkpt lat="1" lon="1"/></trkseg><trkseg><trkpt lat="2" lon="2"/></trkseg></trk></gpx>"#, RouteFormat::Gpx).expect("gpx");
    assert_eq!(
        gpx.segments.iter().map(Vec::len).collect::<Vec<_>>(),
        [2, 1, 1]
    );
    let p = render::draw(&gpx, ModelPalette::default()).expect("draw");
    assert!((p.distance_m - 111.195).abs() < 0.01 && p.elevation == Some([-5.0, 0.0]));
    assert!(RoutePreview::from_json(&serde_json::to_vec(&p).expect("json")).is_ok());

    let dl = draw(
        br#"<gpx><rte><rtept lat="0" lon="179.999"/><rtept lat="0" lon="-179.999"/></rte></gpx>"#,
        RouteFormat::Gpx,
    );
    assert!((dl.distance_m - 222.39).abs() < 0.1);
    let ext = br#"<gpx><wpt lat="1" lon="2"><ele>12</ele><extensions><wpt><ele>900</ele></wpt></extensions></wpt></gpx>"#;
    assert_eq!(
        parse(ext, RouteFormat::Gpx).expect("e").segments[0][0].elevation,
        Some(12.0)
    );
    let deep = format!("<gpx>{}{}</gpx>", "<x>".repeat(65), "</x>".repeat(65));
    for bad in [
        "<gpx><trk>",
        "<!DOCTYPE gpx><gpx/>",
        "<gpx/><gpx/>",
        deep.as_str(),
    ] {
        assert!(parse(bad.as_bytes(), RouteFormat::Gpx).is_err());
    }

    let kml = parse(br#"<kml xmlns:gx="http://www.google.com/kml/ext/2.2"><Document><Placemark><MultiGeometry><LineString><altitudeMode>absolute</altitudeMode><coordinates>0,0,10 0.001,0,20</coordinates></LineString><LineString><coordinates>1,1,100 2,2,200</coordinates></LineString><gx:Track><altitudeMode>absolute</altitudeMode><gx:coord>3 3 30</gx:coord><gx:coord/><gx:coord>4 4 40</gx:coord></gx:Track></MultiGeometry></Placemark></Document></kml>"#, RouteFormat::Kml).expect("kml");
    assert!(
        kml.segments.iter().map(Vec::len).eq([2, 2, 1, 1])
            && kml.segments[0][0].elevation == Some(10.0)
            && kml.segments[1][0].elevation.is_none()
    );
    let mt = br#"<kml xmlns:gx="http://www.google.com/kml/ext/2.2"><Placemark><gx:MultiTrack><gx:Track><when>2026-10-24T10:00:00+01:00</when><when>2026-10-24T10:00:30Z</when><gx:coord>0 0 10</gx:coord><gx:coord>0.01 0 20</gx:coord></gx:Track><altitudeMode>absolute</altitudeMode></gx:MultiTrack></Placemark></kml>"#;
    let mp = draw(mt, RouteFormat::Kml);
    assert!(mp.elevation == Some([10.0, 20.0]) && mp.duration_seconds == Some(3630));

    let fb = fit_bytes();
    let fr = parse(&fb, RouteFormat::Fit).expect("fit");
    assert!(
        fr.segments.iter().map(Vec::len).eq([2, 1])
            && fr.segments[0][0].elevation == Some(-5.0)
            && fr.segments[0][1].elevation == Some(20.0)
    );
    let hex = "0c2034083c0000002e4649544000000000010001000004410000140003fd04860004850104850180b4f43f0000000000000000410000140002000485010485a1000000009a2e0000";
    let mut comp: Vec<_> = (0..hex.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).expect("h"))
        .collect();
    append_crc(&mut comp);
    assert_eq!(
        parse(&comp, RouteFormat::Fit)
            .expect("comp")
            .duration_seconds(),
        Some(1)
    );
    let mut dmg = fb.clone();
    dmg[32] ^= 1;
    for bad in [&fb[..0], &fb[..fb.len() - 1], &dmg] {
        assert!(parse(bad, RouteFormat::Fit).is_err());
    }

    let mut full = Route::default();
    let pt = Point {
        lat: 0.0,
        lon: 0.0,
        elevation: None,
    };
    for _ in 0..MAX_ROUTE_POINTS {
        full.push(Some(pt)).expect("ok");
    }
    full.split();
    assert!(full.push(Some(pt)).is_err());

    let mut r = Route::default();
    for d in [0.0, 0.001] {
        r.push(Some(Point {
            lat: d,
            lon: 179.999 + d,
            elevation: None,
        }))
        .expect("p");
    }
    let t = geometry::prepare(&r);
    let ([x0, y0], [x1, y1]) = (t.samples[0].position, t.samples[1].position);
    assert!(x1 > x0 && ((y1 - y0) / (x1 - x0) + 1.0).abs() < 0.0001);

    let tiny = resvg::tiny_skia::Pixmap::new(1, 1)
        .expect("p")
        .encode_png()
        .expect("png");
    for c in 0..4 {
        let mut bad = p.clone();
        match c {
            0 => bad.samples[0].position[0] = -1.0,
            1 => bad.samples[0].starts_segment = false,
            2 => bad.png = tiny.clone(),
            _ => bad.distance_m = -1.0,
        }
        assert!(RoutePreview::from_json(&serde_json::to_vec(&bad).expect("j")).is_err());
    }
}
