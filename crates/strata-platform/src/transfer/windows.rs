// SPDX-License-Identifier: MIT

use std::sync::{Mutex, MutexGuard, PoisonError};

use rune::WindowHandle;

/// Bitmask of shims holding an entry for a window key.
pub(crate) const DIRECT: u8 = 1 << 0;
#[cfg(feature = "dnd")]
pub(crate) const DND: u8 = 1 << 1;
#[cfg(feature = "clipboard")]
pub(crate) const CLIPBOARD: u8 = 1 << 2;
#[cfg(feature = "foreign-parent")]
pub(crate) const FOREIGN_PARENT: u8 = 1 << 3;

/// What the list needs of a window: [`WindowHandle`], or a test's stand-in.
pub(crate) trait Window: Clone + Send + 'static {
    fn key(&self) -> &str;
    /// Whether its native window exists. On the UI thread.
    fn is_open(&self) -> bool;
}

impl Window for WindowHandle {
    fn key(&self) -> &str {
        WindowHandle::key(self)
    }

    fn is_open(&self) -> bool {
        self.with_raw_handle(|_| ()).is_ok()
    }
}

struct Entry<W> {
    window: W,
    owners: u8,
}

pub(crate) struct Windows<W: Window = WindowHandle> {
    entries: Mutex<Vec<Entry<W>>>,
}

impl<W: Window> Default for Windows<W> {
    fn default() -> Self {
        Windows {
            entries: Mutex::new(Vec::new()),
        }
    }
}

impl<W: Window> Windows<W> {
    fn lock(&self) -> MutexGuard<'_, Vec<Entry<W>>> {
        self.entries.lock().unwrap_or_else(PoisonError::into_inner)
    }

    #[cfg(test)]
    pub(crate) fn attach(&self, window: W) {
        self.attach_owner(window, DIRECT);
    }

    pub(crate) fn attach_owner(&self, window: W, owner: u8) {
        self.insert_owner(window, owner);
        self.prune();
    }

    fn insert_owner(&self, window: W, owner: u8) {
        let mut entries = self.lock();
        if let Some(existing) = entries.iter_mut().find(|e| e.window.key() == window.key()) {
            existing.window = window;
            existing.owners |= owner;
        } else {
            entries.push(Entry {
                window,
                owners: owner,
            });
        }
    }

    #[cfg(all(test, any(feature = "clipboard", feature = "dnd")))]
    pub(crate) fn attach_owner_unpruned(&self, window: W, owner: u8) {
        self.insert_owner(window, owner);
    }

    #[cfg(all(test, any(feature = "clipboard", feature = "dnd")))]
    pub(crate) fn has_owner(&self, key: &str, owner: u8) -> bool {
        self.lock()
            .iter()
            .any(|e| e.window.key() == key && (e.owners & owner) != 0)
    }

    #[cfg(test)]
    pub(crate) fn detach(&self, key: &str) -> bool {
        self.detach_owner(key, DIRECT)
    }

    /// Drops `owner`'s claim on `key`, removing the window once no owner holds it.
    pub(crate) fn detach_owner(&self, key: &str, owner: u8) -> bool {
        let mut entries = self.lock();
        let Some(pos) = entries.iter().position(|e| e.window.key() == key) else {
            return false;
        };
        let had = entries[pos].owners & owner != 0;
        entries[pos].owners &= !owner;
        if entries[pos].owners == 0 {
            entries.remove(pos);
        }
        had
    }

    /// The windows currently tracked.
    #[cfg(any(test, feature = "test-support"))]
    pub(crate) fn len(&self) -> usize {
        self.lock().len()
    }

    /// The key of the first window that matches. On the UI thread, if `f` needs it.
    pub(crate) fn find(&self, f: impl Fn(&W) -> bool) -> Option<String> {
        self.lock()
            .iter()
            .find(|e| f(&e.window))
            .map(|e| e.window.key().to_owned())
    }

    pub(crate) fn prune(&self) {
        self.lock().retain(|e| e.window.is_open());
    }
}

#[cfg(test)]
mod tests;
