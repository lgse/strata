// SPDX-License-Identifier: MIT

use rune::{El, Env, Key, KeyEvent, Runtime, Tx};
use strata_kit::icons::IconName;
use strata_kit::look::Look;

use super::jobs::{self, JobRow, JobStatus, Jobs, JobsState, JobsWords, strip_terminal_sequences};
use super::*;

fn wake_to_wake(dock: &mut Dock, mut now: f64, limit: f64) -> f64 {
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
    show_dialog: bool,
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
            show_dialog: false,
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
        .on_intent(|s: &mut UiHost, intent, _| s.intents.push(intent));
    if let Some(t) = s.return_focus {
        jobs = jobs.return_focus(t);
        dock = dock.return_focus(t);
    }
    let btn = jobs.build(s, &s.look, &mut layer);
    dock.build(s, &s.look, &mut layer);
    if s.show_dialog {
        ProgressDialog::new(
            "progress-dialog",
            |s: &UiHost| &s.dock,
            |s: &mut UiHost| &mut s.dock,
            1,
        )
        .reduced_motion(true)
        .build(s, &s.look, &mut layer);
    }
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
    rt.frame(1.0 / 60.0);
    rt
}

fn find_el(rt: &Runtime<UiHost>, key: &str) -> rune::ElementInfo {
    rt.elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some(key))
        .expect(key)
}

fn click(rt: &mut Runtime<UiHost>, key: &str) {
    let r = find_el(rt, key).visible;
    let (x, y) = (r[0] + r[2] / 2.0, r[1] + r[3] / 2.0);
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(1.0 / 60.0);
}

fn focused(rt: &mut Runtime<UiHost>) -> Option<String> {
    let mut out = None;
    rt.update(|_, tx| out = tx.focused().map(str::to_owned));
    out
}

#[test]
fn formatters_rate_meter_countdown_and_jobs_helpers() {
    for (v, want) in [
        (999, "999 B"),
        (1_500, "1.5 kB"),
        (999_960, "1 MB"),
        (1_234_000_000_000_000, "1,234 TB"),
    ] {
        assert_eq!(format::size(v), want);
    }
    assert_eq!(format::rate(1_500_000), "1.5 MB/s");
    for (s, want) in [(45, "45s"), (125, "2m 5s"), (3_780, "1h 3m")] {
        assert_eq!(format::duration(s), want);
    }
    assert_eq!(format::integer(270_325), "270,325");
    assert_eq!(
        (
            format::whole_percent(0.004, true),
            format::whole_percent(0.004, false),
            format::whole_percent(0.999, true),
        ),
        (1, 0, 99)
    );
    assert_eq!(format::seconds_left(Some(1_000.0), Some(2_500)), Some(3));
    assert_eq!(format::seconds_left(None, Some(10)), None);
    assert_eq!(format::seconds_left(Some(10.0), Some(0)), None);

    // RateMeter: waits 250ms, blends 60/40, holds on stall.
    let mut m = RateMeter::new();
    m.sample(1_000, 0.0);
    m.sample(2_000, 0.1);
    assert_eq!(m.rate(), None);
    m.sample(11_000, 1.0);
    assert_eq!(m.rate(), Some(10_000.0));
    m.sample(31_000, 2.0);
    m.sample(31_000, 9.0);
    assert_eq!(m.rate(), Some(14_000.0));

    // Countdown: hover pause/resume, pin during fade, no-anim immediate end.
    let mut c = Countdown::new(5.0, true);
    assert!(c.tick(10.0).restarted);
    c.tick(12.0);
    c.set_hovered(true);
    c.tick(12.5);
    assert!(c.tick(20.0).wake.is_none() && (c.left() - 2.5).abs() < 1e-9);
    c.set_hovered(false);
    assert!(c.tick(21.0).restarted && c.tick(23.5).leaving && c.tick(23.5 + FADE).done);

    let mut c2 = Countdown::new(1.0, true);
    c2.tick(0.0);
    assert!(c2.tick(1.0).leaving);
    c2.toggle_pin();
    c2.tick(1.05);
    assert!(!c2.leaving());
    c2.toggle_pin();
    assert!(c2.tick(3.0).leaving && c2.tick(3.0 + FADE).done);

    let mut c3 = Countdown::new(1.0, false);
    c3.tick(0.0);
    let s3 = c3.tick(1.0);
    assert!(s3.leaving && s3.done);

    // Jobs indicator, terminal sequence stripping, and 1s clock gating.
    let w = JobsWords::default();
    let mut rows = vec![
        JobRow::new(1, "Resize", JobStatus::Running, 0.0),
        JobRow::new(2, "Resize", JobStatus::Running, 0.0),
        JobRow::new(3, "Rename", JobStatus::Queued, 0.0),
    ];
    assert_eq!(
        jobs::indicator(&rows, &w).as_deref(),
        Some("2 jobs running · 1 queued")
    );
    rows.iter_mut()
        .for_each(|r| r.status = JobStatus::Succeeded);
    assert_eq!(
        jobs::indicator(&rows, &w).as_deref(),
        Some("3 jobs finished")
    );
    rows[0].status = JobStatus::Failed;
    assert_eq!(
        jobs::indicator(&rows, &w).as_deref(),
        Some("3 jobs finished · failures")
    );
    assert_eq!(jobs::indicator(&[], &w), None);
    assert_eq!(
        jobs::indicator(&[JobRow::new(1, "R", JobStatus::Cancelling, 0.0)], &w).as_deref(),
        Some("1 job running")
    );
    assert_eq!(
        (
            jobs::per_item_fraction(2, 10, Some(0.5)),
            jobs::per_item_fraction(0, 0, None)
        ),
        (Some(0.25), None)
    );
    for (raw, want) in [
        ("\u{1b}[1;32mok\u{1b}[0m done", "ok done"),
        ("\u{1b}]0;title\u{7}a\tb\nc\r", "a\tb\nc"),
        ("x\u{1b}]8;;url\u{1b}\\y", "xy"),
    ] {
        assert_eq!(strip_terminal_sequences(raw), want);
    }

    let mut st = JobsState::new();
    let run = [JobRow::new(1, "Resize", JobStatus::Running, 0.3)];
    let mut tx = Tx::default();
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
}

#[test]
fn dock_progress_throttling_track_resize_reveal_and_placement() {
    let mut dock = Dock::new();
    let mut tx = Tx::default();
    dock.start(1, copy_spec(), &mut tx);
    dock.progress(
        1,
        Sample::new(Progress::Transfer(Transfer::default())),
        0.0,
        &mut tx,
    );
    assert_eq!(&*dock.op(1).unwrap().live.status.get(), "Preparing…");
    dock.progress(
        1,
        Sample::new(Progress::Transfer(Transfer {
            total_items: 2,
            bytes: 10,
            ..Transfer::default()
        })),
        1.0,
        &mut tx,
    );
    assert_eq!(&*dock.op(1).unwrap().live.status.get(), "Transferring…");
    dock.progress(
        1,
        Sample::new(Progress::Transfer(Transfer {
            completed_items: 1,
            total_items: 4,
            total_bytes: Some(0),
            ..Transfer::default()
        })),
        2.0,
        &mut tx,
    );
    assert_eq!(dock.op(1).unwrap().shown.fraction, Some(0.25));

    dock.start(10, copy_spec(), &mut tx);
    dock.progress(10, xfer(0, 40_000_000, 0, 10), 0.0, &mut tx);
    assert_eq!(&*dock.op(10).unwrap().live.meta.get(), "Calculating speed…");
    dock.progress(10, xfer(4_000_000, 40_000_000, 1, 10), 1.0, &mut tx);
    dock.progress(
        10,
        xfer(12_000_000, 40_000_000, 3, 10).current("b.jpg"),
        2.0,
        &mut tx,
    );
    let op = dock.op(10).unwrap();
    assert_eq!(&*op.live.meta.get(), "8 MB/s · 4s left");
    assert_eq!(&*op.live.percent.get(), "30%");
    assert_eq!(&*op.live.count.get(), "3/10");
    assert_eq!(&*op.live.bytes.get(), "12 MB / 40 MB");
    assert_eq!(
        op.shown.items_line.as_deref(),
        Some("3 of 10 files · b.jpg")
    );
    // Busy pulse bypasses throttle window.
    assert!(!dock.progress(10, xfer(12_100_000, 40_000_000, 3, 10), 2.05, &mut tx));
    assert!(dock.progress(
        10,
        xfer(40_000_000, 40_000_000, 10, 10).busy("Writing…"),
        2.1,
        &mut tx
    ));
    assert!(
        dock.op(10).unwrap().shown.fraction.is_none()
            && &*dock.op(10).unwrap().live.meta.get() == "Writing…"
    );

    // Count & items variants.
    dock.start(
        2,
        OpSpec::new(IconName::Trash, "Deleting items", "big"),
        &mut tx,
    );
    dock.progress(
        2,
        Sample::new(Progress::Count(270_325)).status("270,325 items deleted"),
        0.0,
        &mut tx,
    );
    assert_eq!(&*dock.op(2).unwrap().live.percent.get(), "…");
    dock.start(
        3,
        OpSpec::new(IconName::Trash, "Deleting items", "a"),
        &mut tx,
    );
    dock.progress(
        3,
        Sample::new(Progress::Items { done: 1, total: 4 }),
        0.0,
        &mut tx,
    );
    assert_eq!(&*dock.op(3).unwrap().live.percent.get(), "25%");

    // Throttle commits <= 4/sec and flushes trailing sample on wake.
    let mut th = Dock::new();
    th.start(1, copy_spec(), &mut tx);
    assert!(th.progress(1, xfer(1, 100_000, 0, 10), 0.0, &mut tx));
    let mut commits = 0;
    for i in 1..=60 {
        let s = xfer(1 + i as u64 * 1_000, 100_000, i as usize / 6, 10).current(format!("f{i}"));
        if th.progress(1, s, f64::from(i) / 60.0, &mut tx) {
            commits += 1;
        }
    }
    assert!(commits <= 4 && &*th.op(1).unwrap().live.count.get() == "10/10");
    assert!(!th.progress(
        1,
        xfer(99_000, 100_000, 10, 10).current("last"),
        1.01,
        &mut tx
    ));
    wake_to_wake(&mut th, 1.01, 1.0);
    assert_eq!(th.op(1).unwrap().shown.info, "last");

    // Track resize, reveal delay, and Placement::Dialog.
    let mut tr = Dock::new();
    tr.start(1, copy_spec(), &mut tx);
    tr.progress(1, xfer(10, 40, 1, 4), 0.0, &mut tx);
    assert!(tr.set_track(1, 200.0, 4.0) && !tr.set_track(1, 220.0, 4.0));
    assert_eq!(tr.op(1).unwrap().live.fill.get(), [0.0, 0.0, 55.0, 4.0]);
    tr.complete(1, "Copy complete", &mut tx);
    tr.tick(0.0, &mut tx);
    assert!(tr.set_track(1, 240.0, 4.0));

    assert_eq!(
        (
            reveal_after(Some(3)),
            reveal_after(Some(16)),
            reveal_after(None)
        ),
        (REVEAL_DELAY, 0.0, 0.0)
    );
    let mut dl = Dock::new();
    let mut spec = copy_spec();
    spec.reveal_after = REVEAL_DELAY;
    dl.start(1, spec.clone(), &mut tx);
    dl.tick(0.3, &mut tx);
    assert!(dl.is_empty() && !dl.complete(1, "Done", &mut tx) && dl.op(1).is_none());
    dl.start(2, spec, &mut tx);
    assert!(!dl.is_empty() || (wake_to_wake(&mut dl, 1.0, 1.0) - 1.0 - REVEAL_DELAY).abs() < 1e-6);
    assert!(!dl.is_empty());

    let mut dg = Dock::new();
    let mut ds = copy_spec();
    ds.placement = Placement::Dialog;
    dg.start(1, ds, &mut tx);
    assert!(dg.op(1).is_some() && dg.is_empty());
}

#[test]
fn dock_cancel_stall_completion_pause_overlap_and_notices() {
    let mut tx = Tx::default();
    let mut dock = Dock::new();
    dock.start(1, copy_spec(), &mut tx);
    dock.start(
        2,
        OpSpec::new(IconName::Archive, "Compressing", "a.zip"),
        &mut tx,
    );
    let mut fmt = OpSpec::new(IconName::Shredder, "Formatting", "Do not unplug.");
    fmt.cancellable = false;
    dock.start(3, fmt, &mut tx);
    assert!(dock.cancel(1, &mut tx) && !dock.cancel(1, &mut tx) && dock.cancel_pending());
    assert!(!dock.cancel(3, &mut tx) && dock.cancel(2, &mut tx));
    let end = wake_to_wake(&mut dock, 5.0, 20.0);
    assert!((end - 13.0).abs() < 1e-6);
    assert_eq!(dock.op(1).unwrap().title(), "Device not responding");
    assert_eq!(dock.op(2).unwrap().title(), "Cancelling operation…");
    assert!(dock.complete_with_info(3, "Format complete", "Done.", &mut tx));

    let mut ut = Dock::new();
    ut.start(1, copy_spec(), &mut tx);
    ut.tick(0.0, &mut tx);
    assert!(ut.cancel_untimed(1) && !ut.cancel_untimed(1) && ut.wants_wake().is_some());
    assert!((wake_to_wake(&mut ut, 1.0, 20.0) - 9.0).abs() < 1e-6 && ut.wants_wake().is_none());

    for anim in [true, false] {
        let mut d = Dock::new();
        d.set_animations(anim);
        d.start(1, copy_spec(), &mut tx);
        d.progress(1, xfer(10, 40, 1, 4), 0.0, &mut tx);
        assert!(d.complete(1, "Copy complete", &mut tx));
        assert!(!d.progress(1, xfer(20, 40, 2, 4).current("late"), 0.5, &mut tx));
        d.tick(1.0, &mut tx);
        d.tick(3.0, &mut tx);
        assert!(d.complete(1, "Again", &mut tx) && d.close_as_notice(1, "C", "x", 4.0, &mut tx));
        assert_eq!(d.op(1).unwrap().title(), "Copy complete");
        let end = wake_to_wake(&mut d, 3.0, 10.0);
        assert!(d.op(1).is_none() && (end - 6.0 - if anim { FADE } else { 0.0 }).abs() < 1e-6);
    }

    // Hover + focus overlap & pin hold countdown.
    let mut d = Dock::new();
    d.start(1, copy_spec(), &mut tx);
    d.complete(1, "Copy complete", &mut tx);
    d.tick(0.0, &mut tx);
    d.tick(1.2, &mut tx);
    d.hover(1, true, &mut tx);
    d.tick(1.2, &mut tx);
    d.focus(1, true, &mut tx);
    d.tick(1.5, &mut tx);
    d.hover(1, false, &mut tx);
    wake_to_wake(&mut d, 1.5, 30.0);
    assert!(d.op(1).unwrap().shown.ended.as_ref().unwrap().paused);
    d.focus(1, false, &mut tx);
    assert!((wake_to_wake(&mut d, 40.0, 10.0) - 43.8 - FADE).abs() < 1e-6);
    assert!(d.op(1).is_none());

    let mut hv = Dock::new();
    hv.start(1, copy_spec(), &mut tx);
    hv.tick(0.0, &mut tx);
    hv.hover(1, true, &mut tx);
    hv.complete(1, "Copy complete", &mut tx);
    wake_to_wake(&mut hv, 1.0, 30.0);
    assert_eq!(
        hv.op(1).unwrap().shown.ended.as_ref().unwrap().words,
        "paused"
    );
    hv.hover(1, false, &mut tx);
    hv.toggle_pin(1, &mut tx);
    hv.tick(31.0, &mut tx);
    assert_eq!(
        hv.op(1).unwrap().shown.ended.as_ref().unwrap().words,
        "pinned"
    );
    hv.toggle_pin(1, &mut tx);
    assert!((wake_to_wake(&mut hv, 40.0, 10.0) - 45.0 - FADE).abs() < 1e-6);
    assert!(hv.op(1).is_none());

    let mut nt = Dock::new();
    nt.start(1, copy_spec(), &mut tx);
    nt.notice(Notice::new("Sent"), &mut tx);
    nt.notice(Notice::new("Shared").heading("Provider"), &mut tx);
    assert_eq!(nt.notices().count(), 1);
    nt.notice(Notice::new("2 renamed").joins(), &mut tx);
    assert_eq!(nt.notices().count(), 2);
    nt.cancel(1, &mut tx);
    assert!(nt.close_as_notice(1, "Cancelled", "3 done", 4.0, &mut tx));
    assert_eq!(nt.op(1).unwrap().ended(), Some(EndKind::Notice));
    wake_to_wake(&mut nt, 0.0, 10.0);
    assert!(nt.is_empty());
    nt.notice(Notice::new("Text: 16px").status().shown_for(1.5), &mut tx);
    assert!((wake_to_wake(&mut nt, 0.0, 10.0) - 1.5).abs() < 1e-6 && nt.is_empty());
}

#[test]
fn mounted_a11y_focus_pause_return_focus_notice_cards_jobs_escape_and_elision() {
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
    let a11y = |rt: &Runtime<UiHost>, key: &str| {
        rt.accessibility_tree()
            .nodes
            .iter()
            .find(|(_, n)| n.author_id() == Some(key))
            .map(|(_, n)| {
                (
                    n.label().unwrap_or_default().to_owned(),
                    n.description().map(str::to_owned),
                    n.is_busy(),
                )
            })
            .expect(key)
    };
    assert!(a11y(&rt, "dock-card-1").2);
    assert_eq!(
        a11y(&rt, "dock-card-1-cancel"),
        ("Cancel operation".into(), None, false)
    );
    assert_eq!(
        a11y(&rt, "dock-card-2-cancel"),
        (
            "Cancel deleting".into(),
            Some("Cancel operation".into()),
            false
        )
    );
    assert_eq!(a11y(&rt, "jobs").0, "1 job running · 1 queued");

    // Completing focused card pauses countdown, clears busy, keeps tooltip, returns focus on Enter/unmount.
    rt.update(|_, tx| tx.focus("dock-card-1-cancel", true));
    rt.frame(1.0 / 60.0);
    rt.update(|s, tx| {
        s.dock.complete(1, "Copy complete", tx);
    });
    rt.frame(1.0 / 60.0);
    assert!(!a11y(&rt, "dock-card-1").2);
    wake_to_wake(&mut rt.state.dock, 1.0, 20.0);
    for btn in [
        "dock-card-1-pin",
        "dock-card-1-cancel",
        "dock-card-1-complete",
    ] {
        rt.update(|_, tx| tx.focus(btn, true));
        rt.frame(1.0 / 60.0);
        assert!(paused(&rt, 1));
    }
    rt.settle_all();
    rt.frame(1.0 / 60.0);
    let pr = find_el(&rt, "dock-card-1-pin").visible;
    rt.pointer_move(pr[0] + pr[2] / 2.0, pr[1] + pr[3] / 2.0);
    rt.frame(1.0 / 60.0);
    let d = rt.help_delay;
    rt.frame(d + 0.5);
    assert_eq!(rt.help_tooltip().map(|(t, _)| t), Some("Keep notification"));

    rt.key(KeyEvent::from(Key::Enter));
    rt.frame(1.0 / 60.0);
    assert!(rt.state.dock.op(1).is_none() && focused(&mut rt).as_deref() == Some("listing"));

    rt.update(|_, tx| tx.focus("dock-card-2-cancel", true));
    rt.frame(1.0 / 60.0);
    rt.update(|s, _| s.dock.remove(2));
    rt.frame(1.0 / 60.0);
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
    rt.frame(1.0 / 60.0);
    rt.settle_all();
    rt.frame(1.0 / 60.0);
    rt.update(|_, tx| tx.focus("dock-card-7-complete", true));
    rt.frame(1.0 / 60.0);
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
    rt.frame(1.0 / 60.0);
    assert!(a11y(&rt, "jobs-row-1").2 && !a11y(&rt, "jobs-row-2").2 && !a11y(&rt, "jobs-row-3").2);
    for (open_via, clear_rows, want) in [
        (false, false, "listing"),
        (true, false, "jobs"),
        (true, true, "listing"),
    ] {
        if open_via {
            rt.update(|_, tx| tx.focus("jobs", true));
            rt.frame(1.0 / 60.0);
            rt.key(KeyEvent::from(Key::Enter));
            rt.frame(1.0 / 60.0);
        }
        if clear_rows {
            rt.update(|s, _| s.rows.clear());
            rt.frame(1.0 / 60.0);
        }
        rt.key(KeyEvent::from(Key::Escape));
        rt.frame(1.0 / 60.0);
        assert!(!rt.state.jobs_ui.is_open() && focused(&mut rt).as_deref() == Some(want));
    }

    // Long unspaced names elide inside cards, notices, ProgressDialog, and Jobs rows while safety prose wraps.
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
    let mut row = JobRow::new(1, long, JobStatus::Succeeded, 0.0);
    row.ended_at = Some(5.0);
    row.folder = format!("~/{long}");
    row.output = format!("/home/user/{long}/out.tar.zst");
    row.created = Some(format!("Created: {long}.tar.zst"));
    h2.rows = vec![row];
    let mut rt2 = mount_ui(h2, (360.0, 500.0));
    let info = find_el(&rt2, "dock-card-1-info");
    let dest = find_el(&rt2, "dock-card-1-destination");
    let warn = find_el(&rt2, "dock-card-2-info");
    let notice = find_el(&rt2, "dock-notice-1");
    assert!(
        find_el(&rt2, "dock-card-1").clips
            && info.truncate
            && info.text_cut
            && dest.truncate
            && dest.text_cut
    );
    assert!(warn.wrap && !warn.truncate && !warn.text_cut);
    assert!(notice.clips && notice.rect[2] <= view::CARD_MAX_WIDTH + 0.5);

    rt2.update(|s, tx| {
        s.dock.remove(1);
        let mut ds = copy_spec();
        ds.placement = Placement::Dialog;
        ds.info = long.into();
        s.dock.start(1, ds, tx);
        s.dock.progress(
            1,
            xfer(12_000_000, 40_000_000, 3, 10).current(long).busy(long),
            1.0,
            tx,
        );
        s.show_dialog = true;
    });
    rt2.frame(1.0 / 60.0);
    assert!(
        find_el(&rt2, "progress-dialog-items").text_cut
            && find_el(&rt2, "progress-dialog-meta").text_cut
    );
    rt2.update(|s, tx| {
        s.show_dialog = false;
        s.jobs_ui.open(tx);
        s.jobs_ui.toggle_details(1);
    });
    rt2.frame(1.0 / 60.0);
    let jr = find_el(&rt2, "jobs-row-1");
    let jn = find_el(&rt2, "jobs-row-1-name");
    assert!(jr.clips && jn.truncate && jn.text_cut);
}
