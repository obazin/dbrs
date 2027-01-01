//! What each key does. [`Application::handle_key`] routes a key by the mode:
//! a popup, a line being typed, the editor's insert mode, or normal mode,
//! where a key can carry a count (`5j`) or follow a prefix (`gd`, `Ctrl+w +`)
//! and what is not bound everywhere goes to the focused panel.

use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use super::motion::Motion;
use super::panels::Direction;
use super::{Application, CommandLine, EditorMode, Focus, Mode, Popup, Tab};

/// The largest count that can be typed.
const LARGEST_COUNT: usize = 999_999;

/// The first key of a sequence.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Prefix {
    /// `g`
    Go,
    /// `z`
    Columns,
    /// `Ctrl+w`
    Window,
    /// `y` on the rows, which has copied the value already.
    Copy,
    /// `d`, `c` or `y` in the editor, with the count typed before it.
    Operator(char, usize),
}

/// The keys of a sequence typed so far.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Pending {
    pub count: Option<usize>,
    pub prefix: Option<Prefix>,
}

impl Pending {
    /// The keys as typed, for the status line.
    pub fn text(&self) -> String {
        let count = |count: Option<usize>| count.map(|count| count.to_string()).unwrap_or_default();
        match self.prefix {
            None => count(self.count),
            Some(Prefix::Go) => count(self.count) + "g",
            Some(Prefix::Columns) => count(self.count) + "z",
            Some(Prefix::Window) => count(self.count) + "^w",
            Some(Prefix::Copy) => count(self.count) + "y",
            Some(Prefix::Operator(operator, times)) => {
                let times = (times > 1).then_some(times);
                format!("{}{operator}{}", count(times), count(self.count))
            }
        }
    }

    /// Adds a digit to the count, when `key` is one: a count never starts
    /// with 0, which is a motion.
    fn add_digit(&mut self, key: KeyEvent) -> bool {
        let digits_are_counts = matches!(self.prefix, None | Some(Prefix::Operator(..)));
        let KeyCode::Char(character) = key.code else {
            return false;
        };
        let Some(digit) = character.to_digit(10) else {
            return false;
        };
        let plain = !key
            .modifiers
            .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT);
        if !digits_are_counts || !plain || (digit == 0 && self.count.is_none()) {
            return false;
        }
        let count = self.count.unwrap_or(0) * 10 + digit as usize;
        self.count = Some(count.min(LARGEST_COUNT));
        true
    }
}

impl Application {
    pub fn handle_key(&mut self, key: KeyEvent) {
        if self.has_warning() {
            self.status = None;
        }
        if key.modifiers.contains(KeyModifiers::CONTROL) {
            match key.code {
                KeyCode::Char('q') => {
                    self.should_quit = true;
                    return;
                }
                KeyCode::Char('c') => {
                    self.interrupt();
                    return;
                }
                _ => {}
            }
        }
        match self.mode() {
            Mode::Popup => self.handle_popup_key(key),
            Mode::Command => self.handle_command_key(key),
            Mode::Search => self.handle_search_key(key),
            Mode::Filter => self.handle_filter_key(key),
            Mode::Insert => self.handle_insert_key(key),
            Mode::Normal => self.handle_normal_key(key),
        }
    }

    /// `Ctrl+c`: leaves what is being typed or shown over the panels, or
    /// cancels what runs. It never quits.
    fn interrupt(&mut self) {
        if self.mode() != Mode::Normal {
            self.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
        } else if !self.cancel_everything() {
            self.pending = Pending::default();
            self.inform("nothing is running; q quits");
        }
    }

    fn handle_normal_key(&mut self, key: KeyEvent) {
        if self.pending.add_digit(key) {
            return;
        }
        let Pending { count, prefix } = std::mem::take(&mut self.pending);
        if let Some(prefix) = prefix {
            self.handle_sequence(prefix, key, count);
            return;
        }
        if self.start_sequence(key, count) || self.handle_global_key(key) {
            return;
        }
        let page = usize::from(self.panels.drawn.page_height);
        match Motion::of(key, count, page) {
            Some(motion) => self.apply_motion(motion),
            None => self.handle_panel_key(key, count),
        }
    }

    /// Keeps `key` when it only starts a sequence.
    fn start_sequence(&mut self, key: KeyEvent, count: Option<usize>) -> bool {
        let control = key.modifiers.contains(KeyModifiers::CONTROL);
        let times = count.unwrap_or(1);
        let (count, prefix) = match key.code {
            KeyCode::Char('w') if control => (count, Prefix::Window),
            _ if control => return false,
            KeyCode::Char('g') => (count, Prefix::Go),
            KeyCode::Char('z') if self.focus == Focus::Results => (count, Prefix::Columns),
            KeyCode::Char(operator @ ('d' | 'c' | 'y')) if self.focus == Focus::Editor => {
                (None, Prefix::Operator(operator, times))
            }
            _ => return false,
        };
        self.pending = Pending {
            count,
            prefix: Some(prefix),
        };
        true
    }

    fn handle_sequence(&mut self, prefix: Prefix, key: KeyEvent, count: Option<usize>) {
        if key.code == KeyCode::Esc {
            return;
        }
        let KeyCode::Char(character) = key.code else {
            self.handle_normal_key(key);
            return;
        };
        match prefix {
            Prefix::Go => self.handle_go_key(character, count),
            Prefix::Columns => self.handle_columns_key(character),
            Prefix::Window => self.handle_window_key(character, count.unwrap_or(1)),
            Prefix::Operator(operator, times) => {
                let times = times.saturating_mul(count.unwrap_or(1));
                if let Some(copied) = self.editor.operate(operator, character, times) {
                    self.copy(copied, "the text");
                }
            }
            Prefix::Copy if character == 'y' => self.copy_row(),
            Prefix::Copy => self.handle_normal_key(key),
        }
    }

    /// The key after `g`.
    fn handle_go_key(&mut self, character: char, count: Option<usize>) {
        match character {
            'g' => self.apply_motion(Motion::ToRow(count.unwrap_or(1).saturating_sub(1))),
            '1' => self.focus = Focus::Schema,
            '2' => self.focus = Focus::History,
            '3' => self.focus = Focus::Editor,
            '4' => self.focus = Focus::Results,
            'd' => self.follow(),
            'r' => self.list_references(),
            'i' => self.go_forward(),
            _ => {}
        }
    }

    /// The keys that work in every panel; says whether `key` is one.
    fn handle_global_key(&mut self, key: KeyEvent) -> bool {
        if key.modifiers.contains(KeyModifiers::CONTROL) {
            let KeyCode::Char(character) = key.code else {
                return false;
            };
            if character == 'o' {
                self.go_back();
                return true;
            }
            let direction = Direction::of_key(character);
            if let Some(direction) = direction {
                self.focus_towards(direction);
            }
            return direction.is_some();
        }
        match key.code {
            KeyCode::Char('q') => self.should_quit = true,
            KeyCode::Char('?') => self.popup = Some(Popup::Help { scroll: 0 }),
            KeyCode::Char(':') => self.command_line = Some(CommandLine::default()),
            KeyCode::Char('+') => self.panels.zoomed = !self.panels.zoomed,
            KeyCode::Char(']') => self.cycle_tab(1),
            KeyCode::Char('[') => self.cycle_tab(-1),
            KeyCode::Tab => self.cycle_focus(1),
            KeyCode::BackTab => self.cycle_focus(-1),
            KeyCode::F(5) => self.run_editor(),
            KeyCode::Esc => self.dismiss(),
            _ => return false,
        }
        true
    }

    /// `Esc` in normal mode takes away one thing: what the tab waits for, the
    /// filter of the relations, the search, the marks, then the message.
    fn dismiss(&mut self) {
        if self.cancel_visible() {
            return;
        }
        if self.focus == Focus::Schema && !self.filter.is_empty() {
            self.set_filter(String::new());
        } else if !self.search.text.is_empty() {
            self.search.text.clear();
        } else if !self.results.unmark() {
            self.status = None;
        }
    }

    fn apply_motion(&mut self, motion: Motion) {
        match self.focus {
            Focus::Schema => self.move_sidebar(motion),
            Focus::History => {
                self.history.selected =
                    motion.in_list(self.history.selected, self.history.entries.len());
            }
            Focus::Editor => self.editor.apply_motion(motion),
            Focus::Results => self.move_in_tab(motion),
        }
    }

    fn move_in_tab(&mut self, motion: Motion) {
        match self.tab {
            Tab::Results => {
                if let Some(grid) = self.results.grid.as_mut() {
                    motion.in_grid(grid);
                }
                self.load_more_if_near_end();
            }
            Tab::Summary => {
                if let Some(grid) = self.summary.ready_mut() {
                    motion.in_grid(grid);
                }
            }
            Tab::Structure => {
                let count = self
                    .details
                    .ready()
                    .map_or(0, |details| details.columns.len());
                self.structure_selected = motion.in_list(self.structure_selected, count);
            }
            Tab::Explain => {
                let count = self.plan.ready().map_or(0, |plan| plan.steps.len());
                self.plan_selected = motion.in_list(self.plan_selected, count);
            }
            Tab::Relations => self.move_in_relations(motion),
            Tab::Chart => {}
        }
    }

    fn handle_panel_key(&mut self, key: KeyEvent, count: Option<usize>) {
        match self.focus {
            Focus::Schema => self.handle_schema_key(key),
            Focus::History => self.handle_history_key(key),
            Focus::Editor => self.handle_editor_key(key, count.unwrap_or(1)),
            Focus::Results => self.handle_tab_key(key, count.unwrap_or(1)),
        }
    }

    fn handle_history_key(&mut self, key: KeyEvent) {
        let Some(sql) = self.history.selected_sql().map(str::to_string) else {
            return;
        };
        match key.code {
            KeyCode::Enter => {
                self.keep_draft(&sql);
                self.editor.set_text(&sql);
                self.focus = Focus::Editor;
                self.inform("Enter runs the statement");
            }
            KeyCode::Char('y') => self.copy(sql, "the statement"),
            KeyCode::Char('x') => self.history.remove_selected(),
            _ => {}
        }
    }

    fn handle_editor_key(&mut self, key: KeyEvent, count: usize) {
        if key.code == KeyCode::Enter {
            self.run_editor();
        } else {
            self.editor.handle_normal_key(key, count);
        }
    }

    fn handle_insert_key(&mut self, key: KeyEvent) {
        let runs = key
            .modifiers
            .intersects(KeyModifiers::ALT | KeyModifiers::CONTROL);
        match key.code {
            KeyCode::Esc => self.editor.leave_insert(),
            KeyCode::F(5) => {
                self.editor.mode = EditorMode::Normal;
                self.run_editor();
            }
            KeyCode::Enter if runs => {
                self.editor.mode = EditorMode::Normal;
                self.run_editor();
            }
            _ => self.editor.insert(key),
        }
    }

    fn handle_tab_key(&mut self, key: KeyEvent, count: usize) {
        match self.tab {
            Tab::Results => self.handle_rows_key(key, count),
            Tab::Structure => self.handle_structure_key(key),
            Tab::Summary => self.handle_summary_key(key),
            Tab::Chart if key.code == KeyCode::Char('r') => self.read_again(),
            Tab::Chart => self.handle_chart_key(key),
            Tab::Explain => self.handle_explain_key(key),
            Tab::Relations => self.handle_relations_key(key),
        }
    }

    fn handle_structure_key(&mut self, key: KeyEvent) {
        match key.code {
            KeyCode::Enter => self.open_referenced_by_column(),
            KeyCode::Char('K') => self.open_structure(),
            KeyCode::Char('y') => {
                let definition = self
                    .current_relation()
                    .and_then(|relation| relation.definition.clone());
                if let Some(definition) = definition {
                    self.copy(definition, "the definition");
                }
            }
            _ => {}
        }
    }

    fn handle_summary_key(&mut self, key: KeyEvent) {
        match key.code {
            _ if self.summary.is_loading() => {}
            KeyCode::Enter if self.summary.ready().is_some() => self.open_row(Tab::Summary),
            KeyCode::Enter | KeyCode::Char('r' | 'R') => self.run_summary(),
            _ => {}
        }
    }

    fn handle_explain_key(&mut self, key: KeyEvent) {
        match key.code {
            KeyCode::Enter if self.plan.ready().is_some() => self.open_step(),
            KeyCode::Enter => self.explain(false),
            KeyCode::Char('a') => self.explain(true),
            _ => {}
        }
    }

    /// The keys of a line being typed: gives the text after `key`, or `None`
    /// when the key does not edit it.
    pub(super) fn typed(text: &str, key: KeyEvent) -> Option<String> {
        let control = key.modifiers.contains(KeyModifiers::CONTROL);
        let mut text = text.to_string();
        match key.code {
            KeyCode::Char('u') if control => text.clear(),
            KeyCode::Char('w') if control => {
                let kept = text.trim_end().rfind(' ').map_or(0, |space| space + 1);
                text.truncate(kept);
            }
            KeyCode::Char(character) if !control => text.push(character),
            KeyCode::Backspace => {
                text.pop();
            }
            _ => return None,
        }
        Some(text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_keys_typed_so_far_read_as_typed() {
        let mut pending = Pending::default();
        let key = |character| KeyEvent::new(KeyCode::Char(character), KeyModifiers::NONE);
        assert!(!pending.add_digit(key('0')), "0 alone is a motion");
        assert!(pending.add_digit(key('1')));
        assert!(pending.add_digit(key('0')));
        assert_eq!(pending.text(), "10");
        pending.prefix = Some(Prefix::Go);
        assert!(!pending.add_digit(key('1')), "g1 is a panel");
        assert_eq!(pending.text(), "10g");
        let operator = Pending {
            count: Some(3),
            prefix: Some(Prefix::Operator('d', 2)),
        };
        assert_eq!(operator.text(), "2d3");
    }

    #[test]
    fn a_typed_line_erases_a_character_a_word_or_everything() {
        let control = |character| KeyEvent::new(KeyCode::Char(character), KeyModifiers::CONTROL);
        let erase = KeyEvent::new(KeyCode::Backspace, KeyModifiers::NONE);
        let typed = |text, key| Application::typed(text, key);
        assert_eq!(typed("where é", erase).as_deref(), Some("where "));
        assert_eq!(
            typed("where a b", control('w')).as_deref(),
            Some("where a ")
        );
        assert_eq!(typed("where", control('u')).as_deref(), Some(""));
        assert_eq!(typed("where", control('x')), None);
    }
}
