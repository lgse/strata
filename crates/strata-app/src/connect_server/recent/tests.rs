// SPDX-License-Identifier: MIT

use super::*;

/// What a case shows, the connections made in order, and the addresses then listed.
type Case = (
    &'static str,
    &'static [(&'static str, Opened)],
    &'static [&'static str],
);

fn record_all(path: &Path, opened: &[(&str, Opened)]) {
    for (address, opened) in opened {
        if let Some(server) = without_password(&Location::uri(*address)) {
            update_at(path, |servers| promote(servers, server, *opened));
        }
    }
}

fn addresses(path: &Path) -> Vec<String> {
    load_from(path)
        .iter()
        .filter_map(|server| server.uri_value().map(str::to_owned))
        .collect()
}

#[test]
fn connecting_lists_each_server_once_and_keeps_the_address_from_the_dialog() {
    use Opened::{Elsewhere, FromDialog};
    let cases: [Case; 6] = [
        (
            "the latest connection comes first",
            &[
                ("sftp://one.example/", FromDialog),
                ("sftp://two.example/", Elsewhere),
                ("sftp://one.example/", FromDialog),
            ],
            &["sftp://one.example/", "sftp://two.example/"],
        ),
        (
            "a folder opened elsewhere moves its server up under the listed address",
            &[
                ("sftp://ann@nas.example/media", FromDialog),
                ("sftp://two.example/", FromDialog),
                ("sftp://ann@NAS.example/media/2026/july", Elsewhere),
            ],
            &["sftp://ann@nas.example/media", "sftp://two.example/"],
        ),
        (
            "an address from the dialog replaces the listed one",
            &[
                ("sftp://nas.example/media", Elsewhere),
                ("sftp://nas.example/backup", FromDialog),
            ],
            &["sftp://nas.example/backup"],
        ),
        (
            "shares, users and ports are separate connections",
            &[
                ("smb://nas.example/music", FromDialog),
                ("smb://nas.example/video", FromDialog),
                ("sftp://ann@nas.example/", FromDialog),
                ("sftp://bob@nas.example:2222/", FromDialog),
            ],
            &[
                "sftp://bob@nas.example:2222/",
                "sftp://ann@nas.example/",
                "smb://nas.example/video",
                "smb://nas.example/music",
            ],
        ),
        (
            "only servers are listed",
            &[
                ("network:///", FromDialog),
                ("trash:///", Elsewhere),
                ("mtp://phone/", Elsewhere),
            ],
            &[],
        ),
        (
            "passwords are left out",
            &[
                ("sftp://ann:topsecret@nas.example/", Elsewhere),
                ("smb://WORK;ann:topsecret@nas.example/files", FromDialog),
            ],
            &[
                "smb://WORK;ann@nas.example/files",
                "sftp://ann@nas.example/",
            ],
        ),
    ];
    for (case, opened, expected) in cases {
        let dir = tempfile::tempdir().expect("state dir");
        let path = dir.path().join("strata").join(FILE_NAME);
        record_all(&path, opened);
        assert_eq!(addresses(&path), expected, "{case}");
        let written = std::fs::read_to_string(&path).unwrap_or_default();
        assert!(!written.contains("topsecret"), "{case}: {written}");
    }
}

#[test]
fn the_list_drops_the_oldest_server_when_full() {
    let dir = tempfile::tempdir().expect("state dir");
    let path = dir.path().join(FILE_NAME);
    let hosts: Vec<String> = (0..=MAX_SERVERS)
        .map(|index| format!("sftp://host{index}.example/"))
        .collect();
    for host in &hosts {
        record_all(&path, &[(host, Opened::FromDialog)]);
    }
    let newest_first: Vec<String> = hosts[1..].iter().rev().cloned().collect();
    assert_eq!(addresses(&path), newest_first);
}

#[test]
fn unusable_files_read_as_empty_and_hand_written_entries_are_checked() {
    let cases: [(&str, &[&str]); 4] = [
        ("not toml [", &[]),
        ("version = 2\nservers = [\"sftp://nas.example/\"]", &[]),
        ("version = 1", &[]),
        (
            "version = 1\nservers = [\"sftp://ann:topsecret@nas.example/\", \"/home\", \"::\"]",
            &["sftp://ann@nas.example/"],
        ),
    ];
    let dir = tempfile::tempdir().expect("state dir");
    let path = dir.path().join(FILE_NAME);
    for (contents, expected) in cases {
        std::fs::write(&path, contents).expect("write");
        assert_eq!(addresses(&path), expected, "{contents}");
    }
}

#[test]
fn an_address_is_matched_to_its_mount() {
    for (address, mount, same) in [
        (
            "smb://nas.example/media/films",
            "smb://NAS.example/media/",
            true,
        ),
        (
            "smb://ann@nas.example/media",
            "smb://nas.example/media/",
            true,
        ),
        (
            "smb://ann@nas.example/media",
            "smb://bob@nas.example/media/",
            false,
        ),
        ("smb://nas.example/media", "smb://nas.example/music/", false),
        ("sftp://nas.example/srv", "sftp://nas.example:2222/", false),
        ("sftp://nas.example/", "ftp://nas.example/", false),
        ("sftp://nas.example/a@b", "sftp://nas.example/", true),
        ("/home", "sftp://nas.example/", false),
    ] {
        let (address, mount) = (Location::uri(address), Location::uri(mount));
        assert_eq!(same_mount(&address, &mount), same, "{address:?} {mount:?}");
    }
}
