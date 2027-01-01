//! Rows as text to paste elsewhere: CSV, TSV, JSON, a Markdown table, or
//! SQL `INSERT`s.

use serde_json::{Number, Value};

use crate::core::engine::Engine;
use crate::core::query_output::Cell;
use crate::core::sql::quote_identifier;
use crate::{format, json_text};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CopyFormat {
    Csv,
    Json,
    Markdown,
    Sql,
    Tsv,
}

impl CopyFormat {
    pub const ALL: [CopyFormat; 5] = [
        CopyFormat::Csv,
        CopyFormat::Json,
        CopyFormat::Markdown,
        CopyFormat::Sql,
        CopyFormat::Tsv,
    ];

    pub fn name(self) -> &'static str {
        match self {
            CopyFormat::Csv => "csv",
            CopyFormat::Json => "json",
            CopyFormat::Markdown => "markdown",
            CopyFormat::Sql => "sql",
            CopyFormat::Tsv => "tsv",
        }
    }

    pub fn named(name: &str) -> Option<CopyFormat> {
        CopyFormat::ALL
            .into_iter()
            .find(|format| format.name() == name)
    }

    /// `rows` in this format. The SQL is the engine's, and inserts into
    /// `table`, a name already quoted.
    pub fn write(
        self,
        engine: &dyn Engine,
        table: &str,
        columns: &[&str],
        rows: &[&[Cell]],
    ) -> String {
        match self {
            CopyFormat::Csv => csv(columns, rows),
            CopyFormat::Json => json(columns, rows),
            CopyFormat::Markdown => markdown(columns, rows),
            CopyFormat::Sql => inserts(engine, table, columns, rows),
            CopyFormat::Tsv => rows.iter().map(|row| tab_separated(row)).collect(),
        }
    }
}

/// A row on one line, its values between tabs, as spreadsheets paste it. A
/// tab or a newline in a value shows as its mark.
pub fn tab_separated(row: &[Cell]) -> String {
    let values: Vec<String> = row
        .iter()
        .map(|cell| match cell {
            Cell::Null => String::new(),
            cell => format::cell_copied(cell),
        })
        .collect();
    format!("{}\n", values.join("\t"))
}

fn csv(columns: &[&str], rows: &[&[Cell]]) -> String {
    let line = |values: Vec<String>| format!("{}\n", values.join(","));
    let mut text = line(columns.iter().map(|name| csv_value(name)).collect());
    for row in rows {
        text.push_str(&line(
            row.iter()
                .map(|cell| match cell {
                    Cell::Null => String::new(),
                    // An empty text is quoted, so that it is not a NULL.
                    Cell::Text(text) if text.is_empty() => "\"\"".to_string(),
                    Cell::Text(text) => csv_value(text),
                    Cell::Nested(json) => csv_value(&json_text::compact(json)),
                    cell => csv_value(&format::cell_copied(cell)),
                })
                .collect(),
        ));
    }
    text
}

fn csv_value(text: &str) -> String {
    if text.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", text.replace('"', "\"\""))
    } else {
        text.to_string()
    }
}

fn json(columns: &[&str], rows: &[&[Cell]]) -> String {
    let names = distinct_names(columns);
    let names: Vec<String> = names.into_iter().map(json_string).collect();
    let rows: Vec<String> = rows
        .iter()
        .map(|row| {
            let pairs = names.iter().zip(*row);
            let pairs: Vec<String> = pairs
                .map(|(name, cell)| format!("{name}:{}", json_value(cell)))
                .collect();
            format!("{{{}}}", pairs.join(","))
        })
        .collect();
    let array = format!("[{}]", rows.join(","));
    format!("{}\n", json_text::indented(&array))
}

/// The names, a repeated one numbered: an object holds a name once.
fn distinct_names(columns: &[&str]) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for column in columns {
        let numbered = (2..).map(|number| format!("{column}_{number}"));
        let mut candidates = std::iter::once(column.to_string()).chain(numbered);
        names.extend(candidates.find(|name| !names.contains(name)));
    }
    names
}

/// A cell as JSON text, a nested value as it was read.
fn json_value(cell: &Cell) -> String {
    match cell {
        Cell::Null => "null".to_string(),
        Cell::Boolean(boolean) => boolean.to_string(),
        // JSON has no NaN: such a number stays text.
        Cell::Number(number) if serde_json::from_str::<Number>(number).is_ok() => number.clone(),
        Cell::Number(text) | Cell::Text(text) => json_string(text.clone()),
        Cell::Nested(json) => json.clone(),
        cell @ Cell::Blob(_) => json_string(format::cell_copied(cell)),
    }
}

fn json_string(text: String) -> String {
    Value::String(text).to_string()
}

/// A table, its columns of numbers aligned to the right. A NULL is an empty
/// cell, and a newline in a value shows as its mark: a row is one line.
fn markdown(columns: &[&str], rows: &[&[Cell]]) -> String {
    let line = |values: Vec<String>| format!("| {} |\n", values.join(" | "));
    let value = |text: &str| text.replace('\\', "\\\\").replace('|', "\\|");
    let name = |name: &&str| value(&format::cell_copied(&Cell::Text((*name).to_string())));
    let rule = |column: usize| {
        let mut cells = rows
            .iter()
            .filter_map(|row| row.get(column))
            .filter(|cell| **cell != Cell::Null)
            .peekable();
        let numeric = cells.peek().is_some() && cells.all(|cell| matches!(cell, Cell::Number(_)));
        if numeric { "---:" } else { "---" }.to_string()
    };
    let mut text = line(columns.iter().map(name).collect());
    text.push_str(&line((0..columns.len()).map(rule).collect()));
    for row in rows {
        let values = row.iter().map(|cell| match cell {
            Cell::Null => String::new(),
            cell => value(&format::cell_copied(cell)),
        });
        text.push_str(&line(values.collect()));
    }
    text
}

fn inserts(engine: &dyn Engine, table: &str, columns: &[&str], rows: &[&[Cell]]) -> String {
    let names: Vec<String> = columns.iter().map(|name| quote_identifier(name)).collect();
    let names = names.join(", ");
    rows.iter()
        .map(|row| {
            let values: Vec<String> = row.iter().map(|cell| engine.literal(cell)).collect();
            format!(
                "INSERT INTO {table} ({names}) VALUES ({});\n",
                values.join(", ")
            )
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::duckdb::Duckdb;

    #[test]
    fn json_keeps_the_columns_that_share_a_name() {
        let row = [Cell::Number("1".into()), Cell::Number("2".into())];
        let text = CopyFormat::Json.write(&Duckdb, "t", &["id", "id"], &[&row]);
        assert!(
            text.contains("\"id\": 1") && text.contains("\"id_2\": 2"),
            "{text}"
        );
    }

    fn write(format: CopyFormat) -> String {
        let first = [
            Cell::Number("1".into()),
            Cell::Text("a, \"b\"\nc".into()),
            Cell::Null,
        ];
        let second = [
            Cell::Number("NaN".into()),
            Cell::Text(String::new()),
            Cell::Boolean(true),
        ];
        format.write(&Duckdb, "\"t\"", &["id", "note", "ok"], &[&first, &second])
    }

    #[test]
    fn csv_quotes_what_needs_it_and_tells_null_from_empty() {
        assert_eq!(
            write(CopyFormat::Csv),
            "id,note,ok\n1,\"a, \"\"b\"\"\nc\",\nNaN,\"\",true\n"
        );
    }

    #[test]
    fn csv_keeps_a_nested_value_as_it_is_stored() {
        let row = [Cell::Nested("[\"x\u{7f}y\u{85}\", 1]".into())];
        assert_eq!(
            CopyFormat::Csv.write(&Duckdb, "t", &["list"], &[&row]),
            "list\n\"[\"\"x\u{7f}y\u{85}\"\",1]\"\n"
        );
    }

    #[test]
    fn tsv_keeps_a_row_on_its_line() {
        assert_eq!(write(CopyFormat::Tsv), "1\ta, \"b\"↵c\t\nNaN\t\ttrue\n");
    }

    #[test]
    fn json_keeps_numbers_and_nulls() {
        let value: Value = serde_json::from_str(&write(CopyFormat::Json)).unwrap();
        assert_eq!(value[0]["id"], serde_json::json!(1));
        assert_eq!(value[0]["ok"], Value::Null);
        assert_eq!(value[1]["id"], serde_json::json!("NaN"));
    }

    #[test]
    fn markdown_keeps_a_row_on_its_line_and_its_bars_apart() {
        let rows: [&[Cell]; 2] = [
            &[Cell::Number("1".into()), Cell::Text("a|b\\\nc".into())],
            &[Cell::Null, Cell::Null],
        ];
        assert_eq!(
            CopyFormat::Markdown.write(&Duckdb, "t", &["id", "no|te"], &rows),
            "| id | no\\|te |\n| ---: | --- |\n| 1 | a\\|b\\\\↵c |\n|  |  |\n"
        );
    }

    #[test]
    fn sql_quotes_names_and_values() {
        assert!(write(CopyFormat::Sql).starts_with(
            "INSERT INTO \"t\" (\"id\", \"note\", \"ok\") VALUES (1, 'a, \"b\"\nc', NULL);\n"
        ));
    }

    #[test]
    fn a_format_is_found_by_its_name() {
        assert_eq!(CopyFormat::named("json"), Some(CopyFormat::Json));
        assert_eq!(CopyFormat::named("xml"), None);
    }
}
