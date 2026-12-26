// SPDX-License-Identifier: MIT

use rune_highlights::Lang;

/// How many lines at each end of a text Vim reads modelines from (its `modelines` default).
const MODELINE_LINES: usize = 5;

/// Base names whose language no extension gives.
const EXTRA_NAMES: &[(&str, &str)] = &[
    (".gitconfig", "ini"),
    ("gitconfig", "ini"),
    (".gitmodules", "ini"),
    (".bashrc", "shellscript"),
    (".bash_profile", "shellscript"),
    (".bash_login", "shellscript"),
    (".bash_logout", "shellscript"),
    (".bash_aliases", "shellscript"),
    (".zshrc", "shellscript"),
    (".zshenv", "shellscript"),
    (".zprofile", "shellscript"),
    (".zlogin", "shellscript"),
    (".zlogout", "shellscript"),
    (".profile", "shellscript"),
    ("pkgbuild", "shellscript"),
    (".vimrc", "viml"),
    ("vimrc", "viml"),
    ("cargo.lock", "toml"),
    ("poetry.lock", "toml"),
    ("uv.lock", "toml"),
    ("pipfile", "toml"),
    ("justfile", "just"),
    (".justfile", "just"),
];

/// Extensions Rune's path table lacks that name a language it lexes.
const EXTRA_EXTENSIONS: &[(&str, &str)] = &[
    ("markdn", "markdown"),
    ("mdown", "markdown"),
    ("mdwn", "markdown"),
    ("mkd", "markdown"),
    ("mkdn", "markdown"),
    ("xhtml", "html"),
];

/// The language `token` names (a fence's tag, an alias, a modeline's `ft=`).
pub(crate) fn by_token(token: &str) -> Option<&'static str> {
    let t = token.trim();
    if t.is_empty() {
        return None;
    }
    Lang::from_name(t).map(Lang::name).filter(|n| *n != "plain")
}

/// The language for a text: an explicit hint, its name, its first line, a modeline, then its
/// path. `None` is plain text.
pub(crate) fn detect(
    explicit: Option<&str>,
    file_name: Option<&str>,
    text: &str,
) -> Option<&'static str> {
    explicit
        .and_then(by_token)
        .or_else(|| file_name.and_then(by_file_name))
        .or_else(|| by_first_line(first_line(text)))
        .or_else(|| by_modeline(text))
        .or_else(|| {
            file_name
                .and_then(rune_kit::syntax::lang_for_path)
                .filter(|n| *n == "auto")
        })
}

fn by_file_name(name: &str) -> Option<&'static str> {
    let base = name.rsplit('/').next().unwrap_or(name);
    let lower = base.to_lowercase();
    if let Some(&(_, lang)) = EXTRA_NAMES.iter().find(|(n, _)| *n == lower) {
        return Some(lang);
    }
    let extension = lower.rsplit_once('.').map_or("", |(_, ext)| ext);
    if let Some(&(_, lang)) = EXTRA_EXTENSIONS.iter().find(|(e, _)| *e == extension) {
        return Some(lang);
    }
    rune_kit::syntax::lang_for_path(name)
        .filter(|n| *n != "auto")
        .or_else(|| by_token(base.rsplit_once('.').map_or("", |(_, ext)| ext)))
}

fn first_line(text: &str) -> &str {
    text.split_inclusive('\n').next().unwrap_or("")
}

/// The language a first line announces: an XML declaration or a `#!` interpreter.
fn by_first_line(line: &str) -> Option<&'static str> {
    let line = line.trim_start_matches('\u{feff}');
    if line.starts_with("<?xml") {
        return Some("xml");
    }
    let mut words = line.strip_prefix("#!")?.split_whitespace();
    let mut name = base_name(words.next()?);
    if name == "env" {
        name = base_name(words.find(|w| !w.starts_with('-'))?);
    }
    match name.trim_end_matches(|c: char| c.is_ascii_digit() || c == '.') {
        "node" | "nodejs" | "deno" | "bun" => Some("javascript"),
        other => by_token(other),
    }
}

fn base_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

/// A Vim modeline in the first or last five lines, or an Emacs one in the first two.
fn by_modeline(text: &str) -> Option<&'static str> {
    let lines: Vec<&str> = text.lines().collect();
    let head = &lines[..lines.len().min(MODELINE_LINES)];
    let tail = &lines[lines.len().saturating_sub(MODELINE_LINES)..];
    let vim = head.iter().chain(tail).find_map(|l| vim_filetype(l));
    let emacs = || lines.iter().take(2).find_map(|l| emacs_mode(l));
    let name = vim.or_else(emacs)?;
    by_token(name).or_else(|| by_token(name.strip_suffix("-mode")?))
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
