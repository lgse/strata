// SPDX-License-Identifier: MIT

use std::time::{Duration, Instant};

use super::super::engine::{Engine, OpenArgs, Reply};
use super::super::{CHECKPOINT_EVERY, LONG_LINE, LineEdit, Mode, OVERSCAN, Options, Source};
use super::{fixture, light, reference, syntax_for};

const VISIBLE: usize = 80;

fn ms(d: Duration) -> f64 {
    d.as_secs_f64() * 1e3
}
fn drain(engine: &mut Engine) {
    while engine.step() {
        engine.take_out();
    }
    engine.take_out();
}
fn open(engine: &mut Engine, name: &str, text: &str, mode: Mode) {
    engine.open(
        1,
        1,
        OpenArgs {
            text: text.into(),
            file_name: Some(name.into()),
            syntax: None,
            mode,
        },
    );
}

#[test]
#[ignore = "perf: run with --profile perf"]
fn viewport_edit_theme_and_block_cache_perf() {
    if cfg!(debug_assertions) {
        panic!("run perf tests with --profile perf");
    }
    let mut rng = 0x9e37_79b9_7f4a_7c15_u64;
    let mut below = |n: usize| {
        rng ^= rng << 13;
        rng ^= rng >> 7;
        rng ^= rng << 17;
        (rng % n as u64) as usize
    };
    let window = VISIBLE + OVERSCAN;
    for name in [
        "rust-50k.rs",
        "c-50k.c",
        "js-50k.js",
        "python-50k.py",
        "markdown-50k.md",
        "shell-5k.sh",
    ] {
        let text = fixture(name);
        let mut engine = Engine::new(light(), Options::default());
        open(&mut engine, name, &text, Mode::Preview);
        drain(&mut engine);
        let lines = text.split_inclusive('\n').count() + 1;
        let mut times = Vec::with_capacity(200);
        for i in 0..200 {
            let start = if i == 199 {
                lines - window
            } else {
                (1 + below(lines / CHECKPOINT_EVERY - 3)) * CHECKPOINT_EVERY + CHECKPOINT_EVERY - 1
            };
            let t = Instant::now();
            engine.show(1, 2, start..start + window);
            engine.step();
            let out = engine.take_out();
            times.push(ms(t.elapsed()));
            assert!(out.iter().any(|(_, r)| matches!(r, Reply::Lines { .. })));
        }
        times.sort_by(f64::total_cmp);
        let p95 = times[(times.len() as f64 * 0.95) as usize];
        assert!(p95 <= 8.0, "{name}: p95 {p95:.2} ms > 8 ms");
    }

    // Editable shell foreground edit budget + exactness check.
    let name = "shell-5k.sh";
    let text = fixture(name);
    let lines: Vec<&str> = text.split_inclusive('\n').collect();
    let mut engine = Engine::new(light(), Options::default());
    open(&mut engine, name, &text, Mode::Editable);
    drain(&mut engine);
    let (mut palette, mut fore) = (Vec::new(), Vec::new());
    for i in 0..50usize {
        let at = 25 + below(lines.len() - 150);
        let mut out_lines: Vec<String> = lines.iter().map(|l| (*l).to_owned()).collect();
        out_lines[at] = format!("x=1; {}", lines[at]);
        let new = out_lines.concat();
        let edit = LineEdit {
            first: at,
            removed: 1,
            inserted: 1,
        };
        let seq = (i * 2 + 3) as u64;
        let t = Instant::now();
        engine.edit(1, seq, seq, new.as_str().into(), edit, at - 20..at + 60);
        engine.step();
        let out = engine.take_out();
        fore.push(ms(t.elapsed()));
        super::engine_lines(out, &mut palette);
        while engine.step() {
            super::engine_lines(engine.take_out(), &mut palette);
        }
        if i == 0 {
            engine.show(1, seq, 0..lines.len() + 1);
            engine.step();
            let got = super::engine_lines(engine.take_out(), &mut palette);
            let want = reference(&new, syntax_for(name, &new), &light(), LONG_LINE);
            assert!(got.len() == want.len() && got.iter().all(|(l, r)| r == &want[*l]));
        }
        engine.edit(
            1,
            seq + 1,
            seq + 1,
            text.as_str().into(),
            edit,
            at - 20..at + 60,
        );
        drain(&mut engine);
    }
    fore.sort_by(f64::total_cmp);
    assert!(fore[(fore.len() as f64 * 0.95) as usize] <= 2.0);

    // Threaded viewport smoke check.
    let rs = fixture("rust-50k.rs");
    let h = super::super::Highlighter::new(light());
    let mut doc = h.open(Source::new(rs.as_str()).file_name("rust-50k.rs"));
    assert!(doc.settle(Duration::from_secs(60)));
    doc.show(1000..1000 + VISIBLE);
    assert!(doc.settle(Duration::from_secs(10)));
}
