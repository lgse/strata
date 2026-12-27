// SPDX-License-Identifier: MIT

use std::sync::Arc;

use std::cell::{Cell, RefCell};

use super::super::{PendingSort, SortFill, SortOrigin};
use super::*;
use crate::app::browser::tests::support::{
    PendingSource, count_ev, entry_at, loc, lock_async, observe_events, pump_until,
};
use crate::model::{EntryKind, FileEntry, SortKey, ViewPreferences};

struct Fixture {
    browser: Rc<Browser>,
    events: Rc<RefCell<Vec<BrowserEvent>>>,
}

impl Fixture {
    fn new(count: usize) -> Self {
        let browser = Browser::new(Rc::new(PendingSource));
        browser.navigate(loc("/fixture"));
        let req = browser.state.borrow().request_id_for_depth(0).expect("ok");
        {
            let mut s = browser.state.borrow_mut();
            s.install_snapshot(req, (0..count).map(entry).collect());
            s.finish(req, false, None, None);
            if let Some(last) = count.checked_sub(1) {
                s.select(0, last);
            }
        }
        let events = observe_events(&browser);
        Self { browser, events }
    }

    fn plan(&self, terminal: PublishTerminal) -> PublicationPlan {
        let s = self.browser.state.borrow();
        PublicationPlan {
            request_id: s.request_id_for_depth(0).expect("ok"),
            total: s.columns[0].entries.len(),
            focused: s.columns[0].selected,
            positions: s.selected_positions(0),
            take_focus: false,
            terminal,
        }
    }

    fn publish(&self) {
        self.browser.publish_staged(0, self.plan(sort_term(false)));
    }

    fn wait_done(&self) {
        pump_until(|| self.browser.staged_publishes.borrow().is_empty());
    }

    fn apply_sort(&self, awaited: bool) {
        self.browser.pending_sorts.borrow_mut().insert(
            0,
            PendingSort {
                generation: 17,
                applied: false,
                requested: None,
                debounce: None,
            },
        );
        if awaited {
            self.browser.finish_awaited_sort(SortFill {
                media: None,
                generation: 17,
                depth: 0,
                origin: SortOrigin::Chosen,
                fill_request: RequestId(2),
                directory_request: RequestId(1),
                preferences: ViewPreferences::default(),
            });
        } else {
            let l = self.browser.location_at(0).expect("ok");
            self.browser
                .apply_debounced_sort(0, &l, 17, SortOrigin::Chosen, |_| {});
        }
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        self.browser.clear_observer();
        self.browser.cancel_deferred_work();
    }
}

fn entry(i: usize) -> FileEntry {
    entry_at(loc(&format!("/fixture/entry-{i:05}")), EntryKind::File)
}

fn sort_term(background: bool) -> PublishTerminal {
    PublishTerminal::SortingFinished {
        generation: None,
        background,
    }
}

fn load_term(truncated: bool, retry_metadata: bool) -> PublishTerminal {
    PublishTerminal::LoadFinished {
        truncated,
        retry_metadata,
    }
}

fn chunks(events: &[BrowserEvent]) -> Vec<(usize, usize)> {
    events
        .iter()
        .filter_map(|e| match e {
            BrowserEvent::EntriesPublished {
                position, count, ..
            } => Some((*position, *count)),
            _ => None,
        })
        .collect()
}

fn assert_sel_then_sort(events: &[BrowserEvent], focused: usize) {
    assert!(matches!(
        &events[events.len() - 2],
        BrowserEvent::SelectionSetChanged { depth: 0, selection: SelectionUpdate::Positions(p), focused: f, take_focus: false }
        if *f == focused && p == &[focused]
    ));
    assert!(matches!(
        events.last(),
        Some(BrowserEvent::SortingFinished { depth: 0 })
    ));
}

#[test]
fn chunks_boundaries_large_tail_and_slow_observer_shrinking() {
    for (published, total, avail, exp) in [
        (128, 5000, 5000, INITIAL_PUBLISH_CHUNK),
        (128, 400, 900, 272),
        (128, 900, 400, 272),
        (700, 900, 600, 0),
    ] {
        let s = StagedPublish {
            published,
            chunk_size: INITIAL_PUBLISH_CHUNK,
            measured_chunks: 0,
            plan: PublicationPlan {
                request_id: RequestId(1),
                total,
                focused: None,
                positions: vec![],
                take_focus: false,
                terminal: sort_term(false),
            },
        };
        assert_eq!(s.next_chunk(avail), (published, exp));
    }

    let _g = lock_async();
    for count in [0, STAGE_INLINE_LIMIT] {
        let f = Fixture::new(count);
        f.publish();
        let ev = f.events.borrow();
        assert_eq!(ev.len(), if count == 0 { 2 } else { 3 });
        if count > 0 {
            assert_sel_then_sort(&ev, count - 1);
        }
        assert!(f.browser.staged_publishes.borrow().is_empty());
        assert!(f.browser.publish_timer.borrow().is_none());
    }

    let f = Fixture::new(STAGE_INLINE_LIMIT + 1);
    f.publish();
    assert!(matches!(
        f.events.borrow().as_slice(),
        [BrowserEvent::EntriesReplaced {
            depth: 0,
            count: FIRST_PUBLISH_COUNT
        }]
    ));
    f.wait_done();
    let ev = f.events.borrow();
    let published: usize = chunks(&ev).iter().map(|(_, c)| *c).sum();
    assert_eq!(published, STAGE_INLINE_LIMIT + 1 - FIRST_PUBLISH_COUNT);
    assert_sel_then_sort(&ev, STAGE_INLINE_LIMIT);

    let f = Fixture::new(10_000);
    f.browser.set_publication_chunks(131_072, 131_072);
    f.publish();
    f.wait_done();
    assert_eq!(
        chunks(&f.events.borrow()),
        [(FIRST_PUBLISH_COUNT, 10_000 - FIRST_PUBLISH_COUNT)]
    );

    let total = FIRST_PUBLISH_COUNT + INITIAL_PUBLISH_CHUNK * 4;
    let f = Fixture::new(total);
    let delayed = Rc::new(Cell::new(false));
    let obs = delayed.clone();
    f.browser.observe(move |e| {
        if matches!(e, BrowserEvent::EntriesPublished { .. }) {
            obs.set(true);
            std::thread::sleep(PUBLISH_CHUNK_BUDGET + Duration::from_millis(1));
        }
    });
    f.publish();
    pump_until(|| delayed.get());
    assert_eq!(
        f.browser.staged_publishes.borrow()[&0].published,
        FIRST_PUBLISH_COUNT + INITIAL_PUBLISH_CHUNK
    );
    f.wait_done();
    let ev = f.events.borrow();
    let c = chunks(&ev);
    assert!(c.len() > 3 && c[2].1 < c[1].1);
    assert_eq!(
        c.iter().map(|(_, n)| *n).sum::<usize>(),
        total - FIRST_PUBLISH_COUNT
    );
    assert_sel_then_sort(&ev, total - 1);
}

#[test]
fn tails_go_out_one_per_dispatch_and_grow_with_the_list() {
    let _g = lock_async();
    let f = Fixture::new(10_000);
    f.browser
        .set_publication_chunks(MIN_PUBLISH_CHUNK, MIN_PUBLISH_CHUNK);
    f.publish();
    pump_until(|| !chunks(&f.events.borrow()).is_empty());
    assert_eq!(
        chunks(&f.events.borrow()),
        [(FIRST_PUBLISH_COUNT, MIN_PUBLISH_CHUNK)],
        "queued rows are applied before more go out"
    );
    f.wait_done();
    let ev = f.events.borrow();
    let c = chunks(&ev);
    assert_eq!(
        c.iter().map(|(_, n)| *n).sum::<usize>(),
        10_000 - FIRST_PUBLISH_COUNT
    );
    // Even chunks of the smallest size would take 78.
    assert!(c.len() < 40, "{} chunks", c.len());
    assert_sel_then_sort(&ev, 9_999);
}

#[test]
fn drain_stale_cancel_observer_metadata_retry_leaving_sorts_and_background_flag() {
    let _g = lock_async();

    // Draining uses current rows and completes once.
    let f = Fixture::new(700);
    f.browser.publish_staged(0, f.plan(load_term(true, false)));
    f.browser.state.borrow_mut().columns[0]
        .entries
        .extend((700..703).map(|i| Arc::new(entry(i))));
    f.events.borrow_mut().clear();
    f.browser.drain_publish(0);
    f.browser.drain_publish(0);
    pump_until(|| f.browser.publish_timer.borrow().is_none());
    let e = f.events.borrow();
    assert_eq!(e.len(), 3);
    assert!(matches!(
        e[0],
        BrowserEvent::EntriesPublished {
            depth: 0,
            position: 128,
            count: 575
        }
    ));
    assert!(matches!(
        e[2],
        BrowserEvent::LoadFinished {
            depth: 0,
            truncated: true,
            kept: false,
        }
    ));
    drop(e);

    // Stale request discards queued rows; tail observer can cancel reentrantly without completion.
    let f = Fixture::new(700);
    f.publish();
    f.events.borrow_mut().clear();
    f.browser
        .state
        .borrow_mut()
        .navigate(loc("/replacement"), RequestId(99));
    f.wait_done();
    assert!(f.events.borrow().is_empty() && f.browser.publish_timer.borrow().is_none());

    let f = Fixture::new(5000);
    let weak = Rc::downgrade(&f.browser);
    f.browser.observe(move |e| {
        if matches!(e, BrowserEvent::EntriesPublished { .. }) {
            let b = weak.upgrade().expect("ok");
            assert_eq!(b.state.borrow_mut().columns.len(), 1);
            b.cancel_publish(0);
        }
    });
    f.publish();
    f.wait_done();
    assert!(matches!(
        f.events.borrow().as_slice(),
        [
            BrowserEvent::EntriesReplaced { .. },
            BrowserEvent::EntriesPublished { .. }
        ]
    ));
    assert!(f.browser.publish_timer.borrow().is_none());

    // Metadata retry starts only after LoadFinished.
    for retry in [false, true] {
        let f = Fixture::new(700);
        let prefs = ViewPreferences {
            sort_key: SortKey::Size,
            ..Default::default()
        };
        f.browser
            .state
            .borrow_mut()
            .apply_sort_preferences(0, prefs);
        f.browser.publish_staged(0, f.plan(load_term(false, retry)));
        f.wait_done();
        let e = f.events.borrow();
        let fin = e
            .iter()
            .position(|ev| matches!(ev, BrowserEvent::LoadFinished { .. }))
            .expect("ok");
        let r = e
            .iter()
            .position(|ev| matches!(ev, BrowserEvent::SortingStarted { .. }));
        assert_eq!(r.is_some(), retry);
        assert!(r.is_none_or(|p| p > fin));
    }

    // Sort captures selection before pref observers; leaving publishing sort finishes once across routes.
    let f = Fixture::new(700);
    let weak = Rc::downgrade(&f.browser);
    f.browser.observe_preferences(move |_| {
        weak.upgrade().expect("ok").state.borrow_mut().select(0, 0);
    });
    f.apply_sort(true);
    assert_eq!(
        f.browser.staged_publishes.borrow()[&0].plan.focused,
        Some(699)
    );
    f.wait_done();
    assert_sel_then_sort(&f.events.borrow(), 699);

    let leaves: [fn(&Rc<Browser>); 2] = [|b| b.cancel_publish(0), |b| b.cancel_deferred_work()];
    for (i, leave) in leaves.into_iter().enumerate() {
        let f = Fixture::new(700);
        f.apply_sort(i == 0);
        assert!(f.browser.publishing_sort(0));
        if i == 1 {
            f.wait_done();
        }
        leave(&f.browser);
        leave(&f.browser);
        assert_eq!(
            count_ev!(f.events, BrowserEvent::SortingFinished { depth: 0 }),
            1
        );
    }

    // focus_follows_background_load distinguishes loads/restores/bg-sorts from reveal/chosen-sort/explicit selection.
    let f = Fixture::new(4);
    let flags = Rc::new(RefCell::new(Vec::new()));
    let (seen, weak) = (flags.clone(), Rc::downgrade(&f.browser));
    f.browser.observe(move |e| {
        if matches!(
            e,
            BrowserEvent::SelectionSetChanged { .. } | BrowserEvent::SelectionSynced { .. }
        ) {
            seen.borrow_mut()
                .push(weak.upgrade().expect("ok").focus_follows_background_load());
        }
    });
    for (term, take_focus) in [
        (load_term(false, false), false),
        (load_term(false, false), true),
        (sort_term(true), false),
        (sort_term(false), false),
    ] {
        let mut p = f.plan(term);
        p.take_focus = take_focus;
        f.browser.publish_staged(0, p);
    }
    f.browser.restore_selection(0, &[1], Some(1));
    f.browser.set_selection(0, &[2], Some(2));
    assert_eq!(*flags.borrow(), [true, false, true, false, true, false]);
    assert!(!f.browser.focus_follows_background_load());
}
