// SPDX-License-Identifier: MIT

use super::*;
use crate::services::WatchRequest;

type LateWatch = (Location, WatchCallback, Rc<dyn Fn(Watching)>);

struct LateMonitorSource {
    answer: Rc<dyn Fn(RequestId) -> Vec<DirectoryEvent>>,
    local_watch: bool,
    gap_answer: RefCell<StampAnswer>,
    watches: RefCell<Vec<LateWatch>>,
    loads: RefCell<Vec<Location>>,
    probes: Cell<usize>,
}

fn fin(request_id: RequestId, truncated: bool) -> DirectoryEvent {
    DirectoryEvent::Finished {
        request_id,
        truncated,
        can_trash: None,
        can_delete: None,
    }
}

fn stamp_at(changed: i64, read_at: Duration) -> DirectoryStamp {
    DirectoryStamp {
        modified: (changed, 0),
        changed: Some((changed, 0)),
        read_at: std::time::UNIX_EPOCH + read_at,
        ..identified_stamp(folder_identity(1, 1))
    }
}

impl LateMonitorSource {
    fn new(baseline: DirectoryStamp) -> Self {
        let gap = StampAnswer::Stamp(Box::new(baseline.clone()));
        Self {
            answer: Rc::new(move |id| {
                vec![
                    DirectoryEvent::Stamp {
                        request_id: id,
                        stamp: Box::new(baseline.clone()),
                    },
                    fin(id, false),
                ]
            }),
            local_watch: false,
            gap_answer: RefCell::new(gap),
            watches: RefCell::default(),
            loads: RefCell::default(),
            probes: Cell::new(0),
        }
    }

    fn answering(answer: fn(RequestId) -> Vec<DirectoryEvent>, local_watch: bool) -> Self {
        Self {
            answer: Rc::new(answer),
            local_watch,
            gap_answer: RefCell::new(StampAnswer::Unsupported),
            watches: RefCell::default(),
            loads: RefCell::default(),
            probes: Cell::new(0),
        }
    }

    fn watch_of(&self, l: &Location) -> LateWatch {
        self.watches
            .borrow()
            .iter()
            .find(|(w, _, _)| w == l)
            .cloned()
            .expect("ok")
    }

    fn loads_of(&self, l: &Location) -> usize {
        self.loads.borrow().iter().filter(|x| *x == l).count()
    }
}

impl FileSource for LateMonitorSource {
    fn validate_location(&self, _: &Location) -> Result<(), LocationValidationError> {
        Ok(())
    }
    fn enumerate(&self, req: DirectoryRequest, emit: DirectoryEmit) -> LoadHandle {
        self.loads.borrow_mut().push(req.location);
        for ev in (self.answer)(req.id) {
            emit(ev);
        }
        LoadHandle::new(|| {})
    }
    fn start_watch(
        &self,
        req: WatchRequest,
        notify: WatchCallback,
        report: Rc<dyn Fn(Watching)>,
    ) -> LoadHandle {
        if self.local_watch {
            crate::adapters::LocalFileSource.start_watch(req, notify, report)
        } else {
            self.watches
                .borrow_mut()
                .push((req.location, notify, report));
            LoadHandle::new(|| {})
        }
    }
    fn probe_stamp(&self, _: Location, emit: Rc<dyn Fn(StampAnswer)>) -> LoadHandle {
        self.probes.set(self.probes.get() + 1);
        emit(self.gap_answer.borrow().clone());
        LoadHandle::new(|| {})
    }
}

#[test]
fn monitor_lifecycle_live_gating_gap_probes_and_answer_ordering() {
    let _serial = lock_async();

    // 1. Recent navigation installs a monitor.
    let browser = Browser::new(Rc::new(LateMonitorSource::answering(
        |id| vec![fin(id, false)],
        true,
    )));
    browser.navigate(uri("recent:///"));
    assert_eq!(
        (
            browser.monitors.borrow().len(),
            browser.column_snapshot(0).expect("ok").count
        ),
        (1, 0)
    );

    // 2. Column counts as monitored only once Watching::Live is reported.
    let (parent, child) = (loc("/fixture"), loc("/fixture/child"));
    for watching in [None, Some(Watching::Unavailable), Some(Watching::Live)] {
        let source = Rc::new(LateMonitorSource::new(stamp_at(
            100,
            Duration::from_secs(1_000),
        )));
        let browser = Browser::new(source.clone());
        browser.navigate(parent.clone());
        browser.show_child(0, child.clone());
        source.watch_of(&child).2(Watching::Live);
        if let Some(w) = watching {
            source.watch_of(&parent).2(w);
        }
        let mon = watching == Some(Watching::Live);
        let events = observe_events(&browser);
        browser.refresh_after_cancellation(&HashSet::from([parent.clone()]));
        let (refreshed, reqs) = (source.loads_of(&parent) - 1, source.watches.borrow().len());
        source.watch_of(&child).1(DirectoryChange::Remove(child.clone()));
        assert_eq!(browser.column_has_monitor(0), mon, "{watching:?}");
        assert_eq!((refreshed, reqs), (usize::from(!mon), 2), "{watching:?}");
        assert_eq!(
            count_ev!(events, BrowserEvent::Reset),
            usize::from(!mon),
            "{watching:?}"
        );
    }

    // 3. Gap between load stamp and Watching::Live probes once and relists when moved/coarse/missing.
    let settled = stamp_at(100, Duration::from_secs(1_000));
    let coarse = DirectoryStamp {
        coarse_window: Some(Duration::from_secs(2)),
        ..stamp_at(100, Duration::from_millis(101_500))
    };
    let s_ans = |s: DirectoryStamp| StampAnswer::Stamp(Box::new(s));
    for (row, base, ans, relist) in [
        ("unchanged", settled.clone(), s_ans(settled.clone()), false),
        (
            "moved",
            settled.clone(),
            s_ans(stamp_at(200, Duration::from_secs(1_000))),
            true,
        ),
        ("coarse", coarse.clone(), s_ans(coarse), true),
        ("missing", settled.clone(), StampAnswer::Missing, true),
        ("unreachable", settled, StampAnswer::Unreachable, false),
    ] {
        let folder = loc("/fixture");
        let source = Rc::new(LateMonitorSource::new(base));
        source.gap_answer.replace(ans);
        let browser = Browser::new(source.clone());
        browser.navigate(folder.clone());
        let events = observe_events(&browser);
        source.watch_of(&folder).2(Watching::Live);
        assert_eq!(source.probes.get(), 1, "{row}");
        assert_eq!(source.loads_of(&folder) - 1, usize::from(relist), "{row}");
        assert_eq!(
            count_ev!(events, BrowserEvent::ColumnRefreshing { depth: 0 }),
            usize::from(relist),
            "{row}"
        );
    }

    // 4. Monitor is requested only once the folder answers.
    type Answer = fn(RequestId) -> Vec<DirectoryEvent>;
    let answers: [(&str, Answer, usize); 3] = [
        (
            "stamped+trunc",
            |id| {
                vec![
                    DirectoryEvent::Stamp {
                        request_id: id,
                        stamp: Box::new(stamp_at(100, Duration::from_secs(1_000))),
                    },
                    fin(id, true),
                ]
            },
            1,
        ),
        ("empty", |id| vec![fin(id, false)], 1),
        ("trunc-no-answer", |id| vec![fin(id, true)], 0),
    ];
    for (row, ans, exp) in answers {
        let source = Rc::new(LateMonitorSource::answering(ans, false));
        let browser = Browser::new(source.clone());
        browser.navigate(loc("/fixture"));
        assert_eq!(source.watches.borrow().len(), exp, "{row}");
    }
}

#[test]
fn a_reload_on_another_mount_watches_the_folder_anew() {
    let _serial = lock_async();
    let folder = loc("/fixture");
    for (mount, watches) in [(1, 1), (2, 2)] {
        let loaded = Rc::new(Cell::new(1));
        let on = loaded.clone();
        let source = Rc::new(LateMonitorSource {
            answer: Rc::new(move |id| {
                let stamp = DirectoryStamp {
                    mount: Some(MountToken::Native(on.get())),
                    ..stamp_at(100, Duration::from_secs(1_000))
                };
                vec![
                    DirectoryEvent::Stamp {
                        request_id: id,
                        stamp: Box::new(stamp),
                    },
                    fin(id, false),
                ]
            }),
            ..LateMonitorSource::answering(|_| Vec::new(), false)
        });
        let browser = Browser::new(source.clone());
        browser.navigate(folder.clone());
        let first = source.watch_of(&folder);
        first.2(Watching::Live);

        loaded.set(mount);
        browser.refresh_all();
        first.2(Watching::Live);
        assert_eq!(source.watches.borrow().len(), watches, "mount {mount}");
        assert_eq!(browser.column_has_monitor(0), mount == 1, "mount {mount}");

        let latest = source.watches.borrow().last().cloned().expect("ok");
        latest.2(Watching::Live);
        assert!(browser.column_has_monitor(0), "mount {mount}");
    }
}
