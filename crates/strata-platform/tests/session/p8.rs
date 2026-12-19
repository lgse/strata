// SPDX-License-Identifier: MIT

use std::collections::HashMap;
use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::net::UnixListener;
use std::pin::Pin;
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use strata_platform::single_instance::zbus::export::futures_core::Stream;
use strata_platform::single_instance::zbus::{
    self, Connection, Message, MessageStream, OwnedVariant, connection,
};

use crate::support::{Display, Options, Proc, Session, example, timeout};
use crate::wait_until;

const PROBE: &str = "single-instance-probe";
const PID: &str = "org.example.SingleInstanceProbe";
const PPATH: &str = "/org/example/SingleInstanceProbe";
const DEMO: &str = "single-instance-demo";
const FM: &str = "org.freedesktop.FileManager1";
const FMP: &str = "/org/freedesktop/FileManager1";
const FDO: &str = "org.freedesktop.Application";
const DBUS: &str = "org.freedesktop.DBus";
const DBUSP: &str = "/org/freedesktop/DBus";

fn bus_only() -> Session {
    Session::with(Options {
        compositor: false,
        ..Options::default()
    })
}

fn cmd(s: &Session, prog: &str, disp: Display) -> Command {
    let c = s.command(example(prog), disp);
    let env: HashMap<&OsStr, Option<&OsStr>> = c.get_envs().collect();
    let get = |k| env.get(OsStr::new(k)).copied().flatten();
    assert_eq!(
        get("DBUS_SESSION_BUS_ADDRESS"),
        Some(OsStr::new(s.bus().address()))
    );
    assert_eq!(get("XDG_RUNTIME_DIR"), Some(s.runtime_dir().as_os_str()));
    c
}

fn pcmd(s: &Session, args: &[&str], envs: &[(&str, &str)]) -> Command {
    let mut c = cmd(s, PROBE, Display::None);
    c.args(args).envs(envs.iter().copied());
    c
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn run(mut c: Command) -> Output {
    c.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut ch = c.spawn().unwrap();
    let end = Instant::now() + timeout();
    while ch.try_wait().unwrap().is_none() {
        if Instant::now() > end {
            let _ = ch.kill();
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    ch.wait_with_output().unwrap()
}

fn claim(p: &Proc) -> Value {
    p.wait_json("claim", |v| v["ev"] == "claim")
}

fn primary(s: &Session, name: &str, c: Command) -> Proc {
    let p = s.spawn(name, c);
    assert_eq!(claim(&p)["result"], "primary");
    p
}

fn launch_ev(p: &Proc, remote: bool) -> Value {
    p.wait_json("launch", |v| v["ev"] == "launch" && v["remote"] == remote)
}

async fn next_msg(st: &mut MessageStream) -> Message {
    std::future::poll_fn(|cx| Pin::new(&mut *st).poll_next(cx))
        .await
        .unwrap()
        .unwrap()
}

struct Bus {
    rt: tokio::runtime::Runtime,
    conn: Connection,
}

impl Bus {
    fn new(s: &Session) -> Self {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let conn = rt
            .block_on(connection::Builder::address(s.bus().address()).build())
            .unwrap();
        Self { rt, conn }
    }
    fn call<B: serde::Serialize + zbus::DynamicType>(
        &self,
        dest: &str,
        path: &str,
        iface: &str,
        m: &str,
        body: &B,
    ) -> zbus::Result<Message> {
        let fut = self
            .conn
            .call_method(Some(dest), path, Some(iface), m, body);
        self.rt.block_on(async {
            tokio::time::timeout(timeout(), fut)
                .await
                .unwrap_or(Err(zbus::Error::Failure("timeout".into())))
        })
    }
    fn fdo<B: serde::Serialize + zbus::DynamicType>(
        &self,
        m: &str,
        b: &B,
    ) -> zbus::Result<Message> {
        self.call(PID, PPATH, FDO, m, b)
    }
    fn fm<B: serde::Serialize + zbus::DynamicType>(&self, m: &str, b: &B) -> zbus::Result<Message> {
        self.call(FM, FMP, FM, m, b)
    }
    fn dbus<B: serde::Serialize + zbus::DynamicType>(
        &self,
        m: &str,
        b: &B,
    ) -> zbus::Result<Message> {
        self.call(DBUS, DBUSP, DBUS, m, b)
    }
}

fn plat(tok: &str) -> HashMap<String, OwnedVariant> {
    let v = OwnedVariant::from(zbus::Str::from(tok.to_owned()));
    HashMap::from([("activation-token".into(), v)])
}

fn err_name(res: zbus::Result<Message>) -> String {
    match res {
        Err(zbus::Error::MethodError(n, _, _)) => n.to_string(),
        Err(zbus::Error::FDO(e)) => format!("{e:?}"),
        other => panic!("expected D-Bus error: {other:?}"),
    }
}

#[test]
#[ignore = "needs a private session: mise run test-platform"]
fn forwarding_io_races_handover_and_bus_fallbacks() {
    let s = bus_only();
    let p = primary(&s, "p", pcmd(&s, &["a", "b"], &[]));
    assert_eq!(launch_ev(&p, false)["args"][1], hex(b"a"));

    let cwd = s.runtime_dir().join("home");
    let odd = OsStr::from_bytes(b"n\xff\xfe.txt");
    let mut c2 = pcmd(
        &s,
        &["c"],
        &[("XDG_ACTIVATION_TOKEN", "t1"), ("DESKTOP_STARTUP_ID", "s1")],
    );
    c2.arg(odd).current_dir(&cwd);
    assert_eq!(run(c2).status.code(), Some(0));
    let g = launch_ev(&p, true);
    let args: Vec<_> = g["args"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert_eq!(&args[1..], [hex(b"c"), hex(odd.as_bytes())]);
    assert_eq!(g["cwd"], hex(cwd.as_os_str().as_bytes()));
    assert!(g["xdg"] == "t1" && g["sid"] == "s1");

    let out = run(pcmd(&s, &["--print", "--usage-error"], &[]));
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stdout).contains("hello from the primary\n"));
    assert!(String::from_utf8_lossy(&out.stderr).contains("usage: single-instance-probe"));

    let (rd, wr) = std::io::pipe().unwrap();
    drop(rd);
    let mut cl = pcmd(&s, &["--print", "closed"], &[]);
    let mut ch = cl
        .stdin(Stdio::null())
        .stdout(wr)
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    wait_until("closed", || ch.try_wait().unwrap().is_some());
    assert_eq!(ch.wait().unwrap().code(), Some(0));
    p.wait_json("cl", |v| {
        v["ev"] == "launch" && v["args"][2] == hex(b"closed")
    });
    drop(p);

    // 8 simultaneous launches elect 1 primary and forward 7.
    let ls: Vec<_> = (0..8)
        .map(|i| {
            let tag = format!("0-{i}");
            s.spawn(
                &format!("r-{tag}"),
                pcmd(&s, &[&tag], &[("PROBE_GATE", "1")]),
            )
        })
        .collect();
    for l in &ls {
        l.send_line("go");
    }
    let cls: Vec<_> = ls.iter().map(claim).collect();
    let ps: Vec<_> = (0..8).filter(|&i| cls[i]["result"] == "primary").collect();
    assert_eq!(ps.len(), 1);
    let ok = cls
        .iter()
        .all(|c| c["result"] == "primary" || (c["result"] == "forwarded" && c["status"] == 0));
    assert!(ok);
    let prim = &ls[ps[0]];
    wait_until("7", || {
        prim.lines()
            .iter()
            .filter(|l| l.contains("\"ev\":\"launch\"") && l.contains("\"remote\":true"))
            .count()
            == 7
    });
    prim.send_line("quit");

    // Release handover, held launch claims primary, crash handover, release-after-answer race.
    let p1 = primary(&s, "p1", pcmd(&s, &[], &[]));
    p1.send_line("release");
    assert_eq!(
        p1.wait_json("rel", |v| v["ev"] == "released")["claimed"],
        false
    );
    let p2 = primary(&s, "p2", pcmd(&s, &[], &[]));
    drop(p1);
    let held = s.spawn("held", pcmd(&s, &["--hold"], &[]));
    launch_ev(&p2, true);
    p2.send_line("release");
    assert_eq!(claim(&held)["result"], "primary");
    launch_ev(&held, false);
    drop((p2, held));
    drop(primary(&s, "p3", pcmd(&s, &[], &[])));

    for on in ["main", "bus"] {
        let s = bus_only();
        let p = primary(&s, "p", pcmd(&s, &[], &[("PROBE_RELEASE_ON", on)]));
        let out = run(pcmd(&s, &["--print", "--release-after"], &[]));
        let so = String::from_utf8_lossy(&out.stdout);
        assert_eq!(out.status.code(), Some(0));
        assert_eq!(so.matches("hello from the primary").count(), 1);
        assert!(so.contains("\"result\":\"forwarded\"") && !so.contains("\"result\":\"primary\""));
        p.wait_json("rel", |v| v["ev"] == "released" && v["on"] == on);
    }

    // Vanishing primary mid-CommandLine -> waiting launch becomes primary once.
    let bc = Bus::new(&s);
    let mut st = bc.rt.block_on(async { MessageStream::from(&bc.conn) });
    bc.rt.block_on(bc.conn.request_name(PID)).unwrap();
    let l = s.spawn("van", pcmd(&s, &["vanished"], &[]));
    let msg = bc
        .rt
        .block_on(async {
            tokio::time::timeout(timeout(), async {
                loop {
                    let m = next_msg(&mut st).await;
                    if m.header()
                        .member()
                        .is_some_and(|m| m.as_str() == "CommandLine")
                    {
                        return m;
                    }
                }
            })
            .await
        })
        .unwrap();
    assert_eq!(msg.body().signature().to_string(), "(oaaya{sv})");
    bc.rt.block_on(async move {
        drop((st, bc.conn));
    });
    drop(bc.rt);
    assert_eq!(claim(&l)["result"], "primary");
    launch_ev(&l, false);
    assert_eq!(run(pcmd(&s, &["after"], &[])).status.code(), Some(0));
    launch_ev(&l, true);
    let own_n = l
        .lines()
        .iter()
        .filter(|x| x.contains("\"ev\":\"launch\"") && x.contains("\"remote\":false"))
        .count();
    assert_eq!(own_n, 1);

    // Missing bus and silent hanging bus fall back to standalone.
    let no_a = format!("unix:path={}", s.runtime_dir().join("no-bus").display());
    let np = s.spawn(
        "no-bus",
        pcmd(&s, &[], &[("DBUS_SESSION_BUS_ADDRESS", &no_a)]),
    );
    let cl = claim(&np);
    assert_eq!(cl["result"], "standalone");
    assert!(
        cl["reason"]
            .as_str()
            .is_some_and(|r| r.starts_with("no-bus"))
    );
    launch_ev(&np, false);

    let sp = s.runtime_dir().join("silent");
    let ln = UnixListener::bind(&sp).unwrap();
    std::thread::spawn(move || {
        let _h: Vec<_> = ln.incoming().flatten().collect();
    });
    let t0 = Instant::now();
    let sa = format!("unix:path={}", sp.display());
    let sc = pcmd(
        &s,
        &[],
        &[
            ("DBUS_SESSION_BUS_ADDRESS", &sa),
            ("PROBE_BUS_TIMEOUT_MS", "1000"),
        ],
    );
    let cl = claim(&s.spawn("silent", sc));
    assert!(cl["result"] == "standalone" && cl["reason"] == "timeout");
    assert!(t0.elapsed() < timeout());
}

#[test]
#[ignore = "needs a private session: mise run test-platform"]
fn dbus_interfaces_pipelining_and_file_manager1() {
    let s = bus_only();
    let p = primary(&s, "p", pcmd(&s, &[], &[("PROBE_FILE_MANAGER1", "1")]));
    assert_eq!(claim(&p)["file_manager1"], "owned");
    let bc = Bus::new(&s);

    bc.fdo("Activate", &(plat("t1"),)).unwrap();
    assert_eq!(p.wait_json("a", |v| v["ev"] == "activate")["xdg"], "t1");
    bc.fdo("Open", &(vec!["file:///x"], plat("t2"))).unwrap();
    let o = p.wait_json("o", |v| v["ev"] == "open");
    assert!(o["uris"][0] == "file:///x" && o["xdg"] == "t2");
    let pv = vec![OwnedVariant::from(zbus::Str::from("p".to_owned()))];
    bc.fdo("ActivateAction", &("go", pv, plat("t3"))).unwrap();
    let a = p.wait_json("act", |v| v["ev"] == "action");
    assert!(a["name"] == "go" && a["xdg"] == "t3");
    let bad = bc.fdo(
        "ActivateAction",
        &("bad", Vec::<OwnedVariant>::new(), plat("")),
    );
    assert!(err_name(bad).contains("InvalidArgs"));
    let gtk = &(vec!["file:///y"], "hint", plat(""));
    bc.call(PID, PPATH, "org.gtk.Application", "Open", gtk)
        .unwrap();
    assert_eq!(
        p.wait_json("g", |v| v["uris"][0] == "file:///y")["hint"],
        "hint"
    );
    let desc = bc
        .call(PID, PPATH, "org.gtk.Actions", "DescribeAll", &())
        .unwrap();
    assert_eq!(desc.body().signature().to_string(), "a{s(bgav)}");

    let uris = vec!["file:///b/2", "file:///a/1"];
    for (m, k) in [
        ("ShowFolders", "folders"),
        ("ShowItems", "items"),
        ("ShowItemProperties", "item-properties"),
    ] {
        bc.fm(m, &(uris.clone(), "sid")).unwrap();
        let r = p.wait_json(m, |v| v["ev"] == "reveal" && v["method"] == k);
        assert!(r["uris"] == json!(uris) && r["startup_id"] == "sid");
    }
    assert!(err_name(bc.fm("ShowItems", &(uris.clone(),))).contains("InvalidArgs"));
    assert!(err_name(bc.fm("ShowAll", &(uris, "sid"))).contains("UnknownMethod"));

    // Pipelined calls arrive in order across interfaces.
    const N: usize = 60;
    let at = p.line_count();
    bc.rt.block_on(async {
        let mut st = MessageStream::from(&bc.conn);
        let calls = [
            (FDO, "Activate"),
            (FDO, "Open"),
            ("org.gtk.Application", "Open"),
        ];
        for i in 0..N {
            let (ifn, m) = calls[i % 3];
            let b = Message::method_call(PPATH, m)
                .destination(PID)
                .interface(ifn);
            let (d, u) = (plat(&i.to_string()), vec![format!("file:///{i}")]);
            let msg = match (ifn, m) {
                (_, "Activate") => b.build(&(d,)),
                ("org.gtk.Application", _) => b.build(&(u, "", d)),
                _ => b.build(&(u, d)),
            };
            bc.conn.send(&msg.unwrap()).await.unwrap();
        }
        let mut n = 0;
        tokio::time::timeout(timeout(), async {
            while n < N {
                let m = next_msg(&mut st).await;
                match m.message_type() {
                    zbus::message::Type::MethodReturn => n += 1,
                    zbus::message::Type::Error => panic!("{m:?}"),
                    _ => {}
                }
            }
        })
        .await
        .unwrap();
    });
    let ord = || {
        p.lines()[at..]
            .iter()
            .filter_map(|l| serde_json::from_str::<Value>(l).ok())
            .filter(|v| v["ev"] == "activate" || v["ev"] == "open")
            .filter_map(|v| v["xdg"].as_str().and_then(|t| t.parse::<usize>().ok()))
            .collect::<Vec<_>>()
    };
    wait_until("pipelined", || ord().len() == N);
    assert_eq!(ord(), (0..N).collect::<Vec<_>>());
    drop(p);

    // FileManager1 queuing, refused FM1 keeps primary, and D-Bus activation.
    bc.rt.block_on(bc.conn.request_name(FM)).unwrap();
    let qp = primary(&s, "q", pcmd(&s, &[], &[("PROBE_FILE_MANAGER1", "1")]));
    assert_eq!(claim(&qp)["file_manager1"], "queued");
    bc.rt.block_on(bc.conn.release_name(FM)).unwrap();
    let me = bc.conn.unique_name().unwrap().to_string();
    wait_until("fm1", || {
        bc.dbus("GetNameOwner", &(FM,))
            .and_then(|r| r.body().deserialize::<String>())
            .is_ok_and(|o| o != me)
    });
    bc.fm("ShowFolders", &(vec!["file:///c"], "")).unwrap();
    qp.wait_json("r", |v| v["ev"] == "reveal" && v["uris"][0] == "file:///c");
    drop(qp);

    let rc = pcmd(
        &s,
        &[],
        &[
            ("PROBE_FILE_MANAGER1", "1"),
            ("PROBE_FILE_MANAGER1_NAME", DBUS),
        ],
    );
    let rp = primary(&s, "ref", rc);
    assert!(
        claim(&rp)["file_manager1"]
            .as_str()
            .is_some_and(|r| r.starts_with("failed"))
    );
    assert_eq!(run(pcmd(&s, &["still"], &[])).status.code(), Some(0));
    rp.wait_json("f", |v| {
        v["ev"] == "launch" && v["args"][1] == hex(b"still")
    });
    drop(rp);

    let exec = format!(
        "/usr/bin/env PROBE_SERVICE=1 PROBE_FILE_MANAGER1=1 {}",
        example(PROBE).display()
    );
    s.bus().add_service(FM, &exec);
    bc.fm("ShowItems", &(vec!["file:///d/e"], "")).unwrap();
    assert_eq!(run(pcmd(&s, &["after-act"], &[])).status.code(), Some(0));
    let empty = (
        Vec::<OwnedVariant>::new(),
        HashMap::<String, OwnedVariant>::new(),
    );
    let _ = bc.fdo("ActivateAction", &("quit", empty.0, empty.1));
    let has = |n: &str| {
        bc.dbus("NameHasOwner", &(n,))
            .and_then(|r| r.body().deserialize::<bool>())
            .unwrap()
    };
    wait_until("gone", || !has(PID) && !has(FM));
}

#[cfg(feature = "glib-bridge")]
mod interop {
    use super::*;

    fn gapp(s: &Session, args: &[&str]) -> Command {
        let mut c = cmd(s, "gapplication-peer", Display::None);
        c.args(args).env("GAPP_ID", PID);
        c
    }

    #[test]
    #[ignore = "needs a private session: mise run test-platform"]
    fn bidirectional_gapplication_interop() {
        let s = bus_only();
        let peer = primary(&s, "gapp", gapp(&s, &[]));
        let l = pcmd(
            &s,
            &["--exit5", "x"],
            &[("XDG_ACTIVATION_TOKEN", "token-g")],
        );
        assert_eq!(run(l).status.code(), Some(5));
        let g = launch_ev(&peer, true);
        assert_eq!(g["args"][2], "x");
        assert_eq!(g["cwd"], s.runtime_dir().join("home").display().to_string());
        assert!(
            g["platform"]
                .as_str()
                .is_some_and(|p| p.contains("token-g"))
        );
        drop(peer);

        let p = primary(&s, "p", pcmd(&s, &[], &[]));
        let out = run(gapp(&s, &["--print", "y"]));
        let so = String::from_utf8_lossy(&out.stdout);
        assert_eq!(out.status.code(), Some(0));
        assert!(so.contains("\"result\":\"forwarded\"") && so.contains("hello from the primary"));
        assert_eq!(launch_ev(&p, true)["args"][2], hex(b"y"));
        let out = run(gapp(&s, &["--usage-error"]));
        assert_eq!(out.status.code(), Some(1));
        assert!(String::from_utf8_lossy(&out.stderr).contains("usage: single-instance-probe"));
    }
}

fn wins_of(s: &Session, pid: u32) -> Vec<(i64, bool, bool)> {
    fn walk(v: &Value, pid: u32, out: &mut Vec<(i64, bool, bool)>) {
        if v["pid"].as_u64() == Some(pid.into()) && v["nodes"].as_array().is_some_and(Vec::is_empty)
        {
            out.push((
                v["id"].as_i64().unwrap_or(-1),
                v["focused"] == true,
                v["urgent"] == true,
            ));
        }
        for k in ["nodes", "floating_nodes"] {
            for n in v[k].as_array().into_iter().flatten() {
                walk(n, pid, out);
            }
        }
    }
    let mut out = Vec::new();
    walk(&s.tree(), pid, &mut out);
    out
}

#[test]
#[ignore = "needs a private session: mise run test-platform"]
fn sway_second_window_focus_and_bare_launch_raise() {
    for disp in [Display::Wayland, Display::X11] {
        let s = Session::start();
        let p = primary(&s, "demo", cmd(&s, DEMO, disp));
        p.wait_json("w1", |v| v["ev"] == "ready" && v["key"] == "launch-1");
        let (pid, w1) = (p.pid(), s.wait_window(p.pid()));
        let peer = s.peer(Display::Wayland);
        peer.map("peer");
        let pw = s.wait_window(peer.pid());
        s.focus(&pw);
        assert_eq!(run(cmd(&s, DEMO, disp)).status.code(), Some(0));
        if disp == Display::Wayland {
            wait_until("urg", || {
                wins_of(&s, pid).iter().any(|&(id, _, u)| id == w1.id && u)
            });
            assert!(!wins_of(&s, pid)[0].1);
            s.focus(&pw);
            let mut wt = cmd(&s, DEMO, disp);
            wt.env("XDG_ACTIVATION_TOKEN", peer.activation_token());
            assert_eq!(run(wt).status.code(), Some(0));
        }
        wait_until("foc", || wins_of(&s, pid).iter().any(|&(_, f, _)| f));
        assert_eq!(wins_of(&s, pid).len(), 1);

        s.focus(&pw);
        let mut c2 = cmd(&s, DEMO, disp);
        c2.arg("c");
        let tok = (disp == Display::Wayland).then(|| peer.activation_token());
        if let Some(t) = &tok {
            c2.env("XDG_ACTIVATION_TOKEN", t);
        }
        let out = run(c2);
        assert_eq!(out.status.code(), Some(0));
        assert!(String::from_utf8_lossy(&out.stdout).contains("opened in the running instance"));
        let l = p.wait_json("fwd", |v| {
            v["ev"] == "launch" && v["remote"] == true && v["args"] == json!(["c"])
        });
        assert_eq!(l["token"].as_str(), tok.as_deref());
        p.wait_json("w2", |v| v["ev"] == "ready" && v["key"] == "launch-2");
        wait_until("2nd", || {
            let ws = wins_of(&s, pid);
            ws.len() == 2 && ws.iter().any(|&(id, f, _)| id != w1.id && f)
        });
    }
}
