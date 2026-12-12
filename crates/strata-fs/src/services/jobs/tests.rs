// SPDX-License-Identifier: MIT

use std::{
    cell::{Cell, RefCell},
    ffi::OsString,
    path::{Path, PathBuf},
    rc::Rc,
};

use crate::model::{
    ActionDefinition, ArgumentToken, ErrorPolicy, ExecutionMode, InterpreterFamily,
};
use crate::services::actions::{ActionAvailability, ActionHandle, ActionProgram};

use super::*;

#[derive(Clone, Copy)]
enum Behavior {
    Exit(i32),
    Scripted,
    Held,
    Mixed,
}

type Recorded = (Vec<PathBuf>, Option<(usize, usize)>);

struct FakeRunner {
    behavior: Behavior,
    recorded: RefCell<Vec<Recorded>>,
    pending: RefCell<Vec<ActionEventSink>>,
    cancels: Rc<Cell<usize>>,
    calls: Cell<usize>,
}

impl FakeRunner {
    fn new(behavior: Behavior) -> Rc<Self> {
        Rc::new(Self {
            behavior,
            recorded: RefCell::new(vec![]),
            pending: RefCell::new(vec![]),
            cancels: Rc::new(Cell::new(0)),
            calls: Cell::new(0),
        })
    }
    fn finish_held(&self, code: Option<i32>, signal: Option<i32>) {
        if let Some(sink) = self.pending.borrow_mut().pop() {
            sink(ActionRunEvent::Exited {
                code,
                signal,
                log: "held\n".into(),
            });
        }
    }
}

impl ActionRunner for FakeRunner {
    fn run(&self, req: &ActionRunRequest, sink: ActionEventSink) -> CancelHandle {
        self.recorded
            .borrow_mut()
            .push((req.inputs.clone(), req.position));
        let n = self.calls.get();
        self.calls.set(n + 1);
        match self.behavior {
            Behavior::Exit(c) => sink(ActionRunEvent::Exited {
                code: Some(c),
                signal: None,
                log: format!("exit {c}\n"),
            }),
            Behavior::Scripted => {
                sink(ActionRunEvent::Progress(ScriptProgress {
                    completed: 1,
                    total: Some(4),
                    message: Some("w".into()),
                }));
                sink(ActionRunEvent::Exited {
                    code: Some(0),
                    signal: None,
                    log: "done\n".into(),
                });
            }
            Behavior::Mixed => {
                sink(ActionRunEvent::Created("/tmp/out.png".into()));
                sink(ActionRunEvent::Created("rel.png".into()));
                let code = Some(if n == 0 { 2 } else { 0 });
                sink(ActionRunEvent::Exited {
                    code,
                    signal: None,
                    log: format!("item {n}\n"),
                });
            }
            Behavior::Held => self.pending.borrow_mut().push(sink),
        }
        let cancels = self.cancels.clone();
        Rc::new(move || cancels.set(cancels.get() + 1))
    }
}

fn handle(id: &str, mode: ExecutionMode, on_error: ErrorPolicy) -> Rc<ActionHandle> {
    let m = if mode == ExecutionMode::PerItem {
        "per-item"
    } else {
        "whole-selection"
    };
    let e = if on_error == ErrorPolicy::Continue {
        "continue"
    } else {
        "stop"
    };
    let def = ActionDefinition::parse(&format!(
        "schema_version = 1\nid = \"{id}\"\nname = \"{id}\"\n[when]\n[run]\nruntime = \"bash\"\nentrypoint = \"run.sh\"\nmode = \"{m}\"\non_error = \"{e}\"\n"
    )).expect("ok");
    let avail = ActionAvailability::Available(ActionProgram::Command {
        program: OsString::from("true"),
        arguments: vec![],
    });
    Rc::new(ActionHandle {
        definition: def,
        directory: PathBuf::from("/tmp/actions").join(id),
        availability: avail,
    })
}

fn mk(action: Rc<ActionHandle>, inputs: &[&str]) -> JobRequest {
    JobRequest {
        action,
        inputs: inputs.iter().map(PathBuf::from).collect(),
        parent: "/tmp/p".into(),
        source: InvocationSource::Selection,
    }
}
fn enq(
    svc: &JobService,
    id: &str,
    mode: ExecutionMode,
    err: ErrorPolicy,
    inputs: &[&str],
) -> JobId {
    svc.enqueue(mk(handle(id, mode, err), inputs)).expect("ok")
}
fn settle(svc: &JobService) {
    for _ in 0..64 {
        svc.pump();
    }
}

#[test]
fn concurrency_queueing_cancellation_dismissal_and_history_bounds() {
    let runner = FakeRunner::new(Behavior::Held);
    let svc = JobService::new(runner.clone());
    let notes = Rc::new(Cell::new(0));
    let c = notes.clone();
    let _obs = svc.observe(Rc::new(move || c.set(c.get() + 1)));

    let (w, cont) = (ExecutionMode::WholeSelection, ErrorPolicy::Continue);
    let ids = ["a1", "a2", "a3", "a4"].map(|id| enq(&svc, id, w, cont, &["/tmp/a"]));
    assert!(notes.get() >= 4);
    svc.pump();
    assert_eq!(svc.running_count(), MAX_CONCURRENT_JOBS);
    assert_eq!(svc.queued_count(), 2);
    assert_eq!(runner.recorded.borrow().len(), MAX_CONCURRENT_JOBS);

    assert!(svc.cancel(ids[3]) && !svc.cancel(ids[3]));
    assert_eq!(
        svc.snapshot_of(ids[3]).expect("ok").status,
        JobStatus::Cancelled
    );
    runner.finish_held(Some(0), None);
    settle(&svc);
    assert_eq!((runner.recorded.borrow().len(), svc.queued_count()), (3, 0));
    let snap = svc.snapshot();
    assert!(snap[0].is_active() && snap.last().expect("ok").status.is_finished());
    assert!(!svc.dismiss(ids[0]) && svc.dismiss(ids[3]) && svc.snapshot_of(ids[3]).is_none());
    assert!(svc.clear_finished() && !svc.clear_finished() && svc.snapshot_of(ids[0]).is_some());

    // Running cancel occupies slot until exit and stops further per-item inputs.
    let cr = FakeRunner::new(Behavior::Held);
    let cs = JobService::new(cr.clone());
    let cid = enq(
        &cs,
        "c1",
        ExecutionMode::PerItem,
        cont,
        &["/tmp/a.png", "/tmp/b.png"],
    );
    cs.pump();
    assert!(cs.cancel(cid));
    assert_eq!(cr.cancels.get(), 1);
    assert_eq!(cs.running_count(), 1);
    assert_eq!(
        cs.snapshot_of(cid).expect("ok").status,
        JobStatus::Cancelling
    );
    cs.pump();
    assert_eq!(cs.running_count(), 1);
    cr.finish_held(None, Some(15));
    settle(&cs);
    assert_eq!(
        cs.snapshot_of(cid).expect("ok").status,
        JobStatus::Cancelled
    );
    assert_eq!(cr.recorded.borrow().len(), 1);

    // Bounded history evicts oldest finished jobs.
    let hs = JobService::new(FakeRunner::new(Behavior::Exit(0)));
    let hids: Vec<_> = (0..MAX_HISTORY + 4)
        .map(|i| enq(&hs, &format!("h{i}"), w, cont, &["/tmp/a"]))
        .collect();
    settle(&hs);
    assert_eq!(
        (hs.running_count(), hs.queued_count(), hs.finished_count()),
        (0, 0, MAX_HISTORY)
    );
    assert!(
        hs.snapshot_of(hids[0]).is_none() && hs.snapshot_of(*hids.last().expect("ok")).is_some()
    );
}

#[test]
fn modes_error_policies_progress_logs_and_validation() {
    let (per, whole) = (ExecutionMode::PerItem, ExecutionMode::WholeSelection);
    let (cont, stop) = (ErrorPolicy::Continue, ErrorPolicy::Stop);

    let per_r = FakeRunner::new(Behavior::Scripted);
    let per_s = JobService::new(per_r.clone());
    let pid = enq(&per_s, "p1", per, cont, &["/tmp/a", "/tmp/b", "/tmp/c"]);
    settle(&per_s);
    assert_eq!(per_r.recorded.borrow().len(), 3);
    assert_eq!(
        per_r.recorded.borrow()[1],
        (vec![PathBuf::from("/tmp/b")], Some((2, 3)))
    );
    let ps = per_s.snapshot_of(pid).expect("ok");
    assert_eq!(
        (
            ps.status,
            ps.progress.succeeded_items,
            ps.progress.total_items
        ),
        (JobStatus::Succeeded, 3, 3)
    );

    let wr = FakeRunner::new(Behavior::Exit(0));
    let ws = JobService::new(wr.clone());
    enq(&ws, "w1", whole, cont, &["/tmp/a", "/tmp/b"]);
    settle(&ws);
    assert_eq!(
        wr.recorded.borrow().as_slice(),
        [(vec!["/tmp/a".into(), "/tmp/b".into()], None)]
    );

    let sr = FakeRunner::new(Behavior::Exit(1));
    let ss = JobService::new(sr.clone());
    let sid = enq(&ss, "e2", per, stop, &["/tmp/a", "/tmp/b", "/tmp/c"]);
    settle(&ss);
    assert_eq!(sr.recorded.borrow().len(), 1);
    assert_eq!(ss.snapshot_of(sid).expect("ok").progress.completed_items, 1);

    let ms = JobService::new(FakeRunner::new(Behavior::Mixed));
    let mid = enq(&ms, "m1", per, cont, &["/tmp/a", "/tmp/b"]);
    settle(&ms);
    let snap = ms.snapshot_of(mid).expect("ok");
    assert_eq!(snap.status, JobStatus::Failed);
    assert_eq!(
        (snap.progress.succeeded_items, snap.progress.failed_items),
        (1, 1)
    );
    assert_eq!(
        (snap.log.as_str(), snap.created.len()),
        ("item 0\nitem 1\n", 2)
    );
    assert!(
        snap.message
            .as_deref()
            .is_some_and(|m| m.contains("status 2"))
    );

    for (tot, done, sc, mode, exp) in [
        (4, 1, None, per, Some(0.25)),
        (4, 1, Some((2, 4)), per, Some(0.375)),
        (1, 0, None, whole, None),
        (1, 0, Some((3, 10)), whole, Some(0.3)),
        (1, 0, Some((5, 0)), whole, None),
    ] {
        let script = sc.map(|(completed, t)| ScriptProgress {
            completed,
            total: Some(t),
            message: None,
        });
        let p = JobProgress {
            total_items: tot,
            completed_items: done,
            script,
            ..Default::default()
        };
        assert_eq!(p.fraction(mode), exp);
    }

    let mut log = BoundedLog::default();
    log.push("first\n");
    for i in 0..MAX_LOG_BYTES {
        log.push(&format!("line {i}\n"));
    }
    assert!(log.text().len() <= MAX_LOG_BYTES && log.truncated());
    assert!(!log.text().starts_with("first") && log.text().ends_with("line 65535\n"));
    let giant = BoundedLog::from_text(&"x".repeat(MAX_LOG_BYTES * 2));
    assert!(giant.text().len() <= MAX_LOG_BYTES && giant.truncated());

    let act = handle("v1", whole, cont);
    assert_eq!(
        ws.enqueue(mk(act.clone(), &[])),
        Err(JobEnqueueError::EmptySelection)
    );
    assert_eq!(
        ws.enqueue(mk(act.clone(), &["rel.txt"])),
        Err(JobEnqueueError::NotAbsolute("rel.txt".into()))
    );
    let mut un = (*act).clone();
    un.availability = ActionAvailability::Unavailable {
        reason: "missing".into(),
    };
    assert!(matches!(
        ws.enqueue(mk(Rc::new(un), &["/tmp/a"])),
        Err(JobEnqueueError::Unavailable(_))
    ));
    let cmd = ActionProgram::Command {
        program: "true".into(),
        arguments: vec![ArgumentToken::Paths],
    };
    assert_eq!(
        expand_command_arguments(&cmd, &["/tmp/a".into()], Path::new("/tmp")),
        Ok(vec!["/tmp/a".into()])
    );
    assert!(expand_command_arguments(&cmd, &["a".into()], Path::new("/tmp")).is_err());
    let sc = ActionProgram::Script {
        interpreter: "bash".into(),
        interpreter_arguments: vec![],
        script: "/tmp/r.sh".into(),
        family: InterpreterFamily::Shell,
    };
    assert_eq!(
        expand_command_arguments(&sc, &["/tmp/a".into()], Path::new("/tmp")),
        Ok(vec![])
    );
}

#[test]
fn per_item_redispatch_does_not_starve_queued_job() {
    let runner = FakeRunner::new(Behavior::Held);
    let svc = JobService::new(runner.clone());
    let (per, whole) = (ExecutionMode::PerItem, ExecutionMode::WholeSelection);
    let (cont, stop) = (ErrorPolicy::Continue, ErrorPolicy::Stop);

    enq(&svc, "j1", per, cont, &["/tmp/a", "/tmp/b"]);
    enq(&svc, "j2", whole, stop, &["/tmp/c", "/tmp/d"]);
    enq(&svc, "j3", per, cont, &["/tmp/e", "/tmp/f"]);

    svc.pump();
    assert_eq!((svc.running_count(), svc.queued_count()), (2, 1));
    assert_eq!(runner.recorded.borrow().len(), 2);

    // Finish j1 item 1 and j2; the next single pump must advance j1 to item 2 and start j3.
    runner.finish_held(Some(0), None);
    runner.finish_held(Some(0), None);
    svc.pump();

    assert_eq!((svc.running_count(), svc.queued_count()), (2, 0));
    assert_eq!(
        &runner.recorded.borrow()[2..],
        &[
            (vec![PathBuf::from("/tmp/b")], Some((2, 2))),
            (vec![PathBuf::from("/tmp/e")], Some((1, 2))),
        ]
    );
}
