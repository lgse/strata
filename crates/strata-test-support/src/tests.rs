// SPDX-License-Identifier: MIT

use std::{
    sync::{Arc, Mutex},
    thread::{self, ThreadId},
};

use gio::prelude::*;

use super::{ASYNC_MAIN_CONTEXT_DEFAULT, PrivateContext};

struct DroppedOn(Arc<Mutex<Option<ThreadId>>>);

impl Drop for DroppedOn {
    fn drop(&mut self) {
        *self.0.lock().expect("drop record") = Some(thread::current().id());
    }
}

fn spawn_pending<T: 'static>(ctx: &glib::MainContext, hold: T) {
    drop(ctx.spawn_local(async move {
        let _hold = hold;
        std::future::pending::<()>().await;
    }));
}

#[test]
fn panicking_test_settles_pending_work_on_its_own_thread() {
    type Start = fn(DroppedOn);
    let pending: [(&str, Start); 2] = [
        ("spawned task", |m| {
            spawn_pending(&glib::MainContext::default(), m)
        }),
        ("GIO call", |m| {
            gio::File::for_path("/").query_info_async(
                gio::FILE_ATTRIBUTE_STANDARD_TYPE,
                gio::FileQueryInfoFlags::NONE,
                glib::Priority::DEFAULT,
                gio::Cancellable::NONE,
                move |_| drop(m),
            );
        }),
    ];
    for (row, start) in pending {
        let dropped = Arc::new(Mutex::new(None));
        let marker = DroppedOn(dropped.clone());
        let failing = thread::spawn(move || {
            let _serial = ASYNC_MAIN_CONTEXT_DEFAULT.lock();
            start(marker);
            panic!("the failing test");
        });
        let tid = failing.thread().id();
        assert!(failing.join().is_err(), "{row}");
        assert_eq!(*dropped.lock().expect("drop record"), Some(tid), "{row}");
    }
}

struct SpawnsOnDrop(glib::MainContext, Option<DroppedOn>);

impl Drop for SpawnsOnDrop {
    fn drop(&mut self) {
        let marker = self.1.take();
        self.0
            .with_thread_default(|| spawn_pending(&self.0, marker))
            .expect("context");
    }
}

#[test]
#[expect(
    unsafe_code,
    reason = "gio-rs only makes a sendable GTask through an unsafe constructor"
)]
fn releasing_private_context_drops_leftover_and_reattached_tasks_on_own_thread() {
    // Task attached during drop of a leftover task still drops on owning thread.
    let dropped = Arc::new(Mutex::new(None));
    let ctx = PrivateContext::new();
    let spawns = SpawnsOnDrop((*ctx).clone(), Some(DroppedOn(dropped.clone())));
    ctx.with_thread_default(|| spawn_pending(&ctx, spawns))
        .expect("ctx");
    let held = (*ctx).clone();
    drop(ctx);
    assert_eq!(
        *dropped.lock().expect("drop record"),
        Some(thread::current().id())
    );
    drop(held);

    // Leftover local task drops on owning thread even when another thread drops the final GTask ref.
    let dropped = Arc::new(Mutex::new(None));
    let marker = DroppedOn(dropped.clone());
    let ctx = PrivateContext::new();
    let task = ctx
        .with_thread_default(|| {
            spawn_pending(&ctx, marker);
            // SAFETY: the task returns once and is never treated as a `LocalTask`.
            let task = unsafe {
                gio::Task::<bool>::new(gio::Cancellable::NONE, gio::Cancellable::NONE, |_, _| {})
            };
            // SAFETY: this is the task's only result.
            unsafe { task.clone().return_result(Ok(true)) };
            while ctx.iteration(false) {}
            task
        })
        .expect("ctx");
    drop(ctx);
    assert_eq!(
        *dropped.lock().expect("drop record"),
        Some(thread::current().id())
    );
    thread::spawn(move || drop(task))
        .join()
        .expect("other thread releases context");
}
