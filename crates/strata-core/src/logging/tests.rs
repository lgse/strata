// SPDX-License-Identifier: MIT

use std::{
    io::{self, Write},
    str::FromStr,
};

use tracing::Level;
use tracing_subscriber::filter::Targets;

use super::{PipeSafeWriter, with_extracted_crates};

struct FailingWriter(io::ErrorKind);

impl Write for FailingWriter {
    fn write(&mut self, _: &[u8]) -> io::Result<usize> {
        Err(io::Error::new(self.0, "write"))
    }
    fn flush(&mut self) -> io::Result<()> {
        Err(io::Error::new(self.0, "flush"))
    }
}

#[test]
fn pipe_safe_writer_and_extracted_crate_filters() {
    let mut broken = PipeSafeWriter(FailingWriter(io::ErrorKind::BrokenPipe));
    assert_eq!(broken.write(b"hello").expect("ok"), 5);
    assert!(broken.flush().is_ok());

    let mut denied = PipeSafeWriter(FailingWriter(io::ErrorKind::PermissionDenied));
    assert_eq!(
        denied.write(b"hello").expect_err("err").kind(),
        io::ErrorKind::PermissionDenied
    );
    assert_eq!(
        denied.flush().expect_err("err").kind(),
        io::ErrorKind::PermissionDenied
    );

    let mut sink = Vec::new();
    let mut ok = PipeSafeWriter(&mut sink);
    assert_eq!(ok.write(b"payload").expect("ok"), 7);
    assert!(ok.flush().is_ok() && sink == b"payload");

    let targets = Targets::from_str(&with_extracted_crates(
        "strata=info,strata::sandbox::browser=debug",
    ))
    .expect("ok");
    for (target, level, enabled) in [
        ("strata_preview::sandbox::browser", Level::DEBUG, true),
        ("strata::sandbox::browser", Level::DEBUG, true),
        ("strata_preview::sandbox::media", Level::DEBUG, false),
        ("strata_preview::sandbox::media", Level::INFO, true),
        ("strata_core::storage", Level::INFO, true),
        ("strata_fs::sandbox::browser", Level::DEBUG, true),
        ("strata_luau::sandbox::browser", Level::DEBUG, true),
    ] {
        assert_eq!(
            targets.would_enable(target, &level),
            enabled,
            "{target} at {level}"
        );
    }
}
