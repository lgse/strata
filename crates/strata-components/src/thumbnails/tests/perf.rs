// SPDX-License-Identifier: MIT

use std::cell::Cell;
use std::rc::Rc;
use std::time::Instant;

use rune::{Env, Runtime, col};
use strata_kit::look::Look;

use super::image;
use crate::collection::element::{Collection, CollectionState};
use crate::contract::{EntryId, EntryKind, ListEntry, ListSource, ThumbKey};
use crate::thumbnails::{Outcome, Settings, Step, ThumbnailStore, ViewerId, Viewport, icon_slot};

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    DefaultIcon,
    Slot,
    Landing,
}

struct Host {
    src: ListSource,
    coll: CollectionState,
    look: Look,
    store: ThumbnailStore,
    viewer: ViewerId,
    mode: Mode,
    views: Rc<Cell<usize>>,
}

fn run(src: &ListSource, mode: Mode) -> (f64, f64, f64, usize) {
    let mut store = ThumbnailStore::default();
    let viewer = store.viewer();
    let mut rt = Runtime::new(
        Host {
            src: src.clone(),
            coll: CollectionState::new(),
            look: Look::fallback(false),
            store,
            viewer,
            mode,
            views: Rc::default(),
        },
        |s: &Host, _| {
            s.views.set(s.views.get() + 1);
            let step = Step::for_tile(&s.look, 32.0, 2.0);
            let mut c = Collection::new(
                "list",
                |s: &Host| (&s.src, &s.coll),
                |s: &mut Host| (&s.src, &mut s.coll),
                |s: &Host| &s.look,
                |_: &Host| 1,
            )
            .row_height(|_, _| 40.0);
            if s.mode != Mode::DefaultIcon {
                c = c
                    .icon(icon_slot(|s: &Host| &s.store, step, 32.0))
                    .on_visible(move |s: &mut Host, r| {
                        s.store
                            .sync(s.viewer, &s.src, Viewport::new(r, step).listing(1))
                    });
            }
            col().size(900.0, 900.0).child(c.build(s))
        },
        (900.0, 900.0),
        Env::new(false, 2.0),
    );
    for _ in 0..11 {
        rt.frame(1.0 / 120.0);
    }
    let (v0, mut times) = (rt.state.views.get(), Vec::with_capacity(600));
    for _ in 0..600 {
        rt.wheel(450.0, 450.0, -48.0);
        let t = Instant::now();
        if mode == Mode::Landing {
            for _ in 0..8 {
                let Some(r) = rt.state.store.pop(0.0) else {
                    break;
                };
                rt.state.store.complete(r.ticket, image(r.step), 0.0);
            }
        }
        rt.frame(1.0 / 120.0);
        times.push(t.elapsed().as_secs_f64() * 1e3);
    }
    times.sort_by(f64::total_cmp);
    (
        times[300],
        times[570],
        times[599],
        rt.state.views.get() - v0,
    )
}

#[test]
#[ignore = "perf: run with --profile perf -- --ignored --nocapture"]
fn thumbnails_at_100k() {
    let src = ListSource::new(
        (0..100_000)
            .map(|i| {
                let mut e = ListEntry::new(
                    EntryId::new(i as u64 + 1),
                    format!("IMG_{i:06}.jpg"),
                    EntryKind::File,
                    "file_image",
                );
                e.thumbnail = Some(ThumbKey::new(i as u64 + 1));
                e
            })
            .collect(),
    );
    let (base, slot, landing) = (
        run(&src, Mode::DefaultIcon),
        run(&src, Mode::Slot),
        run(&src, Mode::Landing),
    );
    assert_eq!(landing.3, 0);
    for r in [slot, landing] {
        assert!(
            r.0 <= (base.0 * 1.25).max(base.0 + 0.5)
                && r.1 <= (base.1 * 1.25).max(base.1 + 0.5)
                && r.2 < 16.7
        );
    }
    let mut store = ThumbnailStore::new(Settings::default().budget(1 << 30));
    let v = store.viewer();
    store.sync(v, &src, Viewport::new(0..3600, Step::new(128)).per_line(80));
    let t = Instant::now();
    while let Some(r) = store.pop(0.0) {
        store.complete(
            r.ticket,
            Outcome::Ready {
                width: 4,
                height: 4,
                rgba: vec![0; 64],
            },
            0.0,
        );
    }
    assert!(t.elapsed().as_secs_f64() * 1e3 <= 20.0);
}
