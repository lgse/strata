// SPDX-License-Identifier: MIT

use std::{
    cell::{Cell, Ref, RefCell},
    collections::HashSet,
    path::{Path, PathBuf},
    rc::Rc,
    time::Duration,
};

use gio::prelude::VolumeMonitorExt;
use rune::Tx;
use strata_core::{
    model::{FolderSort, LoadHandle, Location, SortOptions},
    storage::writer,
};
use strata_desktop::settings::{
    FOLDER_VIEWS_SAVE_DELAY as SAVE_DELAY, FOLDER_VIEWS_USE_SAVE_DELAY as USE_SAVE_DELAY,
    FolderViewStore, Preferences, UnreadableAtStartup, Written,
    folder_sort_policy::{self, DefaultSort},
    folder_view_policy,
    folder_views::{FolderViews, TakenViews, VolumeRoot, key_for_location},
    folder_views_path, parse_preferences,
    save_notice::NoticeProblem,
    settings_path, sort_preferences,
    trashed::TrashedValues,
};
use strata_fs::{
    adapters::{
        Watched, invalidate_mount_snapshot, private_volumes, probes, watch, with_mount_snapshot,
    },
    app::{Browser, FolderSortResolver},
    services::ItemIdentity,
};

use crate::{
    App,
    slots::{Later, WeakLater},
};

/// What every window of the process shares while one is open ([`Kept::load`]).
struct Shared {
    /// Shared with each browser's resolver of folders' sorts ([`Kept::follow_sorts`]).
    store: Rc<RefCell<FolderViewStore>>,
    /// Values of trashed folders, kept in memory for Put back or undo during this session.
    trashed: RefCell<TrashedValues<TakenViews>>,
    /// Moves whenever the values change, in any window or from another process.
    revision: Cell<u64>,
    /// Moves when the folders' sorts may have changed.
    sorts: Cell<u64>,
    /// Every window's queue, to wake the others when the values change.
    windows: RefCell<Vec<WeakLater<App>>>,
    reading: RefCell<HashSet<PathBuf>>,
    _volumes: private_volumes::Subscription,
}

thread_local! {
    /// The process's [`Shared`], while a window holds it: the interface thread's.
    static SHARED: RefCell<std::rc::Weak<Shared>> = const { RefCell::new(std::rc::Weak::new()) };
}

impl Shared {
    /// The process's values: read from the file by the first window, then the open ones'.
    fn join(later: &Later<App>) -> Rc<Self> {
        let shared = SHARED.with(|shared| {
            let mut shared = shared.borrow_mut();
            shared.upgrade().unwrap_or_else(|| {
                let fresh = Rc::new(Self {
                    store: Rc::new(RefCell::new(FolderViewStore::load())),
                    trashed: RefCell::default(),
                    revision: Cell::new(0),
                    sorts: Cell::new(0),
                    windows: RefCell::default(),
                    reading: RefCell::default(),
                    _volumes: follow_volumes(),
                });
                *shared = Rc::downgrade(&fresh);
                fresh
            })
        });
        shared.sync_volumes();
        let mut windows = shared.windows.borrow_mut();
        windows.retain(WeakLater::is_live);
        windows.push(later.downgrade());
        drop(windows);
        shared
    }

    fn any_window() -> Option<Later<App>> {
        SHARED.with(|shared| {
            let shared = shared.borrow().upgrade()?;
            let windows = shared.windows.borrow();
            windows.iter().find_map(WeakLater::upgrade)
        })
    }

    fn moved(&self, own: &Later<App>) {
        self.revision.set(self.revision.get() + 1);
        let own = own.downgrade();
        for window in self.windows.borrow().iter() {
            if window.same_as(&own) {
                continue;
            }
            if let Some(later) = window.upgrade() {
                later.then(follow_others);
            }
        }
        crate::host::queues::wake_pending();
    }
}

impl Shared {
    fn live() -> Option<Rc<Self>> {
        SHARED.with(|shared| shared.borrow().upgrade())
    }

    /// A folder opened before its volume's file was read, as at launch, is in the default view.
    fn show_saved_views_on(&self, root: &Path) {
        for window in self.windows.borrow().iter() {
            let Some(later) = window.upgrade() else {
                continue;
            };
            let root = root.to_path_buf();
            later.then(move |app: &mut App, _: &mut Tx| {
                let shown = app.browser.active_location();
                let on_volume = shown
                    .as_ref()
                    .and_then(Location::native_path)
                    .and_then(private_volumes::root_for)
                    == Some(root);
                if on_volume {
                    crate::shell::view_modes::follow_again(app);
                }
                on_volume
            });
        }
    }

    fn sync_volumes(&self) {
        let roots = private_volumes::roots();
        let (forgot, learned) = {
            let mut store = self.store.borrow_mut();
            let gone: Vec<PathBuf> = store
                .volumes()
                .iter()
                .map(|volume| volume.path.clone())
                .filter(|path| !roots.contains(path))
                .collect();
            let mut forgot = false;
            for path in &gone {
                forgot |= store.detach_volume(path);
            }
            let learned = with_mount_snapshot(|snapshot| store.learn_removable(snapshot.removable));
            (forgot, learned)
        };
        if forgot {
            tell_windows(false);
        }
        let known: Vec<PathBuf> = self
            .store
            .borrow()
            .volumes()
            .iter()
            .map(|volume| volume.path.clone())
            .collect();
        for root in roots {
            if (known.contains(&root) && !learned.contains(&root))
                || !self.reading.borrow_mut().insert(root.clone())
            {
                continue;
            }
            glib::MainContext::default().spawn_local(read_volume(root));
        }
    }
}

async fn read_volume(root: PathBuf) {
    let saved = FolderViewStore::read_volume(root.clone()).await;
    let Some(shared) = Shared::live() else {
        return;
    };
    shared.reading.borrow_mut().remove(&root);
    if !private_volumes::roots().contains(&root) {
        return;
    }
    let uuid = with_mount_snapshot(|snapshot| {
        snapshot
            .removable
            .iter()
            .find(|removable| removable.path == root)
            .map(|removable| removable.uuid.clone())
    });
    let volume = VolumeRoot {
        path: root.clone(),
        uuid,
    };
    let changed = shared.store.borrow_mut().attach_volume(volume, saved);
    let owed = shared.store.borrow().views().has_unsaved();
    if changed || owed {
        shared.show_saved_views_on(&root);
        tell_windows(owed);
    }
}

/// Every window reads the values again; only one schedules the write that is `owed`.
fn tell_windows(owed: bool) {
    let Some(later) = Shared::any_window() else {
        return;
    };
    later.then(move |app: &mut App, tx: &mut Tx| {
        let kept = app.window.folder_views_mut();
        kept.sorts_moved();
        kept.moved();
        if owed {
            kept.schedule(SAVE_DELAY, tx);
        }
        follow_sorts_moved(app);
        true
    });
    crate::host::queues::wake_pending();
}

fn follow_volumes() -> private_volumes::Subscription {
    thread_local! {
        static MOUNTS_FOLLOWED: Cell<bool> = const { Cell::new(false) };
    }
    let sync = || {
        if let Some(shared) = Shared::live() {
            shared.sync_volumes();
        }
    };
    // GIO lists a mount after the mount table shows it, and only then gives its folders' key.
    if !cfg!(test) && !MOUNTS_FOLLOWED.replace(true) {
        // These handlers are connected before the mount snapshot's own, so they run first and
        // would read the list from before the mount.
        let listed = move || {
            invalidate_mount_snapshot();
            sync();
        };
        let monitor = gio::VolumeMonitor::get();
        monitor.connect_mount_added(move |_, _| listed());
        monitor.connect_mount_changed(move |_, _| listed());
    }
    private_volumes::subscribe(move || {
        glib::MainContext::default().invoke(sync);
    })
}

fn follow_others(app: &mut App, _: &mut Tx) -> bool {
    follow_sorts_moved(app);
    true
}

/// The one timer a write waits on, on the window's clock (`Tx::clock`).
#[derive(Debug, Default)]
struct Timer {
    /// When the write is due, and the delay it was asked with.
    due: Option<(f64, Duration)>,
}

/// What a poll finds of the timer.
#[derive(Debug, PartialEq)]
enum Tick {
    Idle,
    Wait(Duration),
    Due,
}

impl Timer {
    fn ask(&mut self, clock: f64, delay: Duration) -> Option<f64> {
        if self.due.is_some_and(|(_, held)| held <= delay) {
            return None;
        }
        let due = clock + delay.as_secs_f64();
        self.due = Some((due, delay));
        Some(due)
    }

    fn tick(&mut self, clock: f64) -> Tick {
        match self.due {
            None => Tick::Idle,
            Some((due, _)) if clock >= due => {
                self.due = None;
                Tick::Due
            }
            Some((due, _)) => Tick::Wait(Duration::from_secs_f64(due - clock)),
        }
    }

    fn clear(&mut self) {
        *self = Self::default();
    }
}

/// The process's store, its timer, and what follows the file.
pub(crate) struct Kept {
    /// The process's values ([`Shared`]).
    shared: Rc<Shared>,
    /// The shared store, as the browser's resolver of folders' sorts holds it.
    store: Rc<RefCell<FolderViewStore>>,
    timer: Timer,
    later: Later<App>,
    exiting: bool,
    /// Follows what another Strata process, such as the portal chooser, saves.
    _monitors: [LoadHandle; 2],
    /// The browser's resolver counted a folder only opened as used: a write is owed.
    used: Rc<Cell<bool>>,
    /// The sorts' move this window's columns last followed ([`Shared::sorts`]).
    followed_sorts: u64,
}

impl Kept {
    pub(crate) fn load(later: Later<App>) -> Self {
        let monitors = [follow_file(later.clone()), follow_settings(later.clone())];
        let shared = Shared::join(&later);
        Self {
            store: shared.store.clone(),
            followed_sorts: shared.sorts.get(),
            shared,
            timer: Timer::default(),
            exiting: false,
            later,
            _monitors: monitors,
            used: Rc::default(),
        }
    }

    /// The values changed here: a view reads them again, here and in the other windows.
    fn moved(&self) {
        self.shared.moved(&self.later);
    }

    /// The folders' sorts may have changed: every window's columns follow.
    fn sorts_moved(&self) {
        self.shared.sorts.set(self.shared.sorts.get() + 1);
    }

    fn note_changed(&mut self, affects_sorts: bool, tx: &mut Tx) {
        if affects_sorts {
            self.sorts_moved();
        }
        self.moved();
        self.schedule(SAVE_DELAY, tx);
    }

    pub(crate) fn follow_sorts(&self, browser: &Rc<Browser>, saved: &Preferences) {
        if saved.remember_folder_views {
            browser.set_folder_sorts(Some(self.resolver()));
        }
    }

    /// Updates `browser`'s folder-sort resolver live when `remember_folder_views` changes.
    pub(crate) fn sync_sorts(&self, browser: &Rc<Browser>, saved: &Preferences) {
        browser.set_folder_sorts(saved.remember_folder_views.then(|| self.resolver()));
    }

    /// `resolve_folder_sort`: a remembered folder's own sort, or the default.
    fn resolver(&self) -> FolderSortResolver {
        let (store, used) = (self.store.clone(), self.used.clone());
        Rc::new(move |location: &Location, opened: bool| {
            // The browser holds it only while folders' views are remembered.
            let Some(key) = key_for_location(location) else {
                return FolderSort::Unremembered;
            };
            let mut store = store.borrow_mut();
            let (sort, touched) = folder_sort_policy::folder_sort(store.views_mut(), &key, opened);
            if touched {
                used.set(true);
            }
            sort
        })
    }

    /// Asks for a write `delay` from now, unless one is due sooner (`schedule_folder_views_write`).
    fn schedule(&mut self, delay: Duration, tx: &mut Tx) {
        if self.store.borrow().load_failure().is_some() {
            self.write(false);
            return;
        }
        if let Some(due) = self.timer.ask(tx.clock(), delay) {
            tx.wake_at(due);
        }
    }

    /// Starts a write of the values as they are (`write_folder_views`).
    fn write(&mut self, exit: bool) {
        self.timer.clear();
        let pending = match self.store.borrow_mut().begin_write(exit) {
            Ok(pending) => pending,
            Err(UnreadableAtStartup { path, error }) => {
                tracing::warn!(%error, path = %path.display(), "folder views can't be saved");
                let later = self.later.clone();
                later.then(move |app: &mut App, _: &mut Tx| {
                    crate::shell::saved(app).report_folder_views_problem(
                        NoticeProblem::UnreadableAtStartup,
                        &path,
                        &error,
                    );
                    false
                });
                return;
            }
        };
        let later = self.later.clone();
        glib::MainContext::default().spawn_local(async move {
            let written = pending.finished().await;
            later.then(move |app: &mut App, tx: &mut Tx| saved(app, written, tx));
        });
    }
}

pub(crate) fn has_saved(app: &App) -> bool {
    !views(app).is_empty()
}

pub(crate) fn set_remember(app: &mut App, enabled: bool, tx: &mut Tx) {
    let mut prune = None;
    crate::shell::saved(app).change(|settings| {
        prune = folder_view_policy::set_remember_folder_views(settings, enabled);
    });
    if let Some(prune) = prune {
        change_sorts(app, |views| prune.apply(views), tx);
    }
    crate::shell::sync_folder_sorts(app);
    crate::shell::settle(app, tx);
}

pub(crate) fn set_default_sort(app: &mut App, options: SortOptions, tx: &mut Tx) {
    let mut stored = None;
    crate::shell::saved(app).mutate(
        |settings| match folder_sort_policy::set_default_sort_options(settings, options) {
            DefaultSort::Stored(prune) => {
                stored = Some(prune);
                true
            }
            DefaultSort::Unstorable => false,
        },
    );
    let Some(prune) = stored else {
        return;
    };
    crate::shell::saved(app).commit();
    if let Some(prune) = prune {
        change_sorts(app, |views| prune.apply(views), tx);
    }
    let sort = sort_preferences(crate::shell::preferences(app));
    crate::shell::sync_default_preferences(app, sort);
    crate::shell::settle(app, tx);
}

/// Also clears what another Strata process saved and this one has not merged yet.
pub(crate) fn forget_all(app: &mut App, tx: &mut Tx) {
    change_sorts(
        app,
        |views| {
            views.clear();
            true
        },
        tx,
    );
    follow_sorts_moved(app);
    crate::shell::view_modes::follow_again(app);
}

pub(crate) fn views(app: &App) -> Ref<'_, FolderViews> {
    Ref::map(
        app.window.folder_views().store.borrow(),
        FolderViewStore::views,
    )
}

/// Moves whenever the values change: a view that shows a folder's value reads it again.
pub(crate) fn revision(app: &App) -> u64 {
    app.window.folder_views().shared.revision.get()
}

#[cfg(test)]
pub(crate) fn sorts_revision(app: &App) -> u64 {
    app.window.folder_views().shared.sorts.get()
}

/// Changes the values; when `change` says they changed, a write is asked for.
pub(crate) fn change(app: &mut App, change: impl FnOnce(&mut FolderViews) -> bool, tx: &mut Tx) {
    change_inner(app, change, false, tx);
}

pub(crate) fn chosen(app: &mut App, location: &Location, options: SortOptions, tx: &mut Tx) {
    let settings = crate::shell::preferences(app);
    let kept = folder_sort_policy::keep_folder_sort(settings, location, options);
    if let Some(kept) = kept {
        change_sorts(app, |views| kept.apply(views), tx);
    }
}

/// Saved values follow a folder renamed or moved within Strata, whether or not
/// per-folder settings are in use, and are dropped when it moves somewhere
/// that is not remembered.
pub(crate) fn relocate(
    app: &mut App,
    from: &Location,
    to: &Location,
    merged: bool,
    tx: &mut Tx,
) -> bool {
    let Some(from) = key_for_location(from) else {
        return false;
    };
    let to = key_for_location(to);
    change_sorts(app, |views| views.relocate(&from, to.as_ref(), merged), tx)
}

/// Drops the values of a removed folder and of the folders inside it. A
/// `trash_identity` keeps them for [`restore`] until the session ends.
pub(crate) fn forget_within(
    app: &mut App,
    location: &Location,
    trash_identity: Option<ItemIdentity>,
    tx: &mut Tx,
) -> bool {
    let Some(key) = key_for_location(location) else {
        return false;
    };
    let kept = app.window.folder_views_mut();
    if let Some(identity) = trash_identity {
        kept.shared.trashed.borrow_mut().forget_identity(identity);
    }
    let taken = kept.store.borrow_mut().views_mut().take_within(&key);
    let keys = taken.len();
    if keys == 0 {
        return false;
    }
    if let (Some(identity), Some(root)) = (trash_identity, location.native_path()) {
        kept.shared
            .trashed
            .borrow_mut()
            .keep(root.to_path_buf(), identity, taken, keys);
    }
    kept.note_changed(true, tx);
    true
}

pub(crate) fn restore(
    app: &mut App,
    location: &Location,
    identity: Option<ItemIdentity>,
    tx: &mut Tx,
) -> bool {
    let (Some(root), Some(identity)) = (location.native_path(), identity) else {
        return false;
    };
    let taken = app
        .window
        .folder_views()
        .shared
        .trashed
        .borrow_mut()
        .take_restored(root, identity);
    taken.is_some_and(|taken| change_sorts(app, |views| views.put_back(taken), tx))
}

/// A local folder that failed to open because it was deleted forgets its
/// saved values and those of the folders inside it.
pub(crate) fn forget_missing_folder(app: &App, location: &Location) {
    let (Some(path), Some(key)) = (location.native_path(), key_for_location(location)) else {
        return;
    };
    let kept = app.window.folder_views();
    if !kept.store.borrow().views().may_forget(&key) {
        return;
    }
    let path = path.to_owned();
    let later = kept.later.downgrade();
    glib::MainContext::default().spawn_local(async move {
        if !probes::folder_was_deleted(&path).await {
            return;
        }
        let Some(later) = later.upgrade().or_else(Shared::any_window) else {
            return;
        };
        later.then(move |app: &mut App, tx: &mut Tx| {
            change_sorts(app, |views| views.relocate(&key, None, false), tx)
        });
        crate::host::queues::wake_pending();
    });
}

pub(crate) fn change_sorts(
    app: &mut App,
    change_views: impl FnOnce(&mut FolderViews) -> bool,
    tx: &mut Tx,
) -> bool {
    change_inner(app, change_views, true, tx)
}

fn change_inner(
    app: &mut App,
    change: impl FnOnce(&mut FolderViews) -> bool,
    affects_sorts: bool,
    tx: &mut Tx,
) -> bool {
    let kept = app.window.folder_views_mut();
    let changed = change(kept.store.borrow_mut().views_mut());
    if changed {
        kept.note_changed(affects_sorts, tx);
    }
    changed
}

/// From the window's poll: starts the write when it is due.
pub(crate) fn poll(app: &mut App, clock: f64, tx: &mut Tx) {
    let kept = app.window.folder_views_mut();
    if kept.used.take() {
        kept.schedule(USE_SAVE_DELAY, tx);
    }
    match kept.timer.tick(clock) {
        Tick::Idle => {}
        Tick::Wait(left) => tx.wake_after(left),
        Tick::Due => kept.write(false),
    }
    follow_sorts_moved(app);
}

fn follow_sorts_moved(app: &mut App) {
    let kept = app.window.folder_views_mut();
    let moved = kept.shared.sorts.get();
    if moved != kept.followed_sorts {
        kept.followed_sorts = moved;
        crate::shell::resync_column_sorts(app);
    }
}

pub(crate) fn flush_at_exit(app: &mut App) {
    let kept = app.window.folder_views_mut();
    if !kept.exiting && kept.store.borrow().views().has_unsaved() {
        kept.exiting = true;
        kept.write(true);
    }
}

/// How a write went (`folder_views_saved`).
fn saved(app: &mut App, written: Written, tx: &mut Tx) -> bool {
    match written {
        Written::Busy => {
            app.window.folder_views_mut().schedule(SAVE_DELAY, tx);
            false
        }
        Written::Failed { path, error } => {
            tracing::warn!(%error, path = %path.display(), "unable to save the folder views");
            crate::shell::saved(app).report_folder_views_problem(
                NoticeProblem::WriteFailed,
                &path,
                &error,
            );
            false
        }
        Written::Saved { merged, write } => {
            crate::shell::saved(app).folder_views_saved();
            let kept = app.window.folder_views_mut();
            let adopted = merged.is_some_and(|merged| kept.adopt(merged));
            kept.store.borrow_mut().finish_write(write);
            adopted
        }
    }
}

impl Kept {
    /// Merges this process's unsaved changes over what another one saved.
    fn adopt(&mut self, saved: FolderViews) -> bool {
        let changed = self.store.borrow_mut().adopt(saved);
        if changed {
            // What another process saved may hold other sorts.
            self.sorts_moved();
            self.moved();
        }
        changed
    }
}

fn follow_file(later: Later<App>) -> LoadHandle {
    let live = later.clone();
    watch(
        &Location::local(folder_views_path()),
        Watched::File,
        move |_, _| reread(&later),
        move || reread(&live),
    )
}

fn reread(later: &Later<App>) {
    let later = later.clone();
    glib::MainContext::default().spawn_local(async move {
        if let Some(saved) = FolderViewStore::reread().await {
            later.then(move |app: &mut App, _: &mut Tx| app.window.folder_views_mut().adopt(saved));
        }
    });
}

fn follow_settings(later: Later<App>) -> LoadHandle {
    let live = later.clone();
    watch(
        &Location::local(settings_path()),
        Watched::File,
        move |_, _| reread_settings(&later),
        move || reread_settings(&live),
    )
}

fn reread_settings(later: &Later<App>) {
    let later = later.clone();
    glib::MainContext::default().spawn_local(async move {
        let reread = writer::reread(settings_path(), parse_preferences).await;
        if let Ok(Ok(Some(saved))) = reread {
            later.then(move |app: &mut App, tx: &mut Tx| adopt_external_defaults(app, saved, tx));
        }
    });
}

fn adopt_external_defaults(app: &mut App, saved: Preferences, tx: &mut Tx) -> bool {
    if !crate::shell::saved(app).can_adopt_defaults()
        || !crate::shell::saved(app).adopt_defaults_from_disk(saved)
    {
        return false;
    }
    let sort = sort_preferences(crate::shell::preferences(app));
    crate::shell::sync_default_preferences(app, sort);
    crate::shell::sync_live_preferences(app, tx);
    let kept = app.window.folder_views();
    kept.sorts_moved();
    kept.moved();
    crate::shell::settle(app, tx);
    true
}

#[cfg(test)]
mod tests;
