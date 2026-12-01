// SPDX-License-Identifier: MIT

use super::*;

pub(super) const NFS: u64 = 40;
pub(super) const DISK: u64 = 7;

pub(super) fn name_hash(name: &str) -> u64 {
    use std::hash::{DefaultHasher, Hash, Hasher};
    let mut h = DefaultHasher::new();
    name.hash(&mut h);
    h.finish()
}

pub(super) fn entry(folder: &Location, name: &str) -> FileEntry {
    entry_at(
        folder.child(std::ffi::OsStr::new(name)).expect("ok"),
        EntryKind::File,
    )
}

pub(super) fn stamp(mount: u64, inode: u64, outside_writers: bool) -> DirectoryStamp {
    DirectoryStamp {
        modified: (100, 5),
        changed: Some((100, 5)),
        identity: Some(ItemIdentity {
            evidence: Evidence {
                device: mount,
                inode,
                kind: rustix::fs::FileType::Directory,
                birth: Some((1, 0)),
                handle: None,
                attributes: None,
            },
            traits: IdentityTraits {
                numbers: InodeNumbers::Kept,
                folder_births: true,
                made_up_births: false,
            },
        }),
        mount: Some(MountToken::Native(mount)),
        outside_writers,
        coarse_window: None,
        daemon_cache: None,
        read_at: UNIX_EPOCH + Duration::from_secs(1_000),
    }
}

pub(super) fn network(inode: u64) -> DirectoryStamp {
    stamp(NFS, inode, true)
}

pub(super) fn local(inode: u64) -> DirectoryStamp {
    stamp(DISK, inode, false)
}

pub(super) struct Clock {
    browser: Rc<Browser>,
    start: Instant,
    asleep: Cell<Duration>,
}

impl Clock {
    pub(super) fn at(&self, secs: u64) {
        let awake = Duration::from_secs(secs);
        self.browser
            .freshness
            .clock
            .set(Some((self.start + awake, awake + self.asleep.get())));
    }
    pub(super) fn sleep(&self, secs: u64) {
        self.asleep
            .set(self.asleep.get() + Duration::from_secs(secs));
    }
    pub(super) fn tick_at(&self, secs: u64) {
        self.at(secs);
        self.browser.freshness_tick();
    }
    pub(super) fn armed(&self) -> Option<Duration> {
        self.browser
            .freshness
            .armed_for
            .get()
            .map(|d| d.saturating_duration_since(self.start))
    }
}

pub(super) fn browser_on(source: &Rc<Folders>) -> (Rc<Browser>, Clock) {
    let browser = Browser::new(source.clone());
    let clock = Clock {
        browser: browser.clone(),
        start: Instant::now(),
        asleep: Cell::new(Duration::ZERO),
    };
    clock.at(0);
    (browser, clock)
}

pub(super) fn open_net(
    path: &str,
    stamp: DirectoryStamp,
) -> (Rc<Folders>, Location, Rc<Browser>, Clock) {
    open_net_as(path, stamp, false)
}

pub(super) fn open_net_as(
    path: &str,
    stamp: DirectoryStamp,
    focused: bool,
) -> (Rc<Folders>, Location, Rc<Browser>, Clock) {
    let source = Rc::new(Folders::default());
    let l = source.add(path, stamp, Some(Watching::Live));
    let (browser, clock) = browser_on(&source);
    if focused {
        set_presence(&browser, Presence::Focused);
    }
    browser.navigate(l.clone());
    (source, l, browser, clock)
}

pub(super) fn set_presence(browser: &Rc<Browser>, presence: Presence) {
    browser.set_freshness(FreshnessInput {
        presence,
        ..browser.freshness_input()
    });
}

pub(super) fn hold_freshness(browser: &Browser, holding: bool) -> Rc<Cell<bool>> {
    let editing = Rc::new(Cell::new(holding));
    let held = editing.clone();
    browser.set_freshness_hold(move || held.get());
    editing
}

pub(super) fn writing_into(folder: &Location) -> file_activity::Activity {
    let p = folder.native_path().expect("ok").to_path_buf();
    file_activity::begin(OperationScope {
        roots: vec![p.join("listed")],
        folders: vec![p],
    })
}

pub(super) fn owned(names: &[&str]) -> Vec<String> {
    names.iter().map(|n| (*n).to_owned()).collect()
}
