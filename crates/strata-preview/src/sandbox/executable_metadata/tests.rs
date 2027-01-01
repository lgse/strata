// SPDX-License-Identifier: MIT

use super::ExecutableMetadata;

#[test]
fn untrusted_version_text_is_cleaned_before_display() {
    let json = serde_json::json!({
        "pe32_plus": true,
        "machine": 0x8664,
        "subsystem": 2,
        "dll": false,
        "built": null,
        "product_name": "Invoice\u{202e}fdp.exe\n\tviewer",
        "file_description": " \u{200e} ",
        "file_version": "v".repeat(5_000),
        "company_name": "Example",
    });
    let metadata = ExecutableMetadata::from_json(json.to_string().as_bytes()).expect("metadata");
    assert_eq!(
        metadata.product_name.as_deref(),
        Some("Invoicefdp.exeviewer")
    );
    assert_eq!(metadata.file_description, None);
    assert!(metadata.file_version.expect("version").chars().count() <= 200);
    assert_eq!(metadata.company_name.as_deref(), Some("Example"));
    assert!(ExecutableMetadata::from_json(b"{}").is_err());
}
