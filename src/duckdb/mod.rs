//! DuckDB. Each query is a run of
//! `duckdb -bail -readonly -no-init -json <file> -cmd "$LOCK" -cmd .safe_mode -c <sql>`:
//!
//! - `-readonly` opens the file read-only, so a statement that writes fails;
//! - `-no-init` skips `~/.duckdbrc`, which could change the output format;
//! - `$LOCK` and `.safe_mode` take the file system and the dot commands that
//!   reach outside away before the query runs ([`lock`]), and `-bail` stops a
//!   run that could not be locked.
//!
//! An encrypted file is opened another way, and locked the same ([`encryption`]).

pub mod catalog;
pub mod encryption;
pub mod lock;
pub mod plan;
pub mod statements;

use std::ffi::OsString;
use std::path::Path;

pub use catalog::SUMMARIZE_FUNCTIONS;
pub use encryption::{is_duckdb_file, is_encrypted, is_wrong_password};

use crate::core::catalog::{Relation, RelationDetails, RelationName, Startup};
use crate::core::engine::Engine;
use crate::core::password::Password;
use crate::core::plan::Plan;
use crate::core::query_output::{Cell, Notation, OutputParser, QueryOutput};
use crate::core::sql::browse::{Browse, EngineFunctions, Operator, count_statement};
use crate::core::version::Version;

/// The engine of `.duckdb` files.
#[derive(Debug)]
pub struct Duckdb;

const NOTATION: Notation = Notation::plain("duckdb");

/// The oldest duckdb dbrs runs. Up to 1.5.0 it does not know `-no-init`; 1.5.0
/// and 1.5.1 print `[{]` for a result without rows, and with 1.5.2 they print
/// booleans as texts, by which every column would seem to take nulls.
const OLDEST_VERSION: Version = Version(1, 5, 3);

/// Called in `system`: a macro of the file could stand in for them otherwise.
const FUNCTIONS: EngineFunctions = EngineFunctions {
    count: "system.main.count(*)",
    like_in_any_case: Some("system.main.\"~~*\""),
};

impl Engine for Duckdb {
    fn name(&self) -> &'static str {
        "DuckDB"
    }

    fn program(&self) -> &'static str {
        NOTATION.program
    }

    fn option(&self) -> &'static str {
        "--duckdb"
    }

    /// Without `-init`, the CLI runs `~/.duckdbrc` first; not every version
    /// knows `-no-init`.
    fn version_arguments(&self) -> Vec<OsString> {
        ["-init", "/dev/null", "-version"]
            .map(OsString::from)
            .to_vec()
    }

    fn oldest_version(&self) -> Version {
        OLDEST_VERSION
    }

    fn arguments(&self, database: &Path, password: Option<&Password>, sql: &str) -> Vec<OsString> {
        if password.is_some() {
            return encryption::arguments(sql);
        }
        let mut arguments: Vec<OsString> = ["-bail", "-readonly", "-no-init", "-json"]
            .map(OsString::from)
            .to_vec();
        arguments.push(database.into());
        arguments.extend(lock::locked_query(sql));
        arguments
    }

    fn unlock_statements(&self, database: &Path, password: &Password) -> Option<String> {
        Some(encryption::unlock_statements(database, password))
    }

    fn notation(&self) -> Notation {
        NOTATION
    }

    fn message(&self, printed: &str) -> String {
        let message = lock::without_notices(printed);
        if let Some(refusal) = encryption::cipher_refusal(message) {
            return refusal.to_string();
        }
        match lock::explanation(message) {
            Some(explanation) => format!("{message}\n\n{explanation}"),
            None => message.to_string(),
        }
    }

    fn startup_statement(&self) -> String {
        catalog::STARTUP_STATEMENT.to_string()
    }

    fn read_startup(&self, output: &QueryOutput) -> Result<Startup, String> {
        let mut startup = Startup::from_output(output)?;
        let databases = [startup.database_name.as_str(), "system", "temp"];
        for name in startup.catalog.names_mut() {
            if databases
                .iter()
                .any(|database| name.schema.eq_ignore_ascii_case(database))
            {
                name.database = Some(startup.database_name.clone());
            }
        }
        Ok(startup)
    }

    fn details_statement(&self, relation: &RelationName) -> String {
        catalog::details_statement(relation)
    }

    fn read_details(&self, output: &QueryOutput) -> Result<RelationDetails, String> {
        RelationDetails::from_output(output, is_numeric_type)
    }

    /// Ties go by a row's place in its table or, without a name for it, by
    /// every column.
    fn page_statement(
        &self,
        browse: &Browse,
        relation: &Relation,
        limit: usize,
        offset: usize,
    ) -> String {
        let tie_break = relation.row_identifier.as_deref().unwrap_or("COLUMNS(*)");
        browse.page_statement(FUNCTIONS, tie_break, limit, offset)
    }

    fn count_statement(&self, browses: &[Browse]) -> String {
        count_statement(browses, FUNCTIONS)
    }

    fn summary_statement(
        &self,
        relation: &RelationName,
        _details: Option<&RelationDetails>,
    ) -> Result<String, String> {
        Ok(catalog::summary_statement(relation))
    }

    fn summary_heading(&self) -> &'static str {
        "SUMMARIZE"
    }

    fn plan_arguments(
        &self,
        database: &Path,
        password: Option<&Password>,
        sql: &str,
        analyze: bool,
    ) -> Vec<OsString> {
        self.arguments(database, password, &plan::explain_statement(sql, analyze))
    }

    /// The CLI prints a plan as one JSON document, whatever its output format.
    fn plan_parser(&self) -> OutputParser {
        OutputParser::document(NOTATION)
    }

    fn read_plan(&self, output: &QueryOutput) -> Result<Plan, String> {
        plan::read_plan(output)
    }

    fn holds_several_statements(&self, sql: &str) -> bool {
        statements::holds_several_statements(sql)
    }

    fn operators(&self) -> &'static [Operator] {
        &[
            Operator::Equal,
            Operator::NotEqual,
            Operator::Less,
            Operator::LessOrEqual,
            Operator::Greater,
            Operator::GreaterOrEqual,
            Operator::LikeInAnyCase,
            Operator::IsNull,
            Operator::IsNotNull,
        ]
    }

    /// A number with a fraction is quoted, so that DuckDB reads it in the
    /// column's own type: a FLOAT is not equal to the decimal it is printed as.
    fn comparable(&self, cell: &Cell) -> Result<Cell, &'static str> {
        Ok(match cell {
            Cell::Number(number) if number.contains(['.', 'e', 'E']) => Cell::Text(number.clone()),
            cell => cell.clone(),
        })
    }
}

/// Whether a DuckDB type holds numbers, which read right-aligned.
fn is_numeric_type(data_type: &str) -> bool {
    let base = data_type.split('(').next().unwrap_or_default().trim();
    matches!(
        base,
        "TINYINT"
            | "SMALLINT"
            | "INTEGER"
            | "BIGINT"
            | "HUGEINT"
            | "UTINYINT"
            | "USMALLINT"
            | "UINTEGER"
            | "UBIGINT"
            | "UHUGEINT"
            | "FLOAT"
            | "DOUBLE"
            | "REAL"
            | "DECIMAL"
            | "NUMERIC"
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::catalog::RelationKind;

    #[test]
    fn numeric_types_include_parameterised_decimals() {
        assert!(is_numeric_type("DECIMAL(10,2)"));
        assert!(is_numeric_type("BIGINT"));
        assert!(!is_numeric_type("VARCHAR"));
        assert!(!is_numeric_type("INTEGER[]"));
    }

    #[test]
    fn ties_go_by_the_row_of_a_table_and_the_columns_of_a_view() {
        let name = RelationName::new("main", "orders");
        let mut browse = Browse::relation(name.clone());
        browse.cycle_sort("status");
        let page = |kind| {
            let mut relation = Relation::new(name.clone(), kind);
            relation.row_identifier = (kind == RelationKind::Table).then(|| "rowid".to_string());
            Duckdb.page_statement(&browse, &relation, 10, 0)
        };
        let table = page(RelationKind::Table);
        assert!(table.contains("NULLS LAST, rowid\n"), "{table}");
        let view = page(RelationKind::View);
        assert!(view.contains("NULLS LAST, COLUMNS(*)\n"), "{view}");
    }
}
