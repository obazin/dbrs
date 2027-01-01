//! The statement behind the rows on screen. A [`Browse`] is a relation or a
//! query the user wrote, narrowed by conditions and put in order by sorts.
//! The SQL panel shows [`Browse::statement`], so the SQL on screen is always
//! what gave the rows; sorting and filtering change the browse, which writes
//! its statement again.

use super::{literal, qualified_name, quote_identifier};
use crate::core::catalog::RelationName;
use crate::core::engine::Engine;
use crate::core::query_output::Cell;
use crate::format;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SortDirection {
    Ascending,
    Descending,
}

/// One column the rows are in order of.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sort {
    pub column: String,
    pub direction: SortDirection,
}

/// How a condition compares a column.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Operator {
    Equal,
    NotEqual,
    Less,
    LessOrEqual,
    Greater,
    GreaterOrEqual,
    Like,
    /// `ILIKE`: as `LIKE`, in any letter case.
    LikeInAnyCase,
    IsNull,
    IsNotNull,
}

impl Operator {
    pub fn sql(self) -> &'static str {
        match self {
            Operator::Equal => "=",
            Operator::NotEqual => "<>",
            Operator::Less => "<",
            Operator::LessOrEqual => "<=",
            Operator::Greater => ">",
            Operator::GreaterOrEqual => ">=",
            Operator::Like => "LIKE",
            Operator::LikeInAnyCase => "ILIKE",
            Operator::IsNull => "IS NULL",
            Operator::IsNotNull => "IS NOT NULL",
        }
    }

    pub fn takes_value(self) -> bool {
        !matches!(self, Operator::IsNull | Operator::IsNotNull)
    }
}

/// How a statement calls the functions of its engine that the file could hold
/// others of by the same name.
#[derive(Debug, Clone, Copy)]
pub struct EngineFunctions {
    /// Counts rows.
    pub count: &'static str,
    /// What `ILIKE` calls, where it needs its full name.
    pub like_in_any_case: Option<&'static str>,
}

impl EngineFunctions {
    /// As a person writes them.
    pub const PLAIN: EngineFunctions = EngineFunctions {
        count: "count(*)",
        like_in_any_case: None,
    };
}

/// What a row must meet to show.
#[derive(Debug, Clone, PartialEq)]
pub enum Condition {
    Comparison {
        column: String,
        operator: Operator,
        /// Left out of the statement by an operator that takes none.
        value: Cell,
    },
    /// A condition the user wrote in SQL (`:where`).
    Written(String),
}

/// The longest value compared: the statement is an argument of the CLI, which
/// the system bounds.
const LONGEST_VALUE: usize = 64 << 10;

impl Condition {
    /// The condition that `column` holds the value `cell` shows, or why it
    /// cannot be written.
    pub fn equal_to(
        column: &str,
        cell: &Cell,
        engine: &dyn Engine,
    ) -> Result<Condition, &'static str> {
        let value = match cell {
            Cell::Nested(_) => return Err("a nested value cannot be compared as it shows"),
            Cell::Blob(blob) if !blob.is_whole() => {
                return Err("only the start of this value was read");
            }
            Cell::Text(text) if text.contains('\0') => {
                return Err("a value holding a NUL character cannot be compared");
            }
            Cell::Text(text) if text.len() > LONGEST_VALUE => {
                return Err("the value is too long to be compared");
            }
            cell => engine.comparable(cell)?,
        };
        Ok(Condition::Comparison {
            column: column.to_string(),
            operator: match value {
                Cell::Null => Operator::IsNull,
                _ => Operator::Equal,
            },
            value,
        })
    }

    fn sql(&self, functions: EngineFunctions) -> String {
        match self {
            Condition::Comparison {
                column,
                operator: Operator::LikeInAnyCase,
                value,
            } if let Some(like) = functions.like_in_any_case => {
                format!("{like}({}, {})", quote_identifier(column), literal(value))
            }
            Condition::Comparison {
                column,
                operator,
                value,
            } => {
                let compared = format!("{} {}", quote_identifier(column), operator.sql());
                if operator.takes_value() {
                    format!("{compared} {}", literal(value))
                } else {
                    compared
                }
            }
            // The closing parenthesis is on its own line, past a `--` comment.
            Condition::Written(text) if text.contains("--") => format!("({text}\n)"),
            Condition::Written(text) => format!("({text})"),
        }
    }

    /// The condition as a person reads it: `stock > 250`.
    pub fn display(&self) -> String {
        match self {
            Condition::Comparison {
                column,
                operator,
                value,
            } if operator.takes_value() => {
                let value = Cell::Text(literal(value));
                format!(
                    "{} {} {}",
                    format::name(column),
                    operator.sql(),
                    format::cell_line(&value)
                )
            }
            Condition::Comparison {
                column, operator, ..
            } => format!("{} {}", format::name(column), operator.sql()),
            Condition::Written(text) => format::cell_line(&Cell::Text(text.clone())),
        }
    }
}

/// Where the rows come from.
#[derive(Debug, Clone, PartialEq)]
pub enum Source {
    Relation(RelationName),
    /// SQL the user wrote, kept as written.
    Query(String),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Browse {
    pub source: Source,
    /// All of them hold for a row that shows.
    pub conditions: Vec<Condition>,
    /// The first sort weighs the most.
    pub sorts: Vec<Sort>,
}

impl Browse {
    pub fn relation(name: RelationName) -> Browse {
        Browse::of(Source::Relation(name))
    }

    pub fn query(text: impl Into<String>) -> Browse {
        Browse::of(Source::Query(text.into()))
    }

    fn of(source: Source) -> Browse {
        Browse {
            source,
            conditions: Vec::new(),
            sorts: Vec::new(),
        }
    }

    /// The relation the rows are of, unless a query gave them.
    pub fn relation_name(&self) -> Option<&RelationName> {
        match &self.source {
            Source::Relation(name) => Some(name),
            Source::Query(_) => None,
        }
    }

    /// Whether every row shows, in the source's own order.
    pub fn is_whole(&self) -> bool {
        self.conditions.is_empty() && self.sorts.is_empty()
    }

    /// The statement the SQL panel shows. A query without conditions or
    /// sorts is what the user wrote, to the letter.
    pub fn statement(&self) -> String {
        match &self.source {
            Source::Query(text) if self.is_whole() => text.clone(),
            _ => format!("{};", self.select("*", EngineFunctions::PLAIN)),
        }
    }

    /// One page of the rows of a relation. Rows the sorts leave equal have to
    /// come in the same order for every page, or one could show twice and
    /// another never: `tie_break` is what they go by.
    pub fn page_statement(
        &self,
        functions: EngineFunctions,
        tie_break: &str,
        limit: usize,
        offset: usize,
    ) -> String {
        let rows = self.select("*", functions);
        let separator = if self.sorts.is_empty() { "" } else { ", " };
        let tie_break = if self.sorts.is_empty() { "" } else { tie_break };
        format!("{rows}{separator}{tie_break}\nLIMIT {limit} OFFSET {offset}")
    }

    fn count_select(&self, functions: EngineFunctions, position: usize) -> String {
        let unsorted = Browse {
            sorts: Vec::new(),
            ..self.clone()
        };
        let count = functions.count;
        unsorted.select(
            &format!("{position} AS position, {count} AS row_count"),
            functions,
        )
    }

    fn select(&self, columns: &str, functions: EngineFunctions) -> String {
        let mut statement = match &self.source {
            Source::Relation(name) => format!("SELECT {columns}\nFROM {}", qualified_name(name)),
            Source::Query(text) => format!(
                "SELECT {columns}\nFROM (\n{}\n) AS query",
                text.trim_end_matches(|last: char| last == ';' || last.is_whitespace())
            ),
        };
        for (position, condition) in self.conditions.iter().enumerate() {
            let link = if position == 0 { "\nWHERE" } else { "\n  AND" };
            statement.push_str(&format!("{link} {}", condition.sql(functions)));
        }
        for (position, sort) in self.sorts.iter().enumerate() {
            let link = if position == 0 { "\nORDER BY" } else { "," };
            let direction = match sort.direction {
                SortDirection::Ascending => "ASC",
                SortDirection::Descending => "DESC",
            };
            let column = quote_identifier(&sort.column);
            statement.push_str(&format!("{link} {column} {direction} NULLS LAST"));
        }
        statement
    }

    /// Goes on with the order of `column`: none, up, down, then none again.
    /// A column that comes in weighs less than those already there.
    pub fn cycle_sort(&mut self, column: &str) {
        let position = self.sorts.iter().position(|sort| sort.column == column);
        match position {
            None => self.sorts.push(Sort {
                column: column.to_string(),
                direction: SortDirection::Ascending,
            }),
            Some(index) if self.sorts[index].direction == SortDirection::Ascending => {
                self.sorts[index].direction = SortDirection::Descending;
            }
            Some(index) => {
                self.sorts.remove(index);
            }
        }
    }
}

/// How many rows each of `browses` has, in one statement: a `position` in the
/// list and its `row_count` on each row.
pub fn count_statement(browses: &[Browse], functions: EngineFunctions) -> String {
    browses
        .iter()
        .enumerate()
        .map(|(position, browse)| browse.count_select(functions, position))
        .collect::<Vec<_>>()
        .join("\nUNION ALL\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::duckdb::Duckdb;

    fn orders() -> Browse {
        Browse::relation(RelationName::new("main", "orders"))
    }

    fn equal(column: &str, value: Cell) -> Condition {
        Condition::Comparison {
            column: column.into(),
            operator: Operator::Equal,
            value,
        }
    }

    #[test]
    fn a_page_is_the_statement_with_limit_and_offset() {
        assert_eq!(orders().statement(), "SELECT *\nFROM \"main\".\"orders\";");
        assert_eq!(
            orders().page_statement(EngineFunctions::PLAIN, "rowid", 200, 400),
            "SELECT *\nFROM \"main\".\"orders\"\nLIMIT 200 OFFSET 400"
        );
    }

    #[test]
    fn a_page_in_order_settles_the_ties() {
        let mut browse = orders();
        browse.cycle_sort("status");
        let page = browse.page_statement(EngineFunctions::PLAIN, "rowid", 10, 0);
        assert!(page.contains("NULLS LAST, rowid\n"), "{page}");
    }

    #[test]
    fn a_value_is_met_by_the_rows_that_show_it() {
        let equal_to =
            |cell: Cell| Condition::equal_to("a", &cell, &Duckdb).map(|one| one.display());
        assert_eq!(equal_to(Cell::Number("40".into())).unwrap(), "a = 40");
        assert_eq!(equal_to(Cell::Number("0.7".into())).unwrap(), "a = '0.7'");
        assert_eq!(equal_to(Cell::Null).unwrap(), "a IS NULL");
        assert!(equal_to(Cell::Text("a\0b".into())).is_err());
        assert!(equal_to(Cell::Text("a".repeat(LONGEST_VALUE + 1))).is_err());
        assert!(equal_to(Cell::Nested("[1]".into())).is_err());
    }

    #[test]
    fn a_sort_goes_up_down_and_off_under_the_quoted_column() {
        let mut browse = orders();
        browse.cycle_sort("unit price");
        browse.cycle_sort("a\"b");
        browse.cycle_sort("unit price");
        assert!(
            browse
                .statement()
                .ends_with("\nORDER BY \"unit price\" DESC NULLS LAST, \"a\"\"b\" ASC NULLS LAST;")
        );
        browse.cycle_sort("unit price");
        assert_eq!(browse.sorts.len(), 1);
    }

    #[test]
    fn conditions_join_with_and_and_quote_their_values() {
        let mut browse = orders();
        browse.conditions = vec![
            equal("status", Cell::Text("it's".into())),
            Condition::Comparison {
                column: "paid".into(),
                operator: Operator::IsNull,
                value: Cell::Null,
            },
            Condition::Written("a = 1 OR b = 2 -- either".into()),
        ];
        assert_eq!(
            browse.statement(),
            "SELECT *\nFROM \"main\".\"orders\"\nWHERE \"status\" = 'it''s'\n  AND \"paid\" IS NULL\n  AND (a = 1 OR b = 2 -- either\n);"
        );
        assert_eq!(browse.conditions[0].display(), "status = 'it''s'");
        assert_eq!(browse.conditions[1].display(), "paid IS NULL");
    }

    #[test]
    fn a_query_stays_as_written_until_it_is_narrowed() {
        let mut browse = Browse::query("SELECT 1 AS a ; \n");
        assert_eq!(browse.statement(), "SELECT 1 AS a ; \n");
        browse.conditions.push(equal("a", Cell::Number("1".into())));
        assert_eq!(
            browse.statement(),
            "SELECT *\nFROM (\nSELECT 1 AS a\n) AS query\nWHERE \"a\" = 1;"
        );
    }

    #[test]
    fn a_count_leaves_the_order_out() {
        let mut browse = orders();
        browse.cycle_sort("id");
        let count = |browses: &[Browse]| count_statement(browses, EngineFunctions::PLAIN);
        assert_eq!(
            count(&[browse]),
            "SELECT 0 AS position, count(*) AS row_count\nFROM \"main\".\"orders\""
        );
        assert_eq!(count(&[orders(), orders()]).matches("UNION ALL").count(), 1);
    }
}
