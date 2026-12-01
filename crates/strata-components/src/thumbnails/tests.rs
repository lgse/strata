// SPDX-License-Identifier: MIT

mod perf;
mod runtime;

use super::*;
use crate::contract::{EntryId, EntryKind, ListEntry, ListSource, ThumbKey};

const S4: Step = Step::new(4);
const S8: Step = Step::new(8);
const S16: Step = Step::new(16);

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

fn key(i: usize) -> ThumbKey {
    ThumbKey::new(1000 + i as u64)
}
fn index(k: ThumbKey) -> usize {
    (k.get() - 1000) as usize
}
fn store(budget: usize) -> ThumbnailStore {
    ThumbnailStore::new(Settings {
        budget_bytes: budget,
        ..Settings::default()
    })
}
fn image(step: Step) -> Outcome {
    let px = step.px();
    Outcome::Ready {
        width: px,
        height: px,
        rgba: vec![255; (px * px * 4) as usize],
    }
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
fn drain(st: &mut ThumbnailStore, now: f64) -> Vec<Request> {
    std::iter::from_fn(|| st.pop(now)).collect()
}
fn ready(st: &ThumbnailStore, i: usize) -> bool {
    matches!(st.state(key(i)), State::Ready { .. })
}
fn view(r: std::ops::Range<usize>) -> Viewport {
    Viewport::new(r, S4)
}

fn check_counts(st: &ThumbnailStore, op: usize) {
    let inner = st.inner.borrow();
    let held = |k: &ThumbKey| {
        inner
            .entries
            .get(k)
            .and_then(|e| e.held)
            .map_or(0, |h| h.bytes())
    };
    let sum: usize = inner
        .entries
        .values()
        .filter_map(|e| e.held)
        .map(|h| h.bytes())
        .sum();
    assert_eq!(sum, inner.bytes, "op {op}: bytes");
    assert_eq!(
        inner.lru.len(),
        inner.entries.values().filter(|e| e.held.is_some()).count()
    );
    let mut pinned: std::collections::HashSet<ThumbKey> = inner.wanted.keys().copied().collect();
    pinned.extend(inner.protected.iter().copied());
    assert_eq!(
        pinned.iter().map(held).sum::<usize>(),
        inner.pinned,
        "op {op}: pinned"
    );
    assert_eq!(
        inner.margin_out.values().sum::<usize>(),
        inner.margin_out_bytes
    );
    assert!(inner.margin_out.keys().all(|k| inner.in_flight.contains(k)));
    assert!(
        inner
            .in_flight
            .iter()
            .all(|k| matches!(inner.entries[k].job, store::Job::Requested { .. }))
    );
    assert!(
        inner.bytes <= inner.settings.budget_bytes || inner.bytes == inner.protected_bytes(),
        "op {op}"
    );
}

#[test]
fn lru_eviction_handle_emptying_on_screen_protection_and_scroll_order() {
    let src = source(1000, &[]);
    let mut st = ThumbnailStore::new(Settings {
        budget_bytes: 4 * 64,
        margin: 0.0,
        ..Settings::default()
    });
    let v = st.viewer();
    st.sync(v, &src, view(0..2));
    serve(&mut st, 0.0);
    st.sync(v, &src, view(2..4));
    serve(&mut st, 0.0);
    let _ = st.thumb(key(0));
    st.sync(v, &src, view(4..5));
    serve(&mut st, 0.0);
    assert!(!ready(&st, 1) && ready(&st, 0) && ready(&st, 2) && ready(&st, 3));

    // Evicted image empties handle in place and restores icon alpha.
    let mut st = ThumbnailStore::new(Settings {
        budget_bytes: 64,
        margin: 0.0,
        ..Settings::default()
    });
    let v = st.viewer();
    let h0 = st.thumb(key(0));
    st.sync(v, &src, view(0..1));
    serve(&mut st, 0.0);
    assert_eq!((h0.pixels().size(), h0.icon_alpha().get()), ((4, 4), 0.0));
    st.sync(v, &src, view(1..2));
    serve(&mut st, 0.0);
    assert_eq!(
        (
            st.thumb(key(0)).epoch(),
            h0.pixels().size(),
            h0.icon_alpha().get()
        ),
        (h0.epoch(), (0, 0), 1.0)
    );

    // On-screen rows win over budget and evict once scrolled off.
    let mut st = store(2 * 64);
    let v = st.viewer();
    st.sync(v, &src, view(0..10));
    assert_eq!(serve(&mut st, 0.0), (0..10).collect::<Vec<_>>());
    assert!(st.stats().bytes == 10 * 64);
    st.sync(v, &src, view(10..20));
    serve(&mut st, 0.0);
    assert!((0..10).all(|i| !ready(&st, i)) && (10..20).all(|i| ready(&st, i)));

    // Scroll direction, Ahead/Behind margin tiers, grid lines, and reflow direction preservation.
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
    assert_eq!(st.direction(v), Direction::Up);
    assert_eq!(
        reqs.iter().map(|r| index(r.key)).collect::<Vec<_>>(),
        [20, 21, 22, 23, 24, 25, 26, 27, 19, 18, 28, 29]
    );
    assert_eq!(
        reqs[8..].iter().map(|r| r.tier).collect::<Vec<_>>(),
        [Tier::Ahead, Tier::Ahead, Tier::Behind, Tier::Behind]
    );

    let mut st = store(1 << 20);
    let v = st.viewer();
    st.sync(v, &src, view(100..116).per_line(4));
    serve(&mut st, 0.0);
    st.sync(v, &src, view(80..96).per_line(4));
    let want: Vec<usize> = (80..96).chain(76..80).collect();
    assert_eq!(
        drain(&mut st, 0.0)
            .iter()
            .map(|r| index(r.key))
            .collect::<Vec<_>>(),
        want
    );
    st.sync(v, &src, Viewport::new(30..90, S4).per_line(6));
    st.sync(v, &src, Viewport::new(42..102, S4).per_line(6));
    st.sync(v, &src, Viewport::new(40..80, S4).per_line(4));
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
                    let outcome = match next(8) {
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
                    st.complete(t, outcome, now);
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
                        let mut inner = st.inner.borrow_mut();
                        inner.dirty = true;
                        if forget {
                            inner.deferred.clear();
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
fn cancellation_rebind_backoff_toggle_relocate_upgrades_and_slots() {
    let src = source(1000, &[]);
    let mut st = store(1 << 20);
    let v = st.viewer();
    st.sync(v, &src, view(0..10));
    let out = drain(&mut st, 0.0);
    assert_eq!(out.len(), 13);
    st.sync(v, &src, view(500..510));
    assert_eq!(st.take_cancelled().len(), 13);
    assert_eq!(
        st.complete(out[0].ticket, image(S4), 0.1),
        Landed::Dropped(Why::Cancelled)
    );
    assert_eq!(st.state(key(0)), State::Empty);

    // Rebound listing cancels removed entries and routes completions cleanly.
    let mut st = store(1 << 20);
    let mut src_mut = source(100, &[]);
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
        let w = 1 + (index(r.key) % 8) as u32;
        st.complete(
            r.ticket,
            Outcome::Ready {
                width: w,
                height: 1,
                rgba: vec![0; w as usize * 4],
            },
            0.1,
        );
    }
    assert_eq!(st.thumb(key(1)).pixels().size(), (2, 1));

    // Failure 30 s backoff, Stopped requeue, and enable/disable lifecycle.
    let src10 = source(10, &[]);
    let mut st = store(1 << 20);
    let v = st.viewer();
    st.sync(v, &src10, view(0..1));
    let r = st.pop(0.0).unwrap();
    assert_eq!(st.complete(r.ticket, Outcome::Failed, 1.0), Landed::Failed);
    assert!(
        drain(&mut st, 30.9).iter().all(|r| index(r.key) != 0)
            && st.pop(31.0).map(|r| index(r.key)) == Some(0)
    );

    let mut st = store(1 << 20);
    let v = st.viewer();
    st.sync(v, &src10, view(0..1));
    let r = st.pop(0.0).unwrap();
    assert_eq!(
        st.complete(r.ticket, Outcome::Stopped, 0.0),
        Landed::Stopped
    );
    assert!(drain(&mut st, 100.0).iter().all(|r| index(r.key) != 0));
    st.requeue_stopped();
    assert_eq!(st.pop(100.0).map(|r| index(r.key)), Some(0));

    let mut st = store(1 << 20);
    let v = st.viewer();
    st.sync(v, &src, view(0..8));
    serve(&mut st, 0.0);
    st.sync(v, &src, view(8..16));
    let pending = drain(&mut st, 0.0);
    let ver = st.version(key(0));
    assert!(st.set_enabled(false) && !st.set_enabled(false) && st.version(key(0)) != ver);
    assert_eq!(st.take_cancelled().len(), pending.len());
    assert!(st.pop(0.0).is_none() && st.set_enabled(true) && (0..8).all(|i| ready(&st, i)));

    // Relocate preserves handles/protection; step upgrades prioritize fresh items & re-request after in-flight finishes; viewer slots reuse cleanly.
    let mut st = store(2 * 64);
    let v = st.viewer();
    st.sync(v, &src, view(0..4));
    serve(&mut st, 0.0);
    let (h0, prot_before, renamed) = (
        st.thumb(key(0)),
        st.stats().protected_bytes,
        ThumbKey::new(5000),
    );
    assert!(st.relocate(key(0), renamed) && !st.relocate(key(0), renamed));
    assert_eq!(
        (
            st.thumb(renamed).epoch(),
            st.state(key(0)),
            st.stats().protected_bytes
        ),
        (h0.epoch(), State::Empty, prot_before)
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
    assert!(again.iter().all(|r| r.step == S8) && again.len() == 4);

    let mut st = store(1 << 20);
    let (a, b) = (st.viewer(), st.viewer());
    st.sync(a, &src, Viewport::new(0..4, S4));
    st.sync(b, &src, Viewport::new(2..6, S16));
    let reqs = drain(&mut st, 60.0);
    assert_eq!(reqs.iter().find(|r| index(r.key) == 2).unwrap().step, S16);
    st.drop_viewer(b);
    assert!(st.take_cancelled().iter().all(|t| index(t.key()) >= 4));
    let old = st.viewer();
    st.sync(old, &src, view(0..10));
    let req = st.pop(60.0).unwrap();
    st.drop_viewer(old);
    assert!(st.take_cancelled().contains(&req.ticket));
    let new = st.viewer();
    assert_eq!(new, old);
    assert!(
        !st.resync(new, &src, 2)
            && st.complete(req.ticket, image(S4), 60.2) == Landed::Dropped(Why::Cancelled)
    );
}

#[test]
fn invalid_outcomes_pruning_scan_cost_budget_recovery_and_part_helpers() {
    use crate::collection::element::RowMarks;
    use crate::contract::{Entry, EntryGlyph};
    use part::{file_icon_opacity, mark_icon, shown_thumbnail};
    use strata_kit::icons::IconName;

    let src10 = source(10, &[0, 2, 4]);
    let mut st = store(1 << 20);
    let v = st.viewer();
    st.sync(v, &src10, view(0..6));
    assert_eq!(serve(&mut st, 0.0), [1, 3, 5, 6, 7]);

    let src_all = source(10, &[]);
    let mut st = store(1 << 20);
    let v = st.viewer();
    st.sync(v, &src_all, view(0..4));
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
        assert_eq!(
            st.complete(r.ticket, bad, 0.0),
            Landed::Dropped(Why::Invalid)
        );
        assert!(matches!(st.state(r.key), State::Failed { .. }));
    }
    for margin in [f32::INFINITY, f32::NAN, -1.0] {
        let mut st = ThumbnailStore::new(Settings::default().margin(margin));
        let v = st.viewer();
        st.sync(v, &src_all, Viewport::new(0..4, S4).per_line(3));
        assert!(serve(&mut st, 0.0).len() <= 10);
    }

    // Pruning keeps near handles, bumps version on pruned handles, and bounds far failed entries; 4K grid scans in O(N).
    let mut st = store(1 << 20);
    st.set_prune_slack(50);
    let src3k = source(3000, &[]);
    let v = st.viewer();
    st.sync(v, &src3k, view(0..10));
    let (near, far, far_ver) = (st.thumb(key(40)), st.thumb(key(900)), st.version(key(900)));
    for i in 0..200 {
        let _ = st.thumb(key(1500 + i));
    }
    assert!(st.sync(v, &src3k, view(20..30)));
    assert_eq!(st.thumb(key(40)).epoch(), near.epoch());
    assert!(st.thumb(key(900)).epoch() != far.epoch() && st.version(key(900)) != far_ver);

    let mut st = ThumbnailStore::new(Settings::default().budget(1 << 30));
    let src20k = source(20_000, &[]);
    let v = st.viewer();
    st.sync(v, &src20k, Viewport::new(0..3600, S4).per_line(80));
    let s0 = st.inner.borrow().scans;
    let served = serve(&mut st, 0.0).len();
    assert!(st.inner.borrow().scans - s0 <= 3 * served);
    let idle = st.inner.borrow().scans;
    assert!(st.pop(0.0).is_none() && st.inner.borrow().scans == idle);

    // Budget deferral recovers on drop_viewer, budget growth, and zoom out; failed margin retries sibling.
    let src100 = source(100, &[]);
    let mut st = ThumbnailStore::new(Settings::default().budget(256).margin(1.0));
    let (a, b) = (st.viewer(), st.viewer());
    st.sync(a, &src100, view(10..11));
    let a_out = drain(&mut st, 0.0);
    st.sync(b, &src100, view(50..54));
    serve(&mut st, 0.0);
    let landed: Vec<_> = a_out
        .iter()
        .map(|r| st.complete(r.ticket, image(r.step), 0.0))
        .collect();
    assert!(landed.contains(&Landed::Dropped(Why::Budget)));
    st.drop_viewer(b);
    st.sync(a, &src100, view(10..11));
    serve(&mut st, 1.0);
    assert!(ready(&st, 9) && ready(&st, 11));

    let mut st = ThumbnailStore::new(Settings::default().budget(8 * 1024 + 32));
    let v = st.viewer();
    st.sync(v, &src100, Viewport::new(40..48, S16));
    let landed: Vec<_> = drain(&mut st, 0.0)
        .iter()
        .map(|r| st.complete(r.ticket, image(r.step), 0.0))
        .collect();
    assert!(landed.contains(&Landed::Dropped(Why::Budget)));
    st.set_step(v, &src100, S4);
    for r in drain(&mut st, 1.0) {
        st.complete(r.ticket, image(r.step), 1.0);
    }
    serve(&mut st, 1.0);
    assert!([38, 39, 48, 49].into_iter().all(|i| ready(&st, i)));

    let mut st = ThumbnailStore::new(Settings::default().budget(128).margin(1.0));
    let v = st.viewer();
    st.sync(v, &src100, view(10..11));
    let shown = st.pop(0.0).unwrap();
    st.complete(shown.ticket, image(S4), 0.0);
    let m = st.pop(0.0).unwrap();
    assert!(st.pop(0.0).is_none());
    st.complete(m.ticket, Outcome::Failed, 0.0);
    assert_eq!(st.pop(0.0).map(|r| index(r.key)), Some(9));

    // Icon dimming, custom glyph hides thumbnail, emoji qualification, and non-allocating existing_* lookups.
    let look = strata_kit::look::Look::fallback(false);
    let dimmed = strata_kit::slots::collection::file_icon_opacity(&look);
    assert!(dimmed < 1.0);
    assert_eq!(
        file_icon_opacity(&look, EntryKind::File, false, true),
        dimmed
    );
    assert_eq!(
        file_icon_opacity(&look, EntryKind::Folder, false, true),
        1.0
    );
    assert_eq!(file_icon_opacity(&look, EntryKind::File, true, true), 1.0);
    assert_eq!(
        mark_icon(RowMarks {
            cut: true,
            ..Default::default()
        }),
        Some(IconName::Cut)
    );
    let thumb = ThumbKey::new(42);
    let base = Entry::new(EntryId::new(1), "cover.png", EntryKind::File, "").thumbnail(thumb);
    assert_eq!(
        shown_thumbnail(base.color(look.kit.c.icon_accent)),
        Some(thumb)
    );
    assert_eq!(shown_thumbnail(base.glyph(EntryGlyph::Emoji("🚀"))), None);
    for (input, want) in [("🚀", "🚀"), ("❤", "❤\u{fe0f}")] {
        let mut rt = rune::Runtime::new(
            (look.clone(), input),
            |(l, i): &(strata_kit::look::Look, &str), _| {
                let e = Entry::new(EntryId::new(1), "item", EntryKind::File, "")
                    .glyph(EntryGlyph::Emoji(i));
                entry_glyph(l, e, 32.0, l.kit.c.icon_accent)
            },
            (100.0, 100.0),
            rune::Env::new(false, 1.0),
        );
        rt.frame(0.0);
        assert_eq!(
            rt.elements().into_iter().find_map(|el| el.text).as_deref(),
            Some(want)
        );
    }

    let mut st = ThumbnailStore::default();
    let (v, k) = (st.viewer(), key(0));
    assert!(st.existing_thumb(k).is_none() && st.take_skipped() && st.stats().entries == 0);
    st.set_enabled(false);
    assert!(st.existing_thumb(k).is_none() && !st.take_skipped());
    st.set_enabled(true);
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
