// SPDX-License-Identifier: MIT

use super::*;

fn folders(names: &[&str]) -> Vec<Candidate> {
    names
        .iter()
        .map(|n| Candidate::new(format!("{n}/"), format!("/home/demo/{n}/")))
        .collect()
}

fn showing(text: &str, names: &[&str]) -> Completion {
    let mut c = Completion::default();
    let q = c.request(text);
    c.arrive(q.generation, folders(names), text).expect("fresh");
    c
}

#[test]
fn completion_generations_navigation_tab_prefix_and_queued_keys() {
    // Stale generation or changed text is dropped.
    let mut c = Completion::default();
    let first = c.request("/home/demo/n");
    let second = c.request("/home/demo/D");
    assert!(
        c.arrive(first.generation, folders(&["nas"]), "/home/demo/D")
            .is_none()
            && c.is_pending()
    );
    assert!(
        c.arrive(second.generation, folders(&["Desktop"]), "/home/demo/De")
            .is_none()
            && !c.is_open()
    );

    // Previous list stays open while next listing is pending, clearing highlight.
    let mut c = showing("/home/demo/D", &["Desktop", "Documents"]);
    c.press(Command::Down, true, "/home/demo/D");
    assert_eq!(c.highlighted(), Some(0));
    c.request("/home/demo/Do");
    assert!(c.is_open() && c.shown().len() == 2 && c.highlighted().is_none());

    // Arrow wrapping & 5-step paging.
    let t = "/home/demo/";
    let mut c = showing(t, &["a", "b", "c", "d", "e", "f", "g"]);
    for (cmd, want) in [
        (Command::Step(-1), 6),
        (Command::Down, 0),
        (Command::Step(5), 5),
        (Command::Step(5), 3),
    ] {
        c.press(cmd, false, t);
        assert_eq!(c.highlighted(), Some(want));
    }

    // Tab takes common prefix, closes list, reopens on Down, then cycles & inserts.
    let mut c = showing("/home/demo/D", &["Documents", "Downloads"]);
    let (out, _) = c.press(Command::Complete, true, "/home/demo/D");
    assert!(out.text.as_deref() == Some("/home/demo/Do") && !c.is_open());
    let (out, _) = c.press(Command::Down, true, "/home/demo/Do");
    let q = out.queries[0].clone();
    c.arrive(
        q.generation,
        folders(&["Documents", "Downloads"]),
        "/home/demo/Do",
    )
    .unwrap();
    let (out, _) = c.press(Command::Complete, false, "/home/demo/Do");
    assert!(out.text.is_none() && c.highlighted() == Some(0));
    let (out, _) = c.press(Command::Complete, false, "/home/demo/Do");
    assert_eq!(out.text.as_deref(), Some("/home/demo/Documents/"));

    let mut one = showing("/home/demo/Mu", &["Music"]);
    assert_eq!(
        one.press(Command::Complete, false, "/home/demo/Mu")
            .0
            .text
            .as_deref(),
        Some("/home/demo/Music/")
    );
    assert_eq!(
        longest_common_prefix(["/home/café/", "/home/cafè/"].into_iter()),
        Some("/home/caf")
    );
    assert_eq!(longest_common_prefix(["x", "y"].into_iter()), None);

    // Queued Down + Enter during listing run in order; Enter alone proceeds & cancels; Tab relists with trailing keys.
    let mut c = showing("/home/demo/", &["Desktop", "Documents", "Downloads"]);
    let q = c.request("/home/demo/D");
    assert_eq!(
        c.press(Command::Down, false, "/home/demo/D"),
        (Out::default(), false)
    );
    assert_eq!(
        c.press(Command::Activate, false, "/home/demo/D"),
        (Out::default(), false)
    );
    let out = c
        .arrive(
            q.generation,
            folders(&["Desktop", "Documents"]),
            "/home/demo/D",
        )
        .unwrap();
    assert_eq!(out.submit.as_deref(), Some("/home/demo/Desktop/"));

    let mut c = showing("/home/demo/", &["Desktop"]);
    c.request("/home/demo/D");
    let (out, proceeds) = c.press(Command::Activate, false, "/home/demo/D");
    assert!(proceeds && out.cancelled);

    let mut c = showing("/home/demo/", &["Desktop", "Documents"]);
    let q = c.request("/home/demo/Mu");
    for cmd in [Command::Complete, Command::Down, Command::Activate] {
        assert!(!c.press(cmd, false, "/home/demo/Mu").1);
    }
    let out = c
        .arrive(q.generation, folders(&["Music"]), "/home/demo/Mu")
        .unwrap();
    assert!(out.text.as_deref() == Some("/home/demo/Music/") && out.submit.is_none());
    let next = out.queries.last().unwrap().clone();
    let out = c
        .arrive(
            next.generation,
            folders(&["Music/Live"]),
            "/home/demo/Music/",
        )
        .unwrap();
    assert_eq!(out.submit.as_deref(), Some("/home/demo/Music/"));
}
