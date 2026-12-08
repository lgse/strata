// SPDX-License-Identifier: MIT

use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

use crate::{
    REPOSITORY,
    fixture::manifest,
    harness,
    scenario::{
        Quality, Scenario, check_folder, check_quality, load_scenario, plan, scenario_files,
        scenario_name,
    },
    steps::run_steps,
    variables::{placeholders, run_name, runs, variables},
};

fn load_jsonl(dir: &Path, name: &str, body: &str) -> Result<Scenario, String> {
    let p = dir.join(name);
    fs::write(&p, body).expect("write");
    load_scenario(&p)
}

fn load_ex(dir: &Path, extra: &str, steps: &str) -> Result<Scenario, String> {
    load_jsonl(
        dir,
        "ex.jsonl",
        &format!("{{\"scenario\":\"ex\",{extra}}}\n{steps}"),
    )
}

pub(crate) fn repository_scenarios_smoke_and_harness_invariants() {
    let files = scenario_files();
    let mut names: Vec<String> = files.iter().map(|p| scenario_name(p)).collect();
    names.sort();
    assert!(names.windows(2).all(|p| p[0] != p[1]), "duplicate scenario");
    let scenarios: Vec<(String, &PathBuf, Scenario)> = files
        .iter()
        .map(|p| {
            (
                scenario_name(p),
                p,
                load_scenario(p).unwrap_or_else(|e| panic!("{}: {e}", p.display())),
            )
        })
        .collect();
    let mut expected: Vec<String> = scenarios
        .iter()
        .flat_map(|(n, _, s)| {
            runs(&s.header)
                .into_iter()
                .map(move |r| format!("{n}/{}", r.label))
        })
        .collect();
    let mut planned: Vec<String> = plan(&files, false)
        .into_iter()
        .filter(|t| t.group.is_some())
        .map(|t| t.name)
        .collect();
    expected.sort();
    planned.sort();
    assert_eq!(planned, expected);

    let m = manifest();
    let repo = Path::new(REPOSITORY);
    for (name, path, sc) in &scenarios {
        let dir = path
            .parent()
            .and_then(Path::file_name)
            .and_then(|f| f.to_str())
            .unwrap_or("");
        check_folder(dir).unwrap_or_else(|e| panic!("{name}: {e}"));
        if let Some(mu) = &sc.header.mutation {
            assert!(
                repo.join(format!("tests/qa/mutations/{mu}.patch"))
                    .is_file(),
                "{name}: {mu}"
            );
        }
        for run in runs(&sc.header) {
            let layout = run.variant.layout.as_ref().unwrap_or(&sc.header.layout);
            assert!(
                m.layouts.contains_key(layout),
                "{name}/{}: {layout:?}",
                run.label
            );
            let steps = run_steps(sc, &run, &variables(&run, &placeholders()))
                .unwrap_or_else(|e| panic!("{name}/{}: {e}", run.label));
            assert!(!steps.is_empty(), "{name}/{}: empty", run.label);
        }
    }

    let by_name: BTreeMap<&str, &Scenario> =
        scenarios.iter().map(|(n, _, s)| (n.as_str(), s)).collect();
    let smoke = fs::read_to_string(repo.join("tests/qa/smoke.txt")).expect("smoke");
    let mut seen = BTreeMap::new();
    for (i, raw) in smoke.lines().enumerate() {
        let e = raw.split('#').next().unwrap_or("").trim();
        if e.is_empty() {
            continue;
        }
        assert!(seen.insert(e, i + 1).is_none(), "dup smoke {e:?}");
        let sc = by_name
            .get(e)
            .unwrap_or_else(|| panic!("unknown smoke {e:?}"));
        assert!(sc.header.skip.is_none() && sc.header.known_bug.is_none());
    }
    assert!(!seen.is_empty());

    let attrs = [concat!("#[", "test"), concat!("#[", "cfg(test)")];
    let mut srcs = vec![repo.join("tests/qa.rs")];
    for e in fs::read_dir(repo.join("tests/qa")).expect("tests/qa") {
        let p = e.expect("e").path();
        if p.extension().is_some_and(|x| x == "rs") {
            srcs.push(p);
        }
    }
    for p in srcs {
        for (i, l) in fs::read_to_string(&p).expect("r").lines().enumerate() {
            assert!(
                !attrs.iter().any(|a| l.trim_start().starts_with(a)),
                "{}:{}",
                p.display(),
                i + 1
            );
        }
    }
}

pub(crate) fn header_validation_and_known_bug_invariants() {
    let dir = tempfile::tempdir().expect("tmp");
    let d = dir.path();
    let kb_steps = "{\"layout\":\"ru\"}\n{\"wait\":{\"focused\":\"a\"}}\n\
        {\"key\":\"Escape\",\"when\":{\"dialog\":true}}\n{\"flag\":{\"dialog\":null},\"as\":\"c\"}\n";
    assert!(
        load_ex(
            d,
            r#""modes":["columns"],"known_bug":"i-1","known_bug_step":3"#,
            kb_steps
        )
        .is_ok()
    );
    for bad in [
        r#""modes":["columns"],"known_bug":"i-1""#,
        r#""modes":["columns"],"known_bug":null,"known_bug_step":3"#,
        r#""modes":["columns"],"known_bug":"i-1","known_bug_step":2"#,
        r#""modes":["columns"],"known_bug":"i-1","known_bug_step":4"#,
        r#""modes":["columns"],"known_bug":"i-1","known_bug_step":5"#,
        r#""modes":["columns"],"known_bug":"i-1","known_bug_step":19"#,
    ] {
        assert!(load_ex(d, bad, kb_steps).is_err(), "{bad}");
    }

    let st = "{\"key\":\"Escape\"}\n";
    let ls = |e: &str| load_ex(d, e, st);
    assert_eq!(
        ls(r#""modes":["columns"],"skip":"i9""#).map(|s| s.header.skip),
        Ok(Some("i9".into()))
    );
    assert_eq!(
        ls(r#""modes":["columns"],"session_bus":true,"volume_monitor":true"#)
            .map(|s| s.header.volume_monitor),
        Ok(true)
    );
    let cost = ls(r#""modes":["columns","list"],"cost":{"list":0.1,"columns":2.5}"#);
    assert_eq!(
        cost.map(|s| s.header.cost),
        Ok(Some(BTreeMap::from([
            ("columns".into(), 2.5),
            ("list".into(), 0.1)
        ])))
    );
    assert!(ls(r#""modes":["columns"],"env":{"PATH":"x"}"#).is_ok());
    for bad in [
        r#""modes":["columns"],"skip":" ""#,
        r#""modes":["columns"],"mutation":"clipboard","skip":"x""#,
        r#""modes":["columns"],"known_bug":"y","known_bug_step":2,"skip":"x""#,
        r#""modes":["columns"],"volume_monitor":true"#,
        r#""modes":["columns"],"env":{"DISPLAY":"x"}"#,
        r#""modes":["columns"],"env":{"HOME":"x"}"#,
        r#""modes":["columns"],"env":{"XDG_CACHE_HOME":"x"}"#,
        r#""modes":["columns"],"env":{"STRATA_BUNDLED_PLUGINS_DIR":"/tmp/x"}"#,
        r#""modes":["columns","list"],"cost":{"columns":1.0}"#,
        r#""modes":["columns","list"],"cost":{"columns":1.0,"list":0}"#,
    ] {
        assert!(ls(bad).is_err(), "{bad}");
    }

    let s = ls(r#""modes":["columns","list"],"variants":[{"id":"us"}]"#).expect("v");
    let names: Vec<String> = runs(&s.header).iter().map(|r| run_name("ex", r)).collect();
    assert_eq!(names, ["ex/columns-us", "ex/list-us"]);
    assert!(check_folder("hidden_files").is_ok() && check_folder("tabs").is_ok());
    for bad in ["test_tabs", "Hidden_files", "hidden-files", "_tabs", ""] {
        assert!(check_folder(bad).is_err(), "{bad:?}");
    }
    let bad_n = "{\"scenario\":\"Bad_1\",\"modes\":[\"columns\"]}\n{\"key\":\"Escape\"}\n";
    assert!(load_jsonl(d, "Bad_1.jsonl", bad_n).is_err());
    let bad_v = "{\"key\":\"Escape\",\"variants\":[\"x\"]}\n";
    assert!(load_ex(d, r#""modes":["columns"],"variants":[{"id":"a"}]"#, bad_v).is_err());
}

pub(crate) fn plugin_setup_and_git_repo_header_validation() {
    let dir = tempfile::tempdir().expect("tmp");
    let d = dir.path();
    let st = "{\"key\":\"Escape\"}\n";
    let ls = |e: &str| load_ex(d, e, st);

    let m = manifest();
    let default_plugins_enabled = m
        .preferences
        .0
        .iter()
        .find(|(k, _)| k == "plugins_enabled")
        .map(|(_, v)| v.clone());
    assert_eq!(default_plugins_enabled, Some(serde_json::json!(false)));

    for good in [
        r#""modes":["list"],"setup":[{"plugin":{"enable":"strata.git-status","settings":{"chip_style":"dots"}}}]"#,
        r#""modes":["list"],"setup":[{"plugin":{"add":"test.demo","files":{"manifest.toml":"id = \"test.demo\"\n","lib/a.luau":"return {}\n"},"enabled":true}}]"#,
        r#""modes":["list"],"setup":[{"plugin":{"disable":"strata.git-status"}}]"#,
        r#""modes":["list"],"variants":[{"id":"v","setup":[{"plugin":{"enable":"strata.hex-inspector"}}]}]"#,
        r#""modes":["list"],"git_repo":{"path":".","branch":"strata-next","committed":{"a.txt":"1\n"},"conflicts":{"c.txt":["base\n","ours\n","theirs\n"]}}"#,
        r#""modes":["list"],"git_repos":[{"path":"repo-a"},{"path":"repo-b","branch":"feat/topic"}]"#,
    ] {
        assert!(ls(good).is_ok(), "{good}");
    }

    for bad in [
        r#""modes":["list"],"setup":[{"plugin":{"enable":"../escape"}}]"#,
        r#""modes":["list"],"setup":[{"plugin":{"add":"ok","files":{}}}]"#,
        r#""modes":["list"],"setup":[{"plugin":{"add":"ok","files":{"../a":"x"}}}]"#,
        r#""modes":["list"],"setup":[{"plugin":{"enable":"a","disable":"b"}}]"#,
        r#""modes":["list"],"setup":[{"plugin":{"disable":"a","settings":{"k":1}}}]"#,
        r#""modes":["list"],"teardown":[{"plugin":{"disable":"a"}}]"#,
        r#""modes":["list"],"git_repo":{"path":"."},"git_repos":[{"path":"sub"}]"#,
        r#""modes":["list"],"git_repo":{"path":"../out"}"#,
        r#""modes":["list"],"git_repo":{"path":"/abs"}"#,
        r#""modes":["list"],"git_repo":{"path":".git/sub"}"#,
        r#""modes":["list"],"git_repo":{"path":"sub/.git/config"}"#,
        r#""modes":["list"],"git_repo":{"branch":"bad..branch"}"#,
        r#""modes":["list"],"git_repo":{"branch":"__strata_qa_conflict_theirs","conflicts":{"c.txt":["b","o","t"]}}"#,
        r#""modes":["list"],"git_repo":{"committed":{"../a":"x"}}"#,
        r#""modes":["list"],"git_repo":{"committed":{".git/HEAD":"x"}}"#,
        r#""modes":["list"],"git_repo":{"committed":{"sub/.git":"x"}}"#,
        r#""modes":["list"],"git_repo":{"renamed":[["a.txt","a.txt"]]}"#,
        r#""modes":["list"],"git_repo":{"ignored_patterns":["bad\nline"]}"#,
        r#""modes":["list"],"git_repo":{"conflicts":{"c.txt":["b","same","same"]}}"#,
        r#""modes":["list"],"git_repo":{"committed":{"c.txt":"b"},"conflicts":{"c.txt":["b","o","t"]}}"#,
        r#""modes":["list"],"git_repo":{"staged":{"c.txt":"s"},"conflicts":{"c.txt":["b","o","t"]}}"#,
        r#""modes":["list"],"git_repo":{"modified":{"c.txt":"m"},"conflicts":{"c.txt":["b","o","t"]}}"#,
        r#""modes":["list"],"git_repo":{"untracked":{"c.txt":"u"},"conflicts":{"c.txt":["b","o","t"]}}"#,
        r#""modes":["list"],"git_repo":{"ignored_files":{"c.txt":"i"},"conflicts":{"c.txt":["b","o","t"]}}"#,
        r#""modes":["list"],"git_repo":{"renamed":[["c.txt","d.txt"]],"conflicts":{"c.txt":["b","o","t"]}}"#,
        r#""modes":["list"],"git_repo":{"renamed":[["a.txt","c.txt"]],"conflicts":{"c.txt":["b","o","t"]}}"#,
        r#""modes":["list"],"git_repo":{"unknown":1}"#,
    ] {
        assert!(ls(bad).is_err(), "{bad}");
    }

    let kb_plugin = "{\"plugin\":{\"disable\":\"strata.git-status\"}}\n{\"key\":\"Escape\"}\n";
    assert!(
        load_ex(
            d,
            r#""modes":["list"],"known_bug":"i-1","known_bug_step":2"#,
            kb_plugin
        )
        .is_err()
    );
}

pub(crate) fn quality_rubric_and_harness_scheduling() {
    let dir = tempfile::tempdir().expect("tmp");
    let load_q = |q: &str| {
        let extra = format!(r#""modes":["columns"],"quality":{q}"#);
        load_ex(dir.path(), &extra, "{\"key\":\"Escape\"}\n")
            .map(|s| s.header.quality.map(|q| check_quality(&q)))
    };
    for ([i, c, r, d], score) in [([1, 1, 1, 1], 0), ([3, 3, 3, 3], 25), ([5, 5, 5, 5], 100)] {
        let mk = |s: u8| {
            format!(
                r#"{{"impact":{i},"coverage":{c},"criticality":{r},"diagnostic":{d},"score":{s},"note":"w"}}"#
            )
        };
        let ok = Quality {
            impact: i,
            coverage: c,
            criticality: r,
            diagnostic: d,
            score,
            note: "w".into(),
        };
        assert_eq!(load_q(&mk(score)), Ok(Some(Ok(ok))));
        let err = load_q(&mk(score + 1)).expect_err("bad");
        assert!(err.contains(&format!("quality score is {score} ")), "{err}");
    }
    for bad in [
        r#"{"impact":0,"coverage":3,"criticality":3,"diagnostic":3,"score":25,"note":"x"}"#,
        r#"{"impact":3,"coverage":3,"criticality":3,"diagnostic":3,"score":25,"note":"a\u2028b"}"#,
        r#"{"impact":3,"coverage":3,"criticality":3,"diagnostic":3,"score":25,"note":"x","extra":1}"#,
    ] {
        assert!(!matches!(load_q(bad), Ok(Some(Ok(_)))), "{bad}");
    }

    let mk = |name: &str, cost: Option<f64>, exclusive: bool| harness::Test {
        name: name.into(),
        group: name.split_once('/').map(|(g, _)| g.into()),
        ignored: None,
        skip: None,
        cost,
        exclusive,
        plan: None,
        run: Box::new(|| harness::Outcome::Passed(None)),
    };
    let mut tests = vec![
        mk("ab/list", Some(3.0), false),
        mk("a/columns", Some(1.0), false),
        mk("unit", None, false),
        mk("a/list", Some(3.0), true),
        mk("b/columns", None, true),
    ];
    tests.sort_by(harness::starts_before);
    let order: Vec<&str> = tests.iter().map(|t| t.name.as_str()).collect();
    assert_eq!(
        order,
        ["b/columns", "unit", "a/list", "ab/list", "a/columns"]
    );
    assert_eq!(harness::next_to_start(&tests, false), Some(0));
    assert_eq!(harness::next_to_start(&tests, true), Some(1));
    assert_eq!(harness::next_to_start(&tests[2..3], true), None);

    let parse = |args: &[&str]| harness::Arguments::parse(args.iter().map(|&s| s.to_owned()));
    for (args, exp) in [
        (&["--exact", "a"][..], &["a/list", "a/columns"][..]),
        (&["a"], &["a/list", "ab/list", "a/columns"]),
        (
            &["--exact", "--skip", "a"],
            &["b/columns", "unit", "ab/list"],
        ),
        (&["--skip-exact", "a"], &["b/columns", "unit", "ab/list"]),
    ] {
        let a = parse(args).expect("parse");
        let got: Vec<&str> = tests
            .iter()
            .filter(|t| a.selects(t))
            .map(|t| t.name.as_str())
            .collect();
        assert_eq!(got, exp, "{args:?}");
    }
    for bad in [
        &["--bogus"][..],
        &["--test-threads", "0"],
        &["--format", "json"],
    ] {
        assert!(parse(bad).is_err());
    }
}
