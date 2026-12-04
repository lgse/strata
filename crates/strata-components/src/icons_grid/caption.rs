// SPDX-License-Identifier: MIT

use std::borrow::Cow;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::ops::Range;
use std::rc::Rc;

use rune::text::RichLayoutOptions;
use rune::{Span, TextStyle};
use strata_kit::look::Look;
use unicode_segmentation::UnicodeSegmentation;

use crate::collection::element::NameMatches;

/// How many cuts each of the cache's two generations holds: about a few screens of tiles.
const GENERATION: usize = 4096;

/// Zero-width space: a UAX #14 line-break opportunity with zero visual advance.
const ZWSP: char = '\u{200B}';

/// A name as a caption shows it.
#[derive(Clone, Debug, PartialEq)]
pub struct Cut {
    /// What the caption draws: the whole name, or its ends around an ellipsis.
    pub text: Rc<str>,
    /// The name was cut.
    pub cut: bool,
    /// The drawn text's size in points: the widest line, and the lines' height.
    pub size: (f32, f32),
}

/// A measured caption together with the exact wrappable string passed to Rune's text layout.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct DrawnCut {
    pub cut: Cut,
    pub display: Rc<str>,
}

impl DrawnCut {
    /// Highlight spans for `matches` on `shown_name`, mapped onto [`Self::display`].
    pub(super) fn spans(&self, shown_name: &str, matches: NameMatches, look: &Look) -> Vec<Span> {
        if matches.is_empty() {
            return Vec::new();
        }
        let on_cut = matches.onto(shown_name, &self.cut.text);
        if Rc::ptr_eq(&self.display, &self.cut.text) || self.display == self.cut.text {
            return on_cut.spans(look);
        }
        map_matches_to_display(&self.cut.text, &self.display, on_cut).spans(look)
    }
}

#[derive(Debug, Default)]
pub struct CaptionCache {
    current: RefCell<HashMap<u64, DrawnCut>>,
    old: RefCell<HashMap<u64, DrawnCut>>,
    /// Last cut length for `(layout_key, keep)` to seed binary search near the answer.
    hint: Cell<(u64, usize)>,
}

impl CaptionCache {
    /// `name` as a caption `width` points wide shows it in `font`, over at most `lines`.
    #[cfg(test)]
    pub fn get(&self, name: &str, font: TextStyle, width: f32, lines: usize) -> Cut {
        self.get_drawn(name, font, width, lines).cut
    }

    /// Like [`Self::get`], returning the exact string measured for Rune's text layout.
    pub(super) fn get_drawn(
        &self,
        name: &str,
        font: TextStyle,
        width: f32,
        lines: usize,
    ) -> DrawnCut {
        let key = key(name, font, width, lines);
        if let Some(drawn) = self.current.borrow().get(&key) {
            return drawn.clone();
        }
        let drawn = self.old.borrow_mut().remove(&key).unwrap_or_else(|| {
            let layout = CaptionLayout { font, width, lines };
            let lkey = layout.key();
            let (hkey, hkeep) = self.hint.get();
            let seed = if hkey == lkey { hkeep } else { 0 };
            let (drawn, keep) = cut_with_hint(name, layout, seed);
            if keep > 0 {
                self.hint.set((lkey, keep));
            }
            drawn
        });
        let mut current = self.current.borrow_mut();
        if current.len() >= GENERATION {
            *self.old.borrow_mut() = std::mem::take(&mut *current);
        }
        current.insert(key, drawn.clone());
        drawn
    }

    /// How many cuts it holds.
    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.current.borrow().len() + self.old.borrow().len()
    }
}

#[derive(Clone, Copy)]
struct CaptionLayout {
    font: TextStyle,
    width: f32,
    lines: usize,
}

impl CaptionLayout {
    fn key(self) -> u64 {
        let mut h = std::hash::DefaultHasher::new();
        self.font.hash(&mut h);
        self.width.to_bits().hash(&mut h);
        self.lines.hash(&mut h);
        rune::text::font_epoch().hash(&mut h);
        h.finish()
    }
}

fn key(name: &str, font: TextStyle, width: f32, lines: usize) -> u64 {
    let mut h = std::hash::DefaultHasher::new();
    name.hash(&mut h);
    font.hash(&mut h);
    width.to_bits().hash(&mut h);
    lines.hash(&mut h);
    // Fonts loaded since (a text size or family change) measure otherwise.
    rune::text::font_epoch().hash(&mut h);
    h.finish()
}

fn measure(text: &str, font: TextStyle, width: f32) -> (f32, f32) {
    rune::text::measure_with(
        text,
        &[],
        font,
        Some(width),
        RichLayoutOptions::new().wrap_anywhere(),
    )
}

/// The tallest `lines` lines may be, with half a point for rounding.
fn limit(font: TextStyle, lines: usize) -> f32 {
    lines as f32 * strata_kit::typography::line_of(font) + 0.5
}

/// `name` cut to fit `lines` lines `width` wide: the longest ends around "…" that fit.
#[cfg(test)]
pub fn cut(name: &str, font: TextStyle, width: f32, lines: usize) -> Cut {
    cut_drawn(name, font, width, lines).cut
}

#[cfg(test)]
pub(super) fn cut_drawn(name: &str, font: TextStyle, width: f32, lines: usize) -> DrawnCut {
    cut_with_hint(name, CaptionLayout { font, width, lines }, 0).0
}

fn cut_with_hint(name: &str, layout: CaptionLayout, hint: usize) -> (DrawnCut, usize) {
    let lines = layout.lines.max(1);
    let layout = CaptionLayout { lines, ..layout };
    let single_limit = limit(layout.font, 1);
    let max_limit = limit(layout.font, lines);
    let raw = measure(name, layout.font, layout.width);
    if raw.1 <= single_limit || name.is_empty() || (lines == 1 && raw.1 <= max_limit) {
        let text: Rc<str> = name.into();
        return (
            DrawnCut {
                display: Rc::clone(&text),
                cut: Cut {
                    text,
                    cut: false,
                    size: raw,
                },
            },
            0,
        );
    }
    if lines > 1 {
        let display = wrappable(name, layout.font, layout.width);
        let size = match &display {
            Cow::Borrowed(_) => raw,
            Cow::Owned(s) => measure(s, layout.font, layout.width),
        };
        if size.1 <= max_limit {
            let text: Rc<str> = name.into();
            let display: Rc<str> = match display {
                Cow::Borrowed(_) => Rc::clone(&text),
                Cow::Owned(s) => s.into(),
            };
            return (
                DrawnCut {
                    display,
                    cut: Cut {
                        text,
                        cut: false,
                        size,
                    },
                },
                0,
            );
        }
    }
    let mut search = CutSearch::new(name, layout, max_limit);
    search.narrow_from_hint(hint);
    search.finish()
}

fn is_whitespace_grapheme(g: &str) -> bool {
    !g.is_empty() && g.chars().all(char::is_whitespace)
}

fn is_dot_neighbor(g: &str) -> bool {
    !matches!(g, "." | "…" | "\u{200B}") && !is_whitespace_grapheme(g)
}

fn is_word_separator(g: &str) -> bool {
    matches!(g, "_" | "/" | "\\" | "-")
}

fn is_separator_break_next(sep: &str, next: &str) -> bool {
    if next == sep || matches!(next, "." | "…" | "\u{200B}") || is_whitespace_grapheme(next) {
        return false;
    }
    if sep == "-" {
        // UAX #14 already breaks after '-' before letters, but forbids breaking before digits.
        return next.starts_with(|c: char| c.is_ascii_digit());
    }
    true
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SeparatorBreak {
    None,
    Natural,
    InsertZwsp,
}

fn separator_break(g: &str, seen_word_char: bool, next: Option<&str>) -> SeparatorBreak {
    let Some(ng) = next else {
        return SeparatorBreak::None;
    };
    if !is_word_separator(g) {
        return SeparatorBreak::None;
    }
    if seen_word_char && is_separator_break_next(g, ng) {
        return SeparatorBreak::InsertZwsp;
    }
    if g == "-"
        && ng != "-"
        && !is_whitespace_grapheme(ng)
        && !ng.starts_with(|c: char| c.is_ascii_digit())
    {
        return SeparatorBreak::Natural;
    }
    SeparatorBreak::None
}

struct BreakScan<'a> {
    text: &'a str,
    graphemes: &'a [(usize, &'a str)],
    font: TextStyle,
    width: f32,
}

impl BreakScan<'_> {
    fn collect_breaks(&self) -> Vec<usize> {
        let mut breaks = Vec::new();
        let mut sub_start = 0usize;
        let mut seen_word_char = false;

        for (i, &(_, g)) in self.graphemes.iter().enumerate() {
            if is_whitespace_grapheme(g) || g == "\u{200B}" {
                self.collect_subtoken_dot_breaks(sub_start..i, &mut breaks);
                sub_start = i + 1;
                seen_word_char = false;
                continue;
            }
            if g == "…" {
                seen_word_char = false;
                continue;
            }
            let next = self.graphemes.get(i + 1).map(|&(_, ng)| ng);
            match separator_break(g, seen_word_char, next) {
                SeparatorBreak::InsertZwsp => {
                    self.collect_subtoken_dot_breaks(sub_start..(i + 1), &mut breaks);
                    breaks.push(i + 1);
                    sub_start = i + 1;
                    seen_word_char = false;
                }
                SeparatorBreak::Natural => {
                    self.collect_subtoken_dot_breaks(sub_start..(i + 1), &mut breaks);
                    sub_start = i + 1;
                    seen_word_char = false;
                }
                SeparatorBreak::None if !is_word_separator(g) && g != "." => {
                    seen_word_char = true;
                }
                SeparatorBreak::None => {}
            }
        }

        self.collect_subtoken_dot_breaks(sub_start..self.graphemes.len(), &mut breaks);
        breaks
    }

    fn collect_subtoken_dot_breaks(&self, range: Range<usize>, breaks: &mut Vec<usize>) {
        if range.end <= range.start + 2 {
            return;
        }
        let dots: Vec<usize> = ((range.start + 1)..(range.end - 1))
            .filter(|&k| {
                self.graphemes[k].1 == "."
                    && is_dot_neighbor(self.graphemes[k - 1].1)
                    && is_dot_neighbor(self.graphemes[k + 1].1)
            })
            .collect();
        if dots.is_empty() {
            return;
        }
        let start_byte = self.graphemes[range.start].0;
        let end_byte = self
            .graphemes
            .get(range.end)
            .map_or(self.text.len(), |&(b, _)| b);
        if rune::text::advance(&self.text[start_byte..end_byte], self.font) > self.width {
            breaks.extend(dots);
        }
    }
}

/// Inserts zero-width break opportunities at filename separators (`_`, `/`, `\`, `-` before
/// digits) and before `.ext` dots inside sub-tokens wider than `width`, so multi-line captions
/// break cleanly instead of splitting short extensions across lines.
fn wrappable(text: &str, font: TextStyle, width: f32) -> Cow<'_, str> {
    let graphemes: Vec<(usize, &str)> = text.grapheme_indices(true).collect();
    if graphemes.len() <= 1 {
        return Cow::Borrowed(text);
    }
    let scan = BreakScan {
        text,
        graphemes: &graphemes,
        font,
        width,
    };
    let breaks = scan.collect_breaks();
    if breaks.is_empty() {
        return Cow::Borrowed(text);
    }
    Cow::Owned(build_with_breaks(text, &graphemes, &breaks))
}

fn build_with_breaks(text: &str, graphemes: &[(usize, &str)], breaks: &[usize]) -> String {
    let mut out = String::with_capacity(text.len() + breaks.len() * ZWSP.len_utf8());
    let mut cursor = 0usize;
    for &idx in breaks {
        let byte = graphemes[idx].0;
        if byte > cursor {
            out.push_str(&text[cursor..byte]);
        }
        out.push(ZWSP);
        cursor = byte;
    }
    if cursor < text.len() {
        out.push_str(&text[cursor..]);
    }
    out
}

struct DisplayCursor<'a> {
    plain_pos: usize,
    disp_pos: usize,
    plain_chars: std::iter::Peekable<std::str::Chars<'a>>,
    disp_chars: std::iter::Peekable<std::str::Chars<'a>>,
}

impl<'a> DisplayCursor<'a> {
    fn new(plain: &'a str, display: &'a str) -> Self {
        Self {
            plain_pos: 0,
            disp_pos: 0,
            plain_chars: plain.chars().peekable(),
            disp_chars: display.chars().peekable(),
        }
    }

    fn advance(&mut self, target_plain: usize, skip_inserted_zwsp: bool) -> usize {
        while self.plain_pos < target_plain {
            let Some(dch) = self.disp_chars.next() else {
                break;
            };
            self.disp_pos += dch.len_utf8();
            if self.plain_chars.peek() == Some(&dch) {
                self.plain_chars.next();
                self.plain_pos += dch.len_utf8();
            }
        }
        if skip_inserted_zwsp {
            while let Some(&dch) = self.disp_chars.peek() {
                if self.plain_chars.peek() == Some(&dch) {
                    break;
                }
                self.disp_chars.next();
                self.disp_pos += dch.len_utf8();
            }
        }
        self.disp_pos
    }
}

fn map_matches_to_display(plain: &str, display: &str, matches: NameMatches) -> NameMatches {
    let mut cursor = DisplayCursor::new(plain, display);
    let mut mapped: Vec<Range<usize>> = Vec::new();
    for range in matches.ranges() {
        let start = cursor.advance(range.start, true);
        let end = cursor.advance(range.end, false);
        if start < end {
            mapped.push(start..end);
        }
    }
    NameMatches::new(mapped)
}

struct CutSearch<'a> {
    name: &'a str,
    starts: Vec<usize>,
    buf: String,
    layout: CaptionLayout,
    limit: f32,
    lo: usize,
    hi: usize,
    best_size: Option<(f32, f32)>,
}

impl<'a> CutSearch<'a> {
    fn new(name: &'a str, layout: CaptionLayout, limit: f32) -> Self {
        let starts: Vec<usize> = name.grapheme_indices(true).map(|(i, _)| i).collect();
        let hi = starts.len().saturating_sub(1);
        Self {
            name,
            starts,
            buf: String::with_capacity(name.len() + '…'.len_utf8()),
            layout,
            limit,
            lo: 0,
            hi,
            best_size: None,
        }
    }

    fn grapheme(&self, index: usize) -> &'a str {
        let start = self.starts[index];
        let end = self
            .starts
            .get(index + 1)
            .copied()
            .unwrap_or(self.name.len());
        &self.name[start..end]
    }

    fn fill(&mut self, keep: usize) {
        self.buf.clear();
        let mut head = keep.div_ceil(2);
        while head > 0 && is_whitespace_grapheme(self.grapheme(head - 1)) {
            head -= 1;
        }
        let mut tail = keep / 2;
        let total = self.starts.len();
        while tail > 0 && is_whitespace_grapheme(self.grapheme(total - tail)) {
            tail -= 1;
        }
        if head > 0 {
            let head_end = self.starts.get(head).copied().unwrap_or(self.name.len());
            self.buf.push_str(&self.name[..head_end]);
        }
        self.buf.push('…');
        if tail > 0 {
            let tail_start = self.starts[total - tail];
            self.buf.push_str(&self.name[tail_start..]);
        }
    }

    fn measure_buf(&self) -> (f32, f32) {
        if self.layout.lines > 1 {
            let wrapped = wrappable(&self.buf, self.layout.font, self.layout.width);
            measure(&wrapped, self.layout.font, self.layout.width)
        } else {
            measure(&self.buf, self.layout.font, self.layout.width)
        }
    }

    fn probe(&mut self, keep: usize) -> Option<(f32, f32)> {
        self.fill(keep);
        let size = self.measure_buf();
        (size.1 <= self.limit).then_some(size)
    }

    fn narrow_from_hint(&mut self, hint: usize) {
        if hint == 0 || hint > self.hi {
            return;
        }
        if let Some(size) = self.probe(hint) {
            self.lo = hint;
            self.best_size = Some(size);
            if hint < self.hi {
                match self.probe(hint + 1) {
                    Some(next) => {
                        self.lo = hint + 1;
                        self.best_size = Some(next);
                    }
                    None => self.hi = hint,
                }
            }
            return;
        }
        self.hi = hint - 1;
        if self.hi > 0 {
            match self.probe(self.hi) {
                Some(prev) => {
                    self.lo = self.hi;
                    self.best_size = Some(prev);
                }
                None => self.hi -= 1,
            }
        }
    }

    fn finish(mut self) -> (DrawnCut, usize) {
        // The most grapheme clusters kept that still fit: fitting shrinks as more are kept.
        while self.lo < self.hi {
            let mid = (self.lo + self.hi).div_ceil(2);
            if let Some(size) = self.probe(mid) {
                self.lo = mid;
                self.best_size = Some(size);
            } else {
                self.hi = mid - 1;
            }
        }
        self.fill(self.lo);
        let wrapped = if self.layout.lines > 1 {
            wrappable(&self.buf, self.layout.font, self.layout.width)
        } else {
            Cow::Borrowed(self.buf.as_str())
        };
        let size = self
            .best_size
            .unwrap_or_else(|| measure(&wrapped, self.layout.font, self.layout.width));
        let keep = self.lo;
        let text: Rc<str> = self.buf.as_str().into();
        let display: Rc<str> = match wrapped {
            Cow::Borrowed(_) => Rc::clone(&text),
            Cow::Owned(s) => s.into(),
        };
        (
            DrawnCut {
                display,
                cut: Cut {
                    text,
                    cut: true,
                    size,
                },
            },
            keep,
        )
    }
}
