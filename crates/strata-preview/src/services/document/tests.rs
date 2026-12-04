// SPDX-License-Identifier: MIT

mod layout_and_limits;
mod parsing;

use super::{
    DocumentBlock, DocumentKind, DocumentLayout, DocumentListChildKind, DocumentTableCell,
    DocumentUnit, ParsedDocument, parse_document,
};
use crate::sandbox::Cancellation;

fn parse(k: DocumentKind, s: &str) -> ParsedDocument {
    parse_document(k, s, &Cancellation::default()).unwrap_or_else(|e| panic!("{s:?}: {e}"))
}
fn blocks(k: DocumentKind, s: &str) -> Vec<DocumentBlock> {
    parse(k, s).document.blocks
}
fn parse_err(k: DocumentKind, s: &str) -> String {
    parse_document(k, s, &Cancellation::default()).expect_err(s)
}
fn para(m: &str) -> DocumentBlock {
    DocumentBlock::Paragraph(m.into())
}
fn head(level: u8, m: &str) -> DocumentBlock {
    DocumentBlock::Heading {
        level,
        markup: m.into(),
    }
}
fn bullet(depth: usize, m: &str) -> DocumentBlock {
    DocumentBlock::ListItem {
        marker: "•".into(),
        depth,
        markup: m.into(),
    }
}
fn child(kind: DocumentListChildKind, m: &str) -> DocumentBlock {
    DocumentBlock::ListChild {
        depth: 0,
        kind,
        markup: m.into(),
    }
}
fn cell(header: bool, m: &str) -> DocumentTableCell {
    DocumentTableCell {
        header,
        markup: m.into(),
    }
}
fn row(cells: Vec<DocumentTableCell>) -> DocumentBlock {
    DocumentBlock::TableRow { cells }
}
fn copied(l: &DocumentLayout) -> String {
    l.units.iter().map(|u| u.copy_text.as_str()).collect()
}
fn fits(u: &[DocumentUnit]) -> bool {
    u.iter()
        .all(|x| x.text.len() <= super::DOCUMENT_UNIT_LINE_TARGET)
}
