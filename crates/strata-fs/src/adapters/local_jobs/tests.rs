// SPDX-License-Identifier: MIT

use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    rc::Rc,
    sync::mpsc,
    time::{Duration, Instant},
};

use super::*;
use crate::{
    adapters::local_actions::LocalActionStore,
    model::{ActionDefinition, ActionRuntime, ArgumentToken, ExecutionMode},
    services::{
        ActionEventSink, ActionHandle, ActionRunEvent, ActionRunRequest, ActionRunner,
        ActionScript, ActionWriteRequest, CancelHandle, InvocationSource, JobRequest, JobService,
        JobStatus,
        actions::{ActionStore, ActionStoreError},
    },
};

mod examples;

const EVENT_TIMEOUT: Duration = Duration::from_secs(10);

struct Fixture {
    _dir: tempfile::TempDir,
    root: PathBuf,
    store: std::sync::Arc<LocalActionStore>,
    runner: Rc<LocalActionRunner>,
}

impl Fixture {
    fn new() -> Self {
        let dir = tempfile::tempdir().expect("fixture");
        let root = dir.path().to_path_buf();
        Self {
            store: LocalActionStore::at(root.join("actions")),
            runner: LocalActionRunner::at(root.join("runtime")),
            _dir: dir,
            root,
        }
    }
    fn path(&self) -> &Path {
        &self.root
    }
    fn py(&self, id: &str, body: &str) -> Rc<ActionHandle> {
        self.script(
            id,
            ActionRuntime::Python,
            body,
            ExecutionMode::WholeSelection,
        )
    }
    fn bash(&self, id: &str, body: &str) -> Rc<ActionHandle> {
        self.script(id, ActionRuntime::Bash, body, ExecutionMode::WholeSelection)
    }
    fn script(
        &self,
        id: &str,
        rt: ActionRuntime,
        body: &str,
        mode: ExecutionMode,
    ) -> Rc<ActionHandle> {
        let (name, file) = if rt == ActionRuntime::Python {
            ("python", "main.py")
        } else {
            ("bash", "run.sh")
        };
        self.register(
            id,
            &format!("runtime = \"{name}\"\nentrypoint = \"{file}\"\n"),
            Some((file, body)),
            mode,
        )
    }
    fn command(&self, id: &str, program: &str, args: &[ArgumentToken]) -> Rc<ActionHandle> {
        let rendered = args
            .iter()
            .map(|t| match t {
                ArgumentToken::Literal(v) => format!("\"{v}\""),
                ArgumentToken::Path => "\"{path}\"".into(),
                ArgumentToken::Paths => "\"{paths}\"".into(),
                ArgumentToken::Parent => "\"{parent}\"".into(),
            })
            .collect::<Vec<_>>()
            .join(", ");
        self.register(
            id,
            &format!("runtime = \"command\"\nprogram = \"{program}\"\nargs = [{rendered}]\n"),
            None,
            ExecutionMode::WholeSelection,
        )
    }
    fn register(
        &self,
        id: &str,
        run_toml: &str,
        script: Option<(&str, &str)>,
        mode: ExecutionMode,
    ) -> Rc<ActionHandle> {
        let m = if mode == ExecutionMode::PerItem {
            "per-item"
        } else {
            "whole-selection"
        };
        let definition = ActionDefinition::parse(&format!(
            "schema_version = 1\nid = \"{id}\"\nname = \"Test\"\n\n[when]\n\n[run]\n{run_toml}mode = \"{m}\"\non_error = \"continue\"\n"
        )).expect("def");
        let req = ActionWriteRequest {
            definition,
            script: script.map(|(f, c)| ActionScript {
                file_name: f.into(),
                contents: c.into(),
            }),
        };
        match self.store.create(&req) {
            Err(ActionStoreError::AlreadyExists(_)) => self.store.write(&req),
            res => res,
        }
        .expect("write");
        Rc::new(
            self.store
                .locate(self.store.load())
                .get(id)
                .cloned()
                .expect("loads"),
        )
    }
    fn run(&self, action: Rc<ActionHandle>, inputs: &[PathBuf]) -> Outcome {
        run(&self.runner, request(action, inputs, self.path()))
    }
}

struct Outcome(Vec<ActionRunEvent>);
impl Outcome {
    fn ended(&self) -> (Option<i32>, Option<i32>, String) {
        for e in &self.0 {
            match e {
                ActionRunEvent::Exited { code, signal, log } => {
                    return (*code, *signal, log.clone());
                }
                ActionRunEvent::Failed(msg) => panic!("runner failed: {msg}"),
                _ => {}
            }
        }
        panic!("never finished: {:?}", self.0);
    }
    fn created(&self) -> Vec<PathBuf> {
        self.0
            .iter()
            .filter_map(|e| match e {
                ActionRunEvent::Created(p) => Some(p.clone()),
                _ => None,
            })
            .collect()
    }
}

fn request(action: Rc<ActionHandle>, inputs: &[PathBuf], parent: &Path) -> ActionRunRequest {
    ActionRunRequest {
        action,
        inputs: inputs.to_vec(),
        parent: parent.to_path_buf(),
        source: InvocationSource::Selection,
        position: None,
    }
}

fn channel_sink() -> (ActionEventSink, mpsc::Receiver<ActionRunEvent>) {
    let (tx, rx) = mpsc::channel();
    (
        std::sync::Arc::new(move |e| {
            let _ = tx.send(e);
        }),
        rx,
    )
}

fn run(runner: &Rc<LocalActionRunner>, req: ActionRunRequest) -> Outcome {
    let (sink, rx) = channel_sink();
    let _cancel = runner.run(&req, sink);
    collect_until_end(rx)
}

fn collect_until_end(rx: mpsc::Receiver<ActionRunEvent>) -> Outcome {
    let deadline = Instant::now() + EVENT_TIMEOUT;
    let mut events = Vec::new();
    while Instant::now() < deadline {
        match rx.recv_timeout(Duration::from_millis(250)) {
            Ok(e) => {
                let done = matches!(e, ActionRunEvent::Exited { .. } | ActionRunEvent::Failed(_));
                events.push(e);
                if done {
                    break;
                }
            }
            Err(mpsc::RecvTimeoutError::Timeout) => continue,
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }
    }
    Outcome(events)
}

#[test]
fn script_command_execution_shell_safety_cancellation_and_descendant_exit() {
    use std::os::unix::ffi::OsStringExt;
    let f = Fixture::new();

    // Bash stdout/env/cleanup, non-zero exit + stderr, and cancellation.
    let hello = f.bash("hello", "#!/bin/bash\necho \"hello $STRATA_ACTION_ID\"\n");
    if hello.is_available() {
        let (code, sig, log) = f.run(hello, &[]).ended();
        assert!(code == Some(0) && sig.is_none() && log.contains("hello hello"));
        assert!(
            !f.path()
                .join("runtime/actions")
                .read_dir()
                .expect("d")
                .any(|e| e.expect("e").path().is_dir())
        );
        let (code, _, log) = f
            .run(f.bash("fails", "#!/bin/bash\necho bad >&2\nexit 3\n"), &[])
            .ended();
        assert!(code == Some(3) && log.contains("bad"));

        let sleepy = f.bash(
            "sleepy",
            "#!/bin/bash\necho started\nsleep 30\necho never\n",
        );
        let (sink, rx) = channel_sink();
        let cancel: CancelHandle = f.runner.run(&request(sleepy, &[], f.path()), sink);
        let deadline = Instant::now() + EVENT_TIMEOUT;
        while Instant::now() < deadline {
            if let Ok(ActionRunEvent::LogTail(t)) = rx.recv_timeout(Duration::from_millis(200))
                && t.contains("started")
            {
                break;
            }
        }
        cancel();
        let (_, sig, log) = collect_until_end(rx).ended();
        assert!(sig.is_some() && !log.contains("never"));
    }

    // Python non-UTF-8 paths, progress/output, no-shell command safety, log bounding, & detached descendant exit.
    let created = f.path().join("out.txt");
    let py = f.py(
        "py",
        &format!(
            "#!/usr/bin/env python3\nfrom strata_actions import context\nctx = context()\n\
         print(repr(ctx.paths[0].encode('utf-8', 'surrogateescape')))\n\
         ctx.progress(2, 5, 'half')\nctx.output({})\nctx.output('relative.txt')\n",
            serde_json::to_string(&created.display().to_string()).expect("json")
        ),
    );
    if py.is_available() {
        let awkward = f
            .path()
            .join(OsString::from_vec(b"na\xffme space.png".to_vec()));
        fs::write(&awkward, b"x").expect("w");
        let out = f.run(py, &[awkward]);
        let (code, _, log) = out.ended();
        assert!(
            code == Some(0)
                && log.contains("na\\xffme space.png")
                && out.created() == vec![created]
        );
        assert!(
            out.0
                .iter()
                .any(|e| matches!(e, ActionRunEvent::Progress(_)))
        );

        let printer = f.path().join("argv.py");
        fs::write(&printer, "import sys\nprint('|'.join(sys.argv[1:]))\n").expect("w");
        let cmd = f.command(
            "argv",
            "python3",
            &[
                ArgumentToken::Literal(printer.display().to_string()),
                ArgumentToken::Literal("--flag".into()),
                ArgumentToken::Paths,
            ],
        );
        let shell_chars = f.path().join("$(touch pwned); rm -rf");
        let (code, _, log) = f.run(cmd, std::slice::from_ref(&shell_chars)).ended();
        assert!(
            code == Some(0)
                && log.trim_end() == format!("--flag|{}", shell_chars.display())
                && !f.path().join("pwned").exists()
        );

        let noisy = f.py(
            "noisy",
            "import sys\nsys.stdout.write('x' * 262144 + 'END')\nsys.stderr.write('tail')\n",
        );
        let (_, _, log) = f.run(noisy, &[]).ended();
        assert!(
            log.len() <= LIVE_LOG_BYTES + "…\n".len()
                && log.contains("END")
                && log.contains("tail")
        );

        let pid_file = f.path().join("desc.pid");
        let leader = f.py("desc", &format!("import subprocess, sys\nfrom pathlib import Path\nc = subprocess.Popen([sys.executable, '-c', 'import time; time.sleep(60)'])\nPath({}).write_text(str(c.pid))\nprint('done', flush=True)\n", serde_json::to_string(&pid_file).expect("j")));
        let started = Instant::now();
        let (code, _, log) = f.run(leader, &[]).ended();
        if let Ok(pid) = fs::read_to_string(&pid_file)
            && let Some(pid) = Pid::from_raw(pid.parse().expect("p"))
        {
            let _ = kill_process(pid, Signal::KILL);
        }
        assert!(
            code == Some(0) && log.contains("done") && started.elapsed() < Duration::from_secs(3)
        );
    }

    // Unavailable program & missing cwd fail cleanly.
    let f2 = Fixture::new();
    let missing = f2.command("missing", "definitely-not-a-real-program-xyz", &[]);
    assert!(
        !missing.is_available()
            && matches!(
                f2.run(missing, &[]).0.first(),
                Some(ActionRunEvent::Failed(_))
            )
    );
    let cwd = f2.command("cwd", "true", &[]);
    assert!(matches!(
        run(&f2.runner, request(cwd, &[], &f2.path().join("gone")))
            .0
            .last(),
        Some(ActionRunEvent::Failed(_))
    ));
}

#[test]
fn setup_failure_progress_parsing_and_private_scratch_safety() {
    // Setup failure releases job slot for subsequent queued jobs.
    let f = Fixture::new();
    let action = f.command("setup", "true", &[]);
    let service = JobService::new(f.runner.clone());
    let enqueue = |a, inputs| {
        service
            .enqueue(JobRequest {
                action: a,
                inputs,
                parent: f.path().to_owned(),
                source: InvocationSource::Selection,
            })
            .expect("enq")
    };
    let failed = enqueue(
        action.clone(),
        vec![PathBuf::from(format!("/{}", "x".repeat(1024))); 4096],
    );
    let ok = enqueue(action, vec![f.path().join("in")]);
    let deadline = Instant::now() + EVENT_TIMEOUT;
    while service.finished_count() < 2 && Instant::now() < deadline {
        service.pump();
        thread::sleep(Duration::from_millis(10));
    }
    let r = service.snapshot_of(failed).expect("f");
    assert!(
        r.status == JobStatus::Failed
            && r.message
                .as_deref()
                .is_some_and(|m| m.contains("Too many selected paths"))
    );
    assert!(
        service.snapshot_of(ok).expect("ok").status == JobStatus::Succeeded
            && service.running_count() == 0
    );

    // Progress parsing rejects malformed/relative lines & accepts valid progress/output.
    for bad in [
        "",
        "not json",
        r#"{"event":"progress","processed":-1}"#,
        r#"{"event":"output","path":"relative"}"#,
    ] {
        assert!(parse_progress_line(bad).is_none(), "{bad}");
    }
    assert!(
        matches!(parse_progress_line(r#"{"event":"progress","processed":1,"total":2,"message":"go"}"#), Some(ActionRunEvent::Progress(p)) if p.completed == 1 && p.total == Some(2))
    );
    assert!(
        matches!(parse_progress_line(r#"{"event":"output","path":"/tmp/out.png"}"#), Some(ActionRunEvent::Created(p)) if p == Path::new("/tmp/out.png"))
    );

    // Private 0o700 scratch dir rejects symlinks/regular files and prepares off UI thread.
    let linked = tempfile::tempdir().expect("l");
    let elsewhere = linked.path().join("elsewhere");
    fs::create_dir(&elsewhere).expect("d");
    std::os::unix::fs::symlink(&elsewhere, linked.path().join("actions")).expect("s");
    assert!(
        create_run_directory(linked.path()).is_err()
            && elsewhere.read_dir().expect("d").next().is_none()
    );

    let regular = tempfile::tempdir().expect("r");
    fs::write(regular.path().join("actions"), b"file").expect("f");
    assert!(create_run_directory(regular.path()).is_err());

    let priv_dir = tempfile::tempdir().expect("p");
    let first = create_run_directory(priv_dir.path()).expect("1");
    assert!(
        fs::metadata(&first).expect("m").permissions().mode() & 0o777 == 0o700
            && create_run_directory(priv_dir.path()).expect("2") != first
    );

    let out = std::thread::spawn(move || {
        let f = Fixture::new();
        let a = f.bash("h", "#!/bin/bash\necho ok\n");
        if !a.is_available() {
            return None;
        }
        fs::create_dir_all(f.path().join("runtime")).expect("rt");
        fs::write(f.path().join("runtime/actions"), b"").expect("w");
        crate::util::ui_thread::mark();
        Some(f.run(a, &[]))
    })
    .join()
    .expect("join");
    if let Some(out) = out {
        assert!(
            matches!(out.0.as_slice(), [ActionRunEvent::Failed(m)] if m.contains("private working directory"))
        );
    }
}
