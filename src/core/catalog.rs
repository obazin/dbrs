//! What the database holds: its schemas, tables and views, and for one of
//! them its columns, constraints and indexes. Each engine writes the
//! statements that read them, with results of the shape read here.

use super::query_output::{Cell, QueryOutput, ResultSet};
use crate::format;

/// Where a relation is, and its name.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct RelationName {
    /// Its database, when the schema has the name of one: SQL that names the
    /// schema alone is then ambiguous.
    pub database: Option<String>,
    pub schema: String,
    pub name: String,
}

impl RelationName {
    pub fn new(schema: impl Into<String>, name: impl Into<String>) -> RelationName {
        RelationName {
            database: None,
            schema: schema.into(),
            name: name.into(),
        }
    }

    /// `schema.name`, as a person reads it: unquoted, what does not show
    /// marked.
    pub fn display(&self) -> String {
        format!(
            "{}.{}",
            format::name(&self.schema),
            format::name(&self.name)
        )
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

/// How many rows a relation has, without counting them all.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowEstimate {
    About(u64),
    /// The count stopped there.
    MoreThan(u64),
}

/// A table or a view.
#[derive(Debug, Clone, PartialEq)]
pub struct Relation {
    pub name: RelationName,
    pub kind: RelationKind,
    /// The engine's estimate; a view has none.
    pub estimated_rows: Option<RowEstimate>,
    pub column_count: u64,
    /// The names of its columns, when the catalog gives them at start.
    pub columns: Vec<String>,
    /// The name each of its rows has a place under (`rowid`), if they have one.
    pub row_identifier: Option<String>,
    /// The `CREATE` statement the database keeps for it.
    pub definition: Option<String>,
    pub comment: Option<String>,
}

impl Relation {
    /// A relation of which only the name and the kind are known.
    pub fn new(name: RelationName, kind: RelationKind) -> Relation {
        Relation {
            name,
            kind,
            estimated_rows: None,
            column_count: 0,
            columns: Vec::new(),
            row_identifier: None,
            definition: None,
            comment: None,
        }
    }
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

/// The facts the explorer starts from.
#[derive(Debug, Clone, PartialEq)]
pub struct Startup {
    pub version: String,
    pub database_name: String,
    pub catalog: Catalog,
}

impl Startup {
    /// Reads three results: the version and the database's name; the
    /// relations; the foreign keys.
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
                relations: relations_from(relations)?,
                foreign_keys: foreign_keys_from(foreign_keys)?,
            },
        })
    }
}

fn relations_from(result_set: &ResultSet) -> Result<Vec<Relation>, String> {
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
            Ok(Relation {
                name: RelationName::new(
                    text("schema_name").unwrap_or_default(),
                    text("relation_name").unwrap_or_default(),
                ),
                kind: if text("kind").as_deref() == Some("view") {
                    RelationKind::View
                } else {
                    RelationKind::Table
                },
                estimated_rows: number("estimated_size").map(RowEstimate::About),
                column_count: number("column_count").unwrap_or_default(),
                columns: names(result_set.cell(row, "columns"))?
                    .into_iter()
                    .flatten()
                    .collect(),
                row_identifier: text("row_identifier"),
                definition: text("sql"),
                comment: text("comment").filter(|comment| !comment.is_empty()),
            })
        })
        .collect()
}

/// The foreign keys. No engine has one across schemas, so the referenced
/// table is in the schema of the referencing one.
fn foreign_keys_from(result_set: &ResultSet) -> Result<Vec<ForeignKey>, String> {
    let mut keys = Vec::new();
    for row in &result_set.rows {
        let text = |name: &str| {
            result_set
                .cell(row, name)
                .and_then(Cell::as_text)
                .map(str::to_string)
        };
        let (Some(schema), Some(table), Some(referenced)) = (
            text("schema_name"),
            text("table_name"),
            text("referenced_table"),
        ) else {
            continue;
        };
        let columns = names(result_set.cell(row, "constraint_column_names"))?;
        let referenced_columns = names(result_set.cell(row, "referenced_column_names"))?;
        // The names pair by their places: with one missing, the key is left out.
        let whole = |names: Vec<Option<String>>| names.into_iter().collect::<Option<Vec<_>>>();
        let (Some(columns), Some(referenced_columns)) = (whole(columns), whole(referenced_columns))
        else {
            continue;
        };
        if !columns.is_empty() && columns.len() == referenced_columns.len() {
            keys.push(ForeignKey {
                relation: RelationName::new(schema.clone(), table),
                columns,
                referenced: RelationName::new(schema, referenced),
                referenced_columns,
            });
        }
    }
    Ok(keys)
}

/// The names a list of the catalog holds, null for a column that is gone: none
/// where there is no list, and an error where something else stands in for it.
fn names(cell: Option<&Cell>) -> Result<Vec<Option<String>>, String> {
    let list = match cell {
        None | Some(Cell::Null) => return Ok(Vec::new()),
        Some(Cell::Nested(list)) => serde_json::from_str(list).ok(),
        Some(_) => None,
    };
    list.ok_or_else(|| "the catalog query gave no list of names where one belongs".to_string())
}

impl Catalog {
    /// The names of the relations, and those of the foreign keys.
    pub fn names_mut(&mut self) -> impl Iterator<Item = &mut RelationName> {
        let relations = self.relations.iter_mut().map(|relation| &mut relation.name);
        let keys = self.foreign_keys.iter_mut();
        relations.chain(keys.flat_map(|key| [&mut key.relation, &mut key.referenced]))
    }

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
    /// Its type holds numbers, which read right-aligned.
    pub numeric: bool,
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

impl Index {
    pub fn kind(&self) -> &'static str {
        if self.unique { "unique index" } else { "index" }
    }
}

/// What runs when a table's rows change.
#[derive(Debug, Clone, PartialEq)]
pub struct Trigger {
    pub name: String,
    pub definition: Option<String>,
}

/// The structure of one relation.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct RelationDetails {
    pub columns: Vec<Column>,
    pub constraints: Vec<Constraint>,
    pub indexes: Vec<Index>,
    pub triggers: Vec<Trigger>,
}

impl RelationDetails {
    /// Reads three results: the columns; the constraints other than
    /// `NOT NULL`, which shows on the columns; the indexes; and, from an
    /// engine that has some, the triggers.
    pub fn from_output(
        output: &QueryOutput,
        is_numeric_type: fn(&str) -> bool,
    ) -> Result<RelationDetails, String> {
        let [columns, constraints, indexes, rest @ ..] = output.result_sets.as_slice() else {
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
                .map(|row| {
                    let data_type = text(columns, row, "data_type").unwrap_or_default();
                    Column {
                        name: text(columns, row, "column_name").unwrap_or_default(),
                        numeric: is_numeric_type(&data_type),
                        data_type,
                        nullable: columns
                            .cell(row, "is_nullable")
                            .and_then(Cell::as_boolean)
                            .unwrap_or(true),
                        default: text(columns, row, "column_default"),
                        comment: text(columns, row, "comment")
                            .filter(|comment| !comment.is_empty()),
                    }
                })
                .collect(),
            constraints: constraints
                .rows
                .iter()
                .map(|row| {
                    Ok(Constraint {
                        kind: text(constraints, row, "constraint_type").unwrap_or_default(),
                        text: text(constraints, row, "constraint_text").unwrap_or_default(),
                        columns: names(constraints.cell(row, "constraint_column_names"))?
                            .into_iter()
                            .flatten()
                            .collect(),
                    })
                })
                .collect::<Result<_, String>>()?,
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
            triggers: rest
                .iter()
                .flat_map(|triggers| triggers.rows.iter().map(move |row| (triggers, row)))
                .map(|(triggers, row)| Trigger {
                    name: text(triggers, row, "trigger_name").unwrap_or_default(),
                    definition: text(triggers, row, "sql"),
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
    use crate::core::query_output::parse_output;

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
        assert_eq!(relations[0].estimated_rows, Some(RowEstimate::About(1234)));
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
        let details =
            RelationDetails::from_output(&output, |data_type| data_type == "INTEGER").unwrap();
        assert_eq!(details.columns.len(), 2);
        assert!(!details.columns[0].nullable);
        assert!(details.columns[0].numeric && !details.columns[1].numeric);
        assert_eq!(details.columns[1].default.as_deref(), Some("'x'"));
        assert_eq!(details.columns[1].comment.as_deref(), Some("the name"));
        assert!(details.is_primary_key("id"));
        assert!(!details.is_primary_key("name"));
        assert!(details.indexes.is_empty());
    }

    /// A CLI that prints a list otherwise must not pass for a file without
    /// foreign keys.
    #[test]
    fn a_list_of_names_that_is_none_fails_the_catalog() {
        let startup = |names: &str| {
            let output = format!(
                "[{{\"version\":\"v1\",\"database_name\":\"shop\"}}]\n\
                 [{{\"schema_name\":\"main\",\"relation_name\":\"sales\",\"kind\":\"table\",\"columns\":{names}}}]\n[]\n"
            );
            Startup::from_output(&parse_output(&output).unwrap())
        };
        let read = startup("[\"id\",\"a\"]").unwrap();
        assert_eq!(read.catalog.relations[0].columns, ["id", "a"]);
        assert!(startup("null").is_ok());
        let message = startup("\"[\\\"id\\\",\\\"a\\\"]\"").unwrap_err();
        assert!(message.contains("list of names"), "{message}");
    }

    /// Without the null, `b` would pair with the column of another.
    #[test]
    fn a_foreign_key_that_misses_a_name_is_left_out() {
        let output = "[{\"version\":\"v1\",\"database_name\":\"shop\"}]\n[]\n\
             [{\"schema_name\":\"main\",\"table_name\":\"sales\",\"constraint_column_names\":[\"a\",null,\"b\"],\"referenced_table\":\"shops\",\"referenced_column_names\":[\"x\",\"y\",null]}]\n";
        let startup = Startup::from_output(&parse_output(output).unwrap()).unwrap();
        assert!(startup.catalog.foreign_keys.is_empty());
    }
}
