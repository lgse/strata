// SPDX-License-Identifier: MIT

mod perf;
mod runtime;

use super::*;
use crate::contract::{EntryId, EntryKind, ListEntry, ListSource, ThumbKey};

const S4: Step = Step::new(4);
const S8: Step = Step::new(8);
const S16: Step = Step::new(16);

fn key(i: usize) -> ThumbKey {
    ThumbKey::new(1000 + i as u64)
}
fn index(k: ThumbKey) -> usize {
    (k.get() - 1000) as usize
}
fn view(r: std::ops::Range<usize>) -> Viewport {
    Viewport::new(r, S4)
}
fn ready(st: &ThumbnailStore, i: usize) -> bool {
    matches!(st.state(key(i)), State::Ready { .. })
}
fn store(budget: usize) -> ThumbnailStore {
    ThumbnailStore::new(Settings::default().budget(budget))
}
fn source(n: usize, folders: &[usize]) -> ListSource {
    ListSource::new(
        (0..n)
            .map(|i| {
                let id = EntryId::new(i as u64 + 1);
                if folders.contains(&i) {
                    ListEntry::new(id, format!("folder {i}"), EntryKind::Folder, "folder")
                } else {
                    let mut e =
                        ListEntry::new(id, format!("img {i}"), EntryKind::File, "file_image");
                    e.thumbnail = Some(key(i));
                    e
                }
            })
            .collect(),
    )
}
fn image(step: Step) -> Outcome {
    let px = step.px();
    Outcome::Ready {
        width: px,
        height: px,
        rgba: vec![255; (px * px * 4) as usize],
    }
}
fn drain(st: &mut ThumbnailStore, now: f64) -> Vec<Request> {
    std::iter::from_fn(|| st.pop(now)).collect()
}
fn serve(st: &mut ThumbnailStore, now: f64) -> Vec<usize> {
    let mut order = Vec::new();
    while let Some(r) = st.pop(now) {
        assert!(order.len() < 10_000, "queue never drained");
        order.push(index(r.key));
        st.complete(r.ticket, image(r.step), now);
    }
    order
}

fn check_counts(st: &ThumbnailStore, op: usize) {
    let i = st.inner.borrow();
    let held = |k: &ThumbKey| {
        i.entries
            .get(k)
            .and_then(|e| e.held)
            .map_or(0, |h| h.bytes())
    };
    let sum: usize = i
        .entries
        .values()
        .filter_map(|e| e.held)
        .map(|h| h.bytes())
        .sum();
    let mut pinned: std::collections::HashSet<ThumbKey> = i.wanted.keys().copied().collect();
    pinned.extend(i.protected.iter().copied());
    assert!(
        sum == i.bytes
            && i.lru.len() == i.entries.values().filter(|e| e.held.is_some()).count()
            && pinned.iter().map(held).sum::<usize>() == i.pinned
            && i.margin_out.values().sum::<usize>() == i.margin_out_bytes
            && i.margin_out.keys().all(|k| i.in_flight.contains(k))
            && i.in_flight
                .iter()
                .all(|k| matches!(i.entries[k].job, store::Job::Requested { .. }))
            && (i.bytes <= i.settings.budget_bytes || i.bytes == i.protected_bytes()),
        "op {op}"
    );
}

#[test]
fn lru_eviction_handle_emptying_on_screen_protection_and_scroll_order() {
    let src = source(1000, &[]);
    let mut st = ThumbnailStore::new(Settings::default().budget(4 * 64).margin(0.0));
    let (v, h1) = (st.viewer(), st.thumb(key(1)));
    st.sync(v, &src, view(0..2));
    serve(&mut st, 0.0);
    st.sync(v, &src, view(2..4));
    serve(&mut st, 0.0);
    let _ = st.thumb(key(0));
    st.sync(v, &src, view(4..5));
    serve(&mut st, 0.0);
    assert!(
        !ready(&st, 1)
            && ready(&st, 0)
            && ready(&st, 2)
            && ready(&st, 3)
            && st.thumb(key(1)).epoch() == h1.epoch()
            && h1.pixels().size() == (0, 0)
            && h1.icon_alpha().get() == 1.0
    );

    // On-screen rows win over budget and evict once scrolled off.
    let mut st = store(2 * 64);
    let v = st.viewer();
    st.sync(v, &src, view(0..10));
    assert!(serve(&mut st, 0.0) == (0..10).collect::<Vec<_>>() && st.stats().bytes == 10 * 64);
    st.sync(v, &src, view(10..20));
    serve(&mut st, 0.0);
    assert!((0..10).all(|i| !ready(&st, i)) && (10..20).all(|i| ready(&st, i)));

    // Scroll direction, Ahead/Behind margin tiers, grid reflow direction preservation.
    let mut st = store(1 << 20);
    let v = st.viewer();
    st.sync(v, &src, view(0..8));
    serve(&mut st, 0.0);
    st.sync(v, &src, view(40..48));
    assert_eq!(
        (st.direction(v), serve(&mut st, 0.0)),
        (
            Direction::Down,
            vec![40, 41, 42, 43, 44, 45, 46, 47, 48, 49, 39, 38]
        )
    );
    st.sync(v, &src, view(20..28));
    let reqs = drain(&mut st, 0.0);
    assert!(
        st.direction(v) == Direction::Up
            && reqs.iter().map(|r| index(r.key)).collect::<Vec<_>>()
                == [20, 21, 22, 23, 24, 25, 26, 27, 19, 18, 28, 29]
            && reqs[8..].iter().map(|r| r.tier).collect::<Vec<_>>()
                == [Tier::Ahead, Tier::Ahead, Tier::Behind, Tier::Behind]
    );
    for (r, pl) in [(30..90, 6), (42..102, 6), (40..80, 4)] {
        st.sync(v, &src, Viewport::new(r, S4).per_line(pl));
    }
    assert_eq!(st.direction(v), Direction::Down);
}

#[test]
fn fuzz_budget_protection_and_still_view_drain_invariants() {
    let src = source(400, &[3, 50, 51]);
    for seed in [0x9e37_79b9_7f4a_7c15_u64, 0xdead_beef_cafe_f00d] {
        let mut rng = seed;
        let mut next = |m: u64| {
            rng ^= rng << 13;
            rng ^= rng >> 7;
            rng ^= rng << 17;
            rng % m
        };
        let mut st = store(40 * 64);
        let viewers = [st.viewer(), st.viewer()];
        let (mut out, mut now) = (Vec::<Ticket>::new(), 0.0);
        for op in 0..1500 {
            now += 0.05;
            let prot: Vec<ThumbKey> = st
                .inner
                .borrow()
                .protected
                .iter()
                .copied()
                .filter(|k| ready(&st, index(*k)))
                .collect();
            let mut relocated = false;
            match next(10) {
                0..=2 => {
                    let (v, start, s) = (
                        viewers[next(2) as usize],
                        next(380) as usize,
                        [S4, S4, S8, S16][next(4) as usize],
                    );
                    st.sync(
                        v,
                        &src,
                        Viewport::new(start..start + 1 + next(30) as usize, s)
                            .per_line(1 + next(3) as usize),
                    );
                }
                3..=4 => out.extend(st.pop(now).map(|r| r.ticket)),
                5..=6 if !out.is_empty() => {
                    let t = out.swap_remove(next(out.len() as u64) as usize);
                    let o = match next(8) {
                        0 => Outcome::Failed,
                        1 => Outcome::Stopped,
                        2 => Outcome::Ready {
                            width: 3,
                            height: 3,
                            rgba: vec![0; 5],
                        },
                        3 => {
                            let w = (t.step().px() / 2).max(1);
                            Outcome::Ready {
                                width: w,
                                height: 1,
                                rgba: vec![0; w as usize * 4],
                            }
                        }
                        _ => image(t.step()),
                    };
                    st.complete(t, o, now);
                }
                7 => {
                    let _ = st.thumb(key(next(400) as usize));
                }
                8 => match next(6) {
                    0 => {
                        st.set_enabled(next(2) == 0);
                    }
                    1 => relocated = st.relocate(key(next(400) as usize), key(next(500) as usize)),
                    2 => st.requeue_stopped(),
                    3 => {
                        st.set_step(
                            viewers[next(2) as usize],
                            &src,
                            [S4, S8, S16][next(3) as usize],
                        );
                    }
                    4 => {
                        let s = st
                            .settings()
                            .margin([0.0, 0.25, 0.5, 1.0][next(4) as usize]);
                        st.set_settings(s);
                    }
                    _ => {
                        let s = st.settings().budget((8 + next(200) as usize) * 64);
                        st.set_settings(s);
                    }
                },
                _ => {
                    let _ = st.take_cancelled();
                }
            }
            check_counts(&st, op);
            if !relocated {
                for k in prot {
                    if st.inner.borrow().protected.contains(&k)
                        && st.inner.borrow().entries.contains_key(&k)
                    {
                        assert!(ready(&st, index(k)), "op {op}: protected {k:?} evicted");
                    }
                }
            }
            if op % 150 == 149 {
                st.set_enabled(true);
                out.extend(drain(&mut st, now).into_iter().map(|r| r.ticket));
                for t in out.drain(..) {
                    st.complete(t, image(t.step()), now);
                }
                serve(&mut st, now);
                for forget in [false, true] {
                    {
                        let mut i = st.inner.borrow_mut();
                        i.dirty = true;
                        if forget {
                            i.deferred.clear();
                        }
                    }
                    while let Some(r) = st.pop(now) {
                        assert_eq!(
                            st.complete(r.ticket, image(r.step), now),
                            Landed::Dropped(Why::Budget)
                        );
                    }
                }
                check_counts(&st, op);
                st.requeue_stopped();
                let budget = st.settings().budget_bytes;
                let roomy = st.settings().budget(1 << 30);
                st.set_settings(roomy);
                now += 31.0;
                serve(&mut st, now);
                let inner = st.inner.borrow();
                assert!(
                    inner
                        .wanted
                        .iter()
                        .all(|(k, w)| inner.entries[k].held.is_some_and(|h| h.step == *w))
                );
                drop(inner);
                let tight = st.settings().budget(budget);
                st.set_settings(tight);
            }
        }
    }
}

#[test]
fn a_changed_files_image_stays_until_its_new_one_arrives_or_fails() {
    let src = source(4, &[]);
    let (failed, changed, again) = (key(0), ThumbKey::new(5000), ThumbKey::new(5001));
    for renders in [true, false] {
        let mut st = store(1 << 20);
        let v = st.viewer();
        st.sync(v, &src, view(0..1));
        serve(&mut st, 0.0);
        let shown = st.thumb(failed).epoch();
        assert!(st.supersede(failed, changed) && !st.supersede(failed, changed));
        assert!(st.supersede(changed, again));
        assert!(matches!(st.state(again), State::Ready { .. }));
        assert_eq!(st.thumb(again).epoch(), shown);

        let asked = drain(&mut st, 0.1);
        let asked: Vec<_> = asked.iter().filter(|r| r.key == again).collect();
        assert_eq!(asked.len(), 1);
        let outcome = match renders {
            true => image(asked[0].step),
            false => Outcome::Failed,
        };
        st.complete(asked[0].ticket, outcome, 0.2);
        assert_eq!(matches!(st.state(again), State::Ready { .. }), renders);
        assert!(drain(&mut st, 0.3).iter().all(|r| r.key != again));
    }

    // A file that failed before it changed is asked for again without waiting.
    let mut st = store(1 << 20);
    let v = st.viewer();
    st.sync(v, &src, view(0..1));
    for r in drain(&mut st, 0.0) {
        st.complete(r.ticket, Outcome::Failed, 0.0);
    }
    st.supersede(failed, changed);
    assert!(drain(&mut st, 0.1).iter().any(|r| r.key == changed));
}

#[test]
fn cancellation_backoff_toggle_relocate_upgrades_pruning_and_recovery() {
    let src = source(1000, &[]);
    let mut st = store(1 << 20);
    let v = st.viewer();
    st.sync(v, &src, view(0..10));
    let out = drain(&mut st, 0.0);
    st.sync(v, &src, view(500..510));
    assert!(
        out.len() == 13
            && st.take_cancelled().len() == 13
            && st.complete(out[0].ticket, image(S4), 0.1) == Landed::Dropped(Why::Cancelled)
            && st.state(key(0)) == State::Empty
    );

    // Rebound listing, failure 30s backoff, Stopped requeue, enable/disable toggle.
    let (mut st, mut src_mut) = (store(1 << 20), source(100, &[]));
    let v = st.viewer();
    st.sync(v, &src_mut, Viewport::new(0..10, S8));
    let out = drain(&mut st, 0.0);
    src_mut.retain(|e| e.id.get() % 2 == 0);
    st.resync(v, &src_mut, 2);
    assert!(
        st.take_cancelled()
            .iter()
            .all(|t| index(t.key()).is_multiple_of(2))
    );
    for r in out {
        st.complete(r.ticket, image(r.step), 0.1);
    }
    assert!(ready(&st, 1) && !ready(&st, 0));

    let mut st = store(1 << 20);
    let v = st.viewer();
    st.sync(v, &source(10, &[]), view(0..2));
    let (r0, r1) = (st.pop(0.0).unwrap(), st.pop(0.0).unwrap());
    assert!(
        st.complete(r0.ticket, Outcome::Failed, 1.0) == Landed::Failed
            && st.complete(r1.ticket, Outcome::Stopped, 1.0) == Landed::Stopped
            && drain(&mut st, 30.9).iter().all(|r| index(r.key) > 1)
            && st.pop(31.0).map(|r| index(r.key)) == Some(0)
    );
    st.requeue_stopped();
    assert_eq!(st.pop(31.0).map(|r| index(r.key)), Some(1));

    let mut st = store(1 << 20);
    let v = st.viewer();
    st.sync(v, &src, view(0..8));
    serve(&mut st, 0.0);
    st.sync(v, &src, view(8..16));
    let pending = drain(&mut st, 0.0);
    let ver = st.version(key(0));
    assert!(
        st.set_enabled(false)
            && !st.set_enabled(false)
            && st.version(key(0)) != ver
            && st.take_cancelled().len() == pending.len()
            && st.pop(0.0).is_none()
            && st.set_enabled(true)
            && (0..8).all(|i| ready(&st, i))
    );

    // Relocate preserves handle/protection; step upgrade waits; multi-viewer & slot reuse.
    let mut st = store(2 * 64);
    let v = st.viewer();
    st.sync(v, &src, view(0..4));
    serve(&mut st, 0.0);
    let (h0, prot, renamed) = (
        st.thumb(key(0)),
        st.stats().protected_bytes,
        ThumbKey::new(5000),
    );
    assert!(
        st.relocate(key(0), renamed)
            && !st.relocate(key(0), renamed)
            && st.thumb(renamed).epoch() == h0.epoch()
            && st.state(key(0)) == State::Empty
            && st.stats().protected_bytes == prot
    );

    let mut st = ThumbnailStore::new(Settings::default().margin(0.0));
    let a = st.viewer();
    st.sync(a, &src, view(0..4));
    let out = drain(&mut st, 0.0);
    st.set_step(a, &src, S8);
    assert!(drain(&mut st, 0.05).is_empty());
    for r in &out {
        st.complete(r.ticket, image(r.step), 0.1);
    }
    let again = drain(&mut st, 60.0);
    assert!(again.len() == 4 && again.iter().all(|r| r.step == S8));

    let mut st = store(1 << 20);
    let (a, b) = (st.viewer(), st.viewer());
    st.sync(a, &src, Viewport::new(0..4, S4));
    st.sync(b, &src, Viewport::new(2..6, S16));
    assert_eq!(
        drain(&mut st, 60.0)
            .iter()
            .find(|r| index(r.key) == 2)
            .unwrap()
            .step,
        S16
    );
    st.drop_viewer(b);
    let req = st.pop(60.0);
    assert!(st.take_cancelled().iter().all(|t| index(t.key()) >= 4) && req.is_none());
    let new = st.viewer();
    assert!(new == b && !st.resync(new, &src, 2));

    // Invalid outcomes, pruning, 4K O(N) scans, budget recovery, existing_thumb/ready_pixels.
    let mut st = store(1 << 20);
    let v = st.viewer();
    st.sync(v, &source(10, &[]), view(0..4));
    for bad in [
        Outcome::Ready {
            width: 0,
            height: 4,
            rgba: Vec::new(),
        },
        Outcome::Ready {
            width: 4,
            height: 4,
            rgba: vec![0; 3],
        },
        Outcome::Ready {
            width: 16,
            height: 2,
            rgba: vec![0; 128],
        },
        Outcome::Ready {
            width: u32::MAX,
            height: u32::MAX,
            rgba: Vec::new(),
        },
    ] {
        let r = st.pop(0.0).unwrap();
        assert!(
            st.complete(r.ticket, bad, 0.0) == Landed::Dropped(Why::Invalid)
                && matches!(st.state(r.key), State::Failed { .. })
        );
    }

    let mut st = store(1 << 20);
    st.set_prune_slack(50);
    let (src3k, v) = (source(3000, &[]), st.viewer());
    st.sync(v, &src3k, view(0..10));
    let (near, far, far_ver) = (st.thumb(key(40)), st.thumb(key(900)), st.version(key(900)));
    for i in 0..200 {
        let _ = st.thumb(key(1500 + i));
    }
    assert!(
        st.sync(v, &src3k, view(20..30))
            && st.thumb(key(40)).epoch() == near.epoch()
            && st.thumb(key(900)).epoch() != far.epoch()
            && st.version(key(900)) != far_ver
    );

    let mut st = store(1 << 30);
    let v = st.viewer();
    st.sync(
        v,
        &source(20_000, &[]),
        Viewport::new(0..3600, S4).per_line(80),
    );
    let s0 = st.inner.borrow().scans;
    let served = serve(&mut st, 0.0).len();
    let idle = st.inner.borrow().scans;
    assert!(idle - s0 <= 3 * served && st.pop(0.0).is_none() && st.inner.borrow().scans == idle);

    let src100 = source(100, &[]);
    let mut st = ThumbnailStore::new(Settings::default().budget(256).margin(1.0));
    let (a, b) = (st.viewer(), st.viewer());
    st.sync(a, &src100, view(10..11));
    let a_out = drain(&mut st, 0.0);
    st.sync(b, &src100, view(50..54));
    serve(&mut st, 0.0);
    assert!(
        a_out
            .into_iter()
            .filter(|r| st.complete(r.ticket, image(r.step), 0.0) == Landed::Dropped(Why::Budget))
            .count()
            > 0
    );
    st.drop_viewer(b);
    st.sync(a, &src100, view(10..11));
    serve(&mut st, 1.0);
    assert!(ready(&st, 9) && ready(&st, 11));

    let mut st = ThumbnailStore::default();
    let (v, k) = (st.viewer(), key(0));
    assert!(st.existing_thumb(k).is_none() && st.take_skipped() && st.stats().entries == 0);
    st.sync(v, &source(1, &[]), Viewport::new(0..1, S16));
    let req = st.pop(0.0).unwrap();
    assert_eq!(
        st.complete(
            req.ticket,
            Outcome::Ready {
                width: 16,
                height: 9,
                rgba: vec![200; 16 * 9 * 4]
            },
            0.0
        ),
        Landed::Visible
    );
    assert_eq!(st.ready_pixels(k).unwrap().1, [16, 9]);
    st.set_enabled(false);
    assert!(st.ready_pixels(k).is_none());
}

#[test]
fn src_over_composites_translucent_selection_fills_over_opaque_background() {
    use rune::Color;

    let bg = Color {
        r: 0.1,
        g: 0.2,
        b: 0.3,
        a: 1.0,
    };
    let fg = Color {
        r: 0.9,
        g: 0.4,
        b: 0.5,
        a: 0.25,
    };
    let blended = src_over(fg, bg);
    assert!((blended.a - 1.0).abs() < 1e-6);
    assert!((blended.r - (0.9 * 0.25 + 0.1 * 0.75)).abs() < 1e-6);
    assert!((blended.g - (0.4 * 0.25 + 0.2 * 0.75)).abs() < 1e-6);
    assert!((blended.b - (0.5 * 0.25 + 0.3 * 0.75)).abs() < 1e-6);

    let opaque_fg = Color { a: 1.0, ..fg };
    assert_eq!(src_over(opaque_fg, bg), opaque_fg);
    assert_eq!(src_over(Color::TRANSPARENT, bg), bg);
    assert_eq!(
        src_over(Color::TRANSPARENT, Color::TRANSPARENT),
        Color::TRANSPARENT
    );
}
