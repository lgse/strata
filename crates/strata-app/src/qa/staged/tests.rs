// SPDX-License-Identifier: MIT

use std::{
    future::Future,
    pin::pin,
    task::{Context, Poll, Waker},
};

use super::{Host as _, InputLog, Staged};
use crate::test_support::hosted;

#[test]
fn resize_preserves_non_unit_window_scale() {
    hosted(
        "qa::staged::tests",
        "resize_preserves_non_unit_window_scale",
        |mut host| {
            host.runtime().set_viewport((1200.0, 800.0), 2.0);
            host.turn();
            let staged = Staged::new(host, InputLog::from_environment().unwrap());
            let mut fut = pin!(staged.resize(960.0, 640.0));
            match fut.as_mut().poll(&mut Context::from_waker(Waker::noop())) {
                Poll::Ready(Ok(())) => {}
                other => panic!("unexpected resize poll: {other:?}"),
            }
            let mut stage = staged.stage.borrow_mut();
            let rt = stage.host().runtime();
            assert_eq!(
                (rt.window_viewport(), rt.window_scale(), rt.env.scale),
                ((960.0, 640.0), 2.0, 2.0)
            );
        },
    );
}
