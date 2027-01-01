//! The SQL the engines have in common: quoting, and the statements of the rows
//! on screen, in [`browse`].
//!
//! Every name comes from the database's own catalog, and is still quoted, so a
//! table called `select` or `a"b` reads like any other.

pub mod browse;

use super::catalog::RelationName;
use super::query_output::Cell;

/// `name` as an identifier: double-quoted, inner quotes doubled.
pub fn quote_identifier(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

/// `text` as a SQL string literal: single-quoted, inner quotes doubled.
pub fn quote_literal(text: &str) -> String {
    format!("'{}'", text.replace('\'', "''"))
}

/// The name of a relation in the opened file: `"schema"."name"`, after its
/// database where it takes one.
pub fn qualified_name(relation: &RelationName) -> String {
    let name = portable_name(relation);
    match &relation.database {
        Some(database) => format!("{}.{name}", quote_identifier(database)),
        None => name,
    }
}

/// `"schema"."name"`, which names no database: for SQL to run on another file.
pub fn portable_name(relation: &RelationName) -> String {
    format!(
        "{}.{}",
        quote_identifier(&relation.schema),
        quote_identifier(&relation.name)
    )
}

/// `cell` as a SQL literal. A number goes bare; one that is not finite, and
/// anything else the CLI prints as text, is quoted, and the engine casts it to
/// the type it is compared with.
pub fn literal(cell: &Cell) -> String {
    match cell {
        Cell::Null => "NULL".to_string(),
        Cell::Boolean(boolean) => boolean.to_string(),
        Cell::Number(number) if is_plain_number(number) => number.clone(),
        Cell::Number(text) | Cell::Text(text) => quote_literal(text),
        Cell::Nested(json) => quote_literal(json),
        Cell::Blob(blob) => blob.literal(),
    }
}

/// Whether `text` is a number SQL reads bare: digits, with a sign, a point or
/// an exponent.
pub fn is_plain_number(text: &str) -> bool {
    text.starts_with(|first: char| first.is_ascii_digit() || first == '-')
        && text.ends_with(|last: char| last.is_ascii_digit())
        && text
            .chars()
            .all(|character| character.is_ascii_digit() || "+-.eE".contains(character))
        && text.parse::<f64>().is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn relation(schema: &str, name: &str) -> RelationName {
        RelationName::new(schema, name)
    }

    #[test]
    fn identifiers_and_literals_double_their_quotes() {
        assert_eq!(quote_identifier("a\"b"), "\"a\"\"b\"");
        assert_eq!(quote_literal("it's"), "'it''s'");
        assert_eq!(
            qualified_name(&relation("main", "select")),
            "\"main\".\"select\""
        );
    }

    #[test]
    fn a_database_is_named_where_a_relation_takes_one() {
        let mut orders = relation("shop", "orders");
        assert_eq!(qualified_name(&orders), "\"shop\".\"orders\"");
        orders.database = Some("Shop".into());
        assert_eq!(qualified_name(&orders), "\"Shop\".\"shop\".\"orders\"");
        assert_eq!(portable_name(&orders), "\"shop\".\"orders\"");
    }

    #[test]
    fn literals_quote_all_but_plain_numbers_and_booleans() {
        let number = |text: &str| literal(&Cell::Number(text.into()));
        assert_eq!(number("-12.5"), "-12.5");
        assert_eq!(number("1e+100"), "1e+100");
        assert_eq!(number("NaN"), "'NaN'");
        assert_eq!(number("-Infinity"), "'-Infinity'");
        assert_eq!(number("1--2"), "'1--2'");
        assert_eq!(literal(&Cell::Boolean(true)), "true");
        assert_eq!(literal(&Cell::Text("it's".into())), "'it''s'");
        assert_eq!(literal(&Cell::Null), "NULL");
    }
}
