// SPDX-License-Identifier: MIT

#[cfg(feature = "previews")]
mod excel;

use std::{ffi::OsStr, path::Path};
#[cfg(feature = "previews")]
use std::{fs::File, io::BufReader};

#[cfg(feature = "previews")]
use calamine::{Data, Reader, Sheets, Xlsx, XlsxError};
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
    #[cfg(not(feature = "previews"))]
    {
        let _ = (content_type, name);
        false
    }
    #[cfg(feature = "previews")]
    {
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

#[cfg(not(feature = "previews"))]
pub fn read_workbook(_path: &Path) -> Result<TableData, String> {
    Err("Rich previews are disabled in this build.".into())
}

// Called only by the resource-limited sandbox helper: outside XLSX, obtaining a calamine
// range may decompress and allocate the entire worksheet before output budgets apply.
#[cfg(feature = "previews")]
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
    if let Sheets::Xlsx(book) = &mut workbook {
        let cells = SparseCells::read(book, &sheet)?;
        return Ok(cells.into_table(excel::cell_display(&mut workbook, &sheet, path)));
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

#[cfg(feature = "previews")]
type Position = (u32, u32);

/// A worksheet's filled cells in row order, read only until they exceed the preview budgets.
#[cfg(feature = "previews")]
struct SparseCells {
    cells: Vec<(Position, Data)>,
    truncated: bool,
}

#[cfg(feature = "previews")]
impl SparseCells {
    fn read(book: &mut Xlsx<BufReader<File>>, sheet: &str) -> Result<Self, String> {
        let mut sparse = Self {
            cells: Vec::new(),
            truncated: false,
        };
        let mut reader = match book.worksheet_cells_reader(sheet) {
            Ok(reader) => reader,
            Err(XlsxError::NotAWorksheet(_)) => return Ok(sparse),
            Err(error) => return Err(error.to_string()),
        };
        let mut text = 0usize;
        while let Some(cell) = reader.next_cell().map_err(|e| e.to_string())? {
            let value = Data::from(cell.get_value().clone());
            match &value {
                Data::Empty => continue,
                Data::String(value) => text = text.saturating_add(value.len()),
                _ => {}
            }
            sparse.cells.push((cell.get_position(), value));
            if sparse.cells.len() > TABLE_VALUE_LIMIT || text > TABLE_TEXT_LIMIT {
                sparse.truncated = true;
                break;
            }
        }
        // Stable, so a repeated position keeps its last value last.
        sparse.cells.sort_by_key(|(position, _)| *position);
        Ok(sparse)
    }

    fn into_table(self, mut display: impl FnMut(Position, &Data) -> String) -> TableData {
        let mut table = TableData {
            rows: Vec::new(),
            truncated: false,
        };
        let columns = self.cells.iter().map(|((_, column), _)| *column);
        let (Some(left), Some(right)) = (columns.clone().min(), columns.max()) else {
            return table;
        };
        let (top, bottom) = (self.cells[0].0.0, self.cells[self.cells.len() - 1].0.0);
        let mut cells = self.cells.into_iter().peekable();
        let (mut values, mut text) = (0, 0);
        for y in top..=bottom {
            let row = (left..=right).map(|x| {
                let mut shown = String::new();
                while let Some((position, value)) = cells.next_if(|(at, _)| *at == (y, x)) {
                    shown = display(position, &value);
                }
                shown
            });
            if !push_row(&mut table, row, &mut values, &mut text) {
                break;
            }
        }
        table.truncated |= self.truncated;
        table
    }
}

#[cfg(test)]
mod tests;
