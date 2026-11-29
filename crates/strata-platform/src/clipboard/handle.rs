// SPDX-License-Identifier: MIT

//! [`Clipboard`]: the app's way to the clipboard, one per state type.

use std::any::Any;
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, VecDeque};
use std::rc::{Rc, Weak};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use rune::{AppHandle, Tx, WindowHandle};

use super::api::{
    Change, CopyId, CopyState, Data, Error, Limits, Offered, ReadError, Selection, Status,
};
use super::content::Content;
use super::files::Files;
use super::hub::{self, Job, Out, Poster, Sink};

type OnChange<S> = Rc<dyn Fn(&mut S, &Change, &mut Tx)>;
type OnData<S> = Box<dyn FnOnce(&mut S, Result<Data, ReadError>, &mut Tx)>;
type OnFiles<S> = Box<dyn FnOnce(&mut S, Result<Files, ReadError>, &mut Tx)>;

enum Pending<S> {
    Data(OnData<S>),
    Files(OnFiles<S>),
}

struct Core<S: 'static> {
    id: u64,
    window_key: RefCell<Option<String>>,
    poster: RefCell<Option<Poster>>,
    pump_pending: Arc<AtomicBool>,
    on_change: RefCell<Option<OnChange<S>>>,
    queue: RefCell<VecDeque<Change>>,
    reads: RefCell<HashMap<u64, Pending<S>>>,
    next_read: Cell<u64>,
    #[cfg(any(test, feature = "test-support"))]
    test: Cell<TestRoute>,
}

impl<S: 'static> Drop for Core<S> {
    fn drop(&mut self) {
        let key = self.window_key.get_mut().take();
        let _ = CORES.try_with(|c| {
            c.borrow_mut().remove(&self.id);
        });
        hub::detach(self.id, key.as_deref());
    }
}

impl<S: 'static> Sink for Core<S> {
    fn queue(&self, change: Change) {
        let mut queue = self.queue.borrow_mut();
        hub::coalesce_push(&mut queue, change);
    }
}

#[cfg(any(test, feature = "test-support"))]
#[doc(hidden)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TestRoute {
    pub as_if_no_data_control: bool,
    /// Behave as if winit's shared display handle were unavailable.
    pub as_if_no_shared_display: bool,
}

thread_local! {
    /// Every handle, by id, for the jobs its poster runs.
    static CORES: RefCell<HashMap<u64, Weak<dyn Any>>> = RefCell::new(HashMap::new());
}

fn core<S: 'static>(id: u64) -> Option<Rc<Core<S>>> {
    CORES
        .with(|c| c.borrow().get(&id).and_then(Weak::upgrade))
        .and_then(|c| c.downcast::<Core<S>>().ok())
}

pub struct Clipboard<S: 'static>(Rc<Core<S>>);

impl<S: 'static> Clone for Clipboard<S> {
    fn clone(&self) -> Self {
        Clipboard(self.0.clone())
    }
}

impl<S: 'static> Default for Clipboard<S> {
    fn default() -> Self {
        Clipboard::new()
    }
}

fn run<S: 'static>(id: u64, job: Job, s: &mut S, tx: &mut Tx) -> bool {
    let Some(core) = core::<S>(id) else {
        return false;
    };
    match job {
        Job::Pump => {
            core.pump_pending.store(false, Ordering::SeqCst);
            hub::pump();
            core.drain(s, tx)
        }
        Job::Read { id, result } => core.deliver(id, result, s, tx),
    }
}

impl<S: 'static> Core<S> {
    fn drain(&self, s: &mut S, tx: &mut Tx) -> bool {
        let f = self.on_change.borrow().clone();
        let mut any = false;
        loop {
            let Some(change) = self.queue.borrow_mut().pop_front() else {
                break;
            };
            if let Some(f) = &f {
                f(s, &change, tx);
                any = true;
            }
        }
        any
    }

    fn deliver(&self, id: u64, result: Result<Out, ReadError>, s: &mut S, tx: &mut Tx) -> bool {
        let Some(pending) = self.reads.borrow_mut().remove(&id) else {
            return false;
        };
        match (pending, result) {
            (Pending::Data(f), Ok(Out::Data(d))) => f(s, Ok(d), tx),
            (Pending::Data(f), Err(e)) => f(s, Err(e), tx),
            (Pending::Files(f), Ok(Out::Files(files))) => f(s, Ok(files), tx),
            (Pending::Files(f), Err(e)) => f(s, Err(e), tx),
            (Pending::Data(f), Ok(Out::Files(_))) => f(s, Err(ReadError::NothingOffered), tx),
            (Pending::Files(f), Ok(Out::Data(_))) => f(s, Err(ReadError::NothingOffered), tx),
        }
        true
    }

    /// A new read: its callback kept here, and how its answer gets back.
    fn pending(&self, p: Pending<S>) -> Result<(u64, Poster), Error> {
        let poster = self.poster.borrow().clone().ok_or(Error::NotAttached)?;
        let id = self.next_read.get();
        self.next_read.set(id + 1);
        self.reads.borrow_mut().insert(id, p);
        Ok((id, poster))
    }
}

impl<S: 'static> Clipboard<S> {
    pub fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let core = Rc::new(Core {
            id: NEXT.fetch_add(1, Ordering::Relaxed),
            window_key: RefCell::new(None),
            poster: RefCell::new(None),
            pump_pending: Arc::new(AtomicBool::new(false)),
            on_change: RefCell::new(None),
            queue: RefCell::new(VecDeque::new()),
            reads: RefCell::new(HashMap::new()),
            next_read: Cell::new(0),
            #[cfg(any(test, feature = "test-support"))]
            test: Cell::new(TestRoute::default()),
        });
        let any: Rc<dyn Any> = core.clone();
        CORES.with(|c| {
            let mut c = c.borrow_mut();
            c.retain(|_, w| w.strong_count() > 0);
            c.insert(core.id, Rc::downgrade(&any));
        });
        Clipboard(core)
    }

    pub fn on_change(self, f: impl Fn(&mut S, &Change, &mut Tx) + 'static) -> Self {
        *self.0.on_change.borrow_mut() = Some(Rc::new(f));
        self
    }

    #[cfg(any(test, feature = "test-support"))]
    #[doc(hidden)]
    pub fn test_route(self, route: TestRoute) -> Self {
        self.0.test.set(route);
        self
    }

    pub fn attach(&self, window: &WindowHandle, app: &AppHandle<S>) -> Result<Status, Error> {
        let id = self.0.id;
        let key = window.key().to_owned();
        let old_key = self.0.window_key.borrow().clone();
        if let Some(old) = old_key.as_deref()
            && old != key
        {
            self.0.window_key.borrow_mut().take();
            *self.0.poster.borrow_mut() = None;
            hub::detach(id, Some(old));
        }
        let handle = app.clone();
        let poster: Poster = Arc::new(move |job: Job| {
            handle.update_if(move |s, tx| run::<S>(id, job, s, tx));
        });
        self.0.pump_pending.store(false, Ordering::SeqCst);
        let sink: Rc<dyn Sink> = self.0.clone();
        let status = hub::attach(hub::Attach {
            window,
            id,
            sink: Rc::downgrade(&sink),
            poster: poster.clone(),
            pump_pending: self.0.pump_pending.clone(),
            #[cfg(any(test, feature = "test-support"))]
            test: self.0.test.get(),
        })?;
        *self.0.window_key.borrow_mut() = Some(key);
        *self.0.poster.borrow_mut() = Some(poster.clone());
        if !self.0.pump_pending.swap(true, Ordering::SeqCst) {
            poster(Job::Pump);
        }
        Ok(status)
    }

    /// Detaches this window handle from the clipboard hub and transfer substrate.
    ///
    /// Process-wide selection ownership is kept so other open windows keep serving copies
    /// and [`super::shutdown`] can hand off X11 selections when the last window closes.
    pub fn detach(&self) -> bool {
        let key = self.0.window_key.borrow_mut().take();
        *self.0.poster.borrow_mut() = None;
        self.0.pump_pending.store(false, Ordering::SeqCst);
        self.0.queue.borrow_mut().clear();
        self.0.reads.borrow_mut().clear();
        hub::detach(self.0.id, key.as_deref())
    }

    /// What the clipboard can do here, once attached.
    pub fn status(&self) -> Option<Status> {
        hub::status()
    }

    pub fn copy(&self, selection: Selection, content: Content) -> Result<CopyId, Error> {
        if content.reserved().is_some() {
            return Err(Error::Refused(
                "an X11 target naming a request (TARGETS, SAVE_TARGETS…) is no type to offer",
            ));
        }
        let (spec, keep) = content.into_parts();
        hub::copy(selection, spec, keep)
    }

    pub fn clear(&self, copy: CopyId) -> Result<bool, Error> {
        hub::clear(copy)
    }

    /// Where `copy` stands; None for one unknown, or long finished.
    pub fn state(&self, copy: CopyId) -> Option<CopyState> {
        hub::state(copy)
    }

    pub fn offered(&self, selection: Selection) -> Option<Offered> {
        hub::offered(selection)
    }

    pub fn read(
        &self,
        selection: Selection,
        mimes: &[&str],
        limits: Limits,
        f: impl FnOnce(&mut S, Result<Data, ReadError>, &mut Tx) + 'static,
    ) -> Result<(), Error> {
        let (id, poster) = self.0.pending(Pending::Data(Box::new(f)))?;
        let wanted = mimes.iter().map(|m| (*m).to_owned()).collect();
        hub::read(
            selection,
            wanted,
            limits,
            Box::new(move |r| {
                poster(Job::Read {
                    id,
                    result: r.map(Out::Data),
                });
            }),
        );
        Ok(())
    }

    pub fn read_files(
        &self,
        selection: Selection,
        limits: Limits,
        f: impl FnOnce(&mut S, Result<Files, ReadError>, &mut Tx) + 'static,
    ) -> Result<(), Error> {
        let (id, poster) = self.0.pending(Pending::Files(Box::new(f)))?;
        hub::read_files(
            selection,
            limits,
            Box::new(move |r| {
                poster(Job::Read {
                    id,
                    result: r.map(Out::Files),
                });
            }),
        );
        Ok(())
    }
}

#[cfg(test)]
mod tests;
