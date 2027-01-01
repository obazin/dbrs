//! What sets a database engine apart: how its CLI is run without being able to
//! write, the statements that read its catalog, a page of rows, a summary or a
//! plan, and how its SQL differs. The rest of dbrs only knows this trait.

use std::ffi::OsString;
use std::fmt::Debug;
use std::path::Path;

use super::catalog::{Catalog, Relation, RelationDetails, RelationName, RowEstimate, Startup};
use super::password::Password;
use super::plan::Plan;
use super::query_output::{Cell, Notation, OutputParser, QueryOutput};
use super::sql::browse::{Browse, EngineFunctions, Operator, count_statement};
use super::sql::literal;
use super::version::Version;

pub trait Engine: Debug + Send + Sync {
    /// Its name, as a person writes it.
    fn name(&self) -> &'static str;

    /// Its CLI, as a shell finds it.
    fn program(&self) -> &'static str;

    /// The option of dbrs that names another CLI.
    fn option(&self) -> &'static str;

    // ── Running the CLI ─────────────────────────────────────────────────

    /// The CLI's arguments to print its version, open no file and run nothing
    /// of the user's.
    fn version_arguments(&self) -> Vec<OsString>;

    /// The oldest version of the CLI that does what dbrs asks of it.
    fn oldest_version(&self) -> Version;

    /// Why the CLI that `printed` its version must not be used.
    fn check_version(&self, printed: &str) -> Result<(), String> {
        let (program, oldest) = (self.program(), self.oldest_version());
        let found = match Version::read(printed) {
            Some(version) if version >= oldest => return Ok(()),
            Some(version) => format!("is version {version}"),
            None => "does not say its version".to_string(),
        };
        Err(format!(
            "the {program} CLI {found}, and dbrs needs {oldest} or later: install it, or name it with {}",
            self.option()
        ))
    }

    /// The CLI's arguments to run `sql` on `database` and print its rows as
    /// JSON. They open the file read-only and turn file system access off. With
    /// a password, which they never hold, the file is opened by
    /// [`Engine::unlock_statements`] first.
    fn arguments(&self, database: &Path, password: Option<&Password>, sql: &str) -> Vec<OsString>;

    /// What the CLI reads from its standard input to open an encrypted
    /// `database`; `None` from an engine that opens none.
    fn unlock_statements(&self, _database: &Path, _password: &Password) -> Option<String> {
        None
    }

    /// How the CLI writes what JSON has no word for.
    fn notation(&self) -> Notation;

    /// Why `sql` must not run, where the CLI's own flags would let it reach
    /// the file system.
    fn refusal(&self, _sql: &str) -> Option<String> {
        None
    }

    /// The CLI's error message, without what only makes sense in a shell.
    fn message(&self, printed: &str) -> String {
        printed.to_string()
    }

    // ── The catalog ─────────────────────────────────────────────────────

    /// Reads what the explorer needs to start.
    fn startup_statement(&self) -> String;

    fn read_startup(&self, output: &QueryOutput) -> Result<Startup, String>;

    /// Reads the structure of one relation.
    fn details_statement(&self, relation: &RelationName) -> String;

    fn read_details(&self, output: &QueryOutput) -> Result<RelationDetails, String>;

    /// Counts the relations of a catalog that comes without an estimate of
    /// their rows, up to a limit for each; `None` when there is nothing to
    /// count.
    fn estimates_statement(&self, _catalog: &Catalog) -> Option<String> {
        None
    }

    /// The position in the catalog of each relation counted, and its rows.
    fn read_estimates(&self, _output: &QueryOutput) -> Vec<(usize, RowEstimate)> {
        Vec::new()
    }

    // ── The statements behind the views ─────────────────────────────────

    /// One page of the rows of `browse`, which are those of `relation`. Rows
    /// the sorts leave equal come in the same order for every page.
    fn page_statement(
        &self,
        browse: &Browse,
        relation: &Relation,
        limit: usize,
        offset: usize,
    ) -> String;

    /// How many rows each of `browses` has: a `position` in the list and its
    /// `row_count` on each row.
    fn count_statement(&self, browses: &[Browse]) -> String {
        count_statement(browses, EngineFunctions::PLAIN)
    }

    /// The statistics of each column of a relation, or why they cannot be
    /// asked for. `details` is its structure, once read.
    fn summary_statement(
        &self,
        relation: &RelationName,
        details: Option<&RelationDetails>,
    ) -> Result<String, String>;

    /// What a summary is called, before the relation's name.
    fn summary_heading(&self) -> &'static str {
        "Summary of"
    }

    /// The CLI's arguments to give the plan of `sql`, measured by running it
    /// when `analyze` is set.
    fn plan_arguments(
        &self,
        database: &Path,
        password: Option<&Password>,
        sql: &str,
        analyze: bool,
    ) -> Vec<OsString>;

    /// What reads the output of [`Engine::plan_arguments`].
    fn plan_parser(&self) -> OutputParser;

    fn read_plan(&self, output: &QueryOutput) -> Result<Plan, String>;

    // ── Its SQL ─────────────────────────────────────────────────────────

    /// Whether `sql` holds more than one statement.
    fn holds_several_statements(&self, sql: &str) -> bool;

    /// The comparisons a filter offers.
    fn operators(&self) -> &'static [Operator];

    /// The value to compare a column with to find the rows that show `cell`,
    /// or why there is none.
    fn comparable(&self, cell: &Cell) -> Result<Cell, &'static str>;

    /// `cell` as this engine's SQL writes it, to insert it somewhere else.
    fn literal(&self, cell: &Cell) -> String {
        literal(cell)
    }
}
