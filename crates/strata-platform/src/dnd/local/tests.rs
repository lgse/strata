// SPDX-License-Identifier: MIT

use super::*;

#[test]
fn local_drag_tokens_are_unique_formatted_and_hidden() {
    let (a, b) = (new_token(), new_token());
    assert_ne!(a, b);
    for t in [&a, &b] {
        assert!(is_token(t), "{t}");
        let (seq, nonce) = t
            .strip_prefix("application/x-local-drag;id=")
            .and_then(|s| s.split_once('.'))
            .expect("counter.nonce");
        assert!(
            seq.parse::<u64>().is_ok()
                && nonce.len() == 16
                && nonce.chars().all(|c| c.is_ascii_hexdigit())
        );
    }
    let mimes = vec![
        "text/uri-list".into(),
        a,
        "application/x-local-dragged-thing".into(),
    ];
    assert_eq!(token_in(&mimes), Some(mimes[1].as_str()));
    assert_eq!(
        visible(&mimes),
        ["text/uri-list", "application/x-local-dragged-thing"]
    );
}
