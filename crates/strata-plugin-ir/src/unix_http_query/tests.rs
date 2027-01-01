// SPDX-License-Identifier: MIT

use std::collections::BTreeMap;

use super::{
    MAX_UNIX_HTTP_QUERY_ENCODED_BYTES, MAX_UNIX_HTTP_QUERY_KEY_BYTES, MAX_UNIX_HTTP_QUERY_PAIRS,
    MAX_UNIX_HTTP_QUERY_VALUE_BYTES, encode_unix_http_query,
};

fn query(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
    pairs
        .iter()
        .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
        .collect()
}

#[test]
fn encodes_pairs_in_key_order_escaping_everything_but_unreserved() {
    let cases = [
        (query(&[]), ""),
        (query(&[("q", "hello world")]), "?q=hello%20world"),
        (
            query(&[("q", "a&b=c/d?e#f+g%h"), ("limit", "20")]),
            "?limit=20&q=a%26b%3Dc%2Fd%3Fe%23f%2Bg%25h",
        ),
        (query(&[("q", "café 日")]), "?q=caf%C3%A9%20%E6%97%A5"),
        (query(&[("q", "\u{202E}")]), "?q=%E2%80%AE"),
        (query(&[("sp ace", "-._~")]), "?sp%20ace=-._~"),
        (query(&[("empty", "")]), "?empty="),
    ];
    for (input, expected) in cases {
        assert_eq!(
            encode_unix_http_query(&input).as_deref(),
            Ok(expected),
            "{input:?}"
        );
    }
}

#[test]
fn rejects_queries_over_limits_or_with_control_chars() {
    let long_key = "k".repeat(MAX_UNIX_HTTP_QUERY_KEY_BYTES + 1);
    let long_value = "v".repeat(MAX_UNIX_HTTP_QUERY_VALUE_BYTES + 1);
    let max_value = "日".repeat(MAX_UNIX_HTTP_QUERY_VALUE_BYTES / 3);
    let too_many: BTreeMap<String, String> = (0..=MAX_UNIX_HTTP_QUERY_PAIRS)
        .map(|i| (format!("k{i}"), String::new()))
        .collect();
    // Every pair is within its own limits, but the encoded total is not.
    let too_long_encoded: BTreeMap<String, String> = (0..MAX_UNIX_HTTP_QUERY_PAIRS)
        .map(|i| (format!("k{i}"), max_value.clone()))
        .collect();
    let cases = [
        ("too many pairs", too_many),
        ("empty key", query(&[("", "v")])),
        ("long key", query(&[(&long_key, "v")])),
        ("long value", query(&[("q", &long_value)])),
        ("CRLF in value", query(&[("q", "a\r\nHost: evil")])),
        ("NUL in key", query(&[("q\0", "v")])),
        ("encoded total", too_long_encoded),
    ];
    for (label, input) in cases {
        assert!(
            encode_unix_http_query(&input).is_err(),
            "case '{label}' must be rejected"
        );
    }

    let at_limits: BTreeMap<String, String> = (0..MAX_UNIX_HTTP_QUERY_PAIRS)
        .map(|i| (format!("k{i:02}"), "v".repeat(200)))
        .collect();
    let encoded = encode_unix_http_query(&at_limits).expect("pairs at the limit are accepted");
    assert!(encoded.len() <= MAX_UNIX_HTTP_QUERY_ENCODED_BYTES);
}
