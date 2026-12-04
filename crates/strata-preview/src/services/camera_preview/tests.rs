// SPDX-License-Identifier: MIT

use std::{
    future::Future,
    task::{Context, Poll, Waker},
};

use super::*;

#[test]
fn preview_waves_gate_same_device_unify_bracketed_usb_hosts_and_timeout_or_cancel_cleanly() {
    let _lock = strata_test_support::ASYNC_MAIN_CONTEXT_DEFAULT
        .lock()
        .expect("lock");
    let ctx = glib::MainContext::default();
    let _owner = ctx.acquire().expect("owner");
    let mut cx = Context::from_waker(Waker::noop());

    let (first, second) = (
        begin("gphoto2://phone/DCIM/1.JPG"),
        begin("gphoto2://phone/DCIM/2.JPG"),
    );
    let other = begin("gphoto2://other/DCIM/1.JPG");
    let root = root_uri("gphoto2://phone/");
    let mut pause = Box::pin(wait_for_wave(&root, Duration::from_secs(1)));
    assert!(pause.as_mut().poll(&mut cx).is_pending());
    let later = begin("gphoto2://phone/DCIM/later.JPG");
    drop(first);
    assert!(pause.as_mut().poll(&mut cx).is_pending());
    drop(second);
    assert!(matches!(pause.as_mut().poll(&mut cx), Poll::Ready(())));
    drop((later, other));
    assert!(ACTIVE.with(|a| a.borrow().is_empty()));

    let stalled = begin("gphoto2://phone/DCIM/p.JPG");
    ctx.block_on(wait_for_wave(&root, Duration::from_millis(1)));
    let mut cancelled = Box::pin(wait_for_wave(&root, Duration::from_secs(1)));
    assert!(cancelled.as_mut().poll(&mut cx).is_pending());
    drop((cancelled, stalled));
    assert!(ACTIVE.with(|a| a.borrow().is_empty()));
    ctx.block_on(wait_for_wave(&root, Duration::from_secs(1)));

    let loc = Location::uri("gphoto2://phone/");
    let mut batch = Box::pin(yield_after_batch(&loc));
    assert!(batch.as_mut().poll(&mut cx).is_pending());
    let bound = begin("gphoto2://phone/DCIM/p.JPG");
    ctx.block_on(glib::timeout_future(BIND_GRACE + Duration::from_millis(10)));
    assert!(batch.as_mut().poll(&mut cx).is_pending());
    drop(bound);
    assert!(batch.as_mut().poll(&mut cx).is_ready());

    let raw = begin("gphoto2://[usb:001,004]/DCIM/1.JPG");
    let enc = begin("gphoto2://%5Busb:001,004%5D/DCIM/2.JPG");
    let sib = begin("gphoto2://[usb:001,005]/DCIM/1.JPG");
    let usb = root_uri("gphoto2://[usb:001,004]/");
    assert!(usb == "gphoto2://[usb:001,004]/" && root_uri("gphoto2://%5Busb:001,004%5D/") == usb);
    assert_ne!(root_uri("gphoto2://[usb:001,005]/"), usb);
    let mut up = Box::pin(wait_for_wave(&usb, Duration::from_secs(1)));
    assert!(up.as_mut().poll(&mut cx).is_pending());
    drop(raw);
    assert!(up.as_mut().poll(&mut cx).is_pending());
    drop(enc);
    assert!(matches!(up.as_mut().poll(&mut cx), Poll::Ready(())));
    drop(sib);
    assert!(ACTIVE.with(|a| a.borrow().is_empty()));
}
