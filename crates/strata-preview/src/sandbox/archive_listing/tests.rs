// SPDX-License-Identifier: MIT

use crate::services::ArchiveFileEntry;

use super::{
    ARCHIVE_TOO_LARGE_MESSAGE, ArchiveListing, ArchiveListingStatus, INVALID_ARCHIVE,
    MAX_ARCHIVE_ENTRIES, WireStatus, archive_payload_valid, decode_archive_listing,
    decode_archive_payload, encode_archive_result,
};

fn entry(name: String) -> ArchiveFileEntry {
    ArchiveFileEntry {
        name,
        directory: false,
        size: 1,
    }
}

#[test]
fn archive_wire_contract_round_trips_and_rejects_malformed_or_oversized_payloads() {
    let entries = vec![entry("folder/item.txt".into())];
    for status in [
        ArchiveListingStatus::Open,
        ArchiveListingStatus::NeedsPassword,
        ArchiveListingStatus::WrongPassword,
        ArchiveListingStatus::Unsupported,
    ] {
        let b = encode_archive_result(&Ok(ArchiveListing {
            status,
            entries: entries.clone(),
        }));
        let d = decode_archive_listing(&b).expect("rt");
        assert!(d.status == status && d.entries == entries);
    }

    let big = encode_archive_result(&Err(ARCHIVE_TOO_LARGE_MESSAGE.to_owned()));
    let inv = encode_archive_result(&Err(INVALID_ARCHIVE.to_owned()));
    for p in [&big, &inv] {
        assert!(
            archive_payload_valid(p) && decode_archive_payload(p).expect("v").entries.is_empty()
        );
    }
    let tl = decode_archive_payload(&big).expect("tl");
    assert!(tl.status == WireStatus::TooLarge && tl.message.is_none());
    assert_eq!(
        decode_archive_listing(&big).err().as_deref(),
        Some(ARCHIVE_TOO_LARGE_MESSAGE)
    );
    assert!(!archive_payload_valid(b"not json"));
    assert!(!archive_payload_valid(
        br#"{"status":"bogus","entries":[]}"#
    ));

    for bad in [
        b"not json".as_slice(),
        br#"{"status":"open"}"#,
        br#"{"status":"nope","entries":[]}"#,
        br#"{"status":"error","entries":[],"message":""}"#,
        br#"{"status":"open","entries":[{"name":1,"directory":false,"size":1}]}"#,
        br#"{"status":"open","entries":[{"name":"a","directory":false,"size":-1}]}"#,
    ] {
        assert!(decode_archive_listing(bad).is_err());
    }

    let over = serde_json::json!({
        "status": "open",
        "entries": vec![serde_json::json!({"name": "f.txt", "directory": false, "size": 1}); MAX_ARCHIVE_ENTRIES + 1],
        "message": null,
    });
    assert!(decode_archive_listing(over.to_string().as_bytes()).is_err());

    let pfx = "a/".repeat(400);
    let cum = (0..MAX_ARCHIVE_ENTRIES)
        .map(|i| entry(format!("{pfx}f{i:05}.txt")))
        .collect();
    for es in [
        vec![entry("a/".repeat(10_000) + "f.txt")],
        vec![entry("ab/".repeat(5000) + "o.txt")],
        vec![entry("x".repeat(20_000) + "b.txt")],
        cum,
    ] {
        let p = encode_archive_result(&Ok(ArchiveListing {
            status: ArchiveListingStatus::Open,
            entries: es,
        }));
        assert!(archive_payload_valid(&p));
        assert_eq!(
            decode_archive_listing(&p).err().as_deref(),
            Some(ARCHIVE_TOO_LARGE_MESSAGE)
        );
    }
}
