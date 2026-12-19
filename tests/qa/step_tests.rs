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
    CONTROLLER_PANIC, SeedPaths, bundled_plugins_dir,
    drive::{file_failure, wait_for_fs},
    fixture::{GitRepoFixture, expand_tree, fixture_time, manifest, seed_git_repo},
    fs_check::{FsState, FsStep, contained},
    isobmff::check_brand,
    peers,
    plugin_step::{PluginPaths, PluginStep},
    process::wait_for_exit,
    run::Outcome,
    run_uses_plugins,
    runner_steps::ProcStep,
    scenario::{Header, Scenario},
    screen::{DREW_NOTHING, snap_succeeded, step_text, take_last, write_offscreen},
    seed,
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
        r#"{"restart":{"env":{"STRATA_BUNDLED_PLUGINS_DIR":"/tmp/x"}}}"#,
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

pub(crate) fn plugin_step_and_seed_isolation() {
    check_plugin_step_validation();
    check_plugin_step_execution();
    check_seed_plugin_defaults();
}

fn check_plugin_step_validation() {
    for good in [
        r#"{"plugin":{"enable":"strata.git-status"}}"#,
        r#"{"plugin":{"enable":"strata.git-status","settings":{"chip_style":"dots","timeout_ms":2500}}}"#,
        r#"{"plugin":{"add":"test.custom","files":{"manifest.toml":"id = \"test.custom\"\n","sub/mod.luau":"return {}\n"}}}"#,
        r#"{"plugin":{"add":"test.custom","files":{"init.luau":"return {}\n"},"enabled":false,"settings":{"flag":true}}}"#,
        r#"{"plugin":{"add":"test.custom","files":{"init.luau":"return {}\n"},"enabled":true,"granted":["timer","process:git"]}}"#,
        r#"{"plugin":{"disable":"strata.git-status"}}"#,
    ] {
        assert!(check_step(&j(good)).is_ok(), "{good}");
    }
    for bad in [
        r#"{"plugin":{}}"#,
        r#"{"plugin":{"enable":"a","disable":"b"}}"#,
        r#"{"plugin":{"enable":"../escape"}}"#,
        r#"{"plugin":{"enable":"a/b"}}"#,
        r#"{"plugin":{"enable":"a\\b"}}"#,
        r#"{"plugin":{"enable":"a..b"}}"#,
        r#"{"plugin":{"enable":"."}}"#,
        r#"{"plugin":{"enable":""}}"#,
        r#"{"plugin":{"enable":"ok","files":{"a":"b"}}}"#,
        r#"{"plugin":{"enable":"ok","enabled":true}}"#,
        r#"{"plugin":{"enable":"ok","granted":["fs"]}}"#,
        r#"{"plugin":{"add":"ok","files":{"a.luau":"x"},"granted":["fs"]}}"#,
        r#"{"plugin":{"disable":"ok","granted":["fs"]}}"#,
        r#"{"plugin":{"enable":"ok","settings":{"bad":null}}}"#,
        r#"{"plugin":{"add":"ok"}}"#,
        r#"{"plugin":{"add":"ok","files":{}}}"#,
        r#"{"plugin":{"add":"ok","files":{"../escape":"x"}}}"#,
        r#"{"plugin":{"add":"ok","files":{"/abs.luau":"x"}}}"#,
        r#"{"plugin":{"add":"ok","files":{"sub//a.luau":"x"}}}"#,
        r#"{"plugin":{"add":"ok","files":{"sub/":"x"}}}"#,
        r#"{"plugin":{"add":"ok","files":{"a\\b.luau":"x"}}}"#,
        r#"{"plugin":{"disable":"ok","settings":{"k":1}}}"#,
        r#"{"plugin":{"disable":"ok","enabled":false}}"#,
        r#"{"plugin":{"disable":"ok","extra":1}}"#,
    ] {
        assert!(check_step(&j(bad)).is_err(), "{bad}");
    }
}

fn check_plugin_step_execution() {
    let dir = tempfile::tempdir().expect("tmp");
    let home = dir.path().join("home");
    let bundled_src = dir.path().join("bundled-src");
    let bundled_dst = bundled_plugins_dir(&home, true);
    fs::create_dir_all(bundled_src.join("demo.bundled/lib")).expect("src dir");
    fs::write(
        bundled_src.join("demo.bundled/manifest.toml"),
        "id = \"demo.bundled\"\n",
    )
    .expect("manifest");
    fs::write(bundled_src.join("demo.bundled/lib/util.luau"), "return 1\n").expect("util");
    fs::create_dir_all(bundled_src.join("bad.symlink")).expect("symlink dir");
    std::os::unix::fs::symlink(
        bundled_src.join("demo.bundled/manifest.toml"),
        bundled_src.join("bad.symlink/link.toml"),
    )
    .expect("symlink");

    let paths = PluginPaths {
        home: &home,
        bundled_dst: &bundled_dst,
        bundled_src_root: &bundled_src,
    };
    for bad in [
        r#"{"plugin":{"enable":"no.such.plugin"}}"#,
        r#"{"plugin":{"enable":"bad.symlink"}}"#,
    ] {
        let step: PluginStep = serde_json::from_str(bad).expect(bad);
        assert!(step.run_in(&paths).is_err(), "{bad}");
    }
    for ok in [
        r#"{"plugin":{"enable":"demo.bundled","settings":{"chip_style":"dots","limit":4,"ratio":1.5,"note":"line1\n\"quoted\"\\end","exclude_paths":["~/private","vendor/"],"nested":{"enabled":true,"count":2}}}}"#,
        r#"{"plugin":{"add":"user.plain","files":{"init.luau":"return {}\n"},"enabled":true,"granted":["timer","process:git"]}}"#,
        r#"{"plugin":{"add":"user.cfg","files":{"sub/a.luau":"-- a\n"},"enabled":false,"settings":{"mode":"compact"}}}"#,
        r#"{"plugin":{"disable":"demo.bundled"}}"#,
    ] {
        let step: PluginStep = serde_json::from_str(ok).expect(ok);
        step.run_in(&paths).expect(ok);
    }
    assert_eq!(
        fs::read_to_string(bundled_dst.join("demo.bundled/lib/util.luau")).expect("copied"),
        "return 1\n"
    );
    assert_eq!(
        fs::read_to_string(home.join("config/strata/plugins/user.plain/init.luau")).expect("user"),
        "return {}\n"
    );
    assert_plugins_toml_state(&home);

    let reenable: PluginStep = serde_json::from_str(
        r#"{"plugin":{"add":"user.cfg","files":{"sub/a.luau":"-- b\n"},"enabled":true}}"#,
    )
    .expect("reenable");
    reenable.run_in(&paths).expect("run reenable");
    let parsed: toml::Table =
        toml::from_str(&fs::read_to_string(home.join("config/strata/plugins.toml")).expect("toml"))
            .expect("parse");
    let reenabled = parsed["plugins"]["user.cfg"].as_table().expect("user.cfg");
    assert_eq!(reenabled["enabled"].as_bool(), Some(true));
    assert!(!reenabled.contains_key("granted"));

    let real_enable: PluginStep =
        serde_json::from_str(r#"{"plugin":{"enable":"strata.hex-inspector"}}"#).expect("real");
    real_enable
        .run(&home, &bundled_dst)
        .expect("real repo bundled plugin");
    assert!(
        bundled_dst
            .join("strata.hex-inspector/manifest.toml")
            .is_file()
    );
}

fn assert_plugins_toml_state(home: &Path) {
    let toml_text =
        fs::read_to_string(home.join("config/strata/plugins.toml")).expect("plugins.toml");
    let parsed: toml::Table = toml::from_str(&toml_text).expect("parse plugins.toml");
    let plugins = parsed["plugins"].as_table().expect("plugins table");
    assert_eq!(plugins["user.plain"]["enabled"].as_bool(), Some(true));
    let granted: Vec<&str> = plugins["user.plain"]["granted"]
        .as_array()
        .expect("granted")
        .iter()
        .filter_map(toml::Value::as_str)
        .collect();
    assert_eq!(granted, ["timer", "process:git"]);
    assert_eq!(plugins["demo.bundled"]["enabled"].as_bool(), Some(false));
    let demo = plugins["demo.bundled"]["settings"]
        .as_table()
        .expect("demo settings");
    assert_eq!(demo["chip_style"].as_str(), Some("dots"));
    assert_eq!(demo["limit"].as_integer(), Some(4));
    assert_eq!(demo["ratio"].as_float(), Some(1.5));
    assert_eq!(demo["note"].as_str(), Some("line1\n\"quoted\"\\end"));
    let excludes: Vec<&str> = demo["exclude_paths"]
        .as_array()
        .expect("exclude_paths")
        .iter()
        .filter_map(toml::Value::as_str)
        .collect();
    assert_eq!(excludes, ["~/private", "vendor/"]);
    let nested = demo["nested"].as_table().expect("nested table");
    assert_eq!(nested["enabled"].as_bool(), Some(true));
    assert_eq!(nested["count"].as_integer(), Some(2));
    assert_eq!(plugins["user.cfg"]["enabled"].as_bool(), Some(false));
    assert_eq!(
        plugins["user.cfg"]["settings"]["mode"].as_str(),
        Some("compact")
    );
}

fn check_seed_plugin_defaults() {
    let m = manifest();
    let cases = [
        (
            r#"{"scenario":"ex","modes":["list"]}"#,
            vec![],
            "empty-bundled-plugins",
            false,
        ),
        (
            r#"{"scenario":"ex","modes":["list"],"setup":[{"plugin":{"enable":"strata.git-status"}}]}"#,
            vec![],
            "qa-bundled-plugins",
            true,
        ),
        (
            r#"{"scenario":"ex","modes":["list"],"setup":[{"plugin":{"add":"u.p","files":{"init.luau":"return {}"}}}]}"#,
            vec![],
            "qa-bundled-plugins",
            true,
        ),
        (
            r#"{"scenario":"ex","modes":["list"],"prefs":{"plugins_enabled":false},"setup":[{"plugin":{"enable":"strata.git-status"}}]}"#,
            vec![],
            "qa-bundled-plugins",
            false,
        ),
        (
            r#"{"scenario":"ex","modes":["list"],"setup":[{"plugin":{"disable":"strata.git-status"}}]}"#,
            vec![],
            "qa-bundled-plugins",
            false,
        ),
        (
            r#"{"scenario":"ex","modes":["list"]}"#,
            vec![(2, j(r#"{"plugin":{"disable":"strata.git-status"}}"#))],
            "qa-bundled-plugins",
            false,
        ),
        (
            r#"{"scenario":"ex","modes":["list"]}"#,
            vec![(
                2,
                j(r#"{"plugin":{"enable":"strata.git-status"},"when":{"dialog":null}}"#),
            )],
            "qa-bundled-plugins",
            true,
        ),
        (
            r#"{"scenario":"ex","modes":["list"]}"#,
            vec![(
                2,
                j(r#"{"plugin":{"add":"u.rt","files":{"init.luau":"return {}"}},"if":"ready"}"#),
            )],
            "qa-bundled-plugins",
            true,
        ),
        (
            r#"{"scenario":"ex","modes":["list"],"prefs":{"plugins_enabled":false}}"#,
            vec![(2, j(r#"{"plugin":{"enable":"strata.git-status"}}"#))],
            "qa-bundled-plugins",
            false,
        ),
        (
            r#"{"scenario":"ex","modes":["list"],"prefs":{"plugins_enabled":false}}"#,
            vec![(
                2,
                j(r#"{"plugin":{"add":"u.rt","files":{"init.luau":"return {}"}}}"#),
            )],
            "qa-bundled-plugins",
            false,
        ),
    ];
    for (hdr_json, steps, expected_dir_name, expected_enabled) in cases {
        let dir = tempfile::tempdir().expect("tmp");
        let home = dir.path().join("home");
        let runtime = dir.path().join("runtime");
        let fixture = dir.path().join("fixture");
        fs::create_dir_all(&fixture).expect("fixture");
        let header: Header = serde_json::from_str(hdr_json).expect("hdr");
        let run = runs(&header).into_iter().next().expect("run");
        let scenario = Scenario { header, steps };
        let bundled =
            bundled_plugins_dir(&home, run_uses_plugins(&scenario, &run, &scenario.steps));
        assert_eq!(
            bundled.file_name().and_then(|n| n.to_str()),
            Some(expected_dir_name),
            "{hdr_json}"
        );
        let paths = SeedPaths {
            home: &home,
            runtime: &runtime,
            fixture: &fixture,
            bundled_plugins: &bundled,
            steps: &scenario.steps,
        };
        seed(&m, &scenario, &run, &paths).expect("seed");
        assert!(bundled.is_dir());
        assert_eq!(fs::read_dir(&bundled).expect("list").count(), 0);
        let settings_text =
            fs::read_to_string(home.join("config/strata/settings.toml")).expect("settings");
        let parsed: toml::Table = toml::from_str(&settings_text).expect("parse settings");
        assert_eq!(
            parsed["plugins_enabled"].as_bool(),
            Some(expected_enabled),
            "{hdr_json}"
        );
    }
}

pub(crate) fn git_repo_fixture_seeding_and_porcelain_v2() {
    check_full_git_repo_states();
    check_seed_git_repos_clean_and_root();
}

fn check_full_git_repo_states() {
    let dir = tempfile::tempdir().expect("tmp");
    let spec: GitRepoFixture = serde_json::from_str(
        r#"{
            "path": "repos/alpha",
            "branch": "strata-next",
            "committed": {
                "clean.txt": "clean\n",
                "mod.txt": "before\n",
                "stage_mod.txt": "v1\n",
                "old_dir/move_me.txt": "moved\n"
            },
            "ignored_patterns": ["*.log", "build/"],
            "conflicts": {
                "conflict_a.txt": ["base\n", "ours\n", "theirs\n"],
                "conflict_b.txt": {"base": "b\n", "ours": "o\n", "theirs": "t\n"}
            },
            "renamed": [["old_dir/move_me.txt", "new_dir/moved.txt"]],
            "staged": {"staged_new.txt": "added\n", "stage_mod.txt": "v2\n"},
            "modified": {"mod.txt": "after\n"},
            "untracked": {"new.txt": "untracked\n", "untracked_dir/nested.txt": "nested\n"},
            "ignored_files": {"debug.log": "ignored\n", "build/out.bin": "ignored\n"}
        }"#,
    )
    .expect("spec");

    let pinned = fixture_time(&manifest());
    seed_git_repo(dir.path(), &spec, pinned).expect("seed_git_repo");
    let repo = dir.path().join("repos/alpha");
    for rel in [
        ".",
        "repos",
        "repos/alpha",
        "repos/alpha/clean.txt",
        "repos/alpha/mod.txt",
        "repos/alpha/staged_new.txt",
        "repos/alpha/new_dir/moved.txt",
        "repos/alpha/new.txt",
        "repos/alpha/debug.log",
        "repos/alpha/conflict_a.txt",
    ] {
        let target = if rel == "." {
            dir.path().to_path_buf()
        } else {
            dir.path().join(rel)
        };
        let modified = fs::metadata(&target)
            .expect("metadata")
            .modified()
            .expect("mtime");
        assert_eq!(modified, pinned, "unpinned mtime for {rel}");
    }
    let entries = git_porcelain_v2(&repo);
    for (prefix, suffix) in [
        ("u UU ", " conflict_a.txt"),
        ("u UU ", " conflict_b.txt"),
        ("1 A. ", " staged_new.txt"),
        ("1 M. ", " stage_mod.txt"),
        ("1 .M ", " mod.txt"),
    ] {
        assert!(
            entries
                .iter()
                .any(|e| e.starts_with(prefix) && e.ends_with(suffix)),
            "missing {prefix}...{suffix} in {entries:?}"
        );
    }
    let rename_pos = entries
        .iter()
        .position(|e| e.starts_with("2 R. ") && e.ends_with(" new_dir/moved.txt"))
        .expect("rename record");
    assert_eq!(
        entries.get(rename_pos + 1).map(String::as_str),
        Some("old_dir/move_me.txt")
    );
    for exact in [
        "# branch.head strata-next",
        "? new.txt",
        "? untracked_dir/",
        "! debug.log",
        "! build/",
    ] {
        assert!(
            entries.iter().any(|e| e == exact),
            "missing {exact} in {entries:?}"
        );
    }
    assert!(
        !entries.iter().any(|e| e.contains("clean.txt")),
        "{entries:?}"
    );
    assert_eq!(
        git_cmd(&repo, &["log", "-1", "--format=%an|%ae|%at|%ct"]).trim(),
        "StrataQA|qa@example.com|1700000000|1700000000"
    );
}

fn check_seed_git_repos_clean_and_root() {
    let m = manifest();
    for (hdr_json, repo_rel, expected_branch) in [
        (
            r#"{"scenario":"ex","modes":["list"],"tree":{},"git_repos":[{"path":"clean-repo"}]}"#,
            "clean-repo",
            "strata-next",
        ),
        (
            r#"{"scenario":"ex","modes":["list"],"tree":{},"git_repo":{"path":".","branch":"feat/demo","committed":{"README.md":"hi\n"}}}"#,
            ".",
            "feat/demo",
        ),
    ] {
        let dir = tempfile::tempdir().expect("scenario tmp");
        let (home, runtime, fixture) = (
            dir.path().join("home"),
            dir.path().join("runtime"),
            dir.path().join("fixture"),
        );
        fs::create_dir_all(&fixture).expect("fixture");
        let header: Header = serde_json::from_str(hdr_json).expect("hdr");
        let run = runs(&header).into_iter().next().expect("run");
        let scenario = Scenario {
            header,
            steps: vec![],
        };
        let bundled = bundled_plugins_dir(&home, false);
        let paths = SeedPaths {
            home: &home,
            runtime: &runtime,
            fixture: &fixture,
            bundled_plugins: &bundled,
            steps: &scenario.steps,
        };
        seed(&m, &scenario, &run, &paths).expect("seed");
        let repo_dir = if repo_rel == "." {
            fixture.clone()
        } else {
            fixture.join(repo_rel)
        };
        assert_eq!(
            fs::metadata(&repo_dir)
                .expect("repo meta")
                .modified()
                .expect("repo mtime"),
            fixture_time(&m)
        );
        assert_eq!(
            fs::metadata(&fixture)
                .expect("fixture meta")
                .modified()
                .expect("fixture mtime"),
            fixture_time(&m)
        );
        let entries = git_porcelain_v2(&repo_dir);
        assert!(
            entries
                .iter()
                .any(|e| e == &format!("# branch.head {expected_branch}")),
            "{entries:?}"
        );
        assert!(entries.iter().all(|e| e.starts_with("# ")), "{entries:?}");
    }
}

fn git_cmd(repo: &Path, args: &[&str]) -> String {
    let output = Command::new("git")
        .current_dir(repo)
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .args(args)
        .output()
        .expect("git");
    assert!(
        output.status.success(),
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn git_porcelain_v2(repo: &Path) -> Vec<String> {
    git_cmd(
        repo,
        &[
            "status",
            "--porcelain=v2",
            "--branch",
            "--ignored=matching",
            "-z",
        ],
    )
    .split('\0')
    .filter(|slice| !slice.is_empty())
    .map(str::to_owned)
    .collect()
}
