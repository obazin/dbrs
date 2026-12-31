//! Whether a text holds more than one statement. Where ddb-rs puts the user's
//! SQL inside its own, as a condition or behind `EXPLAIN`, a second statement
//! would run without being what was asked for.

/// Whether anything but spaces, comments and `;` follows a `;` of `sql`. One
/// inside a text, a quoted name or a comment separates nothing.
pub fn holds_several_statements(sql: &str) -> bool {
    let mut rest = sql;
    let mut ended = false;
    while let Some(first) = rest.chars().next() {
        let (length, kind) = piece(rest, first);
        match kind {
            Piece::Separator => ended = true,
            Piece::Code if ended => return true,
            Piece::Code | Piece::Blank => {}
        }
        rest = &rest[length..];
    }
    false
}

enum Piece {
    Separator,
    /// A space or a comment.
    Blank,
    Code,
}

/// The length and the kind of the piece `rest` starts with. A quote or a
/// comment left open goes to the end.
fn piece(rest: &str, first: char) -> (usize, Piece) {
    let up_to = |start: usize, end: &str| {
        rest[start..]
            .find(end)
            .map_or(rest.len(), |position| start + position + end.len())
    };
    match first {
        ';' => (1, Piece::Separator),
        '\'' | '"' => (up_to(1, &first.to_string()), Piece::Code),
        'e' | 'E' if rest[1..].starts_with('\'') => (escaped_text(rest), Piece::Code),
        '-' if rest.starts_with("--") => {
            let end = rest.find(['\n', '\r']);
            (end.unwrap_or(rest.len()), Piece::Blank)
        }
        '/' if rest.starts_with("/*") => (block_comment(rest), Piece::Blank),
        '$' => match dollar_tag(rest) {
            Some(tag) => (up_to(tag.len(), tag), Piece::Code),
            None => (1, Piece::Code),
        },
        _ if first.is_whitespace() => (first.len_utf8(), Piece::Blank),
        // A whole word, so that an `e` or a `$` inside one opens no text.
        _ => {
            let in_word = |character: char| character.is_alphanumeric() || "_$".contains(character);
            let end = rest.find(|character| !in_word(character));
            let length = end.unwrap_or(rest.len());
            (length.max(first.len_utf8()), Piece::Code)
        }
    }
}

/// The length of `/* … */`, which can hold other comments.
fn block_comment(rest: &str) -> usize {
    let mut depth = 0_usize;
    let mut offset = 0;
    while let Some(position) = rest[offset..].find(['/', '*']) {
        offset += position;
        if rest[offset..].starts_with("/*") {
            depth += 1;
            offset += 2;
        } else if rest[offset..].starts_with("*/") {
            depth = depth.saturating_sub(1);
            offset += 2;
            if depth == 0 {
                return offset;
            }
        } else {
            offset += 1;
        }
    }
    rest.len()
}

/// The length of `E'…'`, where a backslash keeps the quote after it. The text
/// goes on past a doubled quote, and in a quote that opens on a later line.
fn escaped_text(rest: &str) -> usize {
    let mut offset = 2;
    while let Some(position) = rest[offset..].find(['\\', '\'']) {
        offset += position + 1;
        if rest[..offset].ends_with('\\') {
            offset += rest[offset..].chars().next().map_or(0, char::len_utf8);
            continue;
        }
        let after = rest[offset..].trim_start();
        let between = &rest[offset..rest.len() - after.len()];
        let goes_on = between.is_empty() || between.contains(['\n', '\r']);
        if !(goes_on && after.starts_with('\'')) {
            return offset;
        }
        offset += between.len() + 1;
    }
    rest.len()
}

/// The `$$` or `$tag$` that `rest` opens a text with.
fn dollar_tag(rest: &str) -> Option<&str> {
    let length = rest[1..].find('$')? + 2;
    let tag = &rest[..length];
    tag[1..length - 1]
        .chars()
        .all(|character| character.is_alphanumeric() || character == '_')
        .then_some(tag)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_statement_can_hold_semicolons_that_separate_nothing() {
        for sql in [
            "",
            "SELECT 1",
            "SELECT 1; ;\n -- done; really\n /* a; b */ ",
            "SELECT 'it''s; fine', \"a;b\", $$ x; y $$, $tag$ ; $$ ; $tag$",
            "SELECT E'it\\'s; one'",
            "SELECT é, $1 -- a; b\n FROM t",
            "SELECT 'never closed; SELECT 2",
            "SELECT 1 /* /* */ ; x */",
            "SELECT E'a''b\\'; c'",
        ] {
            assert!(!holds_several_statements(sql), "{sql}");
        }
    }

    #[test]
    fn a_statement_after_a_semicolon_is_a_second_one() {
        for sql in [
            "SELECT 1; SELECT 2",
            "true); SELECT * FROM t WHERE (true",
            "SELECT 'a\\'; SELECT 2",
            "SELECT 1 AS size'\\'; SELECT 2",
            "SELECT 1 /* ; */; /* note */ 'x'",
            "SELECT 1 AS a$b$; SELECT 2",
            "SELECT 1 AS a$$; SELECT 2",
            "SELECT E'a''\\'' ; SELECT 2 --'",
            "SELECT E'a'\n'\\'' ; SELECT 2 --'",
            "SELECT 1 /* /* */ ' */; SELECT 2 --'",
            "SELECT 1 -- x\r; SELECT 2",
        ] {
            assert!(holds_several_statements(sql), "{sql}");
        }
    }
}
