//! What the database holds: its schemas, tables and views, and for one of
//! them its columns, constraints and indexes, read from DuckDB's catalog
//! functions (`duckdb_tables()`, `duckdb_views()`, `duckdb_columns()`, …).
//!
//! Only the opened database counts: DuckDB's own `system` and `temp`
//! databases, and its internal views, are left out.

use crate::query_output::{Cell, QueryOutput, ResultSet};
use crate::sql::quote_literal;

/// A relation's schema and name.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct RelationName {
    pub schema: String,
    pub name: String,
}

impl RelationName {
    /// `schema.name`, as a person reads it (unquoted).
    pub fn display(&self) -> String {
        format!("{}.{}", self.schema, self.name)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RelationKind {
    Table,
    View,
}

impl RelationKind {
    pub fn label(self) -> &'static str {
        match self {
            RelationKind::Table => "table",
            RelationKind::View => "view",
        }
    }
}

/// A table or a view.
#[derive(Debug, Clone, PartialEq)]
pub struct Relation {
    pub name: RelationName,
    pub kind: RelationKind,
    /// DuckDB's estimate, from its metadata; a view has none.
    pub estimated_rows: Option<u64>,
    pub column_count: u64,
    /// The `CREATE` statement DuckDB keeps for it.
    pub definition: Option<String>,
    pub comment: Option<String>,
}

/// The tables and views of the opened database, sorted by schema, then kind
/// (tables first), then name.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Catalog {
    pub relations: Vec<Relation>,
    pub foreign_keys: Vec<ForeignKey>,
}

/// A foreign key: `columns` of `relation` name a row of `referenced` by its
/// `referenced_columns`, in the same order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ForeignKey {
    pub relation: RelationName,
    pub columns: Vec<String>,
    pub referenced: RelationName,
    pub referenced_columns: Vec<String>,
}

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

/// The facts the explorer starts from.
#[derive(Debug, Clone, PartialEq)]
pub struct Startup {
    pub version: String,
    pub database_name: String,
    pub catalog: Catalog,
}

impl Startup {
    pub fn from_output(output: &QueryOutput) -> Result<Startup, String> {
        let [about, relations, foreign_keys] = output.result_sets.as_slice() else {
            return Err(format!(
                "the catalog query gave {} results instead of 3",
                output.result_sets.len()
            ));
        };
        let first = about
            .rows
            .first()
            .ok_or("the catalog query gave no version")?;
        let text = |name: &str| {
            about
                .cell(first, name)
                .and_then(Cell::as_text)
                .unwrap_or_default()
                .to_string()
        };
        Ok(Startup {
            version: text("version"),
            database_name: text("database_name"),
            catalog: Catalog {
                relations: relations_from(relations),
                foreign_keys: foreign_keys_from(foreign_keys),
            },
        })
    }
}

fn relations_from(result_set: &ResultSet) -> Vec<Relation> {
    result_set
        .rows
        .iter()
        .map(|row| {
            let text = |name: &str| {
                result_set
                    .cell(row, name)
                    .and_then(Cell::as_text)
                    .map(str::to_string)
            };
            let number = |name: &str| result_set.cell(row, name).and_then(Cell::as_unsigned);
            Relation {
                name: RelationName {
                    schema: text("schema_name").unwrap_or_default(),
                    name: text("relation_name").unwrap_or_default(),
                },
                kind: if text("kind").as_deref() == Some("view") {
                    RelationKind::View
                } else {
                    RelationKind::Table
                },
                estimated_rows: number("estimated_size"),
                column_count: number("column_count").unwrap_or_default(),
                definition: text("sql"),
                comment: text("comment").filter(|comment| !comment.is_empty()),
            }
        })
        .collect()
}

/// The foreign keys of `duckdb_constraints()`. DuckDB has none across
/// schemas, so the referenced table is in the schema of the referencing one.
fn foreign_keys_from(result_set: &ResultSet) -> Vec<ForeignKey> {
    result_set
        .rows
        .iter()
        .filter_map(|row| {
            let text = |name: &str| {
                result_set
                    .cell(row, name)
                    .and_then(Cell::as_text)
                    .map(str::to_string)
            };
            let schema = text("schema_name")?;
            let key = ForeignKey {
                relation: RelationName {
                    schema: schema.clone(),
                    name: text("table_name")?,
                },
                columns: names(result_set.cell(row, "constraint_column_names")),
                referenced: RelationName {
                    schema,
                    name: text("referenced_table")?,
                },
                referenced_columns: names(result_set.cell(row, "referenced_column_names")),
            };
            let paired =
                !key.columns.is_empty() && key.columns.len() == key.referenced_columns.len();
            paired.then_some(key)
        })
        .collect()
}

/// The names a list of the catalog holds.
fn names(cell: Option<&Cell>) -> Vec<String> {
    match cell {
        Some(Cell::Nested(serde_json::Value::Array(names))) => names
            .iter()
            .filter_map(|name| name.as_str().map(str::to_string))
            .collect(),
        _ => Vec::new(),
    }
}

impl Catalog {
    /// Where the relation called `name` is among the relations.
    pub fn position(&self, name: &RelationName) -> Option<usize> {
        self.relations
            .iter()
            .position(|relation| relation.name == *name)
    }

    /// The foreign keys of `name`: the tables it references.
    pub fn references(&self, name: &RelationName) -> Vec<&ForeignKey> {
        self.foreign_keys
            .iter()
            .filter(|key| key.relation == *name)
            .collect()
    }

    /// The foreign keys that point to `name`: the tables referencing it.
    pub fn referenced_by(&self, name: &RelationName) -> Vec<&ForeignKey> {
        self.foreign_keys
            .iter()
            .filter(|key| key.referenced == *name)
            .collect()
    }

    /// The number of distinct schemas.
    pub fn schema_count(&self) -> usize {
        let mut schemas: Vec<&str> = self
            .relations
            .iter()
            .map(|relation| relation.name.schema.as_str())
            .collect();
        schemas.dedup();
        schemas.len()
    }
}

/// A column of a relation.
#[derive(Debug, Clone, PartialEq)]
pub struct Column {
    pub name: String,
    pub data_type: String,
    pub nullable: bool,
    pub default: Option<String>,
    pub comment: Option<String>,
}

/// A constraint: `PRIMARY KEY(id)`, `CHECK((x > 0))`, …
#[derive(Debug, Clone, PartialEq)]
pub struct Constraint {
    pub kind: String,
    pub text: String,
    pub columns: Vec<String>,
}

/// An index created on a table.
#[derive(Debug, Clone, PartialEq)]
pub struct Index {
    pub name: String,
    pub unique: bool,
    pub definition: Option<String>,
}

/// The structure of one relation.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct RelationDetails {
    pub columns: Vec<Column>,
    pub constraints: Vec<Constraint>,
    pub indexes: Vec<Index>,
}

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

impl RelationDetails {
    pub fn from_output(output: &QueryOutput) -> Result<RelationDetails, String> {
        let [columns, constraints, indexes] = output.result_sets.as_slice() else {
            return Err(format!(
                "the details query gave {} results instead of 3",
                output.result_sets.len()
            ));
        };
        let text = |set: &ResultSet, row: &[Cell], name: &str| {
            set.cell(row, name)
                .and_then(Cell::as_text)
                .map(str::to_string)
        };
        Ok(RelationDetails {
            columns: columns
                .rows
                .iter()
                .map(|row| Column {
                    name: text(columns, row, "column_name").unwrap_or_default(),
                    data_type: text(columns, row, "data_type").unwrap_or_default(),
                    nullable: columns
                        .cell(row, "is_nullable")
                        .and_then(Cell::as_boolean)
                        .unwrap_or(true),
                    default: text(columns, row, "column_default"),
                    comment: text(columns, row, "comment").filter(|comment| !comment.is_empty()),
                })
                .collect(),
            constraints: constraints
                .rows
                .iter()
                .map(|row| Constraint {
                    kind: text(constraints, row, "constraint_type").unwrap_or_default(),
                    text: text(constraints, row, "constraint_text").unwrap_or_default(),
                    columns: names(constraints.cell(row, "constraint_column_names")),
                })
                .collect(),
            indexes: indexes
                .rows
                .iter()
                .map(|row| Index {
                    name: text(indexes, row, "index_name").unwrap_or_default(),
                    unique: indexes
                        .cell(row, "is_unique")
                        .and_then(Cell::as_boolean)
                        .unwrap_or(false),
                    definition: text(indexes, row, "sql"),
                })
                .collect(),
        })
    }

    pub fn column(&self, name: &str) -> Option<&Column> {
        self.columns.iter().find(|column| column.name == name)
    }

    /// Whether `column` is part of the primary key.
    pub fn is_primary_key(&self, column: &str) -> bool {
        self.is_constrained(column, "PRIMARY KEY")
    }

    /// Whether `column` is part of a foreign key.
    pub fn is_foreign_key(&self, column: &str) -> bool {
        self.is_constrained(column, "FOREIGN KEY")
    }

    fn is_constrained(&self, column: &str, kind: &str) -> bool {
        self.constraints.iter().any(|constraint| {
            constraint.kind == kind && constraint.columns.iter().any(|name| name == column)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::query_output::parse_output;

    #[test]
    fn startup_reads_the_version_and_the_relations() {
        let output = parse_output(
            "[{\"version\":\"v1.5.3\",\"database_name\":\"shop\"}]\n\
             [{\"schema_name\":\"main\",\"relation_name\":\"orders\",\"kind\":\"table\",\"estimated_size\":1234,\"column_count\":12,\"sql\":\"CREATE TABLE orders(id INTEGER);\",\"comment\":null},\n\
             {\"schema_name\":\"main\",\"relation_name\":\"recent_orders\",\"kind\":\"view\",\"estimated_size\":null,\"column_count\":2,\"sql\":\"CREATE VIEW recent_orders AS SELECT 1;\",\"comment\":\"\"}]\n\
             [{\"schema_name\":\"main\",\"table_name\":\"orders\",\"constraint_column_names\":[\"customer\"],\"referenced_table\":\"customers\",\"referenced_column_names\":[\"id\"]},\n\
             {\"schema_name\":\"main\",\"table_name\":\"old\",\"constraint_column_names\":[\"customer\"]}]\n",
        )
        .unwrap();
        let startup = Startup::from_output(&output).unwrap();
        assert_eq!(startup.version, "v1.5.3");
        assert_eq!(startup.database_name, "shop");
        let relations = &startup.catalog.relations;
        assert_eq!(relations.len(), 2);
        assert_eq!(relations[0].kind, RelationKind::Table);
        assert_eq!(relations[0].estimated_rows, Some(1234));
        assert_eq!(relations[1].kind, RelationKind::View);
        assert_eq!(relations[1].estimated_rows, None);
        assert_eq!(relations[1].comment, None);
        assert_eq!(startup.catalog.schema_count(), 1);
        let orders = &relations[0].name;
        let references = startup.catalog.references(orders);
        assert_eq!(references.len(), 1);
        assert_eq!(references[0].referenced.display(), "main.customers");
        assert_eq!(
            startup.catalog.referenced_by(&references[0].referenced),
            references
        );
        assert_eq!(
            startup.catalog.foreign_keys.len(),
            1,
            "a key without its referenced table is left out"
        );
    }

    #[test]
    fn details_read_columns_constraints_and_indexes() {
        let output = parse_output(
            "[{\"column_name\":\"id\",\"data_type\":\"INTEGER\",\"is_nullable\":false,\"column_default\":null,\"comment\":null},\n\
             {\"column_name\":\"name\",\"data_type\":\"VARCHAR\",\"is_nullable\":true,\"column_default\":\"'x'\",\"comment\":\"the name\"}]\n\
             [{\"constraint_type\":\"PRIMARY KEY\",\"constraint_text\":\"PRIMARY KEY(id)\",\"constraint_column_names\":[\"id\"]}]\n\
             []\n",
        )
        .unwrap();
        let details = RelationDetails::from_output(&output).unwrap();
        assert_eq!(details.columns.len(), 2);
        assert!(!details.columns[0].nullable);
        assert_eq!(details.columns[1].default.as_deref(), Some("'x'"));
        assert_eq!(details.columns[1].comment.as_deref(), Some("the name"));
        assert!(details.is_primary_key("id"));
        assert!(!details.is_primary_key("name"));
        assert!(details.indexes.is_empty());
    }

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
