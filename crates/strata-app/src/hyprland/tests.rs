// SPDX-License-Identifier: MIT

use std::{
    io::{Read as _, Write as _},
    os::unix::net::{UnixListener, UnixStream},
    path::Path,
    thread,
    time::Duration,
};

use super::{for_each_reload, socket_path, window_rounding};

#[test]
fn socket_path_takes_only_a_plain_signature_in_an_absolute_runtime_directory() {
    let runtime = Path::new("/run/user/1000");
    assert_eq!(
        socket_path(runtime, "abc_12-x"),
        Some(runtime.join("hypr/abc_12-x/.socket.sock"))
    );
    for (directory, signature) in [
        ("/run/user/1000", "../bad"),
        ("/run/user/1000", ""),
        ("run/user/1000", "abc"),
    ] {
        assert_eq!(socket_path(Path::new(directory), signature), None);
    }
}

#[test]
fn window_rounding_reads_the_option_and_refuses_other_replies() {
    let folder = tempfile::tempdir().unwrap();
    let socket = folder.path().join("requests");
    let timeout = Duration::from_secs(5);
    assert_eq!(window_rounding(&socket, timeout), None);

    let replies = [
        (
            r#"{"option": "decoration:rounding", "int": 12, "set": true }"#,
            Some(12),
        ),
        (r#"{"option": "decoration:rounding", "int": -1}"#, None),
        ("no such option", None),
    ];
    let listener = UnixListener::bind(&socket).unwrap();
    let server = thread::spawn(move || {
        replies.map(|(reply, _)| {
            let (mut stream, _) = listener.accept().unwrap();
            let mut asked = [0; 256];
            let read = stream.read(&mut asked).unwrap();
            stream.write_all(reply.as_bytes()).unwrap();
            String::from_utf8_lossy(&asked[..read]).into_owned()
        })
    });
    for (reply, want) in replies {
        assert_eq!(window_rounding(&socket, timeout), want, "{reply}");
    }
    for asked in server.join().unwrap() {
        assert_eq!(asked, "j/getoption decoration:rounding");
    }
}

#[test]
fn only_config_reloads_are_reported_among_other_window_events() {
    let (events, mut hyprland) = UnixStream::pair().unwrap();
    hyprland
        .write_all(b"activewindow>>foot,configreloaded>>\nwindowtitle>>\xff\xfe\nconfigreloaded>>\nworkspace>>2\nconfigreloaded>>\n")
        .unwrap();
    drop(hyprland);
    let mut reloads = 0;
    for_each_reload(events, || reloads += 1);
    assert_eq!(reloads, 2);
}
