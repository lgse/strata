// SPDX-License-Identifier: MIT

use std::{
    fs,
    os::{fd::AsRawFd, unix::fs::PermissionsExt},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

use super::{MEDIA_PREVIEW, PDF_PREVIEW, check_valid};
use crate::sandbox::{
    Cancellation, MAX_RASTER_INPUT_BYTES, MediaPreviewBackend, OutputError, ParseOperation,
    PrivateOutput, first_memory_backed, keep_outputs_in_memory, memory_directory, parse,
    prune_orphaned_private_outputs, read_metadata, read_private_output, read_source_size,
    resolve_renderer_executable, spawn_renderer, stage_secret_anon, wait_for_renderer,
};

fn png_hdr(w: u32, h: u32) -> Vec<u8> {
    [
        b"\x89PNG\r\n\x1a\n".as_slice(),
        &13u32.to_be_bytes(),
        b"IHDR",
        &w.to_be_bytes(),
        &h.to_be_bytes(),
    ]
    .concat()
}

fn parse_err(p: &Path, op: ParseOperation, v: i32, c: &Cancellation) -> String {
    parse(p, op, v, MediaPreviewBackend::Software, c)
        .err()
        .expect("err")
}

#[test]
fn lifecycle_snapshots_preflight_process_tree_kill_and_namespace_init_wait() {
    let dir = PrivateOutput::create().expect("dir");
    let run = dir.path().join("run");
    fs::write(&run, b"run").expect("w");
    let snap = resolve_renderer_executable(&dir.path().join("gone"), &run, dir.path()).expect("s");
    assert_eq!(fs::read(&snap).expect("r"), b"run");

    let (live, stopped) = (Cancellation::default(), Cancellation::default());
    stopped.cancel();
    let big = dir.path().join("big.png");
    fs::File::create(&big)
        .expect("f")
        .set_len(MAX_RASTER_INPUT_BYTES + 1)
        .expect("l");
    assert_eq!(
        parse_err(Path::new("x"), ParseOperation::PreviewImage, 0, &stopped),
        "Preview cancelled"
    );
    assert_eq!(
        parse_err(&big, ParseOperation::ThumbnailImage, 64, &live),
        "Preview input exceeds the supported size limit"
    );
    assert_eq!(ParseOperation::ThumbnailVideo.input_size_limit(), None);

    for cancel in [false, true] {
        let marker = dir.path().join(if cancel { "c" } else { "t" });
        let mut cmd = Command::new("sh");
        cmd.args([
            "-c",
            "sh -c 'while :; do printf x >> \"$1\"; sleep 0.01; done' w \"$1\" & wait",
            "p",
        ])
        .arg(&marker);
        let mut child = spawn_renderer(&mut cmd).expect("spawn");
        assert!(!child.namespace_reported());
        for _ in 0..50 {
            if fs::metadata(&marker).is_ok_and(|m| m.len() > 0) {
                break;
            }
            thread::sleep(Duration::from_millis(20));
        }
        let c = Cancellation::default();
        let h = cancel.then(|| {
            let c2 = c.clone();
            thread::spawn(move || {
                thread::sleep(Duration::from_millis(40));
                c2.cancel();
            })
        });
        let timeout = if cancel {
            Duration::from_secs(5)
        } else {
            Duration::from_millis(40)
        };
        let err = wait_for_renderer(&mut child, &c, timeout).expect_err("stop");
        if let Some(h) = h {
            h.join().expect("j");
        }
        assert_eq!(
            err,
            if cancel {
                "Preview cancelled"
            } else {
                "The preview renderer timed out"
            }
        );
        assert!(child.try_wait().expect("w").is_some());
        let len = fs::metadata(&marker).expect("len").len();
        thread::sleep(Duration::from_millis(80));
        assert_eq!(fs::metadata(&marker).expect("len").len(), len);
    }

    use rustix::event::{PollFd, PollFlags, Timespec, poll};
    for (ends, cancelled) in [("exec 2>&-; exit 0", false), ("exec 2>&-; wait", true)] {
        let script = format!(
            "setsid sleep 0.4 </dev/null >/dev/null 2>&1 &\ninit=$!\nuntil [ \"$(cut -d' ' -f6 /proc/$init/stat 2>/dev/null)\" = \"$init\" ]; do :; done\nprintf '{{\"child-pid\": %s, \"net-namespace\": 1}}\\n' \"$init\" >&2\n{ends}"
        );
        let mut r = spawn_renderer(Command::new("sh").args(["-c", &script])).expect("spawn");
        assert!(r.namespace_reported());
        let init = r.init.take().expect("init");
        let watched = rustix::io::dup(&init).expect("dup");
        r.init = Some(init);
        let c = Cancellation::default();
        if cancelled {
            c.cancel();
        }
        let t0 = Instant::now();
        let _ = wait_for_renderer(&mut r, &c, Duration::from_secs(5));
        let mut fds = [PollFd::new(&watched, PollFlags::IN)];
        assert!(
            poll(&mut fds, Some(&Timespec::default())).expect("poll") == 1
                && t0.elapsed() < Duration::from_secs(2)
        );
    }
}

#[test]
fn private_outputs_secrets_orphan_sweep_and_validation_enforce_safety() {
    let dir = tempfile::tempdir().expect("dir");
    let real = dir.path().join("host");
    fs::write(&real, b"2 5").expect("w");
    for n in ["result.png", "result.meta", "result.model", "result.error"] {
        let l = dir.path().join(n);
        std::os::unix::fs::symlink(&real, &l).expect("s");
        assert!(read_private_output(&l, 256).is_err() && read_metadata(&l) == (0, 0));
    }
    assert_eq!(
        read_private_output(&dir.path().join("absent"), 16),
        Err(OutputError::Missing)
    );
    assert_eq!(
        read_private_output(dir.path(), 16),
        Err(OutputError::NonRegular)
    );

    let f = dir.path().join("out");
    fs::write(&f, b"").expect("w");
    assert_eq!(read_private_output(&f, 16), Err(OutputError::Empty));
    fs::write(&f, b"12345678").expect("w");
    assert!(
        read_private_output(&f, 8).expect("ok") == b"12345678"
            && read_private_output(&f, 7) == Err(OutputError::Oversize)
    );

    let fifo = dir.path().join("fifo");
    rustix::fs::mkfifoat(
        rustix::fs::CWD,
        &fifo,
        rustix::fs::Mode::RUSR | rustix::fs::Mode::WUSR,
    )
    .expect("fifo");
    let (tx, rx) = std::sync::mpsc::channel();
    let t = thread::spawn(move || {
        let _ = tx.send(read_private_output(&fifo, 256));
    });
    assert!(
        rx.recv_timeout(Duration::from_secs(2))
            .expect("non-block")
            .is_err()
    );
    t.join().expect("j");

    let meta = dir.path().join("result.meta");
    fs::remove_file(&meta).expect("rm");
    fs::write(&meta, b"2400 200").expect("w");
    assert!(
        read_source_size(&ParseOperation::PreviewImage, dir.path()) == Some((2400, 200))
            && read_source_size(&ParseOperation::ThumbnailImage, dir.path()).is_none()
    );
    fs::write(&meta, b"0 200").expect("w");
    assert_eq!(
        read_source_size(&ParseOperation::PreviewImage, dir.path()),
        None
    );

    let tmp = tempfile::tempdir().expect("tmp");
    let live = PrivateOutput::create_in(tmp.path()).expect("live");
    let live_name = live
        .path()
        .file_name()
        .expect("n")
        .to_string_lossy()
        .into_owned();
    for n in [
        format!("strata-preview-{}-0", std::process::id()),
        "strata-preview-1-1".into(),
        "strata-preview-bogus-3".into(),
        "unrelated".into(),
    ] {
        fs::create_dir(tmp.path().join(n)).expect("d");
    }
    fs::write(tmp.path().join("strata-preview-5-9"), b"").expect("f");
    std::os::unix::fs::symlink(
        tmp.path().join("unrelated"),
        tmp.path().join("strata-preview-6-1"),
    )
    .expect("s");
    prune_orphaned_private_outputs(tmp.path());
    let mut actual: Vec<_> = fs::read_dir(tmp.path())
        .expect("ls")
        .map(|e| e.expect("e").file_name().to_string_lossy().into_owned())
        .collect();
    actual.sort();
    let mut exp = vec![
        live_name,
        "strata-preview-5-9".into(),
        "strata-preview-6-1".into(),
        "strata-preview-bogus-3".into(),
        "unrelated".into(),
    ];
    exp.sort();
    assert_eq!(actual, exp);

    let secret = stage_secret_anon(b"s3cret").expect("s");
    let fd_path = format!("/proc/self/fd/{}", secret.as_raw_fd());
    assert!(
        fs::read_link(&fd_path)
            .expect("l")
            .to_string_lossy()
            .ends_with(" (deleted)")
    );
    assert!(
        rustix::fs::fstat(&secret).expect("st").st_nlink == 0
            && fs::metadata(&fd_path).expect("m").permissions().mode() & 0o777 == 0o600
    );
    assert!(
        !Command::new("/bin/cat")
            .arg(&fd_path)
            .output()
            .expect("c")
            .status
            .success()
    );
    let ok = Command::new("/bin/cat")
        .arg("/proc/self/fd/0")
        .stdin(Stdio::from(fs::File::from(secret)))
        .output()
        .expect("c");
    assert!(ok.status.success() && ok.stdout == b"s3cret");

    let dbg = format!(
        "{:?}",
        ParseOperation::ArchiveList {
            format: crate::model::ArchiveFormat::Zip,
            password: Some(crate::services::SecretString::new("secret-pw".into())),
        }
    );
    assert!(!dbg.contains("secret-pw") && dbg.contains("Some([REDACTED])"));

    let (p640, p641, p800, p801) = (
        png_hdr(640, 800),
        png_hdr(641, 799),
        png_hdr(800, 800),
        png_hdr(801, 800),
    );
    check_valid(
        &ParseOperation::AudioCover,
        &[
            (b"null", true),
            (b"null x", false),
            (&p800, true),
            (&p801, false),
        ],
    );
    check_valid(&PDF_PREVIEW, &[(&p640, true), (&p641, false)]);
    check_valid(
        &MEDIA_PREVIEW,
        &[
            (b"\x1a\x45\xdf\xa3x", false),
            (b"\0\0\0\x18ftypisom", false),
        ],
    );
}

#[test]
fn unavailable_reasons_point_to_diagnostics() {
    for reason in [
        super::super::sandbox_could_not_start(),
        super::super::sandbox_worker_exited(),
        super::super::sandbox_unavailable("system directories"),
    ] {
        assert!(super::super::points_to_diagnostics(&reason), "{reason}");
    }
    assert!(!super::super::points_to_diagnostics("The renderer failed"));
    for locale in rust_i18n::available_locales!() {
        let pointed = rust_i18n::t!(
            super::super::DIAGNOSTICS_POINTER,
            locale = locale,
            reason = "\u{1}"
        );
        assert!(pointed.starts_with('\u{1}'), "{locale}: {pointed}");
    }
}

#[test]
fn what_is_rendered_from_a_private_file_is_kept_off_disks() {
    keep_outputs_in_memory(|input| input.starts_with("/strata-test-private-volume"));
    let private = PrivateOutput::create_for(Path::new("/strata-test-private-volume/photo.png"))
        .expect("private");
    let kind = rustix::fs::statfs(private.path()).expect("statfs").f_type as u64;
    assert!(
        [0x0102_1994, 0x8584_58f6].contains(&kind),
        "{} is neither tmpfs nor ramfs",
        private.path().display()
    );
    let plain = PrivateOutput::create_for(Path::new("/elsewhere/photo.png")).expect("plain");
    assert!(plain.path().starts_with(std::env::temp_dir()));

    // `/proc` stands for a directory a disk backs: it is passed over, and never the fallback.
    let (disk, memory) = (PathBuf::from("/proc"), PathBuf::from("/dev/shm"));
    assert_eq!(
        first_memory_backed([disk.clone(), memory.clone()].into_iter()).ok(),
        Some(memory)
    );
    assert_eq!(
        first_memory_backed([disk].into_iter()).map_err(|error| error.kind()),
        Err(std::io::ErrorKind::Unsupported)
    );
    // Flatpak's sub-sandboxes see no memory-backed directory of the app's.
    assert_eq!(
        memory_directory(true).map_err(|error| error.kind()),
        Err(std::io::ErrorKind::Unsupported)
    );
}
