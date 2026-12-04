// SPDX-License-Identifier: MIT

use std::io::Write;
use std::time::{Duration, Instant};

use super::*;

fn limits(max_bytes: usize, idle_ms: u64) -> ReadLimits {
    ReadLimits {
        max_bytes,
        idle: Duration::from_millis(idle_ms),
    }
}

#[test]
fn pipe_read_eof_cap_and_timeout_and_write_errors() {
    let (r, w) = pipe().unwrap();
    let writer = std::thread::spawn(move || {
        let mut w = File::from(w);
        for chunk in [&b"hello "[..], b"from ", b"a pipe"] {
            w.write_all(chunk).unwrap();
            std::thread::sleep(Duration::from_millis(5));
        }
    });
    assert_eq!(
        read_all(r, limits(1024, 2000)).as_deref(),
        Ok(&b"hello from a pipe"[..])
    );
    writer.join().unwrap();

    let (r, w) = pipe().unwrap();
    let writer = std::thread::spawn(move || {
        let _ = File::from(w).write_all(&[1; 4096]);
    });
    assert_eq!(read_all(r, limits(4095, 2000)), Err(ReadError::TooLarge));
    writer.join().unwrap();

    let (r, _w) = pipe().unwrap();
    let started = Instant::now();
    assert_eq!(read_all(r, limits(1024, 50)), Err(ReadError::TimedOut));
    assert!(started.elapsed() >= Duration::from_millis(50));

    let (r, w) = pipe().unwrap();
    drop(r);
    assert_eq!(
        write_all(w, &[0; 1024], Duration::from_secs(1)),
        Err(WriteError::ReaderLeft)
    );

    let (_r, w) = pipe().unwrap();
    assert_eq!(
        write_all(w, &vec![0; 1 << 20], Duration::from_millis(50)),
        Err(WriteError::TimedOut)
    );
}
