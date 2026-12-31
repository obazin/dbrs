//! SQL in colour: keywords, texts, numbers and comments. It reads a line at a
//! time, so a text or a comment over several lines is coloured on the first
//! only.

use ratatui::style::Style;
use ratatui::text::{Line, Span};

use crate::theme;

const KEYWORDS: &[&str] = &[
    "CREATE",
    "TABLE",
    "VIEW",
    "AS",
    "SELECT",
    "FROM",
    "WHERE",
    "JOIN",
    "LEFT",
    "RIGHT",
    "INNER",
    "OUTER",
    "ON",
    "GROUP",
    "BY",
    "ORDER",
    "HAVING",
    "LIMIT",
    "UNION",
    "ALL",
    "DISTINCT",
    "PRIMARY",
    "KEY",
    "FOREIGN",
    "REFERENCES",
    "UNIQUE",
    "NOT",
    "NULL",
    "DEFAULT",
    "CHECK",
    "AND",
    "OR",
    "IN",
    "IS",
    "CASE",
    "WHEN",
    "THEN",
    "ELSE",
    "END",
    "WITH",
    "INDEX",
    "CAST",
    "OVER",
    "PARTITION",
    "USING",
    "DESC",
    "ASC",
    "GENERATED",
    "ALWAYS",
    "VIRTUAL",
    "STORED",
    "COLLATE",
    "TEMPORARY",
    "REPLACE",
    "IF",
    "EXISTS",
    "ILIKE",
    "LIKE",
    "NULLS",
    "LAST",
    "FIRST",
    "OFFSET",
    "BETWEEN",
    "VALUES",
    "INTERVAL",
    "FILTER",
    "QUALIFY",
];

/// A light SQL highlighter: keywords, string literals and numbers.
pub fn highlight_sql(sql: &str) -> Vec<Line<'static>> {
    sql.lines().map(highlight_line).collect()
}

pub fn highlight_line(line: &str) -> Line<'static> {
    let mut spans = Vec::new();
    let mut characters = line.char_indices().peekable();
    while let Some((start, character)) = characters.next() {
        if character == '\'' {
            let mut end = line.len();
            for (position, next) in characters.by_ref() {
                if next == '\'' {
                    end = position + 1;
                    break;
                }
            }
            spans.push(Span::styled(
                line[start..end].to_string(),
                Style::new().fg(theme::NESTED),
            ));
        } else if character.is_alphanumeric() || character == '_' {
            let mut end = start + character.len_utf8();
            while let Some((position, next)) = characters.peek().copied() {
                if next.is_alphanumeric() || next == '_' {
                    end = position + next.len_utf8();
                    characters.next();
                } else {
                    break;
                }
            }
            let word = &line[start..end];
            let style = if KEYWORDS.contains(&word.to_uppercase().as_str()) {
                Style::new().fg(theme::ACCENT)
            } else if word.chars().all(|digit| digit.is_ascii_digit()) {
                Style::new().fg(theme::NUMBER)
            } else {
                Style::new()
            };
            spans.push(Span::styled(word.to_string(), style));
        } else if line[start..].starts_with("--") {
            spans.push(Span::styled(line[start..].to_string(), theme::faint()));
            break;
        } else {
            spans.push(Span::raw(character.to_string()));
        }
    }
    Line::from(spans)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keywords_strings_and_names_split_apart() {
        let line = highlight_line("CREATE TABLE t(name VARCHAR DEFAULT('x y'));");
        let words: Vec<String> = line
            .spans
            .iter()
            .map(|span| span.content.to_string())
            .collect();
        assert_eq!(
            words.concat(),
            "CREATE TABLE t(name VARCHAR DEFAULT('x y'));"
        );
        assert!(words.contains(&"'x y'".to_string()));
        let create = &line.spans[0];
        assert_eq!(create.style.fg, Some(theme::ACCENT));
    }

    #[test]
    fn a_comment_runs_to_the_end_of_its_line() {
        let line = highlight_line("a - b -- 'c SELECT");
        let last = line.spans.last().unwrap();
        assert_eq!(last.content, "-- 'c SELECT");
    }
}
