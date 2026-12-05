// SPDX-License-Identifier: MIT

use super::*;

#[test]
fn delimited_tables_and_workbooks_parse_scale_and_enforce_budgets() {
    let cancel = Cancellation::default();
    let q = parse_delimited(
        "name,value\n\"a,b\",\"line 1\nline 2\"\n<script>,2,extra\n",
        b',',
        &cancel,
    )
    .expect("csv");
    let lay = crate::services::layout_document(q.document, &cancel).expect("lay");
    assert_eq!(
        lay.units[0].copy_text,
        "name\tvalue\na,b\tline 1\nline 2\n<script>\t2\textra\n"
    );
    assert_eq!(
        parse_delimited("a\tb\n1\t2\n", b'\t', &cancel)
            .expect("tsv")
            .document
            .blocks
            .len(),
        2
    );

    let big =
        parse_delimited(&format!("a,b,c\n{}", "1,2,3\n".repeat(1000)), b',', &cancel).expect("big");
    assert!(big.document.blocks.len() == 1001 && big.warnings.is_empty());
    assert!(
        !parse_delimited(&vec!["c"; TABLE_COLUMN_LIMIT + 1].join(","), b',', &cancel)
            .expect("w")
            .warnings
            .is_empty()
    );

    let tok = Cancellation::default();
    tok.cancel();
    assert!(parse_delimited("a,b\n1,2", b',', &tok).is_err());

    for ext in ["xls", "xlsx", "ods"] {
        let p = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!(
            "../../tests/fixtures/spreadsheets/any_sheets.{ext}"
        ));
        let t = read_workbook(&p).expect("wb");
        assert!(
            t.rows.len() == 5 && !t.truncated && t.rows[0] == ["1", "2"] && t.rows[1] == ["3", "4"]
        );
        assert!(
            t.rows[2] == ["5", "6"] && t.rows[3] == ["", ""] && t.rows[4][0].contains("4 sheets")
        );
    }

    let dir = tempfile::tempdir().expect("dir");
    let bad = dir.path().join("book.xlsx");
    std::fs::write(&bad, "not a workbook").expect("w");
    assert!(read_workbook(&bad).is_err());
    std::fs::File::create(&bad)
        .expect("s")
        .set_len(WORKBOOK_BYTE_LIMIT + 1)
        .expect("l");
    assert!(read_workbook(&bad).expect_err("big").contains("too large"));

    let over = TableData {
        rows: vec![vec!["x".into(); TABLE_COLUMN_LIMIT + 1]],
        truncated: false,
    };
    assert!(TableData::from_json(&serde_json::to_vec(&over).expect("j")).is_err());
    assert!(TableData::from_json(b"not json").is_err());
}

#[test]
fn excel_dates_follow_the_cell_format_and_workbook_epoch() {
    for extension in ["xls", "xlsx"] {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!(
            "../../tests/fixtures/spreadsheets/date-formats.{extension}"
        ));
        let table = read_workbook(&path).expect("dated workbook");
        assert_eq!(
            table.rows[1],
            [
                "29/02/2024",
                "February 29, 2024",
                "2024-02-29 at 13:30",
                "1:30 PM",
                "36:00",
                "日: 29",
                "45351.5625",
            ],
            "{extension}"
        );
        assert_eq!(
            &table.rows[2][..4],
            ["29-Feb-24", "01/03/2024", "", "02/03/2024"],
            "built-in, adjacent and isolated dates in {extension}"
        );
    }
}
