// SPDX-License-Identifier: MIT

use std::time::Instant;

use super::*;

fn p95(mut v: Vec<f64>) -> f64 {
    v.sort_by(f64::total_cmp);
    v[(v.len() * 95 / 100).min(v.len() - 1)]
}

fn time(rt: &mut Runtime<Host>, frames: usize) -> Vec<f64> {
    (0..frames)
        .map(|_| {
            let t = Instant::now();
            rt.frame(DT);
            t.elapsed().as_secs_f64() * 1e3
        })
        .collect()
}

fn dissolve_run(ghost: bool) {
    let mut host = Host::new(15);
    host.ghost = ghost;
    let mut rt = runtime(host);
    for _ in 0..30 {
        rt.frame(DT);
    }
    let rest = p95(time(&mut rt, 60));
    let rows: Vec<u64> = (0..15).collect();
    dissolve(&mut rt, &rows).unwrap();
    rt.frame(DT);
    let playing = time(&mut rt, 30);
    println!(
        "ghost={ghost}: rest p95 {rest:.3} ms; playing p95 {:.3} ms",
        p95(playing)
    );
}

#[test]
#[ignore = "perf: run in release with --ignored"]
fn perf_dissolve_and_flight() {
    dissolve_run(true);
    dissolve_run(false);
    let mut rt = runtime(Host::new(15));
    for _ in 0..30 {
        rt.frame(DT);
    }
    let rows: Vec<u64> = (0..15).collect();
    trash(&mut rt, &rows).unwrap();
    println!("flight p95 {:.3} ms", p95(time(&mut rt, 30)));
}
