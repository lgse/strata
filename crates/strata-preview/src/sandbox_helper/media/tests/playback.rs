// SPDX-License-Identifier: MIT

use super::*;

fn encode_elem(path: &Path, fmt: &str, enc: &str) {
    let extra = match enc {
        "libx264" => "-x264-params threads=1:lookahead-threads=1",
        "libx265" => "-x265-params pools=none:frame-threads=1",
        _ => "",
    };
    ff(
        &format!(
            "-f lavfi -i testsrc2=size=64x48:rate=30:duration=2 -an -c:v {enc} -pix_fmt yuv420p -preset ultrafast -threads 1 {extra} -f {fmt}"
        ),
        path,
    );
}

fn block(frames: &[Frame], off: usize) -> &[u8] {
    let lead = media::AUDIO_LEAD_TICKS as usize;
    if off <= lead {
        &frames[0].samples[off * AUDIO_BYTES..(off + 1) * AUDIO_BYTES]
    } else {
        &frames[off - lead].samples
    }
}

#[test]
fn video_scaling_seeking_backpressure_raw_streams_vfr_and_gif_looping() {
    let dir = tempfile::tempdir().expect("dir");
    for (i, (src, sz, exp)) in [
        ("320x180", "520x800", (320, 180)),
        ("360x640", "320x480", (270, 480)),
    ]
    .into_iter()
    .enumerate()
    {
        let p = dir.path().join(format!("{i}.mkv"));
        fixture(&p, src, 60, 1, true);
        let (h, f, end) = decoded(&p, sz, 0);
        assert!(
            h.width == exp.0 && h.height == exp.1 && h.audio && f.len() == 30 && end == 1_000_000
        );
        assert!(f[0].pixels != f[20].pixels && f.iter().any(|x| audible(&x.samples)));
    }

    for (secs, audio, start) in [(35, true, 1049), (3600, false, 107850)] {
        let p = dir.path().join(format!("{secs}.mkv"));
        fixture(&p, "64x48", 1, secs, audio);
        let (h, f, end) = decoded(&p, "520x800", start);
        assert!(h.duration_us == u64::from(secs) * 1_000_000 && end == h.duration_us);
        assert!(f.len() == (secs * 30 - start) as usize && f[0].tick == start);
        if audio {
            assert!(f.iter().any(|x| audible(&x.samples)));
        }
        assert!(stream_sw(&p, "520x800", secs * 30, &mut Vec::new()).is_err());
    }
    assert_stops_on_close(&dir.path().join("35.mkv"));

    let size = MediaPreviewSize::new(520, 800);
    for (name, fmt, enc, mime) in [
        ("c.h264", "h264", "libx264", "video/h264"),
        ("c.hevc", "hevc", "libx265", "video/h265"),
    ] {
        let p = dir.path().join(name);
        encode_elem(&p, fmt, enc);
        let at30 = probe(&p, size, 30).expect("p30");
        assert!(at30.raw_video && at30.header.duration_us == media::MAX_DURATION_US);
        assert_seek(
            &cmd_args(&p, &at30, &Backend::Software, Track::Video),
            Some((false, "1.000000")),
        );
        let (h, f, end) = decoded(&p, "520x800", 0);
        assert!(h.raw_video && f.len() == 60 && end == 2_000_000);
        let (_, s, send) = decoded(&p, "520x800", 30);
        assert!(send == end && s.len() == 30 && s[0].pixels == f[30].pixels);
        let mut past = Vec::new();
        assert!(stream_sw(&p, "520x800", 90, &mut past).is_err() && past.is_empty());
        assert_eq!(
            crate::services::raw_video_stream_sample(
                &crate::services::read_head_sample(&p).expect("h")
            ),
            Some(mime)
        );
    }
    let disg = dir.path().join("disg.mp4");
    std::fs::copy(dir.path().join("c.h264"), &disg).expect("cp");
    assert!(probe(&disg, size, 0).expect("d").raw_video);
    let mp4 = dir.path().join("c.mp4");
    encode_elem(&mp4, "mp4", "libx264");
    let mi = probe(&mp4, size, 30).expect("mp4");
    assert!(!mi.raw_video && mi.header.duration_us == 2_000_000);
    assert_seek(
        &cmd_args(&mp4, &mi, &Backend::Software, Track::Video),
        Some((true, "1.000000")),
    );

    let vfr = dir.path().join("vfr.mkv");
    ff(
        "-f lavfi -i testsrc2=size=160x90:rate=60:duration=3 -itsoffset 0.3 -f lavfi -i sine=frequency=660:sample_rate=48000:duration=2.7 -vf select=if(lt(t\\,1)\\,1\\,not(mod(n\\,12))) -fps_mode vfr -c:v ffv1 -threads 1 -c:a pcm_s16le",
        &vfr,
    );
    let (_, vf, vend) = decoded(&vfr, "160x90", 0);
    assert!(vend == 3_000_000 && vf.len() == 90 && (0..8).all(|t| !audible(block(&vf, t))));
    assert!(
        audible(block(&vf, 10))
            && audible(block(&vf, 89))
            && !audible(&vf[89].samples)
            && vf[34].pixels == vf[35].pixels
    );
    let (_, vs, _) = decoded(&vfr, "160x90", 45);
    assert!(
        vs[0].tick == 45
            && audible(block(&vs, 0))
            && vf[44..=46].iter().any(|f| f.pixels == vs[0].pixels)
    );

    let (g1, g35) = (dir.path().join("loop.gif"), dir.path().join("long.gif"));
    ff(
        "-f lavfi -i testsrc2=size=64x48:rate=10:duration=1 -threads 1",
        &g1,
    );
    let (gh, gf, gend) = decoded(&g1, "160x90", 0);
    assert!(gh.duration_us == 30_000_000 && gf.len() == 900 && gend == 30_000_000);
    assert!(
        gf[0].pixels == gf[30].pixels
            && gf[0].pixels != gf[15].pixels
            && decoded(&g1, "160x90", 765).1[0].pixels == gf[15].pixels
    );
    ff(
        "-f lavfi -i testsrc2=size=64x48:rate=10:duration=35 -threads 1",
        &g35,
    );
    let (lh, lf, _) = decoded(&g35, "160x90", 0);
    assert!(
        lh.duration_us == 35_000_000 && lf[960].pixels == decoded(&g35, "160x90", 960).1[0].pixels
    );
}
