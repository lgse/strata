// SPDX-License-Identifier: MIT

use strata_preview::sandbox::executable_metadata::ExecutableMetadata;

use super::rows;

#[test]
fn fields_the_file_leaves_out_get_no_row() {
    let bare = ExecutableMetadata {
        pe32_plus: false,
        machine: 0x1234,
        subsystem: 0,
        dll: true,
        built: None,
        product_name: None,
        file_description: None,
        file_version: None,
        company_name: None,
    };
    let headings = |metadata: &ExecutableMetadata| -> Vec<_> {
        rows(metadata).into_iter().map(|(name, _)| name).collect()
    };
    assert_eq!(headings(&bare), ["FORMAT", "ARCHITECTURE", "DLL"]);
    let described = ExecutableMetadata {
        subsystem: 3,
        built: Some(1_700_000_000),
        file_version: Some("2.1".into()),
        ..bare
    };
    assert_eq!(
        headings(&described),
        [
            "FILE VERSION",
            "FORMAT",
            "ARCHITECTURE",
            "SUBSYSTEM",
            "DLL",
            "BUILT"
        ]
    );
}
