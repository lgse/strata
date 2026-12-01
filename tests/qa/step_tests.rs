// SPDX-License-Identifier: MIT

use std::{
    ffi::OsString,
    fs::{self, File},
    os::unix::ffi::OsStringExt,
    path::Path,
    process::Command,
    time::{Duration, Instant, SystemTime},
};

use serde_json::{Value, json};

use crate::{
    CONTROLLER_PANIC,
    drive::{file_failure, wait_for_fs},
    fixture::{expand_tree, manifest},
    fs_check::{FsState, FsStep, contained},
    isobmff::check_brand,
    peers,
    process::wait_for_exit,
    run::Outcome,
    runner_steps::ProcStep,
    scenario::{Header, Scenario},
    screen::{DREW_NOTHING, snap_succeeded, step_text, take_last, write_offscreen},
    steps::{check_step, increment, run_steps, unknown_variable},
    variables::{placeholders, runs, substitute_text, unescape, variables},
};

fn j(raw: &str) -> Value {
    serde_json::from_str(raw).expect(raw)
}

fn obs(root: &Path, t: SystemTime, st: &mut FsState, raw: &str) -> Result<(), String> {
    serde_json::from_str::<FsStep>(raw)
        .expect(raw)
        .fs
        .observe(root, t, st)
}

fn run_for(
    hdr_json: &str,
    mode: &str,
    var: &str,
    steps: &[&str],
) -> Result<Vec<(usize, Value)>, String> {
    let header: Header = serde_json::from_str(hdr_json).expect("hdr");
    let all = runs(&header);
    let run = all
        .iter()
        .find(|r| r.mode == mode && r.variant.id == var)
        .expect("run");
    let sc = Scenario {
        header,
        steps: steps.iter().enumerate().map(|(i, x)| (i, j(x))).collect(),
    };
    run_steps(&sc, run, &variables(run, &placeholders()))
}

pub(crate) fn variables_notes_and_step_schema_validation() {
    let m = manifest();
    let tree = r#"{"nested":{"{000..001}.txt":"{}\n"},"{9..10}.md":"n{}","a.txt":"{}"}"#;
    let want =
        r#"{"nested":{"000.txt":"0\n","001.txt":"1\n"},"9.md":"n9","10.md":"n10","a.txt":"{}"}"#;
    assert_eq!(expand_tree(&j(tree), &m), Ok(j(want)));
    assert!(expand_tree(&json!("missing"), &m).is_err());

    let vars = [
        ("view".into(), "Icons".into()),
        ("root".into(), "fix".into()),
    ];
    let rep = substitute_text("$view, $viewport, $root/x, $$view, $", &vars);
    assert_eq!(rep, "Icons, $viewport, fix/x, $$view, $");
    assert_eq!(
        unescape(&json!(rep)),
        json!("Icons, $viewport, fix/x, $view, $")
    );
    assert_eq!(unknown_variable(&json!("Energy $$E=mc^2$$")), None);
    assert_eq!(increment("d-099"), Ok("d-100".into()));
    assert!(increment("readme").is_err());

    let vhdr = r#"{"scenario":"ex","modes":["columns"],"variants":[{"id":"a"},{"id":"b"}]}"#;
    let vrun = |s: &[&str]| run_for(vhdr, "columns", "b", s);
    let kept = vrun(&[
        r#"{"note":"entries","dir":"$root","as":"names"}"#,
        r#"{"wait":{"entries":"$names"}}"#,
        r#"{"note":"middle_visible","unless_first":"a","as":"first"}"#,
        r#"{"increment":"first","as":"next"}"#,
        r#"{"wait":{"focused":"$next"}}"#,
        r#"{"key":"Escape","variants":["a"]}"#,
    ]);
    assert_eq!(kept.expect("notes").len(), 5);
    for bad in [
        &[r#"{"wait":{"focused":"$cursor"}}"#][..],
        &[
            r#"{"wait":{"focused":"$cursor"}}"#,
            r#"{"note":"focused","as":"cursor"}"#,
        ],
        &[r#"{"note":"focused","as":"root"}"#],
        &[r#"{"note":"focused","as":"cursor","when":{"dialog":null}}"#],
        &[
            r#"{"note":"entries","as":"names"}"#,
            r#"{"increment":"names","as":"next"}"#,
        ],
    ] {
        assert!(vrun(bad).is_err(), "{bad:?}");
    }

    let hdr = r#"{"scenario":"ex","modes":["columns","icons"]}"#;
    let irun = |s: &[&str]| run_for(hdr, "icons", "", s);
    let filt = irun(&[
        r#"{"select":{"entry":"a"},"modes":["columns"]}"#,
        r#"{"wait":{"view_mode":"$view"}}"#,
    ]);
    assert_eq!(filt, Ok(vec![(1, j(r#"{"wait":{"view_mode":"Icons"}}"#))]));
    assert!(check_step(&j(r#"{"fs":{"path":"a","exists":false},"hold_ms":300}"#)).is_ok());
    for bad in [
        r#"{"click":{"entry":"a","nickname":"b"}}"#,
        r#"{"fs":{"path":"a","exists":true,"text":"b"}}"#,
        r#"{"fs":{"path":"a","write":"x"},"hold_ms":300}"#,
        r#"{"fs":{"path":"a","volume":"/dev/shm","with":{"../b":"c"}}}"#,
        r#"{"key":"Escape","when":{"modal":true}}"#,
        r#"{"layout":"klingon"}"#,
        r#"{"flag":{"dialog":null},"as":"e","when":{"dialog":null}}"#,
        r#"{"log":{"count":"a","contains":"b"},"as":"x"}"#,
        r#"{"proc":{"kill":7},"timeout_ms":0}"#,
        r#"{"restart":{"plain":true,"directory":"/tmp/x"}}"#,
        r#"{"restart":{"env":{"DISPLAY":":1"}}}"#,
        r#"{"each":"names","as":"n","step":{"fs":{"path":"a","exists":true}}}"#,
        r#"{"portal_response":{"done":false,"status":0}}"#,
    ] {
        assert!(irun(&[bad]).is_err(), "{bad}");
    }

    let kill: ProcStep = serde_json::from_str(r#"{"proc":{"kill":1}}"#).expect("kill");
    assert!(
        kill.run(std::process::id())
            .is_err_and(|e| e.starts_with("refusing to kill"))
    );
}

pub(crate) fn fs_containment_hold_and_zipcrypto_safety() {
    let scratch = tempfile::tempdir().expect("tmp");
    let (fix, out) = (scratch.path().join("fix"), scratch.path().join("out"));
    fs::create_dir_all(fix.join("docs")).expect("fix");
    fs::create_dir(&out).expect("out");
    std::os::unix::fs::symlink(&out, fix.join("away")).expect("symlink");
    let roots = [fix.clone()];
    for (p, r, ok) in [
        (fix.join("docs/../todo.txt"), &roots[..], true),
        (fix.join("away"), &roots[..], true),
        (fix.join("away/escaped.txt"), &roots[..], false),
        (fix.join("../out/x"), &roots[..], false),
        (fix.clone(), &[fix.join("docs")][..], false),
        (Path::new("/etc/passwd").to_path_buf(), &roots[..], false),
    ] {
        assert_eq!(contained(&p, r).is_ok(), ok, "{}", p.display());
    }

    let root = tempfile::tempdir().expect("tmp");
    let ep = SystemTime::UNIX_EPOCH;
    let hold = |ms: u64| {
        let s = json!({"fs":{"path":"late.txt","exists":false},"hold_ms":ms,"message":"late"});
        wait_for_fs(&s, root.path(), ep, &mut FsState::default())
    };
    assert_eq!(hold(100), Ok(()));
    let late = root.path().join("late.txt");
    let w = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(80));
        fs::write(late, "x").expect("w");
    });
    let held = hold(2_000);
    w.join().expect("join");
    assert!(
        held.as_ref()
            .is_err_and(|e| e.starts_with("stopped holding after") && e.contains("late"))
    );

    let mut st = FsState {
        roots: vec![root.path().to_owned()],
        ..FsState::default()
    };
    let pin = ep + Duration::from_secs(1_000);
    fs::create_dir(root.path().join("archive")).expect("mkdir");
    let mut ck =
        |t, raw: &str, ok: bool| assert_eq!(obs(root.path(), t, &mut st, raw).is_ok(), ok, "{raw}");
    ck(
        pin,
        r#"{"fs":{"path":"archive/f-{09..10}","mkdir":true}}"#,
        true,
    );
    ck(pin, r#"{"fs":{"path":"archive/f-09","mkdir":true}}"#, false);
    ck(
        pin,
        r#"{"fs":{"path":".","populate":{"docs":{"{1..2}.txt":"n{}"}}}}"#,
        true,
    );
    let mtime = fs::metadata(root.path().join("docs/1.txt"))
        .expect("m")
        .modified()
        .expect("t");
    assert_eq!(mtime, pin);
    ck(
        ep,
        r#"{"fs":{"path":"bad%E8name.txt","write":"x","percent_path":true}}"#,
        true,
    );
    assert!(
        root.path()
            .join(OsString::from_vec(b"bad\xe8name.txt".to_vec()))
            .is_file()
    );
    ck(
        ep,
        r#"{"fs":{"path":"/etc/strata-qa-outside","hex":"00"}}"#,
        false,
    );
    let esc: FsStep =
        serde_json::from_str(r#"{"fs":{"path":"x","from_repository":"../etc/passwd"}}"#)
            .expect("p");
    assert!(esc.fs.kind().is_err());

    let zpath = root.path().join("password.zip");
    for deflated in [false, true] {
        peers::write_zipcrypto(&zpath, "zipsecret", "some.txt", b"hello", deflated).expect("zc");
        let c = peers::zipcrypto_collision(&zpath).expect("c");
        assert!(c.parse::<u32>().is_ok_and(|n| n < 4096));
        let a = zip::ZipArchive::new(File::open(&zpath).expect("o")).expect("z");
        let names = a.file_names().collect::<Result<Vec<_>, _>>().expect("n");
        assert_eq!(names, ["some.txt"]);
    }
}

fn ftyp(size_field: Option<u32>, large: bool, brands: &[&[u8; 4]]) -> Vec<u8> {
    let mut body = brands[0].to_vec();
    body.extend([0; 4]);
    for b in &brands[1..] {
        body.extend(*b);
    }
    let sz = if large { 16 } else { 8 } + body.len();
    let head = size_field.unwrap_or(if large { 1 } else { sz as u32 });
    let mut out = [head.to_be_bytes(), *b"ftyp"].concat();
    if large {
        out.extend((sz as u64).to_be_bytes());
    }
    out.append(&mut body);
    out
}

pub(crate) fn heif_brand_process_exit_and_screen_fallback() {
    let png = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
    let avif = ftyp(None, false, &[b"avif", b"avif", b"mif1"]);
    let gen_b = ftyp(None, false, &[b"mif1", b"mif1"]);
    let mut minor = gen_b.clone();
    minor[12..16].copy_from_slice(b"avif");
    let dir = tempfile::tempdir().expect("tmp");
    for (name, bytes, ok) in [
        ("a.AVIF", avif.clone(), true),
        ("l.avif", ftyp(None, true, &[b"mif1", b"avif"]), true),
        ("z.heic", ftyp(Some(0), false, &[b"heic", b"mif1"]), true),
        ("g.heif", gen_b.clone(), true),
        ("g.heic", gen_b, false),
        ("m.avif", minor, false),
        ("t.avif", avif[..10].to_vec(), false),
        ("p.avif", png.clone(), false),
        ("p.png", png, true),
    ] {
        let p = dir.path().join(name);
        fs::write(&p, &bytes).expect("w");
        assert_eq!(check_brand(&p).is_ok(), ok, "{name}");
    }

    let mut out = Outcome::default();
    file_failure(&mut out, 3, "line 3", "timed out");
    file_failure(&mut out, 4, "line 4", &format!("{CONTROLLER_PANIC}: boom"));
    assert_eq!(out.failures, [(Some(3), "line 3: timed out".into())]);
    assert_eq!(out.errors.len(), 1);

    let mut quick = Command::new("true").spawn().expect("true");
    let t0 = Instant::now();
    assert!(wait_for_exit(&mut quick, Duration::from_secs(10)).is_some_and(|s| s.success()));
    assert!(t0.elapsed() < Duration::from_secs(2));
    let mut slow = Command::new("sleep").arg("10").spawn().expect("sleep");
    let t0 = Instant::now();
    let st = wait_for_exit(&mut slow, Duration::from_millis(100));
    let dt = t0.elapsed();
    let _ = slow.kill();
    assert!(st.is_none() && dt >= Duration::from_millis(100) && dt < Duration::from_secs(2));
    assert!(slow.wait().is_ok_and(|s| !s.success()));

    let img = dir.path().join("drop.png");
    write_offscreen(&img, &step_text(&json!({"result":"window\n"}))).expect("w");
    let txt = fs::read_to_string(dir.path().join("drop.txt")).expect("r");
    assert!(!img.exists() && txt.starts_with(DREW_NOTHING) && txt.ends_with("window\n"));
    let shot = dir.path().join("snap.png");
    assert!(!snap_succeeded(&json!({"ok":true}), &shot));
    fs::write(&shot, b"\x89PNG\r\n\x1a\n").expect("png");
    assert!(snap_succeeded(&json!({"ok":true}), &shot));
    assert!(!snap_succeeded(&json!({"ok":false}), &shot));
    let closing = dir.path().join("closing.png");
    take_last(None, &closing, false).expect("fallback");
    assert!(!closing.exists() && dir.path().join("closing.txt").is_file());
}
