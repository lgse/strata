// SPDX-License-Identifier: MIT

use std::{
    future::Future,
    pin::pin,
    task::{Context, Poll, Waker},
};

use super::{Host as _, InputLog, Staged};
use crate::test_support::hosted;

const MODULE: &str = "qa::staged::tests";

fn now<T>(future: impl Future<Output = T>) -> T {
    let mut future = pin!(future);
    match future
        .as_mut()
        .poll(&mut Context::from_waker(Waker::noop()))
    {
        Poll::Ready(output) => output,
        Poll::Pending => panic!("Staged::resize should resolve synchronously"),
    }
}

#[test]
fn resize_preserves_non_unit_window_scale() {
    hosted(
        MODULE,
        "resize_preserves_non_unit_window_scale",
        |mut host| {
            host.runtime().set_viewport((1200.0, 800.0), 2.0);
            host.turn();
            let staged = Staged::new(host, InputLog::from_environment().expect("input log"));

            now(staged.resize(960.0, 640.0)).expect("resize succeeds");

            let mut stage = staged.stage.borrow_mut();
            let runtime = stage.host().runtime();
            assert_eq!(runtime.window_viewport(), (960.0, 640.0));
            assert_eq!(runtime.window_scale(), 2.0);
            assert_eq!(runtime.env.scale, 2.0);
        },
    );
}
