// SPDX-License-Identifier: MIT

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::time::Duration;

use super::GlibLoop;

const PATIENCE: Duration = Duration::from_secs(10);
const BUDGET: Duration = Duration::from_millis(8);
const QUIET: Duration = Duration::from_millis(200);

struct Owned {
    glib: GlibLoop,
    context: glib::MainContext,
    notified: Receiver<()>,
    ran: Arc<AtomicU32>,
}

impl Owned {
    fn ran(&self) -> u32 {
        self.ran.load(Ordering::SeqCst)
    }
    fn counting(&self, times: u32) -> impl FnMut() -> glib::ControlFlow + Send + 'static {
        let ran = self.ran.clone();
        move || {
            if ran.fetch_add(1, Ordering::SeqCst) + 1 < times {
                glib::ControlFlow::Continue
            } else {
                glib::ControlFlow::Break
            }
        }
    }
    fn wait(&self) {
        self.notified.recv_timeout(PATIENCE).unwrap();
    }
}

fn owned(run: impl FnOnce(&Owned)) {
    let context = glib::MainContext::new();
    let _owner = context.acquire().unwrap();
    let (tx, notified) = mpsc::channel();
    let glib = GlibLoop::start(context.clone(), move || {
        let _ = tx.send(());
    })
    .unwrap();
    run(&Owned {
        glib,
        context: context.clone(),
        notified,
        ran: Arc::default(),
    });
}

#[test]
fn notifications_budget_and_pump_until_lifecycle() {
    assert!(GlibLoop::start(glib::MainContext::new(), || {}).is_err());

    owned(|o| {
        assert!(!o.glib.pump(BUDGET));
        assert_eq!(
            o.notified.recv_timeout(QUIET),
            Err(RecvTimeoutError::Timeout)
        );

        let (ctx, mut run) = (o.context.clone(), o.counting(1));
        std::thread::spawn(move || {
            ctx.invoke(move || {
                run();
            })
        });
        o.wait();
        assert!(o.glib.pump(BUDGET) && o.ran() == 1);

        o.ran.store(0, Ordering::SeqCst);
        let delay = Duration::from_millis(30);
        glib::timeout_source_new(delay, None, glib::Priority::DEFAULT, o.counting(1))
            .attach(Some(&o.context));
        assert!(!o.glib.pump(BUDGET));
        o.wait();
        assert!(o.glib.pump(BUDGET) && o.ran() == 1);

        o.ran.store(0, Ordering::SeqCst);
        glib::idle_source_new(None, glib::Priority::DEFAULT, o.counting(1))
            .attach(Some(&o.context));
        assert_eq!(
            o.notified.recv_timeout(QUIET),
            Err(RecvTimeoutError::Timeout)
        );
        o.context.wakeup();
        o.wait();
        assert!(o.glib.pump(BUDGET) && o.ran() == 1);

        // Budget exhaustion and pump_until re-notify remaining ready sources.
        o.ran.store(0, Ordering::SeqCst);
        glib::idle_source_new(None, glib::Priority::DEFAULT, o.counting(3))
            .attach(Some(&o.context));
        for pass in 1..=3 {
            assert!(o.glib.pump(Duration::ZERO) && o.ran() == pass);
            if pass < 3 {
                o.wait();
            }
        }
        o.ran.store(0, Ordering::SeqCst);
        glib::idle_source_new(None, glib::Priority::DEFAULT, o.counting(3))
            .attach(Some(&o.context));
        assert!(o.glib.pump_until(BUDGET, || o.ran() >= 1) && o.ran() == 1);
        o.wait();
        assert!(o.glib.pump(BUDGET) && o.ran() == 3);
    });
}
