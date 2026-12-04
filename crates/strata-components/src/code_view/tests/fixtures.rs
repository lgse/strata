// SPDX-License-Identifier: MIT

use std::fmt::Write;
use std::sync::OnceLock;

const WORDS: &[&str] = &[
    "acorn", "amber", "anchor", "apple", "archive", "arrow", "atlas", "badge", "balance", "bamboo",
    "barrel", "beacon", "berry", "border", "branch", "breeze", "bridge", "bucket", "buffer",
    "bundle", "button", "cabin", "cable", "cactus", "camera", "candle", "canvas", "canyon",
];
const VERBS: &[&str] = &[
    "build", "check", "clear", "close", "collect", "compute", "convert", "count", "create",
    "decode", "encode", "fetch", "filter", "find", "flush", "format", "gather", "handle", "insert",
    "load", "measure", "merge", "parse", "place", "prepare", "publish", "query", "reduce",
];

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }
    fn below(&mut self, n: usize) -> usize {
        ((self.next() >> 11) % n as u64) as usize
    }
    fn word(&mut self) -> &'static str {
        WORDS[self.below(WORDS.len())]
    }
    fn verb(&mut self) -> &'static str {
        VERBS[self.below(VERBS.len())]
    }
    fn num(&mut self) -> u32 {
        [0, 1, 2, 4, 8, 16, 32, 64, 128, 256, 1024, 4096][self.below(12)]
    }
    fn pascal(&mut self) -> String {
        let (a, b) = (self.word(), self.word());
        format!(
            "{}{}{}{}",
            a[..1].to_ascii_uppercase(),
            &a[1..],
            b[..1].to_ascii_uppercase(),
            &b[1..]
        )
    }
}

fn finish(mut lines: Vec<String>, total: usize, filler: &str) -> String {
    lines.truncate(total);
    lines.resize_with(total, || filler.to_owned());
    let mut out = String::with_capacity(lines.iter().map(|l| l.len() + 1).sum());
    for line in &lines {
        out.push_str(line.trim_end());
        out.push('\n');
    }
    out
}

fn build_lines(
    total: usize,
    seed: u64,
    head: &[&str],
    filler: &str,
    mut step: impl FnMut(&mut Rng, usize) -> String,
) -> String {
    let mut r = Rng(seed | 1);
    let mut out: Vec<String> = head.iter().map(|s| (*s).to_owned()).collect();
    let mut idx = 0;
    while out.len() < total {
        out.extend(step(&mut r, idx).lines().map(str::to_owned));
        idx += 1;
    }
    finish(out, total, filler)
}

fn generate_js(total: usize, seed: u64) -> String {
    let mut r = Rng(seed | 1);
    let mut out = vec![
        "// Synthetic JS.".into(),
        "'use strict';".into(),
        String::new(),
    ];
    while out.len() < total {
        let (ty, a, b, v, n) = (r.pascal(), r.word(), r.word(), r.verb(), r.num());
        let blk = if r.below(2) == 0 {
            format!(
                "const {} = Object.freeze({{ {a}: '{a} {b}', count: {n}, re: /^[{a}]+-\\d+$/i, flags: [true, null] }});\n\n",
                a.to_ascii_uppercase()
            )
        } else {
            format!(
                "/** {a} */\nexport async function {v}{ty}({a}, {b} = {n}) {{\n  const note = `\n    <section class=\"{a}\">${{{a} ?? '{b}'}}</section>`;\n  return note.replace(/\\s+/g, ' ');\n}}\n\n"
            )
        };
        out.extend(blk.lines().map(str::to_owned));
    }
    out.truncate(total);
    for q in 1..=3 {
        let idx = q * total / 4;
        if idx < out.len() {
            let mut line = format!("export const {}List = [", r.word());
            while line.len() < 2050 {
                let _ = write!(line, "'{}', {}, ", r.word(), r.num());
            }
            line.push_str("null];");
            out[idx] = line;
        }
    }
    finish(out, total, "// filler")
}

pub(crate) fn fixture(name: &str) -> &'static str {
    static RUST: OnceLock<String> = OnceLock::new();
    static C_SRC: OnceLock<String> = OnceLock::new();
    static JS: OnceLock<String> = OnceLock::new();
    static PYTHON: OnceLock<String> = OnceLock::new();
    static MARKDOWN: OnceLock<String> = OnceLock::new();
    static SHELL: OnceLock<String> = OnceLock::new();

    match name {
        "rust-50k.rs" => RUST.get_or_init(|| build_lines(50_000, 1, &["//! Rust.", "#![allow(dead_code)]", ""], "// filler", |r, _| {
            let (ty, a, b, v, n) = (r.pascal(), r.word(), r.word(), r.verb(), r.num());
            match r.below(3) {
                0 => format!("/// `{a}`.\n#[derive(Debug, Clone)]\npub struct {ty}<'a> {{ pub {a}: &'a str, pub {b}: Vec<u8> }}\n\n"),
                1 => format!("/* /* nested {b} */ */\npub fn {v}_{a}(input: &[u8], {b}: u64) -> Result<u64, &'static str> {{\n    // sum {a}\n    let s = r#\"{a} \"q\" {b}\"#;\n    if {b}.saturating_add({n}) == 0 && !s.is_empty() {{ return Err(\"{a}\"); }}\n    Ok({b})\n}}\n\n"),
                _ => format!("pub enum {ty} {{ Empty, Count(u32), Named {{ {a}: i64, {b}: bool }} }}\npub const MAX_{}: u64 = 0x{:02x}_u64 + {n};\n\n", a.to_ascii_uppercase(), n & 0xff),
            }
        })),
        "c-50k.c" => C_SRC.get_or_init(|| build_lines(50_000, 2, &["/* C. */", "#include <stdint.h>", ""], "/* filler */", |r, _| {
            let (a, b, v, n) = (r.word(), r.word(), r.verb(), r.num());
            let u = a.to_ascii_uppercase();
            if r.below(2) == 0 {
                format!("#ifndef {u}_H\n#define {u}_H ({n}u << 2)\n#define {u}_L \"{a}: %d\\n\"\n#endif\ntypedef struct {a}_{b} {{ size_t {a}; uint32_t {b}; }} {a}_{b}_t;\n\n")
            } else {
                format!("/** {a}. */\nstatic uint32_t {v}_{a}(const uint8_t *{a}, size_t {b}) {{\n    // walk\n    if ({a} == NULL) return 0;\n    return 0x{:04x}u + {n};\n}}\n\n", n & 0xffff)
            }
        })),
        "js-50k.js" => JS.get_or_init(|| generate_js(50_000, 3)),
        "python-50k.py" => PYTHON.get_or_init(|| build_lines(50_000, 4, &["\"\"\"Python.\"\"\"", "from __future__ import annotations", ""], "# filler", |r, _| {
            let (ty, a, b, v, n) = (r.pascal(), r.word(), r.word(), r.verb(), r.num());
            if r.below(2) == 0 {
                format!("class {ty}:\n    \"\"\"{a} {b}.\"\"\"\n    {a}: str = '{a}'\n    {b}: int = {n}\n\n")
            } else {
                format!("async def {v}_{a}({a}: list[int], {b}: int = {n}) -> int:\n    # filter\n    label = f\"{a} {{{b}!r}}\"\n    if not label: raise ValueError(r'\\d+-{a}')\n    return sum(x * {b} for x in {a})\n\n")
            }
        })),
        "markdown-50k.md" => MARKDOWN.get_or_init(|| build_lines(50_000, 5, &["# Markdown", "", "Generated.", ""], "", |r, idx| {
            let (a, b, v, n) = (r.word(), r.word(), r.verb(), r.num());
            match idx % 4 {
                0 => match ["rust", "c", "js", "python", "sh", "json", "yaml"][(idx / 4) % 7] {
                    "rust" => format!("```rust\npub fn {v}_{a}(x: u64) -> u64 {{ let m = \"{a}\"; x + m.len() as u64 + {n} }}\n```\n\n"),
                    "c" => format!("```c\n#define LIMIT {n}\nstatic int {v}_{a}(void) {{ return LIMIT; }}\n```\n\n"),
                    "js" => format!("```js\nexport const {a} = '{b}';\n```\n\n"),
                    "python" => format!("```python\ndef {v}_{a}() -> str: return \"{a} {b}\"\n```\n\n"),
                    "sh" => format!("```sh\nlocal {a}=\"{b}\"\necho \"${{{a}}}\"\n```\n\n"),
                    "json" => format!("```json\n{{ \"{a}\": \"{b}\", \"count\": {n} }}\n```\n\n"),
                    _ => format!("```yaml\n{a}:\n  {b}: {n}\n```\n\n"),
                },
                1 => format!("## {a} and {b}\n\nParagraph with **{a}**, *{b}*, `{v}()` and [{a}](https://example.com/{a}).\n\n"),
                2 => format!("- {a} with `{b}`\n- {b} with {n}\n\n> Note about {a}.\n\n"),
                _ => format!("| {a} | {b} | count |\n| --- | :---: | ---: |\n| `{v}` | {b} | {n} |\n\n"),
            }
        })),
        "shell-5k.sh" => SHELL.get_or_init(|| {
            let mut r = Rng(6 | 1);
            let mut out = vec!["#!/usr/bin/env bash".into(), "# Shell.".into(), "set -euo pipefail".into(), String::new()];
            while out.len() < 5_000 {
                let (a, b, v, n) = (r.word(), r.word(), r.verb(), r.num());
                let pick = if (90..=110).contains(&out.len()) { 0 } else { r.below(6) };
                let blk = match pick {
                    0..=2 => format!("{v}_{a}() {{\n    # {a}\n    local {a}=\"${{{b}:-{a}}}\"\n    local count=$(( {n} + 1 ))\n    echo \"{a}: ${{{a}}} ($count)\"\n    if [[ -n \"${{{a}}}\" ]]; then printf '%s\\n' '{b}'; fi\n}}\n\n"),
                    3..=4 => format!("{v}_{b}() {{\n    case \"${{{b}}}\" in\n        {a}|{b}) echo \"matched {a}\" ;;\n        *) echo \"other {b}\" >&2 ;;\n    esac\n}}\n\n"),
                    _ => format!("write_{a}() {{\n    cat <<EOF\n{a} value ${{{a}}}\nEOF\n    cat <<'EOF' > \"/dev/null\"\n{b} literal\nEOF\n}}\n\n"),
                };
                out.extend(blk.lines().map(str::to_owned));
            }
            finish(out, 5_000, "true")
        }),
        other => panic!("unknown code fixture: {other}"),
    }
}
