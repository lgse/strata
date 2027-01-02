// SPDX-License-Identifier: MIT

use super::{super::pipeline::TEST_LIMITS, *};
use rustix::io::Errno;
use std::io::Read;

fn noise(length: usize) -> Vec<u8> {
    let mut seed = 0x1234_5678_u32;
    std::iter::repeat_with(|| {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        seed as u8
    })
    .take(length)
    .collect()
}

fn gzip(content: &[u8], level: Compression) -> Result<Vec<u8>, ArchiveError> {
    let mut output = Vec::new();
    let (progress, cancelled) = (AtomicUsize::new(0), AtomicBool::new(false));
    write_gzip(&mut output, level, &progress, &cancelled, |writer, _| {
        writer
            .write_all(content)
            .map_err(|error| archive_failed(io_text(&error)))
    })?;
    Ok(output)
}

#[test]
fn content_of_any_length_is_one_gzip_member() -> Result<(), ArchiveError> {
    let scarce = Limits {
        workers: 2,
        memory: 1,
    };
    let random = noise(3 * CHUNK + 17);
    let text: Vec<u8> = (0..random.len()).map(|at| (at / 700) as u8).collect();
    for limits in [None, Some(scarce)] {
        TEST_LIMITS.set(limits);
        for level in [Compression::none(), Compression::default()] {
            for content in [&random, &text] {
                for length in [0, 1, CHUNK - 1, CHUNK, CHUNK + 1, content.len()] {
                    let content = &content[..length];
                    let compressed = gzip(content, level)?;
                    // Stops after the first member, and checks its checksum and length.
                    let mut decoder = flate2::bufread::GzDecoder::new(&compressed[..]);
                    let mut decoded = Vec::new();
                    let read = decoder.read_to_end(&mut decoded);
                    assert!(
                        read.is_ok() && decoded == content && decoder.into_inner().is_empty(),
                        "{length} bytes at {level:?} within {limits:?}: {read:?}"
                    );
                }
            }
        }
    }
    TEST_LIMITS.set(None);
    Ok(())
}

#[test]
fn a_chunk_refers_back_to_the_one_before_it() -> Result<(), ArchiveError> {
    let mut content = noise(CHUNK);
    let repeated = WINDOW / 2;
    content.extend_from_within(CHUNK - repeated..);
    let single = gzip(&content[..CHUNK], Compression::default())?.len();
    let both = gzip(&content, Compression::default())?.len();
    assert!(both < single + repeated / 4, "{single} then {both} bytes");
    Ok(())
}

#[test]
fn a_full_disk_is_the_error_reported() {
    struct FullDisk(usize);
    impl Write for FullDisk {
        fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
            self.0 = self.0.checked_sub(buffer.len()).ok_or(Errno::NOSPC)?;
            Ok(buffer.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    let chunk = noise(CHUNK);
    let (progress, cancelled) = (AtomicUsize::new(0), AtomicBool::new(false));
    let written = write_gzip(
        &mut FullDisk(CHUNK * 5 / 2),
        Compression::default(),
        &progress,
        &cancelled,
        |writer, files_read| {
            for _ in 0..200 {
                writer
                    .write_all(&chunk)
                    .map_err(|error| archive_failed(io_text(&error)))?;
                files_read.fetch_add(1, Ordering::Relaxed);
            }
            Ok(())
        },
    );
    assert_eq!(written, Err(archive_failed(io_text(&Errno::NOSPC.into()))));
    assert!(progress.load(Ordering::Relaxed) <= 2);
}
