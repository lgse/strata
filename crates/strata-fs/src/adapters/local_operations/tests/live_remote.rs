// SPDX-License-Identifier: MIT
//! Transfers through a real GVfs mount, checked in the folder the server serves.
//! `scripts/test-remote.py` starts the servers and sets the environment.

use super::*;
use crate::services::KeptCause;

const BIG: u64 = 1 << 30;
const PATIENCE: Duration = Duration::from_secs(120);

struct Share {
    uri: String,
    served: PathBuf,
    local: PathBuf,
    control: PathBuf,
}

impl Share {
    fn from_environment() -> Result<Self, std::env::VarError> {
        let path = |name| std::env::var(name).map(PathBuf::from);
        Ok(Self {
            uri: std::env::var("STRATA_REMOTE_TEST_URI")?,
            served: path("STRATA_REMOTE_TEST_SERVED")?,
            local: path("STRATA_REMOTE_TEST_LOCAL")?,
            control: path("STRATA_REMOTE_TEST_CONTROL")?,
        })
    }

    /// A folder on the server, as its address and where it is served from.
    fn folder(&self, name: &str) -> io::Result<(Location, PathBuf)> {
        let served = self.served.join(name);
        fs::create_dir(&served)?;
        Ok((Location::uri(format!("{}/{name}", self.uri)), served))
    }

    fn local_folder(&self, name: &str) -> io::Result<(Location, PathBuf)> {
        let path = self.local.join(name);
        fs::create_dir(&path)?;
        Ok((Location::local(path.clone()), path))
    }

    /// The share through another name of its server, which GVfs mounts apart like another server.
    fn elsewhere(&self) -> io::Result<Option<String>> {
        if !self.uri.starts_with("sftp:") {
            return Ok(None);
        }
        let uri = self.uri.replace("127.0.0.1", "localhost");
        // Fails where an earlier call has mounted it.
        std::process::Command::new("gio")
            .args(["mount", &uri])
            .output()?;
        Ok(Some(uri))
    }

    fn drop_server(&self) {
        fs::write(self.control.join("drop"), "").expect("ask for the drop");
        let start = Instant::now();
        while !self.control.join("dropped").exists() {
            assert!(start.elapsed() < PATIENCE, "the server was not dropped");
            thread::sleep(Duration::from_millis(5));
        }
    }
}

fn child(folder: &Location, name: &str) -> Location {
    match folder.native_path() {
        Some(path) => Location::local(path.join(name)),
        None => Location::uri(format!("{}/{name}", folder.uri_value().expect("a URI"))),
    }
}

/// Runs a transfer to its end, calling `midway` once bytes of an unfinished file have arrived.
fn transfer(
    (from, to): (&Location, &Location),
    move_sources: bool,
    conflict: TransferConflict,
    mut midway: impl FnMut(&mut Option<LoadHandle>),
) -> Vec<OperationEvent> {
    let events = Rc::new(RefCell::new(Vec::new()));
    let emitted = events.clone();
    let request = PasteRequest {
        id: OperationRequestId(66),
        destination: to.clone(),
        items: vec![PasteItem {
            source: from.clone(),
            conflict,
            target_name: None,
        }],
        move_sources,
        link_sources: false,
    };
    let emit = Rc::new(move |event| emitted.borrow_mut().push(event));
    let mut operation = Some(LocalOperationProvider.paste(request, emit));
    let start = Instant::now();
    let mut reached = false;
    let _wake = glib::timeout_add_local(Duration::from_millis(20), || glib::ControlFlow::Continue);
    while terminal_transfer(&events.borrow()).is_none() {
        assert!(
            start.elapsed() < PATIENCE,
            "unsettled: {:?}",
            events.borrow()
        );
        glib::MainContext::default().iteration(true);
        let begun = events.borrow().iter().any(|event| {
            matches!(event, OperationEvent::TransferProgress { transferred_bytes, .. }
                if (1..BIG).contains(transferred_bytes))
        });
        if begun && !std::mem::replace(&mut reached, true) {
            midway(&mut operation);
        }
    }
    events.take()
}

fn finishes(route: (&Location, &Location), move_sources: bool, conflict: TransferConflict) {
    let events = transfer(route, move_sources, conflict, |_| {});
    assert!(
        matches!(
            terminal_transfer(&events),
            Some(OperationEvent::Pasted { .. })
        ),
        "{route:?}: {events:?}"
    );
}

fn write_tree(root: &Path, files: &[(&str, &str)]) -> io::Result<()> {
    for (path, contents) in files {
        let path = root.join(path);
        fs::create_dir_all(path.parent().expect("a parent"))?;
        fs::write(path, contents)?;
    }
    Ok(())
}

fn contents(path: &Path) -> io::Result<String> {
    match fs::metadata(path)?.len() {
        0..1024 => fs::read_to_string(path),
        size => Ok(format!("{size} bytes")),
    }
}

/// Every file below `root` with its contents, which shows leftovers under hidden names too.
fn tree(root: &Path) -> io::Result<Vec<(String, String)>> {
    let mut files = Vec::new();
    let mut folders = vec![root.to_path_buf()];
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(folder)? {
            let path = entry?.path();
            if path.is_dir() {
                folders.push(path);
            } else {
                let name = path.strip_prefix(root).expect("below the root");
                files.push((name.display().to_string(), contents(&path)?));
            }
        }
    }
    files.sort();
    Ok(files)
}

fn owned(files: &[(&str, &str)]) -> Vec<(String, String)> {
    files
        .iter()
        .map(|(path, contents)| ((*path).to_owned(), (*contents).to_owned()))
        .collect()
}

#[derive(Clone, Copy, Debug)]
enum Route {
    Upload,
    Download,
    Within,
    Between,
}

impl Route {
    fn all(share: &Share) -> io::Result<Vec<Self>> {
        let between = share.elsewhere()?.map(|_| Self::Between);
        let routes = [Self::Upload, Self::Download, Self::Within];
        Ok(routes.into_iter().chain(between).collect())
    }

    fn folders(self, share: &Share, name: &str) -> io::Result<[(Location, PathBuf); 2]> {
        let (from, to) = (format!("{name}-from"), format!("{name}-to"));
        Ok(match self {
            Self::Upload => [share.local_folder(&from)?, share.folder(&to)?],
            Self::Download => [share.folder(&from)?, share.local_folder(&to)?],
            Self::Within => [share.folder(&from)?, share.folder(&to)?],
            Self::Between => {
                let elsewhere = share.elsewhere()?.expect("a second address");
                let to_path = share.folder(&to)?.1;
                [
                    share.folder(&from)?,
                    (Location::uri(format!("{elsewhere}/{to}")), to_path),
                ]
            }
        })
    }
}

struct Collision {
    conflict: TransferConflict,
    source: &'static [(&'static str, &'static str)],
    existing: &'static [(&'static str, &'static str)],
    expected: &'static [(&'static str, &'static str)],
}

const COLLISIONS: [Collision; 6] = [
    Collision {
        conflict: TransferConflict::FailIfExists,
        source: &[("item/a", "new"), ("item/sub/b", "deep")],
        existing: &[],
        expected: &[("item/a", "new"), ("item/sub/b", "deep")],
    },
    Collision {
        conflict: TransferConflict::FailIfExists,
        source: &[("item", "new")],
        existing: &[],
        expected: &[("item", "new")],
    },
    Collision {
        conflict: TransferConflict::ReplaceExisting,
        source: &[("item", "new")],
        existing: &[("item", "original")],
        expected: &[("item", "new")],
    },
    Collision {
        conflict: TransferConflict::ReplaceExisting,
        source: &[("item/a", "new"), ("item/sub/b", "deep")],
        existing: &[("item/a", "original"), ("item/gone", "original")],
        expected: &[("item/a", "new"), ("item/sub/b", "deep")],
    },
    Collision {
        conflict: TransferConflict::Merge,
        source: &[("item/a", "new"), ("item/sub/b", "deep")],
        existing: &[("item/a", "original"), ("item/sub/kept", "original")],
        expected: &[
            ("item/a", "new"),
            ("item/sub/b", "deep"),
            ("item/sub/kept", "original"),
        ],
    },
    Collision {
        conflict: TransferConflict::KeepBoth,
        source: &[("item", "new")],
        existing: &[("item", "original")],
        expected: &[("item", "original"), ("item (1)", "new")],
    },
];

#[test]
#[ignore = "needs a live server; run scripts/test-remote.py"]
fn transfers() -> Result<(), Box<dyn Error>> {
    let _serial = serial()?;
    let share = Share::from_environment()?;
    for (index, collision) in COLLISIONS.iter().enumerate() {
        for route in Route::all(&share)? {
            for move_sources in [false, true] {
                let name = format!("{index}-{route:?}-{move_sources}");
                let [(from, from_path), (to, to_path)] = route.folders(&share, &name)?;
                write_tree(&from_path, collision.source)?;
                write_tree(&to_path, collision.existing)?;
                finishes(
                    (&child(&from, "item"), &to),
                    move_sources,
                    collision.conflict,
                );
                assert_eq!(tree(&to_path)?, owned(collision.expected), "{name}");
                let left = if move_sources { &[] } else { collision.source };
                assert_eq!(tree(&from_path)?, owned(left), "{name}: source");
                assert_eq!(from_path.join("item").exists(), !move_sources, "{name}");
            }
        }
    }
    Ok(())
}

fn other_addresses(share: &Share, name: &str, path: &Path) -> io::Result<Vec<Location>> {
    let link = format!("{name}-link");
    std::os::unix::fs::symlink(path, share.served.join(&link))?;
    let mut addresses = vec![
        Location::uri(format!("{}/{link}", share.uri)),
        Location::local(path.to_path_buf()),
    ];
    let elsewhere = share.elsewhere()?;
    addresses.extend(elsewhere.map(|uri| Location::uri(format!("{uri}/{name}"))));
    Ok(addresses)
}

#[test]
#[ignore = "needs a live server; run scripts/test-remote.py"]
fn onto_itself() -> Result<(), Box<dyn Error>> {
    let _serial = serial()?;
    let share = Share::from_environment()?;
    let files = [("item/a", "a"), ("item/sub/b", "b")];
    for conflict in [TransferConflict::Merge, TransferConflict::ReplaceExisting] {
        let name = format!("{conflict:?}");
        let (folder, path) = share.folder(&name)?;
        write_tree(&path, &files)?;
        for address in other_addresses(&share, &name, &path)? {
            let events = transfer((&child(&folder, "item"), &address), true, conflict, |_| {});
            let failed = matches!(
                terminal_transfer(&events),
                Some(OperationEvent::TransferFailed { .. })
            );
            assert!(failed, "{conflict:?} {address:?}: {events:?}");
            assert_eq!(tree(&path)?, owned(&files), "{conflict:?} {address:?}");
        }

        // From a local path the move goes ahead, but spares what is no longer the file it copied.
        let source = Location::local(path.join("item"));
        finishes((&source, &folder), true, conflict);
        assert_eq!(
            tree(&path)?,
            owned(&files),
            "{conflict:?} from a local path"
        );
    }
    Ok(())
}

/// Files a server's other users add or change while a move copies the folder they are in.
const MIDWAY: [(&str, &str); 4] = [
    ("item/a", "changed since"),
    ("item/added", "added"),
    ("item/sub/added", "added"),
    ("item/new/added", "added"),
];

/// Large enough to still be copying when the changes are made.
const LARGE: u64 = 1 << 28;

fn large_file(path: &Path) -> io::Result<()> {
    fs::File::create(path)?.set_len(LARGE)
}

#[test]
#[ignore = "needs a live server; run scripts/test-remote.py"]
fn changed_midway() -> Result<(), Box<dyn Error>> {
    let _serial = serial()?;
    let share = Share::from_environment()?;
    let from_server = |route: &Route| matches!(route, Route::Download | Route::Between);
    for route in Route::all(&share)?.into_iter().filter(from_server) {
        for conflict in [
            TransferConflict::FailIfExists,
            TransferConflict::Merge,
            TransferConflict::ReplaceExisting,
        ] {
            let name = format!("{route:?}-{conflict:?}");
            let [(from, from_path), (to, to_path)] = route.folders(&share, &name)?;
            write_tree(&from_path, &[("item/a", "a"), ("item/sub/b", "b")])?;
            large_file(&from_path.join("item/large"))?;
            if conflict != TransferConflict::FailIfExists {
                write_tree(&to_path, &[("item/a", "original")])?;
            }
            let route = (&child(&from, "item"), &to);
            let events = transfer(route, true, conflict, |_| {
                write_tree(&from_path, &MIDWAY).expect("change the source");
            });
            let (stayed, moved) = (tree(&from_path)?, tree(&to_path)?);
            // What the copy had yet to reach is moved as it is now; the rest stays.
            for file in owned(&MIDWAY) {
                assert!(
                    stayed.contains(&file) || moved.contains(&file),
                    "{name}: {file:?} is lost, {stayed:?} stayed and {moved:?} moved"
                );
            }
            assert!(kept_as_changed(&events) > 0, "{name}: {events:?}");
            for path in ["item/large", "item/sub/b"] {
                assert!(!from_path.join(path).exists(), "{name}: {path} stayed");
                assert!(to_path.join(path).exists(), "{name}: {path} did not move");
            }
        }

        let name = format!("{route:?}-file");
        let [(from, from_path), (to, to_path)] = route.folders(&share, &name)?;
        let file = from_path.join("item");
        large_file(&file)?;
        let route = (&child(&from, "item"), &to);
        let events = transfer(route, true, TransferConflict::FailIfExists, |_| {
            let earlier = SystemTime::now() - Duration::from_secs(3600);
            fs::File::options()
                .write(true)
                .open(&file)
                .and_then(|file| file.set_modified(earlier))
                .expect("change the source");
        });
        assert_eq!(kept_as_changed(&events), 1, "{name}: {events:?}");
        assert!(file.exists() && to_path.join("item").exists(), "{name}");
    }
    Ok(())
}

fn kept_as_changed(events: &[OperationEvent]) -> usize {
    let Some(OperationEvent::Pasted { .. }) = terminal_transfer(events) else {
        panic!("{events:?}");
    };
    events
        .iter()
        .filter_map(|event| match event {
            OperationEvent::ItemsReported { report, .. } => Some(&report.kept),
            _ => None,
        })
        .flatten()
        .filter(|item| item.cause == KeptCause::Changed)
        .count()
}

fn whole() -> String {
    format!("{BIG} bytes")
}

/// GVfs answers a cancelled upload before its server has removed what arrived.
fn settles_as(folder: &Path, expected: &[(&str, &str)], name: &str) -> io::Result<()> {
    let start = Instant::now();
    while tree(folder)? != owned(expected) && start.elapsed() < Duration::from_secs(5) {
        thread::sleep(Duration::from_millis(50));
    }
    assert_eq!(tree(folder)?, owned(expected), "{name}");
    Ok(())
}

fn big_file(path: &Path) -> io::Result<()> {
    fs::File::create(path)?.set_len(BIG)
}

#[test]
#[ignore = "needs a live server; run scripts/test-remote.py"]
fn cancelled() -> Result<(), Box<dyn Error>> {
    let _serial = serial()?;
    let share = Share::from_environment()?;
    // Within one server a move is a rename, too quick to cancel halfway.
    let slow = |route: &Route| !matches!(route, Route::Within);
    for route in Route::all(&share)?.into_iter().filter(slow) {
        for conflict in [
            TransferConflict::FailIfExists,
            TransferConflict::ReplaceExisting,
        ] {
            let name = format!("{route:?}-{conflict:?}");
            let [(from, from_path), (to, to_path)] = route.folders(&share, &name)?;
            big_file(&from_path.join("item"))?;
            let existing: &[_] = match conflict {
                TransferConflict::ReplaceExisting => &[("item", "original")],
                _ => &[],
            };
            write_tree(&to_path, existing)?;
            let route = (&child(&from, "item"), &to);
            let events = transfer(route, true, conflict, |operation| drop(operation.take()));
            assert!(
                matches!(
                    terminal_transfer(&events),
                    Some(OperationEvent::Cancelled { .. })
                ),
                "{name}: {events:?}"
            );
            settles_as(&to_path, existing, &name)?;
            assert_eq!(contents(&from_path.join("item"))?, whole(), "{name}");
        }
    }
    Ok(())
}

/// Moves a file, onto another where it replaces one, and drops the server halfway.
fn lose_the_server(route: Route, conflict: TransferConflict) -> Result<(), Box<dyn Error>> {
    let _serial = serial()?;
    let share = Share::from_environment()?;
    let [(from, from_path), (to, to_path)] = route.folders(&share, "lost")?;
    big_file(&from_path.join("item"))?;
    let replaces = conflict == TransferConflict::ReplaceExisting;
    if replaces {
        write_tree(&to_path, &[("item", "original")])?;
    }
    let route = (&child(&from, "item"), &to);
    let events = transfer(route, true, conflict, |_| share.drop_server());
    let Some(OperationEvent::TransferFailed { message, .. }) = terminal_transfer(&events) else {
        panic!("{events:?}");
    };
    assert!(!message.is_empty());
    println!("reported: {message}");
    if replaces {
        assert_eq!(contents(&to_path.join("item"))?, "original", "{events:?}");
    } else {
        assert!(!to_path.join("item").exists(), "{events:?}");
    }
    assert_eq!(contents(&from_path.join("item"))?, whole());
    Ok(())
}

#[test]
#[ignore = "needs a live server; run scripts/test-remote.py"]
fn lost_upload() -> Result<(), Box<dyn Error>> {
    lose_the_server(Route::Upload, TransferConflict::ReplaceExisting)
}

#[test]
#[ignore = "needs a live server; run scripts/test-remote.py"]
fn lost_download() -> Result<(), Box<dyn Error>> {
    lose_the_server(Route::Download, TransferConflict::ReplaceExisting)
}

#[test]
#[ignore = "needs a live server; run scripts/test-remote.py"]
fn lost_new_download() -> Result<(), Box<dyn Error>> {
    lose_the_server(Route::Download, TransferConflict::FailIfExists)
}

#[test]
#[ignore = "needs a live server; run scripts/test-remote.py"]
fn write_access() -> Result<(), Box<dyn Error>> {
    let _serial = serial()?;
    let share = Share::from_environment()?;
    let access = |folder: &Location| {
        glib::MainContext::default()
            .block_on(crate::adapters::probes::remote_destination_folder(folder))
            .expect("a folder")
    };
    let (open, _) = share.folder("open")?;
    assert_ne!(access(&open), Some(false));
    let (closed, closed_path) = share.folder("closed")?;
    fs::set_permissions(&closed_path, fs::Permissions::from_mode(0o555))?;
    let answered = access(&closed);
    if share.uri.starts_with("sftp:") {
        assert_eq!(answered, Some(false));
    } else {
        assert_ne!(answered, Some(true));
    }
    let (from, from_path) = share.local_folder("from")?;
    write_tree(&from_path, &[("item", "new")])?;
    let route = (&child(&from, "item"), &closed);
    let events = transfer(route, true, TransferConflict::FailIfExists, |_| {});
    let Some(OperationEvent::TransferFailed { message, .. }) = terminal_transfer(&events) else {
        panic!("{events:?}");
    };
    println!("reported: {message}");
    assert_eq!(tree(&from_path)?, owned(&[("item", "new")]));
    assert_eq!(tree(&closed_path)?, []);
    Ok(())
}
