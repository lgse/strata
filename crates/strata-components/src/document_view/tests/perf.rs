// SPDX-License-Identifier: MIT

use std::sync::Arc;
use std::time::Instant;

use rune::{Env, Key, KeyEvent, Mods, Runtime, clipboard};
use strata_kit::look::Look;
use strata_kit::theme::syntax::syntect_theme;

use super::super::*;
use crate::code_view::highlight::{CodeBlocks, Highlighter};
use crate::preview_drawer::HostedPreview;

#[test]
#[ignore = "perf: run with --profile perf"]
fn a_one_mib_document() {
    if cfg!(debug_assertions) {
        panic!("run perf tests with --profile perf");
    }
    let (mut units, mut bytes, mut i) = (Vec::new(), 0usize, 0usize);
    while bytes < 1 << 20 {
        let u = if i % 40 == 39 {
            let rows: Vec<Vec<Cell>> = (0..4)
                .map(|r| {
                    (0..3)
                        .map(|c| {
                            if r == 0 {
                                Cell::header(format!("H{c}"))
                            } else {
                                Cell::new(format!("c{i}.{r}.{c}"))
                            }
                        })
                        .collect()
                })
                .collect();
            let copy: String = rows
                .iter()
                .map(|r| {
                    r.iter()
                        .map(|c| c.text.as_str())
                        .collect::<Vec<_>>()
                        .join("\t")
                        + "\n"
                })
                .collect();
            Unit::new(
                UnitKind::Table {
                    list_depth: None,
                    rows,
                },
                "",
            )
            .copy_text(copy)
        } else if i % 25 == 24 {
            Unit::new(
                UnitKind::Code {
                    list_depth: None,
                    language: Some("rust".into()),
                },
                format!("fn block_{i}(x: u32) -> u32 {{ x * 2 }}"),
            )
        } else if i % 10 == 0 {
            Unit::new(UnitKind::Heading(2), format!("Section {i}"))
        } else {
            Unit::new(
                UnitKind::Paragraph,
                format!("Paragraph {i}: the quick brown fox jumps over the lazy dog."),
            )
        };
        bytes += u.copy_text.len();
        units.push(u);
        i += 1;
    }
    struct Host {
        doc: DocumentState,
        look: Look,
        blocks: CodeBlocks,
    }
    let doc = Arc::new(Document::new(units));
    let look = Look::fallback(false);
    let hl = Highlighter::new(Arc::new(syntect_theme(&look)));
    let mut rt = Runtime::new(
        Host {
            doc: DocumentState::new(doc.clone()),
            look,
            blocks: hl.blocks(),
        },
        |h: &Host, cx| {
            DocumentView::new(|h: &Host| &h.doc, |h: &mut Host| &mut h.doc)
                .blocks(&h.blocks)
                .build(h, &h.look, cx)
        },
        (700.0, 900.0),
        Env::new(false, 2.0),
    );
    for _ in 0..31 {
        rt.update_if(|h, _| h.blocks.poll());
        rt.frame(1.0 / 120.0);
    }
    for _ in 0..600 {
        rt.wheel(350.0, 450.0, -48.0);
        rt.update_if(|h, _| h.blocks.poll());
        rt.frame(1.0 / 120.0);
    }
    for q in ["the", "fox jumps", "zzz"] {
        rt.update(|h, _| h.doc.find(q));
    }
    let clip = clipboard::memory();
    rt.use_clipboard(&clip);
    rt.update(|_, tx| tx.focus("doc", true));
    rt.frame(1.0 / 120.0);
    let start = Instant::now();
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
    let want: usize = doc.units.iter().map(|u| u.copy_text.len()).sum();
    let got = clip.text().map_or(0, |t| t.len());
    println!(
        "document 1 MiB: Ctrl+A/C {:.1} ms ({got}/{want} B)",
        start.elapsed().as_secs_f64() * 1e3
    );
    assert!(rt.state.doc.all_selected() && got == want);
}
