// SPDX-License-Identifier: MIT

use super::layer::PlainText;
use super::model::Shared;

pub(crate) const MAX_HITS: usize = 100_000;

#[derive(Clone, Copy)]
pub(crate) enum SearchSource<'a> {
    Layer(&'a Shared),
    Plain(&'a PlainText),
}

impl SearchSource<'_> {
    fn find(&self, query: &str) -> Vec<(usize, usize)> {
        match self {
            Self::Layer(layer) => layer.find(query),
            Self::Plain(plain) => plain.find(query),
        }
    }
}

/// A match: a page and a character range of its text.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Hit {
    pub page: usize,
    pub start: usize,
    pub end: usize,
}

#[derive(Debug, Default)]
pub(crate) struct Find {
    pub query: String,
    /// In page order, then text order.
    pub hits: Vec<Hit>,
    pub current: Option<usize>,
    /// Counts the runs: a page's text joins the count once per run.
    pub generation: u64,
}

impl Find {
    pub fn active(&self) -> bool {
        !self.query.is_empty()
    }

    /// Runs `query` over every page source: the first match becomes current.
    pub fn run<'a>(
        &mut self,
        query: &str,
        sources: impl Iterator<Item = (usize, SearchSource<'a>)>,
    ) {
        self.query = query.to_owned();
        self.hits.clear();
        self.current = None;
        self.generation += 1;
        if query.is_empty() {
            return;
        }
        for (page, source) in sources {
            let remaining = MAX_HITS.saturating_sub(self.hits.len());
            self.hits
                .extend(page_hits(query, page, source).take(remaining));
            if self.hits.len() == MAX_HITS {
                break;
            }
        }
        self.hits.sort();
        self.hits.truncate(MAX_HITS);
        self.current = (!self.hits.is_empty()).then_some(0);
    }

    pub fn add(&mut self, page: usize, source: Option<SearchSource<'_>>) -> bool {
        self.add_all(std::iter::once((page, source)))
    }

    /// Replaces the matches of every page given, in ascending page order, in one pass.
    pub fn add_all<'a>(
        &mut self,
        pages: impl Iterator<Item = (usize, Option<SearchSource<'a>>)>,
    ) -> bool {
        if !self.active() {
            return false;
        }
        let current = self.current.map(|c| self.hits[c]);
        let mut replaced = Vec::new();
        let mut found = Vec::new();
        for (page, source) in pages {
            replaced.push(page);
            if let Some(source) = source
                && found.len() < MAX_HITS
            {
                let remaining = MAX_HITS - found.len();
                found.extend(page_hits(&self.query, page, source).take(remaining));
            }
        }
        self.hits
            .retain(|h| replaced.binary_search(&h.page).is_err());
        self.hits.append(&mut found);
        self.hits.sort();
        self.hits.truncate(MAX_HITS);
        match current {
            Some(c) => {
                self.current = self.hits.iter().position(|h| *h == c).or_else(|| {
                    // The current page's text changed under it: the next match after it.
                    (!self.hits.is_empty()).then(|| {
                        self.hits
                            .partition_point(|h| *h < c)
                            .min(self.hits.len() - 1)
                    })
                });
                false
            }
            None if !self.hits.is_empty() => {
                self.current = Some(0);
                true
            }
            None => false,
        }
    }

    /// Steps to the next or previous match, wrapping. The new current match, if any.
    pub fn step(&mut self, forward: bool) -> Option<Hit> {
        let n = self.hits.len();
        if n == 0 {
            return None;
        }
        let c = match self.current {
            Some(c) if forward => (c + 1) % n,
            Some(c) => (c + n - 1) % n,
            None => 0,
        };
        self.current = Some(c);
        Some(self.hits[c])
    }

    pub fn current_hit(&self) -> Option<Hit> {
        self.current.map(|c| self.hits[c])
    }

    pub fn clear(&mut self) {
        let generation = self.generation;
        *self = Find::default();
        self.generation = generation;
    }

    /// The matches on `page`.
    pub fn on_page(&self, page: usize) -> &[Hit] {
        let a = self.hits.partition_point(|h| h.page < page);
        let b = self.hits.partition_point(|h| h.page <= page);
        &self.hits[a..b]
    }
}

fn page_hits<'a>(
    query: &'a str,
    page: usize,
    source: SearchSource<'a>,
) -> impl Iterator<Item = Hit> + 'a {
    source
        .find(query)
        .into_iter()
        .map(move |(start, end)| Hit { page, start, end })
}
