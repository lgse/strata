// SPDX-License-Identifier: MIT

use std::cell::RefCell;
use std::io::ErrorKind;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixListener;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};
use std::{fs, thread};

use gio::prelude::*;
use rune::{Cx, Env, Runtime, Tx};

use super::*;

type S1 = (GlibThread, Glib, Task<u8>, Signal<u8>, Attachment);
type S2 = (
    Inbox<u8>,
    Emitter<u8>,
    Requests<u8, u8>,
    Request<u8, u8>,
    Asker<u8, u8>,
);
const _: fn() = || {
    fn ok<T: Send>() {}
    ok::<(S1, S2)>();
};

const CHILD: &str = "STRATA_GLIB_BRIDGE_TEST_CHILD";
const DEADLINE: Duration = Duration::from_secs(5);

struct Scratch(PathBuf);
impl Scratch {
    fn new() -> Self {
        static N: AtomicUsize = AtomicUsize::new(0);
        let (pid, n) = (std::process::id(), N.fetch_add(1, Ordering::Relaxed));
        let p = std::env::temp_dir().join(format!("gb-{pid}-{n}"));
        let _ = fs::remove_dir_all(&p);
        fs::create_dir_all(&p).unwrap();
        Self(p)
    }
}
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

struct DropReport(mpsc::Sender<Option<String>>);
impl Drop for DropReport {
    fn drop(&mut self) {
        let _ = self.0.send(thread::current().name().map(String::from));
    }
}

fn runtime<S: 'static>(st: S, poll: fn(&mut S, f64, &mut Tx) -> bool) -> Runtime<S> {
    let mut rt = Runtime::new(
        st,
        |_: &S, _: &mut Cx<S>| rune::el(),
        (80.0, 60.0),
        Env::default(),
    );
    rt.poll = Some(poll);
    rt
}

fn frames_until<S>(rt: &mut Runtime<S>, wakes: &Receiver<()>, done: impl Fn(&S) -> bool) {
    let end = Instant::now() + DEADLINE;
    loop {
        rt.frame(1.0 / 60.0);
        if done(&rt.state) {
            return;
        }
        let now = Instant::now();
        assert!(now < end, "timed out");
        let _ = wakes.recv_timeout((end - now).min(Duration::from_millis(50)));
    }
}

fn bridge_threads() -> usize {
    fs::read_dir("/proc/self/task")
        .unwrap()
        .flatten()
        .filter_map(|t| fs::read_to_string(t.path().join("comm")).ok())
        .filter(|c| c.trim_end() == THREAD_NAME)
        .count()
}

thread_local! {
    static ASK: RefCell<Option<LocalTask>> = const { RefCell::new(None) };
}

fn sleeper(h: &Glib, st: &mpsc::Sender<()>, dr: &mpsc::Sender<Option<String>>) -> Task<()> {
    let (st, dr) = (st.clone(), dr.clone());
    h.spawn(move || async move {
        let _r = DropReport(dr);
        let _ = st.send(());
        glib::timeout_future(Duration::from_secs(3600)).await;
    })
}

fn run_isolated_body() {
    let scratch = Scratch::new();
    let (file, dir) = (scratch.0.join("note.txt"), scratch.0.join("watched"));
    fs::write(&file, b"hello").unwrap();
    fs::create_dir(&dir).unwrap();
    let (wtx, wakes) = mpsc::channel();
    let bridge = GlibThread::start(Arc::new(move || {
        let _ = wtx.send(());
    }))
    .unwrap();
    let handle = bridge.handle();
    let (rel_tx, released) = mpsc::channel();

    // 1. Async GIO query + directory monitor signal + Keep drop on GLib thread.
    let task = handle.spawn(move || async move {
        let f = gio::FileQueryInfoFlags::NONE;
        let i = gio::File::for_path(&file)
            .query_info_future("standard::name,standard::size", f, glib::Priority::DEFAULT)
            .await
            .unwrap();
        (
            i.name().display().to_string(),
            i.size(),
            thread::current().name().map(String::from),
        )
    });
    let changes = handle.listen({
        let dir = dir.clone();
        move |emit| {
            let f = gio::FileMonitorFlags::NONE;
            let mon = gio::File::for_path(&dir)
                .monitor_directory(f, gio::Cancellable::NONE)
                .unwrap();
            let ready = emit.clone();
            let id = mon.connect_changed(move |_, f, _, ev| {
                if ev == gio::FileMonitorEvent::Created {
                    emit.emit(Some(f.basename().unwrap().display().to_string()));
                }
            });
            ready.emit(None);
            Keep::new().handler(&mon, id).value(DropReport(rel_tx))
        }
    });
    let mut rt = runtime((task, None, Some(changes), false, Vec::new()), |s, _, _| {
        if let Some(out) = s.0.take() {
            s.1 = Some((out, thread::current().id()));
        }
        for ev in s.2.iter().flat_map(Signal::drain) {
            match ev {
                None => s.3 = true,
                Some(n) => s.4.push(n),
            }
        }
        true
    });
    frames_until(&mut rt, &wakes, |s| s.1.is_some() && s.3);
    let (out, tid) = rt.state.1.take().unwrap();
    assert_eq!(out, ("note.txt".into(), 5, Some(THREAD_NAME.into())));
    assert_eq!(
        (tid, rt.state.0.state()),
        (thread::current().id(), TaskState::Done)
    );
    fs::write(dir.join("first.txt"), b"1").unwrap();
    frames_until(&mut rt, &wakes, |s| s.4.iter().any(|n| n == "first.txt"));
    rt.state.2 = None;
    assert_eq!(
        released.recv_timeout(DEADLINE).unwrap().as_deref(),
        Some(THREAD_NAME)
    );
    fs::write(dir.join("second.txt"), b"2").unwrap();
    rt.frame(1.0 / 60.0);
    assert!(!rt.state.4.iter().any(|n| n == "second.txt"));

    // 2. Request round-trip (respond vs drop) and GLib-side withdrawal.
    for ans in [Some("pw"), None] {
        let (asker, asks) = handle.requests::<String, String>();
        let (emit, replies) = handle.channel::<Option<String>>();
        let _att = handle.attach(move || {
            spawn_local(async move {
                emit.emit(asker.ask("PW".into()).await);
            });
            Keep::new()
        });
        let init = (asks, replies, ans.map(String::from), Vec::new());
        let mut mrt = runtime(init, |s, _, _| {
            for req in s.0.drain() {
                assert_eq!(req.question(), "PW");
                if let Some(pw) = &s.2 {
                    assert!(req.respond(pw.clone()));
                }
            }
            s.3.extend(s.1.drain());
            true
        });
        frames_until(&mut mrt, &wakes, |s| !s.3.is_empty());
        assert_eq!(mrt.state.3, [ans.map(String::from)]);
    }

    let (asker, asks) = handle.requests::<String, String>();
    let _att = handle.attach(move || {
        ASK.set(Some(spawn_local(async move {
            let _ = asker.ask("Q".into()).await;
        })));
        Keep::new()
    });
    let mut hrt = runtime((asks, None::<Request<String, String>>, false), |s, _, _| {
        if let Some(r) = s.0.drain().next() {
            s.1 = Some(r);
        }
        s.2 = s.1.as_ref().is_some_and(Request::is_withdrawn);
        true
    });
    frames_until(&mut hrt, &wakes, |s| s.1.is_some());
    assert!(!hrt.state.2);
    while wakes.try_recv().is_ok() {}
    let _abort = handle.attach(|| {
        ASK.take().unwrap().abort();
        Keep::new()
    });
    wakes.recv_timeout(DEADLINE).unwrap();
    hrt.frame(1.0 / 60.0);
    assert!(hrt.state.2);

    // 3. Task drop cancels on GLib thread; Runtime drop cleans up tracked, Keep, and untracked.
    let ((st_tx, started), (dr_tx, dropped)) = (mpsc::channel(), mpsc::channel());
    let cancel = sleeper(&handle, &st_tx, &dr_tx);
    started.recv_timeout(DEADLINE).unwrap();
    drop(cancel);
    assert_eq!(
        dropped.recv_timeout(DEADLINE).unwrap().as_deref(),
        Some(THREAD_NAME)
    );

    let task = sleeper(&handle, &st_tx, &dr_tx);
    let sig = handle.listen({
        let (st, dr) = (st_tx.clone(), dr_tx.clone());
        move |_: Emitter<()>| {
            let _ = st.send(());
            Keep::new().value(DropReport(dr))
        }
    });
    let untracked = handle.attach(move || {
        glib::spawn_future_local(async move {
            let _r = DropReport(dr_tx);
            let _ = st_tx.send(());
            glib::timeout_future(Duration::from_secs(3600)).await;
        });
        Keep::new()
    });
    for _ in 0..3 {
        started.recv_timeout(DEADLINE).unwrap();
    }
    let mut end_rt = runtime((bridge, task, sig, untracked), |_, _, _| false);
    end_rt.frame(1.0 / 60.0);
    assert_eq!(bridge_threads(), 1);
    drop(end_rt);
    for _ in 0..3 {
        assert_eq!(dropped.try_recv().unwrap().as_deref(), Some(THREAD_NAME));
    }
    let end = Instant::now() + Duration::from_secs(1);
    while bridge_threads() > 0 {
        assert!(Instant::now() < end);
        thread::sleep(Duration::from_millis(5));
    }
    assert!(handle.is_stopped());
    assert_eq!(handle.spawn(|| async {}).state(), TaskState::Stopped);
}

#[test]
fn glib_bridge_tasks_monitors_requests_and_shutdown_stay_isolated() {
    if std::env::var_os(CHILD).is_some() {
        return run_isolated_body();
    }
    let dir = Scratch::new();
    let (ses, sys, run) = (dir.0.join("ses"), dir.0.join("sys"), dir.0.join("run"));
    let bind = |p: &PathBuf| {
        let l = UnixListener::bind(p).unwrap();
        l.set_nonblocking(true).unwrap();
        l
    };
    let buses = [("session", bind(&ses)), ("system", bind(&sys))];
    fs::create_dir(&run).unwrap();
    fs::set_permissions(&run, fs::Permissions::from_mode(0o700)).unwrap();
    let modp = module_path!();
    let base = modp.split_once("::").map_or(modp, |(_, r)| r);
    let test = format!("{base}::glib_bridge_tasks_monitors_requests_and_shutdown_stay_isolated");
    let out = Command::new(std::env::current_exe().unwrap())
        .args([test.as_str(), "--exact", "--nocapture", "--test-threads=1"])
        .envs([
            (CHILD, "1".into()),
            ("GIO_USE_VFS", "local".into()),
            ("GSETTINGS_BACKEND", "memory".into()),
            (
                "DBUS_SESSION_BUS_ADDRESS",
                format!("unix:path={}", ses.display()),
            ),
            (
                "DBUS_SYSTEM_BUS_ADDRESS",
                format!("unix:path={}", sys.display()),
            ),
            ("XDG_RUNTIME_DIR", run.display().to_string()),
            ("TMPDIR", dir.0.display().to_string()),
        ])
        .stdin(Stdio::null())
        .output()
        .unwrap();
    let (so, se) = (
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr),
    );
    assert!(
        out.status.success() && so.contains("test result: ok. 1 passed"),
        "{so}\n{se}"
    );
    for (bus, l) in buses {
        assert!(
            matches!(l.accept(), Err(e) if e.kind() == ErrorKind::WouldBlock),
            "{bus}"
        );
    }
}
