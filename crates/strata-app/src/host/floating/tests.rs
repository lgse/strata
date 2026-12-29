// SPDX-License-Identifier: MIT

use std::{
    cell::{Cell, RefCell},
    ffi::OsStr,
    fs,
    future::Future,
    io::{Read as _, Write as _},
    os::unix::net::UnixListener,
    path::{Path, PathBuf},
    pin::Pin,
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    task::{Context, Poll, Waker},
    thread,
    time::{Duration, Instant},
};

use rune::{Display, WindowPlacement};
use strata_core::model::Location;

use super::{
    BrowserHost, PREPARING, PendingOpen, build_chooser_window, close_with_browser,
    resolved_chooser_size, schedule_open_into, schedule_open_with,
};
use crate::{
    chooser::{
        floating::FloatingRequest, geometry::SizeHints, source::ChooserFileSource,
        state::DestinationHost,
    },
    host::queues,
    portal::{CHOOSER_APPLICATION_ID, ChooserKind, ChooserRequest, PortalError, SelectedResult},
    startup::{self, UiThread},
    test_support::{PATIENCE, fixture, in_own_process},
};

type Completions = Rc<RefCell<Vec<Result<SelectedResult, PortalError>>>>;

fn display(size: (u32, u32), scale: f64, primary: bool) -> Display {
    Display {
        id: None,
        name: None,
        position: (0, 0),
        size,
        scale,
        primary,
    }
}

#[derive(Clone, Default)]
struct Gate(Rc<RefCell<(bool, Option<Waker>)>>);
impl Gate {
    fn open(&self) {
        let mut s = self.0.borrow_mut();
        s.0 = true;
        if let Some(w) = s.1.take() {
            w.wake();
        }
    }
    fn wait(&self) -> impl Future<Output = ()> + 'static {
        struct F(Rc<RefCell<(bool, Option<Waker>)>>);
        impl Future for F {
            type Output = ();
            fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<()> {
                let mut s = self.0.borrow_mut();
                if s.0 {
                    Poll::Ready(())
                } else {
                    s.1 = Some(cx.waker().clone());
                    Poll::Pending
                }
            }
        }
        F(Rc::clone(&self.0))
    }
}

fn pump_glib_until(timeout: Duration, mut done: impl FnMut() -> bool) -> bool {
    let (ctx, deadline) = (glib::MainContext::default(), Instant::now() + timeout);
    loop {
        while ctx.iteration(false) {
            if done() {
                return true;
            }
        }
        if done() {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        thread::sleep(Duration::from_millis(5));
    }
}

fn pending_open(
    ui: UiThread,
    browser_id: u64,
    token: &str,
    dir: &Path,
) -> (PendingOpen, Completions) {
    let completions: Completions = Rc::new(RefCell::new(Vec::new()));
    let rec = Rc::clone(&completions);
    let handle = rune::App::new(rune::AppSpec::new(
        "Browser",
        (1200.0, 760.0),
        || unreachable!(),
        |_, _| rune::col(),
    ))
    .handle();
    let request = FloatingRequest {
        request: ChooserRequest {
            token: token.to_owned(),
            title: "Move to".into(),
            accept_label: "Move here".into(),
            modal: true,
            parent: None,
            parent_size_hint: Some((1200, 760)),
            initial_directory: dir.to_path_buf(),
            kind: ChooserKind::Open {
                directory: true,
                multiple: false,
            },
            filters: Vec::new(),
            current_filter: None,
            choices: Vec::new(),
        },
        initial: Location::local(dir),
        source: ChooserFileSource::new(None),
        destination: DestinationHost {
            allow_create: true,
            confined: false,
            validate: Rc::new(|folder| {
                let folder = folder.clone();
                Box::pin(async move { Ok(folder) })
            }),
        },
        completion: Box::new(move |r| rec.borrow_mut().push(r)),
    };
    (
        PendingOpen {
            ui,
            browser: BrowserHost {
                id: browser_id,
                handle,
                size: (920.0, 580.0),
            },
            settings: startup::load_settings(),
            request,
        },
        completions,
    )
}

#[test]
fn floating_host_sizes_chooser_from_parent_placement_display_and_fallback() {
    let small = WindowPlacement {
        scale: 1.0,
        work_area: Some(((0, 0), (800, 600))),
        display: Some(((0, 0), (800, 600))),
        ..WindowPlacement::default()
    };
    let wayland = display((800, 600), 1.0, false);
    for (placement, handle_disp, displays, hint, expected) in [
        (
            Some(&small),
            None,
            vec![display((2560, 1440), 1.0, true)],
            Some((1600, 1000)),
            (640.0, 468.0),
        ),
        (
            None,
            Some(&wayland),
            vec![
                display((800, 600), 1.0, false),
                display((2560, 1440), 1.0, false),
            ],
            Some((1600, 1000)),
            (640.0, 468.0),
        ),
        (
            None,
            None,
            vec![display((3840, 2160), 1.5, false)],
            None,
            (1000.0, 680.0),
        ),
        (
            None,
            None,
            vec![
                display((1920, 1080), 1.0, false),
                display((2560, 1440), 1.0, false),
            ],
            None,
            (920.0, 580.0),
        ),
    ] {
        assert_eq!(
            resolved_chooser_size(
                placement,
                handle_disp,
                || displays.clone(),
                SizeHints {
                    saved: None,
                    parent: hint,
                }
            ),
            expected
        );
    }
}

#[test]
fn floating_chooser_hyprland_placement_cancellation_liveness_and_superseding() {
    const SIG: &str = "strata_floating_test";
    let runtime = tempfile::tempdir().unwrap();
    in_own_process(
        "host::floating::tests::floating_chooser_hyprland_placement_cancellation_liveness_and_superseding",
        &[
            ("XDG_RUNTIME_DIR", runtime.path().as_os_str()),
            ("HYPRLAND_INSTANCE_SIGNATURE", OsStr::new(SIG)),
        ],
        || {
            let (ui, folder, ctx) = (
                UiThread::claim().unwrap(),
                fixture(),
                glib::MainContext::default(),
            );

            // 1. Hyprland placement IPC completes before window opens.
            let sock = crate::hyprland::socket_path(
                &PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR").unwrap()),
                SIG,
            )
            .unwrap();
            fs::create_dir_all(sock.parent().unwrap()).unwrap();
            let listener = UnixListener::bind(&sock).unwrap();
            let flag = Arc::new(AtomicBool::new(false));
            let sflag = Arc::clone(&flag);
            let server = thread::spawn(move || {
                let (mut s, _) = listener.accept().unwrap();
                let _ = s.set_read_timeout(Some(Duration::from_secs(2)));
                let mut buf = [0u8; 4096];
                let n = s.read(&mut buf).unwrap();
                let during = sflag.load(Ordering::SeqCst);
                s.write_all(b"ok").unwrap();
                (String::from_utf8_lossy(&buf[..n]).into_owned(), during)
            });
            let (pending, comp) = pending_open(ui, 42, "floating-1", folder.path());
            let presented = Rc::new(RefCell::new(None::<(u64, String, (f32, f32))>));
            let sink = Rc::clone(&presented);
            schedule_open_into(
                pending,
                |id| id == 42,
                move |p| {
                    flag.store(true, Ordering::SeqCst);
                    let sz = p.browser.size;
                    let (bid, cid, spec) = build_chooser_window(p);
                    queues::forget(cid);
                    *sink.borrow_mut() = Some((bid, spec.key, sz));
                },
            );
            assert!(pump_glib_until(PATIENCE, || presented.borrow().is_some()));
            let (cmd, during) = server.join().unwrap();
            let class = format!("^{}$", CHOOSER_APPLICATION_ID.replace('.', "[.]"));
            assert!(
                !during && cmd.contains("strata-file-chooser-center") && cmd.contains(&class),
                "{cmd}"
            );
            assert!(
                *presented.borrow() == Some((42, "floating-1".into(), (920.0, 580.0)))
                    && comp.borrow().is_empty()
            );

            // 2. Closing browser cancels only its preparation; liveness failure & superseding cancel.
            let opened = Rc::new(RefCell::new(Vec::<(u64, String)>::new()));
            let enqueue = |p, g: &Gate| {
                let sink = Rc::clone(&opened);
                schedule_open_with(
                    p,
                    g.wait(),
                    |_| true,
                    move |p| {
                        sink.borrow_mut()
                            .push((p.browser.id, p.request.request.token))
                    },
                );
            };
            let (ga, gb) = (Gate::default(), Gate::default());
            let ((pa, ca), (pb, cb)) = (
                pending_open(ui, 10, "a", folder.path()),
                pending_open(ui, 20, "b", folder.path()),
            );
            enqueue(pa, &ga);
            enqueue(pb, &gb);
            while ctx.iteration(false) {}
            close_with_browser(10);
            assert!(
                matches!(ca.borrow().as_slice(), [Err(PortalError::Cancelled(_))])
                    && cb.borrow().is_empty()
            );
            ga.open();
            gb.open();
            assert!(pump_glib_until(PATIENCE, || !opened.borrow().is_empty()));
            while ctx.iteration(false) {}
            assert_eq!(
                (opened.borrow().as_slice(), ca.borrow().len()),
                (&[(20, "b".into())][..], 1)
            );

            let gc = Gate::default();
            let (pc, cc) = pending_open(ui, 30, "c", folder.path());
            let opened_c = Rc::new(Cell::new(false));
            let sc = Rc::clone(&opened_c);
            schedule_open_with(pc, gc.wait(), |_| false, move |_| sc.set(true));
            gc.open();
            assert!(pump_glib_until(PATIENCE, || !cc.borrow().is_empty()));
            assert!(
                !opened_c.get()
                    && matches!(cc.borrow().as_slice(), [Err(PortalError::Cancelled(_))])
            );

            let (g1, g2) = (Gate::default(), Gate::default());
            let ((p1, c1), (p2, c2)) = (
                pending_open(ui, 7, "1", folder.path()),
                pending_open(ui, 7, "2", folder.path()),
            );
            opened.borrow_mut().clear();
            enqueue(p1, &g1);
            enqueue(p2, &g2);
            assert!(
                matches!(c1.borrow().as_slice(), [Err(PortalError::Cancelled(_))])
                    && c2.borrow().is_empty()
            );
            g1.open();
            g2.open();
            assert!(pump_glib_until(PATIENCE, || !opened.borrow().is_empty()));
            while ctx.iteration(false) {}
            assert_eq!(
                (
                    opened.borrow().as_slice(),
                    c1.borrow().len(),
                    c2.borrow().is_empty()
                ),
                (&[(7, "2".into())][..], 1, true)
            );
            assert!(PREPARING.with(|p| p.borrow().is_empty()));
        },
    );
}
