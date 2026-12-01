// SPDX-License-Identifier: MIT

use std::sync::Arc;
use std::time::{Duration, Instant};

use rune::text::TextSystem;
use rune::{Env, Key, KeyEvent, Mods, Runtime, clipboard};
use strata_kit::fonts;
use strata_kit::look::Look;
use strata_kit::theme::syntax::syntect_theme;

use super::super::*;
use crate::code_view::highlight::Highlighter;
use crate::preview_drawer::HostedPreview;

fn text_system() -> TextSystem {
    TextSystem::new(fonts::FONTS, fonts::FAMILIES)
}

#[test]
#[ignore = "perf: run with --profile perf"]
fn code_view_50k_preview_and_5k_editor_perf() {
    if cfg!(debug_assertions) {
        panic!("run perf tests with --profile perf");
    }
    struct Host {
        code: CodeState,
        look: Look,
    }
    let text: Arc<str> = super::fixtures::fixture("rust-50k.rs").into();
    let look = Look::fallback(false);
    let hl = Highlighter::new(Arc::new(syntect_theme(&look)));
    let ctrl = Mods {
        cmd: true,
        ctrl: true,
        ..Mods::default()
    };

    for wrap in [true, false] {
        let mut code = CodeState::new(text.clone()).highlighter(&hl, Some("big.rs"), None);
        code.set_wrap(wrap);
        let mut rt = Runtime::with_text(
            Host {
                code,
                look: look.clone(),
            },
            |h: &Host, cx| {
                CodeView::new(|h: &Host| &h.code, |h: &mut Host| &mut h.code).build(h, &h.look, cx)
            },
            (700.0, 900.0),
            Env::new(false, 2.0),
            text_system(),
        );
        let step = |rt: &mut Runtime<Host>| {
            rt.update_if(|h, tx| h.code.poll(tx));
            rt.frame(1.0 / 120.0);
        };
        rt.frame(0.0);
        for _ in 0..30 {
            step(&mut rt);
        }
        let start = Instant::now();
        for _ in 0..600 {
            rt.wheel(350.0, 450.0, -48.0);
            step(&mut rt);
        }
        for q in ["fn", "self", "zzz_none"] {
            rt.update(|h, _| h.code.find(q));
        }
        rt.update(|h, _| h.code.find_end());
        let clip = clipboard::memory();
        rt.use_clipboard(&clip);
        rt.update(|_, tx| tx.focus("code", true));
        step(&mut rt);
        for ch in ['a', 'c'] {
            rt.key(KeyEvent {
                key: Key::Command(ch),
                mods: ctrl,
            });
            step(&mut rt);
        }
        let bytes = clip.text().map_or(0, |t| t.len());
        println!(
            "rust-50k wrap={wrap}: {:.1} ms ({bytes} B)",
            start.elapsed().as_secs_f64() * 1e3
        );
        assert_eq!(bytes, text.len());
    }

    struct Ed {
        editor: EditorState,
        look: Look,
    }
    let sh = super::fixtures::fixture("shell-5k.sh");
    let mut editor = EditorState::new(sh, &hl, Some("s.sh"), None);
    editor.settle(Duration::from_secs(60));
    editor
        .edit
        .set_caret(sh.match_indices('\n').nth(2500).map_or(0, |(i, _)| i));
    editor.edit.focused = true;
    let mut rt = Runtime::with_text(
        Ed { editor, look },
        |h: &Ed, _| {
            CodeEditor::new(|h: &Ed| &h.editor, |h: &mut Ed| &mut h.editor).build(h, &h.look)
        },
        (900.0, 700.0),
        Env::new(false, 2.0),
        text_system(),
    );
    rt.frame(0.0);
    for i in 0..120 {
        rt.key(KeyEvent {
            key: Key::Text(if i % 10 == 9 { " " } else { "x" }.into()),
            mods: Mods::default(),
        });
        rt.update_if(|h, _| h.editor.poll());
        rt.frame(1.0 / 60.0);
    }
}
