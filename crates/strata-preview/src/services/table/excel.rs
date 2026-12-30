// SPDX-License-Identifier: MIT

mod biff;

use std::{cell::OnceCell, fs::File, io::BufReader, path::Path};

use calamine::{Data, DataType, Sheets, StyleRange};
use chrono::{NaiveDate, Timelike};
use ssf_rs::Value;

type Workbook = Sheets<BufReader<File>>;
type Position = (u32, u32);

enum Styles {
    Xlsx(StyleRange),
    Xls(biff::Styles),
}

pub(super) fn cell_display<'a>(
    workbook: &'a mut Workbook,
    sheet: &'a str,
    path: &'a Path,
) -> impl FnMut(Position, &Data) -> String + 'a {
    let styles = OnceCell::new();
    move |pos, cell| display_with(&styles, workbook, sheet, path, pos, cell)
}

pub(super) struct CellDisplay {
    styles: Option<(Styles, bool)>,
}

impl CellDisplay {
    pub(super) fn load_xlsx(
        book: &mut calamine::Xlsx<std::io::BufReader<std::fs::File>>,
        sheet: &str,
    ) -> Self {
        let styles = book
            .worksheet_style(sheet)
            .ok()
            .map(|range| (Styles::Xlsx(range), book.has_1904_epoch()));
        Self { styles }
    }

    pub(super) fn format(&self, pos: Position, cell: &Data) -> String {
        if !matches!(cell, Data::DateTime(_) | Data::DateTimeIso(_)) {
            return cell.to_string();
        }
        self.styles
            .as_ref()
            .and_then(|(styles, mac_epoch)| styles.display(pos, cell, *mac_epoch))
            .unwrap_or_else(|| cell.to_string())
    }
}

fn display_with<'a>(
    styles: &'a OnceCell<Option<(Styles, bool)>>,
    workbook: &'a mut Workbook,
    sheet: &'a str,
    path: &'a Path,
    pos: Position,
    cell: &Data,
) -> String {
    if !matches!(cell, Data::DateTime(_) | Data::DateTimeIso(_)) {
        return cell.to_string();
    }
    styles
        .get_or_init(|| Styles::load(workbook, sheet, path))
        .as_ref()
        .and_then(|(styles, mac_epoch)| styles.display(pos, cell, *mac_epoch))
        .unwrap_or_else(|| cell.to_string())
}

impl Styles {
    fn load(book: &mut Workbook, sheet: &str, path: &Path) -> Option<(Self, bool)> {
        match book {
            Sheets::Xlsx(book) => Some((
                Self::Xlsx(book.worksheet_style(sheet).ok()?),
                book.has_1904_epoch(),
            )),
            Sheets::Xls(book) => {
                Some((Self::Xls(biff::Styles::read(path)?), book.has_1904_epoch()))
            }
            _ => None,
        }
    }

    fn display(&self, pos: Position, cell: &Data, mac_epoch: bool) -> Option<String> {
        let (id, code) = match self {
            Self::Xlsx(styles) => {
                let format = styles.get(pos)?.number_format.as_ref()?;
                (
                    format
                        .format_id
                        .and_then(|id| id.try_into().ok())
                        .unwrap_or(0),
                    Some(format.format_code.as_str()),
                )
            }
            Self::Xls(styles) => styles.number_format(pos)?,
        };
        let value = Value::Num(date_serial(cell, mac_epoch)?);
        if let Some(code) = code.filter(|code| !code.eq_ignore_ascii_case("General")) {
            ssf_rs::format(code, &value, mac_epoch).ok()
        } else if id != 0 {
            ssf_rs::format_id(id, &value, mac_epoch).ok()
        } else {
            None
        }
    }
}

fn date_serial(cell: &Data, mac_epoch: bool) -> Option<f64> {
    if let Data::DateTime(date) = cell {
        return Some(date.as_f64());
    }
    // XLSX also permits ISO dates rather than serials. Only the 1900 system
    // counts Excel's fictitious leap day when converting a real calendar date.
    let date = cell.as_date();
    let time = cell.as_time();
    if date.is_none() && time.is_none() {
        return None;
    }
    let days = if let Some(date) = date {
        let epoch = if mac_epoch {
            NaiveDate::from_ymd_opt(1904, 1, 1)?
        } else {
            NaiveDate::from_ymd_opt(1899, 12, 31)?
        };
        let days = (date - epoch).num_days();
        days + i64::from(!mac_epoch && days >= 60)
    } else {
        0
    };
    let seconds = time.map_or(0.0, |t| {
        f64::from(t.num_seconds_from_midnight()) + f64::from(t.nanosecond()) / 1e9
    });
    Some(days as f64 + seconds / 86_400.0)
}
