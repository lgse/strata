// SPDX-License-Identifier: MIT

use super::*;

#[test]
fn valid_location_input_navigates_through_the_controller() {
    let browser = Browser::new(Rc::new(FakeFileSource));
    let events = Rc::new(RefCell::new(Vec::new()));
    let observed = events.clone();
    browser.observe(move |event| observed.borrow_mut().push(event.clone()));
    browser.navigate(Location::local("/fixture"));
    events.borrow_mut().clear();

    assert_eq!(browser.navigate_input("/accepted"), Ok(()));

    assert_eq!(
        browser.active_location(),
        Some(Location::local("/accepted"))
    );
    assert!(events.borrow().iter().any(|event| matches!(
        event,
        BrowserEvent::ColumnAdded { depth: 0, location }
            if location == &Location::local("/accepted")
    )));
}

#[test]
fn location_input_expands_trimmed_home_relative_paths() {
    let browser = Browser::new(Rc::new(FakeFileSource));
    let home = glib::home_dir();

    assert_eq!(browser.navigate_input("  ~  "), Ok(()));
    assert_eq!(browser.active_location(), Some(Location::local(&home)));

    assert_eq!(browser.navigate_input("  ~/Documents  "), Ok(()));
    assert_eq!(
        browser.active_location(),
        Some(Location::local(home.join("Documents")))
    );
}

#[test]
fn home_relative_input_preserves_the_native_home_path() {
    let home = Path::new("/home/fixture");

    assert_eq!(
        location_from_input_with_home("~//Documents", None, home),
        Ok(Location::local("/home/fixture/Documents"))
    );
}

#[test]
fn typed_paths_drop_trailing_slashes_so_files_reveal() {
    let home = Path::new("/home/fixture");

    let file = location_from_input_with_home("/fixture/report.pdf/", None, home)
        .expect("a trailing slash is still a valid typed path");
    assert_eq!(
        file.native_path().map(Path::as_os_str),
        Some(OsStr::new("/fixture/report.pdf"))
    );

    let home_file = location_from_input_with_home("~/Documents/report.pdf/", None, home)
        .expect("a home-relative trailing slash is still valid");
    assert_eq!(
        home_file.native_path().map(Path::as_os_str),
        Some(OsStr::new("/home/fixture/Documents/report.pdf"))
    );

    let root = location_from_input_with_home("/", None, home).expect("the root stays the root");
    assert_eq!(
        root.native_path().map(Path::as_os_str),
        Some(OsStr::new("/"))
    );
}

#[test]
fn other_users_home_shorthand_is_rejected() {
    assert!(matches!(
        location_from_input_with_home("~other-user/Documents", None, Path::new("/home/fixture")),
        Err(LocationValidationError::UnsupportedShorthand(_))
    ));
}

#[test]
fn typed_absolute_and_home_paths_resolve_dot_segments_lexically() {
    use std::os::unix::ffi::OsStrExt;

    let home = Path::new("/home/fixture");
    for (input, expected) in [
        ("/fixture/documents/../pictures", "/fixture/pictures"),
        ("~/../", "/home"),
        ("~/./Documents/../Music/", "/home/fixture/Music"),
        ("/tmp/./../tmp/", "/tmp"),
        ("/..", "/"),
        ("/fixture/report.pdf/..", "/fixture"),
    ] {
        assert_eq!(
            location_from_input_with_home(input, None, home)
                .map(|location| location.native_path().map(Path::to_path_buf)),
            Ok(Some(PathBuf::from(expected))),
            "{input}"
        );
    }

    let dotted_home = Path::new("/home/other/../fixture");
    for input in ["~", "~/"] {
        assert_eq!(
            location_from_input_with_home(input, None, dotted_home)
                .map(|location| location.native_path().map(Path::to_path_buf)),
            Ok(Some(PathBuf::from("/home/fixture"))),
            "{input}"
        );
    }

    let home = Path::new(OsStr::from_bytes(b"/home/f\xffx"));
    for (input, expected) in [
        ("~/Documents/..", home.to_path_buf()),
        ("~/Documents/../Music", home.join("Music")),
    ] {
        assert_eq!(
            location_from_input_with_home(input, None, home)
                .map(|location| location.native_path().map(Path::to_path_buf)),
            Ok(Some(expected)),
            "{input}"
        );
    }
}

#[test]
fn pasted_paths_read_shell_quoting_and_file_uris_as_the_literal_path() {
    use std::os::unix::ffi::OsStrExt;

    let home = Path::new("/home/fixture");
    for (input, expected) in [
        (
            r"/path/with\ spaces/file.txt",
            &b"/path/with spaces/file.txt"[..],
        ),
        (
            r#""/path/with spaces/file.txt""#,
            b"/path/with spaces/file.txt",
        ),
        (
            "' /path/with spaces/file.txt '",
            b"/path/with spaces/file.txt",
        ),
        (
            r"/tmp/archive\ \(final\)\ v1.2.tar.gz",
            b"/tmp/archive (final) v1.2.tar.gz",
        ),
        (r"'/tmp/it'\''s here'", b"/tmp/it's here"),
        (r#"'/tmp/it'"'"'s here'"#, b"/tmp/it's here"),
        (
            r#""/tmp/\$draft \"v2\" \final""#,
            br#"/tmp/$draft "v2" \final"#,
        ),
        ("'/tmp/line\nbreak'", b"/tmp/line\nbreak"),
        (
            r"/mnt/Mass\ 1/$'bad\xff\nname.txt'",
            b"/mnt/Mass 1/bad\xff\nname.txt",
        ),
        (r"~/folder\ name", b"/home/fixture/folder name"),
        ("'~/folder name'", b"/home/fixture/folder name"),
        (
            "file:///path/with%20spaces/file.txt",
            b"/path/with spaces/file.txt",
        ),
        (
            "'file://localhost/tmp/My%20Documents/'",
            b"/tmp/My Documents",
        ),
        ("FILE:///tmp/bad%FF/", b"/tmp/bad\xff"),
        // A backslash before a letter is no shell escape, so the whole path is literal.
        (r"/tmp/My\ Documents\notes", br"/tmp/My\ Documents\notes"),
        (r"/tmp/report\ (1).txt", br"/tmp/report\ (1).txt"),
        ("/tmp/$draft `v2` (1)", b"/tmp/$draft `v2` (1)"),
        ("/home/fixture/bob's notes", b"/home/fixture/bob's notes"),
        ("/srv/Mom's and Dad's", b"/srv/Mom's and Dad's"),
        (r"$'/tmp/nul\0byte'", br"$'/tmp/nul\0byte'"),
    ] {
        assert_eq!(
            location_from_input_with_home(input, None, home)
                .map(|location| location.native_path().map(Path::to_path_buf)),
            Ok(Some(PathBuf::from(OsStr::from_bytes(expected)))),
            "{input}"
        );
    }

    assert_eq!(
        location_from_input_with_home("'child dir'/sub", Some(Path::new("/fixture")), home),
        Ok(Location::local("/fixture/child dir/sub"))
    );
    assert_eq!(
        location_from_input_with_home(" 'SMB://host/share' ", None, home),
        Ok(Location::uri("smb://host/share"))
    );
}

#[test]
fn pasted_paths_that_stay_unsupported_after_unquoting_are_rejected() {
    let home = Path::new("/home/fixture");
    for (input, expected) in [
        ("''", LocationValidationError::Empty),
        (
            "file://other-host/tmp/report.pdf",
            LocationValidationError::UnsupportedShorthand(""),
        ),
        ("file:///tmp/a%2Fb", LocationValidationError::InvalidUri),
        (
            "'~other-user/Documents'",
            LocationValidationError::UnsupportedShorthand(""),
        ),
        (
            "'user@host:path'",
            LocationValidationError::UnsupportedShorthand(""),
        ),
        (
            "\"https://example.com/files\"",
            LocationValidationError::UnsupportedScheme("https".into()),
        ),
        (r#""'/tmp/nested'""#, LocationValidationError::NotAbsolute),
    ] {
        let result = location_from_input_with_home(input, None, home).and_then(|location| {
            match location.native_path() {
                Some(path) if !path.is_absolute() => Err(LocationValidationError::NotAbsolute),
                _ => Ok(location),
            }
        });
        assert_eq!(
            result.map_err(|error| std::mem::discriminant(&error)),
            Err(std::mem::discriminant(&expected)),
            "{input}"
        );
    }
}

#[test]
fn sidebar_location_navigation_validates_uris_but_navigates_native_paths_directly() {
    let remote_browser = Browser::new(Rc::new(NotMountedFileSource));
    let events = Rc::new(RefCell::new(Vec::new()));
    let observed = events.clone();
    remote_browser.observe(move |event| observed.borrow_mut().push(event.clone()));

    let remote = Location::uri("smb://host/share");
    remote_browser.navigate_location(remote.clone(), true);

    assert!(events.borrow().iter().any(|event| matches!(
        event,
        BrowserEvent::LocationNavigationRejected {
            error: LocationValidationError::NotMounted(location),
            ..
        } if location == &remote
    )));
    assert_eq!(remote_browser.active_location(), None);

    let native_browser = Browser::new(Rc::new(RejectingFileSource));
    let native = Location::local("/saved/bookmark");
    native_browser.navigate_location(native.clone(), true);

    assert_eq!(native_browser.active_location(), Some(native));
}

#[test]
fn location_input_accepts_uri_schemes_for_local_and_remote_locations() {
    let browser = Browser::new(Rc::new(FakeFileSource));
    browser.navigate(Location::local("/fixture"));

    assert_eq!(browser.navigate_input("smb://192.168.1.220/share"), Ok(()));
    assert_eq!(
        browser.active_location(),
        Some(Location::uri("smb://192.168.1.220/share"))
    );

    assert_eq!(browser.navigate_input("sftp://user@host:2222/path"), Ok(()));
    assert_eq!(
        browser.active_location(),
        Some(Location::uri("sftp://user@host:2222/path"))
    );

    let typed = Location::uri("smb://host/share/caf%C3%A9%20x");
    assert_eq!(browser.navigate_input("smb://host/share/café x"), Ok(()));
    assert_eq!(browser.active_location(), Some(typed.clone()));
    assert_eq!(
        typed
            .child(std::ffi::OsStr::new("a"))
            .and_then(|child| child.parent()),
        Some(typed),
        "typed text takes the encoded form of its listed children"
    );

    assert_eq!(browser.navigate_input("/regular/absolute/path"), Ok(()));
    assert_eq!(
        browser.active_location(),
        Some(Location::local("/regular/absolute/path"))
    );

    for (typed, root) in [
        ("network:///", "network:///"),
        ("network://", "network:///"),
        ("network:", "network:///"),
        ("Trash:", "trash:///"),
        ("trash://", "trash:///"),
    ] {
        assert_eq!(browser.navigate_input(typed), Ok(()), "{typed}");
        assert_eq!(
            browser.active_location(),
            Some(Location::uri(root)),
            "{typed}"
        );
    }
    assert_eq!(browser.navigate_input("recent:///"), Ok(()));
    assert_eq!(browser.active_location(), Some(Location::uri("recent:///")));
    assert_eq!(browser.navigate_input("recent://"), Ok(()));
    assert!(
        browser
            .active_location()
            .is_some_and(|location| location.is_recent_root())
    );
}

#[test]
fn relative_input_resolves_only_against_a_given_native_folder() {
    let browser = Browser::new(Rc::new(FakeFileSource));
    browser.navigate(Location::local("/fixture"));
    let base = Some(Path::new("/fixture"));

    assert_eq!(
        browser.navigate_input("child/grandchild/"),
        Err(LocationValidationError::NotAbsolute),
        "the location bar still requires an absolute path"
    );
    assert_eq!(browser.active_location(), Some(Location::local("/fixture")));

    for (input, expected) in [
        (
            "child/grandchild/",
            Location::local("/fixture/child/grandchild"),
        ),
        ("./child/../../sibling", Location::local("/sibling")),
        ("../../..", Location::local("/")),
        ("/absolute", Location::local("/absolute")),
        ("/absolute/../sibling", Location::local("/sibling")),
        (
            "~/Documents",
            Location::local(glib::home_dir().join("Documents")),
        ),
        (
            "~/Documents/../Music",
            Location::local(glib::home_dir().join("Music")),
        ),
        (
            "smb://host/share/sub",
            Location::uri("smb://host/share/sub"),
        ),
        ("network:", Location::uri("network:///")),
    ] {
        browser.navigate(Location::local("/fixture"));
        assert_eq!(
            browser.navigate_input_located(input, base).map(|_| ()),
            Ok(()),
            "{input}"
        );
        assert_eq!(browser.active_location(), Some(expected), "{input}");
    }

    browser.navigate(Location::local("/fixture"));
    assert!(matches!(
        browser.navigate_input_located("user@host:path", base),
        Err(LocationValidationError::UnsupportedShorthand(_))
    ));
    assert_eq!(browser.active_location(), Some(Location::local("/fixture")));
}

#[test]
fn typed_remote_addresses_drop_the_query_and_fragment_gvfs_would_mount() {
    let browser = Browser::new(Rc::new(FakeFileSource));
    for (input, expected) in [
        ("sftp://host/served?tok=QTOKEN#frag", "sftp://host/served"),
        (
            "sftp://user@host:2222/?tok=QTOKEN",
            "sftp://user@host:2222/",
        ),
        ("smb://host/my share#frag", "smb://host/my%20share"),
        ("ftp://host/pub/a%2Fb?x=%FF", "ftp://host/pub/a%2Fb"),
        ("sftp://hé/x?q=1#top", "sftp://hé/x"),
        ("sftp://hé/x#frag?notquery", "sftp://hé/x"),
        ("sftp://h%C3%A9/x?q=1", "sftp://h%C3%A9/x"),
        ("sftp://hé?q=1", "sftp://hé"),
        (
            "sftp://u%3F1@hé:2222/path?q=1#frag",
            "sftp://u%3F1@hé:2222/path",
        ),
        ("mtp://München_Phone/DCIM?a=1#b", "mtp://München_Phone/DCIM"),
        ("smb://büro.local/share#frag", "smb://büro.local/share"),
        (
            "mtp://[usb:001,002]/Internal%20storage?q=1#top",
            "mtp://[usb:001,002]/Internal%20storage",
        ),
        (
            "mtp://[usb:001,002]/Internal storage?q=1",
            "mtp://[usb:001,002]/Internal%20storage",
        ),
        (
            "sftp://host/dir/a%3Fb%23c?q=1#frag",
            "sftp://host/dir/a%3Fb%23c",
        ),
    ] {
        browser.navigate(Location::local("/fixture"));
        assert_eq!(browser.navigate_input(input), Ok(()), "{input}");
        assert_eq!(
            browser.active_location(),
            Some(Location::uri(expected)),
            "{input}"
        );
    }
}

#[test]
fn location_input_accepts_mtp_uris_and_validates_their_syntax() {
    let browser = Browser::new(Rc::new(FakeFileSource));
    for (input, expected) in [
        ("mtp://host/phone", "mtp://host/phone"),
        ("MTP://host/phone", "mtp://host/phone"),
        (
            "mtp://[usb:001,002]/Internal%20storage",
            "mtp://[usb:001,002]/Internal%20storage",
        ),
        (
            "mtp://[usb:001,002]/Internal storage",
            "mtp://[usb:001,002]/Internal%20storage",
        ),
        (
            "mtp://OnePlus_%E4%B8%80%E5%8A%A0_Ace_5_Pro_9d231cfe/DCIM",
            "mtp://OnePlus_%E4%B8%80%E5%8A%A0_Ace_5_Pro_9d231cfe/DCIM",
        ),
    ] {
        browser.navigate(Location::local("/fixture"));
        assert_eq!(browser.navigate_input(input), Ok(()), "{input}");
        assert_eq!(
            browser.active_location(),
            Some(Location::uri(expected)),
            "{input}"
        );
    }

    browser.navigate(Location::local("/fixture"));
    for invalid in ["mtp://[]/", "mtp://[usb:001,002/", "mtp://[usb:002%ZZ]/"] {
        assert_eq!(
            browser.navigate_input(invalid),
            Err(LocationValidationError::InvalidUri),
            "{invalid}"
        );
        assert_eq!(
            browser.active_location(),
            Some(Location::local("/fixture")),
            "{invalid}"
        );
    }
}

#[test]
fn location_input_rejects_unsupported_uri_schemes() {
    let browser = Browser::new(Rc::new(FakeFileSource));
    browser.navigate(Location::local("/fixture"));

    for uri in ["https://example.com/files", "custom://host/path"] {
        assert!(matches!(
            browser.navigate_input(uri),
            Err(LocationValidationError::UnsupportedScheme(_))
        ));
        assert_eq!(browser.active_location(), Some(Location::local("/fixture")));
    }

    assert_eq!(browser.navigate_input("SMB://host/share"), Ok(()));
    assert_eq!(
        browser.active_location(),
        Some(Location::uri("smb://host/share"))
    );
}

#[test]
fn location_input_rejects_unc_and_scp_shorthand_with_a_helpful_message() {
    let browser = Browser::new(Rc::new(FakeFileSource));
    browser.navigate(Location::local("/fixture"));

    for shorthand in [
        r"\\host\share",
        r"smb:\\192.168.1.220",
        "//host/share",
        "//192.168.1.220",
        "user@host:path",
        "alice@host:path",
        "alice@host:/srv/data",
        "alice@host:/var/log",
        "alice@host:",
        "user.name@10.0.0.1:dir",
        "user@192.168.1.10:share",
        "'alice@host:path'",
    ] {
        assert!(
            matches!(
                browser.navigate_input(shorthand),
                Err(LocationValidationError::UnsupportedShorthand(_))
            ),
            "{shorthand}"
        );
        assert_eq!(
            browser.active_location(),
            Some(Location::local("/fixture")),
            "{shorthand}"
        );
    }
}

#[test]
fn local_paths_with_at_and_colon_are_not_rejected_as_scp_shorthand() {
    let browser = Browser::new(Rc::new(FakeFileSource));
    let home = Path::new("/home/fixture");

    for (input, expected) in [
        ("/tmp/a@b:c", "/tmp/a@b:c"),
        ("/home/a@b:c", "/home/a@b:c"),
        (
            "/home/user/Mail/cur/12345.host@domain:2,S",
            "/home/user/Mail/cur/12345.host@domain:2,S",
        ),
        ("'/tmp/a@b:c'", "/tmp/a@b:c"),
    ] {
        browser.navigate(Location::local("/fixture"));
        assert_eq!(browser.navigate_input(input), Ok(()), "{input}");
        assert_eq!(
            browser.active_location(),
            Some(Location::local(expected)),
            "{input}"
        );
    }

    let real_home = glib::home_dir();
    for (input, relative) in [
        ("~/a@b:c", "a@b:c"),
        (
            "~/Mail/cur/12345.host@domain:2,S",
            "Mail/cur/12345.host@domain:2,S",
        ),
    ] {
        assert_eq!(
            location_from_input_with_home(input, None, home),
            Ok(Location::local(home.join(relative))),
            "{input}"
        );
        browser.navigate(Location::local("/fixture"));
        assert_eq!(browser.navigate_input(input), Ok(()), "{input}");
        assert_eq!(
            browser.active_location(),
            Some(Location::local(real_home.join(relative))),
            "{input}"
        );
    }

    let base = Some(Path::new("/fixture/sub"));
    for (input, expected) in [
        ("./a@b:c", "/fixture/sub/a@b:c"),
        ("../a@b:c", "/fixture/a@b:c"),
        ("@host:path", "/fixture/sub/@host:path"),
        ("'@host:path'", "/fixture/sub/@host:path"),
        ("my folder@host:2,S", "/fixture/sub/my folder@host:2,S"),
        ("alice@my host:2,S", "/fixture/sub/alice@my host:2,S"),
        ("12:30@room:notes", "/fixture/sub/12:30@room:notes"),
    ] {
        browser.navigate(Location::local("/fixture"));
        assert_eq!(
            browser.navigate_input_located(input, base).map(|_| ()),
            Ok(()),
            "{input}"
        );
        assert_eq!(
            browser.active_location(),
            Some(Location::local(expected)),
            "{input}"
        );
    }

    browser.navigate(Location::local("/fixture"));
    for relative in ["./a@b:c", "../a@b:c", "@host:path"] {
        assert_eq!(
            browser.navigate_input(relative),
            Err(LocationValidationError::NotAbsolute),
            "{relative}"
        );
    }
}

#[test]
fn location_input_rejects_uris_with_an_embedded_password() {
    let browser = Browser::new(Rc::new(FakeFileSource));
    browser.navigate(Location::local("/fixture"));

    for uri in [
        "smb://user:secret@host/share",
        "smb://user;password=secret@host/share",
        "smb://DOMAIN;alice:secret@corp.local/share",
        "smb://DOMAIN;alice%3Asecret@corp.local/share",
        "sftp://alice;auth=secret@host/path",
    ] {
        assert_eq!(
            browser.navigate_input(uri),
            Err(LocationValidationError::EmbeddedCredential),
            "{uri}"
        );
        assert_eq!(browser.active_location(), Some(Location::local("/fixture")));
    }

    for uri in [
        "smb://DOMAIN;alice@corp.local/share",
        "smb://DOMAIN;bob@corp.local/share",
    ] {
        assert_eq!(browser.navigate_input(uri), Ok(()), "{uri}");
        assert_eq!(browser.active_location(), Some(Location::uri(uri)));
    }
}

#[test]
fn location_input_reports_the_target_location_when_not_mounted() {
    let browser = Browser::new(Rc::new(NotMountedFileSource));
    let events = Rc::new(RefCell::new(Vec::new()));
    let observed = events.clone();
    browser.observe(move |event| observed.borrow_mut().push(event.clone()));
    browser.navigate(Location::local("/fixture"));
    events.borrow_mut().clear();

    assert_eq!(browser.navigate_input("smb://192.168.1.220/share"), Ok(()));
    assert!(events.borrow().iter().any(|event| matches!(
        event,
        BrowserEvent::LocationNavigationRejected {
            error: LocationValidationError::NotMounted(location),
            ..
        } if location == &Location::uri("smb://192.168.1.220/share")
    )));
    assert_eq!(browser.active_location(), Some(Location::local("/fixture")));
}

#[test]
fn descending_into_an_unmounted_location_reports_it_for_retry() {
    let browser = Browser::new(Rc::new(NotMountedFileSource));
    let events = Rc::new(RefCell::new(Vec::new()));
    let observed = events.clone();
    browser.observe(move |event| observed.borrow_mut().push(event.clone()));
    browser.navigate(Location::local("/fixture"));
    events.borrow_mut().clear();

    browser.descend(0, Location::uri("smb://192.168.1.220/share"));

    assert_eq!(browser.active_location(), Some(Location::local("/fixture")));
    assert!(events.borrow().iter().any(|event| matches!(
        event,
        BrowserEvent::NavigationRejected {
            parent_depth: 0,
            error: LocationValidationError::NotMounted(location),
            ..
        } if location == &Location::uri("smb://192.168.1.220/share")
    )));
}

#[test]
fn rejected_directory_activation_preserves_navigation_state() {
    let browser = Browser::new(Rc::new(RejectingFileSource));
    let events = Rc::new(RefCell::new(Vec::new()));
    let observed = events.clone();
    browser.observe(move |event| observed.borrow_mut().push(event.clone()));
    browser.navigate(Location::local("/fixture"));
    events.borrow_mut().clear();

    browser.descend(0, Location::local("/fixture/restricted"));

    assert_eq!(browser.active_location(), Some(Location::local("/fixture")));
    assert!(
        events
            .borrow()
            .iter()
            .any(|event| matches!(event, BrowserEvent::NavigationRejected { .. }))
    );
    assert!(
        !events
            .borrow()
            .iter()
            .any(|event| matches!(event, BrowserEvent::ColumnAdded { depth: 1, .. }))
    );
}

#[test]
fn rejected_location_input_preserves_navigation_state() {
    let browser = Browser::new(Rc::new(RejectingFileSource));
    let events = Rc::new(RefCell::new(Vec::new()));
    let observed = events.clone();
    browser.observe(move |event| observed.borrow_mut().push(event.clone()));
    browser.navigate(Location::local("/fixture"));
    events.borrow_mut().clear();

    assert_eq!(browser.navigate_input("/restricted"), Ok(()));

    assert_eq!(browser.active_location(), Some(Location::local("/fixture")));
    assert!(matches!(
        events.borrow().as_slice(),
        [BrowserEvent::LocationNavigationRejected {
            error: LocationValidationError::Inaccessible,
            ..
        }]
    ));
}

#[test]
fn invalid_location_text_is_rejected_before_the_provider() {
    let browser = Browser::new(Rc::new(FakeFileSource));
    browser.navigate(Location::local("/fixture"));

    assert_eq!(
        browser.navigate_input(""),
        Err(LocationValidationError::Empty)
    );
    assert_eq!(
        browser.navigate_input("   "),
        Err(LocationValidationError::Empty)
    );
    assert_eq!(
        browser.navigate_input("relative/path"),
        Err(LocationValidationError::NotAbsolute)
    );
    assert_eq!(browser.active_location(), Some(Location::local("/fixture")));
}

pub(super) struct TypedPathSource {
    files: HashSet<Location>,
    errors: HashMap<Location, LocationValidationError>,
    listing: Vec<FileEntry>,
}

impl TypedPathSource {
    pub(super) fn containing(file: Location, listing: Vec<FileEntry>) -> Self {
        Self {
            files: HashSet::from([file]),
            errors: HashMap::new(),
            listing,
        }
    }
}

impl FileSource for TypedPathSource {
    fn validate_location(&self, location: &Location) -> Result<(), LocationValidationError> {
        if let Some(error) = self.errors.get(location) {
            return Err(error.clone());
        }
        if self.files.contains(location) {
            return Err(LocationValidationError::NotDirectory);
        }
        Ok(())
    }

    fn enumerate(&self, request: DirectoryRequest, emit: Rc<dyn Fn(DirectoryEvent)>) -> LoadHandle {
        if self
            .files
            .iter()
            .any(|file| file.parent().as_ref() == Some(&request.location))
        {
            emit(DirectoryEvent::Batch {
                request_id: request.id,
                entries: self.listing.clone(),
            });
        }
        emit(DirectoryEvent::Finished {
            request_id: request.id,
            truncated: false,
            can_trash: None,
            can_delete: None,
        });
        LoadHandle::new(|| {})
    }
}

struct RefreshingTypedPathSource {
    file: Location,
    enumerations: Cell<usize>,
    initial_listing: Vec<FileEntry>,
    refreshed_listing: Vec<FileEntry>,
}

type ValidationEmit = Rc<dyn Fn(Result<(), LocationValidationError>)>;

struct NestedValidationSource {
    file: Location,
    parent_validation: RefCell<Option<ValidationEmit>>,
    parent_cancelled: Rc<Cell<bool>>,
    parent_listing: Vec<FileEntry>,
}

impl FileSource for NestedValidationSource {
    fn validate_location(&self, _location: &Location) -> Result<(), LocationValidationError> {
        Ok(())
    }

    fn validate_location_async(
        &self,
        location: Location,
        emit: Rc<dyn Fn(Result<(), LocationValidationError>)>,
    ) -> LoadHandle {
        if location == self.file {
            emit(Err(LocationValidationError::NotDirectory));
            return LoadHandle::new(|| {});
        }
        self.parent_validation.replace(Some(emit));
        let cancelled = self.parent_cancelled.clone();
        LoadHandle::new(move || cancelled.set(true))
    }

    fn enumerate(&self, request: DirectoryRequest, emit: Rc<dyn Fn(DirectoryEvent)>) -> LoadHandle {
        if self.file.parent().as_ref() == Some(&request.location) {
            emit(DirectoryEvent::Batch {
                request_id: request.id,
                entries: self.parent_listing.clone(),
            });
        }
        emit(DirectoryEvent::Finished {
            request_id: request.id,
            truncated: false,
            can_trash: None,
            can_delete: None,
        });
        LoadHandle::new(|| {})
    }
}

impl FileSource for RefreshingTypedPathSource {
    fn validate_location(&self, location: &Location) -> Result<(), LocationValidationError> {
        if location == &self.file {
            Err(LocationValidationError::NotDirectory)
        } else {
            Ok(())
        }
    }

    fn enumerate(&self, request: DirectoryRequest, emit: Rc<dyn Fn(DirectoryEvent)>) -> LoadHandle {
        let enumeration = self.enumerations.get();
        self.enumerations.set(enumeration + 1);
        emit(DirectoryEvent::Batch {
            request_id: request.id,
            entries: if enumeration == 0 {
                self.initial_listing.clone()
            } else {
                self.refreshed_listing.clone()
            },
        });
        emit(DirectoryEvent::Finished {
            request_id: request.id,
            truncated: false,
            can_trash: None,
            can_delete: None,
        });
        LoadHandle::new(|| {})
    }
}

pub(super) fn listing_file(location: Location, name: &str, is_hidden: bool) -> FileEntry {
    FileEntry {
        location,
        native_name: OsString::from(name),
        thumbnail_path: None,
        display_name: name.to_owned(),
        kind: EntryKind::File,
        size: MetadataValue::Unknown,
        modified_unix_seconds: MetadataValue::Unknown,
        created_unix_seconds: MetadataValue::Unknown,
        recent_unix_seconds: MetadataValue::Unknown,
        is_hidden,
        mode: MetadataValue::Unknown,
        image_dimensions: MetadataValue::Unknown,
        child_count: MetadataValue::Unknown,
        duration_seconds: MetadataValue::Unknown,
        listable: MetadataValue::Unknown,
        recent_uri: None,
    }
}

pub(super) fn record_reveal_pending_on_column_added(
    browser: &Rc<Browser>,
) -> Rc<RefCell<Vec<bool>>> {
    let recorded = Rc::new(RefCell::new(Vec::new()));
    let observed = recorded.clone();
    let weak = Rc::downgrade(browser);
    browser.observe(move |event| {
        if let (BrowserEvent::ColumnAdded { depth, .. }, Some(browser)) = (event, weak.upgrade()) {
            let snapshot = browser.column_snapshot(*depth).expect("added column");
            observed.borrow_mut().push(snapshot.reveal_pending);
        }
    });
    recorded
}

pub(super) fn selected_locations(browser: &Browser) -> Vec<Location> {
    browser
        .selected_entries()
        .iter()
        .map(|entry| entry.location.clone())
        .collect()
}

#[test]
fn location_input_naming_a_file_reveals_it_inside_its_parent() {
    let file = Location::local("/fixture/report.pdf");
    let browser = Browser::new(Rc::new(TypedPathSource::containing(
        file.clone(),
        vec![
            listing_file(Location::local("/fixture/notes.txt"), "notes.txt", false),
            listing_file(file.clone(), "report.pdf", false),
        ],
    )));
    browser.navigate(Location::local("/start"));
    let reveal_pending_on_add = record_reveal_pending_on_column_added(&browser);
    let preview_requested = Rc::new(RefCell::new(Vec::new()));
    let preview_sink = preview_requested.clone();
    browser.observe(move |event| {
        if let BrowserEvent::PreviewRequested { entry, automatic } = event {
            preview_sink
                .borrow_mut()
                .push((entry.location.clone(), *automatic));
        }
    });

    assert_eq!(browser.navigate_input("/fixture/report.pdf"), Ok(()));

    assert_eq!(browser.active_location(), Some(Location::local("/fixture")));
    assert_eq!(selected_locations(&browser), vec![file.clone()]);
    assert_eq!(*reveal_pending_on_add.borrow(), [true]);
    assert!(!browser.column_snapshot(0).expect("column").reveal_pending);
    assert_eq!(*preview_requested.borrow(), vec![(file, false)]);
}

#[test]
fn pasted_quoted_file_paths_reveal_the_file_inside_its_parent() {
    let file = Location::local("/fixture/annual report.pdf");
    for input in [
        r"/fixture/annual\ report.pdf",
        "  '/fixture/annual report.pdf'  ",
        "file:///fixture/annual%20report.pdf",
    ] {
        let browser = Browser::new(Rc::new(TypedPathSource::containing(
            file.clone(),
            vec![listing_file(file.clone(), "annual report.pdf", false)],
        )));
        browser.navigate(Location::local("/start"));

        assert_eq!(browser.navigate_input(input), Ok(()), "{input}");

        assert_eq!(
            browser.active_location(),
            Some(Location::local("/fixture")),
            "{input}"
        );
        assert_eq!(selected_locations(&browser), vec![file.clone()], "{input}");
    }
}

#[test]
fn leaving_a_pending_typed_file_reveal_drops_its_preview() {
    let file = Location::local("/fixture/report.pdf");
    type Leave = fn(&Rc<Browser>, &NestedValidationSource);
    let routes: [(&str, Leave); 4] = [
        ("history", |browser, _| {
            browser.navigate(Location::local("/start"));
            assert_eq!(browser.navigate_input("/fixture/report.pdf"), Ok(()));
            browser.back();
        }),
        ("navigate", |browser, _| {
            browser.navigate(Location::local("/start"));
            assert_eq!(browser.navigate_input("/fixture/report.pdf"), Ok(()));
            browser.navigate(Location::local("/elsewhere"));
            browser.back();
            browser.back();
        }),
        ("rejected", |browser, source| {
            assert_eq!(browser.navigate_input("/fixture/report.pdf"), Ok(()));
            let parent_validation = source.parent_validation.take().expect("parent validation");
            parent_validation(Err(LocationValidationError::Inaccessible));
        }),
        ("descend", |browser, source| {
            assert_eq!(browser.navigate_input("/fixture/report.pdf"), Ok(()));
            browser.descend(0, Location::local("/fixture/sub"));
            let child_validation = source.parent_validation.take().expect("child validation");
            child_validation(Ok(()));
        }),
    ];
    for (route, leave) in routes {
        let source = Rc::new(NestedValidationSource {
            file: file.clone(),
            parent_validation: RefCell::new(None),
            parent_cancelled: Rc::new(Cell::new(false)),
            parent_listing: vec![listing_file(file.clone(), "report.pdf", false)],
        });
        let browser = Browser::new(source.clone());
        browser.navigate(Location::local("/fixture"));
        let preview_requested = Rc::new(RefCell::new(Vec::new()));
        let preview_sink = preview_requested.clone();
        browser.observe(move |event| {
            if let BrowserEvent::PreviewRequested { entry, .. } = event {
                preview_sink.borrow_mut().push(entry.location.clone());
            }
        });

        leave(&browser, &source);
        assert!(
            browser.reveal_monitored_locations(
                Location::local("/fixture"),
                std::slice::from_ref(&file)
            ),
            "{route}: the file should be selectable again"
        );

        assert_eq!(selected_locations(&browser), vec![file.clone()], "{route}");
        assert!(
            preview_requested.borrow().is_empty(),
            "{route}: abandoned typed path must not preview {:?}",
            preview_requested.borrow()
        );
    }
}

#[test]
fn location_input_naming_a_file_in_an_already_open_folder_opens_preview() {
    let file = Location::local("/fixture/report.pdf");
    let browser = Browser::new(Rc::new(TypedPathSource::containing(
        file.clone(),
        vec![
            listing_file(Location::local("/fixture/notes.txt"), "notes.txt", false),
            listing_file(file.clone(), "report.pdf", false),
        ],
    )));
    browser.navigate(Location::local("/fixture"));

    let preview_requested = Rc::new(RefCell::new(Vec::new()));
    let preview_sink = preview_requested.clone();
    browser.observe(move |event| {
        if let BrowserEvent::PreviewRequested { entry, automatic } = event {
            preview_sink
                .borrow_mut()
                .push((entry.location.clone(), *automatic));
        }
    });

    assert_eq!(browser.navigate_input("/fixture/report.pdf"), Ok(()));
    assert_eq!(selected_locations(&browser), vec![file.clone()]);
    assert_eq!(*preview_requested.borrow(), vec![(file, false)]);
}

#[test]
fn location_input_naming_a_remote_file_reveals_it_inside_its_parent() {
    let file = Location::uri("sftp://host/share/report.pdf");
    let browser = Browser::new(Rc::new(TypedPathSource::containing(
        file.clone(),
        vec![
            listing_file(
                Location::uri("sftp://host/share/notes.txt"),
                "notes.txt",
                false,
            ),
            listing_file(file.clone(), "report.pdf", false),
        ],
    )));
    browser.navigate(Location::local("/start"));

    assert_eq!(
        browser.navigate_input("sftp://host/share/report.pdf"),
        Ok(())
    );

    assert_eq!(
        browser.active_location(),
        Some(Location::uri("sftp://host/share"))
    );
    assert_eq!(selected_locations(&browser), vec![file]);
}

#[test]
fn synchronous_file_validation_keeps_async_parent_validation_alive() {
    let file = Location::uri("sftp://host/share/report.pdf");
    let source = Rc::new(NestedValidationSource {
        file: file.clone(),
        parent_validation: RefCell::new(None),
        parent_cancelled: Rc::new(Cell::new(false)),
        parent_listing: Vec::new(),
    });
    let browser = Browser::new(source.clone());
    browser.navigate(Location::local("/start"));
    let snapshots = Rc::new(RefCell::new(Vec::new()));
    let observed = snapshots.clone();
    let weak = Rc::downgrade(&browser);
    browser.observe_navigation(move || {
        if let Some(browser) = weak.upgrade() {
            observed
                .borrow_mut()
                .push(browser.pending_navigation_generation());
        }
    });

    assert_eq!(
        browser.navigate_input("sftp://host/share/report.pdf"),
        Ok(())
    );

    assert!(source.parent_validation.borrow().is_some());
    assert!(!source.parent_cancelled.get());
    let pending = browser
        .pending_navigation_generation()
        .expect("pending parent validation");
    assert_eq!(&*snapshots.borrow(), &[Some(pending)]);
    let complete = source.parent_validation.take().expect("parent validation");
    complete(Ok(()));
    assert_eq!(&*snapshots.borrow(), &[Some(pending), None]);
    assert_eq!(browser.active_location(), file.parent());
}

#[test]
fn location_input_naming_a_file_inside_an_open_directory_selects_it_in_place() {
    for open_child in [false, true] {
        let file = Location::local("/fixture/report.pdf");
        let browser = Browser::new(Rc::new(TypedPathSource::containing(
            file.clone(),
            vec![
                listing_file(Location::local("/fixture/notes.txt"), "notes.txt", false),
                listing_file(file.clone(), "report.pdf", false),
            ],
        )));
        let events = Rc::new(RefCell::new(Vec::new()));
        let observed = events.clone();
        browser.observe(move |event| observed.borrow_mut().push(event.clone()));
        browser.navigate(Location::local("/fixture"));
        if open_child {
            browser.descend(0, Location::local("/fixture/child"));
            assert_eq!(browser.active_depth(), Some(1));
        }
        events.borrow_mut().clear();

        assert_eq!(browser.navigate_input("/fixture/report.pdf"), Ok(()));

        assert_eq!(browser.active_location(), Some(Location::local("/fixture")));
        assert_eq!(browser.location_at(1), None);
        assert_eq!(selected_locations(&browser), vec![file]);
        assert!(events.borrow().iter().any(|event| matches!(
            event,
            BrowserEvent::SelectionSetChanged {
                take_focus: true,
                ..
            }
        )));
        assert!(!events.borrow().iter().any(|event| matches!(
            event,
            BrowserEvent::Reset | BrowserEvent::ColumnAdded { .. }
        )));
    }
}

#[test]
fn location_input_naming_a_file_through_dot_segments_reveals_it_inside_its_parent() {
    for (start, parent_already_open) in [("/start", false), ("/fixture", true)] {
        let file = Location::local("/fixture/report.pdf");
        let browser = Browser::new(Rc::new(TypedPathSource::containing(
            file.clone(),
            vec![
                listing_file(Location::local("/fixture/notes.txt"), "notes.txt", false),
                listing_file(file.clone(), "report.pdf", false),
            ],
        )));
        let events = Rc::new(RefCell::new(Vec::new()));
        let observed = events.clone();
        browser.observe(move |event| observed.borrow_mut().push(event.clone()));
        browser.navigate(Location::local(start));
        events.borrow_mut().clear();

        assert_eq!(browser.navigate_input("/fixture/a/../report.pdf"), Ok(()));

        assert_eq!(
            browser.active_location(),
            Some(Location::local("/fixture")),
            "{start}"
        );
        assert_eq!(selected_locations(&browser), vec![file], "{start}");
        let reopened = events.borrow().iter().any(|event| {
            matches!(
                event,
                BrowserEvent::Reset | BrowserEvent::ColumnAdded { .. }
            )
        });
        assert_eq!(reopened, !parent_already_open, "{start}");
    }
}

#[test]
fn location_input_uses_loaded_metadata_to_reveal_hidden_files() {
    let file = Location::local("/fixture/secret");
    let browser = Browser::new(Rc::new(TypedPathSource::containing(
        file.clone(),
        vec![listing_file(file.clone(), "secret", true)],
    )));
    browser.navigate(Location::local("/start"));
    assert!(!browser.preferences().show_hidden);

    assert_eq!(browser.navigate_input("/fixture/secret"), Ok(()));

    assert!(browser.preferences().show_hidden);
    assert_eq!(selected_locations(&browser), vec![file]);
}

#[test]
fn location_input_refreshes_an_open_parent_to_reveal_a_new_target() {
    let file = Location::local("/fixture/report.pdf");
    let notes = listing_file(Location::local("/fixture/notes.txt"), "notes.txt", false);
    let source = Rc::new(RefreshingTypedPathSource {
        file: file.clone(),
        enumerations: Cell::new(0),
        initial_listing: vec![notes.clone()],
        refreshed_listing: vec![notes, listing_file(file.clone(), "report.pdf", false)],
    });
    let browser = Browser::new(source.clone());
    browser.navigate(Location::local("/fixture"));
    assert_eq!(source.enumerations.get(), 1);

    assert_eq!(browser.navigate_input("/fixture/report.pdf"), Ok(()));

    assert_eq!(source.enumerations.get(), 2);
    assert_eq!(browser.active_location(), Some(Location::local("/fixture")));
    assert_eq!(selected_locations(&browser), vec![file]);
}

#[test]
fn location_input_reports_when_the_named_file_is_missing_from_the_loaded_parent() {
    let file = Location::local("/fixture/report.pdf");
    let browser = Browser::new(Rc::new(TypedPathSource::containing(
        file.clone(),
        vec![listing_file(
            Location::local("/fixture/notes.txt"),
            "notes.txt",
            false,
        )],
    )));
    let events = Rc::new(RefCell::new(Vec::new()));
    let observed = events.clone();
    browser.observe(move |event| observed.borrow_mut().push(event.clone()));
    browser.navigate(Location::local("/start"));
    events.borrow_mut().clear();

    assert_eq!(browser.navigate_input("/fixture/report.pdf"), Ok(()));

    assert_eq!(browser.active_location(), Some(Location::local("/fixture")));
    assert!(selected_locations(&browser).is_empty());
    assert!(events.borrow().iter().any(|event| matches!(
        event,
        BrowserEvent::LocationRevealFailed { location } if location == &file
    )));
}

#[test]
fn location_input_naming_a_file_reports_a_rejected_parent() {
    let file = Location::local("/fixture/report.pdf");
    let mut source = TypedPathSource::containing(
        file.clone(),
        vec![listing_file(file.clone(), "report.pdf", false)],
    );
    source.errors.insert(
        Location::local("/fixture"),
        LocationValidationError::Inaccessible,
    );
    let browser = Browser::new(Rc::new(source));
    let events = Rc::new(RefCell::new(Vec::new()));
    let observed = events.clone();
    browser.observe(move |event| observed.borrow_mut().push(event.clone()));
    browser.navigate(Location::local("/start"));
    events.borrow_mut().clear();

    assert_eq!(browser.navigate_input("/fixture/report.pdf"), Ok(()));

    assert_eq!(browser.active_location(), Some(Location::local("/start")));
    assert!(events.borrow().iter().any(|event| matches!(
        event,
        BrowserEvent::LocationNavigationRejected {
            error: LocationValidationError::Inaccessible,
            ..
        }
    )));
}

#[test]
fn location_input_with_dot_segments_opens_the_resolved_folder_and_parent_moves_toward_the_root() {
    let browser = Browser::new(Rc::new(FakeFileSource));
    browser.navigate(Location::local("/start"));

    assert_eq!(
        browser.navigate_input("/fixture/documents/../pictures"),
        Ok(())
    );

    let active = browser.active_location();
    assert_eq!(active, Some(Location::local("/fixture/pictures")));
    let active = active.expect("active location");
    assert_eq!(active.parent(), Some(Location::local("/fixture")));
    assert_eq!(
        active.breadcrumbs(),
        vec![
            Location::local("/"),
            Location::local("/fixture"),
            Location::local("/fixture/pictures"),
        ]
    );
}
