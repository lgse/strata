// SPDX-License-Identifier: MIT

use std::time::Instant;

use rune::{Cx, El, Env, Key, KeyEvent, Mods, Runtime};
use strata_kit::look::Look;

use super::super::*;

const FRAME: f64 = 1.0 / 60.0;
const BATCHES: usize = 10;

struct Host {
    look: Look,
    palette: PaletteState,
}

fn view(h: &Host, _: &mut Cx<Host>) -> El {
    let mut layer = Vec::new();
    SearchPalette::new("p", |h: &Host| &h.palette, |h: &mut Host| &mut h.palette)
        .build(&h.look, h, &mut layer);
    rune_kit::root(rune::col().w_full().h_full(), layer)
}

fn percentile(v: &mut [f64], p: f64) -> f64 {
    v.sort_by(f64::total_cmp);
    v[((v.len() - 1) as f64 * p).round() as usize]
}

fn measure(n: usize) -> (f64, f64, f64, f64) {
    let all: Vec<_> = (0..n)
        .map(|i| {
            let name = format!("report-{i:05}.pdf");
            let path = format!("/home/demo/Documents/Reports/{name}");
            PaletteItem::new(path.clone(), name, path)
                .matched(std::iter::once(0..3))
                .detail_matched(std::iter::once(29..32))
        })
        .collect();
    let mut rt = Runtime::new(
        Host {
            look: Look::fallback(false),
            palette: PaletteState::new(),
        },
        view,
        (960.0, 640.0),
        Env::new(false, 2.0),
    );
    rt.frame(0.0);
    rt.update(|h, _| {
        let _ = h.palette.open(PaletteMode::search(&["/home/demo"]));
        let _ = h.palette.set_query("rep");
    });
    for _ in 0..20 {
        rt.frame(FRAME);
    }
    let g = rt.state.palette.generation();
    let time_frame = |rt: &mut Runtime<Host>| {
        let t = Instant::now();
        rt.frame(FRAME);
        t.elapsed().as_secs_f64() * 1e3
    };
    rt.update(|h, tx| {
        let _ = h
            .palette
            .deliver(Answer::new(g, all[..n / BATCHES].to_vec()), tx);
    });
    let deliver = time_frame(&mut rt);
    let mut batches: Vec<f64> = (2..=BATCHES)
        .map(|k| {
            let mut ans = Answer::new(g, all[..n * k / BATCHES].to_vec());
            if k == BATCHES {
                ans = ans.done();
            }
            rt.update(|h, tx| {
                let _ = h.palette.deliver(ans, tx);
            });
            time_frame(&mut rt)
        })
        .collect();
    assert_eq!(rt.state.palette.items().len(), n);
    let mut send = |k: Key| {
        rt.key(KeyEvent {
            key: k,
            mods: Mods::default(),
        });
        time_frame(&mut rt)
    };
    let mut steps: Vec<f64> = (0..60).map(|_| send(Key::Down)).collect();
    let mut keys: Vec<f64> = (0..30)
        .map(|i| send(Key::Text(if i % 2 == 0 { "x" } else { "y" }.into())))
        .collect();
    (
        deliver,
        percentile(&mut batches, 0.95),
        percentile(&mut steps, 0.95),
        percentile(&mut keys, 0.95),
    )
}

#[test]
#[ignore = "perf: run with --profile perf -- --ignored"]
fn the_palette_stays_within_its_budget() {
    for n in [100, 1_000, 10_000] {
        let runs: Vec<_> = (0..3).map(|_| measure(n)).collect();
        let best =
            |f: fn(&(f64, f64, f64, f64)) -> f64| runs.iter().map(f).fold(f64::INFINITY, f64::min);
        let (deliver, batch, step, key) =
            (best(|r| r.0), best(|r| r.1), best(|r| r.2), best(|r| r.3));
        if n >= 1_000 {
            assert!(step <= 4.0 && deliver <= 8.0 && batch <= 8.0 && key <= 8.0);
        }
    }
}
