// SPDX-License-Identifier: MIT

use rune::Tx;
use strata_kit::icons::IconName;

use super::jobs::{self, JobRow, JobStatus, JobsWords, strip_terminal_sequences};
use super::*;

fn wake_to_wake(dock: &mut Dock, start: f64, limit: f64) -> f64 {
    let mut now = start;
    for _ in 0..1000 {
        let mut tx = Tx::default();
        dock.tick(now, &mut tx);
        let Some(next) = dock.asked_wake() else {
            break;
        };
        if now + next > start + limit {
            break;
        }
        now += next.max(0.001);
    }
    now
}

fn copy(id: OpId) -> OpSpec {
    let mut spec = OpSpec::new(IconName::Copy, "Copying items", "photos");
    spec.transfer = true;
    spec.destination = Some("→ Pictures".into());
    let _ = id;
    spec
}

fn transfer(bytes: u64, total: u64, files: usize, of: usize) -> Sample {
    Sample::new(Progress::Transfer(Transfer {
        completed_items: files,
        total_items: of,
        completed_files: files,
        total_files: Some(of),
        bytes,
        total_bytes: Some(total),
    }))
}

#[test]
fn sizes_rates_and_durations_read_as_strata_writes_them() {
    assert_eq!(format::size(999), "999 B");
    assert_eq!(format::size(1_500), "1.5 kB");
    assert_eq!(format::size(64_000_000), "64 MB");
    assert_eq!(
        format::size(999_960),
        "1 MB",
        "a value that rounds to 1000 moves up"
    );
    assert_eq!(format::size(1_234_000_000_000_000), "1,234 TB");
    assert_eq!(format::rate(1_500_000), "1.5 MB/s");
    assert_eq!(format::duration(45), "45s");
    assert_eq!(format::duration(125), "2m 5s");
    assert_eq!(format::duration(3_780), "1h 3m");
    assert_eq!(format::integer(270_325), "270,325");
    assert_eq!(
        format::whole_percent(0.004, true),
        1,
        "moving bytes show 1 %"
    );
    assert_eq!(format::whole_percent(0.004, false), 0);
    assert_eq!(format::whole_percent(0.999, true), 99, "rounded down");
    assert_eq!(format::seconds_left(Some(1_000.0), Some(1)), Some(1));
    assert_eq!(format::seconds_left(Some(1_000.0), Some(2_500)), Some(3));
    assert_eq!(format::seconds_left(None, Some(10)), None);
    assert_eq!(format::seconds_left(Some(10.0), Some(0)), None);
}

#[test]
fn the_rate_measures_after_a_quarter_second_and_blends_new_measurements() {
    let mut m = RateMeter::new();
    m.sample(1_000, 0.0);
    assert_eq!(m.rate(), None, "one sample only starts the clock");
    m.sample(2_000, 0.1);
    assert_eq!(m.rate(), None, "a sample within 250 ms measures nothing");
    m.sample(11_000, 1.0);
    assert_eq!(m.rate(), Some(10_000.0));
    m.sample(31_000, 2.0);
    assert_eq!(m.rate(), Some(10_000.0 * 0.6 + 20_000.0 * 0.4));
    let before = m.rate();
    m.sample(31_000, 9.0);
    assert_eq!(m.rate(), before, "a stalled copy keeps its last rate");
}

#[test]
fn a_countdown_pauses_keeps_its_time_and_fades_before_it_ends() {
    let mut c = Countdown::new(5.0, true);
    let s = c.tick(10.0);
    assert!(
        s.restarted && s.wake.is_some(),
        "the first tick stamps the start"
    );
    c.tick(12.0);
    assert!((c.left() - 3.0).abs() < 1e-9);
    c.set_hovered(true);
    c.tick(12.5);
    assert!((c.left() - 2.5).abs() < 1e-9);
    let s = c.tick(20.0);
    assert!(s.wake.is_none(), "a paused countdown asks for no wake");
    assert!((c.left() - 2.5).abs() < 1e-9, "paused, it keeps its time");
    c.set_hovered(false);
    assert!(c.tick(21.0).restarted, "leaving resumes");
    let s = c.tick(23.5);
    assert!(s.leaving && !s.done);
    assert!(c.tick(23.5 + FADE).done);
}

#[test]
fn a_pause_during_the_fade_stops_it_and_resuming_fades_again() {
    let mut c = Countdown::new(1.0, true);
    c.tick(0.0);
    assert!(c.tick(1.0).leaving);
    c.toggle_pin();
    c.tick(1.05);
    assert!(!c.leaving(), "the pin stops the fade");
    c.toggle_pin();
    let s = c.tick(3.0);
    assert!(s.leaving, "no time is left, so it fades again at once");
    assert!(c.tick(3.0 + FADE).done);
}

#[test]
fn with_animations_off_a_countdown_ends_without_a_fade() {
    let mut c = Countdown::new(1.0, false);
    c.tick(0.0);
    let s = c.tick(1.0);
    assert!(s.leaving && s.done);
}

#[test]
fn a_transfer_card_shows_percentage_speed_and_time_left_and_counts_files() {
    let mut dock = Dock::new();
    let mut tx = Tx::default();
    dock.start(1, copy(1), &mut tx);
    dock.progress(1, transfer(0, 40_000_000, 0, 10), 0.0, &mut tx);
    let op = dock.op(1).unwrap();
    assert_eq!(&*op.live.meta.get(), "Calculating speed…");
    assert_eq!(&*op.live.percent.get(), "0%");
    dock.progress(1, transfer(4_000_000, 40_000_000, 1, 10), 1.0, &mut tx);
    dock.progress(
        1,
        transfer(12_000_000, 40_000_000, 3, 10).current("b.jpg"),
        2.0,
        &mut tx,
    );
    let op = dock.op(1).unwrap();
    assert_eq!(&*op.live.meta.get(), "8 MB/s · 4s left");
    assert_eq!(&*op.live.percent.get(), "30%");
    assert_eq!(&*op.live.count.get(), "3/10");
    assert_eq!(&*op.live.bytes.get(), "12 MB / 40 MB");
    assert_eq!(
        op.shown.info, "b.jpg",
        "the current file replaces the info line"
    );
    assert_eq!(op.shown.value.as_deref(), Some("30%"));
    assert_eq!(
        op.shown.items_line.as_deref(),
        Some("3 of 10 files · b.jpg")
    );
}

#[test]
fn transfer_words_follow_what_is_known() {
    let mut dock = Dock::new();
    let mut tx = Tx::default();
    dock.start(1, copy(1), &mut tx);
    let unknown = Sample::new(Progress::Transfer(Transfer::default()));
    dock.progress(1, unknown, 0.0, &mut tx);
    let op = dock.op(1).unwrap();
    assert_eq!(op.shown.fraction, None, "no total yet: it pulses");
    assert_eq!(&*op.live.status.get(), "Preparing…");
    assert_eq!(&*op.live.percent.get(), "…");
    assert_eq!(&*op.live.meta.get(), "Preparing items…");
    let moving = Sample::new(Progress::Transfer(Transfer {
        total_items: 2,
        bytes: 10,
        ..Transfer::default()
    }));
    dock.progress(1, moving, 1.0, &mut tx);
    assert_eq!(&*dock.op(1).unwrap().live.status.get(), "Transferring…");
    let empty_files = Sample::new(Progress::Transfer(Transfer {
        completed_items: 1,
        total_items: 4,
        total_bytes: Some(0),
        ..Transfer::default()
    }));
    dock.progress(1, empty_files, 2.0, &mut tx);
    let op = dock.op(1).unwrap();
    assert_eq!(
        op.shown.fraction,
        Some(0.25),
        "a tree of empty files counts items"
    );
    let flushing = transfer(40, 40, 1, 1).busy("Writing to device…");
    dock.progress(1, flushing, 3.0, &mut tx);
    let op = dock.op(1).unwrap();
    assert_eq!(op.shown.fraction, None, "the flush pulses");
    assert_eq!(&*op.live.meta.get(), "Writing to device…");
}

#[test]
fn a_one_item_delete_counts_and_pulses_and_a_larger_one_shows_its_percentage() {
    let mut dock = Dock::new();
    let mut tx = Tx::default();
    dock.start(
        1,
        OpSpec::new(IconName::Trash, "Deleting items", "big"),
        &mut tx,
    );
    dock.progress(
        1,
        Sample::new(Progress::Count(270_325)).status("270,325 items deleted"),
        0.0,
        &mut tx,
    );
    let op = dock.op(1).unwrap();
    assert_eq!(&*op.live.meta.get(), "270,325 items deleted");
    assert_eq!(&*op.live.percent.get(), "…");
    assert_eq!(op.shown.fraction, None);
    dock.start(
        2,
        OpSpec::new(IconName::Trash, "Deleting items", "a"),
        &mut tx,
    );
    dock.progress(
        2,
        Sample::new(Progress::Items { done: 1, total: 4 }),
        0.0,
        &mut tx,
    );
    let op = dock.op(2).unwrap();
    assert_eq!(&*op.live.meta.get(), "", "a delete's left label is empty");
    assert_eq!(&*op.live.percent.get(), "25%");
}

#[test]
fn committed_text_lands_at_most_four_times_a_second_and_a_held_change_flushes_alone() {
    let mut dock = Dock::new();
    let mut tx = Tx::default();
    dock.start(1, copy(1), &mut tx);
    assert!(dock.progress(1, transfer(1, 100_000, 0, 10), 0.0, &mut tx));
    let mut commits = 0;
    let mut now = 0.0;
    for i in 1..=60 {
        now = f64::from(i) / 60.0;
        let mut tx = Tx::default();
        let s =
            transfer(1 + i as u64 * 1_000, 100_000, i as usize / 6, 10).current(format!("f{i}"));
        if dock.progress(1, s, now, &mut tx) {
            commits += 1;
        }
    }
    assert!(commits <= 4, "{commits} commits in a second");
    assert_eq!(
        &*dock.op(1).unwrap().live.count.get(),
        "10/10",
        "live words follow every sample"
    );
    // A last change held back lands from its own wake, with no sample after it.
    let mut tx = Tx::default();
    let held = dock.progress(
        1,
        transfer(99_000, 100_000, 10, 10).current("last"),
        now + 0.01,
        &mut tx,
    );
    assert!(!held, "within the quarter second it is held");
    assert!(dock.asked_wake().is_some(), "and asks for a wake");
    let end = wake_to_wake(&mut dock, now + 0.01, 1.0);
    assert_eq!(dock.op(1).unwrap().shown.info, "last", "flushed at {end}");
}

#[test]
fn a_small_operation_waits_350_ms_and_never_shows_if_it_ends_first() {
    assert_eq!(reveal_after(Some(3)), REVEAL_DELAY);
    assert_eq!(reveal_after(Some(16)), 0.0);
    assert_eq!(reveal_after(None), 0.0, "an unknown count shows at once");
    let mut dock = Dock::new();
    let mut tx = Tx::default();
    let mut spec = copy(1);
    spec.reveal_after = REVEAL_DELAY;
    dock.start(1, spec.clone(), &mut tx);
    dock.tick(0.0, &mut tx);
    assert!(dock.is_empty());
    dock.tick(0.3, &mut tx);
    assert!(dock.is_empty());
    assert!(
        !dock.complete(1, "Copy complete", &mut tx),
        "it ended before it showed"
    );
    assert!(dock.op(1).is_none() && dock.is_empty());
    dock.start(2, spec, &mut tx);
    let end = wake_to_wake(&mut dock, 1.0, 1.0);
    assert!(!dock.is_empty(), "it shows from its own wake, by {end}");
    assert!((end - 1.0 - REVEAL_DELAY).abs() < 1e-6);
}

#[test]
fn cancel_disables_itself_and_a_transfer_stalls_after_eight_seconds() {
    let mut dock = Dock::new();
    let mut tx = Tx::default();
    dock.start(1, copy(1), &mut tx);
    dock.start(
        2,
        OpSpec::new(IconName::Archive, "Compressing items", "a.zip"),
        &mut tx,
    );
    assert!(dock.cancel(1, &mut tx));
    assert!(!dock.cancel(1, &mut tx), "a second press does nothing");
    let op = dock.op(1).unwrap();
    assert_eq!(op.title(), "Cancelling transfer…");
    assert!(!op.shown.cancel_enabled);
    assert_eq!(op.shown.info, Words::default().still_writing);
    assert!(dock.op(2).unwrap().running(), "the other card goes on");
    assert!(dock.cancel_pending());
    assert!(dock.cancel(2, &mut tx));
    assert_eq!(dock.op(2).unwrap().title(), "Cancelling operation…");
    let end = wake_to_wake(&mut dock, 5.0, 20.0);
    assert!(
        (end - 13.0).abs() < 1e-6,
        "the stall lands at its wake: {end}"
    );
    assert_eq!(dock.op(1).unwrap().title(), "Device not responding");
    assert_eq!(
        dock.op(2).unwrap().title(),
        "Cancelling operation…",
        "only transfers stall"
    );
}

#[test]
fn a_completed_card_closes_after_five_seconds_from_wake_to_wake() {
    for animations in [true, false] {
        let mut dock = Dock::new();
        dock.set_animations(animations);
        let mut tx = Tx::default();
        dock.start(1, copy(1), &mut tx);
        dock.progress(1, transfer(10, 40, 1, 4), 0.0, &mut tx);
        assert!(dock.complete(1, "Copy complete", &mut tx));
        let op = dock.op(1).unwrap();
        assert_eq!(op.shown.icon, Some(IconName::Check));
        assert_eq!(op.shown.value.as_deref(), Some("100%"));
        assert_eq!(&*op.live.count.get(), "4/4");
        wake_to_wake(&mut dock, 1.0, 4.9);
        assert!(dock.op(1).is_some(), "still there at 4.9 s");
        let end = wake_to_wake(&mut dock, 1.0, 10.0);
        assert!(dock.op(1).is_none(), "gone (animations {animations})");
        let fade = if animations { FADE } else { 0.0 };
        assert!((end - 6.0 - fade).abs() < 1e-6, "ended at {end}");
    }
}

#[test]
fn hover_and_the_pin_hold_a_finished_card_and_its_words_say_so() {
    let mut dock = Dock::new();
    let mut tx = Tx::default();
    dock.start(1, copy(1), &mut tx);
    dock.complete(1, "Copy complete", &mut tx);
    dock.tick(0.0, &mut tx);
    dock.tick(1.2, &mut tx);
    let ended = |d: &Dock| d.op(1).unwrap().shown.ended.clone().unwrap();
    assert_eq!(ended(&dock).words, "closing in 4s");
    dock.hover(1, true, &mut tx);
    dock.tick(1.3, &mut tx);
    assert_eq!(ended(&dock).words, "paused");
    wake_to_wake(&mut dock, 1.3, 60.0);
    assert!(dock.op(1).is_some(), "hovered, it stays");
    dock.hover(1, false, &mut tx);
    dock.toggle_pin(1, &mut tx);
    dock.tick(61.0, &mut tx);
    assert_eq!(ended(&dock).words, "pinned");
    wake_to_wake(&mut dock, 61.0, 60.0);
    assert!(dock.op(1).is_some(), "pinned, it stays");
    dock.toggle_pin(1, &mut tx);
    let end = wake_to_wake(&mut dock, 130.0, 10.0);
    assert!(dock.op(1).is_none());
    assert!(
        (end - 130.0 - 3.7 - FADE).abs() < 1e-6,
        "the remaining 3.7 s: {end}"
    );
}

#[test]
fn a_notice_replaces_the_notices_showing_unless_it_joins_and_cards_stay() {
    let mut dock = Dock::new();
    let mut tx = Tx::default();
    dock.start(1, copy(1), &mut tx);
    dock.notice(Notice::new("Sent to Phone"), &mut tx);
    dock.notice(Notice::new("Shared").heading("Provider"), &mut tx);
    assert_eq!(dock.notices().count(), 1, "the first was replaced");
    dock.notice(Notice::new("2 items were renamed").joins(), &mut tx);
    assert_eq!(dock.notices().count(), 2, "a report joins");
    assert!(dock.op(1).is_some());
    dock.remove(1);
    wake_to_wake(&mut dock, 0.0, 3.9);
    assert!(!dock.is_empty());
    wake_to_wake(&mut dock, 0.0, 10.0);
    assert!(dock.is_empty(), "both expired and the dock is empty");
}

#[test]
fn a_cancelled_card_can_become_a_notice_that_closes_itself() {
    let mut dock = Dock::new();
    let mut tx = Tx::default();
    dock.start(1, copy(1), &mut tx);
    dock.cancel(1, &mut tx);
    assert!(dock.close_as_notice(1, "Operation cancelled", "3 items completed", 4.0, &mut tx));
    let op = dock.op(1).unwrap();
    assert_eq!(op.ended(), Some(EndKind::Notice));
    assert_eq!(op.shown.info, "3 items completed");
    let end = wake_to_wake(&mut dock, 0.0, 10.0);
    assert!(dock.op(1).is_none());
    assert!((end - 4.0 - FADE).abs() < 1e-6);
}

#[test]
fn an_untimed_cancel_stalls_eight_seconds_after_the_next_tick() {
    let mut dock = Dock::new();
    let mut tx = Tx::default();
    dock.start(1, copy(1), &mut tx);
    dock.tick(0.0, &mut tx);
    assert!(dock.cancel_untimed(1));
    assert!(!dock.cancel_untimed(1), "once");
    assert!(
        dock.wants_wake().is_some(),
        "the views mount a beacon until the next tick"
    );
    let end = wake_to_wake(&mut dock, 1.0, 20.0);
    assert!(dock.wants_wake().is_none());
    assert_eq!(dock.op(1).unwrap().title(), "Device not responding");
    assert!((end - 9.0).abs() < 1e-6, "{end}");
}

#[test]
fn jobs_words_follow_strata() {
    let w = JobsWords::default();
    let mut rows = vec![
        JobRow::new(1, "Resize", JobStatus::Running, 0.0),
        JobRow::new(2, "Resize", JobStatus::Running, 0.0),
        JobRow::new(3, "Batch rename", JobStatus::Queued, 0.0),
    ];
    assert_eq!(
        jobs::indicator(&rows, &w).as_deref(),
        Some("2 jobs running · 1 queued")
    );
    for r in &mut rows {
        r.status = JobStatus::Succeeded;
    }
    assert_eq!(
        jobs::indicator(&rows, &w).as_deref(),
        Some("3 jobs finished")
    );
    rows[0].status = JobStatus::Failed;
    assert_eq!(
        jobs::indicator(&rows, &w).as_deref(),
        Some("3 jobs finished · failures")
    );
    assert_eq!(jobs::indicator(&[], &w), None, "no jobs: no button");
    let cancelling = vec![JobRow::new(1, "Resize", JobStatus::Cancelling, 0.0)];
    assert_eq!(
        jobs::indicator(&cancelling, &w).as_deref(),
        Some("1 job running"),
        "a job cancelling still runs until it stops"
    );
    assert_eq!(jobs::per_item_fraction(2, 10, Some(0.5)), Some(0.25));
    assert_eq!(jobs::per_item_fraction(0, 0, None), None);
}

#[test]
fn terminal_sequences_are_stripped_from_output() {
    assert_eq!(
        strip_terminal_sequences("\u{1b}[1;32mok\u{1b}[0m done"),
        "ok done"
    );
    assert_eq!(
        strip_terminal_sequences("\u{1b}]0;title\u{7}a\tb\nc\r"),
        "a\tb\nc"
    );
    assert_eq!(strip_terminal_sequences("x\u{1b}]8;;url\u{1b}\\y"), "xy");
}

#[test]
fn the_jobs_clock_ticks_each_second_only_while_open_with_a_running_job() {
    let mut st = jobs::JobsState::new();
    let rows = vec![JobRow::new(1, "Resize", JobStatus::Running, 0.3)];
    let mut tx = Tx::default();
    assert!(!st.tick(1.0, &rows, &mut tx));
    assert!(st.due().is_none(), "closed: no wakes");
    st.open(&mut tx);
    assert!(st.tick(1.0, &rows, &mut tx), "opening refreshes the clock");
    let due = st.due().unwrap();
    assert!(
        (due - 1.3).abs() < 1e-6,
        "the next whole second of elapsed time: {due}"
    );
    assert!(!st.tick(1.1, &rows, &mut tx), "nothing moves before it");
    assert!(st.tick(due, &rows, &mut tx));
    st.close();
    st.tick(5.0, &rows, &mut tx);
    assert!(st.due().is_none());
}

#[test]
fn a_card_that_finishes_under_the_pointer_starts_its_countdown_paused() {
    let mut dock = Dock::new();
    let mut tx = Tx::default();
    dock.start(1, copy(1), &mut tx);
    dock.tick(0.0, &mut tx);
    // The pointer arrives while the copy runs and rests there: Rune sends no second enter.
    dock.hover(1, true, &mut tx);
    dock.progress(1, transfer(10, 40, 1, 4), 0.5, &mut tx);
    dock.complete(1, "Copy complete", &mut tx);
    wake_to_wake(&mut dock, 1.0, 30.0);
    let op = dock.op(1).expect("the hovered card stays");
    assert_eq!(op.shown.ended.as_ref().unwrap().words, "paused");
    dock.hover(1, false, &mut tx);
    let end = wake_to_wake(&mut dock, 40.0, 10.0);
    assert!(dock.op(1).is_none());
    assert!(
        (end - 40.0 - 5.0 - FADE).abs() < 1e-6,
        "the whole 5 s: {end}"
    );
}

#[test]
fn a_second_completion_is_ignored_as_strata_ignores_it() {
    let mut dock = Dock::new();
    let mut tx = Tx::default();
    dock.start(1, copy(1), &mut tx);
    assert!(dock.complete(1, "Copy complete", &mut tx));
    dock.tick(0.0, &mut tx);
    dock.tick(3.0, &mut tx);
    assert!(
        dock.complete(1, "Copy complete again", &mut tx),
        "it still shows"
    );
    assert!(
        dock.close_as_notice(1, "Operation cancelled", "x", 4.0, &mut tx),
        "it still shows; a later notice doesn't replace it"
    );
    assert_eq!(dock.op(1).unwrap().title(), "Copy complete");
    let end = wake_to_wake(&mut dock, 3.0, 10.0);
    assert!(dock.op(1).is_none());
    assert!(
        (end - 5.0 - FADE).abs() < 1e-6,
        "the first countdown ran on: {end}"
    );
}

#[test]
fn a_resized_track_moves_the_fill_and_restarts_a_countdown_bar() {
    let mut dock = Dock::new();
    let mut tx = Tx::default();
    dock.start(1, copy(1), &mut tx);
    dock.progress(1, transfer(10, 40, 1, 4), 0.0, &mut tx);
    assert!(
        dock.set_track(1, 200.0, 4.0),
        "the first size needs the view"
    );
    assert_eq!(dock.op(1).unwrap().live.fill.get(), [0.0, 0.0, 50.0, 4.0]);
    assert!(
        !dock.set_track(1, 200.2, 4.0),
        "a move within half a point is no resize"
    );
    assert!(
        !dock.set_track(1, 220.0, 4.0),
        "a running card's fill is live: no commit"
    );
    assert_eq!(dock.op(1).unwrap().live.fill.get(), [0.0, 0.0, 55.0, 4.0]);
    dock.complete(1, "Copy complete", &mut tx);
    dock.tick(0.0, &mut tx);
    assert!(
        dock.set_track(1, 240.0, 4.0),
        "a counting card's bar restarts at the new width"
    );
}

#[test]
fn a_card_that_changes_shape_commits_at_once_inside_the_quarter_second() {
    let mut dock = Dock::new();
    let mut tx = Tx::default();
    dock.start(1, copy(1), &mut tx);
    assert!(dock.progress(1, transfer(10, 4_000, 1, 4), 0.0, &mut tx));
    assert!(
        !dock.progress(1, transfer(20, 4_000, 1, 4), 0.05, &mut tx),
        "a change of numbers waits"
    );
    // The flush to the device pulses the bar: a change of shape lands at once.
    let busy = transfer(4_000, 4_000, 4, 4).busy("Writing to device…");
    assert!(dock.progress(1, busy, 0.1, &mut tx));
    assert_eq!(dock.op(1).unwrap().shown.fraction, None);
}

#[test]
fn a_sample_after_completion_leaves_the_finished_card_alone() {
    let mut dock = Dock::new();
    let mut tx = Tx::default();
    dock.start(1, copy(1), &mut tx);
    dock.progress(1, transfer(10, 40, 1, 4), 0.0, &mut tx);
    dock.complete(1, "Copy complete", &mut tx);
    let before = dock.op(1).unwrap().shown.clone();
    assert!(!dock.progress(1, transfer(20, 40, 2, 4).current("late.jpg"), 0.5, &mut tx));
    let op = dock.op(1).unwrap();
    assert_eq!(op.shown, before);
    assert_eq!(&*op.live.percent.get(), "100%");
    assert_eq!(&*op.live.count.get(), "4/4");
}

#[test]
fn a_notice_shows_for_its_own_time() {
    let mut dock = Dock::new();
    let mut tx = Tx::default();
    dock.notice(
        Notice::new("Text size: 16px").status().shown_for(1.5),
        &mut tx,
    );
    let end = wake_to_wake(&mut dock, 0.0, 10.0);
    assert!(dock.is_empty());
    assert!((end - 1.5).abs() < 1e-6, "{end}");
}

#[test]
fn an_operation_in_the_dialog_leaves_the_dock_empty() {
    let mut dock = Dock::new();
    let mut tx = Tx::default();
    let mut spec = copy(1);
    spec.placement = Placement::Dialog;
    dock.start(1, spec, &mut tx);
    assert!(dock.op(1).is_some());
    assert!(dock.is_empty(), "the dialog shows it, not the dock");
}

#[test]
fn running_cards_and_job_rows_mark_themselves_busy_until_they_finish() {
    struct Host {
        look: strata_kit::look::Look,
        dock: Dock,
        jobs_ui: jobs::JobsState,
        rows: Vec<JobRow>,
    }

    fn view(s: &Host, _: &mut rune::Cx<Host>) -> rune::El {
        let mut layer = Vec::new();
        let button = jobs::Jobs::new(
            "jobs",
            |s: &Host| &s.jobs_ui,
            |s: &mut Host| &mut s.jobs_ui,
            |s: &Host| &s.rows,
        )
        .build(s, &s.look, &mut layer);
        DockView::new("dock", |s: &Host| &s.dock, |s: &mut Host| &mut s.dock)
            .build(s, &s.look, &mut layer);
        rune_kit::root(
            rune::col()
                .w_full()
                .h_full()
                .children(button.into_iter().collect::<Vec<_>>()),
            layer,
        )
    }

    fn a11y_node(rt: &rune::Runtime<Host>, key: &str) -> Option<(String, String, bool)> {
        let tree = rt.accessibility_tree();
        tree.nodes
            .iter()
            .find(|(_, n)| n.author_id() == Some(key))
            .map(|(_, n)| {
                (
                    n.label().unwrap_or_default().to_owned(),
                    n.description().unwrap_or_default().to_owned(),
                    n.is_busy(),
                )
            })
    }

    let mut host = Host {
        look: strata_kit::look::Look::fallback(false),
        dock: Dock::new(),
        jobs_ui: jobs::JobsState::new(),
        rows: vec![
            JobRow::new(1, "Resize", JobStatus::Running, 0.0),
            JobRow::new(2, "Archive", JobStatus::Queued, 0.0),
            JobRow::new(3, "Rename", JobStatus::Succeeded, 0.0),
        ],
    };
    let mut tx = Tx::default();
    host.dock.start(1, copy(1), &mut tx);
    let mut rt = rune::Runtime::new(host, view, (640.0, 480.0), rune::Env::new(false, 1.0));
    rt.frame(0.0);
    rt.frame(1.0 / 60.0);
    assert_eq!(a11y_node(&rt, "dock-card-1").map(|n| n.2), Some(true));
    assert_eq!(
        a11y_node(&rt, "jobs").map(|(label, desc, _)| (label, desc)),
        Some((
            "1 job running · 1 queued".to_owned(),
            "Show background jobs".to_owned(),
        ))
    );

    rt.update(|s, tx| {
        s.dock.complete(1, "Copy complete", tx);
    });
    rt.frame(1.0 / 60.0);
    assert_eq!(a11y_node(&rt, "dock-card-1").map(|n| n.2), Some(false));

    rt.update(|s, tx| s.jobs_ui.open(tx));
    rt.frame(1.0 / 60.0);
    let row1 = a11y_node(&rt, "jobs-row-1").expect("jobs-row-1");
    let row2 = a11y_node(&rt, "jobs-row-2").expect("jobs-row-2");
    let row3 = a11y_node(&rt, "jobs-row-3").expect("jobs-row-3");
    assert_eq!((row1.0.as_str(), row1.2), ("Resize", true));
    assert!(row1.1.contains("Running for "), "{:?}", row1.1);
    assert_eq!((row2.0.as_str(), row2.2), ("Archive", false));
    assert!(row2.1.contains("Queued"), "{:?}", row2.1);
    assert_eq!((row3.0.as_str(), row3.2), ("Rename", false));
    assert!(row3.1.contains("Done in "), "{:?}", row3.1);
}

#[test]
fn notice_card_pauses_on_focus_and_emits_action_or_dismissed() {
    struct Host {
        look: strata_kit::look::Look,
        dock: Dock,
        intents: Vec<DockIntent>,
    }

    fn view(s: &Host, _: &mut rune::Cx<Host>) -> rune::El {
        let mut layer = Vec::new();
        DockView::new("dock", |s: &Host| &s.dock, |s: &mut Host| &mut s.dock)
            .on_intent(|s: &mut Host, intent, _| s.intents.push(intent))
            .build(s, &s.look, &mut layer);
        rune_kit::root(rune::col().w_full().h_full(), layer)
    }

    let mut host = Host {
        look: strata_kit::look::Look::fallback(false),
        dock: Dock::new(),
        intents: Vec::new(),
    };
    let mut tx = Tx::default();
    host.dock.notice_card(
        7,
        NoticeCard {
            icon: IconName::Warning,
            title: "Items left by an interrupted operation".into(),
            text: "“music” holds originals.".into(),
            action: "Review".into(),
            shown_for: 15.0,
        },
        &mut tx,
    );
    host.dock.notice_card(
        8,
        NoticeCard {
            icon: IconName::Warning,
            title: "Items left by an interrupted operation".into(),
            text: "“docs” holds originals.".into(),
            action: "Review".into(),
            shown_for: 15.0,
        },
        &mut tx,
    );

    let mut rt = rune::Runtime::new(host, view, (640.0, 480.0), rune::Env::new(false, 1.0));
    rt.frame(0.0);
    rt.update(|s, tx| {
        s.dock.tick(0.0, tx);
    });
    rt.frame(1.0 / 60.0);

    // Focusing the Review button pauses the 15s countdown.
    rt.update(|_, tx| tx.focus("dock-card-7-complete", true));
    rt.frame(1.0 / 60.0);
    rt.update(|s, tx| {
        s.dock.tick(5.0, tx);
    });
    let ended = rt
        .state
        .dock
        .op(7)
        .expect("card 7 stays alive while focused")
        .shown
        .ended
        .as_ref()
        .expect("ended");
    assert!(ended.paused, "focusing Review pauses the countdown");
    assert_eq!(ended.words, "paused");

    // Clicking Review dismisses the card and emits DockIntent::Action.
    let review_rect = rt
        .elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some("dock-card-7-complete"))
        .expect("Review button")
        .visible;
    let cx = review_rect[0] + review_rect[2] / 2.0;
    let cy = review_rect[1] + review_rect[3] / 2.0;
    rt.pointer_move(cx, cy);
    rt.pointer_down(cx, cy);
    rt.pointer_up(cx, cy);
    rt.frame(1.0 / 60.0);
    assert!(rt.state.dock.op(7).is_none());
    assert_eq!(rt.state.intents, vec![DockIntent::Action(7)]);

    // Clicking the X button on card 8 emits DockIntent::Dismissed, not Action.
    let close_rect = rt
        .elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some("dock-card-8-cancel"))
        .expect("Close button")
        .visible;
    let cx = close_rect[0] + close_rect[2] / 2.0;
    let cy = close_rect[1] + close_rect[3] / 2.0;
    rt.pointer_move(cx, cy);
    rt.pointer_down(cx, cy);
    rt.pointer_up(cx, cy);
    rt.frame(1.0 / 60.0);
    assert!(rt.state.dock.op(8).is_none());
    assert_eq!(
        rt.state.intents,
        vec![DockIntent::Action(7), DockIntent::Dismissed(8)]
    );
}

#[test]
fn non_cancellable_op_disables_cancel_in_shown_and_refuses_cancel() {
    let mut dock = Dock::new();
    let mut tx = Tx::default();
    let mut spec = OpSpec::new(
        IconName::Shredder,
        "Formatting drive",
        "Do not unplug until formatting finishes.",
    );
    spec.cancellable = false;
    spec.destination = Some("Drive: USB (/dev/sdb1)".into());
    dock.start(9, spec, &mut tx);
    let op = dock.op(9).expect("running format op");
    assert!(!op.shown.cancel_enabled);
    assert!(!dock.cancel(9, &mut tx));
    assert!(dock.op(9).expect("still running").running());

    assert!(dock.complete_with_info(
        9,
        "Format complete",
        "The drive was formatted successfully.",
        &mut tx
    ));
    let op = dock.op(9).expect("completed op");
    assert_eq!(op.shown.title, "Format complete");
    assert_eq!(op.shown.info, "The drive was formatted successfully.");
    assert_eq!(
        op.spec.destination.as_deref(),
        Some("Drive: USB (/dev/sdb1)")
    );
}

fn find_el(elements: &[rune::ElementInfo], key: &str) -> rune::ElementInfo {
    elements
        .iter()
        .find(|e| e.key.as_deref() == Some(key))
        .cloned()
        .unwrap_or_else(|| panic!("missing element {key}"))
}

fn assert_text_inside(el: &rune::ElementInfo, min_x: f32, max_x: f32, label: &str) {
    let [text_w, _] = el
        .text_size
        .unwrap_or_else(|| panic!("{label}: missing laid-out text_size"));
    assert!(
        el.rect[0] >= min_x - 0.5 && el.rect[0] + el.rect[2] <= max_x + 0.5,
        "{label}: box {:?} (text={:?}, text_size={:?}) escapes [{min_x:.1}, {max_x:.1}]",
        el.rect,
        el.text,
        el.text_size
    );
    assert!(
        text_w <= el.rect[2] + 0.5 && el.rect[0] + text_w <= max_x + 0.5,
        "{label}: laid-out text width {text_w:.1} overflows box {:?} or max_x {max_x:.1}",
        el.rect
    );
}

fn assert_dock_card_contained(
    elements: &[rune::ElementInfo],
    key: &str,
    phase: &str,
    expect_pin: bool,
) {
    let card = find_el(elements, key);
    let title = find_el(elements, &format!("{key}-title"));
    let info = find_el(elements, &format!("{key}-info"));
    let count = find_el(elements, &format!("{key}-count"));
    let dest = find_el(elements, &format!("{key}-destination"));
    let cancel = find_el(elements, &format!("{key}-cancel"));

    assert!(card.clips, "{phase}: card must clip overflowing children");
    assert!(
        card.rect[2] >= view::CARD_MIN_WIDTH - 0.5 && card.rect[2] <= view::CARD_MAX_WIDTH + 0.5,
        "{phase}: card width {:.1} outside [{}, {}]",
        card.rect[2],
        view::CARD_MIN_WIDTH,
        view::CARD_MAX_WIDTH
    );
    let inner_left = card.rect[0] + card.inset[0];
    let inner_right = card.rect[0] + card.rect[2] - card.inset[2];
    let first_action_left = if expect_pin {
        find_el(elements, &format!("{key}-pin")).rect[0]
    } else {
        cancel.rect[0]
    };

    assert_text_inside(
        &title,
        inner_left,
        first_action_left,
        &format!("{phase} title"),
    );
    assert_text_inside(&info, inner_left, count.rect[0], &format!("{phase} info"));
    assert!(
        info.truncate && info.text_cut,
        "{phase}: long info must elide instead of overflowing"
    );
    assert_text_inside(
        &count,
        info.rect[0] + info.rect[2],
        inner_right,
        &format!("{phase} count"),
    );
    assert_text_inside(
        &dest,
        inner_left,
        inner_right,
        &format!("{phase} destination"),
    );
    assert!(
        dest.truncate && dest.text_cut,
        "{phase}: long destination must elide instead of overflowing"
    );
    assert!(
        cancel.rect[0] + cancel.rect[2] <= inner_right + 0.5,
        "{phase}: cancel button {:?} escapes card inner_right {inner_right:.1}",
        cancel.rect
    );
}

#[test]
fn dock_cards_and_notices_keep_long_unspaced_names_within_inner_bounds() {
    struct Host {
        look: strata_kit::look::Look,
        dock: Dock,
    }

    fn view(s: &Host, _: &mut rune::Cx<Host>) -> rune::El {
        let mut layer = Vec::new();
        DockView::new("dock", |s: &Host| &s.dock, |s: &mut Host| &mut s.dock)
            .build(s, &s.look, &mut layer);
        rune_kit::root(rune::col().w_full().h_full(), layer)
    }

    let long_name = "very_long_unspaced_item_name_for_progress_dock_overflow_truncation_regression_test_0123456789_abcdef";
    assert_eq!(long_name.len(), 100);
    let long_dest = format!("→ {long_name}");
    let long_title = format!("Compressing_{long_name}");

    for viewport in [(1200.0, 760.0), (360.0, 360.0)] {
        let mut host = Host {
            look: strata_kit::look::Look::fallback(false),
            dock: Dock::new(),
        };
        let mut tx = Tx::default();
        let mut spec = OpSpec::new(IconName::Archive, &long_title, long_name);
        spec.transfer = true;
        spec.destination = Some(long_dest.clone());
        host.dock.start(1, spec, &mut tx);
        host.dock.progress(
            1,
            transfer(12_000_000, 40_000_000, 3, 10).current(long_name),
            1.0,
            &mut tx,
        );
        host.dock.notice_card(
            2,
            NoticeCard {
                icon: IconName::Warning,
                title: "Items left by an interrupted operation".into(),
                text: format!(
                    "“{long_name}” holds originals that an interrupted operation set aside."
                ),
                action: "Review".into(),
                shown_for: 15.0,
            },
            &mut tx,
        );
        host.dock
            .notice(Notice::new(long_name).heading(long_title.clone()), &mut tx);
        host.dock
            .notice(Notice::new(long_name).status().joins(), &mut tx);

        let mut rt = rune::Runtime::new(host, view, viewport, rune::Env::new(true, 1.0));
        rt.frame(0.0);
        rt.frame(1.0 / 60.0);

        let elements = rt.elements();
        assert_dock_card_contained(
            &elements,
            "dock-card-1",
            &format!("running {viewport:?}"),
            false,
        );
        let notice_card = find_el(&elements, "dock-card-2");
        assert!(notice_card.clips);
        assert_text_inside(
            &find_el(&elements, "dock-card-2-info"),
            notice_card.rect[0] + notice_card.inset[0],
            notice_card.rect[0] + notice_card.rect[2] - notice_card.inset[2],
            &format!("notice card info {viewport:?}"),
        );
        for notice_id in [1, 2] {
            let notice = find_el(&elements, &format!("dock-notice-{notice_id}"));
            let n_left = notice.rect[0] + notice.inset[0];
            let n_right = notice.rect[0] + notice.rect[2] - notice.inset[2];
            assert!(notice.clips, "notice {notice_id} must clip");
            assert!(notice.rect[2] <= view::CARD_MAX_WIDTH + 0.5);
            assert_text_inside(
                &find_el(&elements, &format!("dock-notice-{notice_id}-text")),
                n_left,
                n_right,
                &format!("notice {notice_id} body {viewport:?}"),
            );
            if notice_id == 1 {
                assert_text_inside(
                    &find_el(&elements, "dock-notice-1-heading"),
                    n_left,
                    n_right,
                    &format!("notice 1 heading {viewport:?}"),
                );
            }
        }

        // Completed and pinned state keeps the same containment with both pin and dismiss buttons.
        rt.update(|s, tx| {
            s.dock.complete(1, "Compression complete", tx);
            s.dock.toggle_pin(1, tx);
        });
        rt.frame(2.0 / 60.0);
        rt.frame(1.0);
        assert_dock_card_contained(
            &rt.elements(),
            "dock-card-1",
            &format!("completed+pinned {viewport:?}"),
            true,
        );
    }
}

#[test]
fn progress_dialog_and_jobs_rows_keep_long_unspaced_names_within_bounds() {
    struct Host {
        look: strata_kit::look::Look,
        dock: Dock,
        jobs_ui: jobs::JobsState,
        rows: Vec<JobRow>,
        show_dialog: bool,
    }

    fn view(s: &Host, _: &mut rune::Cx<Host>) -> rune::El {
        let mut layer = Vec::new();
        let button = jobs::Jobs::new(
            "jobs",
            |s: &Host| &s.jobs_ui,
            |s: &mut Host| &mut s.jobs_ui,
            |s: &Host| &s.rows,
        )
        .build(s, &s.look, &mut layer);
        if s.show_dialog {
            ProgressDialog::new(
                "progress-dialog",
                |s: &Host| &s.dock,
                |s: &mut Host| &mut s.dock,
                1,
            )
            .reduced_motion(true)
            .build(s, &s.look, &mut layer);
        }
        rune_kit::root(
            rune::col()
                .w_full()
                .h_full()
                .children(button.into_iter().collect::<Vec<_>>()),
            layer,
        )
    }

    let long_name = "very_long_unspaced_item_name_for_progress_dialog_and_jobs_overflow_regression_test_0123456789_abcdef";
    assert_eq!(long_name.len(), 100);

    let mut row = JobRow::new(1, long_name, JobStatus::Succeeded, 0.0);
    row.ended_at = Some(5.0);
    row.folder = format!("~/{long_name}");
    row.output = format!("/home/user/{long_name}/archive_output.tar.zst");
    row.created = Some(format!("Created: {long_name}.tar.zst"));

    let mut host = Host {
        look: strata_kit::look::Look::fallback(false),
        dock: Dock::new(),
        jobs_ui: jobs::JobsState::new(),
        rows: vec![row],
        show_dialog: true,
    };
    let mut tx = Tx::default();
    let mut spec = copy(1);
    spec.placement = Placement::Dialog;
    spec.info = long_name.into();
    host.dock.start(1, spec, &mut tx);
    host.dock.progress(
        1,
        transfer(12_000_000, 40_000_000, 3, 10)
            .current(long_name)
            .busy(long_name),
        1.0,
        &mut tx,
    );

    let mut rt = rune::Runtime::new(host, view, (1200.0, 760.0), rune::Env::new(true, 1.0));
    rt.frame(0.0);
    rt.frame(1.0 / 60.0);

    // Progress Dialog: items line middle-truncates before the rate/meta column inside the dialog,
    // and an overflowing live meta string truncates cleanly within RATE_WIDTH.
    let elements = rt.elements();
    let dialog = find_el(&elements, "progress-dialog-dialog");
    let items = find_el(&elements, "progress-dialog-items");
    let meta = find_el(&elements, "progress-dialog-meta");
    let dialog_left = dialog.rect[0] + dialog.inset[0];
    let dialog_right = dialog.rect[0] + dialog.rect[2] - dialog.inset[2];
    assert_text_inside(&items, dialog_left, meta.rect[0], "dialog items");
    assert!(
        items.truncate && items.text_cut,
        "long dialog items_line must elide"
    );
    assert_text_inside(
        &meta,
        items.rect[0] + items.rect[2],
        dialog_right,
        "dialog meta",
    );
    assert!(
        meta.truncate && meta.text_cut,
        "overflowing dialog meta must elide within RATE_WIDTH"
    );

    // Jobs modal: long name, meta, output, and created path all stay strictly inside the row.
    rt.update(|s, tx| {
        s.show_dialog = false;
        s.jobs_ui.open(tx);
        s.jobs_ui.toggle_details(1);
    });
    rt.frame(1.0 / 60.0);

    let elements = rt.elements();
    let list = find_el(&elements, "jobs-list");
    let job_row = find_el(&elements, "jobs-row-1");
    let name = find_el(&elements, "jobs-row-1-name");
    let status = find_el(&elements, "jobs-row-1-status");
    let row_meta = find_el(&elements, "jobs-row-1-meta");
    let output = find_el(&elements, "jobs-row-1-output");
    let created = find_el(&elements, "jobs-row-1-created");

    let row_left = job_row.rect[0] + job_row.inset[0];
    let row_right = job_row.rect[0] + job_row.rect[2] - job_row.inset[2];
    assert!(job_row.clips, "jobs row must clip");
    assert!(
        job_row.rect[0] + job_row.rect[2] <= list.rect[0] + list.rect[2] + 0.5,
        "jobs row {:?} escapes list {:?}",
        job_row.rect,
        list.rect
    );
    assert_text_inside(&name, row_left, status.rect[0], "jobs row name");
    assert!(name.truncate && name.text_cut, "long job name must elide");
    assert_text_inside(&row_meta, row_left, row_right, "jobs row meta");
    assert!(
        row_meta.truncate && row_meta.text_cut,
        "long job meta must elide"
    );
    assert_text_inside(&output, row_left, row_right, "jobs row output");
    assert_text_inside(&created, row_left, row_right, "jobs row created");
}

#[test]
fn warning_and_notice_cards_wrap_info_without_eliding_or_overflowing() {
    struct Host {
        look: strata_kit::look::Look,
        dock: Dock,
    }

    fn view(s: &Host, _: &mut rune::Cx<Host>) -> rune::El {
        let mut layer = Vec::new();
        DockView::new("dock", |s: &Host| &s.dock, |s: &mut Host| &mut s.dock)
            .build(s, &s.look, &mut layer);
        rune_kit::root(rune::col().w_full().h_full(), layer)
    }

    let mut host = Host {
        look: strata_kit::look::Look::fallback(false),
        dock: Dock::new(),
    };
    let mut tx = Tx::default();

    // 1. Cancelling transfer shows the multi-sentence still_writing safety warning.
    host.dock.start(1, copy(1), &mut tx);
    host.dock.cancel(1, &mut tx);

    // 2. Non-action EndKind::Notice card from close_as_notice.
    host.dock.start(2, copy(2), &mut tx);
    host.dock.close_as_notice(
        2,
        "Operation cancelled",
        "3 items were already written to the destination before cancellation took effect.",
        4.0,
        &mut tx,
    );

    // 3. Non-cancellable drive-formatting safety warning.
    let mut format_spec = OpSpec::new(
        IconName::Shredder,
        "Formatting drive",
        "Do not unplug the drive until formatting finishes completely.",
    );
    format_spec.cancellable = false;
    host.dock.start(3, format_spec, &mut tx);

    let mut rt = rune::Runtime::new(host, view, (1200.0, 760.0), rune::Env::new(true, 1.0));
    rt.frame(0.0);
    rt.frame(1.0 / 60.0);

    let elements = rt.elements();
    for (id, label) in [
        (1, "cancelling transfer warning"),
        (2, "close_as_notice prose"),
        (3, "non-cancellable drive format warning"),
    ] {
        let card = find_el(&elements, &format!("dock-card-{id}"));
        let info = find_el(&elements, &format!("dock-card-{id}-info"));
        let inner_left = card.rect[0] + card.inset[0];
        let inner_right = card.rect[0] + card.rect[2] - card.inset[2];
        assert!(
            info.wrap && !info.truncate && !info.text_cut,
            "{label}: safety/prose info must wrap cleanly instead of eliding (wrap={}, truncate={}, text_cut={})",
            info.wrap,
            info.truncate,
            info.text_cut
        );
        assert_text_inside(&info, inner_left, inner_right, label);
    }
}

#[test]
fn dock_view_return_focus_restores_target_on_enter_and_unmount() {
    struct Host {
        look: strata_kit::look::Look,
        dock: Dock,
        intents: Vec<DockIntent>,
    }

    fn view(s: &Host, _: &mut rune::Cx<Host>) -> rune::El {
        let mut layer = Vec::new();
        DockView::new("dock", |s: &Host| &s.dock, |s: &mut Host| &mut s.dock)
            .return_focus("listing")
            .on_intent(|s: &mut Host, intent, _| s.intents.push(intent))
            .build(s, &s.look, &mut layer);
        let root = rune::col()
            .w_full()
            .h_full()
            .child(rune::el().key("listing").focusable(true).size(200.0, 200.0))
            .child(
                rune::el()
                    .key("footer-shortcuts")
                    .focusable(true)
                    .size(120.0, 28.0),
            );
        rune_kit::root(root, layer)
    }

    let mut host = Host {
        look: strata_kit::look::Look::fallback(false),
        dock: Dock::new(),
        intents: Vec::new(),
    };
    let mut tx = Tx::default();
    host.dock.start(1, copy(1), &mut tx);
    host.dock.complete(1, "Copy complete", &mut tx);
    host.dock.start(2, copy(2), &mut tx);

    let mut rt = rune::Runtime::new(host, view, (640.0, 480.0), rune::Env::new(false, 1.0));
    rt.frame(0.0);
    rt.frame(1.0 / 60.0);

    // Focusing Complete and pressing Enter dismisses card 1 and returns focus to "listing".
    rt.update(|_, tx| tx.focus("dock-card-1-complete", true));
    rt.frame(1.0 / 60.0);
    rt.key(rune::KeyEvent::from(rune::Key::Enter));
    rt.frame(1.0 / 60.0);
    assert!(rt.state.dock.op(1).is_none());
    assert_eq!(rt.state.intents, vec![DockIntent::Dismissed(1)]);
    let mut focused = None;
    rt.update(|_, tx| focused = tx.focused().map(str::to_owned));
    assert_eq!(focused.as_deref(), Some("listing"));

    // Unmounting focused running card 2 also returns focus to "listing", not "footer-shortcuts".
    rt.update(|_, tx| tx.focus("dock-card-2-cancel", true));
    rt.frame(1.0 / 60.0);
    rt.update(|s, _| s.dock.remove(2));
    rt.frame(1.0 / 60.0);
    rt.update(|_, tx| focused = tx.focused().map(str::to_owned));
    assert_eq!(focused.as_deref(), Some("listing"));
}

#[test]
fn completed_card_pauses_countdown_on_keyboard_focus_and_resumes_on_blur() {
    struct Host {
        look: strata_kit::look::Look,
        dock: Dock,
    }

    fn view(s: &Host, _: &mut rune::Cx<Host>) -> rune::El {
        let mut layer = Vec::new();
        DockView::new("dock", |s: &Host| &s.dock, |s: &mut Host| &mut s.dock)
            .build(s, &s.look, &mut layer);
        let root = rune::col()
            .w_full()
            .h_full()
            .child(rune::el().key("listing").focusable(true).size(200.0, 200.0));
        rune_kit::root(root, layer)
    }

    let mut host = Host {
        look: strata_kit::look::Look::fallback(false),
        dock: Dock::new(),
    };
    let mut tx = Tx::default();
    host.dock.start(1, copy(1), &mut tx);
    host.dock.complete(1, "Copy complete", &mut tx);

    let mut rt = rune::Runtime::new(host, view, (640.0, 480.0), rune::Env::new(false, 1.0));
    rt.frame(0.0);
    rt.update(|s, tx| {
        s.dock.tick(0.0, tx);
        s.dock.tick(1.5, tx);
    });
    rt.frame(1.0 / 60.0);
    let ended = |rt: &rune::Runtime<Host>| {
        rt.state
            .dock
            .op(1)
            .expect("completed card 1")
            .shown
            .ended
            .clone()
            .expect("ended")
    };
    assert!(!ended(&rt).paused);
    assert_eq!(ended(&rt).words, "closing in 4s");

    // Focus Pin, Dismiss, and Complete in turn without pointer hover: countdown stays paused
    // well past the 5-second timeout.
    for (button, tick_at) in [
        ("dock-card-1-pin", 10.0),
        ("dock-card-1-cancel", 20.0),
        ("dock-card-1-complete", 30.0),
    ] {
        rt.update(|_, tx| tx.focus(button, true));
        rt.frame(1.0 / 60.0);
        rt.update(|s, tx| {
            s.dock.tick(1.5, tx);
            s.dock.tick(tick_at, tx);
        });
        rt.frame(1.0 / 60.0);
        let state = ended(&rt);
        assert!(state.paused, "{button}: countdown should be paused");
        assert_eq!(state.words, "paused", "{button}: footer text");
        let meta = find_el(&rt.elements(), "dock-card-1-meta");
        assert_eq!(meta.text.as_deref(), Some("· paused"), "{button}");
    }

    // Moving keyboard focus outside the card resumes the remaining 3.5 s countdown.
    rt.update(|_, tx| tx.focus("listing", true));
    rt.frame(1.0 / 60.0);
    assert!(!ended(&rt).paused, "blurring card resumes countdown");
    let end = wake_to_wake(&mut rt.state.dock, 40.0, 10.0);
    assert!(rt.state.dock.op(1).is_none());
    assert!(
        (end - 40.0 - 3.5 - FADE).abs() < 1e-6,
        "remaining 3.5 s after blur: {end}"
    );
}

#[test]
fn hover_and_focus_overlap_keep_completed_card_paused_until_both_leave() {
    for unhover_first in [true, false] {
        let mut dock = Dock::new();
        let mut tx = Tx::default();
        dock.start(1, copy(1), &mut tx);
        dock.complete(1, "Copy complete", &mut tx);
        dock.tick(0.0, &mut tx);
        dock.tick(1.2, &mut tx);

        if unhover_first {
            dock.hover(1, true, &mut tx);
            dock.tick(1.2, &mut tx);
            dock.focus(1, true, &mut tx);
            dock.tick(1.5, &mut tx);
            dock.hover(1, false, &mut tx);
        } else {
            dock.focus(1, true, &mut tx);
            dock.tick(1.2, &mut tx);
            dock.hover(1, true, &mut tx);
            dock.tick(1.5, &mut tx);
            dock.focus(1, false, &mut tx);
        }
        wake_to_wake(&mut dock, 1.5, 30.0);
        let op = dock
            .op(1)
            .expect("card stays alive while the other pause source remains");
        let ended = op.shown.ended.as_ref().expect("ended");
        assert!(ended.paused, "unhover_first={unhover_first}");
        assert_eq!(ended.words, "paused", "unhover_first={unhover_first}");

        if unhover_first {
            dock.focus(1, false, &mut tx);
        } else {
            dock.hover(1, false, &mut tx);
        }
        let end = wake_to_wake(&mut dock, 40.0, 10.0);
        assert!(dock.op(1).is_none());
        assert!(
            (end - 40.0 - 3.8 - FADE).abs() < 1e-6,
            "unhover_first={unhover_first}: remaining 3.8 s ended at {end}"
        );
    }
}

#[test]
fn a_card_that_finishes_with_keyboard_focus_starts_its_countdown_paused() {
    struct Host {
        look: strata_kit::look::Look,
        dock: Dock,
    }

    fn view(s: &Host, _: &mut rune::Cx<Host>) -> rune::El {
        let mut layer = Vec::new();
        DockView::new("dock", |s: &Host| &s.dock, |s: &mut Host| &mut s.dock)
            .build(s, &s.look, &mut layer);
        let root = rune::col()
            .w_full()
            .h_full()
            .child(rune::el().key("listing").focusable(true).size(200.0, 200.0));
        rune_kit::root(root, layer)
    }

    let mut host = Host {
        look: strata_kit::look::Look::fallback(false),
        dock: Dock::new(),
    };
    let mut tx = Tx::default();
    host.dock.start(1, copy(1), &mut tx);

    let mut rt = rune::Runtime::new(host, view, (640.0, 480.0), rune::Env::new(false, 1.0));
    rt.frame(0.0);
    rt.update(|_, tx| tx.focus("dock-card-1-cancel", true));
    rt.frame(1.0 / 60.0);
    rt.update(|s, tx| {
        s.dock.complete(1, "Copy complete", tx);
    });
    rt.frame(1.0 / 60.0);

    wake_to_wake(&mut rt.state.dock, 1.0, 30.0);
    let ended = rt
        .state
        .dock
        .op(1)
        .expect("focused card stays alive after completion")
        .shown
        .ended
        .as_ref()
        .expect("ended");
    assert!(ended.paused);
    assert_eq!(ended.words, "paused");

    rt.update(|_, tx| tx.focus("listing", true));
    rt.frame(1.0 / 60.0);
    let end = wake_to_wake(&mut rt.state.dock, 40.0, 10.0);
    assert!(rt.state.dock.op(1).is_none());
    assert!(
        (end - 40.0 - 5.0 - FADE).abs() < 1e-6,
        "full 5 s after blur: {end}"
    );
}

#[test]
fn dock_header_buttons_omit_duplicate_a11y_descriptions_while_keeping_tooltips() {
    struct Host {
        look: strata_kit::look::Look,
        dock: Dock,
    }
    fn view(s: &Host, _: &mut rune::Cx<Host>) -> rune::El {
        let mut layer = Vec::new();
        DockView::new("dock", |s: &Host| &s.dock, |s: &mut Host| &mut s.dock)
            .build(s, &s.look, &mut layer);
        rune_kit::root(rune::col().w_full().h_full(), layer)
    }

    let mut host = Host {
        look: strata_kit::look::Look::fallback(false),
        dock: Dock::new(),
    };
    let mut tx = Tx::default();
    host.dock.start(1, copy(1), &mut tx);
    host.dock.complete(1, "Copy complete", &mut tx);
    let mut delete_spec = OpSpec::new(IconName::Trash, "Deleting items", "archive.tar");
    delete_spec.cancel_label = "Cancel deleting".into();
    host.dock.start(2, delete_spec, &mut tx);
    // Default `cancel_label` matches `Words::default().cancel_operation`.
    host.dock.start(3, copy(3), &mut tx);

    let mut rt = rune::Runtime::new(host, view, (640.0, 480.0), rune::Env::new(false, 1.0));
    rt.frame(0.0);
    rt.frame(1.0 / 60.0);

    let tree = rt.accessibility_tree();
    let expected = [
        ("dock-card-1-pin", "Keep notification", None),
        ("dock-card-1-cancel", "Dismiss notification", None),
        (
            "dock-card-1-complete",
            "Dismiss completed notification",
            None,
        ),
        (
            "dock-card-2-cancel",
            "Cancel deleting",
            Some("Cancel operation"),
        ),
        ("dock-card-3-cancel", "Cancel operation", None),
    ];
    for (key, name, desc) in expected {
        let (_, node) = tree
            .nodes
            .iter()
            .find(|(_, n)| n.author_id() == Some(key))
            .unwrap_or_else(|| panic!("missing a11y node {key}"));
        assert_eq!(
            (node.label(), node.description()),
            (Some(name), desc),
            "{key}"
        );
    }
    for (_, node) in &tree.nodes {
        if node.role() == rune::accesskit::Role::Button {
            assert!(
                node.description().is_none_or(|d| node.label() != Some(d)),
                "button {:?} duplicated name into description: {:?}",
                node.author_id(),
                node.label()
            );
        }
    }

    let mut now = 1.0;
    for (key, expected_tip) in [
        ("dock-card-1-pin", "Keep notification"),
        ("dock-card-1-cancel", "Dismiss notification"),
        ("dock-card-2-cancel", "Cancel operation"),
        ("dock-card-3-cancel", "Cancel operation"),
    ] {
        let rect = find_el(&rt.elements(), key).visible;
        rt.pointer_move(rect[0] + rect[2] / 2.0, rect[1] + rect[3] / 2.0);
        now += 1.0 / 60.0;
        rt.frame(now);
        now += rt.help_delay + 0.1;
        rt.frame(now);
        assert_eq!(
            rt.help_tooltip().map(|(tip, _)| tip),
            Some(expected_tip),
            "{key}: hover tooltip should remain visible"
        );
    }
}

#[test]
fn jobs_escape_returns_focus_to_fallback_when_opened_programmatically_and_to_trigger_when_toggled()
{
    struct Host {
        look: strata_kit::look::Look,
        jobs_ui: jobs::JobsState,
        rows: Vec<JobRow>,
    }

    fn view(s: &Host, _: &mut rune::Cx<Host>) -> rune::El {
        let mut layer = Vec::new();
        let button = jobs::Jobs::new(
            "jobs",
            |s: &Host| &s.jobs_ui,
            |s: &mut Host| &mut s.jobs_ui,
            |s: &Host| &s.rows,
        )
        .return_focus("listing")
        .build(s, &s.look, &mut layer);
        let root = rune::col()
            .w_full()
            .h_full()
            .child(rune::el().key("listing").focusable(true).size(200.0, 200.0))
            .children(button.into_iter().collect::<Vec<_>>());
        rune_kit::root(root, layer)
    }

    let focused_key = |rt: &mut rune::Runtime<Host>| -> Option<String> {
        let mut focused = None;
        rt.update(|_, tx| focused = tx.focused().map(str::to_owned));
        focused
    };

    let host = Host {
        look: strata_kit::look::Look::fallback(false),
        jobs_ui: jobs::JobsState::new(),
        rows: vec![JobRow::new(1, "Resize", JobStatus::Succeeded, 0.0)],
    };
    let mut rt = rune::Runtime::new(host, view, (640.0, 480.0), rune::Env::new(true, 1.0));
    rt.frame(0.0);
    rt.frame(1.0 / 60.0);

    // 1. Opening Jobs programmatically (as custom-action launch does) returns focus to `listing`
    //    on Escape even while rows remain.
    rt.update(|s, tx| {
        tx.focus("listing", true);
        s.jobs_ui.open(tx);
    });
    rt.frame(1.0 / 60.0);
    assert!(rt.state.jobs_ui.is_open());
    rt.key(rune::KeyEvent::from(rune::Key::Escape));
    rt.frame(1.0 / 60.0);
    assert!(!rt.state.jobs_ui.is_open());
    assert_eq!(
        focused_key(&mut rt).as_deref(),
        Some("listing"),
        "programmatically opened Jobs must return focus to listing on Escape"
    );

    // 2. Activating the footer Jobs trigger button returns focus to `jobs` on Escape while rows
    //    remain, following APG disclosure/popover focus return.
    rt.update(|_, tx| tx.focus("jobs", true));
    rt.frame(1.0 / 60.0);
    rt.key(rune::KeyEvent::from(rune::Key::Enter));
    rt.frame(1.0 / 60.0);
    assert!(rt.state.jobs_ui.is_open());
    rt.key(rune::KeyEvent::from(rune::Key::Escape));
    rt.frame(1.0 / 60.0);
    assert!(!rt.state.jobs_ui.is_open());
    assert_eq!(
        focused_key(&mut rt).as_deref(),
        Some("jobs"),
        "trigger-opened Jobs must return focus to the jobs trigger while rows exist"
    );

    // 3. When all rows disappear while trigger-opened, closing falls back to `listing` because
    //    the footer trigger unmounts.
    rt.key(rune::KeyEvent::from(rune::Key::Enter));
    rt.frame(1.0 / 60.0);
    assert!(rt.state.jobs_ui.is_open());
    rt.update(|s, _| s.rows.clear());
    rt.frame(1.0 / 60.0);
    rt.key(rune::KeyEvent::from(rune::Key::Escape));
    rt.frame(1.0 / 60.0);
    assert!(!rt.state.jobs_ui.is_open());
    assert_eq!(
        focused_key(&mut rt).as_deref(),
        Some("listing"),
        "closing an emptied Jobs popover must fall back to listing"
    );
}
