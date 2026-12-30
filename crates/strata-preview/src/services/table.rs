// SPDX-License-Identifier: MIT

mod excel;

use std::{ffi::OsStr, path::Path};

use calamine::Reader;
use serde::{Deserialize, Serialize};

use crate::sandbox::Cancellation;

use super::document::{Document, DocumentBlock, DocumentTableCell, ParsedDocument};

pub const WORKBOOK_BYTE_LIMIT: u64 = 20 * 1024 * 1024;
const TABLE_TEXT_LIMIT: usize = 4 * 1024 * 1024;
const TABLE_VALUE_LIMIT: usize = 100_000;
pub const TABLE_COLUMN_LIMIT: usize = 256;

#[derive(Debug, Serialize, Deserialize)]
pub struct TableData {
    pub rows: Vec<Vec<String>>,
    pub truncated: bool,
}

pub fn is_workbook(content_type: &str, name: &OsStr) -> bool {
    if Path::new(name)
        .extension()
        .and_then(OsStr::to_str)
        .is_some_and(|ext| matches!(ext.to_ascii_lowercase().as_str(), "csv" | "tsv"))
    {
        return false;
    }
    matches!(
        content_type,
        "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet"
            | "application/vnd.ms-excel"
            | "application/vnd.oasis.opendocument.spreadsheet"
    ) || Path::new(name)
        .extension()
        .and_then(OsStr::to_str)
        .is_some_and(|ext| matches!(ext.to_ascii_lowercase().as_str(), "xlsx" | "xls" | "ods"))
}

impl TableData {
    pub fn into_document(self) -> ParsedDocument {
        let warnings = if self.truncated {
            vec!["Table preview reached its text, column, or value budget; open the file to see all data.".into()]
        } else {
            Vec::new()
        };
        ParsedDocument {
            document: Document {
                blocks: self
                    .rows
                    .into_iter()
                    .enumerate()
                    .map(|(index, row)| DocumentBlock::TableRow {
                        cells: row
                            .into_iter()
                            .map(|text| DocumentTableCell {
                                header: index == 0,
                                markup: glib::markup_escape_text(&text.replace('\0', "�")).into(),
                            })
                            .collect(),
                    })
                    .collect(),
            },
            warnings,
        }
    }

    pub fn from_json(bytes: &[u8]) -> Result<Self, String> {
        let data: Self = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
        let mut values = 0usize;
        let mut text = 0usize;
        for row in &data.rows {
            if row.len() > TABLE_COLUMN_LIMIT {
                return Err("Table column budget exceeded".into());
            }
            values = values.saturating_add(row.len().max(1));
            for cell in row {
                text = text.saturating_add(cell.len());
            }
        }
        if values > TABLE_VALUE_LIMIT || text > TABLE_TEXT_LIMIT {
            return Err("Table preview budget exceeded".into());
        }
        Ok(data)
    }
}

pub fn parse_delimited(
    source: &str,
    delimiter: u8,
    cancellation: &Cancellation,
) -> Result<ParsedDocument, String> {
    let mut reader = csv::ReaderBuilder::new()
        .delimiter(delimiter)
        .has_headers(false)
        .flexible(true)
        .from_reader(source.as_bytes());
    let mut table = TableData {
        rows: Vec::new(),
        truncated: false,
    };
    let mut values = 0;
    let mut text = 0;
    for record in reader.records() {
        if cancellation.is_cancelled() {
            return Err("Preview cancelled".into());
        }
        let record = record.map_err(|e| format!("Unable to parse table: {e}"))?;
        if !push_row(
            &mut table,
            record.iter().map(str::to_owned),
            &mut values,
            &mut text,
        ) {
            break;
        }
    }
    if table.rows.is_empty() {
        return Err("The table has no rows".into());
    }
    Ok(table.into_document())
}

fn push_row(
    table: &mut TableData,
    row: impl Iterator<Item = String>,
    values: &mut usize,
    text: &mut usize,
) -> bool {
    let mut cells = Vec::new();
    for cell in row {
        if cells.len() >= TABLE_COLUMN_LIMIT
            || *values >= TABLE_VALUE_LIMIT
            || text.saturating_add(cell.len()) > TABLE_TEXT_LIMIT
        {
            table.truncated = true;
            break;
        }
        *values += 1;
        *text += cell.len();
        cells.push(cell);
    }
    if cells.is_empty() {
        *values += 1;
    }
    if *values > TABLE_VALUE_LIMIT {
        table.truncated = true;
        return false;
    }
    table.rows.push(cells);
    !table.truncated
}

// Called only by the resource-limited sandbox helper: obtaining a calamine range
// may decompress and allocate the entire worksheet before output budgets apply.
pub fn read_workbook(path: &Path) -> Result<TableData, String> {
    if std::fs::metadata(path).map_err(|e| e.to_string())?.len() > WORKBOOK_BYTE_LIMIT {
        return Err("Workbook is too large to preview safely".into());
    }
    let mut workbook = calamine::open_workbook_auto(path).map_err(|e| e.to_string())?;
    let sheet = workbook
        .sheets_metadata()
        .first()
        .ok_or("Workbook has no worksheets")?
        .name
        .clone();
    if let calamine::Sheets::Xlsx(book) = &mut workbook {
        return read_xlsx_streamed(book, &sheet, path);
    }
    let range = workbook
        .worksheet_range(&sheet)
        .map_err(|e| e.to_string())?;
    let (top, left) = range.start().unwrap_or_default();
    let mut display = excel::cell_display(&mut workbook, &sheet, path);
    let mut table = TableData {
        rows: Vec::new(),
        truncated: false,
    };
    let mut values = 0;
    let mut text = 0;
    for (y, row) in (top..).zip(range.rows()) {
        let cells = (left..).zip(row).map(|(x, cell)| display((y, x), cell));
        if !push_row(&mut table, cells, &mut values, &mut text) {
            break;
        }
    }
    Ok(table)
}

fn read_xlsx_streamed(
    book: &mut calamine::Xlsx<std::io::BufReader<std::fs::File>>,
    sheet: &str,
    _path: &Path,
) -> Result<TableData, String> {
    let display = excel::CellDisplay::load_xlsx(book, sheet);
    let mut reader = match book.worksheet_cells_reader(sheet) {
        Ok(reader) => reader,
        Err(calamine::XlsxError::NotAWorksheet(_)) => {
            return Ok(TableData {
                rows: Vec::new(),
                truncated: false,
            });
        }
        Err(error) => return Err(error.to_string()),
    };
    let mut cells: Vec<((u32, u32), String)> = Vec::new();
    let mut text_bytes = 0usize;
    let mut over_budget = false;
    while let Some(cell) = reader.next_cell().map_err(|e| e.to_string())? {
        if matches!(cell.get_value(), calamine::DataRef::Empty) {
            continue;
        }
        let pos = cell.get_position();
        let data: calamine::Data = cell.get_value().clone().into();
        let value = display.format(pos, &data);
        text_bytes = text_bytes.saturating_add(value.len());
        cells.push((pos, value));
        if cells.len() > TABLE_VALUE_LIMIT || text_bytes > TABLE_TEXT_LIMIT {
            over_budget = true;
            break;
        }
    }
    let mut table = TableData {
        rows: Vec::new(),
        truncated: false,
    };
    if cells.is_empty() {
        return Ok(table);
    }
    cells.sort_by_key(|(pos, _)| *pos);
    let top = cells.first().map(|(pos, _)| pos.0).unwrap_or_default();
    let bottom = cells.last().map(|(pos, _)| pos.0).unwrap_or_default();
    let left = cells.iter().map(|(pos, _)| pos.1).min().unwrap_or_default();
    let right = cells.iter().map(|(pos, _)| pos.1).max().unwrap_or_default();
    let mut values = 0usize;
    let mut text = 0usize;
    let mut index = 0usize;
    for row in top..=bottom {
        let start = index;
        while index < cells.len() && cells[index].0.0 == row {
            index += 1;
        }
        let mut row_cells: Vec<(u32, String)> = cells[start..index]
            .iter_mut()
            .map(|((_, col), value)| (*col, std::mem::take(value)))
            .collect();
        row_cells.sort_by_key(|(col, _)| *col);
        let mut deduped: Vec<(u32, String)> = Vec::with_capacity(row_cells.len());
        for cell in row_cells {
            match deduped.last_mut() {
                Some((last_col, last_value)) if *last_col == cell.0 => {
                    *last_value = cell.1;
                }
                _ => deduped.push(cell),
            }
        }
        let mut iter = deduped.into_iter();
        let mut next = iter.next();
        let mut next_col = left;
        let row_values = std::iter::from_fn(move || {
            while let Some((col, _)) = &next {
                if *col >= next_col {
                    break;
                }
                next = iter.next();
            }
            if next_col > right {
                return None;
            }
            match next.take() {
                Some((col, value)) if col == next_col => {
                    next_col = next_col.saturating_add(1);
                    next = iter.next();
                    Some(value)
                }
                Some(cell) => {
                    next = Some(cell);
                    next_col = next_col.saturating_add(1);
                    Some(String::new())
                }
                None => {
                    next_col = next_col.saturating_add(1);
                    Some(String::new())
                }
            }
        });
        if !push_row(&mut table, row_values, &mut values, &mut text) {
            break;
        }
    }
    table.truncated |= over_budget;
    Ok(table)
}

#[cfg(test)]
mod tests;
