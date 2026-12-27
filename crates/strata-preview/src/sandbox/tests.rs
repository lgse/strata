// SPDX-License-Identifier: MIT

use std::{
    path::{Path, PathBuf},
    process::Command,
};

use crate::services::MediaPreviewSize;

use super::{MediaPreviewBackend, ParseOperation, PdfRenderSize, SandboxCommand, valid_output};

mod command_and_gpu;
mod lifecycle_and_output;

const MEDIA_PREVIEW: ParseOperation = ParseOperation::PreviewMedia(MediaPreviewSize {
    width: 640,
    height: 800,
});
const PDF_PREVIEW: ParseOperation = ParseOperation::PreviewPdf(PdfRenderSize {
    width: 640,
    height: 800,
});

fn run<'a>(
    input: &'a str,
    operation: ParseOperation,
    value: i32,
    media_backend: MediaPreviewBackend,
    devices: &'a [PathBuf],
) -> SandboxCommand<'a> {
    SandboxCommand {
        input: Path::new(input),
        output: Path::new("/tmp/private-output"),
        operation,
        value,
        media_backend,
        devices,
        trailing: Vec::new(),
    }
}

fn cmd(
    input: &str,
    op: ParseOperation,
    value: i32,
    backend: MediaPreviewBackend,
    devices: &[PathBuf],
) -> Command {
    run(input, op, value, backend, devices)
        .bubblewrap(Path::new("/usr/bin/bwrap"), Path::new("/tmp/strata"))
}

fn args_of(c: &Command) -> Vec<String> {
    c.get_args()
        .map(|a| a.to_string_lossy().into_owned())
        .collect()
}
fn joined(i: &str, op: ParseOperation, v: i32, b: MediaPreviewBackend, d: &[PathBuf]) -> String {
    args_of(&cmd(i, op, v, b, d)).join(" ")
}

#[track_caller]
fn has_all(hay: &str, needles: &[&str]) {
    for n in needles {
        assert!(hay.contains(n), "missing {n:?} in {hay}");
    }
}

#[track_caller]
fn has_none(hay: &str, needles: &[&str]) {
    for n in needles {
        assert!(!hay.contains(n), "unexpected {n:?} in {hay}");
    }
}

#[track_caller]
fn check_valid(op: &ParseOperation, cases: &[(&[u8], bool)]) {
    for (d, ok) in cases {
        assert_eq!(valid_output(op.clone(), d), *ok, "{op:?}");
    }
}
