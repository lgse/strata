// SPDX-License-Identifier: MIT

use super::{SearchResponse, SearchResult};

#[test]
fn search_result_deserializes_optional_fields_as_none_and_false() {
    let minimal: SearchResult =
        serde_json::from_str(r#"{"path":"/home/alice/notes.md"}"#).expect("minimal result");
    assert_eq!(
        minimal,
        SearchResult {
            path: "/home/alice/notes.md".to_owned(),
            location: None,
            snippet: None,
            is_directory: false,
        }
    );

    let serialized = serde_json::to_string(&minimal).expect("serialize minimal result");
    assert!(!serialized.contains("location"));
    assert!(!serialized.contains("snippet"));
    assert!(serialized.contains(r#""is_directory":false"#));

    let full: SearchResult = serde_json::from_str(
        r#"{"path":"/home/alice/docs","location":"line 12","snippet":"needle","is_directory":true}"#,
    )
    .expect("full result");
    assert_eq!(full.location.as_deref(), Some("line 12"));
    assert_eq!(full.snippet.as_deref(), Some("needle"));
    assert!(full.is_directory);
}

#[test]
fn search_response_defaults_to_no_results() {
    let empty: SearchResponse = serde_json::from_str("{}").expect("empty response");
    assert!(empty.results.is_empty());
    let roundtrip = serde_json::to_string(&empty).expect("serialize empty response");
    assert_eq!(roundtrip, r#"{"results":[]}"#);
}
