//! The command line: what can be typed after `:`, completed with Tab and
//! recalled with the arrows.

use ratatui::crossterm::event::{KeyCode, KeyEvent};

use super::{Application, Focus, Popup};
use crate::copy_format::CopyFormat;
use crate::sql::browse::Condition;
use crate::sql::statements::holds_several_statements;

/// A command, as the help lists it.
pub struct Command {
    pub name: &'static str,
    /// What follows the name, for the help.
    pub argument: &'static str,
    pub action: &'static str,
}

const fn command(name: &'static str, argument: &'static str, action: &'static str) -> Command {
    Command {
        name,
        argument,
        action,
    }
}

pub const COMMANDS: &[Command] = &[
    command(
        "copy",
        "csv|json|sql|tsv",
        "copy the marked rows, or all the loaded ones",
    ),
    command(
        "explain",
        "[analyze]",
        "the plan of the SQL; analyze runs it to measure it",
    ),
    command("help", "", "the keys and the commands"),
    command("history", "", "go to the statements of this session"),
    command("new", "", "empty the SQL panel to write a query"),
    command("quit", "", "quit, as :q does"),
    command("run", "", "run the SQL panel"),
    command(
        "where",
        "<condition>",
        "keep the rows that meet an SQL condition",
    ),
];

/// The command being typed.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CommandLine {
    pub text: String,
    /// How far back the text was recalled from, 1 being the last command.
    recalled: usize,
    /// What Tab completes: the name as it was typed, and the match shown.
    completing: Option<(String, usize)>,
}

impl CommandLine {
    /// Completes the command's name, then goes on to the next match.
    fn complete(&mut self) {
        let (typed, shown) = match self.completing.take() {
            Some((typed, shown)) => (typed, shown + 1),
            None => (self.text.clone(), 0),
        };
        let matches: Vec<&Command> = COMMANDS
            .iter()
            .filter(|command| command.name.starts_with(&typed))
            .collect();
        if matches.is_empty() {
            return;
        }
        let shown = shown % matches.len();
        self.text = matches[shown].name.to_string();
        self.completing = Some((typed, shown));
    }

    /// Shows a command run before, `steps` further back.
    fn recall(&mut self, history: &[String], steps: isize) {
        let recalled = self.recalled.saturating_add_signed(steps);
        self.recalled = recalled.min(history.len());
        self.text = match self.recalled {
            0 => String::new(),
            back => history[history.len() - back].clone(),
        };
    }
}

impl Application {
    pub(super) fn handle_command_key(&mut self, key: KeyEvent) {
        let Some(line) = self.command_line.as_mut() else {
            return;
        };
        match key.code {
            KeyCode::Esc => self.command_line = None,
            KeyCode::Backspace if line.text.is_empty() => self.command_line = None,
            KeyCode::Tab => line.complete(),
            KeyCode::Up => line.recall(&self.command_history, 1),
            KeyCode::Down => line.recall(&self.command_history, -1),
            KeyCode::Enter => {
                let text = line.text.trim().to_string();
                self.command_line = None;
                if !text.is_empty() {
                    self.command_history.push(text.clone());
                    self.run_command(&text);
                }
            }
            _ => {
                if let Some(text) = Application::typed(&line.text, key) {
                    line.text = text;
                    line.completing = None;
                }
            }
        }
    }

    fn run_command(&mut self, text: &str) {
        let (name, argument) = text.split_once(char::is_whitespace).unwrap_or((text, ""));
        let argument = argument.trim();
        match name {
            "q" | "quit" => self.should_quit = true,
            "h" | "help" => self.popup = Some(Popup::Help { scroll: 0 }),
            "run" => self.run_editor(),
            "history" => self.focus = Focus::History,
            "new" => self.start_query(),
            "where" => self.filter_where(argument),
            "explain" => match argument {
                "" => self.explain(false),
                "analyze" => self.explain(true),
                _ => self.refuse(":explain takes nothing, or analyze"),
            },
            "copy" => match CopyFormat::named(argument) {
                Some(copy_format) => self.copy_rows(copy_format),
                None => self.refuse(":copy takes csv, json, sql or tsv"),
            },
            _ => self.refuse(format!("no command is called {name}; :help lists them")),
        }
    }

    fn filter_where(&mut self, condition: &str) {
        if condition.is_empty() {
            self.refuse(":where takes a condition, such as stock > 10");
            return;
        }
        if holds_several_statements(condition) {
            self.refuse(":where takes one condition, not another statement");
            return;
        }
        let condition = Condition::Written(condition.to_string());
        self.rewrite(|browse| browse.conditions.push(condition));
    }

    fn start_query(&mut self) {
        self.keep_draft("");
        self.editor.set_text("");
        self.editor.mode = super::EditorMode::Insert;
        self.focus = Focus::Editor;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tab_goes_through_the_names_that_start_so() {
        let mut line = CommandLine {
            text: "h".into(),
            ..CommandLine::default()
        };
        line.complete();
        assert_eq!(line.text, "help");
        line.complete();
        assert_eq!(line.text, "history");
        line.complete();
        assert_eq!(line.text, "help");
        let mut unknown = CommandLine {
            text: "zzz".into(),
            ..CommandLine::default()
        };
        unknown.complete();
        assert_eq!(unknown.text, "zzz");
    }

    #[test]
    fn the_arrows_recall_the_commands_and_stop_at_the_ends() {
        let history = ["run".to_string(), "help".to_string()];
        let mut line = CommandLine::default();
        line.recall(&history, 1);
        assert_eq!(line.text, "help");
        line.recall(&history, 5);
        assert_eq!(line.text, "run");
        line.recall(&history, -9);
        assert_eq!(line.text, "");
    }
}
