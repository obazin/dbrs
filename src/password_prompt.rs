//! The line a password is typed on, before the explorer opens: what each key
//! does to it. `main` reads the keys and shows nothing of them.

use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use crate::core::password::Password;

/// The longest password taken, in characters: one the CLI is given at once.
pub const LONGEST_PASSWORD: usize = 1024;

/// What a key led to.
#[derive(Debug, PartialEq, Eq)]
pub enum Answer {
    /// The password is not whole yet.
    Typing,
    Given(Password),
    /// What was typed is longer than [`LONGEST_PASSWORD`], and is forgotten.
    TooLong,
    /// No password will be given.
    Cancelled,
}

#[derive(Default)]
pub struct PasswordPrompt {
    typed: String,
    /// How many characters were typed past the longest password, and not kept.
    beyond: usize,
}

impl PasswordPrompt {
    pub fn handle_key(&mut self, key: KeyEvent) -> Answer {
        let control = key.modifiers.contains(KeyModifiers::CONTROL);
        match key.code {
            KeyCode::Esc => return Answer::Cancelled,
            KeyCode::Char('c' | 'd') if control => return Answer::Cancelled,
            KeyCode::Char('u') if control => *self = PasswordPrompt::default(),
            KeyCode::Backspace if self.beyond > 0 => self.beyond -= 1,
            KeyCode::Backspace => {
                self.typed.pop();
            }
            KeyCode::Enter if self.beyond > 0 => {
                *self = PasswordPrompt::default();
                return Answer::TooLong;
            }
            // DuckDB has no empty password: the line waits for one.
            KeyCode::Enter if !self.typed.is_empty() => {
                return Answer::Given(Password::new(std::mem::take(&mut self.typed)));
            }
            KeyCode::Char(_) if control => {}
            KeyCode::Char(_) if self.typed.chars().count() == LONGEST_PASSWORD => self.beyond += 1,
            KeyCode::Char(character) => self.typed.push(character),
            _ => {}
        }
        Answer::Typing
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn press(prompt: &mut PasswordPrompt, code: KeyCode, modifiers: KeyModifiers) -> Answer {
        prompt.handle_key(KeyEvent::new(code, modifiers))
    }

    fn type_text(prompt: &mut PasswordPrompt, text: &str) {
        for character in text.chars() {
            let answer = press(prompt, KeyCode::Char(character), KeyModifiers::NONE);
            assert_eq!(answer, Answer::Typing);
        }
    }

    #[test]
    fn enter_gives_what_was_typed_and_corrected() {
        let mut prompt = PasswordPrompt::default();
        type_text(&mut prompt, "wrong");
        press(&mut prompt, KeyCode::Char('u'), KeyModifiers::CONTROL);
        type_text(&mut prompt, "Sésame é?");
        press(&mut prompt, KeyCode::Backspace, KeyModifiers::NONE);
        press(&mut prompt, KeyCode::Char('S'), KeyModifiers::SHIFT);
        let answer = press(&mut prompt, KeyCode::Enter, KeyModifiers::NONE);
        assert_eq!(answer, Answer::Given(Password::new("Sésame éS")));
    }

    #[test]
    fn an_empty_line_waits_and_escape_or_control_c_gives_up() {
        let mut prompt = PasswordPrompt::default();
        let enter = press(&mut prompt, KeyCode::Enter, KeyModifiers::NONE);
        assert_eq!(enter, Answer::Typing);
        let escape = press(&mut prompt, KeyCode::Esc, KeyModifiers::NONE);
        assert_eq!(escape, Answer::Cancelled);
        let control = press(&mut prompt, KeyCode::Char('c'), KeyModifiers::CONTROL);
        assert_eq!(control, Answer::Cancelled);
    }

    /// It is not cut: the part would be refused as a wrong password.
    #[test]
    fn a_password_past_the_longest_is_refused_whole() {
        let mut prompt = PasswordPrompt::default();
        let enter = |prompt: &mut PasswordPrompt| press(prompt, KeyCode::Enter, KeyModifiers::NONE);
        type_text(&mut prompt, &"a".repeat(LONGEST_PASSWORD + 2));
        assert_eq!(enter(&mut prompt), Answer::TooLong);
        // The line starts again.
        type_text(&mut prompt, &"é".repeat(LONGEST_PASSWORD + 2));
        press(&mut prompt, KeyCode::Backspace, KeyModifiers::NONE);
        press(&mut prompt, KeyCode::Backspace, KeyModifiers::NONE);
        let longest = Password::new("é".repeat(LONGEST_PASSWORD));
        assert_eq!(enter(&mut prompt), Answer::Given(longest));
    }
}
