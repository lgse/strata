// SPDX-License-Identifier: MIT

use rune::{El, Env, Key, KeyEvent, Runtime, Tx};
use strata_kit::icons::IconName;
use strata_kit::look::Look;

use super::jobs::{self, JobRow, JobStatus, Jobs, JobsState, JobsWords, strip_terminal_sequences};
use super::*;

const DT: f64 = 1.0 / 60.0;

fn wake(dock: &mut Dock, mut now: f64, limit: f64) -> f64 {
    let end = now + limit;
    for _ in 0..1000 {
        dock.tick(now, &mut Tx::default());
        let Some(next) = dock.asked_wake() else { break };
        if now + next > end {
            break;
        }
        now += next.max(0.001);
    }
    now
}

fn copy_spec() -> OpSpec {
    let mut s = OpSpec::new(IconName::Copy, "Copying items", "photos");
    s.transfer = true;
    s.destination = Some("→ Pictures".into());
    s
}

fn xfer(bytes: u64, total: u64, files: usize, of: usize) -> Sample {
    Sample::new(Progress::Transfer(Transfer {
        completed_items: files,
        total_items: of,
        completed_files: files,
        total_files: Some(of),
        bytes,
        total_bytes: Some(total),
    }))
}

struct UiHost {
    look: Look,
    dock: Dock,
    jobs_ui: JobsState,
    rows: Vec<JobRow>,
    intents: Vec<DockIntent>,
    return_focus: Option<&'static str>,
}

impl UiHost {
    fn new() -> Self {
        Self {
            look: Look::fallback(false),
            dock: Dock::new(),
            jobs_ui: JobsState::new(),
            rows: Vec::new(),
            intents: Vec::new(),
            return_focus: None,
        }
    }
}

fn ui_view(s: &UiHost, _: &mut rune::Cx<UiHost>) -> El {
    let mut layer = Vec::new();
    let mut jobs = Jobs::new(
        "jobs",
        |s: &UiHost| &s.jobs_ui,
        |s: &mut UiHost| &mut s.jobs_ui,
        |s: &UiHost| &s.rows,
    );
    let mut dock = DockView::new("dock", |s: &UiHost| &s.dock, |s: &mut UiHost| &mut s.dock)
        .on_intent(|s: &mut UiHost, i, _| s.intents.push(i));
    if let Some(t) = s.return_focus {
        jobs = jobs.return_focus(t);
        dock = dock.return_focus(t);
    }
    dock.build(s, &s.look, &mut layer);
    let btn = jobs.build(s, &s.look, &mut layer);
    let root = rune::col()
        .w_full()
        .h_full()
        .child(rune::el().key("listing").focusable(true).size(200.0, 200.0))
        .children(btn.into_iter().collect::<Vec<_>>());
    rune_kit::root(root, layer)
}

fn mount_ui(host: UiHost, size: (f32, f32)) -> Runtime<UiHost> {
    let mut rt = Runtime::new(host, ui_view, size, Env::new(true, 1.0));
    rt.frame(0.0);
    rt.frame(DT);
    rt
}

fn el_info(rt: &Runtime<UiHost>, k: &str) -> rune::ElementInfo {
    rt.elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some(k))
        .expect(k)
}

fn click(rt: &mut Runtime<UiHost>, k: &str) {
    let r = el_info(rt, k).visible;
    let (x, y) = (r[0] + r[2] / 2.0, r[1] + r[3] / 2.0);
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(DT);
}

fn focused(rt: &mut Runtime<UiHost>) -> Option<String> {
    let mut out = None;
    rt.update(|_, tx| out = tx.focused().map(str::to_owned));
    out
}

#[test]
fn rate_meter_countdown_jobs_and_dock_state_machine() {
    // RateMeter: 250ms warmup, 60/40 blend, holds on stall.
    let mut m = RateMeter::new();
    m.sample(1_000, 0.0);
    m.sample(2_000, 0.1);
    assert_eq!(m.rate(), None);
    for (b, t) in [(11_000, 1.0), (31_000, 2.0), (31_000, 9.0)] {
        m.sample(b, t);
    }
    assert_eq!(m.rate(), Some(14_000.0));

    // Countdown: hover pause, pin cancels fade, no-anim immediate finish.
    let mut c = Countdown::new(5.0, true);
    assert!(c.tick(10.0).restarted);
    c.tick(12.0);
    c.set_hovered(true);
    c.tick(12.5);
    assert!(c.tick(20.0).wake.is_none() && (c.left() - 2.5).abs() < 1e-9);
    c.set_hovered(false);
    assert!(c.tick(21.0).restarted && c.tick(23.5).leaving);
    c.toggle_pin();
    c.tick(23.55);
    assert!(!c.leaving());
    c.toggle_pin();
    assert!(c.tick(30.0).leaving && c.tick(30.0 + FADE).done);
    let mut c3 = Countdown::new(1.0, false);
    c3.tick(0.0);
    assert!(c3.tick(1.0).done);

    // Jobs indicator, terminal escape stripping, and 1s clock gating.
    let w = JobsWords::default();
    let mut rows = vec![
        JobRow::new(1, "R", JobStatus::Running, 0.0),
        JobRow::new(2, "R", JobStatus::Queued, 0.0),
    ];
    assert_eq!(
        jobs::indicator(&rows, &w).as_deref(),
        Some("1 job running · 1 queued")
    );
    rows[0].status = JobStatus::Failed;
    rows[1].status = JobStatus::Succeeded;
    assert_eq!(
        (
            jobs::indicator(&rows, &w).as_deref(),
            jobs::indicator(&[], &w)
        ),
        (Some("2 jobs finished · failures"), None)
    );
    for (raw, want) in [
        ("\u{1b}[1;32mok\u{1b}[0m", "ok"),
        ("\u{1b}]0;t\u{7}a\tb\nc\r", "a\tb\nc"),
        ("x\u{1b}]8;;u\u{1b}\\y", "xy"),
    ] {
        assert_eq!(strip_terminal_sequences(raw), want);
    }
    let (mut st, run, mut tx) = (
        JobsState::new(),
        [JobRow::new(1, "R", JobStatus::Running, 0.3)],
        Tx::default(),
    );
    assert!(!st.tick(1.0, &run, &mut tx) && st.due().is_none());
    st.open(&mut tx);
    assert!(st.tick(1.0, &run, &mut tx));
    let due = st.due().unwrap();
    assert!(
        (due - 1.3).abs() < 1e-6 && !st.tick(1.1, &run, &mut tx) && st.tick(due, &run, &mut tx)
    );
    st.close();
    st.tick(5.0, &run, &mut tx);
    assert!(st.due().is_none());

    // Dock: progress/rate/ETA, busy pulse, track resize, 4/s throttle + trailing flush, reveal delay.
    let mut dock = Dock::new();
    dock.start(1, copy_spec(), &mut tx);
    for (s, t) in [
        (Sample::new(Progress::Transfer(Transfer::default())), 0.0),
        (xfer(0, 40_000_000, 0, 10), 1.0),
        (xfer(4_000_000, 40_000_000, 1, 10), 2.0),
        (xfer(12_000_000, 40_000_000, 3, 10).current("b.jpg"), 3.0),
    ] {
        dock.progress(1, s, t, &mut tx);
    }
    let op = dock.op(1).unwrap();
    assert_eq!(
        (
            &*op.live.meta.get(),
            &*op.live.percent.get(),
            &*op.live.count.get(),
            op.shown.items_line.as_deref()
        ),
        (
            "8 MB/s · 4s left",
            "30%",
            "3/10",
            Some("3 of 10 files · b.jpg")
        )
    );
    assert!(
        !dock.progress(1, xfer(12_100_000, 40_000_000, 3, 10), 3.05, &mut tx)
            && dock.progress(
                1,
                xfer(40_000_000, 40_000_000, 10, 10).busy("Writing…"),
                3.1,
                &mut tx
            )
            && dock.op(1).unwrap().shown.fraction.is_none()
            && &*dock.op(1).unwrap().live.meta.get() == "Writing…"
    );
    dock.start(2, OpSpec::new(IconName::Trash, "Del", "big"), &mut tx);
    dock.progress(
        2,
        Sample::new(Progress::Items { done: 1, total: 4 }),
        0.0,
        &mut tx,
    );
    assert!(
        dock.set_track(2, 200.0, 4.0)
            && !dock.set_track(2, 220.0, 4.0)
            && dock.op(2).unwrap().live.fill.get() == [0.0, 0.0, 55.0, 4.0]
    );

    let mut th = Dock::new();
    th.start(1, copy_spec(), &mut tx);
    assert!(th.progress(1, xfer(1, 100_000, 0, 10), 0.0, &mut tx));
    let commits = (1..=60)
        .filter(|&i| {
            th.progress(
                1,
                xfer(1 + i as u64 * 1_000, 100_000, i / 6, 10).current(format!("f{i}")),
                i as f64 / 60.0,
                &mut tx,
            )
        })
        .count();
    assert!(
        commits <= 4
            && !th.progress(
                1,
                xfer(99_000, 100_000, 10, 10).current("last"),
                1.01,
                &mut tx
            )
    );
    wake(&mut th, 1.01, 1.0);
    assert_eq!(th.op(1).unwrap().shown.info, "last");

    let mut dl = Dock::new();
    let mut sp = copy_spec();
    sp.reveal_after = reveal_after(Some(3));
    assert_eq!(
        (sp.reveal_after, reveal_after(Some(16))),
        (REVEAL_DELAY, 0.0)
    );
    dl.start(1, sp.clone(), &mut tx);
    dl.tick(0.3, &mut tx);
    assert!(dl.is_empty() && !dl.complete(1, "Done", &mut tx) && dl.op(1).is_none());
    dl.start(2, sp, &mut tx);
    assert!((wake(&mut dl, 1.0, 1.0) - 1.0 - REVEAL_DELAY).abs() < 1e-6 && !dl.is_empty());

    // Cancel + stall escalation, non-cancellable guard, anim on/off, notices replace vs joins.
    let mut dock = Dock::new();
    dock.start(1, copy_spec(), &mut tx);
    dock.start(2, OpSpec::new(IconName::Archive, "Zip", "a.zip"), &mut tx);
    let mut fmt = OpSpec::new(IconName::Shredder, "Formatting", "Do not unplug.");
    fmt.cancellable = false;
    dock.start(3, fmt, &mut tx);
    assert!(
        dock.cancel(1, &mut tx)
            && !dock.cancel(1, &mut tx)
            && dock.cancel_pending()
            && !dock.cancel(3, &mut tx)
            && dock.cancel(2, &mut tx)
    );
    assert!((wake(&mut dock, 5.0, 20.0) - 13.0).abs() < 1e-6);
    assert_eq!(
        (dock.op(1).unwrap().title(), dock.op(2).unwrap().title()),
        ("Device not responding", "Cancelling operation…")
    );
    assert!(
        dock.close_as_notice(1, "Cancelled", "3 done", 4.0, &mut tx)
            && dock.op(1).unwrap().ended() == Some(EndKind::Notice)
    );
    dock.notice(Notice::new("Sent"), &mut tx);
    dock.notice(Notice::new("Shared").heading("Provider"), &mut tx);
    dock.notice(Notice::new("2 renamed").joins(), &mut tx);
    assert_eq!(dock.notices().count(), 2);
}

#[test]
fn mounted_a11y_focus_pause_return_focus_notices_jobs_escape_and_elision() {
    let mut host = UiHost::new();
    host.return_focus = Some("listing");
    host.rows = vec![
        JobRow::new(1, "Resize", JobStatus::Running, 0.0),
        JobRow::new(2, "Archive", JobStatus::Queued, 0.0),
        JobRow::new(3, "Rename", JobStatus::Succeeded, 0.0),
    ];
    let mut tx = Tx::default();
    host.dock.start(1, copy_spec(), &mut tx);
    let mut del = OpSpec::new(IconName::Trash, "Deleting items", "archive.tar");
    del.cancel_label = "Cancel deleting".into();
    host.dock.start(2, del, &mut tx);
    let mut rt = mount_ui(host, (640.0, 760.0));

    let paused = |rt: &Runtime<UiHost>, id| {
        rt.state
            .dock
            .op(id)
            .unwrap()
            .shown
            .ended
            .as_ref()
            .unwrap()
            .paused
    };
    let a11y = |rt: &Runtime<UiHost>, k: &str| {
        rt.accessibility_tree()
            .nodes
            .iter()
            .find(|(_, n)| n.author_id() == Some(k))
            .map(|(_, n)| {
                (
                    n.label().unwrap_or_default().to_owned(),
                    n.description().map(str::to_owned),
                    n.is_busy(),
                )
            })
            .expect(k)
    };
    assert!(
        a11y(&rt, "dock-card-1").2
            && a11y(&rt, "dock-card-1-cancel") == ("Cancel operation".into(), None, false)
            && a11y(&rt, "dock-card-2-cancel")
                == (
                    "Cancel deleting".into(),
                    Some("Cancel operation".into()),
                    false
                )
            && a11y(&rt, "jobs").0 == "1 job running · 1 queued"
    );

    // Completing focused card pauses countdown, clears busy, keeps tooltip, returns focus on Enter/remove.
    rt.update(|_, tx| tx.focus("dock-card-1-cancel", true));
    rt.frame(DT);
    rt.update(|s, tx| {
        s.dock.complete(1, "Copy complete", tx);
    });
    rt.frame(DT);
    assert!(!a11y(&rt, "dock-card-1").2);
    wake(&mut rt.state.dock, 1.0, 20.0);
    for btn in [
        "dock-card-1-pin",
        "dock-card-1-cancel",
        "dock-card-1-complete",
    ] {
        rt.update(|_, tx| tx.focus(btn, true));
        rt.frame(DT);
        assert!(paused(&rt, 1));
    }
    rt.settle_all();
    rt.frame(DT);
    let pr = el_info(&rt, "dock-card-1-pin").visible;
    rt.pointer_move(pr[0] + pr[2] / 2.0, pr[1] + pr[3] / 2.0);
    rt.frame(DT);
    rt.frame(rt.help_delay + 0.5);
    assert_eq!(rt.help_tooltip().map(|(t, _)| t), Some("Keep notification"));
    rt.key(KeyEvent::from(Key::Enter));
    rt.frame(DT);
    assert!(rt.state.dock.op(1).is_none() && focused(&mut rt).as_deref() == Some("listing"));

    rt.update(|_, tx| tx.focus("dock-card-2-cancel", true));
    rt.frame(DT);
    rt.update(|s, _| s.dock.remove(2));
    rt.frame(DT);
    assert_eq!(focused(&mut rt).as_deref(), Some("listing"));

    // Notice cards: focus pause, Action, Dismissed.
    rt.update(|s, tx| {
        for (id, text) in [(7, "music"), (8, "docs")] {
            s.dock.notice_card(
                id,
                NoticeCard {
                    icon: IconName::Warning,
                    title: "Interrupted".into(),
                    text: text.into(),
                    action: "Review".into(),
                    shown_for: 15.0,
                },
                tx,
            );
        }
        s.dock.tick(0.0, tx);
    });
    rt.frame(DT);
    rt.settle_all();
    rt.frame(DT);
    rt.update(|_, tx| tx.focus("dock-card-7-complete", true));
    rt.frame(DT);
    rt.update(|s, tx| {
        s.dock.tick(5.0, tx);
    });
    assert!(paused(&rt, 7));
    click(&mut rt, "dock-card-7-complete");
    click(&mut rt, "dock-card-8-cancel");
    assert_eq!(
        rt.state.intents,
        [
            DockIntent::Dismissed(1),
            DockIntent::Action(7),
            DockIntent::Dismissed(8)
        ]
    );

    // Jobs modal: busy only while running + Escape focus return (programmatic, trigger, emptied).
    rt.update(|s, tx| {
        tx.focus("listing", true);
        s.jobs_ui.open(tx);
    });
    rt.frame(DT);
    assert!(a11y(&rt, "jobs-row-1").2 && !a11y(&rt, "jobs-row-2").2 && !a11y(&rt, "jobs-row-3").2);
    for (open_via, clear_rows, want) in [
        (false, false, "listing"),
        (true, false, "jobs"),
        (true, true, "listing"),
    ] {
        if open_via {
            rt.update(|_, tx| tx.focus("jobs", true));
            rt.frame(DT);
            rt.key(KeyEvent::from(Key::Enter));
            rt.frame(DT);
        }
        if clear_rows {
            rt.update(|s, _| s.rows.clear());
            rt.frame(DT);
        }
        rt.key(KeyEvent::from(Key::Escape));
        rt.frame(DT);
        assert!(!rt.state.jobs_ui.is_open() && focused(&mut rt).as_deref() == Some(want));
    }

    // Long unspaced names elide in cards/notices/Jobs while safety prose wraps.
    let long = "very_long_unspaced_item_name_for_progress_dock_overflow_truncation_regression_test_0123456789_abcdef";
    let mut h2 = UiHost::new();
    let mut sp = OpSpec::new(IconName::Archive, format!("Compressing_{long}"), long);
    sp.transfer = true;
    sp.destination = Some(format!("→ {long}"));
    h2.dock.start(1, sp, &mut tx);
    h2.dock.progress(
        1,
        xfer(12_000_000, 40_000_000, 3, 10).current(long),
        1.0,
        &mut tx,
    );
    let mut fmt = OpSpec::new(
        IconName::Shredder,
        "Formatting",
        "Do not unplug the drive until formatting finishes.",
    );
    fmt.cancellable = false;
    h2.dock.start(2, fmt, &mut tx);
    h2.dock.notice(Notice::new(long).heading(long), &mut tx);
    let prose = "Do not unplug the drive until formatting finishes. ".repeat(4);
    h2.dock
        .notice(Notice::new(prose).warning().joins(), &mut tx);
    let mut row = JobRow::new(1, long, JobStatus::Succeeded, 0.0);
    row.ended_at = Some(5.0);
    row.folder = format!("~/{long}");
    h2.rows = vec![row];
    let mut rt2 = mount_ui(h2, (360.0, 500.0));
    let (info, dest, warn, notice, warning_text) = (
        el_info(&rt2, "dock-card-1-info"),
        el_info(&rt2, "dock-card-1-destination"),
        el_info(&rt2, "dock-card-2-info"),
        el_info(&rt2, "dock-notice-1"),
        el_info(&rt2, "dock-notice-2-text"),
    );
    assert!(
        el_info(&rt2, "dock-card-1").clips
            && info.truncate
            && info.text_cut
            && dest.truncate
            && dest.text_cut
            && warn.wrap
            && !warn.truncate
            && !warn.text_cut
            && notice.clips
            && notice.rect[2] <= view::CARD_MAX_WIDTH + 0.5
            && !warning_text.text_cut
    );
    rt2.update(|s, tx| {
        s.jobs_ui.open(tx);
        s.jobs_ui.toggle_details(1);
    });
    rt2.frame(DT);
    let elements = rt2.elements();
    let dock_idx = elements
        .iter()
        .position(|e| !e.exiting && e.key.as_deref() == Some("dock"))
        .expect("dock");
    let jobs_idx = elements
        .iter()
        .position(|e| !e.exiting && e.key.as_deref() == Some("jobs-list"))
        .expect("jobs-list");
    assert!(dock_idx < jobs_idx, "jobs-list must paint above dock");
    assert!(el_info(&rt2, "jobs-row-1").clips && el_info(&rt2, "jobs-row-1-name").text_cut);
}
