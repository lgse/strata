// SPDX-License-Identifier: MIT
//! Listing GIO (non-native) folders through their remote mount lane.

use super::*;
use crate::services::{NetworkDiscovery, network_discovery};

const DEVICE_SEARCH_WINDOW: Duration = Duration::from_millis(1500);
const DEVICE_SEARCH_INTERVAL: Duration = Duration::from_millis(150);

/// One remote directory load in its admitted lane.
struct RemoteLoad<'a> {
    request: &'a DirectoryRequest,
    location: &'a Location,
    started: Instant,
    deadline: Instant,
    emit: &'a Rc<dyn Fn(DirectoryEvent)>,
    admitted: &'a mount_lanes::Admitted,
    directory: gio::File,
    can_trash: Option<bool>,
    can_delete: Option<bool>,
    total_entries: usize,
    names_digest: u64,
    first_batch: bool,
}

impl RemoteLoad<'_> {
    fn remaining(&self) -> Duration {
        self.deadline.saturating_duration_since(Instant::now())
    }

    fn elapsed_ms(&self) -> u64 {
        self.started.elapsed().as_millis() as u64
    }

    fn finish_time_budget(&self) {
        if !crate::adapters::volume::remote_mounts::location_mount_present(self.location) {
            tracing::warn!(
                request_id = self.request.id.0,
                entries = self.total_entries,
                elapsed_ms = self.elapsed_ms(),
                "remote mount gone when directory load time budget expired"
            );
            (self.emit)(DirectoryEvent::Failed {
                request_id: self.request.id,
                message: crate::i18n::tr("The location is not mounted"),
                refused: false,
                denied: false,
                not_mounted: true,
            });
            return;
        }
        if self.total_entries == 0 && is_network_root(self.location) {
            tracing::warn!(
                request_id = self.request.id.0,
                "network discovery gave no answer"
            );
            (self.emit)(DirectoryEvent::Failed {
                request_id: self.request.id,
                message: network_blocked_message(),
                refused: false,
                denied: false,
                not_mounted: false,
            });
            return;
        }
        self.finish_truncated("time budget");
    }

    fn finish_truncated(&self, reason: &'static str) {
        let request_id = self.request.id;
        tracing::warn!(
            request_id = request_id.0,
            entries = self.total_entries,
            elapsed_ms = self.elapsed_ms(),
            reason,
            "directory load truncated"
        );
        (self.emit)(DirectoryEvent::Finished {
            request_id,
            truncated: true,
            can_trash: self.can_trash,
            can_delete: self.can_delete,
        });
    }

    fn report_failure(&self, error: &glib::Error, message: &'static str) {
        tracing::warn!(
            request_id = self.request.id.0,
            error_domain = ?error.domain(),
            error_code = error.code(),
            "{message}"
        );
        self.admitted
            .progress()
            .answered(&Err::<(), _>(error.clone()));
        (self.emit)(remote_directory_failure(
            self.request.id,
            self.location,
            error,
        ));
    }

    /// Emits the folder's change stamp; `Break` once the time budget ran out.
    async fn stamp(&self) -> ControlFlow<()> {
        if !stamped_remotely(self.location) {
            return ControlFlow::Continue(());
        }
        let read_at = SystemTime::now();
        let queried = self
            .admitted
            .call(glib::future_with_timeout(
                self.remaining(),
                self.directory.query_info_future(
                    FOLDER_ATTRIBUTES,
                    gio::FileQueryInfoFlags::NONE,
                    glib::Priority::LOW,
                ),
            ))
            .await;
        match queried {
            Ok(Ok(info)) => {
                self.admitted.progress().beat();
                if !self.location.is_administrator() {
                    (self.emit)(DirectoryEvent::Writable {
                        request_id: self.request.id,
                        can_write: info_can_write(&info),
                    });
                }
                (self.emit)(DirectoryEvent::Stamp {
                    request_id: self.request.id,
                    stamp: Box::new(remote_stamp(
                        self.location.uri_value().unwrap_or_default(),
                        &info,
                        read_at,
                    )),
                });
            }
            Ok(Err(error)) => self.admitted.progress().answered(&Err::<(), _>(error)),
            Err(_) => return ControlFlow::Break(()),
        }
        ControlFlow::Continue(())
    }

    /// Opens the enumeration; `None` once the load has ended.
    async fn open(&self) -> Option<gio::FileEnumerator> {
        let attributes = if self.request.include_metadata || self.location.is_administrator() {
            FULL_ATTRIBUTES
        } else {
            LIST_ATTRIBUTES
        };
        let opened = self
            .admitted
            .call(glib::future_with_timeout(
                self.remaining(),
                self.directory.enumerate_children_future(
                    attributes,
                    gio::FileQueryInfoFlags::NONE,
                    glib::Priority::DEFAULT,
                ),
            ))
            .await;
        match opened {
            Ok(Ok(enumerator)) => {
                self.admitted.progress().beat();
                Some(enumerator)
            }
            Ok(Err(error)) => {
                self.report_failure(&error, "directory load failed");
                None
            }
            Err(_) => {
                self.finish_time_budget();
                None
            }
        }
    }

    fn finish(&self) {
        let request_id = self.request.id;
        tracing::info!(
            request_id = request_id.0,
            entries = self.total_entries,
            elapsed_ms = self.elapsed_ms(),
            "directory load finished"
        );
        (self.emit)(DirectoryEvent::ListingDigest {
            request_id,
            names_digest: self.names_digest,
        });
        (self.emit)(DirectoryEvent::Finished {
            request_id,
            truncated: false,
            can_trash: self.can_trash,
            can_delete: self.can_delete,
        });
    }

    fn learn_capabilities(&mut self, files: &[gio::FileInfo]) {
        if self.can_trash.is_none() {
            self.can_trash = files.iter().find_map(info_can_trash);
        }
        if self.can_delete.is_none() {
            self.can_delete = files.iter().find_map(info_can_delete);
        }
    }

    /// Emits one batch; `Break` once the entry budget is exhausted.
    fn batch(&mut self, files: Vec<gio::FileInfo>) -> ControlFlow<()> {
        self.admitted.progress().beat();
        self.learn_capabilities(&files);
        let request_id = self.request.id;
        let mut entries: Vec<_> = files
            .into_iter()
            .filter_map(|info| listed_entry(request_id, self.location, &self.directory, info))
            .collect();
        let remaining_capacity = self.request.max_entries.saturating_sub(self.total_entries);
        let entry_budget_exhausted = entries.len() > remaining_capacity;
        entries.truncate(remaining_capacity);
        self.total_entries += entries.len();
        self.names_digest = entries.iter().fold(self.names_digest, |digest, entry| {
            digest.wrapping_add(name_hash(&entry.native_name))
        });
        if self.first_batch {
            tracing::info!(
                request_id = request_id.0,
                entries = entries.len(),
                elapsed_ms = self.elapsed_ms(),
                "first directory batch ready"
            );
            self.first_batch = false;
        }
        (self.emit)(DirectoryEvent::Batch {
            request_id,
            entries,
        });
        if entry_budget_exhausted {
            self.finish_truncated("entry budget");
            return ControlFlow::Break(());
        }
        ControlFlow::Continue(())
    }

    async fn next_batch(&mut self, enumerator: &gio::FileEnumerator) -> ControlFlow<()> {
        let remaining = self.remaining();
        if remaining.is_zero() {
            self.finish_time_budget();
            return ControlFlow::Break(());
        }
        let next = self
            .admitted
            .call(glib::future_with_timeout(
                remaining,
                enumerator
                    .next_files_future(self.request.batch_size as i32, glib::Priority::DEFAULT),
            ))
            .await;
        match next {
            Ok(Ok(files)) if files.is_empty() => {
                self.admitted.progress().beat();
                self.finish();
                ControlFlow::Break(())
            }
            Ok(Ok(files)) => self.batch(files),
            Ok(Err(error)) => {
                self.report_failure(&error, "directory load interrupted");
                ControlFlow::Break(())
            }
            Err(_) => {
                self.finish_time_budget();
                ControlFlow::Break(())
            }
        }
    }

    /// GVfs answers the first read of `network:///` before any device has replied to it, so an
    /// empty folder is read again for a moment rather than reported as a network without devices.
    /// A read that does not come back empty forgets the reason an earlier one found.
    async fn await_first_device(&self) {
        let until = Instant::now() + DEVICE_SEARCH_WINDOW.min(self.remaining());
        let mut found = NetworkDiscovery::Searched;
        while self.lists_nothing().await {
            found = network_discovery::examine().await;
            if found != NetworkDiscovery::Searched || Instant::now() >= until {
                break;
            }
            glib::timeout_future(DEVICE_SEARCH_INTERVAL).await;
        }
        found.remember();
    }

    /// A read that fails or gives no answer is left for [`Self::open`] to report.
    async fn lists_nothing(&self) -> bool {
        let read = async {
            let enumerator = self
                .directory
                .enumerate_children_future(
                    gio::FILE_ATTRIBUTE_STANDARD_NAME,
                    gio::FileQueryInfoFlags::NONE,
                    glib::Priority::DEFAULT,
                )
                .await?;
            enumerator
                .next_files_future(1, glib::Priority::DEFAULT)
                .await
        };
        let answer = self
            .admitted
            .call(glib::future_with_timeout(self.remaining(), read))
            .await;
        let Ok(Ok(files)) = answer else {
            return false;
        };
        // GVfs answered: the search window is not a stalled mount.
        self.admitted.progress().beat();
        files.is_empty()
    }

    async fn run(&mut self) {
        if self.remaining().is_zero() {
            self.finish_time_budget();
            return;
        }
        if self.stamp().await.is_break() {
            self.finish_time_budget();
            return;
        }
        if is_network_root(self.location) {
            self.await_first_device().await;
        }
        let Some(enumerator) = self.open().await else {
            return;
        };
        while self.next_batch(&enumerator).await.is_continue() {}
    }
}

async fn race_with_drop(
    run: impl std::future::Future<Output = ()>,
    dropped: futures_channel::oneshot::Receiver<()>,
) -> bool {
    use std::future::Future;
    let mut run = std::pin::pin!(run);
    let mut dropped = std::pin::pin!(dropped);
    let mut watch_ended = false;
    std::future::poll_fn(|cx| {
        if !watch_ended {
            match dropped.as_mut().poll(cx) {
                std::task::Poll::Ready(Ok(())) => return std::task::Poll::Ready(true),
                std::task::Poll::Ready(Err(_)) => watch_ended = true,
                std::task::Poll::Pending => {}
            }
        }
        match run.as_mut().poll(cx) {
            std::task::Poll::Ready(()) => std::task::Poll::Ready(false),
            std::task::Poll::Pending => std::task::Poll::Pending,
        }
    })
    .await
}

fn watch_remote_drop(
    location: &Location,
) -> Option<(LoadHandle, futures_channel::oneshot::Receiver<()>)> {
    if !crate::services::is_network_share(location) {
        return None;
    }
    let (drop_tx, drop_rx) = futures_channel::oneshot::channel();
    let drop_tx = Rc::new(RefCell::new(Some(drop_tx)));
    let watched = location.clone();
    let watch = crate::adapters::volume::remote_mounts::follow(Rc::new(move |event| {
        if let crate::services::RemoteMountEvent::Removed(root) = event
            && watched.is_within(&root)
            && let Some(tx) = drop_tx.borrow_mut().take()
        {
            let _ = tx.send(());
        }
    }));
    Some((watch, drop_rx))
}

fn emit_admit_refusal(request_id: RequestId, emit: &Rc<dyn Fn(DirectoryEvent)>) {
    emit(DirectoryEvent::Failed {
        request_id,
        message: crate::services::io_error_message(&ErrorKind::TimedOut.into()),
        refused: true,
        denied: false,
        not_mounted: false,
    });
}

pub(super) fn enumerate_remote(
    request: DirectoryRequest,
    emit: Rc<dyn Fn(DirectoryEvent)>,
    started: Instant,
) -> LoadHandle {
    let request_id = request.id;
    let task = glib::MainContext::default().spawn_local(async move {
        let location = request.location.clone();
        let class = match request.background {
            true => Class::Background,
            false => Class::Interactive,
        };
        let authority = mount_lanes::authority(location.uri_value().unwrap_or_default());
        if !request.background && mount_lanes::wait_while_remote_slow(&authority).await {
            emit(DirectoryEvent::WaitEnded { request_id });
        }
        let Ok(admitted) = mount_lanes::admit_remote(authority, class) else {
            emit_admit_refusal(request_id, &emit);
            return;
        };
        let drop_watch = watch_remote_drop(&location);
        let mut load = RemoteLoad {
            request: &request,
            location: &location,
            started,
            deadline: Instant::now() + request.time_budget,
            emit: &emit,
            admitted: &admitted,
            directory: gio_file_for_location(&location),
            // GVfs's admin backend has no trash operation but reports `access::can-trash`.
            can_trash: location.is_administrator().then_some(false),
            can_delete: None,
            total_entries: 0,
            names_digest: 0,
            first_batch: true,
        };
        let dropped = match drop_watch {
            Some((_watch, drop_rx)) => race_with_drop(load.run(), drop_rx).await,
            None => {
                load.run().await;
                false
            }
        };
        if dropped {
            tracing::warn!(
                request_id = request_id.0,
                entries = load.total_entries,
                elapsed_ms = load.elapsed_ms(),
                "directory load aborted after remote mount removal"
            );
            emit(DirectoryEvent::Failed {
                request_id,
                message: crate::i18n::tr("The location is not mounted"),
                refused: false,
                denied: false,
                not_mounted: true,
            });
        }
    });

    LoadHandle::new(move || {
        tracing::debug!(request_id = request_id.0, "directory load cancelled");
        task.abort();
    })
}
