// SPDX-License-Identifier: MIT

mod capacity_and_interruptions;
mod links_and_metadata;
mod names_and_sessions;

use std::{
    collections::BTreeMap,
    error::Error,
    ffi::OsStr,
    fs, io,
    io::Read,
    ops::{Deref, DerefMut},
    os::unix::{ffi::OsStrExt, fs::MetadataExt},
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, AtomicUsize},
};

use super::{ArchiveError, ArchiveOutcome, ExtractionSession, MemberContent, MemberMetadata};
use crate::{
    model::Location,
    services::{RenameCause, RenamedItem, SkippedItem, SpecialKind, TransferReport},
};

const ARCHIVE: &str = "archive.zip";
type Outcome = Result<ArchiveOutcome<Option<String>>, ArchiveError>;
type Entry<'a> = (&'a [u8], Member<'a>);

#[derive(Clone, Copy)]
enum Member<'a> {
    Folder,
    File,
    Link(&'a [u8]),
    Hard(&'a str),
}

struct TestReader<F>(F);
impl<F: FnMut(&mut [u8]) -> io::Result<usize>> Read for TestReader<F> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        (self.0)(buf)
    }
}

fn unread(reason: &'static str) -> TestReader<impl FnMut(&mut [u8]) -> io::Result<usize>> {
    TestReader(move |_: &mut [u8]| panic!("{reason}"))
}

#[derive(Debug, PartialEq, Eq)]
enum Node {
    Dir,
    File(Vec<u8>),
    Link(PathBuf),
}

fn file(contents: &[u8]) -> Node {
    Node::File(contents.to_vec())
}

fn assert_tree<const N: usize>(
    folder: &Path,
    entries: [(&str, Node); N],
) -> Result<(), Box<dyn Error>> {
    let mut actual = BTreeMap::new();
    let mut pending = vec![folder.to_path_buf()];
    while let Some(next) = pending.pop() {
        for entry in fs::read_dir(&next)? {
            let path = entry?.path();
            let name = path.strip_prefix(folder)?.to_string_lossy().into_owned();
            let meta = fs::symlink_metadata(&path)?;
            let node = if meta.is_dir() {
                pending.push(path);
                Node::Dir
            } else if meta.is_symlink() {
                Node::Link(fs::read_link(&path)?)
            } else {
                Node::File(fs::read(&path)?)
            };
            actual.insert(name, node);
        }
    }
    let mut expected = BTreeMap::new();
    for (name, node) in entries {
        for parent in Path::new(name).ancestors().skip(1) {
            if !parent.as_os_str().is_empty() {
                expected
                    .entry(parent.to_string_lossy().into_owned())
                    .or_insert(Node::Dir);
            }
        }
        expected.insert(name.to_owned(), node);
    }
    assert_eq!(actual, expected);
    Ok(())
}

fn assert_same_inode(a: &Path, b: &Path) -> Result<(), Box<dyn Error>> {
    assert_eq!(fs::metadata(a)?.ino(), fs::metadata(b)?.ino());
    Ok(())
}

struct Harness {
    root: tempfile::TempDir,
    destination: PathBuf,
    progress: AtomicUsize,
    cancelled: AtomicBool,
    report: TransferReport,
}

impl Harness {
    fn new() -> Result<Self, Box<dyn Error>> {
        let root = tempfile::tempdir()?;
        let destination = root.path().to_path_buf();
        Ok(Self {
            root,
            destination,
            progress: AtomicUsize::new(0),
            cancelled: AtomicBool::new(false),
            report: TransferReport::default(),
        })
    }

    fn open(&mut self) -> Result<Session<'_>, ArchiveError> {
        self.open_named(ARCHIVE)
    }

    fn open_named(&mut self, archive: &'static str) -> Result<Session<'_>, ArchiveError> {
        let inner = ExtractionSession::open(
            (&self.destination).into(),
            archive,
            &self.progress,
            &self.cancelled,
            &mut self.report,
        )?;
        Ok(Session {
            inner: Some(inner),
            root: self.root.path(),
            destination: &self.destination,
            progress: &self.progress,
            cancelled: &self.cancelled,
        })
    }

    fn open_with_bytes(&mut self, available: Option<u64>) -> Result<Session<'_>, ArchiveError> {
        let inner = ExtractionSession::open_with_available_bytes(
            &self.destination,
            ARCHIVE,
            &self.progress,
            &self.cancelled,
            available,
            &mut self.report,
        )?;
        Ok(Session {
            inner: Some(inner),
            root: self.root.path(),
            destination: &self.destination,
            progress: &self.progress,
            cancelled: &self.cancelled,
        })
    }
}

struct Session<'a> {
    inner: Option<ExtractionSession<'a>>,
    root: &'a Path,
    destination: &'a Path,
    progress: &'a AtomicUsize,
    cancelled: &'a AtomicBool,
}
impl<'a> Deref for Session<'a> {
    type Target = ExtractionSession<'a>;
    fn deref(&self) -> &Self::Target {
        self.inner.as_ref().expect("finished")
    }
}
impl DerefMut for Session<'_> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        self.inner.as_mut().expect("finished")
    }
}

impl<'a> Session<'a> {
    fn locations(&self, names: &[&str]) -> Vec<Location> {
        names
            .iter()
            .map(|n| Location::local(self.destination.join(n)))
            .collect()
    }
    fn extract_file(&mut self, name: &str, contents: &[u8]) -> Result<(), ArchiveError> {
        self.extract_member(
            name,
            MemberContent::File(&mut &contents[..], Some(contents.len() as u64)),
            MemberMetadata::NONE,
        )
    }
    fn finish(
        &mut self,
        result: Result<(), ArchiveError>,
        remaining: impl FnOnce() -> Vec<String>,
    ) -> Outcome {
        self.inner
            .take()
            .expect("finished")
            .finish(result, remaining)
    }
    fn finish_completed(
        &mut self,
        result: Result<(), ArchiveError>,
        remaining: impl FnOnce() -> Vec<String>,
    ) -> Result<Option<String>, Box<dyn Error>> {
        match self.finish(result, remaining)? {
            ArchiveOutcome::Completed(name) => Ok(name),
            other => Err(format!("expected completed, got {other:?}").into()),
        }
    }
    fn finish_failed(&mut self, result: Result<(), ArchiveError>) -> String {
        assert!(matches!(result, Err(ArchiveError::Failed(_))), "{result:?}");
        match self.finish(result, || panic!("failure must not enumerate")) {
            Err(ArchiveError::Failed(msg)) => msg,
            other => panic!("expected failed, got {other:?}"),
        }
    }
}

struct Extracted {
    outcome: Outcome,
    report: TransferReport,
}
impl Extracted {
    fn completed(&self) -> &str {
        match &self.outcome {
            Ok(ArchiveOutcome::Completed(Some(name))) => name,
            other => panic!("expected completed, got {other:?}"),
        }
    }
    fn assert_skipped_links(&self, root: &Path, names: &[&str]) {
        let exp: Vec<_> = names
            .iter()
            .map(|n| SkippedItem {
                location: Location::local(root.join(n)),
                kind: SpecialKind::Symlink,
            })
            .collect();
        assert_eq!(self.report.skipped, exp);
    }
}

fn extract_members(
    destination: &Path,
    archive: &str,
    members: &[Entry<'_>],
    ending: Result<(), ArchiveError>,
) -> Extracted {
    let (progress, cancelled) = (AtomicUsize::new(0), AtomicBool::new(false));
    let mut report = TransferReport::default();
    let outcome = ExtractionSession::open(
        destination.into(),
        archive,
        &progress,
        &cancelled,
        &mut report,
    )
    .and_then(|mut s| {
        s.record_hard_link_targets();
        let res = members.iter().try_for_each(|(name, m)| {
            let content = match m {
                Member::Folder => MemberContent::Directory,
                Member::File => MemberContent::File(&mut &b"data"[..], Some(4)),
                Member::Link(t) => MemberContent::Symlink(t),
                Member::Hard(t) => MemberContent::HardLink(Path::new(t)),
            };
            s.extract_member(OsStr::from_bytes(name), content, MemberMetadata::NONE)
        });
        s.finish(res.and(ending), || {
            vec![format!("10:00/later:x{}.d/next.txt", "a".repeat(300))]
        })
    });
    Extracted { outcome, report }
}

fn entries(folder: &Path) -> Result<Vec<String>, Box<dyn Error>> {
    let mut out = Vec::new();
    let mut pending = vec![folder.to_path_buf()];
    while let Some(next) = pending.pop() {
        for entry in fs::read_dir(&next)? {
            let path = entry?.path();
            let mut name = path.strip_prefix(folder)?.to_string_lossy().into_owned();
            if fs::symlink_metadata(&path)?.is_dir() {
                name.push('/');
                pending.push(path);
            }
            out.push(name);
        }
    }
    out.sort();
    Ok(out)
}

fn renamed<B: AsRef<[u8]>, S: AsRef<str>>(
    root: &Path,
    entries: &[(B, S, RenameCause)],
) -> Vec<RenamedItem> {
    entries
        .iter()
        .map(|(req, saved, cause)| RenamedItem {
            requested: Location::local(root.join(OsStr::from_bytes(req.as_ref()))),
            saved_as: Location::local(root.join(saved.as_ref())),
            cause: *cause,
        })
        .collect()
}
