//! SQLite's catalog, read from its schema table and its `pragma_…` functions.
//!
//! The CLI prints nothing at all for a statement without rows, so a run of
//! several would not say which of them answered. Each statement here is one,
//! whose rows are a `part` and an `entry`, a JSON object: `parts` sorts them
//! back into the results the other engines give.
//!
//! SQLite's own tables (`sqlite_…`) and those a virtual table keeps its data
//! in are left out.
//!
//! An aggregate takes its rows in any order: a list of columns is gathered from
//! a subquery that sorts them. `json` then says that it is a list: from 3.54.1
//! on, SQLite takes what a subquery gives for a text.

use serde_json::{Map, Value};

use super::statements::{refusal, uses_file_system};
use crate::core::catalog::Startup;
use crate::core::catalog::{Catalog, RelationDetails, RelationKind, RelationName, RowEstimate};
use crate::core::query_output::{Cell, QueryOutput, ResultSet};
use crate::core::sql::{qualified_name, quote_literal};

/// What the explorer reads once, at start: SQLite's version, the relations and
/// the foreign keys. A key can leave out the columns it references, which are
/// then the primary key when it has as many, and names a table and columns in
/// any letter case.
///
/// The functions are named in `temp`, which holds nothing of the file's: a table
/// of the file that has the name of one would stand in for it otherwise.
///
/// Only a table's columns are read: asking for those of a view fails when what
/// it selects from is gone, and with it the whole statement.
pub const STARTUP_STATEMENT: &str = "\
WITH relations AS MATERIALIZED (
  SELECT name, type, ncol, wr FROM temp.pragma_table_list
  WHERE schema = 'main' AND type <> 'shadow' AND name NOT LIKE 'sqlite\\_%' ESCAPE '\\'
), table_columns AS MATERIALIZED (
  SELECT relations.name AS table_name, info.cid, info.name, info.pk
  FROM relations, temp.pragma_table_xinfo(relations.name, 'main') AS info
  WHERE relations.type = 'table' AND info.hidden <> 1
), keys AS MATERIALIZED (
  SELECT relations.name AS table_name, list.*, count(*) OVER (PARTITION BY relations.name, list.id) AS size
  FROM relations, temp.pragma_foreign_key_list(relations.name, 'main') AS list
  WHERE relations.type = 'table'
), key_columns AS MATERIALIZED (
  SELECT key.table_name, referenced.name AS referenced_table, key.id, key.seq, key.\"from\" AS column_name, CASE
    WHEN key.\"to\" IS NOT NULL THEN (
      SELECT name FROM table_columns WHERE table_name = referenced.name AND name = key.\"to\" COLLATE NOCASE
    )
    WHEN (SELECT max(pk) FROM table_columns WHERE table_name = referenced.name) = key.size
    THEN (SELECT name FROM table_columns WHERE table_name = referenced.name AND pk = key.seq + 1)
  END AS referenced_column
  FROM keys AS key JOIN relations AS referenced ON referenced.name = key.\"table\" COLLATE NOCASE
)
SELECT 'about' AS part, json_object('version', sqlite_version(), 'database_name', 'main') AS entry
UNION ALL
SELECT 'relation', json_object(
  'schema_name', 'main',
  'relation_name', name,
  'kind', iif(type = 'view', 'view', 'table'),
  'column_count', ncol,
  'columns', json((
    SELECT json_group_array(name) FROM (SELECT name FROM table_columns WHERE table_name = relations.name ORDER BY cid)
  )),
  'row_identifier', CASE WHEN type = 'view' OR wr THEN NULL ELSE (
    SELECT alias FROM (SELECT 1 AS place, 'rowid' AS alias UNION ALL SELECT 2, '_rowid_' UNION ALL SELECT 3, 'oid')
    WHERE NOT EXISTS (SELECT 1 FROM table_columns WHERE table_name = relations.name AND name = alias COLLATE NOCASE)
    ORDER BY place LIMIT 1
  ) END,
  'sql', (SELECT sql FROM sqlite_schema WHERE type IN ('table', 'view') AND name = relations.name)
) FROM relations
UNION ALL
SELECT 'foreign_key', json_object(
  'schema_name', 'main',
  'table_name', keys.table_name,
  'constraint_column_names', json((SELECT json_group_array(column_name) FROM (
    SELECT column_name FROM key_columns AS part WHERE part.table_name = keys.table_name AND part.id = keys.id ORDER BY seq
  ))),
  'referenced_table', keys.referenced_table,
  'referenced_column_names', json((SELECT json_group_array(referenced_column) FROM (
    SELECT referenced_column FROM key_columns AS part WHERE part.table_name = keys.table_name AND part.id = keys.id ORDER BY seq
  )))
) FROM (
  SELECT DISTINCT table_name, id, referenced_table FROM key_columns ORDER BY table_name COLLATE NOCASE, table_name, id
) AS keys
UNION ALL
SELECT 'file_system', json_object('name', CAST(name AS TEXT), 'sql', CAST(sql AS TEXT))
FROM sqlite_schema WHERE CAST(sql AS TEXT) LIKE '%fsdir%' OR CAST(sql AS TEXT) LIKE '%zipfile%'";

/// Refuses a file that holds a virtual table whose definition mentions `fsdir`
/// or `zipfile`: reading it can read another file, one the opened file chooses,
/// whatever its name says.
pub fn read_startup(output: &QueryOutput) -> Result<Startup, String> {
    let mut output = parts(output, &["about", "relation", "foreign_key", "file_system"])?;
    let suspects = output.result_sets.pop().unwrap_or_default();
    for row in &suspects.rows {
        let text = |name| suspects.cell(row, name).and_then(Cell::as_text);
        if text("sql").is_some_and(uses_file_system) {
            let name = text("name").unwrap_or_default();
            return Err(format!(
                "the table {name} of this file reads another file: dbrs does not open it"
            ));
        }
    }
    let mut startup = Startup::from_output(&output)?;
    startup.catalog.relations.sort_by_cached_key(|relation| {
        let name = relation.name.name.clone();
        (
            relation.kind == RelationKind::View,
            name.to_lowercase(),
            name,
        )
    });
    Ok(startup)
}

/// The columns, constraints, indexes and triggers of a relation. SQLite keeps
/// the `CHECK` constraints in the `CREATE` statement only, which shows below.
///
/// A foreign key that names no column references the primary key, looked up in
/// tables only: asking for the columns of a broken view fails the statement.
pub fn details_statement(relation: &RelationName) -> String {
    let name = quote_literal(&relation.name);
    format!(
        "\
WITH columns AS MATERIALIZED (
  SELECT cid, name, type, \"notnull\" AS required, dflt_value, pk FROM temp.pragma_table_xinfo({name}, 'main') WHERE hidden <> 1
), key AS MATERIALIZED (
  SELECT count(*) AS size, max(type) COLLATE NOCASE = 'INTEGER' AS of_integer,
    (SELECT wr FROM temp.pragma_table_list({name}) WHERE schema = 'main') AS without_rowid
  FROM columns WHERE pk > 0
), indexes AS MATERIALIZED (
  SELECT seq, name, \"unique\" AS is_unique, origin FROM temp.pragma_index_list({name}, 'main')
), index_columns AS MATERIALIZED (
  SELECT indexes.name AS index_name, info.seqno, info.name
  FROM indexes, temp.pragma_index_info(indexes.name, 'main') AS info
  WHERE indexes.origin = 'u'
), primary_columns AS MATERIALIZED (
  SELECT tables.id, info.pk, info.name, count(*) OVER (PARTITION BY tables.id) AS size
  FROM (
    SELECT key.id, list.name FROM temp.pragma_foreign_key_list({name}, 'main') AS key
    JOIN temp.pragma_table_list AS list ON list.name = key.\"table\" COLLATE NOCASE
    WHERE key.seq = 0 AND list.schema = 'main' AND list.type IN ('table', 'shadow')
  ) AS tables, temp.pragma_table_xinfo(tables.name, 'main') AS info
  WHERE info.pk > 0
), key_columns AS MATERIALIZED (
  SELECT key.id, key.seq, coalesce((
    SELECT name FROM temp.pragma_table_list WHERE schema = 'main' AND name = key.\"table\" COLLATE NOCASE
  ), key.\"table\") AS referenced, key.\"from\" AS name, key.on_update, key.on_delete, coalesce(key.\"to\", (
    SELECT name FROM primary_columns WHERE id = key.id AND pk = key.seq + 1 AND size = key.size
  )) AS referenced_name
  FROM (SELECT *, count(*) OVER (PARTITION BY id) AS size FROM temp.pragma_foreign_key_list({name}, 'main')) AS key
)
SELECT 'column' AS part, json_object(
  'column_name', name,
  'data_type', type,
  'is_nullable', json(iif(required OR (pk > 0 AND (without_rowid OR (size = 1 AND of_integer))), 'false', 'true')),
  'column_default', dflt_value
) AS entry FROM columns, key
UNION ALL
SELECT 'constraint', json_object(
  'constraint_type', 'PRIMARY KEY',
  'constraint_text', 'PRIMARY KEY(' || group_concat(name, ', ') || ')',
  'constraint_column_names', json_group_array(name)
) FROM (SELECT name FROM columns WHERE pk > 0 ORDER BY pk) HAVING count(*) > 0
UNION ALL
SELECT 'constraint', json_object(
  'constraint_type', 'UNIQUE',
  'constraint_text', 'UNIQUE(' || group_concat(name, ', ') || ')',
  'constraint_column_names', json_group_array(name)
) FROM (SELECT index_name, name FROM index_columns ORDER BY index_name, seqno) GROUP BY index_name
UNION ALL
SELECT 'constraint', json_object(
  'constraint_type', 'FOREIGN KEY',
  'constraint_text', 'FOREIGN KEY(' || group_concat(name, ', ') || ') REFERENCES ' || referenced
    || iif(count(referenced_name) = count(*), '(' || group_concat(referenced_name, ', ') || ')', '')
    || iif(on_update = 'NO ACTION', '', ' ON UPDATE ' || on_update)
    || iif(on_delete = 'NO ACTION', '', ' ON DELETE ' || on_delete),
  'constraint_column_names', json_group_array(name)
) FROM (SELECT * FROM key_columns ORDER BY id, seq) GROUP BY id
UNION ALL
SELECT 'index', json_object(
  'index_name', indexes.name,
  'is_unique', json(iif(is_unique, 'true', 'false')),
  'sql', kept.sql
) FROM indexes JOIN sqlite_schema AS kept ON kept.type = 'index' AND kept.name = indexes.name WHERE origin = 'c'
UNION ALL
SELECT 'trigger', json_object('trigger_name', name, 'sql', sql)
FROM sqlite_schema WHERE type = 'trigger' AND tbl_name = {name} COLLATE NOCASE"
    )
}

pub fn read_details(output: &QueryOutput) -> Result<RelationDetails, String> {
    let output = parts(output, &["column", "constraint", "index", "trigger"])?;
    RelationDetails::from_output(&output, is_numeric_type)
}

/// Whether a column declared `data_type` keeps numbers, by SQLite's own rules:
/// a type is any text, and what it contains decides.
fn is_numeric_type(data_type: &str) -> bool {
    let data_type = data_type.to_uppercase();
    let contains = |words: &[&str]| words.iter().any(|word| data_type.contains(word));
    contains(&["INT"])
        || (!contains(&["CHAR", "CLOB", "TEXT", "BLOB"])
            && contains(&["REAL", "FLOA", "DOUB", "DEC", "NUM", "BOOL"]))
}

/// The rows counted of a table at start. SQLite keeps no count, and reading a
/// large table whole for one would take its time.
const COUNTED_ROWS: u64 = 10_000;

/// The longest statement that counts them: it is an argument of the CLI, which
/// some systems hold to 128 KiB. The tables past it go without a count.
const LONGEST_STATEMENT: usize = 100 << 10;

/// Counts the rows of each table, up to one past `COUNTED_ROWS`.
pub fn estimates_statement(catalog: &Catalog) -> Option<String> {
    let mut statement = String::new();
    for (position, relation) in catalog.relations.iter().enumerate() {
        // Virtual tables answer in their own way, and time.
        let counted = relation.kind == RelationKind::Table && !relation.columns.is_empty();
        if !counted || refusal(&qualified_name(&relation.name)).is_some() {
            continue;
        }
        let count = format!(
            "SELECT {position} AS position, count(*) AS row_count FROM (SELECT 1 FROM {} LIMIT {});\n",
            qualified_name(&relation.name),
            COUNTED_ROWS + 1
        );
        if statement.len() + count.len() > LONGEST_STATEMENT {
            break;
        }
        statement.push_str(&count);
    }
    (!statement.is_empty()).then_some(statement)
}

pub fn read_estimates(output: &QueryOutput) -> Vec<(usize, RowEstimate)> {
    output
        .result_sets
        .iter()
        .filter_map(|set| {
            let row = set.rows.first()?;
            let number = |name| set.cell(row, name).and_then(Cell::as_unsigned);
            let position = usize::try_from(number("position")?).ok()?;
            let estimate = match number("row_count")? {
                count if count > COUNTED_ROWS => RowEstimate::MoreThan(COUNTED_ROWS),
                count => RowEstimate::About(count),
            };
            Some((position, estimate))
        })
        .collect()
}

/// The entries of `output` as one result for each of `names`, in that order.
fn parts(output: &QueryOutput, names: &[&str]) -> Result<QueryOutput, String> {
    let mut results = vec![ResultSet::default(); names.len()];
    let entries = output.last().ok_or("the catalog query gave no rows")?;
    for row in &entries.rows {
        let text = |name| entries.cell(row, name).and_then(Cell::as_text);
        let (Some(part), Some(entry)) = (text("part"), text("entry")) else {
            return Err("a row of the catalog query has no part or entry".to_string());
        };
        let position = names
            .iter()
            .position(|name| *name == part)
            .ok_or_else(|| format!("the catalog query gave an unknown part, {part}"))?;
        let entry: Map<String, Value> = serde_json::from_str(entry)
            .map_err(|error| format!("cannot read the catalog: {error}"))?;
        let result = &mut results[position];
        if result.columns.is_empty() {
            result.columns = entry.keys().cloned().collect();
        }
        let cells = entry.into_iter().map(|(_, value)| Cell::from_value(value));
        result.rows.push(cells.collect());
    }
    Ok(QueryOutput {
        result_sets: results,
        truncated: false,
        oversized: false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::catalog::Relation;
    use crate::core::query_output::parse_output;

    #[test]
    fn a_type_holds_numbers_by_what_it_contains() {
        for data_type in [
            "int",
            "UNSIGNED BIG INT",
            "DOUBLE PRECISION",
            "decimal(10,5)",
            "Boolean",
        ] {
            assert!(is_numeric_type(data_type), "{data_type}");
        }
        for data_type in ["", "TEXT", "varchar(20)", "BLOB", "DATETIME", "JSON"] {
            assert!(!is_numeric_type(data_type), "{data_type}");
        }
    }

    #[test]
    fn a_part_without_entries_is_an_empty_result() {
        let output =
            parse_output("[{\"part\":\"b\",\"entry\":\"{\\\"x\\\":1,\\\"y\\\":[2]}\"}]\n").unwrap();
        let results = parts(&output, &["a", "b"]).unwrap().result_sets;
        assert!(results[0].rows.is_empty());
        assert_eq!(results[1].columns, ["x", "y"]);
        assert!(parts(&output, &["a"]).unwrap_err().contains("unknown part"));
        assert!(parts(&QueryOutput::default(), &["a"]).is_err());
    }

    #[test]
    fn names_are_quoted_and_those_that_reach_files_are_not_counted() {
        let relation = |name: &str, columns: &[&str]| Relation {
            columns: columns.iter().map(ToString::to_string).collect(),
            ..Relation::new(
                RelationName {
                    schema: "main".into(),
                    name: name.into(),
                },
                RelationKind::Table,
            )
        };
        let catalog = Catalog {
            relations: vec![
                relation("fsdir", &["id"]),
                relation("a\"b", &["id"]),
                relation("virtual", &[]),
            ],
            ..Catalog::default()
        };
        let statement = estimates_statement(&catalog).unwrap();
        assert_eq!(statement.lines().count(), 1);
        assert!(statement.contains("SELECT 1 AS position"));
        assert!(statement.contains("\"main\".\"a\"\"b\""));
        assert_eq!(estimates_statement(&Catalog::default()), None);
        let details = details_statement(&RelationName {
            schema: "main".into(),
            name: "it's".into(),
        });
        assert!(details.contains("temp.pragma_table_xinfo('it''s', 'main')"));
    }
}
