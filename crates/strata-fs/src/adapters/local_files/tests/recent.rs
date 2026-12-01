// SPDX-License-Identifier: MIT

use super::*;

struct RecentFixtureSource {
    entries: RefCell<VecDeque<RecentEntryResolution>>,
    requests: Rc<RefCell<Vec<usize>>>,
    pending_after_first: bool,
    fail_open: bool,
    fail_read: bool,
}

impl RecentFixtureSource {
    fn of(
        entries: Vec<RecentEntryResolution>,
        pending_after_first: bool,
    ) -> (Self, Rc<RefCell<Vec<usize>>>) {
        let requests = Rc::new(RefCell::new(Vec::new()));
        let s = Self {
            entries: RefCell::new(entries.into_iter().collect()),
            requests: requests.clone(),
            pending_after_first,
            fail_open: false,
            fail_read: false,
        };
        (s, requests)
    }
    fn numbered(n: usize) -> Self {
        Self::of((0..n).map(|i| res(&format!("entry-{i}"))).collect(), false).0
    }
}

impl RecentEnumerationSource for RecentFixtureSource {
    fn open(&self, _: Instant) -> RecentEnumerationFuture<Result<(), RecentSourceError>> {
        let fail = self.fail_open;
        Box::pin(async move {
            if fail {
                Err(RecentSourceError::Failed("gone".into()))
            } else {
                Ok(())
            }
        })
    }
    fn next_batch(
        &self,
        batch_size: usize,
        _: bool,
        deadline: Instant,
    ) -> RecentEnumerationFuture<Result<Option<Vec<RecentEntryResolution>>, RecentSourceError>>
    {
        let n = {
            let mut r = self.requests.borrow_mut();
            r.push(batch_size);
            r.len()
        };
        if self.fail_read {
            return Box::pin(async { Err(RecentSourceError::Failed("read failed".into())) });
        }
        if Instant::now() >= deadline {
            return Box::pin(async { Err(RecentSourceError::TimedOut) });
        }
        if self.pending_after_first && n > 1 {
            return Box::pin(std::future::pending());
        }
        let items: Vec<_> = {
            let mut rem = self.entries.borrow_mut();
            (0..batch_size).filter_map(|_| rem.pop_front()).collect()
        };
        Box::pin(async move { Ok((!items.is_empty()).then_some(items)) })
    }
}

fn res(name: &str) -> RecentEntryResolution {
    let info = gio::FileInfo::new();
    info.set_name(name);
    info.set_display_name(name);
    info.set_file_type(gio::FileType::Regular);
    let mut e = entry_from_info(Location::local(format!("/fixture/{name}")), info);
    e.recent_unix_seconds = MetadataValue::Known(42);
    RecentEntryResolution::Entry(Box::new(e))
}

fn recent_req(batch_size: usize, max_entries: usize) -> DirectoryRequest {
    DirectoryRequest {
        batch_size,
        max_entries,
        time_budget: Duration::from_secs(5),
        ..directory_request(Location::uri("recent:///"))
    }
}

fn run_recent(req: DirectoryRequest, src: RecentFixtureSource) -> Vec<DirectoryEvent> {
    run_until(
        &serial(),
        |e| {
            matches!(
                e,
                DirectoryEvent::Finished { .. } | DirectoryEvent::Failed { .. }
            )
        },
        |emit| enumerate_recent_with_source(req, emit, Instant::now(), Box::new(src)),
    )
}

#[test]
fn recent_enumeration_and_removal_safety() {
    let names = |ev: &[DirectoryEvent]| {
        batched_entries(ev)
            .into_iter()
            .map(|e| e.display_name)
            .collect::<Vec<_>>()
    };

    // Enumeration skips stale/timed-out entries, enforces batch/entry/time caps, surfaces errors, and cancels cleanly.
    let (src, reqs) = RecentFixtureSource::of(
        vec![res("v1"), RecentEntryResolution::Stale, res("v2")],
        false,
    );
    let ev = run_recent(
        DirectoryRequest {
            include_metadata: true,
            ..recent_req(2, 10)
        },
        src,
    );
    assert_eq!(names(&ev), ["v1", "v2"]);
    assert_eq!(finished_flags(&ev), Some((false, None, None)));
    assert_eq!(reqs.borrow().as_slice(), &[2, 2, 2]);

    let capped = run_recent(recent_req(2, 3), RecentFixtureSource::numbered(5));
    assert!(
        batched_entries(&capped).len() == 3 && finished_flags(&capped).map(|f| f.0) == Some(true)
    );

    let mut open_fail = RecentFixtureSource::numbered(0);
    open_fail.fail_open = true;
    assert_eq!(
        failure_message(&run_recent(recent_req(2, 10), open_fail)),
        Some("gone")
    );
    let mut read_fail = RecentFixtureSource::numbered(0);
    read_fail.fail_read = true;
    assert_eq!(
        failure_message(&run_recent(recent_req(2, 10), read_fail)),
        Some("read failed")
    );

    let (to_src, _) = RecentFixtureSource::of(
        vec![res("before"), RecentEntryResolution::TimedOut, res("after")],
        false,
    );
    let to_ev = run_recent(recent_req(3, 10), to_src);
    assert!(
        names(&to_ev) == ["before", "after"] && finished_flags(&to_ev).map(|f| f.0) == Some(true)
    );

    let zero = run_enumerate(DirectoryRequest {
        time_budget: Duration::ZERO,
        ..recent_req(2, 10)
    });
    assert!(batched_entries(&zero).is_empty() && finished_flags(&zero) == Some((true, None, None)));

    // Cancellation & removal safety (retry, credential redaction, in-flight dedupe, real-file rejection).
    #[derive(Clone, Default)]
    struct FakeBackend {
        calls: Rc<RefCell<Vec<String>>>,
        outcomes: Rc<RefCell<HashMap<String, Result<(), String>>>>,
        hold: Rc<Cell<bool>>,
    }
    impl RecentRemovalBackend for FakeBackend {
        fn delete(&self, uri: &str) -> RecentEnumerationFuture<Result<(), String>> {
            self.calls.borrow_mut().push(uri.to_owned());
            let (hold, res) = (
                self.hold.clone(),
                self.outcomes.borrow().get(uri).cloned().unwrap_or(Ok(())),
            );
            Box::pin(async move {
                while hold.get() {
                    glib::timeout_future(Duration::from_millis(1)).await;
                }
                res
            })
        }
    }

    let _s = serial();
    let (csrc, _) = RecentFixtureSource::of(vec![res("first")], true);
    let events = Events::default();
    let handle = enumerate_recent_with_source(
        recent_req(1, 10),
        recorder(&events),
        Instant::now(),
        Box::new(csrc),
    );
    drain_until(|| batched_entries(&events.borrow()).len() == 1);
    drop(handle);
    while glib::MainContext::default().iteration(false) {}
    assert!(
        batched_entries(&events.borrow()).len() == 1
            && !events
                .borrow()
                .iter()
                .any(|e| matches!(e, DirectoryEvent::Finished { .. }))
    );

    let state = RecentRemovalState::new();
    let backend = Rc::new(FakeBackend::default());
    let run_rm = |uris: Vec<String>| {
        let b: Rc<dyn RecentRemovalBackend> = backend.clone();
        recent_remove_entries_with_backend(&state, &b, uris);
    };
    let settle = || drain_until(|| state.in_flight.borrow().is_empty());

    let secret_uri = "recent://alice:s3cret;domain=CORP@host.example/item?token=abc#frag";
    backend.outcomes.borrow_mut().insert(
        secret_uri.into(),
        Err("cannot reach sftp://alice:s3cret@host.example/item?token=abc#frag".into()),
    );
    let sec_logs = capture_logs(|| {
        run_rm(vec![secret_uri.into()]);
        settle();
    });
    let warn = crate::test_support::captured_event(&sec_logs, "failed to remove recent entry");
    assert!(
        warn.split_whitespace().next() == Some("WARN")
            && warn.contains("recent://host.example/item")
    );
    assert!(
        ["alice", "s3cret", "CORP", "token", "frag"]
            .iter()
            .all(|h| !sec_logs.contains(h))
    );
    backend.outcomes.borrow_mut().remove(secret_uri);
    run_rm(vec![secret_uri.into()]);
    settle();
    assert_eq!(
        backend
            .calls
            .borrow()
            .iter()
            .filter(|c| c.as_str() == secret_uri)
            .count(),
        2
    );

    backend.calls.borrow_mut().clear();
    backend.hold.set(true);
    run_rm(vec!["recent:///dup".into()]);
    drain_until(|| backend.calls.borrow().len() == 1);
    run_rm(vec!["recent:///dup".into()]);
    glib::MainContext::default().block_on(glib::timeout_future(Duration::from_millis(10)));
    assert_eq!(backend.calls.borrow().len(), 1);
    backend.hold.set(false);
    settle();

    backend.calls.borrow_mut().clear();
    let file = tempfile::NamedTempFile::new().expect("tmp");
    run_rm(vec![
        gio::File::for_path(file.path()).uri().to_string(),
        "smb://server/share/file".into(),
        "recent:///a".into(),
        "recent:///b".into(),
    ]);
    settle();
    assert!(file.path().exists() && backend.calls.borrow().len() == 2);
}
