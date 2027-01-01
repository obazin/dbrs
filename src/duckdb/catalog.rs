//! DuckDB's catalog, read from its catalog functions (`duckdb_tables()`,
//! `duckdb_views()`, `duckdb_columns()`, …).
//!
//! Only the opened database counts: DuckDB's own `system` and `temp`
//! databases, and its internal views, are left out. The functions are named in
//! `system`: a macro of the file could stand in for them otherwise.

use crate::core::catalog::RelationName;
use crate::core::sql::{qualified_name, quote_literal};

/// What the explorer reads once, at start: the CLI's version, the database's
/// name, and its catalog. The foreign keys are read with every column of
/// `duckdb_constraints()`, so that a CLI too old to name the table a key
/// references gives no foreign key rather than an error. A table with a column
/// called `rowid` has no other name for the place of its rows.
pub const STARTUP_STATEMENT: &str = "\
SELECT system.main.version() AS version, system.main.current_database() AS database_name;
SELECT schema_name, table_name AS relation_name, 'table' AS kind, estimated_size, column_count, sql, comment,
  CASE WHEN table_oid NOT IN (SELECT table_oid FROM system.main.duckdb_columns() WHERE system.main.lower(column_name) = 'rowid'
    AND database_name = system.main.current_database()) THEN 'rowid' END AS row_identifier
FROM system.main.duckdb_tables() WHERE database_name = system.main.current_database() AND NOT internal
UNION ALL
SELECT schema_name, view_name, 'view', NULL, column_count, sql, comment, NULL
FROM system.main.duckdb_views() WHERE database_name = system.main.current_database() AND NOT internal
ORDER BY schema_name, kind, relation_name;
SELECT * FROM system.main.duckdb_constraints()
WHERE database_name = system.main.current_database() AND constraint_type = 'FOREIGN KEY'
ORDER BY schema_name, table_name, constraint_index;";

/// The columns, constraints (other than `NOT NULL`, shown on the columns)
/// and indexes of a relation, as three statements.
pub fn details_statement(relation: &RelationName) -> String {
    let filter = format!(
        "database_name = system.main.current_database() AND schema_name = {} AND table_name = {}",
        quote_literal(&relation.schema),
        quote_literal(&relation.name)
    );
    format!(
        "SELECT column_name, data_type, is_nullable, column_default, comment FROM system.main.duckdb_columns() \
         WHERE {filter} ORDER BY column_index;\n\
         SELECT constraint_type, constraint_text, constraint_column_names FROM system.main.duckdb_constraints() \
         WHERE {filter} AND constraint_type <> 'NOT NULL' ORDER BY constraint_index;\n\
         SELECT index_name, is_unique, sql FROM system.main.duckdb_indexes() WHERE {filter} ORDER BY index_name;"
    )
}

/// The functions `SUMMARIZE` calls, which it looks up in the file first: those
/// of DuckDB 1.5.5. A test tells when the version it runs calls another.
pub const SUMMARIZE_FUNCTIONS: [&str; 12] = [
    "count",
    "count_star",
    "min",
    "max",
    "avg",
    "stddev",
    "approx_count_distinct",
    "approx_quantile",
    "list_value",
    "-",
    "*",
    "/",
];

/// `SUMMARIZE`, after a statement that stops the run when a macro of the file
/// would stand in for one of its functions.
pub fn summary_statement(relation: &RelationName) -> String {
    let functions = SUMMARIZE_FUNCTIONS.map(quote_literal).join(", ");
    format!(
        "SELECT system.main.error(system.main.concat('the file has its own ', function_name, \
         ', which SUMMARIZE would call instead of DuckDB''s')) AS refusal\n\
         FROM system.main.duckdb_functions()\n\
         WHERE NOT internal AND schema_name = 'main' AND function_type = 'macro' AND system.main.lower(function_name) IN ({functions})\n\
         LIMIT 1;\n\
         SUMMARIZE {};",
        qualified_name(relation)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_details_statement_quotes_the_names_as_literals() {
        let statement = details_statement(&RelationName::new("main", "it's"));
        assert!(statement.contains("table_name = 'it''s'"));
        assert_eq!(statement.matches(';').count(), 3);
    }
}
