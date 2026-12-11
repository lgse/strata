// SPDX-License-Identifier: MIT

use super::*;
use crate::media::{Decoder, Packet};
use std::{io::Cursor, os::unix::net::UnixStream, thread};

mod audio;
mod playback;
mod runtime;
mod webp;

fn probe(path: &Path, size: MediaPreviewSize, start: u32) -> io::Result<Input> {
    super::probe(path, size, start, ProbeMode::Playback)
}

fn meta(bytes: &[u8], size: MediaPreviewSize, start: u32) -> io::Result<Input> {
    super::metadata(bytes, size, start, ProbeMode::Playback)
}

fn ffmpeg(args: &[&str], out: &Path) {
    let mut c = Command::new("ffmpeg");
    c.args(["-nostdin", "-v", "error"]).args(args).arg(out);
    let r = bounded_output_with_timeout(&mut c, 32 * 1024 * 1024, Duration::from_secs(30))
        .expect("ffmpeg")
        .expect("deadline");
    assert!(r.status.success(), "{c:?}");
}

fn ff(spec: &str, out: &Path) {
    let args: Vec<_> = spec.split_whitespace().collect();
    ffmpeg(&args, out);
}

fn fixture(path: &Path, size: &str, rate: u32, secs: u32, audio: bool) {
    let mut spec = format!("-f lavfi -i testsrc2=size={size}:rate={rate}:duration={secs}");
    if audio {
        spec.push_str(&format!(
            " -f lavfi -i sine=frequency=660:sample_rate=48000:duration={secs}"
        ));
    }
    spec.push_str(" -c:v ffv1 -threads 1 -c:a pcm_s16le");
    ff(&spec, path);
}

fn stream_sw(input: &Path, size: &str, start: u32, out: &mut impl io::Write) -> Result<(), String> {
    stream(
        input,
        size,
        MediaPreviewBackend::Software,
        start,
        Known::Probe { audio_only: false },
        out,
    )
}

fn decoded(input: &Path, size: &str, start: u32) -> (Header, Vec<Frame>, u64) {
    let mut b = Vec::new();
    stream_sw(input, size, start, &mut b).expect("stream");
    let mut r = Cursor::new(b);
    let h = Header::read(&mut r, media_preview_size(size).expect("sz"), start).expect("hdr");
    let (mut dec, mut frames) = (Decoder::new(h), Vec::new());
    loop {
        match dec.read(&mut r).expect("pkt") {
            Packet::Frame(f) => frames.push(f),
            Packet::End(end) => {
                assert_eq!(r.position() as usize, r.get_ref().len());
                return (h, frames, end);
            }
        }
    }
}

fn assert_stops_on_close(path: &Path) {
    let (read, mut write) = UnixStream::pair().expect("pipe");
    let pt = path.to_path_buf();
    let w = thread::spawn(move || stream_sw(&pt, "520x800", 0, &mut write));
    let cancel = Cancellation::default();
    let mut tr = TimedReader {
        fd: &read,
        deadline: Instant::now() + Duration::from_secs(10),
        cancellation: &cancel,
    };
    let h = Header::read(&mut tr, MediaPreviewSize::new(520, 800), 0).expect("h");
    assert!(matches!(Decoder::new(h).read(&mut tr).expect("f"), Packet::Frame(f) if f.tick == 0));
    drop(read);
    let dl = Instant::now() + Duration::from_secs(2);
    while !w.is_finished() {
        assert!(Instant::now() < dl);
        thread::sleep(Duration::from_millis(5));
    }
    assert!(w.join().expect("j").is_err());
}

fn audible(block: &[u8]) -> bool {
    block.iter().any(|&s| s != 0)
}

fn cmd_args(path: &Path, input: &Input, backend: &Backend, track: Track) -> Vec<String> {
    command(path, input, backend, track)
        .get_args()
        .map(|a| a.to_string_lossy().into_owned())
        .collect()
}

fn sw_args(input: &Input, track: Track) -> Vec<String> {
    cmd_args(Path::new("/input"), input, &Backend::Software, track)
}

fn assert_seek(args: &[String], expected: Option<(bool, &str)>) {
    let ss_n = args.iter().filter(|a| *a == "-ss").count();
    let i_pos = args.iter().position(|a| a == "-i").expect("-i");
    match expected {
        None => assert_eq!(ss_n, 0),
        Some((before, ts)) => {
            let ss = args.iter().position(|a| a == "-ss").expect("-ss");
            assert!(ss_n == 1 && (ss < i_pos) == before && args[ss + 1] == ts);
        }
    }
}

#[test]
fn backends_decoder_bounds_seek_placement_and_metadata_validation() {
    let devs: Vec<PathBuf> = ["/dev/nvidia0", "/dev/dri/renderD129", "/dev/dri/renderD128"]
        .map(PathBuf::from)
        .into();
    let auto = backends(&devs, MediaPreviewBackend::Automatic);
    assert_eq!(
        auto,
        [
            Backend::VaApi(devs[2].clone()),
            Backend::VaApi(devs[1].clone()),
            Backend::Vulkan(0),
            Backend::Vulkan(1),
            Backend::Software
        ]
    );

    let mk = |start_tick, raw_video| Input {
        header: Header {
            width: 320,
            height: 180,
            audio: true,
            duration_us: 3_600_000_000,
            start_tick,
            raw_video,
        },
        video: Some(0),
        audio: true,
        cover: false,
        gif_period_us: None,
        raw_video,
    };
    let ord = mk(107850, false);
    for b in auto {
        let a = cmd_args(Path::new("/input"), &ord, &b, Track::Video).join(" ");
        assert!(
            a.starts_with("--core=0")
                && a.contains("-max_pixels 50000000")
                && a.contains("--as=") == (b == Backend::Software)
        );
    }

    assert_seek(&sw_args(&ord, Track::Video), Some((true, "3595.000000")));
    assert_seek(
        &sw_args(&mk(107850, true), Track::Video),
        Some((false, "3595.000000")),
    );
    assert_seek(&sw_args(&mk(0, false), Track::Video), None);
    let mut cov = mk(30, false);
    cov.cover = true;
    assert_seek(&sw_args(&cov, Track::Video), None);
    assert_seek(&sw_args(&cov, Track::Audio), Some((true, "1.000000")));

    let sz = MediaPreviewSize::new(520, 800);
    for bad in [
        br#"{}"#.as_slice(),
        br#"{"streams":[{"index":0,"codec_type":"video","width":4294967295,"height":4294967295}]}"#,
        br#"{"streams":[{"index":0,"codec_type":"audio"}],"format":{"duration":"143165577"}}"#,
    ] {
        assert!(meta(bad, sz, 0).is_err());
    }
    for att in [true, false] {
        let j = format!(
            r#"{{"streams":[{{"index":0,"codec_type":"audio"}},{{"index":1,"codec_type":"video","width":10000,"height":6000,"disposition":{{"attached_pic":{}}}}}],"format":{{"duration":"2"}}}}"#,
            u8::from(att)
        );
        assert!(
            meta(j.as_bytes(), sz, 0).is_err()
                && super::metadata(j.as_bytes(), sz, 0, ProbeMode::Audio).is_ok()
        );
        assert_eq!(
            super::metadata(j.as_bytes(), sz, 0, ProbeMode::SkipArtwork).is_ok(),
            att
        );
    }

    let h264 = meta(br#"{"streams":[{"index":0,"codec_type":"video","width":64,"height":48}],"format":{"duration":"2.0","format_name":"h264"}}"#, sz, 30).expect("h264");
    assert!(h264.raw_video && h264.header.raw_video && h264.header.duration_us == 2_000_000);
    assert!(
        media_preview_size("2147483648x800").is_err()
            && probe(Path::new("/nonexistent-strata-media"), sz, 0).is_err()
    );
}
