// SPDX-License-Identifier: MIT

use super::*;

fn hdr(path: &Path, audio_only: bool) -> (Header, Cursor<Vec<u8>>) {
    let mut b = Vec::new();
    stream(
        path,
        "520x800",
        MediaPreviewBackend::Software,
        0,
        Known::Probe { audio_only },
        &mut b,
    )
    .expect("stream");
    let mut r = Cursor::new(b);
    let h = Header::read(&mut r, MediaPreviewSize::new(520, 800), 0).expect("hdr");
    (h, r)
}

fn assert_artwork_skipped(path: &Path) {
    let (h, mut r) = hdr(path, true);
    assert!(h.audio && h.width == 0 && h.height == 0);
    assert!(
        matches!(Decoder::new(h).read(&mut r).expect("f"), Packet::Frame(f) if f.pixels.is_empty())
    );
}

#[test]
fn audio_playback_cover_art_tags_peaks_ogg_and_storyboards() {
    let dir = tempfile::tempdir().expect("dir");
    let (flac, blue, red) = (
        dir.path().join("t.flac"),
        dir.path().join("b.png"),
        dir.path().join("r.png"),
    );
    ff("-f lavfi -i sine=frequency=660:duration=1", &flac);
    ff("-f lavfi -i color=c=blue:size=1000x600 -frames:v 1", &blue);
    ff("-f lavfi -i color=c=red:size=64x48 -frames:v 1", &red);

    let mp3 = dir.path().join("tagged.mp3");
    let bs = blue.to_str().expect("b");
    let mut args: Vec<_> = format!("-f lavfi -i sine=frequency=440:duration=2 -i {bs} -map 0:a -map 1:v -c:a libmp3lame -c:v png -disposition:v attached_pic -metadata artist=Layers -metadata track=3/12").split_whitespace().map(str::to_owned).collect();
    args.extend(["-metadata".into(), "title=Night Drive".into()]);
    let refs: Vec<_> = args.iter().map(String::as_str).collect();
    ffmpeg(&refs, &mp3);
    assert!(
        probe(&mp3, MediaPreviewSize::new(520, 800), 0)
            .expect("p")
            .cover
    );
    let (h, frames, _) = decoded(&mp3, "520x800", 0);
    assert!(h.audio && h.width > 0 && frames[0].pixels[2] > frames[0].pixels[0]);
    let (_, sought, _) = decoded(&mp3, "520x800", 15);
    assert!(sought[0].pixels == frames[0].pixels && sought.iter().any(|f| audible(&f.samples)));
    assert_artwork_skipped(&mp3);

    let png = cover(&mp3, 800).expect("cov");
    assert_eq!(crate::sandbox::png_dimensions(&png), Some((800, 480)));
    let multi = dir.path().join("multi.mp3");
    let mut margs: Vec<_> = format!("-i {} -i {} -i {bs} -map 0:a -map 1:v -map 2:v -c:a libmp3lame -c:v copy -disposition:v attached_pic", flac.display(), red.display()).split_whitespace().map(str::to_owned).collect();
    margs.extend([
        "-metadata:s:v:0".into(),
        "comment=Cover (back)".into(),
        "-metadata:s:v:1".into(),
        "comment=Cover (front)".into(),
    ]);
    let mrefs: Vec<_> = margs.iter().map(String::as_str).collect();
    ffmpeg(&mrefs, &multi);
    assert!(
        cover(&multi, 800).expect("front") == png && cover(&flac, 800).expect("none").is_empty()
    );

    let tags =
        crate::sandbox::metadata::AudioTags::from_json(&audio_tags(&mp3).expect("t")).expect("j");
    assert!(
        tags.title.as_deref() == Some("Night Drive")
            && tags.artist.as_deref() == Some("Layers")
            && tags.track == Some(3)
            && tags.track_total == Some(12)
    );

    let peaks = dir.path().join("peaks");
    run_peaks(&mp3, &peaks).expect("peaks");
    let raw = std::fs::read(&peaks).expect("r");
    let mut sl = raw.as_slice();
    assert!(
        (1_900_000..2_200_000).contains(&crate::media::peaks::read_header(&mut sl).expect("h"))
    );
    let (mut rr, mut lvls) = (crate::media::peaks::RunReader::default(), Vec::new());
    while let Some((_, r)) = rr.read(&mut sl).expect("r") {
        lvls.extend(r);
    }
    assert!(
        sl.is_empty() && lvls.len() > 1000 && crate::media::peaks::rms(lvls[lvls.len() / 2]) > 0.02
    );

    let ogg_v = dir.path().join("theora.ogg");
    ff(
        "-f lavfi -i testsrc2=size=64x48:rate=15:duration=1 -f lavfi -i sine=frequency=440:duration=1 -c:v libtheora -c:a libvorbis -f ogg",
        &ogg_v,
    );
    let (oh, mut or) = hdr(&ogg_v, true);
    assert!(
        oh.width == 64
            && oh.height == 48
            && oh.audio
            && cover(&ogg_v, 800).expect("none").is_empty()
    );
    assert!(
        matches!(Decoder::new(oh).read(&mut or).expect("f"), Packet::Frame(f) if f.pixels.len() == 64 * 48 * 4)
    );

    let art = std::fs::read(&red).expect("png");
    let mut pic = [
        3u32.to_be_bytes().as_slice(),
        &9u32.to_be_bytes(),
        b"image/png",
    ]
    .concat();
    for v in [0u32, 64, 48, 24, 0, art.len() as u32] {
        pic.extend_from_slice(&v.to_be_bytes());
    }
    pic.extend_from_slice(&art);
    let ogg_art = dir.path().join("album.ogg");
    let tag = format!("METADATA_BLOCK_PICTURE={}", glib::base64_encode(&pic));
    ff(
        &format!(
            "-f lavfi -i sine=frequency=440:duration=1 -c:a libvorbis -metadata:s:a:0 {tag} -f ogg"
        ),
        &ogg_art,
    );
    assert_artwork_skipped(&ogg_art);
    assert_eq!(
        crate::sandbox::png_dimensions(&cover(&ogg_art, 800).expect("cov")),
        Some((64, 48))
    );

    use crate::media::storyboard::{CellReader, Sheet, subdivision_order};
    let (vid, short, out) = (
        dir.path().join("c.mkv"),
        dir.path().join("s.mkv"),
        dir.path().join("b"),
    );
    fixture(&vid, "64x48", 10, 12, false);
    run_storyboard(&vid, &out, 128).expect("sb");
    let mut r = Cursor::new(std::fs::read(&out).expect("r"));
    let sheet = Sheet::read(&mut r).expect("s");
    assert_eq!(
        sheet,
        Sheet {
            width: 64,
            height: 48,
            count: 8,
            duration_us: 12_000_000
        }
    );
    let (mut cells, mut idx, mut uniq) = (
        CellReader::new(sheet),
        Vec::new(),
        std::collections::HashSet::new(),
    );
    while let Some((i, px)) = cells.read(&mut r).expect("c") {
        idx.push(i);
        uniq.insert(px);
    }
    assert!(idx == subdivision_order(8) && uniq.len() > 1);
    fixture(&short, "64x48", 10, 2, false);
    assert!(
        run_storyboard(&flac, &out, 128).is_err() && run_storyboard(&short, &out, 128).is_err()
    );
}
