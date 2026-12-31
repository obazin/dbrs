//! DuckDB's catalog, read from its catalog functions (`duckdb_tables()`,
//! `duckdb_views()`, `duckdb_columns()`, …).
//!
//! Only the opened database counts: DuckDB's own `system` and `temp`
//! databases, and its internal views, are left out.

use crate::core::catalog::RelationName;
use crate::core::sql::quote_literal;

/// What the explorer reads once, at start: the CLI's version, the database's
/// name, and its catalog. The foreign keys are read with every column of
/// `duckdb_constraints()`, so that a CLI too old to name the table a key
/// references gives no foreign key rather than an error.
pub const STARTUP_STATEMENT: &str = "\
SELECT version() AS version, current_database() AS database_name;
SELECT schema_name, table_name AS relation_name, 'table' AS kind, estimated_size, column_count, sql, comment
FROM duckdb_tables() WHERE database_name = current_database() AND NOT internal
UNION ALL
SELECT schema_name, view_name, 'view', NULL, column_count, sql, comment
FROM duckdb_views() WHERE database_name = current_database() AND NOT internal
ORDER BY schema_name, kind, relation_name;
SELECT * FROM duckdb_constraints()
WHERE database_name = current_database() AND constraint_type = 'FOREIGN KEY'
ORDER BY schema_name, table_name, constraint_index;";

/// The columns, constraints (other than `NOT NULL`, shown on the columns)
/// and indexes of a relation, as three statements.
pub fn details_statement(relation: &RelationName) -> String {
    let filter = format!(
        "database_name = current_database() AND schema_name = {} AND table_name = {}",
        quote_literal(&relation.schema),
        quote_literal(&relation.name)
    );
    format!(
        "SELECT column_name, data_type, is_nullable, column_default, comment FROM duckdb_columns() \
         WHERE {filter} ORDER BY column_index;\n\
         SELECT constraint_type, constraint_text, constraint_column_names FROM duckdb_constraints() \
         WHERE {filter} AND constraint_type <> 'NOT NULL' ORDER BY constraint_index;\n\
         SELECT index_name, is_unique, sql FROM duckdb_indexes() WHERE {filter} ORDER BY index_name;"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_details_statement_quotes_the_names_as_literals() {
        let statement = details_statement(&RelationName {
            schema: "main".into(),
            name: "it's".into(),
        });
        assert!(statement.contains("table_name = 'it''s'"));
        assert_eq!(statement.matches(';').count(), 3);
    }
}
