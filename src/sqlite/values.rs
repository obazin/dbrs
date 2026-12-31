//! Values the sqlite3 CLI does not print whole in JSON, and how they are read
//! back all the same.
//!
//! JSON has no bytes: the CLI escapes each byte of a blob past ASCII as a
//! character (`\u00ff`), which it never does of a text, so [`mark_blobs`] tells
//! them apart before the escapes are gone. It also prints a REAL with 15
//! digits, which may name another number. A page of a table goes further
//! ([`exact_page`]): its statement writes blobs in hexadecimal, up to a length,
//! and a REAL with the digits it takes, each behind a mark. A text that starts
//! with one, or holds a NUL, is written in hexadecimal too.

use super::statements::refusal;
use crate::core::query_output::{Blob, Cell};
use crate::core::sql::quote_identifier;

/// Before a blob: its length, `:`, and its first bytes in hexadecimal.
/// Unicode keeps this character out of texts, and the next two.
const BLOB_MARK: char = '\u{10FFFF}';

/// Before the digits of a REAL.
const REAL_MARK: char = '\u{10FFFE}';

/// Before a text in hexadecimal, a byte order mark first: one that holds a NUL,
/// where the CLI would cut it, or that starts with a mark itself.
const TEXT_MARK: char = '\u{10FFFD}';

/// The most bytes read of a blob of a page.
const BLOB_BYTES: usize = 16 << 10;

/// The longest statement a page is made exact with: it is an argument of the
/// CLI, which some systems hold to 128 KiB.
const LONGEST_STATEMENT: usize = 100 << 10;

/// The cell a string of the CLI's output stands for.
pub fn read_text(text: String) -> Cell {
    let marked = match text.chars().next() {
        Some(REAL_MARK) => {
            let digits = &text[REAL_MARK.len_utf8()..];
            let number = digits.parse::<f64>().is_ok();
            number.then(|| Cell::Number(digits.to_string()))
        }
        Some(TEXT_MARK) => encoded_text(&text[TEXT_MARK.len_utf8()..]).map(Cell::Text),
        Some(BLOB_MARK) => read_blob(&text[BLOB_MARK.len_utf8()..]),
        _ => None,
    };
    marked.unwrap_or(Cell::Text(text))
}

fn read_blob(text: &str) -> Option<Cell> {
    let (length, hexadecimal) = text.split_once(':')?;
    let length: usize = length.parse().ok()?;
    let digits = hexadecimal.bytes().all(|digit| digit.is_ascii_hexdigit());
    (digits && hexadecimal.len() <= length.checked_mul(2)?).then(|| {
        Cell::Blob(Blob {
            length,
            hexadecimal: hexadecimal.to_string(),
        })
    })
}

/// The text `hexadecimal` gives, in the encoding its byte order mark says:
/// SQLite gives the bytes in the file's own.
fn encoded_text(hexadecimal: &str) -> Option<String> {
    let bytes: Vec<u8> = hexadecimal
        .as_bytes()
        .chunks(2)
        .map(|digits| u8::from_str_radix(std::str::from_utf8(digits).ok()?, 16).ok())
        .collect::<Option<_>>()?;
    let units = |unit: fn([u8; 2]) -> u16| {
        let units: Vec<u16> = bytes[2..]
            .as_chunks()
            .0
            .iter()
            .map(|pair| unit(*pair))
            .collect();
        String::from_utf16_lossy(&units)
    };
    match bytes.as_slice() {
        [0xEF, 0xBB, 0xBF, text @ ..] => Some(String::from_utf8_lossy(text).into_owned()),
        [0xFF, 0xFE, ..] => Some(units(u16::from_le_bytes)),
        [0xFE, 0xFF, ..] => Some(units(u16::from_be_bytes)),
        _ => None,
    }
}

/// An SQL expression that gives the value of `expression` so that
/// [`read_text`] reads it exactly.
pub fn exact(expression: &str) -> String {
    let (blob, real, text) = (
        u32::from(BLOB_MARK),
        u32::from(REAL_MARK),
        u32::from(TEXT_MARK),
    );
    format!(
        "CASE typeof({expression}) \
         WHEN 'blob' THEN char({blob}) || length({expression}) || ':' || hex(substr({expression}, 1, {BLOB_BYTES})) \
         WHEN 'real' THEN char({real}) || CASE WHEN CAST(printf('%!.15g', {expression}) AS REAL) = {expression} \
         THEN printf('%!.15g', {expression}) ELSE printf('%!.17g', {expression}) END \
         WHEN 'text' THEN CASE WHEN instr({expression}, char(0)) OR unicode({expression}) >= {text} \
         THEN char({text}) || hex(char(65279) || {expression}) ELSE {expression} END \
         ELSE {expression} END"
    )
}

/// The rows of `page`, a statement whose rows have `columns`, each value
/// exact. The page stays as it is when its columns are not known, are too many
/// for one argument, or when naming one would have the statement refused
/// ([`refusal`]).
pub fn exact_page(page: String, columns: &[String]) -> String {
    if columns.is_empty() {
        return page;
    }
    let values: Vec<String> = columns
        .iter()
        .map(|name| {
            let name = quote_identifier(name);
            format!("{} AS {name}", exact(&name))
        })
        .collect();
    let statement = format!("SELECT {}\nFROM (\n{page}\n)", values.join(",\n"));
    if statement.len() > LONGEST_STATEMENT || refusal(&statement).is_some() {
        page
    } else {
        statement
    }
}

/// An infinite number as SQL writes it, past what a REAL holds: SQLite prints
/// it as `Inf`, which its SQL does not know.
pub fn written_infinity(cell: &Cell) -> Option<Cell> {
    let Cell::Number(number) = cell else {
        return None;
    };
    let number: f64 = number.parse().ok()?;
    let written = if number > 0.0 { "9e999" } else { "-9e999" };
    number
        .is_infinite()
        .then(|| Cell::Number(written.to_string()))
}

/// `row` with its blobs written behind their mark, when it has one that
/// shows: a blob of ASCII characters only prints as a text would.
pub fn mark_blobs(row: &str) -> Option<String> {
    if !row.contains("\\u00") {
        return None;
    }
    let mut marked = String::with_capacity(row.len());
    let mut found = false;
    let mut rest = row;
    while let Some(start) = rest.find('"') {
        let inside = &rest[start + 1..];
        let end = string_end(inside)?;
        let text = &inside[..end];
        marked.push_str(&rest[..=start]);
        match blob_bytes(text) {
            Some(bytes) => {
                found = true;
                marked.push(BLOB_MARK);
                marked.push_str(&format!("{}:", bytes.len()));
                for byte in bytes {
                    marked.push_str(&format!("{byte:02X}"));
                }
            }
            None => marked.push_str(text),
        }
        marked.push('"');
        rest = &inside[end + 1..];
    }
    marked.push_str(rest);
    found.then_some(marked)
}

/// Where the JSON string `inside` starts with ends, at its closing quote.
fn string_end(inside: &str) -> Option<usize> {
    let mut escaped = false;
    inside.bytes().position(|byte| {
        let closes = byte == b'"' && !escaped;
        escaped = byte == b'\\' && !escaped;
        closes
    })
}

/// The bytes of a JSON string that stands for a blob: one with a byte past
/// ASCII, escaped, and no such character as itself.
fn blob_bytes(text: &str) -> Option<Vec<u8>> {
    if !text.is_ascii() || !text.contains("\\u00") {
        return None;
    }
    let mut bytes = Vec::with_capacity(text.len());
    let mut characters = text.bytes();
    while let Some(byte) = characters.next() {
        if byte != b'\\' {
            bytes.push(byte);
            continue;
        }
        bytes.push(match characters.next()? {
            b'u' => {
                let digits: Vec<u8> = characters.by_ref().take(4).collect();
                let digits = std::str::from_utf8(&digits).ok()?;
                u8::try_from(u32::from_str_radix(digits, 16).ok()?).ok()?
            }
            b'n' => b'\n',
            b't' => b'\t',
            b'r' => b'\r',
            b'b' => 0x08,
            b'f' => 0x0c,
            other => other,
        });
    }
    bytes.iter().any(|byte| !byte.is_ascii()).then_some(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_blob_shows_by_its_escaped_bytes() {
        let row = r#"{"é":"\u0000\u00ff\u0041\"\\","b":"\u001b\n","c":1,"d":"é"}"#;
        assert_eq!(
            mark_blobs(row).unwrap(),
            "{\"é\":\"\u{10FFFF}5:00FF41225C\",\"b\":\"\\u001b\\n\",\"c\":1,\"d\":\"é\"}"
        );
        assert_eq!(mark_blobs(r#"{"a":"\u001b"}"#), None);
        assert_eq!(
            mark_blobs(r#"{"a":"\\u00ff"}"#),
            None,
            "a backslash, then u00ff"
        );
        assert_eq!(mark_blobs(r#"{"a":"\u00ff"#), None, "cut short");
    }

    #[test]
    fn a_mark_that_says_nothing_known_is_text() {
        for text in [
            "\u{10FFFF}",
            "\u{10FFFF}1:zz",
            "\u{10FFFF}1:0000",
            "\u{10FFFF}18446744073709551615:00",
            "\u{10FFFE}5\u{1b}[2J",
            "\u{10FFFD}4",
            "plain",
        ] {
            assert_eq!(read_text(text.into()), Cell::Text(text.into()));
        }
        assert_eq!(
            read_text("\u{10FFFE}0.5".into()),
            Cell::Number("0.5".into())
        );
    }

    #[test]
    fn a_page_is_made_exact_when_its_columns_are_known_and_fit() {
        let page = || "SELECT * FROM t".to_string();
        assert_eq!(exact_page(page(), &[]), page());
        assert!(exact_page(page(), &["a\"b".into()]).contains("AS \"a\"\"b\"\nFROM (\n"));
        let many: Vec<String> = (0..2000).map(|index| format!("column {index}")).collect();
        assert_eq!(exact_page(page(), &many), page());
    }

    #[test]
    fn infinity_is_written_past_the_largest_number() {
        let written = |number: &str| written_infinity(&Cell::Number(number.into()));
        assert_eq!(written("Inf"), Some(Cell::Number("9e999".into())));
        assert_eq!(written("-9e+999"), Some(Cell::Number("-9e999".into())));
        assert_eq!(written("1.5"), None);
        assert_eq!(written_infinity(&Cell::Text("Inf".into())), None);
    }
}
