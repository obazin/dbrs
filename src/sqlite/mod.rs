//! SQLite. Each query is a run of `sqlite3 -readonly -safe -init /dev/null
//! -batch -bail -json -cmd '.timeout 5000' <file> 'PRAGMA query_only = ON'
//! <sql>`:
//!
//! - `-readonly` opens the file read-only, so a statement that writes to it
//!   fails;
//! - `-safe` turns off what reaches the file system: `ATTACH`, `VACUUM INTO`,
//!   `readfile()`, `writefile()`, loading extensions, and the dot commands that
//!   do (`.shell`, `.output`, `.import`, …). It lets the `fsdir` and `zipfile`
//!   tables through, which read files, and write one: a statement that names
//!   them is not run ([`statements::refusal`]), and a file that holds a table
//!   made of one is not opened ([`catalog::read_startup`]);
//! - `query_only` refuses every write, to temporary tables too, without which
//!   no new `zipfile` table can be made. A statement that could lift it is not
//!   run either;
//! - `-init /dev/null` stands in for `~/.sqliterc`, which could change the
//!   output format;
//! - `.timeout` waits for a writer to be done instead of failing at once.
//!
//! The CLI reads an argument that starts with `-` as an option and one that
//! starts with `.` as a dot command: the SQL always starts with a space.

pub mod catalog;
pub mod plan;
pub mod statements;
pub mod summary;
pub mod values;

use std::ffi::OsString;
use std::fs::File;
use std::io::{self, Read};
use std::path::Path;

use crate::core::catalog::{
    Catalog, Relation, RelationDetails, RelationName, RowEstimate, Startup,
};
use crate::core::engine::Engine;
use crate::core::password::Password;
use crate::core::plan::Plan;
use crate::core::query_output::{Cell, Notation, OutputParser, QueryOutput};
use crate::core::sql::browse::{Browse, EngineFunctions, Operator};
use crate::core::sql::literal;

/// What the first bytes of every SQLite file say.
const FILE_HEADER: &[u8; 16] = b"SQLite format 3\0";

/// Whether the file at `path` is a SQLite database.
pub fn is_sqlite_file(path: &Path) -> io::Result<bool> {
    let mut start = Vec::new();
    File::open(path)?
        .take(FILE_HEADER.len() as u64)
        .read_to_end(&mut start)?;
    Ok(start == FILE_HEADER)
}

/// The engine of SQLite files.
#[derive(Debug)]
pub struct Sqlite;

const NOTATION: Notation = Notation {
    program: "sqlite3",
    rewrite_row: values::mark_blobs,
    read_text: values::read_text,
    any_bytes: true,
};

/// The arguments every run starts with, up to the SQL it is for.
fn read_only_arguments(database: &Path) -> Vec<OsString> {
    let mut arguments: Vec<OsString> = [
        "-readonly",
        "-safe",
        "-init",
        "/dev/null",
        "-batch",
        "-bail",
        "-json",
        "-cmd",
        ".timeout 5000",
    ]
    .map(OsString::from)
    .to_vec();
    arguments.push(database.into());
    arguments.push(sql_argument("PRAGMA query_only = ON"));
    arguments
}

/// The oldest sqlite3 dbrs runs, its major and minor numbers. Before 3.40.1,
/// `-safe` lets `writefile()` write any file, the opened one included; up to
/// 3.52, the CLI prints blobs, numbers, errors and measures in other ways.
const OLDEST_VERSION: (u32, u32) = (3, 53);

/// The major and minor numbers of `3.54.0 2026-04-09 …`.
fn version_numbers(version: &str) -> Option<(u32, u32)> {
    let mut numbers = version.split('.').map(str::parse);
    Some((numbers.next()?.ok()?, numbers.next()?.ok()?))
}

/// The most columns SQLite sorts by, unless it is built for more.
const MOST_SORTED_COLUMNS: u64 = 2000;

/// `sql` as an argument that is neither an option nor a dot command.
fn sql_argument(sql: &str) -> OsString {
    format!(" {sql}").into()
}

impl Engine for Sqlite {
    fn name(&self) -> &'static str {
        "SQLite"
    }

    fn program(&self) -> &'static str {
        NOTATION.program
    }

    fn option(&self) -> &'static str {
        "--sqlite"
    }

    fn version_arguments(&self) -> Option<Vec<OsString>> {
        Some(
            ["-batch", "-init", "/dev/null", "-version"]
                .map(OsString::from)
                .to_vec(),
        )
    }

    fn check_version(&self, printed: &str) -> Result<(), String> {
        let (major, minor) = OLDEST_VERSION;
        let (program, option) = (self.program(), self.option());
        let needed =
            format!("dbrs needs {major}.{minor} or later: install it, or name it with {option}");
        let version = printed.split_whitespace().next().unwrap_or_default();
        match version_numbers(version) {
            Some(numbers) if numbers >= OLDEST_VERSION => Ok(()),
            Some(_) => Err(format!(
                "the {program} CLI is version {version}, and {needed}"
            )),
            None => Err(format!(
                "the {program} CLI does not say its version, and {needed}"
            )),
        }
    }

    fn arguments(&self, database: &Path, _password: Option<&Password>, sql: &str) -> Vec<OsString> {
        let mut arguments = read_only_arguments(database);
        arguments.push(sql_argument(sql));
        arguments
    }

    fn notation(&self) -> Notation {
        NOTATION
    }

    fn refusal(&self, sql: &str) -> Option<String> {
        statements::refusal(sql)
    }

    /// Without `Parse error in 9th command line argument: ` or `line 0: `.
    fn message(&self, printed: &str) -> String {
        let (first, rest) = printed.split_once('\n').unwrap_or((printed, ""));
        let first = first
            .split_once(" command line argument: ")
            .filter(|(before, _)| before.contains("rror in "))
            .or_else(|| first.split_once(": ").filter(|(line, _)| *line == "line 0"))
            .map_or(first, |(_, message)| message);
        if rest.is_empty() {
            first.to_string()
        } else {
            format!("{first}\n{rest}")
        }
    }

    fn startup_statement(&self) -> String {
        catalog::STARTUP_STATEMENT.to_string()
    }

    fn read_startup(&self, output: &QueryOutput) -> Result<Startup, String> {
        catalog::read_startup(output)
    }

    fn details_statement(&self, relation: &RelationName) -> String {
        catalog::details_statement(relation)
    }

    fn read_details(&self, output: &QueryOutput) -> Result<RelationDetails, String> {
        catalog::read_details(output)
    }

    fn estimates_statement(&self, catalog: &Catalog) -> Option<String> {
        catalog::estimates_statement(catalog)
    }

    fn read_estimates(&self, output: &QueryOutput) -> Vec<(usize, RowEstimate)> {
        catalog::read_estimates(output)
    }

    /// Ties go by a row's place in its table or, without one, by every column.
    fn page_statement(
        &self,
        browse: &Browse,
        relation: &Relation,
        limit: usize,
        offset: usize,
    ) -> String {
        let tie_break = relation.row_identifier.clone().unwrap_or_else(|| {
            let columns = 1..=relation.column_count.clamp(1, MOST_SORTED_COLUMNS);
            let columns: Vec<String> = columns.map(|column| column.to_string()).collect();
            columns.join(", ")
        });
        let page = browse.page_statement(EngineFunctions::PLAIN, &tie_break, limit, offset);
        values::exact_page(page, &relation.columns)
    }

    fn summary_statement(
        &self,
        relation: &RelationName,
        details: Option<&RelationDetails>,
    ) -> Result<String, String> {
        let details = details.ok_or("the structure has to be read first")?;
        summary::summary_statement(relation, &details.columns)
    }

    fn plan_arguments(
        &self,
        database: &Path,
        _password: Option<&Password>,
        sql: &str,
        analyze: bool,
    ) -> Vec<OsString> {
        let mut arguments = read_only_arguments(database);
        arguments.extend(plan::plan_commands(sql, analyze));
        arguments
    }

    fn plan_parser(&self) -> OutputParser {
        OutputParser::text(NOTATION)
    }

    fn read_plan(&self, output: &QueryOutput) -> Result<Plan, String> {
        plan::read_plan(output)
    }

    fn holds_several_statements(&self, sql: &str) -> bool {
        statements::holds_several_statements(sql)
    }

    /// `LIKE` goes by the letters whatever their case, among those of ASCII.
    fn operators(&self) -> &'static [Operator] {
        &[
            Operator::Equal,
            Operator::NotEqual,
            Operator::Less,
            Operator::LessOrEqual,
            Operator::Greater,
            Operator::GreaterOrEqual,
            Operator::Like,
            Operator::IsNull,
            Operator::IsNotNull,
        ]
    }

    fn comparable(&self, cell: &Cell) -> Result<Cell, &'static str> {
        if cell.as_text().is_some_and(|text| text.contains('\u{FFFD}')) {
            return Err("a part of this text could not be read");
        }
        Ok(values::written_infinity(cell).unwrap_or_else(|| cell.clone()))
    }

    fn literal(&self, cell: &Cell) -> String {
        literal(values::written_infinity(cell).as_ref().unwrap_or(cell))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_message_loses_what_only_a_shell_explains() {
        let message = |printed: &str| Sqlite.message(printed);
        assert_eq!(
            message(
                "Parse error in 11th command line argument: near \"x\": syntax error\n  x\n  ^"
            ),
            "near \"x\": syntax error\n  x\n  ^"
        );
        assert_eq!(message("line 0: cannot run ATTACH"), "cannot run ATTACH");
        assert_eq!(message("database is locked"), "database is locked");
    }

    #[test]
    fn sql_never_starts_an_argument() {
        let arguments = Sqlite.arguments(Path::new("./shop.db"), None, "-cmd .shell");
        assert_eq!(arguments.last().unwrap(), " -cmd .shell");
        let arguments = Sqlite.plan_arguments(Path::new("./shop.db"), None, ".shell", true);
        assert!(arguments.iter().all(|argument| argument != ".shell"));
    }
}
