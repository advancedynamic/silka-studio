//! Rows from a spreadsheet: cells that were copied, or a CSV file.

use studio_model::document::{Record, Value, VariableKind};
use studio_model::names::clean_name;
use studio_model::{DataSource, Field, SourceKind};

use super::needs::{number, yes_or_no};

/// Example rows are part of the project, which has to stay small.
pub const MOST_ROWS: usize = 1000;
pub const MOST_COLUMNS: usize = 100;

/// Cells as they were in the spreadsheet, every line with the same number.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Sheet {
    pub cells: Vec<Vec<String>>,
    /// The first line has the names of the columns.
    pub titled: bool,
    /// Lines that were left out because there are too many.
    pub left_out: usize,
}

impl Sheet {
    /// Reads what a spreadsheet copies (with tabs) or a CSV file (with commas
    /// or semicolons). Quoted cells may have line breaks in them.
    pub fn read(text: &str) -> Self {
        let text = text.trim_start_matches('\u{feff}');
        let sign = separator(text);
        let mut cells = split(text, sign);
        // Lines without anything are only there for the eye.
        cells.retain(|line| line.iter().any(|cell| !cell.trim().is_empty()));
        let left_out = cells.len().saturating_sub(MOST_ROWS + 1);
        cells.truncate(MOST_ROWS + 1);
        let width = cells.iter().map(Vec::len).max().unwrap_or(0);
        let width = width.min(MOST_COLUMNS);
        for line in &mut cells {
            line.resize(width, String::new());
        }
        let titled = looks_titled(&cells);
        Self {
            cells,
            titled,
            left_out,
        }
    }

    /// Whether the first line has names of these fields. Two rows of words look
    /// like a line of names too, so this is asked when there are fields.
    pub fn names_any(&self, fields: &[Field]) -> bool {
        let first = self.cells.first().map_or(&[][..], Vec::as_slice);
        first.iter().any(|cell| {
            let cell = cell.trim();
            fields.iter().any(|f| {
                f.name.eq_ignore_ascii_case(cell)
                    || (!f.title.is_empty() && f.title.eq_ignore_ascii_case(cell))
            })
        })
    }

    fn body(&self) -> &[Vec<String>] {
        let from = usize::from(self.titled && !self.cells.is_empty());
        &self.cells[from..]
    }

    /// The columns as fields, with the kind all of their cells fit.
    pub fn fields(&self) -> Vec<Field> {
        let width = self.cells.first().map_or(0, Vec::len);
        let mut fields: Vec<Field> = Vec::new();
        for column in 0..width {
            let title = match self.cells.first() {
                Some(line) if self.titled => line[column].trim().to_string(),
                _ => String::new(),
            };
            let title = if title.is_empty() {
                format!("Column {}", column + 1)
            } else {
                title
            };
            let wanted = field_name(&title, column);
            let taken = |name: &str| fields.iter().any(|f| f.name == name);
            let name = studio_model::names::free_name(&wanted, &taken);
            let kind = kind_of(self.body().iter().map(|line| line[column].as_str()));
            fields.push(Field::new(name, title, kind));
        }
        fields
    }

    /// The rows for these fields. A column belongs to the field with the same
    /// name or title, else to the one at its place.
    pub fn rows(&self, fields: &[Field]) -> Vec<Record> {
        let own = self.fields();
        let places: Vec<Option<usize>> = own
            .iter()
            .enumerate()
            .map(|(column, field)| {
                let same = |f: &Field| {
                    f.name.eq_ignore_ascii_case(&field.name)
                        || (!f.title.is_empty() && f.title.eq_ignore_ascii_case(&field.title))
                };
                if self.titled {
                    fields.iter().position(same)
                } else {
                    (column < fields.len()).then_some(column)
                }
            })
            .collect();
        self.body()
            .iter()
            .map(|line| {
                let mut row = Record::new();
                for (cell, place) in line.iter().zip(&places) {
                    if let Some(field) = place.map(|at| &fields[at]) {
                        row.insert(field.name.clone(), cell_value(field.kind, cell));
                    }
                }
                row
            })
            .collect()
    }
}

/// `First name` → `first_name`
fn field_name(title: &str, column: usize) -> String {
    let name = clean_name(title);
    if name.is_empty() {
        format!("column_{}", column + 1)
    } else {
        name
    }
}

/// What a cell holds. A text that does not fit the kind stays as it is, so that
/// nothing is lost.
pub fn cell_value(kind: VariableKind, text: &str) -> Value {
    let plain = text.trim();
    if plain.is_empty() {
        return match kind {
            VariableKind::Text => Value::text(""),
            _ => Value::Empty,
        };
    }
    let found = match kind {
        VariableKind::Number => number(plain).map(Value::Number),
        VariableKind::YesNo => yes_or_no(plain).map(Value::Bool),
        VariableKind::Date => date(plain).map(Value::Text),
        VariableKind::List | VariableKind::Record => {
            serde_json::from_str(plain).ok().map(Value::from_json)
        }
        VariableKind::Text => None,
    };
    found.unwrap_or_else(|| Value::text(text))
}

/// `31.12.2026` and `2026/12/31` → `2026-12-31`. A date like `03/04/2026` could
/// be two days, so it is only taken when one of them is impossible.
fn date(text: &str) -> Option<String> {
    if studio_model::formula::is_date(text) {
        return Some(text.into());
    }
    let sign = text.chars().find(|c| matches!(c, '.' | '/' | '-'))?;
    let parts: Vec<u32> = text
        .split(sign)
        .map(|part| part.parse().ok())
        .collect::<Option<_>>()?;
    let [a, b, c] = parts[..] else { return None };
    let (year, month, day) = match (a > 31, sign) {
        (true, _) => (a, b, c),
        (_, '.') => (c, b, a),
        _ if a > 12 => (c, b, a),
        _ if b > 12 => (c, a, b),
        _ => return None,
    };
    let text = format!("{year:04}-{month:02}-{day:02}");
    studio_model::formula::is_date(&text).then_some(text)
}

fn kind_of<'a>(cells: impl Iterator<Item = &'a str>) -> VariableKind {
    let filled: Vec<&str> = cells.map(str::trim).filter(|c| !c.is_empty()).collect();
    let all = |fits: &dyn Fn(&str) -> bool| !filled.is_empty() && filled.iter().all(|c| fits(c));
    // `007` and long numbers are names of things, not amounts.
    let amount = |c: &str| {
        let digits = c.trim_start_matches('-');
        let is_code =
            digits.len() > 1 && digits.starts_with('0') && digits.as_bytes()[1].is_ascii_digit();
        !is_code && digits.len() <= 15 && number(c).is_some()
    };
    if all(&|c| yes_or_no(c).is_some()) {
        VariableKind::YesNo
    } else if all(&|c| date(c).is_some()) {
        VariableKind::Date
    } else if all(&amount) {
        VariableKind::Number
    } else {
        VariableKind::Text
    }
}

fn looks_titled(cells: &[Vec<String>]) -> bool {
    let [first, rest @ ..] = cells else {
        return false;
    };
    if rest.is_empty() {
        return false;
    }
    let is_word = |cell: &String| {
        let cell = cell.trim();
        !cell.is_empty() && number(cell).is_none() && date(cell).is_none()
    };
    if !first.iter().all(is_word) {
        return false;
    }
    let mut names: Vec<String> = first.iter().map(|c| c.trim().to_lowercase()).collect();
    names.sort();
    names.dedup();
    names.len() == first.len()
}

fn separator(text: &str) -> char {
    // Counted outside quotes in the first line.
    let (mut quoted, mut counts) = (false, [0usize; 3]);
    let signs = ['\t', ';', ','];
    for c in text.chars() {
        match c {
            '"' => quoted = !quoted,
            '\n' if !quoted => break,
            c if !quoted => {
                if let Some(at) = signs.iter().position(|s| *s == c) {
                    counts[at] += 1;
                }
            }
            _ => {}
        }
    }
    // A tab is never part of a word, so one is enough.
    if counts[0] > 0 {
        '\t'
    } else if counts[1] > 0 && counts[1] >= counts[2] {
        ';'
    } else {
        ','
    }
}

fn split(text: &str, sign: char) -> Vec<Vec<String>> {
    let mut lines = Vec::new();
    let (mut line, mut cell) = (Vec::new(), String::new());
    let mut quoted = false;
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' if quoted => {
                if chars.next_if_eq(&'"').is_some() {
                    cell.push('"');
                } else {
                    quoted = false;
                }
            }
            '"' if cell.is_empty() => quoted = true,
            _ if quoted => cell.push(c),
            '\r' => {}
            '\n' => {
                line.push(std::mem::take(&mut cell));
                lines.push(std::mem::take(&mut line));
            }
            c if c == sign => line.push(std::mem::take(&mut cell)),
            c => cell.push(c),
        }
    }
    if !cell.is_empty() || !line.is_empty() {
        line.push(cell);
        lines.push(line);
    }
    lines
}

/// The rows somebody can change in the Studio.
pub(crate) fn rows_of(source: &DataSource) -> &[Record] {
    match &source.kind {
        SourceKind::Sample(sample) => &sample.rows,
        _ => &source.sample_rows,
    }
}

pub(crate) fn rows_mut(source: &mut DataSource) -> &mut Vec<Record> {
    match &mut source.kind {
        SourceKind::Sample(sample) => &mut sample.rows,
        _ => &mut source.sample_rows,
    }
}

/// The fields of rows that came from somewhere, with the kinds their values
/// have.
pub(crate) fn fields_of(rows: &[Record]) -> Vec<Field> {
    let mut source = DataSource::new("rows", SourceKind::Sample(Default::default()));
    source.key_field.clear();
    *rows_mut(&mut source) = rows.to_vec();
    columns(&source)
}

/// A number for the key of a new row, when the keys of the others are numbers.
pub(crate) fn next_key(rows: &[Record], key: &str) -> Option<Value> {
    if key.is_empty() {
        return None;
    }
    let known = rows
        .iter()
        .filter_map(|row| row.get(key))
        .filter(|v| !v.is_empty());
    let mut highest = 0.0_f64;
    for value in known {
        highest = highest.max(value.as_number()?);
    }
    Some(Value::Number(highest + 1.0))
}

/// The columns of the example rows: the listed fields, and what only the rows
/// have.
pub(crate) fn columns(source: &DataSource) -> Vec<Field> {
    let mut columns: Vec<Field> = Vec::new();
    for name in source.known_fields() {
        let listed = source.fields.iter().find(|f| f.name == name).cloned();
        columns.push(listed.unwrap_or_else(|| {
            let example = rows_of(source)
                .iter()
                .find_map(|row| row.get(&name).filter(|v| !v.is_empty()));
            let kind = match example {
                Some(Value::Number(_)) => VariableKind::Number,
                Some(Value::Bool(_)) => VariableKind::YesNo,
                Some(Value::List(_)) => VariableKind::List,
                Some(Value::Record(_)) => VariableKind::Record,
                _ => VariableKind::Text,
            };
            Field::new(name, "", kind)
        }));
    }
    columns
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_csv_file_becomes_fields_and_rows() {
        let sheet = Sheet::read(
            "\u{feff}Name;Paid on;Total;Active;Code\r\n\"Ana; \"\"the\"\" first\";31.12.2026;1.234,50;yes;007\r\n\r\nBudi;2026-01-05;3;no;008\r\n",
        );
        assert!(sheet.titled);
        let fields = sheet.fields();
        let kinds: Vec<_> = fields.iter().map(|f| (f.name.as_str(), f.kind)).collect();
        use VariableKind::*;
        assert_eq!(
            kinds,
            [
                ("name", Text),
                ("paid_on", Date),
                ("total", Number),
                ("active", YesNo),
                ("code", Text)
            ]
        );
        let rows = sheet.rows(&fields);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0]["name"], Value::text("Ana; \"the\" first"));
        assert_eq!(rows[0]["paid_on"], Value::text("2026-12-31"));
        assert_eq!(rows[0]["total"], Value::Number(1234.5));
        assert_eq!(rows[1]["active"], Value::Bool(false));
        assert_eq!(rows[1]["code"], Value::text("008"));
    }

    #[test]
    fn copied_cells_find_their_columns() {
        let fields = [
            Field::new("name", "Name", VariableKind::Text),
            Field::new("price", "Price", VariableKind::Number),
        ];
        let titled = Sheet::read("Price\tName\n5\tTea\n");
        assert_eq!(titled.rows(&fields)[0]["price"], Value::Number(5.0));
        assert_eq!(titled.rows(&fields)[0]["name"], Value::text("Tea"));
        let plain = Sheet::read("Tea\t5\nMilk\t6");
        assert!(!plain.titled);
        assert_eq!(plain.rows(&fields)[1]["price"], Value::Number(6.0));
        assert!(Sheet::read(" \n ").cells.is_empty());
    }

    #[test]
    fn a_date_that_could_be_two_days_stays_a_text() {
        assert_eq!(date("03/04/2026"), None);
        assert_eq!(date("13/04/2026").as_deref(), Some("2026-04-13"));
        assert_eq!(date("04/13/2026").as_deref(), Some("2026-04-13"));
        assert_eq!(date("31.02.2026"), None);
    }

    #[test]
    fn a_long_file_is_cut_and_says_so() {
        let mut text = String::from("name\tcity\n");
        text.push_str(&"a\tb\n".repeat(MOST_ROWS + 5));
        let sheet = Sheet::read(&text);
        assert_eq!(sheet.rows(&sheet.fields()).len(), MOST_ROWS);
        assert_eq!(sheet.left_out, 5);
    }

    /// Files with the wrong ending, cut off, or made on purpose.
    #[test]
    fn a_strange_file_never_crashes() {
        let mut seed = 0x5EED_u64;
        let mut roll = |sides: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed % sides as u64) as usize
        };
        let pieces = [
            "\"",
            "\"\"",
            ";",
            ",",
            "\t",
            "\n",
            "\r\n",
            "-",
            "0",
            "00",
            "1e999",
            "31.12.2026",
            "99999999999.1.1",
            "é",
            "\u{0}",
            "=1+1",
            "{\"$formula\":\"now()\"}",
            "[[[",
            "yes",
            " ",
            "name",
            "\u{feff}",
            "1,,5",
            "4294967296-1-1",
        ];
        for _ in 0..4000 {
            let text: String = (0..roll(30)).map(|_| pieces[roll(pieces.len())]).collect();
            let sheet = Sheet::read(&text);
            let fields = sheet.fields();
            assert!(sheet.rows(&fields).len() <= sheet.cells.len());
            for kind in VariableKind::ALL {
                cell_value(kind, &text);
            }
        }
        let wide = "a;".repeat(5000) + "\n" + &"1;".repeat(5000);
        assert_eq!(Sheet::read(&wide).fields().len(), MOST_COLUMNS);
    }
}
