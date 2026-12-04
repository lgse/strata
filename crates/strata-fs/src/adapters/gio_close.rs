// SPDX-License-Identifier: MIT

use std::{cell::RefCell, ops::Deref, time::Duration};

use gio::prelude::*;
use glib::translate::{IntoGlib, ToGlibPtr, from_glib_full};

const FIRST_RECHECK: Duration = Duration::from_millis(50);
const LAST_RECHECK: Duration = Duration::from_secs(1);

thread_local! {
    static WAITING: RefCell<Vec<Box<dyn Closable>>> = const { RefCell::new(Vec::new()) };
}

pub struct Closing<T: Closable>(Option<T>);

impl<T: Closable> Closing<T> {
    pub fn new(object: T) -> Self {
        Self(Some(object))
    }
}

impl<T: Closable> Deref for Closing<T> {
    type Target = T;

    fn deref(&self) -> &T {
        self.0.as_ref().expect("held until dropped")
    }
}

impl<T: Closable> Drop for Closing<T> {
    fn drop(&mut self) {
        if let Some(object) = self.0.take() {
            close_soon(object);
        }
    }
}

pub(crate) struct CancelOnDrop(pub(crate) gio::Cancellable);

impl Drop for CancelOnDrop {
    fn drop(&mut self) {
        self.0.cancel();
    }
}

pub async fn enumerate_children(
    folder: &gio::File,
    attributes: &'static str,
    flags: gio::FileQueryInfoFlags,
    cancellable: Option<&gio::Cancellable>,
) -> Result<Closing<gio::FileEnumerator>, glib::Error> {
    let native = folder.is_native();
    let cancellable = cancellable.cloned();
    let interrupt = cancellable.clone();
    let enumerator = gio::GioFuture::new(folder, move |folder, dropped, result| {
        let interrupt = (!native).then(|| interrupt.as_ref().unwrap_or(dropped));
        folder.enumerate_children_async(
            attributes,
            flags,
            glib::Priority::DEFAULT,
            interrupt,
            move |output| result.resolve(output.map(Closing::new)),
        );
    })
    .await?;
    if let Some(cancellable) = cancellable {
        cancellable.set_error_if_cancelled()?;
    }
    Ok(enumerator)
}

// gio 0.22 treats load_finish's optional content type as a non-null GString.
// GVfs preview icons may return a stream without a type. Request only the stream
// until the binding is corrected; decoding still happens exclusively in the sandbox.
#[expect(
    unsafe_code,
    reason = "GIO's nullable content-type output is incorrectly bound as non-null in gio 0.22"
)]
pub async fn load_icon_stream(
    icon: &gio::LoadableIcon,
) -> Result<Closing<gio::InputStream>, glib::Error> {
    type Completion = gio::GioFutureResult<Result<Closing<gio::InputStream>, glib::Error>>;

    unsafe extern "C" fn completed(
        source: *mut glib::gobject_ffi::GObject,
        result: *mut gio::ffi::GAsyncResult,
        data: glib::ffi::gpointer,
    ) {
        // SAFETY: load_async receives this box exactly once; its callback retains
        // ownership even when GioFuture is dropped, and runs on the initiating context.
        let completion = unsafe { Box::from_raw(data.cast::<Completion>()) };
        let mut error = std::ptr::null_mut();
        // SAFETY: GIO supplies the matching live source/result; the type output is optional.
        let raw_stream = unsafe {
            gio::ffi::g_loadable_icon_load_finish(
                source.cast(),
                result,
                std::ptr::null_mut(),
                &mut error,
            )
        };
        // SAFETY: load_finish transfers ownership of the stream, or returns null.
        let stream: Option<gio::InputStream> = unsafe { from_glib_full(raw_stream) };
        let result = if !error.is_null() {
            // SAFETY: the non-null GError is transferred to this caller by load_finish.
            Err(unsafe { from_glib_full(error) })
        } else {
            stream.ok_or_else(|| {
                glib::Error::new(
                    gio::IOErrorEnum::Failed,
                    "Camera returned no thumbnail stream",
                )
            })
        };
        completion.resolve(result.map(Closing::new));
    }

    gio::GioFuture::new(icon, |icon, cancellable, completion: Completion| {
        let icon_ptr = icon.to_glib_none();
        let cancellable_ptr = cancellable.to_glib_none();
        let data = Box::into_raw(Box::new(completion)).cast();
        // SAFETY: source/cancellable are live; GIO retains them until its callback.
        // Completion is boxed for that single callback, including after cancellation.
        unsafe {
            gio::ffi::g_loadable_icon_load_async(
                icon_ptr.0,
                256,
                cancellable_ptr.0,
                Some(completed),
                data,
            );
        }
    })
    .await
}

fn close_soon(object: impl Closable) {
    if object.closed() || !crate::util::ui_thread::is_current() {
        return;
    }
    if !object.pending() {
        object.close_in_background();
        return;
    }
    let first = WAITING.with_borrow_mut(|waiting| {
        waiting.push(Box::new(object));
        waiting.len() == 1
    });
    if first {
        recheck_after(FIRST_RECHECK);
    }
}

fn recheck_after(delay: Duration) {
    glib::timeout_add_once(delay, move || {
        let (ready, waiting) = WAITING.with_borrow_mut(|waiting| {
            let (ready, pending) = std::mem::take(waiting)
                .into_iter()
                .partition::<Vec<_>, _>(|object| !object.pending());
            *waiting = pending;
            (ready, !waiting.is_empty())
        });
        for object in ready.into_iter().filter(|object| !object.closed()) {
            object.close_in_background();
        }
        if waiting {
            recheck_after((delay * 2).min(LAST_RECHECK));
        }
    });
}

pub trait Closable: 'static {
    fn closed(&self) -> bool;
    fn pending(&self) -> bool;
    fn close_in_background(&self);
}

impl Closable for gio::FileEnumerator {
    fn closed(&self) -> bool {
        self.is_closed()
    }

    fn pending(&self) -> bool {
        self.has_pending()
    }

    #[expect(
        unsafe_code,
        reason = "gio-rs binds the close to a callback that only the thread starting it may run"
    )]
    fn close_in_background(&self) {
        // SAFETY: the enumerator is alive for the call and GLib keeps its own reference until
        // the close ends; GIO annotates the cancellable, callback and user data as nullable.
        unsafe {
            gio::ffi::g_file_enumerator_close_async(
                self.to_glib_none().0,
                glib::Priority::DEFAULT.into_glib(),
                std::ptr::null_mut(),
                None,
                std::ptr::null_mut(),
            );
        }
    }
}

impl Closable for gio::InputStream {
    fn closed(&self) -> bool {
        self.is_closed()
    }

    fn pending(&self) -> bool {
        self.has_pending()
    }

    #[expect(
        unsafe_code,
        reason = "gio-rs binds the close to a callback that only the thread starting it may run"
    )]
    fn close_in_background(&self) {
        // SAFETY: the stream is alive for the call and GLib keeps its own reference until the
        // close ends; GIO annotates the cancellable, callback and user data as nullable.
        unsafe {
            gio::ffi::g_input_stream_close_async(
                self.to_glib_none().0,
                glib::Priority::DEFAULT.into_glib(),
                std::ptr::null_mut(),
                None,
                std::ptr::null_mut(),
            );
        }
    }
}

#[cfg(any(test, feature = "test-support"))]
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "only the tests use most of this probe")
)]
pub mod tests;
