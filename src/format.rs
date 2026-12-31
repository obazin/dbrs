//! How values read on screen: cells on one line or in full, counts, sizes,
//! durations, and text cut to a width.

use std::time::Duration;

use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

use crate::core::query_output::Cell;

/// A cell on one line: newlines and tabs become visible marks.
pub fn cell_line(cell: &Cell) -> String {
    match cell {
        Cell::Null => "NULL".to_string(),
        Cell::Boolean(boolean) => boolean.to_string(),
        Cell::Number(number) => number.clone(),
        Cell::Text(text) => text
            .chars()
            .map(|character| match character {
                '\n' => '↵',
                '\t' => '→',
                '\r' => '␍',
                other if other.is_control() => '·',
                other => other,
            })
            .collect(),
        Cell::Nested(value) => value.to_string(),
        Cell::Blob(blob) if blob.is_whole() => blob.literal(),
        Cell::Blob(blob) => format!(
            "X'{}…' ({})",
            blob.hexadecimal,
            file_size(blob.length as u64)
        ),
    }
}

/// A cell in full: text keeps its lines, nested values are indented JSON.
pub fn cell_full(cell: &Cell) -> String {
    match cell {
        Cell::Text(text) => text.clone(),
        Cell::Nested(value) => {
            serde_json::to_string_pretty(value).unwrap_or_else(|_| value.to_string())
        }
        other => cell_line(other),
    }
}

/// A cell to read in full: as [`cell_full`], and a text that holds a JSON
/// object or list is indented as a nested value is.
pub fn cell_indented(cell: &Cell) -> String {
    let Cell::Text(text) = cell else {
        return cell_full(cell);
    };
    indented_json(text).unwrap_or_else(|| text.clone())
}

/// `text` indented, when it is a JSON object or list that reads back as it is
/// written: one that repeats a key would lose a value.
fn indented_json(text: &str) -> Option<String> {
    if !text.trim_start().starts_with(['{', '[']) {
        return None;
    }
    let value: serde_json::Value = serde_json::from_str(text).ok()?;
    let (mut in_string, mut escaped) = (false, false);
    let compact: String = text
        .chars()
        .filter(|character| {
            let ends = *character == '"' && !escaped;
            escaped = *character == '\\' && !escaped;
            in_string ^= ends;
            in_string || !character.is_ascii_whitespace()
        })
        .collect();
    let written = serde_json::to_string(&value).ok()?;
    if written != compact {
        return None;
    }
    serde_json::to_string_pretty(&value).ok()
}

/// `1234` → `1,234`.
pub fn grouped_count(count: u64) -> String {
    let digits = count.to_string();
    let mut grouped = String::with_capacity(digits.len() + digits.len() / 3);
    for (position, digit) in digits.chars().enumerate() {
        if position > 0 && (digits.len() - position).is_multiple_of(3) {
            grouped.push(',');
        }
        grouped.push(digit);
    }
    grouped
}

/// `1 table`, `3 tables`.
pub fn counted(count: usize, singular: &str, plural: &str) -> String {
    format!("{count} {}", if count == 1 { singular } else { plural })
}

/// `1234` → `1.2k`, `12345678` → `12M`: short enough for the sidebar.
pub fn compact_count(count: u64) -> String {
    const UNITS: [(u64, &str); 3] = [(1_000_000_000, "G"), (1_000_000, "M"), (1_000, "k")];
    for (size, unit) in UNITS {
        if count >= size {
            let value = count as f64 / size as f64;
            return if value < 10.0 {
                format!("{value:.1}{unit}")
            } else {
                format!("{value:.0}{unit}")
            };
        }
    }
    count.to_string()
}

/// A file size in binary units: `7.3 GiB`.
pub fn file_size(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KiB", "MiB", "GiB", "TiB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} B")
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}

/// `18 ms`, `1.24 s`.
pub fn duration(elapsed: Duration) -> String {
    let milliseconds = elapsed.as_millis();
    if milliseconds < 1000 {
        format!("{milliseconds} ms")
    } else {
        format!("{:.2} s", elapsed.as_secs_f64())
    }
}

/// A time in seconds, as a plan measures it: `12 µs`, `1.2 ms`, `1.24 s`.
pub fn seconds(seconds: f64) -> String {
    if seconds < 0.001 {
        format!("{:.0} µs", seconds * 1_000_000.0)
    } else if seconds < 1.0 {
        format!("{:.1} ms", seconds * 1_000.0)
    } else {
        format!("{seconds:.2} s")
    }
}

/// A number for a chart: short, with no more decimals than tell it apart.
pub fn compact_number(number: f64) -> String {
    let size = number.abs();
    if size >= 10_000.0 {
        let sign = if number < 0.0 { "-" } else { "" };
        format!("{sign}{}", compact_count(size as u64))
    } else if number.fract() == 0.0 {
        format!("{number:.0}")
    } else {
        format!("{number:.2}")
    }
}

/// `text` to print outside the interface, such as an error that quotes a file:
/// its lines stay, and a mark takes the place of a character that would steer
/// the terminal or turn the reading order around.
pub fn printable(text: &str) -> String {
    text.chars()
        .map(|character| match character {
            '\n' => '\n',
            '\u{061C}' | '\u{200E}' | '\u{200F}' => '·',
            '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}' => '·',
            other if other.is_control() => '·',
            other => other,
        })
        .collect()
}

/// The width `text` takes in a terminal.
pub fn width(text: &str) -> usize {
    UnicodeWidthStr::width(text)
}

/// The variation selector that shows the character before it as an emoji.
const EMOJI_SELECTOR: char = '\u{FE0F}';

/// `text` cut to `limit` columns, with `…` where it was cut.
pub fn truncate(text: &str, limit: usize) -> String {
    if width(text) <= limit {
        return text.to_string();
    }
    if limit == 0 {
        return String::new();
    }
    let mut cut = String::new();
    let mut used = 0;
    for character in text.chars() {
        let character_width = match character {
            // Makes an emoji, two columns wide, of a character of one.
            EMOJI_SELECTOR => 1,
            // One that is not drawn measures as a column inside a text.
            _ => character.width().unwrap_or(1),
        };
        if used + character_width > limit - 1 {
            break;
        }
        cut.push(character);
        used += character_width;
    }
    cut.push('…');
    cut
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_text_of_json_is_indented_unless_it_would_change() {
        let indented = |text: &str| cell_indented(&Cell::Text(text.into()));
        assert_eq!(
            indented("{\"a b\": [1.50, \"x \\\" y\"]}"),
            "{\n  \"a b\": [\n    1.50,\n    \"x \\\" y\"\n  ]\n}"
        );
        for text in ["{\"a\":1,\"a\":2}", "{not json", "12", "plain"] {
            assert_eq!(indented(text), text);
        }
    }

    #[test]
    fn a_cell_on_one_line_marks_its_newlines() {
        assert_eq!(cell_line(&Cell::Text("a\nb\tc".into())), "a↵b→c");
        assert_eq!(cell_line(&Cell::Null), "NULL");
        assert_eq!(cell_line(&Cell::Nested(serde_json::json!([1, 2]))), "[1,2]");
    }

    #[test]
    fn a_cell_in_full_keeps_its_lines() {
        assert_eq!(cell_full(&Cell::Text("a\nb".into())), "a\nb");
        assert_eq!(
            cell_full(&Cell::Nested(serde_json::json!({"a": 1}))),
            "{\n  \"a\": 1\n}"
        );
    }

    #[test]
    fn counts_group_and_compact() {
        assert_eq!(grouped_count(0), "0");
        assert_eq!(grouped_count(999), "999");
        assert_eq!(grouped_count(1234), "1,234");
        assert_eq!(grouped_count(12_345_678), "12,345,678");
        assert_eq!(compact_count(999), "999");
        assert_eq!(compact_count(1234), "1.2k");
        assert_eq!(compact_count(12_345_678), "12M");
        assert_eq!(compact_count(2_500_000_000), "2.5G");
        assert_eq!(compact_number(42.0), "42");
        assert_eq!(compact_number(-0.125), "-0.12");
        assert_eq!(compact_number(-12_345.6), "-12k");
    }

    #[test]
    fn sizes_and_durations_read_in_their_unit() {
        assert_eq!(file_size(512), "512 B");
        assert_eq!(file_size(73_400_320), "70.0 MiB");
        assert_eq!(duration(Duration::from_millis(18)), "18 ms");
        assert_eq!(duration(Duration::from_millis(1240)), "1.24 s");
        assert_eq!(seconds(0.000012), "12 µs");
        assert_eq!(seconds(0.0012), "1.2 ms");
        assert_eq!(seconds(1.24), "1.24 s");
    }

    #[test]
    fn truncation_counts_terminal_columns() {
        assert_eq!(truncate("abcdef", 6), "abcdef");
        assert_eq!(truncate("abcdef", 4), "abc…");
        assert_eq!(truncate("日本語", 4), "日…");
        assert_eq!(truncate("abc", 0), "");
    }

    #[test]
    fn a_printed_text_cannot_steer_the_terminal() {
        assert_eq!(
            printable("a\nb\u{1b}]0;x\u{7}\u{9d}\u{202e}c\r\u{2067}é"),
            "a\nb·]0;x···c··é"
        );
    }

    /// A character can be wider with what follows it than alone.
    #[test]
    fn a_cut_text_is_never_wider_than_asked() {
        for part in [
            "❤️",
            "1️⃣",
            "👩‍👩‍👧",
            "é",
            "e\u{301}",
            "日本",
            "\n",
            "\u{1b}[",
            "a\u{200b}",
        ] {
            let text = part.repeat(30);
            for limit in 0..40 {
                let cut = truncate(&text, limit);
                assert!(width(&cut) <= limit, "{part:?} to {limit}: {}", width(&cut));
            }
        }
    }
}
