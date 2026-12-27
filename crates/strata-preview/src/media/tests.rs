// SPDX-License-Identifier: MIT

use super::*;
use std::{io::Cursor, os::unix::net::UnixStream, thread};

const HDR: Header = Header {
    width: 16,
    height: 16,
    audio: true,
    duration_us: 30_000_000,
    start_tick: 0,
    raw_video: false,
};

fn hdr_bytes(h: Header) -> Vec<u8> {
    let mut b = Vec::new();
    h.write(&mut b).expect("h");
    b
}
fn parse(b: &[u8]) -> io::Result<Header> {
    Header::read(&mut Cursor::new(b), MediaPreviewSize::new(640, 480), 0)
}
fn frame_bytes(tick: u32, v: usize, a: usize) -> Vec<u8> {
    let mut b = Vec::new();
    Frame {
        tick,
        pixels: vec![1; v],
        samples: vec![2; a],
    }
    .write(&mut b)
    .expect("f");
    b
}
fn end_bytes(tick: u32, end: u64) -> Vec<u8> {
    let mut b = Vec::new();
    write_end(&mut b, tick, end).expect("e");
    b
}

#[test]
fn headers_frames_long_seeks_and_timed_reader_enforce_protocol_bounds() {
    let base = hdr_bytes(HDR);
    assert_eq!(parse(&base).expect("ok"), HDR);
    let raw = Header {
        raw_video: true,
        ..HDR
    };
    assert_eq!(parse(&hdr_bytes(raw)).expect("raw"), raw);
    let bad_raw = Header {
        width: 0,
        height: 0,
        raw_video: true,
        ..HDR
    };
    assert!(
        bad_raw
            .validate(MediaPreviewSize::new(640, 480), 0)
            .is_err()
    );

    for (off, val) in [
        (8, 0u32),
        (8, 641),
        (12, 481),
        (16, 63),
        (20, 2),
        (32, 1),
        (36, 2),
        (36, u32::MAX),
    ] {
        let mut b = base.clone();
        b[off..off + 4].copy_from_slice(&val.to_le_bytes());
        assert!(parse(&b).is_err());
    }
    for dur in [0u64, MAX_DURATION_US + 1] {
        let mut b = base.clone();
        b[24..32].copy_from_slice(&dur.to_le_bytes());
        assert!(parse(&b).is_err());
    }
    assert!(parse(&base[..HEADER_BYTES - 1]).is_err());

    let frame = frame_bytes(0, 1024, audio_bytes(HDR, 0));
    for (off, val) in [
        (0, 2u32),
        (4, 1),
        (16, 1023),
        (16, u32::MAX),
        (20, 0),
        (20, u32::MAX),
    ] {
        let mut b = frame[..24].to_vec();
        b[off..off + 4].copy_from_slice(&val.to_le_bytes());
        assert!(Decoder::new(HDR).read(&mut Cursor::new(b)).is_err());
    }
    assert!(
        Decoder::new(HDR)
            .read(&mut Cursor::new(&frame[..frame.len() - 1]))
            .is_err()
    );

    let mut dec = Decoder::new(HDR);
    assert!(matches!(
        dec.read(&mut Cursor::new(&frame)),
        Ok(Packet::Frame(_))
    ));
    assert!(dec.read(&mut Cursor::new(&frame)).is_err());
    let end = end_bytes(1, timestamp(1));
    assert!(matches!(
        dec.read(&mut Cursor::new(&end)),
        Ok(Packet::End(_))
    ));
    assert!(dec.read(&mut Cursor::new(&end)).is_err());

    let ticks = (MAX_DURATION_US * u64::from(FPS)).div_ceil(1_000_000) as u32;
    assert_eq!(seek_tick(u64::MAX, MAX_DURATION_US), ticks - 1);
    for tick in [1, 2, 3, 1799] {
        assert_eq!(seek_tick(timestamp(tick), 60_000_000), tick);
        assert_eq!(seek_tick(timestamp(tick) - 1, 60_000_000), tick - 1);
    }
    let h_raw = hdr_bytes(Header {
        duration_us: MAX_DURATION_US,
        start_tick: ticks - 1,
        ..HDR
    });
    let h = Header::read(
        &mut Cursor::new(h_raw),
        MediaPreviewSize::new(640, 480),
        ticks - 1,
    )
    .expect("h");
    let mut d = Decoder::new(h);
    let last_f = frame_bytes(ticks - 1, h.video_bytes(), audio_bytes(h, ticks - 1));
    assert!(matches!(
        d.read(&mut Cursor::new(last_f)),
        Ok(Packet::Frame(_))
    ));
    let over_f = frame_bytes(ticks, h.video_bytes(), AUDIO_BYTES);
    assert!(d.read(&mut Cursor::new(over_f)).is_err());
    assert!(
        d.read(&mut Cursor::new(end_bytes(ticks, MAX_DURATION_US + 1)))
            .is_err()
    );
    let ok_e = d.read(&mut Cursor::new(end_bytes(ticks, MAX_DURATION_US)));
    assert!(matches!(ok_e, Ok(Packet::End(e)) if e == MAX_DURATION_US));

    let (read, mut write) = UnixStream::pair().expect("p");
    write.write_all(b"a").expect("w");
    let c = Cancellation::default();
    let mut tr = TimedReader {
        fd: &read,
        deadline: Instant::now() + Duration::from_millis(50),
        cancellation: &c,
    };
    assert_eq!(
        tr.read_exact(&mut [0; 2]).expect_err("to").kind(),
        io::ErrorKind::TimedOut
    );
    let c2 = c.clone();
    let w = thread::spawn(move || {
        thread::sleep(Duration::from_millis(20));
        c2.cancel();
    });
    tr.deadline = Instant::now() + Duration::from_secs(10);
    assert_eq!(
        tr.read_exact(&mut [0; 1]).expect_err("c").kind(),
        io::ErrorKind::ConnectionAborted
    );
    w.join().expect("j");
}
