// SPDX-License-Identifier: MIT

use std::time::Instant;

use rune::{Cx, El, Env, Key, KeyEvent, Mods, Runtime, Tx, col, row};
use strata_kit::look::Look;

use super::super::completion::longest_common_prefix;
use super::super::*;

const FRAME: f64 = 1.0 / 60.0;

struct Host {
    look: Look,
    bar: LocationBarState,
    trail: Trail,
    last: Option<CompletionQuery>,
}

fn candidates(n: usize, text: &str) -> Vec<Candidate> {
    (0..n)
        .map(|i| {
            let name = format!("folder-{i:05}");
            Candidate::new(format!("{name}/"), format!("{text}{name}/"))
                .matched(std::iter::once(0..3))
                .hint("~/somewhere")
        })
        .collect()
}

fn view(h: &Host, cx: &mut Cx<Host>) -> El {
    let mut layer = Vec::new();
    let bar = LocationBar::new(
        "loc",
        &h.look,
        &h.trail,
        &h.bar,
        |h: &mut Host| &mut h.bar,
        |h: &mut Host, i, _: &mut Tx| {
            if let LocationIntent::Complete(q) = i {
                h.last = Some(q);
            }
        },
    )
    .build(cx, &mut layer);
    rune_kit::root(
        col()
            .w_full()
            .h_full()
            .child(row().w_full().h(40.0).child(bar)),
        layer,
    )
}

fn percentile(v: &mut [f64], p: f64) -> f64 {
    v.sort_by(f64::total_cmp);
    v[((v.len() - 1) as f64 * p).round() as usize]
}

fn measure(n: usize) -> [f64; 4] {
    let host = Host {
        look: Look::fallback(false),
        bar: LocationBarState::new(),
        trail: Trail::new(vec![Crumb::new("/home/demo", "~")], "~"),
        last: None,
    };
    let mut rt = Runtime::new(host, view, (900.0, 600.0), Env::new(false, 2.0));
    rt.frame(0.0);
    rt.update(|h, _| {
        for i in h.bar.begin_edit("~/").intents {
            if let LocationIntent::Complete(q) = i {
                h.last = Some(q);
            }
        }
    });
    for _ in 0..10 {
        rt.frame(FRAME);
    }
    let q = rt.state.last.take().expect("query");
    let list = candidates(n, &q.text);
    rt.update(|h, _| {
        let _ = h.bar.deliver(Completions::new(q.generation, list));
    });
    let t = Instant::now();
    rt.frame(FRAME);
    let deliver = t.elapsed().as_secs_f64() * 1e3;
    for _ in 0..10 {
        rt.frame(FRAME);
    }
    assert!(rt.state.bar.suggestions_open());

    let mut steps = Vec::with_capacity(60);
    for _ in 0..60 {
        rt.key(KeyEvent {
            key: Key::Down,
            mods: Mods::default(),
        });
        let t = Instant::now();
        rt.frame(FRAME);
        steps.push(t.elapsed().as_secs_f64() * 1e3);
    }
    let mut keys = Vec::with_capacity(30);
    for i in 0..30 {
        rt.key(KeyEvent {
            key: Key::Text(if i % 2 == 0 { "x" } else { "y" }.into()),
            mods: Mods::default(),
        });
        let t = Instant::now();
        rt.frame(FRAME);
        keys.push(t.elapsed().as_secs_f64() * 1e3);
        assert!(rt.state.bar.suggestions_open());
    }
    let list = candidates(n, "~/");
    let t = Instant::now();
    assert!(
        longest_common_prefix(list.iter().map(|c| c.replacement.as_str()))
            .is_some_and(|c| c.starts_with("~/folder-"))
    );
    [
        deliver,
        percentile(&mut steps, 0.95),
        percentile(&mut keys, 0.95),
        t.elapsed().as_secs_f64() * 1e3,
    ]
}

#[test]
#[ignore = "perf: run with --profile perf -- --ignored"]
fn the_suggestion_list_stays_within_its_budget() {
    for n in [50, 1_000, 10_000] {
        let mut best = [f64::INFINITY; 4];
        for _ in 0..3 {
            for (b, m) in best.iter_mut().zip(measure(n)) {
                *b = b.min(m);
            }
        }
        println!(
            "{n:>6} candidates: delivery {:.2} ms; arrow p95 {:.2} ms; keystroke p95 {:.2} ms; prefix {:.3} ms",
            best[0], best[1], best[2], best[3]
        );
        if n == 1_000 {
            assert!(
                best[0] <= 8.0 && best[1] <= 4.0 && best[2] <= 8.0 && best[3] <= 1.0,
                "{best:?}"
            );
        }
    }
}
