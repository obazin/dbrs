//! The help: every key, by where it works, then the commands.

use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};

use crate::application::COMMANDS;
use crate::format;
use crate::theme;

/// A title, then the keys and what they do.
type HelpSection = (&'static str, &'static [(&'static str, &'static str)]);

const HELP: &[HelpSection] = &[
    (
        "Everywhere",
        &[
            ("⇥ ⇧⇥", "next, previous panel"),
            ("g1 … g4", "Schema, History, SQL, Results"),
            ("^h ^j ^k ^l", "the panel on that side"),
            ("[ ]", "previous, next tab of the results"),
            ("+", "zoom the panel, or put the others back"),
            ("^w + -", "a larger, smaller panel"),
            ("^w > <", "a wider, narrower panel"),
            ("^w =", "the sizes as they were"),
            ("^o gi", "back to what was shown before, forward again"),
            ("F5", "run the SQL panel"),
            (":", "type a command"),
            ("esc", "cancel what the tab waits for, or clear"),
            ("^c", "cancel everything that runs"),
            ("?", "this help"),
            ("q ^q", "quit"),
        ],
    ),
    (
        "Moving",
        &[
            ("hjkl ←↓↑→", "by one; 5j goes down five"),
            ("gg G", "first, last row; 40G goes to row 40"),
            ("0 $", "first, last column"),
            ("^d ^u ^f ^b", "half a page, a page, down and up"),
        ],
    ),
    (
        "1 Schema",
        &[
            ("j k", "move; the relation loads when you stop"),
            ("/", "filter by name"),
            ("⏎", "go to its rows"),
            ("y", "copy its name"),
        ],
    ),
    (
        "2 History",
        &[
            ("⏎", "put the statement in the SQL panel"),
            ("y", "copy the statement"),
            ("x", "remove it from the history"),
        ],
    ),
    (
        "3 SQL",
        &[
            ("⏎ F5 ⌥⏎", "run; F5 and ⌥⏎ in insert mode too"),
            ("i a I A o O", "insert mode; esc leaves it"),
            ("w b e ^ { }", "by word, to the text, by block"),
            ("d c y", "delete, change, copy: with a motion, or twice"),
            ("x D C p", "delete, delete or change to the end, paste"),
            ("u ^r", "undo, redo"),
        ],
    ),
    (
        "4 Results",
        &[
            ("s", "sort by the column: up, down, off"),
            ("f", "keep the rows with this value"),
            ("F", "the filter builder"),
            ("X", "clear the filters and the sort"),
            ("/ n N", "find in the loaded rows, next, previous"),
            ("⏎", "the row, every value in full"),
            ("K", "the value in full"),
            ("y yy", "copy the value, the row"),
            ("space", "mark the row, for :copy"),
            ("gd", "go to the row a foreign key references"),
            ("gr", "the rows that reference this one"),
            ("< >", "a narrower, wider column"),
            ("zc zo z=", "hide the column, show all, reset widths"),
            ("r", "read the rows again"),
        ],
    ),
    (
        "The other tabs",
        &[
            ("⏎", "Structure: the table a foreign key references"),
            ("K", "Structure: the constraints, triggers, … in full"),
            ("y", "Structure: copy the CREATE statement"),
            ("⏎ r", "Summary: run, open a row; run again"),
            ("c r", "Chart: choose its type and columns; read again"),
            ("⏎ a", "Explain: the plan, a step in full; measure"),
            ("⏎ gd", "Relations: centre a table; open its rows"),
        ],
    ),
];

pub fn lines() -> Vec<Line<'static>> {
    let mut lines = Vec::new();
    for (section, keys) in HELP {
        lines.push(heading(section));
        for (key, action) in *keys {
            lines.push(entry(key, action));
        }
        lines.push(Line::default());
    }
    lines.push(heading("Commands"));
    for command in COMMANDS {
        let typed = format!(":{} {}", command.name, command.argument);
        lines.push(entry(typed.trim_end(), command.action));
    }
    lines.push(Line::default());
    lines.push(Line::styled(
        "  The file is open read-only: nothing here can change it.",
        theme::faint(),
    ));
    lines
}

fn heading(title: &str) -> Line<'static> {
    let style = Style::new().fg(theme::ACCENT).add_modifier(Modifier::BOLD);
    Line::styled(format!("  {title}"), style)
}

fn entry(key: &str, action: &str) -> Line<'static> {
    let padding = 24_usize.saturating_sub(format::width(key));
    Line::from(vec![
        Span::styled(format!("    {key}{}", " ".repeat(padding)), theme::key()),
        Span::raw(action.to_string()),
    ])
}
