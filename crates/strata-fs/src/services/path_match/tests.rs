// SPDX-License-Identifier: MIT

use std::path::{Path, PathBuf};

use super::{Frecency, PathMatcher, PathQuery, TextScore, rank};
use crate::services::search::fold_for_search;

fn score(query: &str, path: &str) -> Option<TextScore> {
    let folded = fold_for_search(path);
    let name_start = folded.rfind('/').map_or(0, |s| s + 1);
    PathMatcher::new(&PathQuery::parse(query)).score(&folded, name_start)
}

fn ranked<'a>(query: &str, paths: &[&'a str]) -> Vec<&'a str> {
    let mut scored: Vec<_> = paths
        .iter()
        .filter_map(|p| score(query, p).map(|s| (rank(s, 0), *p)))
        .collect();
    scored.sort_by_key(|(r, _)| std::cmp::Reverse(*r));
    scored.into_iter().map(|(_, p)| p).collect()
}

fn highlighted<'a>(query: &str, path: &'a str) -> Vec<&'a str> {
    let name_start = path.rfind('/').map_or(0, |s| s + 1);
    PathMatcher::new(&PathQuery::parse(query))
        .highlight(path, name_start)
        .into_iter()
        .map(|r| &path[r])
        .collect()
}

#[test]
fn path_matching_ranks_terms_operators_and_unicode_highlights() {
    let paths = [
        "git/trading/README.md",
        "git/notes/README.md",
        "archive/trading/README.md",
        "git/trading/src/main.rs",
    ];
    assert_eq!(
        ranked("readme trading git", &paths),
        ["git/trading/README.md"]
    );
    assert_eq!(
        ranked("GIT Trad READ", &paths),
        ["git/trading/README.md", "git/notes/README.md"]
    );
    let docs = [
        "readme-drafts/notes.txt",
        "docs/a/b/c/rdme.txt",
        "docs/README.md",
    ];
    assert_eq!(
        ranked("readme", &docs),
        ["docs/README.md", "readme-drafts/notes.txt"]
    );
    assert_eq!(
        ranked("docs rdme", &docs),
        ["docs/a/b/c/rdme.txt", "docs/README.md"]
    );
    assert!(
        score("report", "r/e/p/o/r/t.txt").expect("ok")
            < score("report", "a/report.txt").expect("ok")
    );

    for (q, path, matched) in [
        ("^src", "src/lib.rs", true),
        ("^src", "app/src/lib.rs", false),
        (".rs$", "src/lib.rs", true),
        (".rs$", "src/lib.rs.bak", false),
        ("'lib", "src/lib.rs", true),
        ("'lib", "src/l_i_b.rs", false),
        ("lib !test", "src/lib.rs", true),
        ("lib !test", "tests/lib.rs", false),
        ("!test", "src/lib.rs", true),
        ("! ^ $", "src/lib.rs", false),
    ] {
        assert_eq!(score(q, path).is_some(), matched, "{q} on {path}");
    }

    assert_eq!(
        highlighted("git trading readme", "git/trading/README.md"),
        ["git", "trading", "README"]
    );
    assert_eq!(highlighted("read", "readers/notes/README.md"), ["READ"]);
    assert_eq!(highlighted("lib !test", "src/lib.rs"), ["lib"]);
    assert!(highlighted("zzz", "src/lib.rs").is_empty());
    assert_eq!(highlighted("über ä", "Über/Ärger.txt"), ["Über", "Ä"]);
    assert_eq!(highlighted("ilk", "Belgeler/İlk taslak.txt"), ["İlk"]);
    assert_eq!(highlighted("i̇stanbul", "İstanbul.txt"), ["İstanbul"]);
    assert_eq!(
        highlighted("istanbul", "I\u{307}stanbul.txt"),
        ["I\u{307}stanbul"]
    );

    let mut m = PathMatcher::new(&PathQuery::parse("trading read"));
    assert_eq!(
        m.name_highlight(
            Path::new("/home/me/git"),
            Path::new("/home/me/git/trading/README.md")
        ),
        vec![0..4]
    );
    assert!(
        m.name_highlight(
            Path::new("/home/me/git"),
            Path::new("/home/me/git/trading/notes")
        )
        .is_empty()
    );
}

#[test]
fn frecency_bias_decays_by_distance_scopes_to_root_and_preserves_name_tier() {
    let frec = |root: &str, es: &[(&str, f64)]| {
        Frecency::within(
            Path::new(root),
            es.iter().map(|(p, f)| (PathBuf::from(p), *f)),
        )
    };
    let h = frec("/home/me", &[("/home/me/git/trading", 40.0)]);
    let folder = h.bias(Path::new("/home/me/git/trading"), true);
    assert!(folder > 0 && folder == h.bias(Path::new("/home/me/git/trading/README.md"), false));
    assert_eq!(h.bias(Path::new("/home/me/git/notes"), true), 0);

    let dec = frec(
        "/home/me",
        &[("/home/me/git", 40.0), ("/home/me/git/a/b", 1.0)],
    );
    let (d0, d1, d2) = (
        dec.bias(Path::new("/home/me/git/f"), false),
        dec.bias(Path::new("/home/me/git/a/f"), false),
        dec.bias(Path::new("/home/me/git/a/c/f"), false),
    );
    assert!(d0 > d1 && d1 > d2 && d2 > 0 && dec.bias(Path::new("/home/me/git/a/b/f"), false) < d1);

    let scoped = frec(
        "/home/me/git",
        &[
            ("/home/me", 1_000.0),
            ("/home/me/git", 1_000.0),
            ("/srv/git/x", 1_000.0),
        ],
    );
    assert_eq!(
        (
            scoped.bias(Path::new("/home/me/git/x/f"), false),
            scoped.bias(Path::new("/home/me/git/x"), true)
        ),
        (0, 0)
    );

    let tiered = frec(
        "/home/me",
        &[
            ("/home/me/old/trading", 0.25),
            ("/home/me/git/trading", 10_000.0),
        ],
    );
    let rank_of = |p: &str| {
        rank(
            score("trading readme", p).expect("ok"),
            tiered.bias(&Path::new("/home/me").join(p), false),
        )
    };
    assert!(rank_of("git/trading/README.md") > rank_of("old/trading/README.md"));
    assert!(rank_of("old/trading/README.md") > rank_of("git/trading/readme-notes/plan.txt"));
}
