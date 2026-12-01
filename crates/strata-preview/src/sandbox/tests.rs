// SPDX-License-Identifier: MIT

use std::{
    path::{Path, PathBuf},
    process::Command,
};

use crate::services::MediaPreviewSize;

use super::{MediaPreviewBackend, ParseOperation, PdfRenderSize, sandbox_command, valid_output};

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

fn cmd(
    input: &str,
    op: ParseOperation,
    value: i32,
    backend: MediaPreviewBackend,
    devices: &[PathBuf],
) -> Command {
    sandbox_command(
        Path::new("/usr/bin/bwrap"),
        Path::new("/tmp/strata"),
        Path::new(input),
        Path::new("/tmp/private-output"),
        op,
        value,
        backend,
        devices,
    )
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
