// SPDX-License-Identifier: MIT

use std::cell::Cell as StdCell;
use std::time::Instant;

use rune::{Env, Key, KeyEvent, Mods, Runtime, Tx, WheelEvent, clipboard};
use strata_kit::look::Look;

use super::super::*;
use super::layer_of;
use crate::preview_drawer::HostedPreview;

thread_local! { static RENDERS: StdCell<usize> = const { StdCell::new(0) }; }

const PAGES: usize = 500;

struct Host {
    pdf: PdfState,
    look: Look,
    texts: Vec<Vec<String>>,
}

fn poll(h: &mut Host, t: f64, tx: &mut Tx) -> bool {
    let mut changed = h.pdf.tick(t) | h.pdf.flush(tx);
    h.pdf.take_cancelled();
    while let Some(r) = h.pdf.pop() {
        RENDERS.set(RENDERS.get() + 1);
        let w = if r.kind == RenderKind::TextOnly {
            16
        } else {
            r.box_px[0]
        };
        let height = w * 792 / 612;
        let lines: Vec<&str> = h.texts[r.page].iter().map(String::as_str).collect();
        let mut layer = layer_of(&lines);
        let k = w as f32 / 400.0;
        for g in &mut layer.glyphs {
            for v in g.iter_mut() {
                *v *= k;
            }
        }
        (layer.width, layer.height) = (w as f32, height as f32);
        changed |= h
            .pdf
            .complete(
                r.ticket,
                PageReply::Rendered {
                    width: w,
                    height,
                    rgba: vec![255; (w * height * 4) as usize],
                    text: Some(layer),
                },
            )
            .commits();
    }
    changed
}

#[test]
#[ignore = "perf: run with --profile perf"]
fn five_hundred_pages() {
    if cfg!(debug_assertions) {
        panic!("run perf tests with --profile perf");
    }
    let texts: Vec<Vec<String>> = (0..PAGES)
        .map(|p| {
            (0..36)
                .map(|l| {
                    format!("page {p:03} line {l:02} the quick brown fox jumps the quick brown fox")
                        .chars()
                        .take(75)
                        .collect()
                })
                .collect()
        })
        .collect();
    let mut pdf = PdfState::new("pdf");
    pdf.open(PdfDocument::new(PAGES, [612.0, 792.0]));
    let mut rt = Runtime::new(
        Host {
            pdf,
            look: Look::fallback(false),
            texts,
        },
        |h: &Host, cx| {
            PdfView::new(|h: &Host| &h.pdf, |h: &mut Host| &mut h.pdf).build(h, &h.look, cx)
        },
        (700.0, 900.0),
        Env::new(false, 2.0),
    );
    rt.poll = Some(poll);
    for _ in 0..32 {
        rt.frame(1.0 / 120.0);
    }
    for _ in 0..600 {
        rt.wheel(350.0, 450.0, -48.0);
        rt.frame(1.0 / 120.0);
    }

    let ctrl = Mods {
        ctrl: true,
        cmd: true,
        ..Mods::default()
    };
    rt.update(|h, _| {
        h.pdf.set_caps(RenderCaps {
            max_width: 4096,
            max_height: 8192,
            max_pixels: 32_000_000,
        })
    });
    RENDERS.set(0);
    for notch in 0..60 {
        let dy = if notch >= 55 || notch % 2 == 0 {
            40.0
        } else {
            -40.0
        };
        rt.wheel_event(WheelEvent::new(0.0, dy).at(350.0, 450.0).mods(ctrl));
        rt.frame(1.0 / 120.0);
    }
    let zooming = RENDERS.get();
    for _ in 0..30 {
        rt.frame(1.0 / 120.0);
    }
    let (visible, after_rest) = (rt.state.pdf.visible().len(), RENDERS.get() - zooming);
    rt.update(|h, _| h.pdf.set_caps(RenderCaps::default()));

    rt.pointer_down(350.0, 450.0);
    rt.pointer_up(350.0, 450.0);
    rt.key(KeyEvent {
        key: Key::End,
        mods: ctrl,
    });
    for _ in 0..11 {
        rt.frame(1.0 / 120.0);
    }
    let at_end = rt.state.pdf.visible();
    rt.update(|h, tx| {
        h.pdf.reset_zoom(tx);
        tx.scroll_to_instant("pdf-scroll", 0.0, 0.0);
        h.pdf.set_budgets(usize::MAX, usize::MAX);
        h.pdf.set_searchable(true);
        h.pdf.find("fox");
    });
    for _ in 0..(PAGES / 2) {
        rt.frame(1.0 / 120.0);
    }
    let clip = clipboard::memory();
    rt.use_clipboard(&clip);
    let t = Instant::now();
    for c in ['a', 'c'] {
        rt.key(KeyEvent {
            key: Key::Command(c),
            mods: Mods {
                cmd: true,
                ..Mods::default()
            },
        });
        rt.frame(1.0 / 120.0);
    }
    let copied = clip.text().map_or(0, |t| t.len());
    println!(
        "pdf {PAGES}p: {:.1} ms ({copied} B)",
        t.elapsed().as_secs_f64() * 1e3
    );
    assert!(
        zooming == 0
            && after_rest > 0
            && after_rest <= visible
            && at_end.contains(&(PAGES - 1))
            && copied > PAGES * 2_000
    );
}
