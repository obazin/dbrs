//! What a text of SQL holds, read as SQLite reads it: whether there is more
//! than one statement in it, and whether it asks for what the CLI's safe mode
//! lets through.

/// The tables of the CLI that reach other files: `fsdir` reads them, `zipfile`
/// reads them and writes one.
const FILE_SYSTEM_TABLES: [&str; 2] = ["fsdir", "zipfile"];

/// The other names a statement may not hold, with why.
const REFUSED_NAMES: [(&str, &str); 8] = [
    ("lock_proxy_file", MAKES_A_FILE),
    ("temp_store_directory", MAKES_A_FILE),
    ("query_only", KEEPS_READ_ONLY),
    ("writable_schema", KEEPS_READ_ONLY),
    ("sha1_query", RUNS_A_TEXT),
    ("sha3_query", RUNS_A_TEXT),
    // These only prepare it, which is when SQLite runs a pragma.
    ("bytecode", RUNS_A_TEXT),
    ("tables_used", RUNS_A_TEXT),
];

const REACHES_FILES: &str = "SQLite's safe mode lets it reach other files";
const KEEPS_READ_ONLY: &str = "it could lift what keeps the run read-only";
const MAKES_A_FILE: &str = "it could make a file elsewhere";
const RUNS_A_TEXT: &str = "it runs SQL that dbrs cannot check";

/// Whether anything but spaces, comments and `;` follows a `;` of `sql`.
/// Where dbrs puts the user's SQL inside its own, a second statement would
/// run without being what was asked for.
pub fn holds_several_statements(sql: &str) -> bool {
    let mut ended = false;
    for piece in pieces(sql) {
        match piece {
            Piece::Separator => ended = true,
            Piece::Blank => {}
            _ if ended => return true,
            _ => {}
        }
    }
    false
}

/// Why `sql` must not run. SQLite takes a name bare or in any quotes, those of
/// a text included, so a name counts wherever it stands.
///
/// A variable is refused too: it would have no value, and SQLite reads all up
/// to a `)` as part of one that holds a `(`, which would hide what follows.
pub fn refusal(sql: &str) -> Option<String> {
    pieces(sql).find_map(|piece| match piece {
        Piece::Name(name) => FILE_SYSTEM_TABLES
            .map(|table| (table, REACHES_FILES))
            .into_iter()
            .chain(REFUSED_NAMES)
            .find(|(refused, _)| refused.eq_ignore_ascii_case(name))
            .map(|(refused, reason)| {
                format!("dbrs runs no statement that names {refused}: {reason}")
            }),
        Piece::Variable => {
            Some("a variable ($a, @a, :a) has no value here: write the value itself".to_string())
        }
        _ => None,
    })
}

/// Whether `definition`, a `CREATE` statement of the opened file, makes a
/// virtual table that could reach other files. Where the name stands is not
/// looked at: a full-text table can take its rows from another table.
pub fn uses_file_system(definition: &str) -> bool {
    let kind = pieces(definition)
        .filter_map(|piece| match piece {
            Piece::Name(name) => Some(name),
            _ => None,
        })
        .nth(1);
    let definition = definition.to_ascii_lowercase();
    kind.is_some_and(|kind| kind.eq_ignore_ascii_case("virtual"))
        && FILE_SYSTEM_TABLES
            .iter()
            .any(|table| definition.contains(table))
}

#[derive(Debug, PartialEq)]
enum Piece<'text> {
    Separator,
    /// A space or a comment.
    Blank,
    /// A word, or what quotes hold.
    Name(&'text str),
    /// `$a`, `@a`, `:a` or `#a`. What follows its first character is read as
    /// other pieces, where SQLite may go on with the variable.
    Variable,
    Other,
}

fn pieces(sql: &str) -> impl Iterator<Item = Piece<'_>> {
    let mut rest = sql;
    std::iter::from_fn(move || {
        let first = rest.chars().next()?;
        let (length, piece) = piece(rest, first);
        rest = &rest[length..];
        Some(piece)
    })
}

/// Any character past ASCII is part of a word for SQLite, spaces included.
fn in_word(character: char) -> bool {
    character.is_ascii_alphanumeric() || "_$".contains(character) || !character.is_ascii()
}

/// The length and the kind of the piece `rest` starts with. A quote or a
/// comment left open goes to the end.
fn piece(rest: &str, first: char) -> (usize, Piece<'_>) {
    let up_to = |start: usize, end: &str| {
        rest[start..]
            .find(end)
            .map_or(rest.len(), |position| start + position + end.len())
    };
    match first {
        ';' => (1, Piece::Separator),
        '$' | '@' | ':' | '#' => (1, Piece::Variable),
        // A byte order mark is a space where a word could start.
        ' ' | '\t' | '\n' | '\x0c' | '\r' | '\u{feff}' => (first.len_utf8(), Piece::Blank),
        '-' if rest.starts_with("--") => (up_to(2, "\n"), Piece::Blank),
        '/' if rest.starts_with("/*") => (up_to(2, "*/"), Piece::Blank),
        '\'' | '"' | '`' => quoted(rest, first),
        '[' => {
            let length = up_to(1, "]");
            (length, Piece::Name(rest[1..length].trim_end_matches(']')))
        }
        _ if in_word(first) => {
            let length = rest.find(|character| !in_word(character));
            let length = length.unwrap_or(rest.len());
            (length, Piece::Name(&rest[..length]))
        }
        _ => (first.len_utf8(), Piece::Other),
    }
}

/// What `quote` opens, up to the one that closes it: a doubled one is part of
/// the text.
fn quoted(rest: &str, quote: char) -> (usize, Piece<'_>) {
    let mut offset = 1;
    while let Some(position) = rest[offset..].find(quote) {
        offset += position + 1;
        if !rest[offset..].starts_with(quote) {
            return (offset, Piece::Name(&rest[1..offset - 1]));
        }
        offset += 1;
    }
    (rest.len(), Piece::Name(&rest[1..]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_statement_can_hold_semicolons_that_separate_nothing() {
        for sql in [
            "",
            "SELECT 1; ;\n -- done; really\n /* a; b */ ",
            "SELECT 'it''s; fine', \"a;b\", `c;d`, [e;f]",
            "SELECT 'never closed; SELECT 2",
            "SELECT 1 /* never closed; SELECT 2",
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
            "SELECT 1 /* /* */; SELECT 2 /* */",
            "SELECT $$; SELECT 2 --$$",
            "SELECT E'a\\'; SELECT 2 --'",
            "SELECT 1; \u{a0}",
        ] {
            assert!(holds_several_statements(sql), "{sql}");
        }
    }

    #[test]
    fn a_name_that_reaches_the_file_system_is_seen_however_it_is_written() {
        for sql in [
            "SELECT * FROM fsdir('.')",
            "SELECT * FROM 'FSDIR'('.')",
            "SELECT * FROM main.[fsdir]('.')",
            "SELECT * FROM/**/`fsdir`('.')",
            "SELECT ' -- ', * FROM \u{feff}fsdir('.')",
            "SELECT 1 -- '\n FROM fsdir('.')",
            "SELECT 1 /* /* */ FROM fsdir('.') /* */",
            "SELECT 1 -- a\r'\n, 2 FROM fsdir('.') --'",
            "SELECT 'a\\', x FROM fsdir('.') --'",
        ] {
            let reason = refusal(sql).unwrap_or_default();
            assert!(reason.contains("names fsdir"), "{sql}: {reason}");
        }
        let zip = "CREATE VIRTUAL TABLE temp.z USING \"ZipFile\"('a.zip')";
        assert!(refusal(zip).unwrap().contains("names zipfile"));
    }

    #[test]
    fn a_variable_is_refused_wherever_it_stands() {
        for sql in [
            "SELECT $a('), 1 --'",
            "SELECT @a",
            "SELECT 1+:a::b(')",
            "SELECT #a(';",
        ] {
            assert!(refusal(sql).is_some(), "{sql}");
        }
        for sql in [
            "SELECT a$b, '$a', \"@b\", [:c] FROM t -- #d",
            "SELECT a->>'$.b'",
        ] {
            assert_eq!(refusal(sql), None, "{sql}");
        }
    }

    #[test]
    fn a_virtual_table_may_not_mention_what_reaches_files() {
        for definition in [
            "CREATE VIRTUAL TABLE a USING /* b */ [zipfile]('c')",
            "create/**/virtual table a using \u{b}FSDIR",
            "CREATE VIRTUAL TABLE a USING fts5(b, content=\"fsdir\")",
        ] {
            assert!(uses_file_system(definition), "{definition}");
        }
        for definition in [
            "CREATE TABLE zipfile(fsdir TEXT, virtual TEXT)",
            "CREATE VIRTUAL TABLE a USING fts5(b)",
        ] {
            assert!(!uses_file_system(definition), "{definition}");
        }
    }

    #[test]
    fn a_text_about_a_zipfile_is_not_its_name() {
        for sql in [
            "SELECT * FROM files WHERE kind = 'a zipfile' OR \"zipfile\"\"s\" = 1",
            "SELECT zipfiles, my_zipfile FROM t -- zipfile",
        ] {
            assert_eq!(refusal(sql), None, "{sql}");
        }
    }
}
