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

    #[cfg(feature = "previews")]
    {
        for ext in ["xls", "xlsx", "ods"] {
            let p = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!(
                "../../tests/fixtures/spreadsheets/any_sheets.{ext}"
            ));
            let t = read_workbook(&p).expect("wb");
            assert!(
                t.rows.len() == 5
                    && !t.truncated
                    && t.rows[0] == ["1", "2"]
                    && t.rows[1] == ["3", "4"]
            );
            assert!(
                t.rows[2] == ["5", "6"]
                    && t.rows[3] == ["", ""]
                    && t.rows[4][0].contains("4 sheets")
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
    }
    #[cfg(not(feature = "previews"))]
    {
        assert!(!is_workbook(
            "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
            OsStr::new("sheet.xlsx")
        ));
        assert!(read_workbook(Path::new("/missing/sheet.xlsx")).is_err());
    }

    let over = TableData {
        rows: vec![vec!["x".into(); TABLE_COLUMN_LIMIT + 1]],
        truncated: false,
    };
    assert!(TableData::from_json(&serde_json::to_vec(&over).expect("j")).is_err());
    assert!(TableData::from_json(b"not json").is_err());
}

#[cfg(feature = "previews")]
fn write_xlsx(path: &Path, rows: &str) {
    use std::io::Write as _;
    let types = r#"<?xml version="1.0"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/><Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/></Types>"#;
    let rels = r#"<?xml version="1.0"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/></Relationships>"#;
    let workbook_rels = r#"<?xml version="1.0"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/></Relationships>"#;
    let workbook = r#"<?xml version="1.0"?><workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets><sheet name="S" sheetId="1" r:id="rId1"/></sheets></workbook>"#;
    let sheet = format!(
        r#"<?xml version="1.0"?><worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData>{rows}</sheetData></worksheet>"#
    );
    let mut archive = zip::ZipWriter::new(std::fs::File::create(path).expect("zip"));
    for (name, data) in [
        ("[Content_Types].xml", types),
        ("_rels/.rels", rels),
        ("xl/_rels/workbook.xml.rels", workbook_rels),
        ("xl/workbook.xml", workbook),
        ("xl/worksheets/sheet1.xml", &sheet),
    ] {
        archive
            .start_file(name, zip::write::SimpleFileOptions::default())
            .expect("member");
        archive.write_all(data.as_bytes()).expect("write");
    }
    archive.finish().expect("finish");
}

#[cfg(feature = "previews")]
#[test]
fn sparse_xlsx_keeps_gaps_and_truncates_far_cells() {
    let dir = tempfile::tempdir().expect("dir");
    let path = dir.path().join("sparse.xlsx");

    write_xlsx(
        &path,
        r#"<row r="2"><c r="B2"><v>1</v></c></row><row r="4"><c r="D4"><v>2</v></c><c r="C4"><v>3</v></c></row>"#,
    );
    let table = read_workbook(&path).expect("gaps");
    assert!(!table.truncated);
    assert_eq!(table.rows, [["1", "", ""], ["", "", ""], ["", "3", "2"]]);

    write_xlsx(
        &path,
        r#"<row r="1"><c r="A1"><v>1</v></c></row><row r="100000"><c r="ALL100000"><v>2</v></c></row>"#,
    );
    let table = read_workbook(&path).expect("far cell");
    assert!(table.truncated);
    assert_eq!(table.rows[0][0], "1");
}

#[cfg(feature = "previews")]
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
