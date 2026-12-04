// SPDX-License-Identifier: MIT

//! Soft-wrapping helpers for hover tooltips with long unbroken tokens.
//!
//! Rune's tooltip renderer wraps at word boundaries only, so an unbroken
//! filename or path wider than `HelpLook::max_width` overflows the tooltip box
//! and clips off-screen. Inserting zero-width space (`U+200B`) break
//! opportunities inside long unbroken runs lets Rune wrap cleanly within the
//! active `max_width` while keeping short names and naturally spaced text
//! untouched.

use std::borrow::Cow;

use unicode_segmentation::UnicodeSegmentation;

/// Pointer-rest delay in seconds before file-entry hover tooltips open (900 ms).
pub const ENTRY_DELAY_SECS: f64 = 0.9;

/// Zero-width space: a UAX #14 line-break opportunity with zero visual advance.
const ZWSP: char = '\u{200B}';

/// Unbroken runs up to this many grapheme clusters stay untouched so normal
/// words, dates, and short filenames are never modified.
const UNBROKEN_THRESHOLD: usize = 20;

/// Maximum grapheme clusters in a punctuation-delimited segment inside a long
/// unbroken run before falling back to per-grapheme break opportunities.
const SUB_SEGMENT_LIMIT: usize = 16;

/// Returns `text` with zero-width break opportunities inserted inside long
/// unbroken tokens so Rune's word-wrapping tooltip layout never overflows.
///
/// Short names, naturally spaced or hyphenated text, and line breaks stay
/// unchanged (`Cow::Borrowed`). Calling this more than once is idempotent.
pub fn wrappable(text: &str) -> Cow<'_, str> {
    if !needs_soft_breaks(text) {
        return Cow::Borrowed(text);
    }
    let mut out = String::with_capacity(text.len() + 32);
    for (line_idx, line) in text.split('\n').enumerate() {
        if line_idx > 0 {
            out.push('\n');
        }
        write_wrappable_line(line, &mut out);
    }
    Cow::Owned(out)
}

fn is_break_whitespace(ch: char) -> bool {
    ch.is_whitespace()
        && !matches!(
            ch,
            '\u{00A0}' | '\u{2007}' | '\u{202F}' | '\u{2060}' | '\u{FEFF}'
        )
}

fn is_existing_break(grapheme: &str, next: Option<&str>) -> bool {
    if grapheme == "\u{200B}" || grapheme.chars().all(is_break_whitespace) {
        return true;
    }
    grapheme == "-" && next.is_some_and(|n| !n.starts_with(|c: char| c.is_ascii_digit()))
}

fn is_preferred_break(grapheme: &str) -> bool {
    matches!(
        grapheme,
        "_" | "."
            | "-"
            | "/"
            | "\\"
            | ","
            | ";"
            | ":"
            | "="
            | "&"
            | "?"
            | "+"
            | "~"
            | ")"
            | "]"
            | "}"
    )
}

fn needs_soft_breaks(text: &str) -> bool {
    text.split('\n').any(line_needs_soft_breaks)
}

fn line_needs_soft_breaks(line: &str) -> bool {
    let mut run_len = 0usize;
    let mut iter = line.graphemes(true).peekable();
    while let Some(g) = iter.next() {
        if is_existing_break(g, iter.peek().copied()) {
            run_len = 0;
        } else {
            run_len += 1;
            if run_len > UNBROKEN_THRESHOLD {
                return true;
            }
        }
    }
    false
}

fn write_wrappable_line(line: &str, out: &mut String) {
    let mut run: Vec<&str> = Vec::new();
    let mut iter = line.graphemes(true).peekable();
    while let Some(g) = iter.next() {
        if is_existing_break(g, iter.peek().copied()) {
            flush_run(&mut run, out);
            out.push_str(g);
        } else {
            run.push(g);
        }
    }
    flush_run(&mut run, out);
}

fn flush_run(run: &mut Vec<&str>, out: &mut String) {
    if run.is_empty() {
        return;
    }
    if run.len() <= UNBROKEN_THRESHOLD {
        for g in run.drain(..) {
            out.push_str(g);
        }
        return;
    }
    write_broken_run(run, out);
    run.clear();
}

fn write_broken_run(run: &[&str], out: &mut String) {
    let mut start = 0usize;
    let mut seg_idx = 0usize;
    while start < run.len() {
        let mut end = start;
        while end < run.len() && !is_preferred_break(run[end]) {
            end += 1;
        }
        while end < run.len() && is_preferred_break(run[end]) {
            end += 1;
        }
        if seg_idx > 0 {
            out.push(ZWSP);
        }
        emit_sub_segment(&run[start..end], out);
        seg_idx += 1;
        start = end;
    }
}

fn emit_sub_segment(segment: &[&str], out: &mut String) {
    if segment.len() <= SUB_SEGMENT_LIMIT {
        for g in segment {
            out.push_str(g);
        }
        return;
    }
    for (idx, g) in segment.iter().enumerate() {
        if idx > 0 {
            out.push(ZWSP);
        }
        out.push_str(g);
    }
}

#[cfg(test)]
mod tests;
