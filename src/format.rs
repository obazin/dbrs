//! How values read on screen: cells on one line or in full, counts, sizes,
//! durations, and text cut to a width.

use std::time::Duration;

use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

use crate::core::query_output::Cell;
use crate::json_text;

/// A cell on one line, to show: a mark takes the place of a newline, a tab and
/// whatever does not show.
pub fn cell_line(cell: &Cell) -> String {
    match cell {
        Cell::Text(text) => marked(text),
        Cell::Nested(json) => marked(&json_text::compact(json)),
        other => cell_copied(other),
    }
}

/// [`cell_line`] cut to `limit` columns as [`truncate`] does, read no further
/// than it takes: a value can hold millions of characters.
pub fn cell_start(cell: &Cell, limit: usize) -> String {
    let (start, whole) = line_start(cell, limit);
    cut_start(&start, whole, limit)
}

/// The columns [`cell_line`] takes, up to `limit`.
pub fn cell_width(cell: &Cell, limit: usize) -> usize {
    width(&line_start(cell, limit).0).min(limit)
}

/// The start of [`cell_line`], with what `limit` columns show of it, and
/// whether that is all of it.
fn line_start(cell: &Cell, limit: usize) -> (String, bool) {
    // Most characters take a column. Past as many that take none, the text is
    // cut where it is.
    let most = limit * 8 + 64;
    match cell {
        Cell::Text(text) | Cell::Number(text) => {
            let (start, whole) = start_of(text, most);
            (marked(start), whole)
        }
        Cell::Nested(json) => {
            // Spaces between the tokens are left out, as long as they are few.
            let (json, whole) = start_of(json, most * 8);
            let compact = json_text::compact(json);
            let (start, fits) = start_of(&compact, most);
            (marked(start), whole && fits)
        }
        other => (cell_line(other), true),
    }
}

/// The first `most` characters of `text`, and whether they are all of it.
fn start_of(text: &str, most: usize) -> (&str, bool) {
    match text.char_indices().nth(most) {
        Some((end, _)) => (&text[..end], false),
        None => (text, true),
    }
}

/// The `start` of a text on `limit` columns, with the sign that it is cut
/// unless that is the `whole` text and has room.
fn cut_start(start: &str, whole: bool, limit: usize) -> String {
    let used = width(start);
    if whole || used > limit {
        truncate(start, limit)
    } else if used < limit {
        format!("{start}…")
    } else {
        // A column more than there is room for, so that the sign takes one.
        truncate(&format!("{start} "), limit)
    }
}

/// A cell on one line, to copy: only what would break the line, or steer a
/// terminal, is marked.
pub fn cell_copied(cell: &Cell) -> String {
    let marked = |text: &str| {
        text.chars()
            .map(|character| mark_of(character, character.is_control()))
            .collect()
    };
    match cell {
        Cell::Null => "NULL".to_string(),
        Cell::Boolean(boolean) => boolean.to_string(),
        Cell::Number(number) => number.clone(),
        Cell::Text(text) => marked(text),
        Cell::Nested(json) => marked(&json_text::compact(json)),
        Cell::Blob(blob) if blob.is_whole() => blob.literal(),
        Cell::Blob(blob) => format!(
            "X'{}…' ({})",
            blob.hexadecimal,
            file_size(blob.length as u64)
        ),
    }
}

/// `character` on one line, or the mark that stands for it.
fn mark_of(character: char, hidden: bool) -> char {
    match character {
        '\n' => '↵',
        '\t' => '→',
        '\r' => '␍',
        _ if hidden => '·',
        other => other,
    }
}

/// `text` on one line, a mark in place of each character that does not show.
fn marked(text: &str) -> String {
    seen(text)
        .map(|(character, hidden)| mark_of(character, hidden))
        .collect()
}

/// Whether nothing is drawn for `character`, or it changes how the characters
/// around it read: a control character, one without width, a blank that is no
/// space, or one that turns the reading order around.
fn is_hidden(character: char) -> bool {
    character.is_control()
        || matches!(character,
            '\u{AD}' | '\u{34F}' | '\u{61C}' | '\u{115F}' | '\u{1160}' | '\u{17B4}' | '\u{17B5}'
            | '\u{1161}'..='\u{11FF}' | '\u{D7B0}'..='\u{D7FF}' | '\u{180B}'..='\u{180F}' | '\u{200B}'..='\u{200F}' | '\u{2028}'..='\u{202E}'
            | '\u{2060}'..='\u{206F}' | '\u{3164}' | '\u{FE00}'..='\u{FE0F}' | '\u{FEFF}'
            | '\u{FFA0}' | '\u{FFF0}'..='\u{FFFB}' | '\u{1BCA0}'..='\u{1BCA3}'
            | '\u{1D173}'..='\u{1D17A}' | '\u{E0000}'..='\u{E0FFF}')
}

/// The letters after which Arabic letters do not join, and the signs that are
/// no letters.
fn ends_arabic_join(character: char) -> bool {
    matches!(character,
        '\u{600}'..='\u{61F}' | '\u{621}'..='\u{625}' | '\u{627}' | '\u{629}' | '\u{62F}'..='\u{632}'
        | '\u{648}' | '\u{660}'..='\u{66D}' | '\u{671}'..='\u{677}' | '\u{688}'..='\u{699}'
        | '\u{6C0}' | '\u{6C3}'..='\u{6CB}' | '\u{6CD}' | '\u{6CF}' | '\u{6D2}'..='\u{6D5}'
        | '\u{6DD}' | '\u{6DE}' | '\u{6E9}' | '\u{6EE}'..='\u{6F9}')
}

fn is_arabic(character: char) -> bool {
    matches!(character, '\u{600}'..='\u{6FF}')
}

/// The sign that takes the vowel off a letter of India or Sri Lanka, which
/// then joins the next.
fn is_virama(character: char) -> bool {
    matches!(
        character,
        '\u{94D}'
            | '\u{9CD}'
            | '\u{A4D}'
            | '\u{ACD}'
            | '\u{B4D}'
            | '\u{BCD}'
            | '\u{C4D}'
            | '\u{CCD}'
            | '\u{D4D}'
            | '\u{DCA}'
    )
}

/// A symbol that a selector makes an emoji, or back a character of a text.
fn is_symbol(character: char) -> bool {
    matches!(character,
        '©' | '®' | '‼' | '⁉' | '™' | 'ℹ' | '↔'..='↙' | '↩' | '↪' | '⌚' | '⌛' | '⌨' | '⏏'
        | '⏩'..='⏳' | '⏸'..='⏺' | 'Ⓜ' | '▪' | '▫' | '▶' | '◀' | '◻'..='◾' | '\u{2600}'..='\u{27BF}'
        | '⤴' | '⤵' | '⬅'..='⬇' | '⬛' | '⬜' | '⭐' | '⭕' | '〰' | '〽' | '㊗' | '㊙'
        | '\u{1F000}'..='\u{1FAFF}')
}

fn is_hangul(character: char) -> bool {
    matches!(character,
        '\u{1100}'..='\u{115E}' | '\u{1161}'..='\u{11FF}' | '\u{A960}'..='\u{A97C}'
        | '\u{AC00}'..='\u{D7FB}')
}

fn is_ideograph(character: char) -> bool {
    matches!(character,
        '々' | '\u{3400}'..='\u{9FFF}' | '\u{F900}'..='\u{FAFF}' | '\u{20000}'..='\u{3FFFD}')
}

/// Whether `character`, which is not drawn by itself, changes how its
/// neighbours are: it joins emoji or letters, or makes an emoji of a symbol.
/// `previous` leaves out the vowel marks of Arabic.
fn shapes_neighbours(previous: char, character: char, next: Option<char>) -> bool {
    let arabic_joins = is_arabic(previous) && !ends_arabic_join(previous);
    match character {
        EMOJI_SELECTOR | TEXT_SELECTOR => is_symbol(previous) || next == Some('\u{20E3}'),
        // Typed after a letter that would not join as well, out of habit.
        '\u{200C}' => {
            matches!(previous, '\u{900}'..='\u{DFF}')
                || (is_arabic(previous) && previous.is_alphabetic())
        }
        '\u{200D}' => {
            is_virama(previous)
                || next.is_some_and(is_virama)
                || (arabic_joins && !next.is_some_and(|next| is_arabic(next) && next != '\u{6D4}'))
                || (next.is_some_and(is_symbol)
                    && (is_symbol(previous) || previous == EMOJI_SELECTOR))
        }
        '\u{180B}'..='\u{180F}' => matches!(previous, '\u{1820}'..='\u{18AA}'),
        '\u{1161}'..='\u{11FF}' | '\u{D7B0}'..='\u{D7FF}' => is_hangul(previous),
        // Chooses between two drawings of an ideograph.
        '\u{E0100}'..='\u{E01EF}' => is_ideograph(previous),
        _ => false,
    }
}

/// The flags written with letters that do not show after a black one: England,
/// Scotland and Wales.
const FLAGS: [&str; 3] = [
    "\u{E0067}\u{E0062}\u{E0065}\u{E006E}\u{E0067}\u{E007F}",
    "\u{E0067}\u{E0062}\u{E0073}\u{E0063}\u{E0074}\u{E007F}",
    "\u{E0067}\u{E0062}\u{E0077}\u{E006C}\u{E0073}\u{E007F}",
];

/// The characters of `text`, each with whether it is there without showing.
fn seen(text: &str) -> impl Iterator<Item = (char, bool)> {
    let mut rest = text.chars();
    let mut previous = ' ';
    let mut of_flag = 0;
    std::iter::from_fn(move || {
        let character = rest.next()?;
        if of_flag > 0 {
            of_flag -= 1;
            return Some((character, false));
        }
        if character == '🏴' {
            let flag = FLAGS.iter().find(|flag| rest.as_str().starts_with(**flag));
            of_flag = flag.map_or(0, |flag| flag.chars().count());
        }
        let hidden =
            is_hidden(character) && !shapes_neighbours(previous, character, rest.clone().next());
        if !matches!(character, '\u{64B}'..='\u{65F}' | '\u{670}') {
            previous = character;
        }
        Some((character, hidden))
    })
}

/// A name of the file, with a mark for each character that does not show, so
/// that one which holds some is not taken for another: `·`, or `␣` for a space
/// at either end or one that is not the usual space.
pub fn name(text: &str) -> String {
    let start = text.len() - text.trim_start_matches(' ').len();
    let end = text.trim_end_matches(' ').len();
    let mut offset = 0;
    seen(text)
        .map(|(character, hidden)| {
            let position = offset;
            offset += character.len_utf8();
            match character {
                _ if hidden => '·',
                ' ' if position < start || position >= end => '␣',
                ' ' => ' ',
                other => mark_of_space(other),
            }
        })
        .collect()
}

/// The mark of a blank that is not the usual space, or `character`.
fn mark_of_space(character: char) -> char {
    if character == '\u{2800}' || character.is_whitespace() {
        '␣'
    } else {
        character
    }
}

/// `text` followed by the spaces that bring it to `width` columns.
pub fn pad(text: &str, width: usize) -> String {
    let missing = width.saturating_sub(self::width(text));
    format!("{text}{}", " ".repeat(missing))
}

/// `text` to print outside the interface, such as an error that quotes a file,
/// or to read in full: its lines stay, and a mark takes the place of a
/// character that does not show, would steer the terminal or would turn the
/// reading order around.
pub fn printable(text: &str) -> String {
    seen(text)
        .map(|(character, hidden)| {
            if hidden && character != '\n' {
                '·'
            } else {
                character
            }
        })
        .collect()
}

/// A text of several lines to read in full: as [`printable`], with its tabs as
/// spaces and the line ends of Windows as any other.
pub fn readable(text: &str) -> String {
    printable(&text.replace("\r\n", "\n").replace('\t', "    "))
}

/// SQL of the file to read in full: as [`readable`], its unusual spaces marked
/// as those of a name.
pub fn definition(text: &str) -> String {
    readable(text)
        .chars()
        .map(|character| match character {
            ' ' | '\n' => character,
            other => mark_of_space(other),
        })
        .collect()
}

/// Whether `text` holds a character that does not show, past its tabs and its
/// line ends.
pub fn holds_hidden(text: &str) -> bool {
    let text = text.replace("\r\n", "\n");
    seen(&text).any(|(character, hidden)| hidden && !matches!(character, '\n' | '\t'))
}

/// The longest JSON that is indented, in bytes: a longer one reads as it is
/// stored.
const LONGEST_INDENTED: usize = 1 << 20;

/// A cell in full: text keeps its lines, nested values are indented JSON.
pub fn cell_full(cell: &Cell) -> String {
    match cell {
        Cell::Text(text) => text.clone(),
        Cell::Nested(json) if json.len() <= LONGEST_INDENTED => json_text::indented(json),
        Cell::Nested(json) => json.clone(),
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
    if text.len() > LONGEST_INDENTED || !text.trim_start().starts_with(['{', '[']) {
        return None;
    }
    let value: serde_json::Value = serde_json::from_str(text).ok()?;
    let written = serde_json::to_string(&value).ok()?;
    if written != json_text::compact(text) {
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

/// The width `text` takes in a terminal.
pub fn width(text: &str) -> usize {
    UnicodeWidthStr::width(text)
}

/// The variation selector that shows the character before it as an emoji.
const EMOJI_SELECTOR: char = '\u{FE0F}';

/// The one that shows it as a character of a text.
const TEXT_SELECTOR: char = '\u{FE0E}';

/// The columns `character` adds to a text.
fn character_width(character: char) -> usize {
    match character {
        // Makes an emoji, two columns wide, of a character of one.
        EMOJI_SELECTOR => 1,
        // One that is not drawn measures as a column inside a text.
        _ => character.width().unwrap_or(1),
    }
}

/// The parts of `text` that lines of at most `width` columns hold, the first
/// of which already has `used` ones taken; `used` is then what the last takes.
/// An emoji keeps its selector.
pub fn wrap(text: &str, width: usize, used: &mut usize) -> Vec<String> {
    let mut lines = Vec::new();
    let mut line = String::new();
    let mut characters = text.chars().peekable();
    while let Some(character) = characters.next() {
        let character_width = character_width(character);
        let selector = characters.peek() == Some(&EMOJI_SELECTOR);
        let needed = character_width + usize::from(selector);
        if *used > 0 && *used + needed > width && character != EMOJI_SELECTOR {
            lines.push(std::mem::take(&mut line));
            *used = 0;
        }
        line.push(character);
        *used += character_width;
    }
    lines.push(line);
    lines
}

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
        let character_width = character_width(character);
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
    fn the_start_of_a_cell_is_its_line_cut() {
        let long = "abc déf データ👨\u{200D}👩\u{200D}👧 \u{200B}x\n\t".repeat(200);
        let json = format!(
            "{{\"a b\": [1, 2, \"x  y\"], \"c\": \"{}\"}}",
            "é ".repeat(900)
        );
        let cells = [
            Cell::Null,
            Cell::Boolean(true),
            Cell::Number("-12.5".into()),
            Cell::Number("123456789".repeat(100)),
            Cell::Text(String::new()),
            Cell::Text("short".into()),
            Cell::Text("🏴\u{E0067}\u{E0062}\u{E0065}\u{E006E}\u{E0067}\u{E007F}!".into()),
            Cell::Text(long),
            Cell::Nested("[1, 2,\n 3]".into()),
            Cell::Nested(json),
        ];
        for cell in &cells {
            for limit in [0, 1, 2, 5, 10, 39, 40, 41, 200] {
                let expected = truncate(&cell_line(cell), limit);
                assert_eq!(cell_start(cell, limit), expected, "{limit}");
            }
        }
    }

    #[test]
    fn a_start_that_takes_no_room_is_cut_where_it_is() {
        let marks = Cell::Text(format!("e{}", "\u{301}".repeat(1_000_000)));
        let start = cell_start(&marks, 10);
        assert!(
            start.ends_with('…') && start.len() < 1000,
            "{}",
            start.len()
        );
        let spaces = Cell::Nested(format!("[{}1]", " ".repeat(1_000_000)));
        assert_eq!(cell_start(&spaces, 10), "[…");
    }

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
        assert_eq!(cell_line(&Cell::Nested("[1, 2]".into())), "[1,2]");
    }

    #[test]
    fn a_cell_in_full_keeps_its_lines() {
        assert_eq!(cell_full(&Cell::Text("a\nb".into())), "a\nb");
        assert_eq!(
            cell_full(&Cell::Nested("{\"a\":1}".into())),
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

    #[test]
    fn wrapping_cuts_at_the_width() {
        assert_eq!(wrap("abcdef", 4, &mut 0), ["abcd", "ef"]);
        assert_eq!(wrap("abcdef", 4, &mut 3), ["a", "bcde", "f"]);
        assert_eq!(wrap("abcdef", 4, &mut 4), ["", "abcd", "ef"]);
        assert_eq!(wrap("", 4, &mut 0), [""]);
        assert_eq!(wrap("日本語", 4, &mut 0), ["日本", "語"]);
        assert_eq!(wrap("ab❤\u{FE0F}c", 3, &mut 0), ["ab", "❤\u{FE0F}c"]);
        assert_eq!(wrap("日本", 1, &mut 0), ["日", "本"]);
    }

    #[test]
    fn a_name_shows_what_would_not_be_seen_in_it() {
        assert_eq!(name("order items"), "order items");
        assert_eq!(name("orders\u{200B}"), "orders·");
        assert_eq!(name("or\u{202E}ders\u{2066}"), "or·ders·");
        assert_eq!(name("orders\n\u{3164}\u{E0041}"), "orders···");
        assert_eq!(name(" orders "), "␣orders␣");
        assert_eq!(name("order\u{A0}items\u{3000}"), "order␣items␣");
        assert_eq!(name("orders\u{FE0F}"), "orders·");
        assert_eq!(name(""), "");
    }

    /// The characters that join letters or emoji change how they are drawn.
    #[test]
    fn a_name_keeps_the_joiners_its_script_needs() {
        for text in [
            "e\u{301}te\u{301}",
            "👩\u{200D}👩\u{200D}👧",
            "👩🏽\u{200D}💻",
            "❤\u{FE0F}\u{200D}🔥",
            "1\u{FE0F}\u{20E3}",
            "می\u{200C}خواهم",
            "کار\u{200C}ها",
            "صفحه\u{200C}۱۲",
            "র\u{200C}্যাব",
            "葛\u{E0100}城市",
            "क्\u{200D}ष",
            "क्\u{200D}",
            "ه\u{200D}.ش",
            "ශ්\u{200D}රී",
            "র\u{200D}্য",
            "🏴\u{E0067}\u{E0062}\u{E0065}\u{E006E}\u{E0067}\u{E007F}",
            "\u{1112}\u{1161}\u{11AB}",
            "ᠮᠣᠩᠭᠣᠯ\u{180E}ᠠ",
        ] {
            assert_eq!(name(text), text);
        }
        assert_eq!(name("a\u{200D}b"), "a·b");
        assert_eq!(name("👩\u{200D}"), "👩·");
        // Joiners between letters that would join, or not, all the same.
        assert_eq!(name("کار\u{200C}\u{200C}ها"), "کار\u{200C}·ها");
        assert_eq!(name("葛\u{E0100}\u{E0101}"), "葛\u{E0100}·");
        assert_eq!(name("न\u{200D}म"), "न·म");
        assert_eq!(name("\u{200C}می"), "·می");
        assert_eq!(name("a→\u{FE0E}b"), "a→·b");
        assert_eq!(name("orders\u{1161}"), "orders·");
        assert_eq!(name("🏴\u{E0067}\u{E007F}"), "🏴··");
    }

    #[test]
    fn ordinary_text_holds_nothing_hidden() {
        for text in [
            "déjà vu, 10\u{A0}000\u{202F}€",
            "line\r\nline\tend",
            "葛\u{E0100}城市",
            "می\u{200C}خواهم",
            "ශ්\u{200D}රී ලංකා",
            "👨\u{200D}👩\u{200D}👧 ❤\u{FE0F}",
        ] {
            assert!(!holds_hidden(text), "{text:?}");
        }
        assert!(holds_hidden("a\rb"));
        assert!(holds_hidden("ok\u{E0101}\u{E0155}\u{E0160}"));
        assert!(holds_hidden("or\u{202E}ders"));
    }

    #[test]
    fn a_printed_text_shows_what_has_no_width() {
        assert_eq!(printable("no table sa\u{200B}les\n"), "no table sa·les\n");
    }
}
