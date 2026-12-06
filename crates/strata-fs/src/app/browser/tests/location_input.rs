// SPDX-License-Identifier: MIT

use std::os::unix::ffi::OsStrExt;

use super::*;

#[test]
fn local_home_relative_shell_quoting_remote_uris_and_rejections() {
    let browser = Browser::new(Rc::new(FakeFileSource));
    browser.navigate(loc("/fixture"));

    let home = Path::new("/home/fixture");
    for (input, exp) in [
        ("  ~  ", "/home/fixture"),
        ("~/./Documents/../Music/", "/home/fixture/Music"),
        ("/fixture/documents/../pictures", "/fixture/pictures"),
        ("/..", "/"),
    ] {
        assert_eq!(
            location_from_input_with_home(input, None, home),
            Ok(loc(exp)),
            "{input}"
        );
    }
    let raw_home = Path::new(OsStr::from_bytes(b"/home/f\xffx"));
    assert_eq!(
        location_from_input_with_home("~/Documents/../Music", None, raw_home)
            .map(|l| l.native_path().map(Path::to_path_buf)),
        Ok(Some(raw_home.join("Music")))
    );

    // Relative input resolves only with an explicit native base.
    let base = Some(Path::new("/fixture"));
    assert_eq!(
        browser.navigate_input("child/"),
        Err(LocationValidationError::NotAbsolute)
    );
    for (input, exp) in [
        ("child/grandchild/", loc("/fixture/child/grandchild")),
        ("./child/../../sibling", loc("/sibling")),
        ("network:", uri("network:///")),
    ] {
        browser.navigate(loc("/fixture"));
        assert!(
            browser.navigate_input_located(input, base).is_ok(),
            "{input}"
        );
        assert_eq!(browser.active_location(), Some(exp), "{input}");
    }

    // Shell quoting, ANSI-C quoting, file:// URIs, and unescaped literals.
    for (input, exp) in [
        (
            r"/path/with\ spaces/file.txt",
            &b"/path/with spaces/file.txt"[..],
        ),
        (
            r#""/tmp/\$draft \"v2\" \final""#,
            br#"/tmp/$draft "v2" \final"#,
        ),
        (r"'/tmp/it'\''s here'", b"/tmp/it's here"),
        (
            r"/mnt/Mass\ 1/$'bad\xff\nname.txt'",
            b"/mnt/Mass 1/bad\xff\nname.txt",
        ),
        ("FILE:///tmp/bad%FF/", b"/tmp/bad\xff"),
        (r"$'/tmp/nul\0byte'", br"$'/tmp/nul\0byte'"),
    ] {
        let got = location_from_input_with_home(input, None, home)
            .map(|l| l.native_path().map(Path::to_path_buf));
        assert_eq!(
            got,
            Ok(Some(PathBuf::from(OsStr::from_bytes(exp)))),
            "{input}"
        );
    }

    // Remote URI normalization, query/fragment stripping, MTP brackets, and local '@' paths.
    for (input, exp) in [
        ("SMB://host/share/café x", "smb://host/share/caf%C3%A9%20x"),
        ("Trash:", "trash:///"),
        (
            "sftp://u%3F1@hé:2222/dir/a%3Fb%23c?q=1#frag",
            "sftp://u%3F1@hé:2222/dir/a%3Fb%23c",
        ),
        (
            "mtp://[usb:001,002]/Internal storage?q=1",
            "mtp://[usb:001,002]/Internal%20storage",
        ),
    ] {
        assert_eq!(browser.navigate_input(input), Ok(()), "{input}");
        assert_eq!(browser.active_location(), Some(uri(exp)), "{input}");
    }
    assert!(browser.navigate_input_located("./a@b:c", base).is_ok());
    assert_eq!(browser.active_location(), Some(loc("/fixture/a@b:c")));

    // Rejected inputs preserve active location.
    use LocationValidationError as E;
    browser.navigate(loc("/fixture"));
    for (input, exp) in [
        ("   ", E::Empty),
        ("relative/path", E::NotAbsolute),
        ("file:///tmp/a%2Fb", E::InvalidUri),
        (
            "https://example.com/files",
            E::UnsupportedScheme("https".into()),
        ),
        ("~other-user/Documents", E::UnsupportedShorthand("")),
        ("alice@host:/srv/data", E::UnsupportedShorthand("")),
        ("smb://user:secret@host/share", E::EmbeddedCredential),
    ] {
        let err = browser.navigate_input(input).expect_err(input);
        assert_eq!(
            std::mem::discriminant(&err),
            std::mem::discriminant(&exp),
            "{input}: {err:?}"
        );
        assert_eq!(browser.active_location(), Some(loc("/fixture")));
    }

    // Source validation rejections preserve state across sidebar, input, and descend.
    let remote = uri("smb://192.168.1.220/share");
    let browser = Browser::new(Rc::new(NotMountedFileSource));
    let events = observe_events(&browser);
    browser.navigate_location(remote.clone(), true);
    assert_eq!(browser.active_location(), None);
    assert!(
        has_ev!(events, BrowserEvent::LocationNavigationRejected { error: E::NotMounted(l), .. } if *l == remote)
    );
    browser.navigate(loc("/fixture"));
    events.borrow_mut().clear();
    browser.descend(0, remote.clone());
    assert!(
        has_ev!(events, BrowserEvent::NavigationRejected { parent_depth: 0, error: E::NotMounted(l), .. } if *l == remote)
    );

    let browser = Browser::new(Rc::new(RejectingFileSource));
    let events = observe_events(&browser);
    browser.navigate(loc("/fixture"));
    events.borrow_mut().clear();
    assert_eq!(browser.navigate_input("/restricted"), Ok(()));
    assert_eq!(browser.active_location(), Some(loc("/fixture")));
    assert!(matches!(
        events.borrow().as_slice(),
        [BrowserEvent::LocationNavigationRejected {
            error: E::Inaccessible,
            ..
        }]
    ));
}

pub(super) struct TypedPathSource {
    files: HashSet<Location>,
    errors: HashMap<Location, LocationValidationError>,
    listing: Vec<FileEntry>,
    refreshed_listing: Option<Vec<FileEntry>>,
    enumerations: Cell<usize>,
}

impl TypedPathSource {
    pub(super) fn containing(file: Location, listing: Vec<FileEntry>) -> Self {
        Self {
            files: HashSet::from([file]),
            errors: HashMap::new(),
            listing,
            refreshed_listing: None,
            enumerations: Cell::new(0),
        }
    }
}

impl FileSource for TypedPathSource {
    fn validate_location(&self, l: &Location) -> Result<(), LocationValidationError> {
        if let Some(err) = self.errors.get(l) {
            return Err(err.clone());
        }
        if self.files.contains(l) {
            return Err(LocationValidationError::NotDirectory);
        }
        Ok(())
    }
    fn enumerate(&self, req: DirectoryRequest, emit: DirectoryEmit) -> LoadHandle {
        let n = self.enumerations.get();
        self.enumerations.set(n + 1);
        if self
            .files
            .iter()
            .any(|f| f.parent().as_ref() == Some(&req.location))
        {
            let rows = match (&self.refreshed_listing, n) {
                (Some(r), 1..) => r.clone(),
                _ => self.listing.clone(),
            };
            emit(batch_event(req.id, rows));
        }
        emit(finish_event(req.id));
        LoadHandle::new(|| {})
    }
}

type ValidationEmit = Rc<dyn Fn(Result<(), LocationValidationError>)>;

struct NestedValidationSource {
    file: Location,
    parent_validation: RefCell<Option<ValidationEmit>>,
    parent_cancelled: Rc<Cell<bool>>,
    parent_listing: Vec<FileEntry>,
}

impl FileSource for NestedValidationSource {
    fn validate_location(&self, _: &Location) -> Result<(), LocationValidationError> {
        Ok(())
    }
    fn validate_location_async(&self, l: Location, emit: ValidationEmit) -> LoadHandle {
        if l == self.file {
            emit(Err(LocationValidationError::NotDirectory));
            return LoadHandle::new(|| {});
        }
        self.parent_validation.replace(Some(emit));
        let c = self.parent_cancelled.clone();
        LoadHandle::new(move || c.set(true))
    }
    fn enumerate(&self, req: DirectoryRequest, emit: DirectoryEmit) -> LoadHandle {
        if self.file.parent().as_ref() == Some(&req.location) {
            emit(batch_event(req.id, self.parent_listing.clone()));
        }
        emit(finish_event(req.id));
        LoadHandle::new(|| {})
    }
}

pub(super) fn listing_file(location: Location, name: &str, is_hidden: bool) -> FileEntry {
    FileEntry {
        native_name: OsString::from(name),
        display_name: name.to_owned(),
        is_hidden,
        ..entry_at(location, EntryKind::File)
    }
}

pub(super) fn selected_locations(browser: &Browser) -> Vec<Location> {
    browser
        .selected_entries()
        .iter()
        .map(|e| e.location.clone())
        .collect()
}

fn observe_previews(browser: &Browser) -> Rc<RefCell<Vec<(Location, bool)>>> {
    let previews = Rc::new(RefCell::new(Vec::new()));
    let sink = previews.clone();
    browser.observe(move |e| {
        if let BrowserEvent::PreviewRequested { entry, automatic } = e {
            sink.borrow_mut().push((entry.location.clone(), *automatic));
        }
    });
    previews
}

#[test]
fn typed_file_reveal_preview_open_parent_failures_and_leaving_pending_reveal() {
    // 1. Remote & hidden/quoted typed file reveals set reveal_pending and preview.
    for (file, input, parent, hidden) in [
        (
            uri("sftp://host/share/report.pdf"),
            "sftp://host/share/report.pdf",
            uri("sftp://host/share"),
            false,
        ),
        (
            loc("/fixture/secret"),
            r"/fixture/a/../secret",
            loc("/fixture"),
            true,
        ),
    ] {
        let name = file.display_name();
        let browser = Browser::new(Rc::new(TypedPathSource::containing(
            file.clone(),
            vec![listing_file(file.clone(), &name, hidden)],
        )));
        browser.navigate(loc("/start"));
        let pending = Rc::new(RefCell::new(Vec::new()));
        let (obs, weak) = (pending.clone(), Rc::downgrade(&browser));
        browser.observe(move |e| {
            if let (BrowserEvent::ColumnAdded { depth, .. }, Some(b)) = (e, weak.upgrade()) {
                obs.borrow_mut()
                    .push(b.column_snapshot(*depth).expect("ok").reveal_pending);
            }
        });
        let previews = observe_previews(&browser);
        assert_eq!(browser.navigate_input(input), Ok(()), "{input}");
        assert_eq!(browser.active_location(), Some(parent));
        assert_eq!(selected_locations(&browser), std::slice::from_ref(&file));
        assert_eq!(*pending.borrow(), [true]);
        assert!(!browser.column_snapshot(0).expect("ok").reveal_pending);
        assert_eq!(*previews.borrow(), [(file, false)]);
        assert_eq!(browser.preferences().show_hidden, hidden);
    }

    // 2. Open parent selects in place (truncating open child) & refreshes for newly created target.
    let file = loc("/fixture/report.pdf");
    let notes = listing_file(loc("/fixture/notes.txt"), "notes.txt", false);
    let rep = listing_file(file.clone(), "report.pdf", false);
    let mut src = TypedPathSource::containing(file.clone(), vec![notes.clone()]);
    src.refreshed_listing = Some(vec![notes.clone(), rep.clone()]);
    let source = Rc::new(src);
    let browser = Browser::new(source.clone());
    let events = observe_events(&browser);
    let previews = observe_previews(&browser);
    browser.navigate(loc("/fixture"));
    browser.descend(0, loc("/fixture/child"));
    assert_eq!(browser.navigate_input("/fixture/report.pdf"), Ok(()));
    assert_eq!(
        (source.enumerations.get(), browser.location_at(1)),
        (3, None)
    );
    assert_eq!(selected_locations(&browser), std::slice::from_ref(&file));
    assert_eq!(*previews.borrow(), [(file.clone(), false)]);
    events.borrow_mut().clear();
    assert_eq!(browser.navigate_input("/fixture/report.pdf"), Ok(()));
    assert!(!has_ev!(
        events,
        BrowserEvent::Reset | BrowserEvent::ColumnAdded { .. }
    ));

    // 3. Missing from parent -> LocationRevealFailed; rejected parent preserves start.
    let browser = Browser::new(Rc::new(TypedPathSource::containing(
        file.clone(),
        vec![notes],
    )));
    let events = observe_events(&browser);
    browser.navigate(loc("/start"));
    assert_eq!(browser.navigate_input("/fixture/report.pdf"), Ok(()));
    assert!(has_ev!(events, BrowserEvent::LocationRevealFailed { location } if *location == file));

    let mut src = TypedPathSource::containing(file.clone(), vec![rep.clone()]);
    src.errors
        .insert(loc("/fixture"), LocationValidationError::Inaccessible);
    let browser = Browser::new(Rc::new(src));
    let events = observe_events(&browser);
    browser.navigate(loc("/start"));
    assert_eq!(browser.navigate_input("/fixture/report.pdf"), Ok(()));
    assert_eq!(browser.active_location(), Some(loc("/start")));
    assert!(has_ev!(
        events,
        BrowserEvent::LocationNavigationRejected {
            error: LocationValidationError::Inaccessible,
            ..
        }
    ));

    // 4. Async parent validation keeps pending generation alive, and leaving/rejection drops pending preview.
    let nested = |f: Location, parent_listing| {
        Rc::new(NestedValidationSource {
            file: f,
            parent_validation: RefCell::new(None),
            parent_cancelled: Rc::new(Cell::new(false)),
            parent_listing,
        })
    };
    let remote = uri("sftp://host/share/report.pdf");
    let source = nested(remote.clone(), Vec::new());
    let browser = Browser::new(source.clone());
    browser.navigate(loc("/start"));
    assert_eq!(
        browser.navigate_input("sftp://host/share/report.pdf"),
        Ok(())
    );
    assert!(!source.parent_cancelled.get() && browser.pending_navigation_generation().is_some());
    source.parent_validation.take().expect("ok")(Ok(()));
    assert_eq!(browser.active_location(), remote.parent());

    for rejected in [false, true] {
        let source = nested(file.clone(), vec![rep.clone()]);
        let browser = Browser::new(source.clone());
        browser.navigate(loc("/fixture"));
        let previews = observe_previews(&browser);
        if rejected {
            let _ = browser.navigate_input("/fixture/report.pdf");
            source.parent_validation.take().expect("ok")(Err(
                LocationValidationError::Inaccessible,
            ));
        } else {
            browser.navigate(loc("/start"));
            let _ = browser.navigate_input("/fixture/report.pdf");
            browser.back();
        }
        assert!(browser.reveal_monitored_locations(loc("/fixture"), std::slice::from_ref(&file)));
        assert_eq!(selected_locations(&browser), std::slice::from_ref(&file));
        assert!(previews.borrow().is_empty());
    }
}

#[test]
fn parse_location_input_preserves_trailing_slash_and_classifies_path_like_inputs() {
    let home = Path::new("/home/fixture");
    let base = Some(Path::new("/fixture/start"));

    for (input, base, exp_loc, exp_trailing) in [
        ("/tmp/dir", None, loc("/tmp/dir"), false),
        ("/tmp/dir/", None, loc("/tmp/dir"), true),
        ("/", None, loc("/"), true),
        (
            "/tmp/existing-file.txt/",
            None,
            loc("/tmp/existing-file.txt"),
            true,
        ),
        ("/tmp/report.txt/.", None, loc("/tmp/report.txt"), true),
        ("/tmp/missing/.", None, loc("/tmp/missing"), true),
        ("~", None, loc("/home/fixture"), false),
        ("~/", None, loc("/home/fixture"), true),
        ("~/docs", None, loc("/home/fixture/docs"), false),
        ("~/docs/", None, loc("/home/fixture/docs"), true),
        ("~/docs/.", None, loc("/home/fixture/docs"), true),
        (
            r"/tmp/My\ Dir/file.txt",
            None,
            loc("/tmp/My Dir/file.txt"),
            false,
        ),
        (r"/tmp/My\ Dir/", None, loc("/tmp/My Dir"), true),
        (
            r#""/tmp/My Dir/file.txt""#,
            None,
            loc("/tmp/My Dir/file.txt"),
            false,
        ),
        (r#""/tmp/My Dir/""#, None, loc("/tmp/My Dir"), true),
        (
            "'/tmp/My Dir/file.txt'",
            None,
            loc("/tmp/My Dir/file.txt"),
            false,
        ),
        ("'/tmp/My Dir/'", None, loc("/tmp/My Dir"), true),
        (
            "$'/tmp/My Dir/file.txt'",
            None,
            loc("/tmp/My Dir/file.txt"),
            false,
        ),
        ("$'/tmp/My Dir/'", None, loc("/tmp/My Dir"), true),
        ("file:///tmp/dir/", None, loc("/tmp/dir"), true),
        ("file:///tmp/file.txt/", None, loc("/tmp/file.txt"), true),
        (
            "file:///tmp/report.txt/.",
            None,
            loc("/tmp/report.txt"),
            true,
        ),
        ("file:///tmp/file.txt", None, loc("/tmp/file.txt"), false),
        ("file:///", None, loc("/"), true),
        (
            "file://localhost/tmp/My%20Dir/file.txt",
            None,
            loc("/tmp/My Dir/file.txt"),
            false,
        ),
        (
            "file://localhost/tmp/My%20Dir/",
            None,
            loc("/tmp/My Dir"),
            true,
        ),
        (
            "sub/report.txt",
            base,
            loc("/fixture/start/sub/report.txt"),
            false,
        ),
        ("sub/", base, loc("/fixture/start/sub"), true),
        ("../report.txt", base, loc("/fixture/report.txt"), false),
        ("sub/report.txt", None, loc("sub/report.txt"), false),
        ("smb://host/share/", None, uri("smb://host/share/"), false),
    ] {
        assert_eq!(
            parse_location_input_with_home(input, base, home),
            Ok(ParsedLocationInput {
                location: exp_loc,
                trailing_slash: exp_trailing,
            }),
            "{input}"
        );
    }

    for rejected in [
        "~other/docs",
        "file://otherhost/tmp/a.txt",
        r"\\host\share",
        "user@host:/tmp/a.txt",
    ] {
        assert!(
            parse_location_input_with_home(rejected, base, home).is_err(),
            "{rejected}"
        );
    }

    for basename in [
        "report.txt",
        "Mom's note.txt",
        r#""report.txt""#,
        "~draft.txt",
        "~$report.docx",
        r#""~draft.txt""#,
        ".",
        "..",
        "   ",
        r"file\name.txt",
        "user@host",
        "user@host:path",
        r"\\host\share",
        "trash:",
        r"$'\x2fetc\x2fpasswd'",
        r"$'~\x2f.bashrc'",
    ] {
        assert!(
            !is_path_like_input(basename),
            "expected basename: {basename}"
        );
    }

    for path_like in [
        "/tmp/a.txt",
        "~",
        " ~ ",
        "'~'",
        r#""~""#,
        "$'~'",
        "~other/docs",
        "sub/report.txt",
        "../report.txt",
        "file:///tmp/a.txt",
        "smb://host/share",
        "trash:///",
        "//host/share",
        "user@host:/tmp/a.txt",
        r"/tmp/My\ Dir/a.txt",
        r#""/tmp/My Dir/a.txt""#,
    ] {
        assert!(
            is_path_like_input(path_like),
            "expected path-like: {path_like}"
        );
    }
}
