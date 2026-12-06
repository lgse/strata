// SPDX-License-Identifier: MIT

use std::path::Path;
use std::sync::OnceLock;

use syntect::parsing::{SyntaxDefinition, SyntaxReference, SyntaxSet, SyntaxSetBuilder};

const LUAU_SYNTAX: &str = include_str!("syntaxes/Luau.sublime-syntax");

/// Bundled `two-face` grammars alongside Strata's extra compile-time `.sublime-syntax` grammars.
///
/// Kept as separate `SyntaxSet`s so adding extra grammars never decompresses and re-compresses
/// `two-face`'s full syntax dump at runtime. Each lookup returns the owning `SyntaxSet` alongside
/// its `SyntaxReference` because `ParseState::parse_line` must use the set that owns the syntax.
pub(crate) struct Syntaxes {
    base: SyntaxSet,
    extra: Option<SyntaxSet>,
}

impl Syntaxes {
    pub(crate) fn len(&self) -> usize {
        self.base.syntaxes().len() + self.extra.as_ref().map_or(0, |s| s.syntaxes().len())
    }

    fn find<'a>(
        &'a self,
        mut lookup: impl FnMut(&'a SyntaxSet) -> Option<&'a SyntaxReference>,
    ) -> Option<(&'a SyntaxSet, &'a SyntaxReference)> {
        self.extra
            .iter()
            .chain(std::iter::once(&self.base))
            .find_map(|set| lookup(set).map(|syn| (set, syn)))
    }

    pub(crate) fn find_syntax_by_token<'a>(
        &'a self,
        token: &str,
    ) -> Option<(&'a SyntaxSet, &'a SyntaxReference)> {
        self.find(|set| set.find_syntax_by_token(token))
    }

    fn find_syntax_by_extension<'a>(
        &'a self,
        ext: &str,
    ) -> Option<(&'a SyntaxSet, &'a SyntaxReference)> {
        self.find(|set| set.find_syntax_by_extension(ext))
    }

    fn find_syntax_by_first_line<'a>(
        &'a self,
        line: &str,
    ) -> Option<(&'a SyntaxSet, &'a SyntaxReference)> {
        self.find(|set| set.find_syntax_by_first_line(line))
    }

    fn find_syntax_plain_text(&self) -> (&SyntaxSet, &SyntaxReference) {
        (&self.base, self.base.find_syntax_plain_text())
    }
}

fn load_extra() -> Option<SyntaxSet> {
    std::panic::catch_unwind(|| {
        let luau = SyntaxDefinition::load_from_str(LUAU_SYNTAX, true, None).ok()?;
        let mut builder = SyntaxSetBuilder::new();
        builder.add(luau);
        Some(builder.build())
    })
    .ok()
    .flatten()
}

fn build_syntaxes() -> Option<Syntaxes> {
    let base = std::panic::catch_unwind(two_face::syntax::extra_newlines).ok()?;
    Some(Syntaxes {
        base,
        extra: load_extra(),
    })
}

pub(crate) fn syntaxes() -> Option<&'static Syntaxes> {
    static SET: OnceLock<Option<Syntaxes>> = OnceLock::new();
    SET.get_or_init(build_syntaxes).as_ref()
}

/// How many lines at each end of a text Vim reads modelines from (its `modelines` default).
const MODELINE_LINES: usize = 5;

pub(crate) fn detect<'a>(
    set: &'a Syntaxes,
    explicit: Option<&str>,
    file_name: Option<&str>,
    text: &str,
) -> (&'a SyntaxSet, &'a SyntaxReference) {
    explicit
        .and_then(|t| by_token(set, t))
        .or_else(|| file_name.and_then(|n| by_file_name(set, n)))
        .or_else(|| set.find_syntax_by_first_line(first_line(text)))
        .or_else(|| by_modeline(set, text))
        .unwrap_or_else(|| set.find_syntax_plain_text())
}

pub(crate) fn by_token<'a>(
    set: &'a Syntaxes,
    token: &str,
) -> Option<(&'a SyntaxSet, &'a SyntaxReference)> {
    let token = token.trim();
    if token.is_empty() {
        return None;
    }
    set.find_syntax_by_token(token)
}

fn by_file_name<'a>(set: &'a Syntaxes, name: &str) -> Option<(&'a SyntaxSet, &'a SyntaxReference)> {
    let path = Path::new(name);
    let file = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
    let ext = path.extension().and_then(|x| x.to_str()).unwrap_or("");
    [file, ext]
        .into_iter()
        .filter(|s| !s.is_empty())
        .find_map(|s| set.find_syntax_by_extension(s))
}

fn first_line(text: &str) -> &str {
    text.split_inclusive('\n').next().unwrap_or("")
}

/// A Vim modeline in the first or last five lines, or an Emacs one in the first two.
fn by_modeline<'a>(set: &'a Syntaxes, text: &str) -> Option<(&'a SyntaxSet, &'a SyntaxReference)> {
    let lines: Vec<&str> = text.lines().collect();
    let head = &lines[..lines.len().min(MODELINE_LINES)];
    let tail = &lines[lines.len().saturating_sub(MODELINE_LINES)..];
    let vim = head.iter().chain(tail).find_map(|l| vim_filetype(l));
    let emacs = || lines.iter().take(2).find_map(|l| emacs_mode(l));
    let name = vim.or_else(emacs)?;
    by_token(set, name).or_else(|| by_token(set, name.strip_suffix("-mode")?))
}

pub(crate) fn vim_filetype(line: &str) -> Option<&str> {
    let mut rest = line;
    let options = loop {
        let at = ["vim:", "vi:", "ex:"]
            .iter()
            .filter_map(|m| rest.find(m).map(|i| (i, m.len())))
            .min()?;
        let (i, len) = at;
        let after_space = rest[..i]
            .chars()
            .next_back()
            .is_none_or(char::is_whitespace);
        if after_space {
            break &rest[i + len..];
        }
        rest = &rest[i + len..];
    };
    let options = options.trim_start();
    let options = options
        .strip_prefix("set ")
        .or_else(|| options.strip_prefix("se "))
        .unwrap_or(options);
    options
        .split(|c: char| c == ':' || c.is_whitespace())
        .find_map(|o| {
            o.strip_prefix("ft=")
                .or_else(|| o.strip_prefix("filetype="))
        })
        .map(|ft| ft.split('.').next().unwrap_or(ft))
        .filter(|ft| !ft.is_empty())
}

pub(crate) fn emacs_mode(line: &str) -> Option<&str> {
    let start = line.find("-*-")? + 3;
    let len = line[start..].find("-*-")?;
    let inner = line[start..start + len].trim();
    if !inner.contains(':') {
        return Some(inner).filter(|m| !m.is_empty());
    }
    inner.split(';').find_map(|kv| {
        let (k, v) = kv.split_once(':')?;
        k.trim()
            .eq_ignore_ascii_case("mode")
            .then(|| v.trim())
            .filter(|m| !m.is_empty())
    })
}
