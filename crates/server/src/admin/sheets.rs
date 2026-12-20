//! Spreadsheets for exports and reports.

use axum::http::header::{CONTENT_DISPOSITION, CONTENT_TYPE};
use axum::response::{IntoResponse, Response};
use chrono::{NaiveDate, NaiveDateTime};
use rust_xlsxwriter::{Color, Format, FormatBorder, Workbook, Worksheet, XlsxError};

use super::error::Error;

#[derive(Debug, Clone, PartialEq)]
pub enum Cell {
    Empty,
    Text(String),
    Integer(i64),
    Number(f64),
    /// A share: 0.5 is 50 %.
    Percent(f64),
    Money(f64),
    Date(NaiveDate),
    DateTime(NaiveDateTime),
}

#[derive(Debug, Clone, Default)]
pub struct Table {
    pub title: Option<String>,
    pub headers: Vec<String>,
    pub rows: Vec<Vec<Cell>>,
}

#[derive(Debug, Clone, Default)]
pub struct Sheet {
    pub name: String,
    /// What the figures are about.
    pub parameters: Vec<(String, String)>,
    pub tables: Vec<Table>,
}

pub struct Download {
    name: String,
    content: Vec<u8>,
}

impl IntoResponse for Download {
    fn into_response(self) -> Response {
        let kind = "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet";
        let disposition = format!("attachment; filename=\"{}.xlsx\"", self.name);
        ([(CONTENT_TYPE, kind), (CONTENT_DISPOSITION, &disposition)], self.content).into_response()
    }
}

/// `name` becomes the file name and must be safe to use as one.
pub fn workbook(name: &str, title: &str, sheets: &[Sheet]) -> Result<Download, Error> {
    let content = write(title, sheets).map_err(|error| Error::Internal(error.into()))?;
    Ok(Download { name: name.to_owned(), content })
}

/// Cells of a spreadsheet hold at most this many characters.
const MAX_TEXT: usize = 32_767;
/// Widest column, in characters.
const MAX_WIDTH: usize = 50;

fn write(title: &str, sheets: &[Sheet]) -> Result<Vec<u8>, XlsxError> {
    let bold = Format::new().set_bold();
    let heading = Format::new().set_bold().set_font_size(14);
    let header = Format::new()
        .set_bold()
        .set_background_color(Color::RGB(0x00EE_EEEE))
        .set_border_bottom(FormatBorder::Thin);
    let formats = Formats {
        integer: Format::new().set_num_format("#,##0"),
        number: Format::new().set_num_format("#,##0.00##"),
        percent: Format::new().set_num_format("0.00%"),
        money: Format::new().set_num_format("#,##0.00"),
        date: Format::new().set_num_format("yyyy-mm-dd"),
        date_time: Format::new().set_num_format("yyyy-mm-dd hh:mm:ss"),
    };
    let mut workbook = Workbook::new();
    for sheet in sheets {
        let page = workbook.add_worksheet();
        page.set_name(&sheet.name)?;
        page.write_string_with_format(0, 0, title, &heading)?;
        let mut row = 1;
        for (name, value) in &sheet.parameters {
            page.write_string_with_format(row, 0, name, &bold)?;
            page.write_string(row, 1, clipped(value))?;
            row += 1;
        }
        let mut widths: Vec<usize> = vec![12];
        for table in &sheet.tables {
            row += 1;
            if let Some(title) = &table.title {
                page.write_string_with_format(row, 0, clipped(title), &bold)?;
                row += 1;
            }
            widths.resize(widths.len().max(table.headers.len()), 10);
            for (column, name) in (0..).zip(&table.headers) {
                page.write_string_with_format(row, column, clipped(name), &header)?;
                let width = &mut widths[usize::from(column)];
                *width = (*width).max(name.chars().count() + 2);
            }
            row += 1;
            for cells in &table.rows {
                for (column, cell) in (0..).zip(cells) {
                    let length = formats.write(page, row, column, cell)?;
                    if let Some(width) = widths.get_mut(usize::from(column)) {
                        *width = (*width).max(length + 2);
                    }
                }
                row += 1;
            }
        }
        for (column, width) in (0..).zip(widths) {
            page.set_column_width(column, width.min(MAX_WIDTH) as f64)?;
        }
    }
    workbook.save_to_buffer()
}

fn clipped(text: &str) -> String {
    text.chars().take(MAX_TEXT).collect()
}

struct Formats {
    integer: Format,
    number: Format,
    percent: Format,
    money: Format,
    date: Format,
    date_time: Format,
}

impl Formats {
    /// Returns about how many characters the cell shows.
    fn write(
        &self,
        page: &mut Worksheet,
        row: u32,
        column: u16,
        cell: &Cell,
    ) -> Result<usize, XlsxError> {
        Ok(match cell {
            Cell::Empty => 0,
            // Written as text, so that a name can never act as a formula.
            Cell::Text(text) => {
                page.write_string(row, column, clipped(text))?;
                text.chars().count()
            }
            Cell::Integer(number) => {
                page.write_number_with_format(row, column, *number as f64, &self.integer)?;
                number.to_string().len() * 4 / 3
            }
            Cell::Number(number) => {
                page.write_number_with_format(row, column, *number, &self.number)?;
                10
            }
            Cell::Percent(share) => {
                page.write_number_with_format(row, column, *share, &self.percent)?;
                8
            }
            Cell::Money(amount) => {
                page.write_number_with_format(row, column, *amount, &self.money)?;
                format!("{amount:.2}").len() * 4 / 3
            }
            Cell::Date(date) => {
                page.write_date_with_format(row, column, date, &self.date)?;
                10
            }
            Cell::DateTime(time) => {
                page.write_datetime_with_format(row, column, time, &self.date_time)?;
                19
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_may_be_longer_than_their_headers() {
        let table = Table {
            title: None,
            headers: vec!["Name".into()],
            rows: vec![vec![Cell::Text("a".into()), Cell::Integer(1), Cell::Empty]],
        };
        let sheet = Sheet { name: "Sheet".into(), parameters: Vec::new(), tables: vec![table] };
        let file = write("Title", &[sheet]).unwrap();
        assert!(file.starts_with(b"PK"));
    }
}
