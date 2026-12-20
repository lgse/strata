// SPDX-License-Identifier: MIT

use std::ops::Range;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::Duration;

use rune::{Color, Span};
use rune_highlights::{HighlightSession, LineStatus, SessionConfig};
use rune_kit::syntax::{Highlight, Paint};
use strata_kit::look::Look;

use super::detect::detect;
use super::engine::Lines;
use super::palette::{class_of, palette};
use super::worker::{Request, Worker};
use super::*;

const WAIT: Duration = Duration::from_secs(30);
const BLOCK: &str = "fn main() {\n    let s = \"hi\"; // greet\n    println!(\"{s}\");\n}";

fn head(name: &str, n: usize) -> String {
    crate::code_view::tests::fixtures::fixture(name)
        .split_inclusive('\n')
        .take(n)
        .collect()
}
fn theme_of(look: &Look) -> Theme {
    Theme::new(look.syntax, look.syntax_extra.preprocessor)
}
pub(super) fn light() -> Theme {
    theme_of(&Look::fallback(false))
}
fn dark() -> Theme {
    theme_of(&Look::fallback(true))
}

type Runs = Vec<(Range<usize>, Color)>;

pub(super) fn reference(
    text: &str,
    lang: Option<&str>,
    theme: &Theme,
    long_line: usize,
) -> Vec<Runs> {
    let config = SessionConfig::default().with_max_line_bytes(Some(long_line));
    let mut session = HighlightSession::with_config(
        super::engine::resolve_lang(lang),
        &super::engine::lexed(text),
        config,
    );
    session.flush();
    let colors = palette(theme);
    let lines = Lines::new(text.into());
    (0..lines.len())
        .map(|i| {
            let mut tokens = Vec::new();
            if matches!(
                session.line_tokens_into(i, &mut tokens),
                None | Some(LineStatus::Plain)
            ) {
                return Vec::new();
            }
            let mut runs: Runs = Vec::new();
            for (range, token) in &tokens {
                let Some(Some(color)) = class_of(*token).and_then(|c| colors.get(c as usize))
                else {
                    continue;
                };
                match runs.last_mut() {
                    Some(last) if last.0.end == range.start && last.1 == *color => {
                        last.0.end = range.end;
                    }
                    _ => runs.push((range.clone(), *color)),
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
fn syntax_for(name: &str, text: &str) -> Option<&'static str> {
    detect(None, Some(name), text)
}

struct Pump {
    worker: Worker,
    rx: Receiver<Request>,
    tx: Sender<Request>,
    blocks_asked: usize,
}
impl Pump {
    fn new(theme: Theme) -> Self {
        let (tx, rx) = mpsc::channel();
        Self {
            worker: Worker::new(theme, Options::default(), Arc::default()),
            rx,
            tx,
            blocks_asked: 0,
        }
    }
    fn open(&self, src: Source) -> CodeDoc {
        CodeDoc::open(Some(self.tx.clone()), src, Options::default())
    }
    fn blocks(&self) -> CodeBlocks {
        CodeBlocks::new(Some(self.tx.clone()))
    }
    fn set_theme(&self, theme: Theme) {
        self.tx.send(Request::SetTheme(Box::new(theme))).unwrap();
    }
    fn requests(&mut self) {
        while let Ok(req) = self.rx.try_recv() {
            if matches!(req, Request::Block { .. }) {
                self.blocks_asked += 1;
            }
            self.worker.handle(req);
        }
        self.worker.flush();
    }
    fn step(&mut self) -> bool {
        let more = self.worker.engine.step();
        self.worker.flush();
        more
    }
    fn run(&mut self) {
        self.requests();
        while self.step() {
            self.requests();
        }
    }
    fn parsed(&self, doc: &CodeDoc) -> u64 {
        self.worker.engine.doc(doc.id).map_or(0, |d| d.parsed)
    }
}

fn all_lines(pump: &mut Pump, doc: &mut CodeDoc) -> Vec<Runs> {
    doc.show(0..doc.line_count());
    pump.run();
    doc.poll();
    (0..doc.line_count())
        .map(|i| runs_of(&doc.line_spans(i).expect("line")))
        .collect()
}
fn wrong_exact(doc: &CodeDoc, text: &str, name: &str) -> Option<usize> {
    let want = reference(text, syntax_for(name, text), &light(), LONG_LINE);
    (0..doc.line_count()).find(|&i| {
        !doc.is_provisional(i) && doc.line_spans(i).is_some_and(|s| runs_of(&s) != want[i])
    })
}
fn hl_runs(h: &[Highlight]) -> Runs {
    h.iter()
        .map(|(r, p)| match p {
            Paint::Color(c) => (r.clone(), *c),
            Paint::Kind(k) => panic!("kind {k:?}"),
        })
        .collect()
}
fn block_ref(lang: &str, code: &str, theme: &Theme) -> Runs {
    let lines = Lines::new(code.into());
    reference(code, super::detect::by_token(lang), theme, LONG_LINE)
        .into_iter()
        .enumerate()
        .flat_map(|(i, rs)| {
            let at = lines.start(i);
            rs.into_iter()
                .map(move |(r, c)| (r.start + at..r.end + at, c))
        })
        .collect()
}

#[test]
fn detection_long_line_crlf_and_random_queued_edits() {
    let tail = format!("{}# vim: ft=python\n", "line\n".repeat(30));
    for &(exp, name, text, want) in &[
        (None, Some("/home/me/.bashrc"), "", Some("shellscript")),
        (None, None, "\u{feff}#!/bin/sh\n", Some("shellscript")),
        (None, None, tail.as_str(), Some("python")),
        (
            Some("rust"),
            Some("tool.py"),
            "#!/usr/bin/env bash\n",
            Some("rust"),
        ),
        (Some("no-such-grammar"), None, "", None),
        (None, Some("CLIENT.LUAU"), "", Some("luau")),
        (Some("luau"), Some("init.lua"), "", Some("luau")),
        (None, None, "-- vim: ft=luau\n", Some("luau")),
        (None, Some("init.lua"), "", Some("lua")),
        (None, None, "#!/usr/bin/env python3\n", Some("python")),
        (
            None,
            None,
            "#!/usr/bin/env -S node --no-warnings\n",
            Some("javascript"),
        ),
        (None, None, "<?xml version=\"1.0\"?>\n", Some("xml")),
        (None, Some("a.blood"), "", Some("auto")),
        (None, Some(".gitconfig"), "", Some("ini")),
        (None, Some("Cargo.lock"), "", Some("toml")),
        (None, Some("/home/me/.zshenv"), "", Some("shellscript")),
        (None, Some(".vimrc"), "", Some("viml")),
        (None, Some("notes.MDOWN"), "", Some("markdown")),
        (None, Some("page.xhtml"), "", Some("html")),
        (None, Some("notes.txt"), "", None),
    ] {
        assert_eq!(detect(exp, name, text), want);
    }

    let (theme, mut pump) = (light(), Pump::new(light()));
    let long = format!(
        "fn a() {{ let n = 1; }}\nlet s = \"{}\";\nfn b() {{ let m = \"two\"; }}\n",
        "x".repeat(LONG_LINE + 1024)
    );
    let mut doc = pump.open(Source::new(long.as_str()).file_name("long.rs"));
    let got = all_lines(&mut pump, &mut doc);
    assert!(
        got == reference(&long, syntax_for("long.rs", &long), &theme, LONG_LINE)
            && got[1].is_empty()
            && !got[2].is_empty()
    );

    let lf = "fn main() {\n    let s = \"hi\"; // greet\n}\n";
    let mut a = pump.open(Source::new(lf).file_name("a.rs"));
    let mut b = pump.open(Source::new(lf.replace('\n', "\r\n").as_str()).file_name("a.rs"));
    assert_eq!(all_lines(&mut pump, &mut a), all_lines(&mut pump, &mut b));
    // A lone `\r` doesn't end a line: later lines keep their own colours.
    let lone = "let a = 1; // x\ry\nfn main() {}\n";
    let mut cr = pump.open(Source::new(lone).file_name("a.rs"));
    let mut sp = pump.open(Source::new(lone.replace('\r', " ").as_str()).file_name("a.rs"));
    assert_eq!(all_lines(&mut pump, &mut cr), all_lines(&mut pump, &mut sp));

    // Randomized queued edits & viewports across sh/md/rs (Editable & Preview) converge to exact reference.
    const LANGS: [(&str, &str, &[&str], &[&str]); 3] = [
        (
            "r.sh",
            "shell-5k.sh",
            &["cat <<EOF\n", "EOF\n", "x='\n", "'\n"],
            &["\"", "'", "#", "$("],
        ),
        (
            "r.md",
            "markdown-50k.md",
            &["```rust\n", "```\n", "<!--\n", "-->\n"],
            &["`", "<!--", "# "],
        ),
        (
            "r.rs",
            "rust-50k.rs",
            &["/*\n", "*/\n", "let s = r#\"\n", "\"#;\n"],
            &["\"", "/*", "*/", "//"],
        ),
    ];
    for &(idx, mode) in &[
        (0, Mode::Editable),
        (1, Mode::Editable),
        (2, Mode::Editable),
        (0, Mode::Preview),
    ] {
        let (name, fix, inserts, prefixes) = LANGS[idx];
        let mut text = head(fix, 200);
        let mut pump = Pump::new(light());
        let mut doc = pump.open(Source::new(text.as_str()).file_name(name).mode(mode));
        all_lines(&mut pump, &mut doc);
        let mut st = 0x9e37_79b9_7f4a_7c15u64;
        let mut rand = |n: usize| {
            st ^= st << 13;
            st ^= st >> 7;
            st ^= st << 17;
            (st % n.max(1) as u64) as usize
        };
        for round in 0..20 {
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
            pump.requests();
            for _ in 0..rand(3) {
                pump.step();
            }
            doc.poll();
            assert_eq!(wrong_exact(&doc, &text, name), None);
            if round % 5 == 4 {
                pump.run();
                doc.poll();
                assert_eq!(
                    (doc.provisional_from(), wrong_exact(&doc, &text, name)),
                    (None, None)
                );
                assert_eq!(
                    all_lines(&mut pump, &mut doc),
                    reference(&text, syntax_for(name, &text), &light(), LONG_LINE)
                );
            }
        }
    }
}

#[test]
fn theme_worker_eviction_wakers_and_code_blocks() {
    // Theme switch recolors without re-parsing; newest viewport wins & eviction re-asks; edit preempts; drop cancels.
    let rs300 = head("rust-50k.rs", 300);
    let mut pump = Pump::new(light());
    let mut doc = pump.open(Source::new(rs300.as_str()).file_name("rust-50k.rs"));
    let (before, parsed) = (all_lines(&mut pump, &mut doc), pump.parsed(&doc));
    pump.set_theme(dark());
    pump.run();
    assert!(doc.poll() && pump.parsed(&doc) == parsed);
    let after: Vec<Runs> = (0..doc.line_count())
        .map(|i| runs_of(&doc.line_spans(i).unwrap()))
        .collect();
    assert!(
        before != after
            && after
                == reference(
                    &rs300,
                    syntax_for("rust-50k.rs", &rs300),
                    &dark(),
                    LONG_LINE
                )
    );

    let rs12k = head("rust-50k.rs", 12000);
    let mut doc = pump.open(Source::new(rs12k.as_str()).file_name("rust-50k.rs"));
    for r in [0..10, 500..510, 1000..1010] {
        doc.show(r);
    }
    pump.run();
    doc.poll();
    assert!(doc.line_spans(1000).is_some() && doc.line_spans(0).is_none());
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
    let preview =
        pump.open(Source::new(head("markdown-50k.md", 3000).as_str()).file_name("big.md"));
    let mut ed = pump.open(
        Source::new("echo one\necho two\n")
            .file_name("s.sh")
            .mode(Mode::Editable),
    );
    pump.requests();
    pump.step();
    pump.step();
    ed.edit(
        "echo one\nprintf two\n".into(),
        LineEdit::diff("echo one\necho two\n", "echo one\nprintf two\n"),
        0..2,
    );
    pump.requests();
    pump.step();
    ed.poll();
    assert!(ed.line_spans(1).is_some() && pump.worker.engine.has_work());
    drop((preview, ed));
    pump.requests();
    assert!(!pump.worker.engine.has_work());

    // Lazy thread start, waker, join.
    assert!(!Highlighter::new(light()).join());
    let (wakes, h) = (Arc::new(AtomicUsize::new(0)), Highlighter::new(light()));
    let w = wakes.clone();
    h.set_waker(Arc::new(move || {
        w.fetch_add(1, Ordering::SeqCst);
    }));
    let mut d1 = h.open(Source::new("fn main() { let x = 1; }\n").file_name("a.rs"));
    d1.show(0..1);
    assert!(d1.settle(WAIT) && d1.line_spans(0).is_some_and(|s| !s.is_empty()));
    drop(d1);
    assert!(h.join() && wakes.load(Ordering::SeqCst) > 0);

    // CodeBlocks: lifecycle, theme recolor, missing grammars, size cap, hash collision, pruning & 4 MiB trim.
    let mut pump = Pump::new(light());
    let mut blocks = pump.blocks();
    assert!(
        blocks.key_for("rust", "fn main() {}") != pump.blocks().key_for("rust", "fn main() {}")
            && blocks.markdown().highlight(Some("rust"), BLOCK).is_empty()
            && blocks.highlight(Some("rust"), BLOCK).is_none()
    );
    pump.run();
    assert!(pump.blocks_asked == 1 && blocks.poll());
    let before = blocks.markdown();
    let light_runs = hl_runs(&before.highlight(Some("rust"), BLOCK));
    assert!(light_runs == block_ref("rust", BLOCK, &light()) && !blocks.poll());
    let asked = pump.blocks_asked;
    pump.set_theme(dark());
    pump.run();
    assert!(
        blocks.poll()
            && pump.blocks_asked == asked
            && hl_runs(&blocks.markdown().highlight(Some("rust"), BLOCK)) != light_runs
            && hl_runs(&before.highlight(Some("rust"), BLOCK)) == light_runs
    );

    let mut pump = Pump::new(light());
    let mut blocks = pump.blocks();
    pump.worker.engine = super::engine::Engine::unavailable(light(), Options::default());
    let mut doc = pump.open(
        Source::new("fn main() {}\n")
            .file_name("a.rs")
            .mode(Mode::Editable),
    );
    assert!(blocks.highlight(Some("rust"), BLOCK).is_none());
    pump.run();
    doc.poll();
    assert!(doc.is_idle() && doc.settle(Duration::ZERO) && blocks.settle(Duration::ZERO));

    let mut pump = Pump::new(light());
    let mut blocks = pump.blocks();
    let huge = "let x = 1; // c\n".repeat((17 << 20) / 16);
    for _ in 0..2 {
        let _ = blocks.markdown();
        let _ = blocks.highlight(Some("rust"), &huge);
        pump.run();
        blocks.poll();
    }
    let hl = blocks.highlight(Some("rust"), &huge).unwrap();
    assert!(
        pump.blocks_asked == 1
            && !hl.is_empty()
            && hl.iter().all(|(r, _)| r.end <= 32 * 1024)
            && blocks.cached_bytes() <= 32 * 1024 + 96
    );

    let mut pump = Pump::new(light());
    let mut blocks = pump.blocks();
    blocks.key_with(|_, code| u64::from(code.as_bytes()[0]));
    let (a, b, c) = ("a_one(1);\n", "a_two(\"s\");\n", "c();\n");
    blocks.highlight(Some("rust"), c);
    blocks.highlight(Some("rust"), a);
    pump.requests();
    pump.step();
    assert!(blocks.poll());
    pump.step();
    assert!(blocks.highlight(Some("rust"), b).is_none());
    pump.run();
    blocks.poll();
    assert_eq!(
        hl_runs(&blocks.highlight(Some("rust"), b).unwrap()),
        block_ref("rust", b, &light())
    );

    let mut pump = Pump::new(light());
    let mut blocks = pump.blocks();
    let pool = blocks.pool_id();
    let view: Vec<String> = (0..160)
        .map(|i| format!("// x {i}\n{}\n", "x".repeat(30_000)))
        .collect();
    for c in &view {
        blocks.markdown().highlight(Some("rust"), c);
    }
    pump.requests();
    let pending = blocks.pending_keys();
    assert!(
        pump.worker
            .engine
            .queued_blocks(pool)
            .iter()
            .all(|k| pending.contains(k))
    );
    pump.run();
    assert!(blocks.poll());
    blocks.markdown().highlight(Some("rust"), "fn s1() {}\n");
    pump.run();
    assert!(blocks.poll() && view.iter().all(|c| blocks.has_landed("rust", c)));
    let v0 = blocks.visits();
    blocks.markdown().highlight(Some("rust"), "fn s2() {}\n");
    pump.run();
    let (r, c) = blocks.current_check();
    assert!(blocks.poll() && blocks.cached_bytes() <= (4 << 20) && r == c && blocks.visits() >= v0);
}

#[test]
fn luau_highlighting() {
    let src = "\
@native
export type Counter = { value: number }
local function step(c: Counter, name: string): string
    for i = 1, 3 do
        if i == 2 then continue end
        c.value += (i :: any)
    end
    return `hello {name}`
end
";
    let mut pump = Pump::new(light());
    let mut doc = pump.open(Source::new(src).file_name("client.luau"));
    let lines = all_lines(&mut pump, &mut doc);
    assert_eq!(doc.syntax(), Some("luau"));
    assert_eq!(
        lines,
        reference(src, syntax_for("client.luau", src), &light(), LONG_LINE)
    );

    let text_lines: Vec<&str> = src.lines().collect();
    let token_color = |line: usize, token: &str| {
        let at = text_lines[line]
            .find(token)
            .unwrap_or_else(|| panic!("missing {token:?} on line {line}"));
        let range = at..at + token.len();
        lines[line]
            .iter()
            .find(|(r, _)| r.start <= range.start && range.end <= r.end)
            .map(|(_, c)| *c)
    };
    for &(line, token) in &[
        (0, "@native"),
        (2, "Counter"),
        (2, "string"),
        (4, "continue"),
        (5, "+="),
        (5, "::"),
        (5, "any"),
        (7, "`hello "),
    ] {
        assert!(
            token_color(line, token).is_some(),
            "expected colored run covering {token:?} on line {line}: {:?}",
            lines[line]
        );
    }
    let (kw_export, kw_type, ty_counter, ty_number) = (
        token_color(1, "export").unwrap(),
        token_color(1, "type").unwrap(),
        token_color(1, "Counter").unwrap(),
        token_color(1, "number").unwrap(),
    );
    assert_eq!(kw_type, kw_export);
    assert_eq!(ty_counter, ty_number);
    assert_ne!(kw_type, ty_counter);
}

#[test]
fn short_editable_document_settles_after_edit() {
    let before = "echo one\necho two\n";
    let after = "echo one\nprintf two\n";
    for name in ["s.sh", "notes.txt"] {
        let mut pump = Pump::new(light());
        let mut doc = pump.open(Source::new(before).file_name(name).mode(Mode::Editable));
        let _ = all_lines(&mut pump, &mut doc);
        doc.edit(after.into(), LineEdit::diff(before, after), 0..2);
        pump.run();
        doc.poll();
        assert_eq!(doc.provisional_from(), None, "{name}");
        assert!(
            (0..doc.line_count()).all(|i| !doc.is_provisional(i)),
            "{name}"
        );
        assert_eq!(
            all_lines(&mut pump, &mut doc),
            reference(after, syntax_for(name, after), &light(), LONG_LINE),
            "{name}"
        );
    }
}

#[test]
fn preprocessor_tokens_keep_their_theme_colour() {
    let custom = strata_kit::theme::parse_custom(
        "pink",
        "name = \"Pink\"\nbackground = \"#0c1a2b\"\nsurface = \"#122438\"\ntext = \"#c9deed\"\naccent = \"#4fd6ff\"\nmuted = \"#1e3a52\"\nhighlight = \"#244d68\"\nborder = \"#315b75\"\ndim_text = \"#6f8da3\"\nsyntax_preprocessor = \"#ff0080\"\n",
    )
    .unwrap();
    let look = custom.look();
    let expected = look.syntax_extra.preprocessor;
    assert_ne!(
        expected,
        look.syntax.color(rune_kit::syntax::Syntax::Keyword)
    );
    let theme = Theme::new(look.syntax, expected);
    let mut pump = Pump::new(theme);
    let mut doc =
        pump.open(Source::new("#include <stdio.h>\nint main(void) {}\n").file_name("main.c"));
    let lines = all_lines(&mut pump, &mut doc);
    assert!(
        lines[0]
            .iter()
            .any(|(range, color)| range.start == 0 && *color == expected),
        "preprocessor token not coloured: {:?}",
        lines[0]
    );
}
