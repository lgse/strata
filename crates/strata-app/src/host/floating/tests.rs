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

use super::{
    BrowserHost, PREPARING, PendingOpen, build_chooser_window, close_with_browser,
    resolved_chooser_size, schedule_open_into, schedule_open_with,
};
use crate::{
    App,
    chooser::{floating::FloatingRequest, source::ChooserFileSource, state::DestinationHost},
    host::queues,
    portal::{
        CHOOSER_APPLICATION_ID, ChooserKind, ChooserRequest, PortalError, SelectedResult,
        window_geometry,
    },
    startup::{self, UiThread},
    test_support::{PATIENCE, fixture, in_own_process},
};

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

#[derive(Default)]
struct GateState {
    ready: bool,
    waker: Option<Waker>,
}

#[derive(Clone, Default)]
struct Gate(Rc<RefCell<GateState>>);

impl Gate {
    fn open(&self) {
        let mut state = self.0.borrow_mut();
        state.ready = true;
        if let Some(waker) = state.waker.take() {
            waker.wake();
        }
    }

    fn wait(&self) -> GateFuture {
        GateFuture(Rc::clone(&self.0))
    }
}

struct GateFuture(Rc<RefCell<GateState>>);

impl Future for GateFuture {
    type Output = ();

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<()> {
        let mut state = self.0.borrow_mut();
        if state.ready {
            Poll::Ready(())
        } else {
            state.waker = Some(cx.waker().clone());
            Poll::Pending
        }
    }
}

fn pump_glib_until(timeout: Duration, mut done: impl FnMut() -> bool) -> bool {
    let context = glib::MainContext::default();
    let deadline = Instant::now() + timeout;
    loop {
        while context.iteration(false) {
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

fn test_browser_handle() -> rune::AppHandle<App> {
    rune::App::new(rune::AppSpec::new(
        "Browser",
        (1200.0, 760.0),
        || unreachable!(),
        |_, _| rune::col(),
    ))
    .handle()
}

type CompletionResults = Rc<RefCell<Vec<Result<SelectedResult, PortalError>>>>;

fn pending_open(
    ui: UiThread,
    browser_id: u64,
    token: &str,
    dir: &Path,
) -> (PendingOpen, CompletionResults) {
    let completions: CompletionResults = Rc::new(RefCell::new(Vec::new()));
    let recorded = Rc::clone(&completions);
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
        source: ChooserFileSource::new(None),
        destination: DestinationHost {
            allow_create: true,
            confined: false,
            validate: Rc::new(|path| {
                let path = path.to_path_buf();
                Box::pin(async move { Ok(path) })
            }),
        },
        completion: Box::new(move |result| recorded.borrow_mut().push(result)),
    };
    let pending = PendingOpen {
        ui,
        browser: BrowserHost {
            id: browser_id,
            handle: test_browser_handle(),
            size: (920.0, 580.0),
        },
        settings: startup::load_settings(),
        request,
    };
    (pending, completions)
}

#[test]
fn floating_host_sizes_chooser_from_parent_placement_display_and_fallback() {
    let small_placement = WindowPlacement {
        scale: 1.0,
        work_area: Some(((0, 0), (800, 600))),
        display: Some(((0, 0), (800, 600))),
        ..WindowPlacement::default()
    };
    assert_eq!(
        resolved_chooser_size(
            Some(&small_placement),
            None,
            || vec![display((2560, 1440), 1.0, true)],
            Some((1600, 1000)),
        ),
        (640.0, 468.0),
        "floating chooser caps oversized parent against the parent window's X11 monitor work area"
    );

    let wayland_parent_display = display((800, 600), 1.0, false);
    assert_eq!(
        resolved_chooser_size(
            None,
            Some(&wayland_parent_display),
            || vec![
                display((800, 600), 1.0, false),
                display((2560, 1440), 1.0, false),
            ],
            Some((1600, 1000)),
        ),
        (640.0, 468.0),
        "multi-monitor Wayland floating chooser uses WindowHandle::display() to bound against the parent monitor"
    );

    assert_eq!(
        resolved_chooser_size(None, None, || vec![display((3840, 2160), 1.5, false)], None),
        (1000.0, 680.0),
        "single-monitor Wayland floating chooser expands on 2560x1440 logical display"
    );

    assert_eq!(
        resolved_chooser_size(
            None,
            None,
            || vec![
                display((1920, 1080), 1.0, false),
                display((2560, 1440), 1.0, false),
            ],
            None,
        ),
        (920.0, 580.0),
        "multi-monitor Wayland without placement, handle display, or parent hint falls back cleanly to 920x580"
    );
}

#[test]
fn floating_chooser_prepares_hyprland_placement_before_opening_window() {
    const SIGNATURE: &str = "strata_floating_test";
    let runtime = tempfile::tempdir().expect("runtime tempdir");
    in_own_process(
        "host::floating::tests::floating_chooser_prepares_hyprland_placement_before_opening_window",
        &[
            ("XDG_RUNTIME_DIR", runtime.path().as_os_str()),
            ("HYPRLAND_INSTANCE_SIGNATURE", OsStr::new(SIGNATURE)),
        ],
        || {
            let ui = UiThread::claim().expect("UI thread");
            let folder = fixture();
            let runtime_dir = PathBuf::from(
                std::env::var_os("XDG_RUNTIME_DIR").expect("XDG_RUNTIME_DIR in child"),
            );
            let socket_path = window_geometry::socket_path(&runtime_dir, SIGNATURE)
                .expect("valid Hyprland socket path");
            fs::create_dir_all(socket_path.parent().expect("socket dir"))
                .expect("create hypr socket dir");
            let listener = UnixListener::bind(&socket_path).expect("bind mock Hyprland socket");
            let presented_flag = Arc::new(AtomicBool::new(false));
            let server_flag = Arc::clone(&presented_flag);
            let server = thread::spawn(move || {
                let (mut stream, _) = listener.accept().expect("accept Hyprland client");
                let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
                let mut buf = [0u8; 4096];
                let n = stream.read(&mut buf).expect("read Hyprland command");
                let command = String::from_utf8_lossy(&buf[..n]).into_owned();
                let presented_during_ipc = server_flag.load(Ordering::SeqCst);
                stream.write_all(b"ok").expect("write ok reply");
                (command, presented_during_ipc)
            });

            let (pending, completions) = pending_open(ui, 42, "floating-1", folder.path());
            let presented = Rc::new(RefCell::new(None::<(u64, String, (f32, f32))>));
            let presented_sink = Rc::clone(&presented);
            let present_flag = Arc::clone(&presented_flag);
            schedule_open_into(
                pending,
                |id| id == 42,
                move |pending| {
                    present_flag.store(true, Ordering::SeqCst);
                    let size = pending.browser.size;
                    let (browser_id, chooser_id, spec) = build_chooser_window(pending);
                    queues::forget(chooser_id);
                    *presented_sink.borrow_mut() = Some((browser_id, spec.key, size));
                },
            );

            assert!(
                pump_glib_until(PATIENCE, || presented.borrow().is_some()),
                "floating chooser must open once placement preparation completes"
            );
            let (command, presented_during_ipc) =
                server.join().expect("mock Hyprland server exits cleanly");

            assert!(
                !presented_during_ipc,
                "floating chooser window must not open before Hyprland placement preparation replies"
            );
            let expected_class = format!("^{}$", CHOOSER_APPLICATION_ID.replace('.', "[.]"));
            assert!(
                command.contains("strata-file-chooser-center") && command.contains(&expected_class),
                "placement rule must target CHOOSER_APPLICATION_ID ({expected_class}), got: {command}"
            );
            assert_eq!(
                *presented.borrow(),
                Some((42, "floating-1".to_owned(), (920.0, 580.0)))
            );
            assert!(
                completions.borrow().is_empty(),
                "successfully presented floating chooser must not cancel its completion"
            );
            assert!(
                PREPARING.with(|preparing| preparing.borrow().is_empty()),
                "completed preparation must be cleared from PREPARING"
            );
        },
    );
}

#[test]
fn closing_browser_while_preparing_cancels_floating_chooser_without_opening() {
    in_own_process(
        "host::floating::tests::closing_browser_while_preparing_cancels_floating_chooser_without_opening",
        &[],
        || {
            let ui = UiThread::claim().expect("UI thread");
            let folder = fixture();

            let gate_a = Gate::default();
            let gate_b = Gate::default();
            let (pending_a, completions_a) = pending_open(ui, 10, "floating-a", folder.path());
            let (pending_b, completions_b) = pending_open(ui, 20, "floating-b", folder.path());

            let opened = Rc::new(RefCell::new(Vec::<(u64, String)>::new()));
            let opened_a = Rc::clone(&opened);
            let opened_b = Rc::clone(&opened);

            schedule_open_with(
                pending_a,
                gate_a.wait(),
                |_| true,
                move |pending| {
                    opened_a
                        .borrow_mut()
                        .push((pending.browser.id, pending.request.request.token));
                },
            );
            schedule_open_with(
                pending_b,
                gate_b.wait(),
                |_| true,
                move |pending| {
                    opened_b
                        .borrow_mut()
                        .push((pending.browser.id, pending.request.request.token));
                },
            );

            // Pump once so both local futures are actively awaiting their gates.
            let context = glib::MainContext::default();
            while context.iteration(false) {}
            assert!(opened.borrow().is_empty());

            // Browser 10 closes while placement preparation is still in flight.
            close_with_browser(10);
            assert_eq!(
                completions_a.borrow().len(),
                1,
                "closing a browser while preparing must immediately cancel its chooser request"
            );
            assert!(matches!(
                completions_a.borrow().first(),
                Some(Err(PortalError::Cancelled(_)))
            ));
            assert!(
                completions_b.borrow().is_empty(),
                "closing browser 10 must not cancel sibling browser 20's preparation"
            );

            gate_a.open();
            gate_b.open();
            assert!(
                pump_glib_until(PATIENCE, || !opened.borrow().is_empty()),
                "sibling browser 20's chooser must still open after its preparation finishes"
            );
            while context.iteration(false) {}

            assert_eq!(
                *opened.borrow(),
                vec![(20, "floating-b".to_owned())],
                "closed browser 10 must never open a floating chooser after preparation resolves"
            );
            assert_eq!(
                completions_a.borrow().len(),
                1,
                "cancelled preparation must invoke completion only once"
            );

            // Also verify the post-await browser liveness check when the browser vanishes
            // before finish_preparing runs.
            let gate_c = Gate::default();
            let (pending_c, completions_c) = pending_open(ui, 30, "floating-c", folder.path());
            let opened_c = Rc::new(Cell::new(false));
            let opened_c_sink = Rc::clone(&opened_c);
            schedule_open_with(
                pending_c,
                gate_c.wait(),
                |_| false,
                move |_| opened_c_sink.set(true),
            );
            gate_c.open();
            assert!(
                pump_glib_until(PATIENCE, || !completions_c.borrow().is_empty()),
                "gone browser must cancel the chooser when preparation finishes"
            );
            assert!(!opened_c.get());
            assert!(matches!(
                completions_c.borrow().first(),
                Some(Err(PortalError::Cancelled(_)))
            ));
            assert!(PREPARING.with(|preparing| preparing.borrow().is_empty()));
        },
    );
}

#[test]
fn superseding_floating_request_for_same_browser_cancels_earlier_preparation() {
    in_own_process(
        "host::floating::tests::superseding_floating_request_for_same_browser_cancels_earlier_preparation",
        &[],
        || {
            let ui = UiThread::claim().expect("UI thread");
            let folder = fixture();

            let gate_first = Gate::default();
            let gate_second = Gate::default();
            let (first, completions_first) = pending_open(ui, 7, "floating-1", folder.path());
            let (second, completions_second) = pending_open(ui, 7, "floating-2", folder.path());

            let opened = Rc::new(RefCell::new(Vec::<String>::new()));
            let opened_first = Rc::clone(&opened);
            let opened_second = Rc::clone(&opened);

            schedule_open_with(
                first,
                gate_first.wait(),
                |_| true,
                move |pending| {
                    opened_first
                        .borrow_mut()
                        .push(pending.request.request.token);
                },
            );
            schedule_open_with(
                second,
                gate_second.wait(),
                |_| true,
                move |pending| {
                    opened_second
                        .borrow_mut()
                        .push(pending.request.request.token);
                },
            );

            assert!(matches!(
                completions_first.borrow().as_slice(),
                [Err(PortalError::Cancelled(_))]
            ));
            assert!(completions_second.borrow().is_empty());

            gate_first.open();
            gate_second.open();
            assert!(
                pump_glib_until(PATIENCE, || !opened.borrow().is_empty()),
                "the replacement floating chooser must open once prepared"
            );
            let context = glib::MainContext::default();
            while context.iteration(false) {}

            assert_eq!(*opened.borrow(), vec!["floating-2".to_owned()]);
            assert_eq!(completions_first.borrow().len(), 1);
            assert!(completions_second.borrow().is_empty());
            assert!(PREPARING.with(|preparing| preparing.borrow().is_empty()));
        },
    );
}
