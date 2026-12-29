// SPDX-License-Identifier: MIT
//! What a move deletes of a source GIO copied: only what was copied, as it was then.

use std::{cell::RefCell, collections::HashMap, future::Future, pin::Pin, rc::Rc};

use gio::prelude::*;

use super::{await_cancellable, deletion::permanently_delete, gio_names::next_children};
use crate::{
    adapters::{gio_close, location_for_file},
    services::{KeptCause, KeptItem, SpecialKind},
};

const STATE: &str = "standard::name,standard::type,standard::size,time::modified";

/// Servers give the time in seconds, and some of them in minutes.
#[derive(Clone, Copy)]
struct State {
    kind: gio::FileType,
    size: Option<i64>,
    modified: Option<u64>,
}

impl State {
    fn of(info: &gio::FileInfo) -> Self {
        Self {
            kind: info.file_type(),
            size: info
                .has_attribute(gio::FILE_ATTRIBUTE_STANDARD_SIZE)
                .then(|| info.size()),
            modified: info
                .has_attribute(gio::FILE_ATTRIBUTE_TIME_MODIFIED)
                .then(|| info.attribute_uint64(gio::FILE_ATTRIBUTE_TIME_MODIFIED)),
        }
    }

    fn differs(self, now: Self) -> bool {
        fn differ<T: PartialEq>(before: Option<T>, now: Option<T>) -> bool {
            before.zip(now).is_some_and(|(before, now)| before != now)
        }
        self.kind != now.kind
            || (self.kind != gio::FileType::Directory
                && (differ(self.size, now.size) || differ(self.modified, now.modified)))
    }
}

/// The items a copy has read, by URI.
#[derive(Clone, Default)]
pub(super) struct ReadItems(Rc<RefCell<HashMap<glib::GString, State>>>);

impl ReadItems {
    /// `info` must be from before the item was read, so that a change during the copy shows.
    pub(super) fn add(&self, source: &gio::File, info: &gio::FileInfo) {
        self.0.borrow_mut().insert(source.uri(), State::of(info));
    }
}

/// Where nothing was read, everything stays.
#[derive(Default)]
pub(super) struct CopiedSources {
    read: ReadItems,
    skipped_links: Vec<gio::File>,
}

impl CopiedSources {
    pub(super) fn new(read: ReadItems, skipped_links: Vec<gio::File>) -> Self {
        Self {
            read,
            skipped_links,
        }
    }

    /// What stays is returned after a failure too.
    pub(super) async fn delete(
        &self,
        source: &gio::File,
        cancellable: &gio::Cancellable,
    ) -> (Vec<KeptItem>, Result<(), glib::Error>) {
        let mut deletion = CopiedDeletion {
            copied: self,
            cancellable,
            kept: Vec::new(),
        };
        let deleted = deletion.delete_root(source).await;
        (deletion.kept, deleted)
    }

    fn keeps(&self, file: &gio::File, info: &gio::FileInfo) -> Option<KeptCause> {
        if self.skipped_links.iter().any(|link| link.equal(file)) {
            return Some(KeptCause::Skipped(SpecialKind::Symlink));
        }
        let read = self.read.0.borrow().get(&file.uri()).copied();
        read.is_none_or(|read| read.differs(State::of(info)))
            .then_some(KeptCause::Changed)
    }
}

fn is_ftp(file: &gio::File) -> bool {
    file.uri_scheme()
        .is_some_and(|scheme| scheme.starts_with("ftp"))
}

struct CopiedDeletion<'a> {
    copied: &'a CopiedSources,
    cancellable: &'a gio::Cancellable,
    kept: Vec<KeptItem>,
}

impl CopiedDeletion<'_> {
    async fn delete_root(&mut self, source: &gio::File) -> Result<(), glib::Error> {
        let info = match self.listed_anew(source).await? {
            Some(info) => info,
            None => self.queried(source).await?,
        };
        self.delete(source.clone(), info).await.map(drop)
    }

    async fn queried(&self, source: &gio::File) -> Result<gio::FileInfo, glib::Error> {
        await_cancellable(source, self.cancellable, |source, cancellable, result| {
            source.query_info_async(
                STATE,
                gio::FileQueryInfoFlags::NOFOLLOW_SYMLINKS,
                glib::Priority::DEFAULT,
                Some(cancellable),
                move |output| result.resolve(output),
            );
        })
        .await
    }

    /// GVfs answers for an FTP file from its last listing of the folder, which may be from before
    /// the copy.
    async fn listed_anew(&self, source: &gio::File) -> Result<Option<gio::FileInfo>, glib::Error> {
        let Some((folder, name)) = source
            .parent()
            .zip(source.basename())
            .filter(|_| is_ftp(source))
        else {
            return Ok(None);
        };
        let enumerator = self.list(&folder).await?;
        loop {
            let children = next_children(&enumerator, self.cancellable).await?;
            if children.is_empty() {
                return Ok(None);
            }
            if let Some(info) = children.into_iter().find(|child| child.name() == name) {
                return Ok(Some(info));
            }
        }
    }

    async fn list(
        &self,
        folder: &gio::File,
    ) -> Result<gio_close::Closing<gio::FileEnumerator>, glib::Error> {
        gio_close::enumerate_children(
            folder,
            STATE,
            gio::FileQueryInfoFlags::NOFOLLOW_SYMLINKS,
            Some(self.cancellable),
        )
        .await
    }

    /// Whether the item is gone.
    fn delete(
        &mut self,
        file: gio::File,
        info: gio::FileInfo,
    ) -> Pin<Box<dyn Future<Output = Result<bool, glib::Error>> + '_>> {
        Box::pin(async move {
            if let Some(cause) = self.copied.keeps(&file, &info) {
                self.keep(&file, cause);
                return Ok(false);
            }
            if info.file_type() == gio::FileType::Directory && !self.delete_children(&file).await? {
                return Ok(false);
            }
            match permanently_delete(file.clone(), false, self.cancellable.clone()).await {
                Ok(()) => Ok(true),
                // Something was added since its children were listed.
                Err(error) if error.matches(gio::IOErrorEnum::NotEmpty) => {
                    self.keep(&file, KeptCause::Changed);
                    Ok(false)
                }
                Err(error) => Err(error),
            }
        })
    }

    /// Whether they are all gone.
    async fn delete_children(&mut self, folder: &gio::File) -> Result<bool, glib::Error> {
        let enumerator = self.list(folder).await?;
        let mut all_gone = true;
        loop {
            let children = next_children(&enumerator, self.cancellable).await?;
            if children.is_empty() {
                return Ok(all_gone);
            }
            for child in children {
                let file = folder.child(child.name());
                let info = self.latest(&file, child).await?;
                all_gone &= self.delete(file, info).await?;
            }
        }
    }

    /// A file may change while those listed before it are deleted. Over FTP only another listing
    /// of the whole folder would show it.
    async fn latest(
        &self,
        file: &gio::File,
        listed: gio::FileInfo,
    ) -> Result<gio::FileInfo, glib::Error> {
        let stays_or_is_listed_next = self.copied.keeps(file, &listed).is_some()
            || listed.file_type() == gio::FileType::Directory;
        if stays_or_is_listed_next || is_ftp(file) {
            return Ok(listed);
        }
        self.queried(file).await
    }

    fn keep(&mut self, file: &gio::File, cause: KeptCause) {
        self.kept
            .extend(location_for_file(file).map(|location| KeptItem { location, cause }));
    }
}

#[cfg(test)]
pub(super) async fn delete_children_for_test(folder: gio::File, cancellable: gio::Cancellable) {
    let copied = CopiedSources::default();
    let mut deletion = CopiedDeletion {
        copied: &copied,
        cancellable: &cancellable,
        kept: Vec::new(),
    };
    let _ = deletion.delete_children(&folder).await;
}
