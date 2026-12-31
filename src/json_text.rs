//! JSON as text: written on one line or indented without being read into
//! values, so that a repeated key, the digits of a number and the order of the
//! keys stay as they are. The text is JSON already.

/// The deepest indentation, in levels: past it lines stop moving to the right,
/// so that a value nested a million times is not mostly spaces.
const DEEPEST_INDENTATION: usize = 32;

/// `json` without the spaces between its tokens.
pub fn compact(json: &str) -> String {
    let mut inside = InsideString::default();
    json.chars()
        .filter(|character| inside.read(*character) || !character.is_ascii_whitespace())
        .collect()
}

/// `json` with each item of a list or an object on its line.
pub fn indented(json: &str) -> String {
    let mut inside = InsideString::default();
    let mut text = String::with_capacity(json.len() * 2);
    let mut depth: usize = 0;
    let mut characters = json.chars().peekable();
    while let Some(character) = characters.next() {
        if inside.read(character) {
            text.push(character);
            continue;
        }
        match character {
            '{' | '[' => {
                text.push(character);
                while characters.next_if(char::is_ascii_whitespace).is_some() {}
                if let Some(closing) = characters.next_if(|next| matches!(next, '}' | ']')) {
                    text.push(closing);
                } else {
                    depth += 1;
                    start_line(&mut text, depth);
                }
            }
            '}' | ']' => {
                depth = depth.saturating_sub(1);
                start_line(&mut text, depth);
                text.push(character);
            }
            ',' => {
                text.push(character);
                start_line(&mut text, depth);
            }
            ':' => text.push_str(": "),
            _ if character.is_ascii_whitespace() => {}
            _ => text.push(character),
        }
    }
    text
}

fn start_line(text: &mut String, depth: usize) {
    text.push('\n');
    text.extend(std::iter::repeat_n("  ", depth.min(DEEPEST_INDENTATION)));
}

/// Whether the reading of a JSON text stands inside a string.
#[derive(Default)]
struct InsideString {
    inside: bool,
    escaped: bool,
}

impl InsideString {
    /// Whether `character`, the next one, is part of a string, its quotes
    /// included.
    fn read(&mut self, character: char) -> bool {
        if !self.inside {
            self.inside = character == '"';
            return self.inside;
        }
        match character {
            _ if self.escaped => self.escaped = false,
            '\\' => self.escaped = true,
            '"' => self.inside = false,
            _ => {}
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const JSON: &str = "{ \"a b\" : [1.50,\n true, \"x \\\" {y\" ],\"a b\":{ },\"c\":[]}";

    #[test]
    fn a_compact_text_loses_only_the_spaces_between_tokens() {
        assert_eq!(
            compact(JSON),
            "{\"a b\":[1.50,true,\"x \\\" {y\"],\"a b\":{},\"c\":[]}"
        );
    }

    #[test]
    fn an_indented_text_has_an_item_a_line() {
        assert_eq!(
            indented(JSON),
            "{\n  \"a b\": [\n    1.50,\n    true,\n    \"x \\\" {y\"\n  ],\n  \"a b\": {},\n  \"c\": []\n}"
        );
        assert_eq!(compact(&indented(JSON)), compact(JSON));
    }

    #[test]
    fn a_deep_text_does_not_grow_with_the_square_of_its_depth() {
        let deep = format!("{}{}", "[".repeat(100_000), "]".repeat(100_000));
        assert!(indented(&deep).len() < deep.len() * 100);
    }
}
