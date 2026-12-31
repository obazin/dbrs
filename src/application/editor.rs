//! The SQL editor: a text with vim's normal and insert modes. It has the
//! motions, `d`, `c` and `y` with a motion or doubled, `x`, `p` and undo;
//! not the text objects, registers or visual modes.

use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui_textarea::{CursorMove, TextArea};

use super::motion::Motion;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum EditorMode {
    #[default]
    Normal,
    Insert,
}

#[derive(Default)]
pub struct SqlEditor {
    area: TextArea<'static>,
    pub mode: EditorMode,
    /// The statement of the rows on screen, as it was last written here.
    written: String,
    /// The last text cut or copied.
    kept: String,
    /// The first line and the first column on screen: drawing state.
    pub line_offset: usize,
    pub column_offset: usize,
}

impl SqlEditor {
    pub fn lines(&self) -> &[String] {
        self.area.lines()
    }

    pub fn text(&self) -> String {
        self.area.lines().join("\n")
    }

    pub fn is_blank(&self) -> bool {
        self.lines().iter().all(|line| line.trim().is_empty())
    }

    /// Whether the text is no longer the statement of the rows on screen.
    pub fn is_edited(&self) -> bool {
        self.text() != self.written
    }

    /// The cursor's line and character, from 0.
    pub fn cursor(&self) -> (usize, usize) {
        let cursor = self.area.cursor();
        (cursor.0, cursor.1)
    }

    /// Replaces the text, as an edit of the user's.
    pub fn set_text(&mut self, text: &str) {
        self.area = TextArea::from(text.lines());
        self.mode = EditorMode::Normal;
        self.line_offset = 0;
        self.column_offset = 0;
    }

    /// Shows `statement`, which gives the rows on screen. A text that already
    /// reads so keeps its cursor and its undo.
    pub(super) fn write(&mut self, statement: &str) {
        let statement = statement.lines().collect::<Vec<_>>().join("\n");
        if self.text() != statement {
            self.set_text(&statement);
        }
        self.written = statement;
    }

    pub(super) fn insert(&mut self, key: KeyEvent) {
        self.area.input(key);
    }

    pub(super) fn leave_insert(&mut self) {
        self.mode = EditorMode::Normal;
        self.move_columns(-1);
    }

    pub(super) fn apply_motion(&mut self, motion: Motion) {
        let (line, _) = self.cursor();
        match motion {
            Motion::Columns(delta) => self.move_columns(delta),
            Motion::FirstColumn => self.area.move_cursor(CursorMove::Head),
            Motion::LastColumn => self.area.move_cursor(CursorMove::End),
            Motion::Rows(_) => {
                let target = motion.in_list(line, self.lines().len());
                let (step, count) = if target > line {
                    (CursorMove::Down, target - line)
                } else {
                    (CursorMove::Up, line - target)
                };
                self.repeat(step, count);
            }
            Motion::ToRow(_) | Motion::LastRow => {
                self.jump(motion.in_list(line, self.lines().len()), 0);
            }
        }
        self.stay_on_a_character();
    }

    pub(super) fn handle_normal_key(&mut self, key: KeyEvent, count: usize) {
        if key.modifiers.contains(KeyModifiers::CONTROL) {
            if key.code == KeyCode::Char('r') {
                self.area.redo();
            }
            return;
        }
        let KeyCode::Char(character) = key.code else {
            return;
        };
        if let Some(step) = word_motion(character) {
            self.repeat(step, count);
            self.stay_on_a_character();
            return;
        }
        match character {
            '^' => self.move_to_text(),
            'x' => {
                let _ = self.operate('d', 'l', count);
            }
            'D' => {
                let _ = self.operate('d', '$', 1);
            }
            'C' => {
                let _ = self.operate('c', '$', 1);
            }
            'p' => self.put(),
            'u' => {
                self.area.undo();
                self.stay_on_a_character();
            }
            _ => self.enter_insert(character),
        }
    }

    /// The keys that go to insert mode.
    fn enter_insert(&mut self, character: char) {
        match character {
            'i' => {}
            'a' => self.move_past_character(),
            'I' => self.move_to_text(),
            'A' => self.area.move_cursor(CursorMove::End),
            'o' => {
                self.area.move_cursor(CursorMove::End);
                self.area.insert_newline();
            }
            'O' => {
                self.area.move_cursor(CursorMove::Head);
                self.area.insert_newline();
                self.area.move_cursor(CursorMove::Up);
            }
            _ => return,
        }
        self.mode = EditorMode::Insert;
    }

    /// `d`, `c` or `y` over `target`: a motion, or the operator again for
    /// whole lines. Gives the text when it was copied.
    pub(super) fn operate(&mut self, operator: char, target: char, count: usize) -> Option<String> {
        let start = self.cursor();
        let end = if target == operator {
            return self.operate_on_lines(operator, count);
        } else {
            self.end_of(target, count)?
        };
        let (from, to) = (start.min(end), start.max(end));
        self.take(operator, from, to);
        match operator {
            'c' => self.mode = EditorMode::Insert,
            _ => self.stay_on_a_character(),
        }
        (operator == 'y').then(|| self.kept.clone())
    }

    /// Where an operator over the motion `target` stops, the cursor having
    /// moved there; `None` when it is not a motion.
    fn end_of(&mut self, target: char, count: usize) -> Option<(usize, usize)> {
        let (line, column) = self.cursor();
        match target {
            // `cw` and `dw` on the last word of a line stop at its end.
            'w' => {
                self.repeat(CursorMove::WordForward, count);
                let length = self.line_length(line);
                if self.cursor().0 > line && count == 1 {
                    return Some((line, length));
                }
            }
            'e' => {
                self.repeat(CursorMove::WordEnd, count);
                self.move_past_character();
            }
            'b' => self.repeat(CursorMove::WordBack, count),
            '0' => return Some((line, 0)),
            '$' => return Some((line, self.line_length(line))),
            'h' => return Some((line, column.saturating_sub(count))),
            'l' => return Some((line, (column + count).min(self.line_length(line)))),
            _ => return None,
        }
        Some(self.cursor())
    }

    fn operate_on_lines(&mut self, operator: char, count: usize) -> Option<String> {
        let (first, column) = self.cursor();
        let last = (first + count.max(1) - 1).min(self.lines().len() - 1);
        let text = self.lines()[first..=last].join("\n") + "\n";
        match operator {
            'y' => {
                self.kept = text.clone();
                self.jump(first, column);
                return Some(text);
            }
            // The first line stays, empty, to type in.
            'c' => {
                self.take('c', (first, 0), (last, self.line_length(last)));
                self.mode = EditorMode::Insert;
            }
            _ => {
                let end = (last, self.line_length(last));
                if last + 1 < self.lines().len() {
                    self.take('d', (first, 0), (last + 1, 0));
                } else if first > 0 {
                    self.take('d', (first - 1, self.line_length(first - 1)), end);
                } else {
                    self.take('d', (0, 0), end);
                }
                self.area.move_cursor(CursorMove::Head);
            }
        }
        self.kept = text;
        None
    }

    /// Cuts, or copies for `y`, the text between two places.
    fn take(&mut self, operator: char, from: (usize, usize), to: (usize, usize)) {
        self.jump(from.0, from.1);
        self.area.start_selection();
        self.jump(to.0, to.1);
        if operator == 'y' {
            self.area.copy();
            self.area.cancel_selection();
            self.jump(from.0, from.1);
        } else {
            self.area.cut();
        }
        if from != to {
            self.kept = self.area.yank_text();
        }
    }

    /// Pastes after the cursor, or below its line what was taken by lines.
    fn put(&mut self) {
        let kept = self.kept.clone();
        if let Some(lines) = kept.strip_suffix('\n') {
            self.area.move_cursor(CursorMove::End);
            self.area.insert_str(format!("\n{lines}"));
        } else {
            self.move_past_character();
            self.area.insert_str(kept);
        }
    }

    fn repeat(&mut self, step: CursorMove, count: usize) {
        for _ in 0..count {
            let before = self.cursor();
            self.area.move_cursor(step);
            if self.cursor() == before {
                break;
            }
        }
    }

    fn jump(&mut self, line: usize, column: usize) {
        let bounded = |value: usize| u16::try_from(value).unwrap_or(u16::MAX);
        self.area
            .move_cursor(CursorMove::Jump(bounded(line), bounded(column)));
    }

    /// Moves inside the line, never to another one.
    fn move_columns(&mut self, delta: isize) {
        let (line, column) = self.cursor();
        let target = column.saturating_add_signed(delta);
        self.jump(line, target.min(self.line_length(line)));
        self.stay_on_a_character();
    }

    fn move_past_character(&mut self) {
        let (line, column) = self.cursor();
        self.jump(line, (column + 1).min(self.line_length(line)));
    }

    fn move_to_text(&mut self) {
        let (line, _) = self.cursor();
        let indent = self.lines()[line]
            .chars()
            .take_while(|character| character.is_whitespace())
            .count();
        self.jump(line, indent);
        self.stay_on_a_character();
    }

    /// In normal mode the cursor is on a character, not past the last one.
    fn stay_on_a_character(&mut self) {
        let (line, column) = self.cursor();
        let last = self.line_length(line).saturating_sub(1);
        if self.mode == EditorMode::Normal && column > last {
            self.jump(line, last);
        }
    }

    fn line_length(&self, line: usize) -> usize {
        self.lines()
            .get(line)
            .map_or(0, |line| line.chars().count())
    }
}

/// The motions by word and by block that only the editor has.
fn word_motion(character: char) -> Option<CursorMove> {
    match character {
        'w' => Some(CursorMove::WordForward),
        'b' => Some(CursorMove::WordBack),
        'e' => Some(CursorMove::WordEnd),
        '}' => Some(CursorMove::ParagraphForward),
        '{' => Some(CursorMove::ParagraphBack),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn editor(text: &str) -> SqlEditor {
        let mut editor = SqlEditor::default();
        editor.set_text(text);
        editor
    }

    fn press(editor: &mut SqlEditor, keys: &str) {
        for character in keys.chars() {
            let key = KeyEvent::new(KeyCode::Char(character), KeyModifiers::NONE);
            match editor.mode {
                EditorMode::Normal => editor.handle_normal_key(key, 1),
                EditorMode::Insert => editor.insert(key),
            }
        }
    }

    #[test]
    fn operators_take_words_ends_and_lines() {
        let mut one = editor("SELECT a, b\nFROM t\nWHERE x");
        assert_eq!(one.operate('d', 'w', 1), None);
        assert_eq!(one.lines()[0], "a, b");
        one.operate('d', '$', 1);
        assert_eq!(one.lines()[0], "");
        one.operate('d', 'd', 2);
        assert_eq!(one.text(), "WHERE x");
        one.operate('d', 'd', 9);
        assert_eq!(one.text(), "");
        one.operate('d', 'd', 1);
        assert_eq!(one.text(), "", "an empty text has nothing to delete");
    }

    #[test]
    fn a_word_is_changed_up_to_the_end_of_its_line() {
        let mut one = editor("FROM t\nWHERE x");
        press(&mut one, "w");
        one.operate('c', 'w', 1);
        press(&mut one, "orders");
        assert_eq!(one.text(), "FROM orders\nWHERE x");
    }

    #[test]
    fn copied_lines_go_below_and_copied_words_after_the_cursor() {
        let mut one = editor("ab\ncd");
        assert_eq!(one.operate('y', 'y', 1).as_deref(), Some("ab\n"));
        press(&mut one, "p");
        assert_eq!(one.text(), "ab\nab\ncd");
        let mut two = editor("ab cd");
        assert_eq!(two.operate('y', 'e', 1).as_deref(), Some("ab"));
        two.apply_motion(Motion::LastColumn);
        press(&mut two, "p");
        assert_eq!(two.text(), "ab cdab");
    }

    #[test]
    fn the_cursor_stays_on_a_character_in_normal_mode() {
        let mut one = editor("abc\nx");
        one.apply_motion(Motion::LastColumn);
        assert_eq!(one.cursor(), (0, 2));
        one.apply_motion(Motion::Rows(5));
        assert_eq!(one.cursor(), (1, 0));
        one.apply_motion(Motion::Columns(-9));
        assert_eq!(one.cursor(), (1, 0), "h stays in its line");
        press(&mut one, "a!");
        assert_eq!(one.text(), "abc\nx!");
    }

    #[test]
    fn a_written_statement_is_edited_once_it_changes() {
        let mut one = SqlEditor::default();
        one.write("SELECT 1;\n");
        assert!(!one.is_edited());
        press(&mut one, "x");
        assert!(one.is_edited());
    }
}
