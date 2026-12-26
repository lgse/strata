// SPDX-License-Identifier: MIT

use super::*;
use std::io::Cursor;

fn stream(f: impl FnOnce(&mut Vec<u8>)) -> Cursor<Vec<u8>> {
    let mut b = Vec::new();
    wire::write_magic(&mut b).expect("m");
    f(&mut b);
    Cursor::new(b)
}

#[test]
fn drive_dispatches_drains_bodies_propagates_errors_and_isolates_bwrap_command() {
    let dm = wire::WireMetadata {
        mode: Some(0o40_755),
        modified: None,
    };
    let fm = wire::WireMetadata {
        mode: None,
        modified: Some(wire::WireTime::FileTime(130_830_000_680_000_000)),
    };
    let r = stream(|b| {
        wire::write_directory(b, "photos", dm).expect("d");
        wire::write_file_header(b, "notes.txt", 5, fm).expect("f1");
        wire::write_chunk(b, b"hello").expect("c1");
        wire::write_file_ok(b).expect("ok1");
        wire::write_file_header(b, "unread.bin", 5, Default::default()).expect("f2");
        wire::write_chunk(b, b"world").expect("c2");
        wire::write_file_ok(b).expect("ok2");
        wire::write_end(b).expect("e");
    });

    let mut seen = Vec::new();
    drive(r, |n, m, meta| {
        let body = match m {
            Member::Directory => None,
            Member::File { size, body } if n == "unread.bin" => {
                let mut b = [0u8; 1];
                body.read_exact(&mut b).expect("r");
                Some((size, b.to_vec()))
            }
            Member::File { size, body } => {
                let mut c = Vec::new();
                body.read_to_end(&mut c).expect("r");
                Some((size, c))
            }
        };
        seen.push((n.to_owned(), body, meta));
        Ok(())
    })
    .expect("ok");
    let exp = vec![
        ("photos".into(), None, dm),
        ("notes.txt".into(), Some((5, b"hello".to_vec())), fm),
        (
            "unread.bin".into(),
            Some((5, b"w".to_vec())),
            Default::default(),
        ),
    ];
    assert_eq!(seen, exp);

    let bad_pw = wire::Failure::new(wire::FailureKind::IncorrectPassword, "bad pw");
    let mut c = 0;
    let err = drive(
        stream(|b| wire::write_error(b, &bad_pw).expect("e")),
        |_, _, _| {
            c += 1;
            Ok(())
        },
    )
    .expect_err("e");
    assert_eq!((err, c), (bad_pw, 0));

    let need_pw = wire::Failure::new(wire::FailureKind::PasswordRequired, "need pw");
    let tr = stream(|b| {
        wire::write_file_header(b, "x", 3, Default::default()).expect("h");
        wire::write_chunk(b, b"abc").expect("c");
        wire::write_file_failed(b, &need_pw).expect("f");
        wire::write_end(b).expect("e");
    });
    assert_eq!(
        drive(tr, |_, _, _| {
            c += 1;
            Ok(())
        })
        .expect_err("e"),
        need_pw
    );
    assert_eq!(c, 1);

    let cb = stream(|b| {
        wire::write_directory(b, "first", Default::default()).expect("d1");
        wire::write_directory(b, "second", Default::default()).expect("d2");
        wire::write_end(b).expect("e");
    });
    let mut calls = 0;
    let err = drive(cb, |n, _, _| {
        calls += 1;
        Err(format!("rejected {n}"))
    })
    .expect_err("cb");
    assert_eq!((err, calls), (wire::Failure::from("rejected first"), 1));

    let cmd = rar_extraction_command(
        Path::new("/usr/bin/bwrap"),
        Path::new("/tmp/strata"),
        Path::new("/home/a/u.rar"),
        Some("s3cret"),
    )
    .expect("cmd");
    let args: Vec<_> = cmd.get_args().collect();
    assert_eq!(cmd.get_program(), Path::new("/usr/bin/bwrap"));
    assert!(
        args.windows(2)
            .any(|w| w == ["--", super::runtime::current().prlimit.as_str()])
    );
    let joined = args
        .iter()
        .map(|a| a.to_string_lossy())
        .collect::<Vec<_>>()
        .join(" ");
    let as_lim = format!("--as={ADDRESS_SPACE_LIMIT_BYTES}");
    let cpu_lim = format!("--cpu={RAR_CPU_TIME_LIMIT_SECS}");
    for req in [
        "--unshare-all",
        "--ro-bind /home/a/u.rar /input.rar",
        "--ro-bind /tmp/strata /app/strata",
        "--fsize=0",
        &as_lim,
        &cpu_lim,
        "--preview-helper extract-rar /input.rar",
    ] {
        assert!(joined.contains(req), "missing {req}");
    }
    for bad in ["--bind", "/output", "--share-net", "s3cret"] {
        assert!(!joined.contains(bad), "unexpected {bad}");
    }
    assert!(joined.trim_end().ends_with(" 0"));
}

#[test]
fn a_flatpak_extraction_sees_only_the_archive_and_keeps_the_password_off_its_command_line() {
    let archive = Path::new("/home/user/photos.rar");
    for password in [None, Some("secret")] {
        let request = rar_extraction_in_flatpak(archive, password).expect("request");
        let command = request
            .arguments
            .iter()
            .map(|argument| argument.to_string_lossy())
            .collect::<Vec<_>>()
            .join(" ");
        assert!(command.contains("--as=2147483648 --cpu=120 --fsize=0 -- "));
        let end = match password {
            Some(_) => "extract-rar /home/user/photos.rar 0",
            None => "extract-rar /home/user/photos.rar",
        };
        assert!(command.ends_with(end), "{command}");
        assert!(!command.contains("secret"));
        assert_eq!(request.readable, [archive]);
        assert!(request.writable.is_empty() && request.capture_stdout && !request.share_gpu);

        let staged = request.stdin.map(|secret| {
            let mut staged = String::new();
            fs::File::from(secret)
                .read_to_string(&mut staged)
                .expect("password");
            staged
        });
        assert_eq!(staged.as_deref(), password);
    }
}
