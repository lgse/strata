// SPDX-License-Identifier: MIT

use std::borrow::Cow;
use std::collections::{HashMap, HashSet, VecDeque};
use std::ops::Range;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;

use rune::Color;
use rune_highlights::{
    HighlightSession, Lang, LineStatus, SessionConfig, StepBudget, Token as LexToken,
};

use super::detect;
use super::palette::{Class, class_of, palette};
use super::{LineEdit, Mode, Options, Theme};

/// A run of a line: its byte range within the line's content (no line break) and its class.
pub(crate) type Token = (u32, u32, Class);

pub(crate) type LineTokens = Box<[Token]>;

/// What the engine sends the UI side.
#[derive(Debug)]
pub(crate) enum Reply {
    /// The language detection picked.
    Opened {
        syntax: String,
    },
    /// Colours of classes `from..`; `from == 0` replaces the palette (a theme switch).
    Palette {
        from: usize,
        colors: Vec<Option<Color>>,
    },
    Lines {
        generation: u64,
        first: usize,
        lines: Vec<LineTokens>,
        exact: bool,
    },
    Settled {
        generation: u64,
        from: usize,
    },
    /// The document has no work left after request `seq`.
    Idle {
        seq: u64,
    },
    Block {
        key: u64,
        code: Arc<str>,
        tokens: Vec<Token>,
    },
    /// Highlighting failed (a lexer error or a panic): draw the text plain.
    Failed,
}

#[derive(Clone, Debug)]
pub(crate) struct Lines {
    pub(crate) text: Arc<str>,
    starts: Vec<usize>,
}

impl Lines {
    pub(crate) fn new(text: Arc<str>) -> Lines {
        let mut starts = vec![0];
        starts.extend(text.match_indices('\n').map(|(i, _)| i + 1));
        Lines { text, starts }
    }

    pub(crate) fn len(&self) -> usize {
        self.starts.len()
    }

    /// Where line `i` starts in the text.
    pub(crate) fn start(&self, i: usize) -> usize {
        self.starts.get(i).copied().unwrap_or(self.text.len())
    }
}

/// The text Rune lexes. Rune ends a line at a lone `\r` but [`Lines`] doesn't, so it lexes as
/// a space: same byte offsets, same lines.
pub(super) fn lexed(text: &str) -> Cow<'_, str> {
    if !text.contains('\r') {
        return Cow::Borrowed(text);
    }
    let bytes = text.as_bytes();
    let lone = |i: usize| bytes.get(i + 1) != Some(&b'\n');
    Cow::Owned(
        text.char_indices()
            .map(|(i, c)| if c == '\r' && lone(i) { ' ' } else { c })
            .collect(),
    )
}

/// The language `lang` names, or plain text; unknown code tags use Rune's generic lexer.
pub(super) fn resolve_lang(lang: Option<&str>) -> Lang {
    lang.map_or(Lang::PLAIN, Lang::from_name_or_auto)
}

/// `tokens` as the UI's classes, shifted by `at` bytes.
fn tokens_of(tokens: &[(Range<usize>, LexToken)], at: u32) -> LineTokens {
    tokens
        .iter()
        .filter_map(|(range, token)| {
            let class = class_of(*token)?;
            Some((range.start as u32 + at, range.end as u32 + at, class))
        })
        .collect()
}

/// One open text.
pub(crate) struct Doc {
    lines: Lines,
    session: HighlightSession,
    editable: bool,
    generation: u64,
    /// A show request not yet served.
    show: Option<Range<usize>>,
    /// An edit's foreground target, not yet run.
    foreground: Option<Range<usize>>,
    /// The last window asked for, re-sent on settle.
    view: Option<Range<usize>>,
    /// True between an edit and the end of its background pass.
    provisional: bool,
    seq: u64,
    idle_owed: bool,
    outbox: Vec<Reply>,
    scratch: Vec<(Range<usize>, LexToken)>,
    /// Lines parsed, for tests.
    pub(crate) parsed: u64,
}

impl Doc {
    fn line_count(&self) -> usize {
        self.lines.len()
    }

    fn has_work(&self) -> bool {
        self.show.is_some()
            || self.foreground.is_some()
            || self.provisional
            || self.session.is_pending()
    }

    /// Line `line`'s tokens, as the UI's classes.
    fn tokens(&mut self, line: usize) -> LineTokens {
        match self.session.line_tokens_into(line, &mut self.scratch) {
            None | Some(LineStatus::Plain) => Box::default(),
            Some(_) => tokens_of(&self.scratch, 0),
        }
    }

    /// Lexes until `range`'s lines are settled.
    fn ready(&mut self, range: Range<usize>) {
        while !self.session.is_viewport_ready(range.clone()) {
            let r = self.session.step(range.clone(), StepBudget::DEFAULT);
            self.parsed += r.lines_processed as u64;
            if r.lines_processed == 0 && r.bytes_processed == 0 {
                break;
            }
        }
    }

    /// Queues `tokens` for line `line` in the reply outbox, joining a run of lines.
    fn emit(&mut self, line: usize, tokens: LineTokens, exact: bool) {
        let generation = self.generation;
        if let Some(Reply::Lines {
            generation: g,
            first,
            lines,
            exact: e,
        }) = self.outbox.last_mut()
            && *g == generation
            && *e == exact
            && *first + lines.len() == line
        {
            lines.push(tokens);
            return;
        }
        self.outbox.push(Reply::Lines {
            generation,
            first: line,
            lines: vec![tokens],
            exact,
        });
    }

    fn emit_range(&mut self, range: Range<usize>) {
        self.ready(range.clone());
        for line in range {
            let tokens = self.tokens(line);
            self.emit(line, tokens, true);
        }
    }

    /// One background slice, settling the window once the pass is done.
    fn pass_slice(&mut self) {
        let view = self.view.clone().unwrap_or(0..0);
        let r = self.session.step(view, StepBudget::DEFAULT);
        self.parsed += r.lines_processed as u64;
        if self.provisional && !self.session.is_pending() {
            if let Some(view) = self.view.clone() {
                self.emit_range(view);
            }
            let from = self.line_count();
            self.outbox.push(Reply::Settled {
                generation: self.generation,
                from,
            });
            self.provisional = false;
        }
    }

    fn apply_edit(
        &mut self,
        text: Arc<str>,
        edit: LineEdit,
        generation: u64,
        visible: Range<usize>,
        overscan: usize,
    ) {
        let old = std::mem::replace(&mut self.lines, Lines::new(text));
        let n = self.lines.len();
        let valid =
            edit.first + edit.removed <= old.len() && old.len() - edit.removed + edit.inserted == n;
        let win = window(visible, overscan, n);
        self.generation = generation;
        if !self.editable || !valid {
            self.session.reset(&lexed(&self.lines.text));
            self.provisional = false;
            self.foreground = None;
            self.show = Some(win.clone());
            self.view = Some(win);
            return;
        }
        let (first, inserted) = (edit.first, edit.inserted);
        let range = old.start(first)..old.start(first + edit.removed);
        let new = &self.lines.text[self.lines.start(first)..self.lines.start(first + inserted)];
        if self.session.apply_byte_edit(range, &lexed(new)).is_err()
            || self.session.byte_len() != self.lines.text.len()
        {
            self.session.reset(&lexed(&self.lines.text));
        }
        self.provisional = true;
        let target = first.min(win.start)..(first + inserted).max(win.end).min(n);
        self.foreground = Some(target.clone());
        self.view = Some(target);
        self.show = None;
    }

    fn run_foreground(&mut self) {
        if let Some(target) = self.foreground.take() {
            self.emit_range(target);
        }
    }

    fn serve_show(&mut self) {
        if let Some(range) = self.show.take() {
            self.view = Some(range.clone());
            self.emit_range(range);
        }
    }
}

/// The viewport plus the overscan below it, within the text.
fn window(visible: Range<usize>, overscan: usize, n: usize) -> Range<usize> {
    visible.start.min(n)..visible.end.saturating_add(overscan).min(n)
}

/// A Markdown adapter's block pool: where its blocks' replies go.
struct Pool {
    outbox: Vec<Reply>,
}

/// A code block being highlighted.
struct BlockJob {
    pool: u64,
    key: u64,
    lang: &'static str,
    code: Arc<str>,
}

/// A request to open a text.
pub(crate) struct OpenArgs {
    pub(crate) text: Arc<str>,
    pub(crate) file_name: Option<String>,
    pub(crate) syntax: Option<String>,
    pub(crate) mode: Mode,
}

/// The highlighter thread's state: every document, block pool and block job.
pub(crate) struct Engine {
    /// False when Rune's lexers are unavailable: everything answers plain at once.
    available: bool,
    theme: Theme,
    opts: Options,
    docs: HashMap<u64, Doc>,
    pools: HashMap<u64, Pool>,
    blocks: VecDeque<BlockJob>,
    /// Replies for each document or pool, in order.
    out: Vec<(u64, Reply)>,
    /// The document the next background slice starts looking from.
    turn: usize,
}

impl Engine {
    pub(crate) fn new(theme: Theme, opts: Options) -> Engine {
        Engine {
            available: true,
            theme,
            opts,
            docs: HashMap::new(),
            pools: HashMap::new(),
            blocks: VecDeque::new(),
            out: Vec::new(),
            turn: 0,
        }
    }

    #[cfg(test)]
    pub(crate) fn unavailable(theme: Theme, opts: Options) -> Engine {
        Engine {
            available: false,
            ..Engine::new(theme, opts)
        }
    }

    fn config(&self) -> SessionConfig {
        SessionConfig::default().with_max_line_bytes(Some(self.opts.long_line))
    }

    /// Opens a text, replacing any open under `id` (a retry after a failure).
    pub(crate) fn open(&mut self, id: u64, seq: u64, args: OpenArgs) {
        let built = if self.available {
            let cfg = self.config();
            catch_unwind(AssertUnwindSafe(|| {
                let lang = detect::detect(
                    args.syntax.as_deref(),
                    args.file_name.as_deref(),
                    &args.text,
                );
                HighlightSession::with_config(resolve_lang(lang), &lexed(&args.text), cfg)
            }))
            .ok()
        } else {
            None
        };
        let Some(session) = built else {
            self.docs.remove(&id);
            self.out.push((id, Reply::Failed));
            self.out.push((id, Reply::Idle { seq }));
            return;
        };
        let mut doc = Doc {
            lines: Lines::new(args.text),
            session,
            editable: args.mode == Mode::Editable,
            generation: 0,
            show: None,
            foreground: None,
            view: None,
            provisional: false,
            seq,
            idle_owed: true,
            outbox: Vec::new(),
            scratch: Vec::new(),
            parsed: 0,
        };
        let syntax = doc.session.lang().name().to_owned();
        doc.outbox.push(Reply::Opened { syntax });
        doc.outbox.push(Reply::Palette {
            from: 0,
            colors: palette(&self.theme),
        });
        self.docs.insert(id, doc);
    }

    pub(crate) fn show(&mut self, id: u64, seq: u64, lines: Range<usize>) {
        if let Some(doc) = self.docs.get_mut(&id) {
            let n = doc.line_count();
            doc.show = Some(lines.start.min(n)..lines.end.min(n));
            doc.seq = seq;
            doc.idle_owed = true;
        }
    }

    pub(crate) fn edit(
        &mut self,
        id: u64,
        seq: u64,
        generation: u64,
        text: Arc<str>,
        edit: LineEdit,
        visible: Range<usize>,
    ) {
        let overscan = self.opts.overscan;
        if let Some(doc) = self.docs.get_mut(&id) {
            doc.apply_edit(text, edit, generation, visible, overscan);
            doc.seq = seq;
            doc.idle_owed = true;
        }
    }

    pub(crate) fn close(&mut self, id: u64) {
        self.docs.remove(&id);
        if self.pools.remove(&id).is_some() {
            self.blocks.retain(|b| b.pool != id);
        }
    }

    pub(crate) fn open_pool(&mut self, id: u64) {
        self.pools.insert(
            id,
            Pool {
                outbox: vec![Reply::Palette {
                    from: 0,
                    colors: palette(&self.theme),
                }],
            },
        );
    }

    /// Queues a code block. A block with no lexer for its language answers plain at once.
    pub(crate) fn block(&mut self, pool: u64, key: u64, lang: &str, code: Arc<str>) {
        if !self.pools.contains_key(&pool) {
            return;
        }
        let Some(lang) = detect::by_token(lang).filter(|_| self.available) else {
            if let Some(p) = self.pools.get_mut(&pool) {
                p.outbox.push(Reply::Block {
                    key,
                    code,
                    tokens: Vec::new(),
                });
            }
            return;
        };
        self.blocks.push_back(BlockJob {
            pool,
            key,
            lang,
            code,
        });
    }

    pub(crate) fn forget(&mut self, pool: u64, keys: &[u64]) {
        let keys: HashSet<u64> = keys.iter().copied().collect();
        self.blocks
            .retain(|b| b.pool != pool || !keys.contains(&b.key));
    }

    /// Re-colours every document and pool, with no re-lex.
    pub(crate) fn set_theme(&mut self, theme: Theme) {
        self.theme = theme;
        for doc in self.docs.values_mut() {
            doc.outbox.push(Reply::Palette {
                from: 0,
                colors: palette(&theme),
            });
        }
        for pool in self.pools.values_mut() {
            pool.outbox.push(Reply::Palette {
                from: 0,
                colors: palette(&theme),
            });
        }
    }

    pub(crate) fn has_work(&self) -> bool {
        !self.blocks.is_empty() || self.docs.values().any(Doc::has_work)
    }

    pub(crate) fn step(&mut self) -> bool {
        if !self.available {
            // No lexers: open answered `Failed`, blocks answered plain; nothing to do.
            return false;
        }
        let mut ids: Vec<u64> = self.docs.keys().copied().collect();
        ids.sort_unstable();
        let did = if let Some(&id) = ids.iter().find(|id| self.docs[id].foreground.is_some()) {
            self.guarded(id, Doc::run_foreground)
        } else if let Some(&id) = ids.iter().find(|id| self.docs[id].show.is_some()) {
            self.guarded(id, Doc::serve_show)
        } else if !self.blocks.is_empty() {
            self.block_slice();
            true
        } else if let Some(id) = self.next_pass(&ids) {
            self.guarded(id, Doc::pass_slice)
        } else {
            false
        };
        self.collect();
        did
    }

    /// The next document with a background pass, taking turns.
    fn next_pass(&mut self, ids: &[u64]) -> Option<u64> {
        let n = ids.len();
        let found = (0..n)
            .map(|i| ids[(self.turn + i) % n])
            .find(|id| self.docs[id].session.is_pending() || self.docs[id].provisional)?;
        self.turn = self.turn.wrapping_add(1);
        Some(found)
    }

    /// Runs `f` on a document. A panic or a faulted session ends highlighting for it.
    fn guarded(&mut self, id: u64, f: impl FnOnce(&mut Doc)) -> bool {
        let Some(doc) = self.docs.get_mut(&id) else {
            return false;
        };
        doc.idle_owed = true;
        let seq = doc.seq;
        let ok = catch_unwind(AssertUnwindSafe(|| f(doc))).is_ok();
        let faulted = ok && self.docs.get(&id).is_some_and(|d| d.session.is_faulted());
        if !ok || faulted {
            // The state may be half-updated: drop it, and let the text draw plain.
            self.docs.remove(&id);
            self.out.push((id, Reply::Failed));
            self.out.push((id, Reply::Idle { seq }));
        }
        true
    }

    /// Lexes one whole block job: a panic leaves the block plain, the rest go on.
    fn block_slice(&mut self) {
        let Some(job) = self.blocks.pop_front() else {
            return;
        };
        let cfg = self.config();
        let Some(pool) = self.pools.get_mut(&job.pool) else {
            return;
        };
        let tokens = catch_unwind(AssertUnwindSafe(|| {
            let mut session =
                HighlightSession::with_config(resolve_lang(Some(job.lang)), &lexed(&job.code), cfg);
            session.flush();
            let lines = Lines::new(job.code.clone());
            let mut scratch = Vec::new();
            let mut tokens = Vec::new();
            for line in 0..lines.len() {
                match session.line_tokens_into(line, &mut scratch) {
                    None | Some(LineStatus::Plain) => {}
                    Some(_) => {
                        let at = lines.start(line) as u32;
                        tokens.extend(tokens_of(&scratch, at));
                    }
                }
            }
            tokens
        }))
        .unwrap_or_default();
        pool.outbox.push(Reply::Block {
            key: job.key,
            code: job.code,
            tokens,
        });
    }

    fn collect(&mut self) {
        let mut ids: Vec<u64> = self.docs.keys().copied().collect();
        ids.sort_unstable();
        for id in ids {
            let Some(doc) = self.docs.get_mut(&id) else {
                continue;
            };
            for reply in doc.outbox.drain(..) {
                self.out.push((id, reply));
            }
            if doc.idle_owed && !doc.has_work() {
                doc.idle_owed = false;
                self.out.push((id, Reply::Idle { seq: doc.seq }));
            }
        }
        let mut pools: Vec<u64> = self.pools.keys().copied().collect();
        pools.sort_unstable();
        for id in pools {
            let Some(pool) = self.pools.get_mut(&id) else {
                continue;
            };
            for reply in pool.outbox.drain(..) {
                self.out.push((id, reply));
            }
        }
    }

    pub(crate) fn fail_all(&mut self) {
        let mut ids: Vec<(u64, u64)> = self.docs.iter().map(|(&id, d)| (id, d.seq)).collect();
        ids.sort_unstable();
        for (id, seq) in ids {
            self.out.push((id, Reply::Failed));
            self.out.push((id, Reply::Idle { seq }));
        }
        self.docs.clear();
        for job in self.blocks.drain(..) {
            self.out.push((
                job.pool,
                Reply::Block {
                    key: job.key,
                    code: job.code,
                    tokens: Vec::new(),
                },
            ));
        }
        for (&id, pool) in &mut self.pools {
            for reply in pool.outbox.drain(..) {
                if let Reply::Block { key, code, .. } = reply {
                    let tokens = Vec::new();
                    self.out.push((id, Reply::Block { key, code, tokens }));
                }
            }
        }
    }

    /// The replies collected so far, without collecting more (after [`Engine::fail_all`]).
    pub(crate) fn take_raw(&mut self) -> Vec<(u64, Reply)> {
        std::mem::take(&mut self.out)
    }

    /// Takes the replies collected so far, after a request or a step.
    pub(crate) fn take_out(&mut self) -> Vec<(u64, Reply)> {
        self.collect();
        std::mem::take(&mut self.out)
    }

    /// The keys of `pool`'s block jobs still queued.
    #[cfg(test)]
    pub(crate) fn queued_blocks(&self, pool: u64) -> Vec<u64> {
        self.blocks
            .iter()
            .filter(|b| b.pool == pool)
            .map(|b| b.key)
            .collect()
    }

    #[cfg(test)]
    pub(crate) fn doc(&self, id: u64) -> Option<&Doc> {
        self.docs.get(&id)
    }
}
