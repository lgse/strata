// SPDX-License-Identifier: MIT

mod perf;

use std::ops::Range;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use rune::{Color, Span};
use strata_kit::look::Look;
use strata_kit::theme::syntax::{Role, syntect_theme};
use syntect::highlighting::{
    HighlightState, Highlighter as SynHighlighter, RangedHighlightIterator, Theme,
};
use syntect::parsing::{ParseState, ScopeStack, SyntaxReference};

use super::detect::{detect, syntaxes};
use super::engine::Lines;
use super::palette::to_rune;
use super::worker::{Request, Worker};
use super::*;

const WAIT: Duration = Duration::from_secs(30);
const BLOCK: &str = "fn main() {\n    let s = \"hi\"; // greet\n    println!(\"{s}\");\n}";

pub(super) fn fixture(name: &str) -> String {
    crate::code_view::tests::fixtures::fixture(name).to_owned()
}
fn head(name: &str, n: usize) -> String {
    crate::code_view::tests::fixtures::fixture(name)
        .split_inclusive('\n')
        .take(n)
        .collect()
}
pub(super) fn light() -> Arc<Theme> {
    Arc::new(syntect_theme(&Look::fallback(false)))
}
fn dark() -> Arc<Theme> {
    Arc::new(syntect_theme(&Look::fallback(true)))
}

type Runs = Vec<(Range<usize>, Color)>;

pub(super) fn reference(
    text: &str,
    syntax: &SyntaxReference,
    theme: &Theme,
    long_line: usize,
) -> Vec<Runs> {
    let set = syntaxes().expect("grammars");
    let hl = SynHighlighter::new(theme);
    let default = hl.get_default().foreground;
    let mut ps = ParseState::new(syntax);
    let mut hs = HighlightState::new(&hl, ScopeStack::new());
    let lines = Lines::new(text.into());
    (0..lines.len())
        .map(|i| {
            let content = lines.content(i);
            if content.len() > long_line {
                return Vec::new();
            }
            let line = format!("{content}\n");
            let ops = ps.parse_line(&line, set).expect("parse");
            let mut runs: Runs = Vec::new();
            for (style, _, r) in RangedHighlightIterator::new(&mut hs, &ops, &line, &hl) {
                let r = r.start.min(content.len())..r.end.min(content.len());
                if r.is_empty() || style.foreground == default {
                    continue;
                }
                let c = to_rune(style.foreground);
                match runs.last_mut() {
                    Some(last) if last.0.end == r.start && last.1 == c => last.0.end = r.end,
                    _ => runs.push((r, c)),
                }
            }
            runs
        })
        .collect()
}

fn runs_of(spans: &[Span]) -> Runs {
    spans
        .iter()
        .map(|s| (s.start as usize..s.end as usize, s.color.expect("color")))
        .collect()
}
fn syntax_for(file_name: &str, text: &str) -> &'static SyntaxReference {
    detect(syntaxes().expect("grammars"), None, Some(file_name), text)
}

struct Pump {
    worker: Worker,
    rx: Receiver<Request>,
    tx: Sender<Request>,
    blocks_asked: usize,
    shows_asked: usize,
}
impl Pump {
    fn new(theme: Arc<Theme>) -> Pump {
        let (tx, rx) = mpsc::channel();
        Pump {
            worker: Worker::new(theme, Options::default(), Arc::default()),
            rx,
            tx,
            blocks_asked: 0,
            shows_asked: 0,
        }
    }
    fn open(&self, src: Source) -> CodeDoc {
        CodeDoc::open(Some(self.tx.clone()), src, Options::default())
    }
    fn open_edit(&mut self, name: &str, text: &str) -> CodeDoc {
        let mut doc = self.open(Source::new(text).file_name(name).mode(Mode::Editable));
        all_lines(self, &mut doc);
        doc
    }
    fn blocks(&self) -> CodeBlocks {
        CodeBlocks::new(Some(self.tx.clone()))
    }
    fn set_theme(&self, theme: Arc<Theme>) {
        self.tx.send(Request::SetTheme(theme)).unwrap();
    }
    fn requests(&mut self) {
        while let Ok(req) = self.rx.try_recv() {
            match req {
                Request::Block { .. } => self.blocks_asked += 1,
                Request::Show { .. } => self.shows_asked += 1,
                _ => {}
            }
            self.worker.handle(req);
        }
        self.worker.flush();
    }
    fn step(&mut self) -> bool {
        let did = self.worker.engine.step();
        self.worker.flush();
        did
    }
    fn run(&mut self) {
        loop {
            self.requests();
            if !self.step() {
                break;
            }
        }
    }
    fn pump_step(&mut self) {
        self.requests();
        self.step();
    }
    fn parsed(&self, doc: &CodeDoc) -> u64 {
        self.worker.engine.doc(doc.id).map_or(0, |d| d.parsed)
    }
}

fn light_blocks() -> (Pump, CodeBlocks) {
    let p = Pump::new(light());
    let b = p.blocks();
    (p, b)
}
fn all_lines(pump: &mut Pump, doc: &mut CodeDoc) -> Vec<Runs> {
    doc.show(0..doc.line_count());
    pump.run();
    doc.poll();
    (0..doc.line_count())
        .map(|i| runs_of(&doc.line_spans(i).unwrap_or_else(|| panic!("line {i}"))))
        .collect()
}
fn assert_lines_eq(got: &[Runs], want: &[Runs], what: &str) {
    assert_eq!(got.len(), want.len(), "{what}: len");
    for (i, (g, w)) in got.iter().zip(want).enumerate() {
        assert_eq!(g, w, "{what}: line {i}");
    }
}
fn engine_lines(
    engine_out: Vec<(u64, super::engine::Reply)>,
    palette: &mut Vec<Option<Color>>,
) -> Vec<(usize, Runs)> {
    let mut lines = Vec::new();
    for (_, reply) in engine_out {
        match reply {
            super::engine::Reply::Palette { from, colors } => {
                palette.truncate(from);
                palette.extend(colors);
            }
            super::engine::Reply::Lines {
                first, lines: l, ..
            } => {
                for (i, tokens) in l.into_iter().enumerate() {
                    let mut runs = Vec::new();
                    spans::colored(&tokens, palette, 0, &mut runs);
                    lines.push((first + i, runs));
                }
            }
            _ => {}
        }
    }
    lines
}
fn edit_and_check(
    pump: &mut Pump,
    doc: &mut CodeDoc,
    name: &str,
    new: &str,
    vis: Range<usize>,
    what: &str,
) {
    let old = doc.text().clone();
    doc.edit(new.into(), LineEdit::diff(&old, new), vis);
    pump.run();
    doc.poll();
    assert_eq!(doc.provisional_from(), None, "{what}");
    assert_lines_eq(
        &all_lines(pump, doc),
        &reference(new, syntax_for(name, new), &light(), LONG_LINE),
        what,
    );
}
fn replace_line(text: &str, line: usize, f: impl Fn(&str) -> String) -> String {
    text.split_inclusive('\n')
        .enumerate()
        .map(|(i, l)| if i == line { f(l) } else { l.to_owned() })
        .collect()
}
fn line_index(text: &str, from: usize, pred: impl Fn(&str) -> bool) -> usize {
    text.lines()
        .enumerate()
        .skip(from)
        .find(|(_, l)| pred(l))
        .unwrap()
        .0
}
fn quote_script(n: usize) -> String {
    (0..n)
        .map(|i| format!("x={i} && run_it --flag {i}\n"))
        .collect()
}
fn wrong_exact_line(doc: &CodeDoc, text: &str, name: &str) -> Option<usize> {
    let want = reference(text, syntax_for(name, text), &light(), LONG_LINE);
    (0..want.len()).find(|&i| {
        !doc.is_provisional(i) && doc.line_spans(i).is_some_and(|s| runs_of(&s) != want[i])
    })
}
fn block_reference(lang: &str, code: &str, theme: &Theme) -> Runs {
    let syntax = super::detect::by_token(syntaxes().expect("grammars"), lang).unwrap();
    let lines = Lines::new(code.into());
    reference(code, syntax, theme, LONG_LINE)
        .into_iter()
        .enumerate()
        .flat_map(|(i, runs)| {
            let at = lines.start(i);
            runs.into_iter()
                .map(move |(r, c)| (r.start + at..r.end + at, c))
        })
        .collect()
}
fn highlight_runs(h: &[rune_kit::syntax::Highlight]) -> Runs {
    h.iter()
        .map(|(r, p)| match p {
            rune_kit::syntax::Paint::Color(c) => (r.clone(), *c),
            rune_kit::syntax::Paint::Kind(k) => panic!("kind {k:?}"),
        })
        .collect()
}
fn view_block(tag: &str, i: usize, len: usize) -> String {
    format!("// {tag} {i}\n{}\n", "q".repeat(len))
}
fn build_view(blocks: &CodeBlocks, codes: &[String]) -> usize {
    let hook = blocks.markdown();
    codes
        .iter()
        .filter(|c| hook.highlight(Some("rust"), c).is_empty())
        .count()
}
fn build_until_rest(
    pump: &mut Pump,
    blocks: &mut CodeBlocks,
    views: &[&[String]],
) -> (usize, usize) {
    for build in 1..=8 {
        let plain = views.iter().map(|v| build_view(blocks, v)).sum();
        pump.run();
        if !blocks.poll() {
            return (build, plain);
        }
    }
    (usize::MAX, usize::MAX)
}
fn n_log_n_bound(n: usize) -> u64 {
    8 * n as u64 * u64::from(usize::BITS - n.leading_zeros())
}

#[test]
fn detection_checkpoints_long_line_crlf_and_pending_poll() {
    let set = syntaxes().expect("grammars");
    let tail = format!("{}# vim: ft=python\n", "line\n".repeat(30));
    let middle = format!("{}// vim: ft=rust\n{}", "a\n".repeat(10), "b\n".repeat(10));
    for &(explicit, name, text, want) in &[
        (None, Some("Makefile"), "", "Makefile"),
        (
            None,
            Some("/home/me/.bashrc"),
            "",
            "Bourne Again Shell (bash)",
        ),
        (None, Some("SETUP.PY"), "", "Python"),
        (
            None,
            None,
            "\u{feff}#!/bin/sh\n",
            "Bourne Again Shell (bash)",
        ),
        (None, None, "// vim: set ft=rust:\nfn main() {}\n", "Rust"),
        (None, None, tail.as_str(), "Python"),
        (None, None, "# -*- mode: ruby; coding: utf-8 -*-\n", "Ruby"),
        (None, None, "novim: ft=rust\n", "Plain Text"),
        (None, None, middle.as_str(), "Plain Text"),
        (None, Some("tool.py"), "#!/usr/bin/env bash\n", "Python"),
        (
            Some("rust"),
            Some("tool.py"),
            "#!/usr/bin/env bash\n",
            "Rust",
        ),
        (Some("no-such-grammar"), None, "", "Plain Text"),
    ] {
        assert_eq!(
            detect(set, explicit, name, text).name,
            want,
            "{explicit:?} {name:?}"
        );
    }

    // Checkpoints across all 6 fixture languages match full parse from arbitrary windows.
    let theme = light();
    for (name, n) in [
        ("rust-50k.rs", 1500),
        ("c-50k.c", 1500),
        ("js-50k.js", 1500),
        ("python-50k.py", 1500),
        ("markdown-50k.md", 1500),
        ("shell-5k.sh", 5000),
    ] {
        let text = head(name, n);
        let want = reference(&text, syntax_for(name, &text), &theme, LONG_LINE);
        let mut engine = super::engine::Engine::new(theme.clone(), Options::default());
        engine.open(
            1,
            1,
            super::engine::OpenArgs {
                text: text.as_str().into(),
                file_name: Some(name.into()),
                syntax: None,
                mode: Mode::Preview,
            },
        );
        let lines = want.len();
        engine.show(1, 2, lines - 80..lines);
        while engine.step() {}
        let mut palette = Vec::new();
        let landed = engine_lines(engine.take_out(), &mut palette);
        assert!(
            landed.iter().any(|(i, _)| *i == lines - 1)
                && landed.iter().all(|(i, r)| r == &want[*i]),
            "{name}"
        );
        for start in [0, 64, 700, lines - 80] {
            engine.show(1, 3, start..start + 80);
            while engine.step() {}
            let landed = engine_lines(engine.take_out(), &mut palette);
            let covered: Vec<usize> = landed.iter().map(|(i, _)| *i).collect();
            assert!(
                (start..start + 80).all(|i| covered.contains(&i))
                    && landed.iter().all(|(i, r)| r == &want[*i]),
                "{name}@{start}"
            );
        }
    }

    // Long-line cap draws plain while carrying state; CRLF matches LF; plain until polled.
    let text = format!(
        "fn a() {{ let n = 1; }}\nlet s = \"{}\";\nfn b() {{ let m = \"two\"; }}\n",
        "x".repeat(LONG_LINE + 1024)
    );
    let mut pump = Pump::new(theme.clone());
    let mut doc = pump.open(Source::new(text.as_str()).file_name("long.rs"));
    let got = all_lines(&mut pump, &mut doc);
    assert_lines_eq(
        &got,
        &reference(&text, syntax_for("long.rs", &text), &theme, LONG_LINE),
        "long",
    );
    assert!(got[1].is_empty() && !got[2].is_empty());

    let lf = "fn main() {\n    let s = \"hi\"; // greet\n}\n";
    let mut a = pump.open(Source::new(lf).file_name("a.rs"));
    let mut b = pump.open(Source::new(lf.replace('\n', "\r\n").as_str()).file_name("a.rs"));
    assert_eq!(all_lines(&mut pump, &mut a), all_lines(&mut pump, &mut b));

    let mut pending = pump.open(Source::new("fn main() {}\n").file_name("a.rs"));
    pending.show(0..1);
    pump.run();
    assert!(
        pending.line_spans(0).is_none()
            && pending.poll()
            && pending.syntax() == Some("Rust")
            && pending.line_spans(0).is_some()
    );
}

#[test]
fn edits_incremental_cascade_convergence_and_unseen_pass_end() {
    assert_eq!(
        LineEdit::diff("a\nb\nc", "a\nB\nc"),
        LineEdit {
            first: 1,
            removed: 1,
            inserted: 1
        }
    );
    assert_eq!(
        LineEdit::diff("a\nc", "a\nb\nc"),
        LineEdit {
            first: 1,
            removed: 0,
            inserted: 1
        }
    );
    assert_eq!(
        LineEdit::diff("a\nb\nc", "a\nc"),
        LineEdit {
            first: 1,
            removed: 1,
            inserted: 0
        }
    );

    // Editable shell edits (rename, quote/close, heredoc, insert/delete), markdown fence, and preview restart.
    let name = "shell-5k.sh";
    let text = head(name, 700);
    let mut pump = Pump::new(light());
    let mut doc = pump.open_edit(name, &text);
    let at = line_index(&text, 200, |l| l.trim_start().starts_with("local"));
    let quoted = replace_line(&text, at, |l| format!("\"{l}"));
    edit_and_check(
        &mut pump,
        &mut doc,
        name,
        &quoted,
        at - 10..at + 70,
        "quote",
    );
    let closed = replace_line(&quoted, at, |l| l[1..].to_owned());
    edit_and_check(
        &mut pump,
        &mut doc,
        name,
        &closed,
        at - 10..at + 70,
        "close",
    );
    let at = line_index(&closed, 0, |l| l.contains("<<EOF") || l.contains("<<'EOF'"));
    let tag = replace_line(&closed, at, |l| l.replace("EOF", "EOT"));
    edit_and_check(&mut pump, &mut doc, name, &tag, at..at + 80, "heredoc");
    let mut lines: Vec<&str> = tag.split_inclusive('\n').collect();
    lines.splice(
        300..300,
        ["if [[ -n \"$x\" ]]; then\n", "  echo \"$x\"\n", "fi\n"],
    );
    let ins = lines.concat();
    edit_and_check(&mut pump, &mut doc, name, &ins, 300..380, "insert");
    let mut lines: Vec<&str> = ins.split_inclusive('\n').collect();
    lines.drain(400..402);
    edit_and_check(
        &mut pump,
        &mut doc,
        name,
        &lines.concat(),
        390..470,
        "delete",
    );

    let md = head("markdown-50k.md", 400);
    let mut mdoc = pump.open_edit("markdown-50k.md", &md);
    let at = line_index(&md, 0, |l| l.starts_with("```") && l.len() > 3);
    edit_and_check(
        &mut pump,
        &mut mdoc,
        "markdown-50k.md",
        &replace_line(&md, at, |l| format!("`{l}")),
        at..at + 80,
        "fence",
    );

    let rs = head("rust-50k.rs", 300);
    let mut pdoc = pump.open(Source::new(rs.as_str()).file_name("rust-50k.rs"));
    all_lines(&mut pump, &mut pdoc);
    let commented = replace_line(&rs, 10, |l| format!("/* {l}"));
    pdoc.edit(
        commented.as_str().into(),
        LineEdit::diff(&rs, &commented),
        0..80,
    );
    assert!(pdoc.line_spans(200).is_none());
    pump.run();
    pdoc.poll();
    assert_lines_eq(
        &all_lines(&mut pump, &mut pdoc),
        &reference(
            &commented,
            syntax_for("rust-50k.rs", &commented),
            &light(),
            LONG_LINE,
        ),
        "preview",
    );

    // Foreground viewport bound, provisional below frontier, edit below cascade, quick frontier edits, rename convergence <= 8 lines.
    let text15 = head(name, 1500);
    let mut doc = pump.open_edit(name, &text15);
    let before = pump.parsed(&doc);
    let one = replace_line(&text15, 100, |l| format!("\"{l}"));
    doc.edit(one.as_str().into(), LineEdit::diff(&text15, &one), 90..170);
    pump.pump_step();
    doc.poll();
    assert!(
        pump.parsed(&doc) - before <= 170 + OVERSCAN as u64 - 100
            && doc.provisional_from() == Some(100)
            && doc.is_provisional(600)
            && !doc.is_provisional(150)
    );

    let before2 = pump.parsed(&doc);
    let two = replace_line(&one, 1200, |l| format!("x=1; {l}"));
    doc.edit(two.as_str().into(), LineEdit::diff(&one, &two), 1190..1270);
    pump.pump_step();
    doc.poll();
    assert!(
        pump.parsed(&doc) - before2 <= 200
            && doc.line_spans(1200).is_some()
            && doc.is_provisional(1200)
    );
    pump.run();
    doc.poll();
    assert!(doc.provisional_from().is_none() && !doc.is_provisional(1200));
    assert_lines_eq(
        &all_lines(&mut pump, &mut doc),
        &reference(&two, syntax_for(name, &two), &light(), LONG_LINE),
        "below",
    );

    let simple: String = (0..300)
        .map(|i| format!("run_step {i} --flag value_{i}\n"))
        .collect();
    let mut sdoc = pump.open_edit("s.sh", &simple);
    let before = pump.parsed(&sdoc);
    let renamed = replace_line(&simple, 150, |l| l.replace("run_step", "go_step"));
    sdoc.edit(
        renamed.as_str().into(),
        LineEdit::diff(&simple, &renamed),
        140..220,
    );
    pump.run();
    assert!(pump.parsed(&sdoc) - before <= 8);

    // Queued edits, viewport across unreached edit, unseen pass end, and forgotten EDIT_HISTORY all settle exact.
    let qs = quote_script(300);
    let mut qdoc = pump.open_edit("p.sh", &qs);
    let a = replace_line(&qs, 10, |l| format!("\"{l}"));
    qdoc.edit(a.as_str().into(), LineEdit::diff(&qs, &a), 0..60);
    let b = replace_line(&a, 100, |l| format!("\"{l}"));
    edit_and_check(&mut pump, &mut qdoc, "p.sh", &b, 100..140, "queued");

    for (k, at, closes) in [
        (5, 0, false),
        (5, 0, true),
        (20, 3, false),
        (40, 200, false),
    ] {
        let mut doc = pump.open_edit("p.sh", &qs);
        let mut one = replace_line(&qs, 10, |l| format!("\"{l}"));
        if closes {
            one = replace_line(&one, 150, |l| format!("\"{l}"));
        }
        doc.edit(one.as_str().into(), LineEdit::diff(&qs, &one), 0..60);
        pump.run();
        let mut ls: Vec<String> = one.split_inclusive('\n').map(str::to_owned).collect();
        ls.splice(at..at, (0..k).map(|i| format!("y{i}=1\n")));
        let two = ls.concat();
        doc.edit(two.as_str().into(), LineEdit::diff(&one, &two), 0..60);
        pump.run();
        doc.poll();
        assert_eq!(wrong_exact_line(&doc, &two, "p.sh"), None, "{k}@{at}");
    }

    let mut doc = pump.open_edit("p.sh", &qs);
    let one = replace_line(&qs, 10, |l| format!("\"{l}"));
    doc.edit(one.as_str().into(), LineEdit::diff(&qs, &one), 0..60);
    pump.run();
    let mut now = (0..5).map(|i| format!("y{i}=1\n")).collect::<String>() + &one;
    doc.edit(now.as_str().into(), LineEdit::diff(&one, &now), 0..60);
    for i in 0..300 {
        let next = replace_line(&now, 3, |l| {
            let l = l.trim_end();
            if i % 2 == 0 {
                format!("{l}1\n")
            } else {
                format!("{}\n", &l[..l.len() - 1])
            }
        });
        doc.edit(next.as_str().into(), LineEdit::diff(&now, &next), 0..60);
        now = next;
    }
    assert_eq!(doc.history.len(), EDIT_HISTORY);
    pump.run();
    doc.poll();
    assert_eq!(wrong_exact_line(&doc, &now, "p.sh"), None);
}

#[test]
fn random_queued_edits_and_viewports_end_exact() {
    const LANGS: [(&str, &str, &[&str], &[&str]); 3] = [
        (
            "r.sh",
            "shell-5k.sh",
            &[
                "cat <<EOF\n",
                "EOF\n",
                "x='\n",
                "'\n",
                "echo \"hi\" # x\r\n",
            ],
            &["\"", "'", "#", "$(", "`"],
        ),
        (
            "r.md",
            "markdown-50k.md",
            &["```rust\n", "```\n", "<!--\n", "-->\n", "    code\n"],
            &["`", "<!--", "**", "# "],
        ),
        (
            "r.rs",
            "rust-50k.rs",
            &["/*\n", "*/\n", "let s = r#\"\n", "\"#;\n", "fn x() {\r\n"],
            &["\"", "/*", "*/", "//", "r#\""],
        ),
    ];
    for &(idx, mode, seed) in &[
        (0, Mode::Editable, 1u64),
        (1, Mode::Editable, 1),
        (2, Mode::Editable, 1),
        (0, Mode::Preview, 1),
    ] {
        let (name, fix, inserts, prefixes) = LANGS[idx];
        let mut text = head(fix, 250);
        let mut pump = Pump::new(light());
        let mut doc = pump.open(Source::new(text.as_str()).file_name(name).mode(mode));
        all_lines(&mut pump, &mut doc);
        let mut state = seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1;
        let mut rand = |n: usize| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state % n.max(1) as u64) as usize
        };
        for round in 0..25 {
            for _ in 0..1 + rand(3) {
                let mut lines: Vec<String> =
                    text.split_inclusive('\n').map(str::to_owned).collect();
                let at = rand(lines.len());
                match rand(8) {
                    0 | 1 => lines[at].insert_str(0, prefixes[rand(prefixes.len())]),
                    2 => lines[at] = lines[at].replacen(prefixes[rand(prefixes.len())], "", 1),
                    3 | 4 => lines.insert(at, inserts[rand(inserts.len())].into()),
                    5 if lines.len() > 10 => {
                        lines.drain(at..(at + 1 + rand(3)).min(lines.len()));
                    }
                    6 => lines[at] = format!("\"{}\n", "x".repeat(LONG_LINE + rand(64) - 20)),
                    _ => lines[at] = lines[at].replacen(' ', "\"", 1),
                }
                let new: String = lines.concat();
                let v = rand(lines.len());
                doc.edit(new.as_str().into(), LineEdit::diff(&text, &new), v..v + 60);
                text = new;
                if rand(3) == 0 {
                    let v = rand(doc.line_count());
                    doc.show(v..v + 60);
                }
            }
            if rand(4) == 0 {
                pump.run();
            } else {
                pump.requests();
                for _ in 0..rand(4) {
                    pump.step();
                    if rand(2) == 0 {
                        doc.poll();
                        assert_eq!(wrong_exact_line(&doc, &text, name), None);
                    }
                }
                doc.poll();
                assert_eq!(wrong_exact_line(&doc, &text, name), None);
            }
            if round % 5 == 4 {
                pump.run();
                doc.poll();
                assert_eq!(
                    (doc.provisional_from(), wrong_exact_line(&doc, &text, name)),
                    (None, None)
                );
                assert_lines_eq(
                    &all_lines(&mut pump, &mut doc),
                    &reference(&text, syntax_for(name, &text), &light(), LONG_LINE),
                    name,
                );
            }
        }
    }
}

#[test]
fn theme_worker_eviction_thread_wakers_text_spans_and_roles() {
    // Theme switch recolors without re-parsing; newest viewport wins; edit preempts background pass; drop cancels.
    let rs300 = head("rust-50k.rs", 300);
    let mut pump = Pump::new(light());
    let mut doc = pump.open(Source::new(rs300.as_str()).file_name("rust-50k.rs"));
    let before = all_lines(&mut pump, &mut doc);
    let parsed = pump.parsed(&doc);
    pump.set_theme(dark());
    pump.run();
    assert!(doc.poll() && pump.parsed(&doc) == parsed);
    let after: Vec<Runs> = (0..doc.line_count())
        .map(|i| runs_of(&doc.line_spans(i).unwrap()))
        .collect();
    assert_ne!(before, after);
    assert_lines_eq(
        &after,
        &reference(
            &rs300,
            syntax_for("rust-50k.rs", &rs300),
            &dark(),
            LONG_LINE,
        ),
        "dark",
    );

    let rs12k = head("rust-50k.rs", 12000);
    let mut pump = Pump::new(light());
    let mut doc = pump.open(Source::new(rs12k.as_str()).file_name("rust-50k.rs"));
    pump.run();
    for r in [0..10, 500..510, 1000..1010] {
        doc.show(r);
    }
    pump.run();
    doc.poll();
    assert!(doc.line_spans(1000).is_some() && doc.line_spans(0).is_none());

    // Lines in view never evicted; evicted in-flight viewport re-asked; show doesn't re-ask in-flight lines.
    doc.show(6000..9960);
    pump.run();
    doc.poll();
    doc.show(100..180);
    pump.requests();
    doc.show(8000..8080);
    pump.run();
    doc.poll();
    assert!(doc.line_spans(100).is_none());
    doc.show(100..180);
    pump.run();
    doc.poll();
    assert!(doc.line_spans(100).is_some());

    let mut pump = Pump::new(light());
    let big = head("markdown-50k.md", 3000);
    let preview = pump.open(Source::new(big.as_str()).file_name("big.md"));
    let mut ed = pump.open(
        Source::new("echo one\necho two\n")
            .file_name("s.sh")
            .mode(Mode::Editable),
    );
    pump.pump_step();
    pump.step();
    ed.edit(
        "echo one\nprintf two\n".into(),
        LineEdit::diff("echo one\necho two\n", "echo one\nprintf two\n"),
        0..2,
    );
    pump.pump_step();
    ed.poll();
    assert!(ed.line_spans(1).is_some() && pump.worker.engine.has_work());
    drop((preview, ed));
    pump.requests();
    assert!(!pump.worker.engine.has_work());

    let mut pump = Pump::new(light());
    let rs3k = head("rust-50k.rs", 3000);
    let mut doc = pump.open(Source::new(rs3k.as_str()).file_name("rust-50k.rs"));
    doc.show(1000..1080);
    pump.requests();
    let asked = pump.shows_asked;
    while doc.line_spans(1119).is_none() {
        assert!(pump.step());
        doc.poll();
        doc.show(1000..1080);
        pump.requests();
    }
    assert_eq!(pump.shows_asked, asked);

    // Thread lazy start, waker before & after start, clean join, text_spans offsets + > u16::MAX, bundled Look theme roles.
    assert!(!Highlighter::new(light()).join());
    let wakes = Arc::new(AtomicUsize::new(0));
    let h = Highlighter::new(light());
    let w = wakes.clone();
    h.set_waker(Arc::new(move || {
        w.fetch_add(1, Ordering::SeqCst);
    }));
    let mut doc = h.open(Source::new("fn main() { let x = 1; }\n").file_name("a.rs"));
    doc.show(0..1);
    assert!(doc.settle(WAIT) && doc.line_spans(0).is_some_and(|s| !s.is_empty()));
    let late = Arc::new(Mutex::new(false));
    let lw = late.clone();
    h.set_waker(Arc::new(move || {
        if let Ok(mut b) = lw.lock() {
            *b = true;
        }
    }));
    let mut doc2 = h.open(Source::new("x = 1\n").file_name("a.py"));
    doc2.show(0..1);
    assert!(doc2.settle(WAIT));
    drop((doc, doc2));
    assert!(h.join() && wakes.load(Ordering::SeqCst) > 0 && *late.lock().unwrap());

    let mut pump = Pump::new(light());
    let text = "fn a() {}\n\nlet s = \"x\"; // c\n";
    let doc = pump.open_edit("a.rs", text);
    let got = runs_of(&doc.text_spans(0..doc.line_count()));
    let s_at = text.find("let s").unwrap() + 4;
    assert!(!got.is_empty() && got.iter().all(|(r, _)| !r.contains(&s_at)));
    let many = format!("x = [{}]\n", "1,".repeat(2000)).repeat(40);
    let mut mdoc = pump.open(
        Source::new(many.as_str())
            .file_name("n.py")
            .mode(Mode::Editable),
    );
    mdoc.show(0..40);
    pump.run();
    mdoc.poll();
    assert!(mdoc.text_spans(0..40).len() > u16::MAX as usize);

    let look = strata_kit::theme::bundled_theme("catppuccin-mocha")
        .unwrap()
        .look();
    let mut pump = Pump::new(Arc::new(syntect_theme(&look)));
    let mut blocks = pump.blocks();
    let code: Vec<_> = [
        (
            "rs",
            "rust-50k.rs",
            &[Role::Comment, Role::String, Role::Keyword, Role::Type][..],
        ),
        (
            "c",
            "c-50k.c",
            &[
                Role::Comment,
                Role::String,
                Role::Keyword,
                Role::Preprocessor,
            ][..],
        ),
        ("md", "markdown-50k.md", &[Role::Heading, Role::String][..]),
    ]
    .into_iter()
    .map(|(l, f, r)| (l, head(f, 200), r))
    .collect();
    for (l, t, _) in &code {
        blocks.highlight(Some(l), t);
    }
    pump.run();
    blocks.poll();
    let near = |a: Color, b: Color| {
        (a.r - b.r).abs() < 0.01 && (a.g - b.g).abs() < 0.01 && (a.b - b.b).abs() < 0.01
    };
    for (l, t, roles) in &code {
        let runs = highlight_runs(&blocks.highlight(Some(l), t).unwrap());
        assert!(
            roles
                .iter()
                .all(|role| runs.iter().any(|(_, c)| near(*c, role.color(&look))))
        );
        assert!(!runs.iter().any(|(_, c)| near(*c, Role::Text.color(&look))));
    }
}

#[test]
fn code_blocks_lifecycle_caps_collisions_and_n_log_n_bounds() {
    const CAP: usize = 4 << 20;
    const CEILING: usize = 16 << 20;

    // Lifecycle, unknown/no-lang/no-thread plain, theme recolor without re-parse, wait_on_miss, missing grammars retry.
    let (mut pump, mut blocks) = light_blocks();
    assert!(
        blocks.markdown().highlight(Some("rust"), BLOCK).is_empty()
            && blocks.highlight(Some("rust"), BLOCK).is_none()
    );
    pump.run();
    assert!(pump.blocks_asked == 1 && blocks.poll());
    let before = blocks.markdown();
    let light_runs = highlight_runs(&before.highlight(Some("rust"), BLOCK));
    assert!(light_runs == block_reference("rust", BLOCK, &light()) && !blocks.poll());
    assert_eq!(blocks.highlight(None, BLOCK), Some(Vec::new()));
    assert_eq!(
        CodeBlocks::new(None).highlight(Some("rust"), BLOCK),
        Some(Vec::new())
    );
    assert!(blocks.highlight(Some("no-such-lang"), BLOCK).is_none());
    pump.run();
    blocks.poll();
    assert_eq!(
        blocks.highlight(Some("no-such-lang"), BLOCK),
        Some(Vec::new())
    );

    let asked = pump.blocks_asked;
    pump.set_theme(dark());
    pump.run();
    assert!(blocks.poll());
    assert_ne!(
        highlight_runs(&blocks.markdown().highlight(Some("rust"), BLOCK)),
        light_runs
    );
    assert!(
        pump.blocks_asked == asked
            && highlight_runs(&before.highlight(Some("rust"), BLOCK)) == light_runs
    );

    let h = Highlighter::new(light());
    let mut wb = h.blocks();
    wb.wait_on_miss(Some(WAIT));
    let b0 = wb.markdown().highlight(Some("rust"), BLOCK);
    h.set_theme(dark());
    wb.markdown().highlight(Some("rust"), "fn other() {}");
    assert!(
        !b0.is_empty()
            && highlight_runs(&b0) != highlight_runs(&wb.markdown().highlight(Some("rust"), BLOCK))
    );

    let (mut pump, mut blocks) = light_blocks();
    pump.worker.engine = super::engine::Engine::with_syntaxes(light(), Options::default(), None);
    let mut doc = pump.open(
        Source::new("fn main() {}\n")
            .file_name("a.rs")
            .mode(Mode::Editable),
    );
    assert!(blocks.highlight(Some("rust"), BLOCK).is_none());
    pump.run();
    doc.poll();
    assert!(doc.is_idle() && doc.settle(Duration::ZERO) && blocks.settle(Duration::ZERO));
    pump.worker.engine = super::engine::Engine::new(light(), Options::default());
    doc.edit(
        "fn main() { let x = 1; }\n".into(),
        LineEdit {
            first: 0,
            removed: 1,
            inserted: 1,
        },
        0..1,
    );
    assert!(!doc.is_idle() && !all_lines(&mut pump, &mut doc)[0].is_empty());

    // Trim to 4 MiB cap on poll, stay <= 16 MiB ceiling without poll, build over ceiling rests, 32 KiB cut enforced.
    let trim_twice = |pump: &mut Pump, blocks: &mut CodeBlocks| {
        for k in 0..2 {
            blocks.highlight(Some("zzz"), &format!("g({k});\n"));
            pump.run();
            blocks.poll();
        }
    };

    let (mut pump, mut blocks) = light_blocks();
    for i in 0..400 {
        blocks
            .markdown()
            .highlight(Some("rust"), &view_block("b", i, 17_000));
        pump.run();
        blocks.poll();
    }
    assert!(blocks.cached_bytes() <= CAP);

    let (mut pump, mut blocks) = light_blocks();
    let over: Vec<String> = (0..600).map(|i| view_block("b", i, 30_000)).collect();
    let mut asked = Vec::new();
    for _ in 0..6 {
        let b = pump.blocks_asked;
        let _ = blocks.markdown();
        for c in &over {
            blocks.highlight(Some("rust"), c);
        }
        pump.run();
        asked.push(pump.blocks_asked - b);
        if !blocks.poll() {
            break;
        }
    }
    assert!(
        asked.len() <= 3 && asked[1..].iter().all(|&n| n == 0) && blocks.cached_bytes() <= CEILING
    );
    assert_eq!(
        blocks.highlight(Some("rust"), &view_block("b", 5000, 17_000)),
        Some(Vec::new())
    );

    let (mut pump, mut blocks) = light_blocks();
    let huge = "let x = 1; // c\n".repeat((17 << 20) / 16);
    for _ in 0..2 {
        let _ = blocks.markdown();
        let _ = blocks.highlight(Some("rust"), &huge);
        pump.run();
        blocks.poll();
    }
    let h = blocks.highlight(Some("rust"), &huge).unwrap();
    assert!(
        pump.blocks_asked == 1
            && !h.is_empty()
            && h.iter().all(|(r, _)| r.end <= 32 * 1024)
            && blocks.cached_bytes() <= 32 * 1024 + 96
    );

    // Multi-view pool, edit-one-block locality, job pruning, per-pool keys, collisions, stale reply, 2-poll rest, 2-build retention.
    let (mut pump, mut blocks) = light_blocks();
    assert_ne!(
        blocks.key_for("rust", "fn main() {}"),
        pump.blocks().key_for("rust", "fn main() {}")
    );
    let a: Vec<String> = (0..100).map(|i| view_block("a", i, 30_000)).collect();
    let mut b: Vec<String> = (0..100).map(|i| view_block("b", i, 30_000)).collect();
    let (builds, plain) = build_until_rest(&mut pump, &mut blocks, &[&a, &b]);
    assert!(builds <= 3 && plain == 0 && pump.blocks_asked == 200);
    b[0].push_str("let y = 2;\n");
    build_until_rest(&mut pump, &mut blocks, &[&a, &b]);
    assert_eq!(pump.blocks_asked, 201);

    let (mut pump, mut blocks) = light_blocks();
    let pool = blocks.pool_id();
    let small = |i: usize| format!("fn s{i}() {{}}\n");
    for c in [small(1), small(2)] {
        blocks.highlight(Some("rust"), &c);
    }
    for i in 0..150 {
        blocks.highlight(Some("rust"), &view_block("d", i, 30_000));
    }
    for i in 3..6 {
        pump.pump_step();
        blocks.poll();
        blocks.highlight(Some("rust"), &small(i));
        pump.requests();
        let pending = blocks.pending_keys();
        assert_eq!(
            pump.worker
                .engine
                .queued_blocks(pool)
                .iter()
                .filter(|k| !pending.contains(k))
                .count(),
            0
        );
    }

    fn one_key(_: &str, _: &str) -> u64 {
        7
    }
    fn first_byte_key(_: &str, code: &str) -> u64 {
        u64::from(code.as_bytes()[0])
    }
    let (mut pump, mut blocks) = light_blocks();
    blocks.key_with(one_key);
    let codes = ["fn a() {}\n".to_string(), "fn b() {}\n".to_string()];
    assert!(
        build_until_rest(&mut pump, &mut blocks, &[&codes]).0 <= 3
            && blocks.has_landed("rust", &codes[0])
            && blocks.highlight(Some("rust"), &codes[1]) == Some(Vec::new())
    );

    let (mut pump, mut blocks) = light_blocks();
    blocks.key_with(first_byte_key);
    let (a, b, c) = ("a_one(1);\n", "a_two(\"s\");\n", "c();\n");
    blocks.highlight(Some("rust"), c);
    blocks.highlight(Some("rust"), a);
    pump.pump_step();
    assert!(blocks.poll());
    pump.step();
    assert!(blocks.highlight(Some("rust"), b).is_none());
    blocks.poll();
    assert!(blocks.highlight(Some("rust"), b).is_none());
    pump.run();
    blocks.poll();
    assert_eq!(
        highlight_runs(&blocks.highlight(Some("rust"), b).unwrap()),
        block_reference("rust", b, &light())
    );

    // Two-poll builds rest; last build outlives 1 trim then drops on 2nd; n log n & tiny-block entry cap bounds.
    let (mut pump, mut blocks) = light_blocks();
    let view: Vec<String> = (0..160).map(|i| view_block("x", i, 30_000)).collect();
    let mut rested = false;
    for _ in 0..300 {
        build_view(&blocks, &view);
        pump.requests();
        let mut changed = false;
        for _ in 0..2 {
            pump.step();
            pump.step();
            changed |= blocks.poll();
        }
        if !changed {
            pump.run();
            if !blocks.poll() {
                rested = true;
                break;
            }
        }
    }
    assert!(rested && pump.blocks_asked == 160);
    let (mut pump, mut blocks) = light_blocks();
    build_view(&blocks, &view);
    pump.run();
    assert!(blocks.poll());
    build_view(&blocks, &[small(1)]);
    pump.run();
    assert!(blocks.poll() && view.iter().all(|c| blocks.has_landed("rust", c)));
    build_view(&blocks, &[small(2)]);
    pump.run();
    assert!(
        blocks.poll()
            && view.iter().filter(|c| blocks.has_landed("rust", c)).count() < view.len()
            && blocks.cached_bytes() <= CAP
    );

    let (mut pump, mut blocks) = light_blocks();
    for i in 0..5000 {
        blocks.highlight(Some("zzz"), &format!("// {i}\n{}\n", "x".repeat(1024)));
    }
    let misses = blocks.visits();
    pump.run();
    blocks.poll();
    trim_twice(&mut pump, &mut blocks);
    let bound = n_log_n_bound(5000);
    assert!(blocks.cached_bytes() <= CAP && misses <= bound && blocks.visits() - misses <= bound);
    assert!(blocks.entry_count() <= CAP / 96);

    let (mut pump, mut blocks) = light_blocks();
    for i in 0..500 {
        blocks.highlight(
            Some("zzz"),
            &format!("// old {i}\n{}\n", "x".repeat(30_000)),
        );
    }
    pump.run();
    assert!(blocks.poll());
    let (visits, asked) = (blocks.visits(), pump.blocks_asked);
    for i in 0..1500 {
        assert!(
            blocks
                .highlight(Some("zzz"), &format!("// new {i}\n{}\n", "y".repeat(8_000)))
                .is_none()
        );
        let (r, c) = blocks.current_check();
        assert_eq!(r, c);
    }
    pump.requests();
    assert!(
        pump.blocks_asked - asked == 1500
            && blocks.cached_bytes() <= CEILING
            && blocks.visits() - visits <= n_log_n_bound(2000)
    );
}
