// SPDX-License-Identifier: MIT

use std::{
    os::unix::fs::{PermissionsExt, symlink},
    sync::mpsc::TrySendError,
    thread,
    time::{Duration, Instant},
};

use serde_json::{Value, json};

use super::protocol::{FRAME_LIMIT, checked_reply};
use super::transport::take_frames;
use super::*;

const PY: &str = "/usr/bin/python3";

fn reg(root: &Path, cmd: Vec<String>) -> PathBuf {
    let dir = root.join("example");
    fs::create_dir_all(&dir).expect("ok");
    let m = json!({"version":1,"id":"example","command":cmd,"icons":{}});
    fs::write(dir.join("provider.json"), m.to_string()).expect("ok");
    dir
}
fn py_registration(script: &str, args: &[&Path]) -> (tempfile::TempDir, Registration) {
    let t = tempfile::tempdir().expect("ok");
    let mut cmd = vec![PY.into(), "-u".into(), "-c".into(), script.into()];
    cmd.extend(args.iter().map(|p| p.to_string_lossy().into_owned()));
    reg(t.path(), cmd);
    let r = discover(t.path()).remove(0);
    (t, r)
}
fn py_client(script: &str, args: &[&Path]) -> (tempfile::TempDir, Client) {
    let (t, r) = py_registration(script, args);
    (t, start(r))
}
fn reply(c: &Client) -> Reply {
    match c.updates.recv_timeout(Duration::from_secs(3)).expect("ok") {
        Update::Reply(r) => *r,
        Update::Offline { .. } => panic!("offline"),
    }
}
fn check(frame: &Value) -> std::io::Result<Reply> {
    let m = Manifest {
        version: 1,
        id: "example".into(),
        name: None,
        icon: None,
        command: vec![PY.into()],
        icons: BTreeMap::new(),
        category: None,
    };
    checked_reply(&serde_json::to_vec(frame).expect("ok"), &m)
}
fn req(id: u64, method: &str) -> Request {
    Request {
        version: 1,
        id,
        method: method.into(),
        paths: vec!["/file".into()],
        background: false,
        action: (method == "activate").then(|| "keep".into()),
        context: None,
    }
}
fn wait_for(cond: impl Fn() -> bool) {
    let dl = Instant::now() + Duration::from_secs(5);
    while !cond() {
        assert!(Instant::now() < dl, "timed out");
        thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn discovery_protocol_menus_feedback_and_framing() {
    let t = tempfile::tempdir().expect("ok");
    let d = reg(t.path(), vec![PY.into(), "-c".into(), "pass".into()]);
    let mp = d.join("provider.json");
    assert_eq!(discover(t.path()).len(), 1);
    fs::write(d.join(DISABLED_FILE), b"").expect("ok");
    assert!(discover(t.path()).is_empty());
    fs::remove_file(d.join(DISABLED_FILE)).expect("ok");
    fs::set_permissions(&mp, fs::Permissions::from_mode(0o666)).expect("ok");
    assert!(discover(t.path()).is_empty());
    fs::set_permissions(&mp, fs::Permissions::from_mode(0o600)).expect("ok");

    for (name, ok) in [
        (json!("Example Cloud"), true),
        (json!("☁".repeat(21)), true),
        (json!(""), false),
        (json!("☁".repeat(22)), false),
        (json!("A\u{1b}B"), false),
        (json!(12), false),
    ] {
        let m = json!({"version":1,"id":"example","command":[PY],"icons":{},"name":name});
        fs::write(&mp, m.to_string()).expect("ok");
        assert_eq!(!discover(t.path()).is_empty(), ok);
    }

    let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR".to_vec();
    png.extend([0, 0, 0, 16, 0, 0, 0, 16]);
    fs::write(d.join("logo.png"), png).expect("ok");
    for (icon, ok) in [
        (json!("logo"), true),
        (Value::Null, true),
        (json!("missing"), false),
        (json!("logo.png"), false),
    ] {
        let m = json!({"version":1,"id":"example","command":[PY],"icons":{"logo":"logo.png"},"icon":icon});
        fs::write(&mp, m.to_string()).expect("ok");
        assert_eq!(!discover(t.path()).is_empty(), ok);
    }
    let other = d.join("other.json");
    fs::rename(&mp, &other).expect("ok");
    symlink(&other, &mp).expect("ok");
    assert!(discover(t.path()).is_empty());
    let rel = tempfile::tempdir().expect("ok");
    reg(rel.path(), vec!["python3".into()]);
    assert!(discover(rel.path()).is_empty());

    // Frame validation & menu tree bounds.
    for bad in [
        json!({"version":1,"id":1,"actions":[{"id":"../../run","label":"No","icon":null}]}),
        json!({"version":1,"id":1,"decorations":[{"path":"/f","badge":"/tmp/i"}]}),
        json!({"version":1,"event":"invalidate","id":1}),
        json!({"version":2,"id":1}),
    ] {
        assert!(check(&bad).is_err());
    }
    assert!(check(&json!({"version":1,"event":"invalidate"})).is_ok());

    let leaf = json!({"id":"keep","label":"Keep","context":"object-incarnation"});
    let tree = json!({"version":1,"id":1,"actions":[{"id":"share","label":"Share"},{"id":"off","label":"Off","children":[leaf.clone()]}]});
    let sub = check(&tree)
        .expect("ok")
        .actions
        .expect("ok")
        .swap_remove(1);
    assert_eq!(
        sub.children.expect("ok")[0].context.as_deref(),
        Some("object-incarnation")
    );
    let (mut dup, mut bctx, mut emp) = (tree.clone(), tree.clone(), tree.clone());
    dup["actions"][0]["id"] = "keep".into();
    bctx["actions"][1]["context"] = "no-sub".into();
    emp["actions"][1]["children"] = json!([]);
    let mut deep = leaf;
    for d in 1..=4 {
        deep = json!({"id":format!("b-{d}"),"label":"B","children":[deep]});
    }
    let wide: Vec<_> = (0..4).map(|b| json!({"id":format!("b-{b}"),"label":"B","children":(0..16).map(|l| json!({"id":format!("l-{b}-{l}"),"label":"L"})).collect::<Vec<_>>()})).collect();
    for bad in [
        dup,
        bctx,
        emp,
        json!({"version":1,"id":1,"actions":[deep]}),
        json!({"version":1,"id":1,"actions":wide}),
    ] {
        assert!(check(&bad).is_err());
    }

    // Method matching, control chars, partial outcomes, placement, feedback.
    let ok_act = json!({"version":1,"id":1,"message":"Ok","outcome":{"status":"accepted","accepted":1,"total":1}});
    for (method, frame) in [
        ("query", json!({"version":1,"id":1,"decorations":[]})),
        ("menu", json!({"version":1,"id":1,"actions":[]})),
        ("activate", ok_act),
    ] {
        let r = check(&frame).expect("ok");
        assert!(r.matches(&req(1, method)));
        for other in ["query", "menu", "activate"] {
            if other != method {
                assert!(!r.matches(&req(1, other)));
            }
        }
    }
    assert!(
        !check(&json!({"version":1,"id":1,"future":true}))
            .expect("ok")
            .matches(&req(1, "menu"))
    );
    let unsup = json!({"version":1,"id":1,"error":"unsupported-method","message":"No"});
    assert!(check(&unsup).expect("ok").matches(&req(1, "menu")));
    let ws = json!({"version":1,"id":1,"message":"Ok\n\tjob\r\n"});
    assert!(check(&ws).expect("ok").matches(&req(1, "activate")));
    for bad in ["A\0b", "A\u{1b}[31m"] {
        assert!(check(&json!({"version":1,"id":1,"message":bad})).is_err());
        let d = json!({"version":1,"id":1,"decorations":[{"path":"/f","description":bad}]});
        assert!(check(&d).is_err());
    }
    for (acc, ok) in [(0, false), (1, true), (2, false)] {
        let p = json!({"version":1,"id":1,"message":"P","outcome":{"status":"partial","accepted":acc,"total":2}});
        assert_eq!(check(&p).is_ok(), ok);
    }

    let pl = |v: Value| {
        let f = json!({"version":1,"id":1,"actions":[{"id":"p","label":"P","placement":v,"children":[{"id":"r","label":"R","placement":"send-to"}]}]});
        check(&f)
    };
    for (v, exp) in [
        ("send-to", Placement::SendTo),
        ("send-to-entry", Placement::SendToEntry),
        ("future", Placement::Unrecognized),
    ] {
        assert_eq!(
            pl(v.into()).expect("ok").actions.expect("ok")[0].placement,
            Some(exp)
        );
    }
    assert!(pl(7.into()).is_err());
    assert!(
        pl(Value::Null).expect("ok").actions.expect("ok")[0]
            .placement
            .is_none()
    );

    let acc = json!({"status":"accepted","accepted":1,"total":1});
    let rej = json!({"status":"rejected","accepted":0,"total":1});
    for (o, fb, exp) in [
        (Some(acc.clone()), None, Feedback::Dialog),
        (Some(acc.clone()), Some("notice"), Feedback::Notice),
        (Some(acc.clone()), Some("none"), Feedback::None),
        (Some(acc), Some("future"), Feedback::Dialog),
        (None, Some("none"), Feedback::Dialog),
        (Some(rej), Some("notice"), Feedback::Dialog),
    ] {
        let mut f = json!({"version":1,"id":1,"message":"Shared"});
        if let Some(o) = o {
            f["outcome"] = o;
        }
        if let Some(v) = fb {
            f["feedback"] = v.into();
        }
        assert_eq!(check(&f).expect("ok").feedback(), exp);
    }
    let qfb = json!({"version":1,"id":1,"decorations":[],"feedback":"none"});
    assert!(!check(&qfb).expect("ok").matches(&req(1, "query")));
    assert!(check(&json!({"version":1,"event":"invalidate","feedback":"none"})).is_err());

    // Framing across socket boundaries & FRAME_LIMIT.
    let frame = vec![b'x'; FRAME_LIMIT - 99];
    let mut buf = frame[..frame.len() - 100].to_vec();
    assert!(take_frames(&mut buf).expect("ok").is_empty());
    buf.extend_from_slice(&frame[frame.len() - 100..]);
    buf.push(b'\n');
    assert_eq!(take_frames(&mut buf).expect("ok"), vec![frame]);
    for chunk in [1, 7] {
        let (mut b, mut out) = (vec![], vec![]);
        for bytes in b"first\nsecond\nrem".chunks(chunk) {
            b.extend_from_slice(bytes);
            out.extend(take_frames(&mut b).expect("ok"));
        }
        assert_eq!(out, [b"first".to_vec(), b"second".to_vec()]);
        assert_eq!(b, b"rem");
    }
    assert!(take_frames(&mut vec![b'x'; FRAME_LIMIT + 1]).is_err());
}

#[test]
fn child_ipc_literal_paths_batch_splitting_overflow_and_saturation() {
    let sc = "import sys,json\nfor line in sys.stdin:\n r=json.loads(line)\n if r['id']==71: print(json.dumps({'version':1,'event':'invalidate'}),flush=True)\n print(json.dumps({'version':1,'id':r['id'],'decorations':[{'path':p,'badge':None} for p in r['paths']]}),flush=True)";
    let (_t, c) = py_client(sc, &[]);
    let nasty = "/tmp/a\n'$(touch nope)' 🐈";
    let mut r = req(71, "query");
    r.paths = vec![nasty.into()];
    c.requests.send(r).expect("ok");
    assert!(reply(&c).event.is_some());
    let rep = reply(&c);
    assert_eq!(rep.id, Some(71));
    assert_eq!(rep.decorations.expect("ok")[0].path, nasty);

    let mut paths: Vec<_> = (0..200)
        .map(|i| format!("/{i}-{}", "\u{1}".repeat(3000)))
        .collect();
    assert!(!selection_fits(&paths));
    let mut big = req(1, "menu");
    big.paths = paths.clone();
    assert!(matches!(
        c.requests.try_send(big),
        Err(TrySendError::Full(_))
    ));
    let mut got = 0;
    for id in 2.. {
        let batch = query_batch(paths.clone());
        let mut q = req(id, "query");
        q.paths = batch.clone();
        assert!(serde_json::to_vec(&q).expect("ok").len() < FRAME_LIMIT);
        c.requests.try_send(q).expect("ok");
        let decs: Vec<_> = reply(&c)
            .decorations
            .expect("ok")
            .into_iter()
            .map(|d| d.path)
            .collect();
        assert_eq!(decs, batch);
        got += paths.drain(..batch.len()).count();
        if paths.is_empty() {
            break;
        }
    }
    assert_eq!(got, 200);

    let ov_sc = "import sys;sys.stdin.readline();sys.stdout.write('x'*1100000);sys.stdout.flush()";
    let (_ov, oc) = py_client(ov_sc, &[]);
    oc.requests.send(req(1, "query")).expect("ok");
    assert!(matches!(
        oc.updates.recv_timeout(Duration::from_secs(5)),
        Ok(Update::Offline { .. })
    ));

    // Request queue saturation prioritizes activation ahead of queued queries.
    let s1 = tempfile::tempdir().expect("ok");
    let (rec1, rel1) = (s1.path().join("rec"), s1.path().join("rel"));
    let sc1 = "import sys,json,time\nfrom pathlib import Path\nrec,rel=map(Path,sys.argv[1:])\nfor line in sys.stdin:\n r=json.loads(line)\n with rec.open('a') as f: f.write(str(r['id'])+'\\n')\n if r['id']==1:\n  while not rel.exists(): time.sleep(.01)\n res={'version':1,'id':r['id']}\n res['message' if r['method']=='activate' else 'decorations']='Ok' if r['method']=='activate' else []\n print(json.dumps(res),flush=True)";
    let (_t1, c1) = py_client(sc1, &[&rec1, &rel1]);
    c1.requests.send(req(1, "query")).expect("ok");
    wait_for(|| rec1.exists());
    for id in 2..=17 {
        c1.requests.try_send(req(id, "query")).expect("ok");
    }
    assert!(matches!(
        c1.requests.try_send(req(18, "query")),
        Err(TrySendError::Full(_))
    ));
    c1.requests.try_send(req(99, "activate")).expect("ok");
    fs::write(&rel1, "go").expect("ok");
    for exp in [1, 99] {
        assert_eq!(reply(&c1).id, Some(exp));
    }
    wait_for(|| fs::read_to_string(&rec1).is_ok_and(|s| s.lines().count() >= 3));
    let log1 = fs::read_to_string(&rec1).expect("ok");
    assert_eq!(log1.lines().take(3).collect::<Vec<_>>(), ["1", "99", "2"]);

    // Update saturation & event flood preserve pending activation without replay.
    let rec2 = s1.path().join("rec2");
    let sc2 = "import sys,json\nfrom pathlib import Path\nrec=Path(sys.argv[1])\nfor line in sys.stdin:\n r=json.loads(line)\n for _ in range(64): print(json.dumps({'version':1,'event':'invalidate'}),flush=True)\n res={'version':1,'id':r['id']}\n res['message' if r['method']=='activate' else 'decorations']='Once' if r['method']=='activate' else []\n print(json.dumps(res),flush=True)\n with rec.open('a') as f: f.write(str(r['id'])+'\\n')";
    let (_t2, c2) = py_client(sc2, &[&rec2]);
    for id in 1..=32 {
        c2.requests.send(req(id, "query")).expect("ok");
    }
    wait_for(|| fs::read_to_string(&rec2).is_ok_and(|s| s.lines().count() == 32));
    for id in 33..=40 {
        c2.requests.try_send(req(id, "query")).expect("ok");
    }
    c2.requests.try_send(req(99, "activate")).expect("ok");
    thread::sleep(Duration::from_millis(150));
    let (ups, closed) = c2.updates.drain();
    assert!(
        !closed
            && ups
                .iter()
                .filter(|u| matches!(u, Update::Reply(r) if r.id.is_some()))
                .count()
                == 32
    );
    loop {
        let rep = reply(&c2);
        if rep.id == Some(99) {
            assert_eq!(rep.message, "Once");
            break;
        }
    }
    wait_for(|| fs::read_to_string(&rec2).is_ok_and(|s| s.lines().any(|l| l == "99")));
    assert_eq!(
        fs::read_to_string(&rec2)
            .expect("ok")
            .lines()
            .filter(|l| *l == "99")
            .count(),
        1
    );
}

#[test]
fn unresponsive_child_is_reaped_without_replaying_activation() {
    let d = tempfile::tempdir().expect("ok");
    let rec = d.path().join("acc");
    let sc = "import os,sys,time\nfrom pathlib import Path\nsys.stdin.readline()\nPath(sys.argv[1]).write_text(str(os.getpid()))\ntime.sleep(60)";
    // Long enough for the interpreter to start and record its pid on a loaded runner.
    let deadline = Duration::from_secs(3);
    let (_t, r) = py_registration(sc, &[&rec]);
    let c = super::transport::start_within(r, deadline);
    c.requests.send(req(1, "activate")).expect("ok");
    assert!(matches!(
        c.updates.recv_timeout(deadline + Duration::from_secs(5)),
        Ok(Update::Offline { .. })
    ));
    let pid = fs::read_to_string(&rec).expect("ok");
    assert!(!Path::new("/proc").join(pid.trim()).exists());
    assert!(c.updates.recv_timeout(Duration::from_millis(100)).is_err());
}
