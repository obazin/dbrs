//! The statistics of each column of a relation. SQLite has no statement for
//! them: this one gives the columns DuckDB's `SUMMARIZE` does.
//!
//! One scan gives what an aggregate can. The quartiles take a sort of each
//! column that holds numbers, which SQLite does on disk when it has to, so
//! its memory stays bounded; its own `percentile()` keeps every value in it.

use super::values::exact;
use crate::core::catalog::{Column, RelationName};
use crate::core::sql::{qualified_name, quote_identifier, quote_literal};

/// The most columns summarized: SQLite takes no more than 2,000 results in one
/// `SELECT`, and each column asks for seven.
const MOST_COLUMNS: usize = 200;

/// Reads every row, once and then once again for each column. Refused past
/// `MOST_COLUMNS`.
pub fn summary_statement(relation: &RelationName, columns: &[Column]) -> Result<String, String> {
    if columns.is_empty() {
        return Err("this relation has no columns to summarize".to_string());
    }
    if columns.len() > MOST_COLUMNS {
        return Err(format!(
            "SQLite cannot summarize more than {MOST_COLUMNS} columns at once"
        ));
    }
    let source = qualified_name(relation);
    let aggregates: Vec<String> = columns
        .iter()
        .enumerate()
        .map(|(position, column)| aggregates(position, &quote_identifier(&column.name)))
        .collect();
    let rows: Vec<String> = columns
        .iter()
        .enumerate()
        .map(|(position, column)| row(position, column, &source))
        .collect();
    Ok(format!(
        "WITH statistics AS MATERIALIZED (\nSELECT count(*) AS total,\n{}\nFROM {source}\n)\n{}",
        aggregates.join(",\n"),
        rows.join("\nUNION ALL\n")
    ))
}

/// The test that a value is a number: a column can hold any.
fn is_number(name: &str) -> String {
    format!("typeof({name}) IN ('integer', 'real')")
}

/// What the scan gives of one column. Sums are of REAL numbers, which do not
/// overflow as SQLite's integers do.
fn aggregates(position: usize, name: &str) -> String {
    let number = format!("CASE WHEN {} THEN {name} END", is_number(name));
    format!(
        "min({name}) AS min{position}, max({name}) AS max{position}, \
         count({name}) AS filled{position}, count(DISTINCT {name}) AS unique{position}, \
         count({number}) AS numbers{position}, avg({number}) AS average{position}, \
         total(1.0 * {number} * {number}) AS squares{position}"
    )
}

/// One row of the summary. The quartiles are values of the column: those a
/// quarter, a half and three quarters of the way through its numbers.
fn row(position: usize, column: &Column, source: &str) -> String {
    let name = quote_identifier(&column.name);
    let (count, average) = (format!("numbers{position}"), format!("average{position}"));
    let quartile = |quarters: usize| {
        format!("max(CASE WHEN place = 1 + ({count} - 1) * {quarters} / 4 THEN value END)")
    };
    format!(
        "SELECT {label} AS column_name, {data_type} AS column_type, \
         {minimum} AS min, {maximum} AS max, unique{position} AS \"unique\", {average} AS avg, \
         CASE WHEN {count} > 1 THEN sqrt(max(0, (squares{position} - {count} * {average} * {average}) / ({count} - 1))) END AS std, \
         q25, q50, q75, total AS count, \
         CASE WHEN total > 0 THEN round(100.0 * (total - filled{position}) / total, 2) END AS null_percentage\n\
         FROM statistics, (\n\
         SELECT {first} AS q25, {second} AS q50, {third} AS q75\n\
         FROM statistics, (SELECT {name} AS value, row_number() OVER (ORDER BY {name}) AS place FROM {source} WHERE {numbers})\n)",
        label = quote_literal(&column.name),
        data_type = quote_literal(&column.data_type),
        minimum = exact(&format!("min{position}")),
        maximum = exact(&format!("max{position}")),
        first = quartile(1),
        second = quartile(2),
        third = quartile(3),
        numbers = is_number(&name),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_relation_without_columns_or_with_too_many_is_refused() {
        let relation = RelationName {
            schema: "main".into(),
            name: "wide".into(),
        };
        let column = Column {
            name: "it's \"a\"".into(),
            data_type: "TEXT".into(),
            numeric: false,
            nullable: true,
            default: None,
            comment: None,
        };
        assert!(summary_statement(&relation, &[]).is_err());
        let wide = vec![column.clone(); MOST_COLUMNS + 1];
        assert!(summary_statement(&relation, &wide).is_err());
        let statement = summary_statement(&relation, &[column]).unwrap();
        assert!(statement.contains("'it''s \"a\"' AS column_name"));
        assert!(statement.contains("min(\"it's \"\"a\"\"\")"));
    }
}
