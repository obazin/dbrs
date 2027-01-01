//! The two lines under the panels. The status line says what the keys do now
//! (the mode), what is open, and how the last query went; the hint line has
//! the most useful keys of what has them, or the line being typed.

use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;

use super::spinner;
use crate::application::{Application, Focus, Mode, Popup, StatusKind, Tab};
use crate::core::catalog::RelationKind;
use crate::format;
use crate::theme;

/// The narrowest line that names what is open.
const WIDTH_WITH_SOURCE: usize = 90;

pub fn render_status(frame: &mut Frame, area: Rect, application: &Application) {
    let surface = Style::new().bg(theme::SURFACE);
    let width = usize::from(area.width);
    let mut left = identity(application, width);
    let right = message(application, width.saturating_sub(left.width() + 2));
    let room = width.saturating_sub(right.width() + 2);
    for fact in facts(application) {
        let fact = Span::styled(format!("  {fact}"), theme::muted());
        if left.width() + fact.width() > room {
            break;
        }
        left.push_span(fact);
    }
    frame.render_widget(Paragraph::new(left).style(surface), area);
    let width = u16::try_from(right.width())
        .unwrap_or(area.width)
        .min(area.width);
    let right_area = Rect {
        x: area.right() - width,
        width,
        ..area
    };
    frame.render_widget(Paragraph::new(right).style(surface), right_area);
}

/// ` NORMAL  shop.duckdb › main.orders  READ-ONLY `. A narrow line leaves out
/// what is open, which the SQL panel's title says too.
fn identity(application: &Application, width: usize) -> Line<'static> {
    let (name, colour) = match application.mode() {
        Mode::Normal | Mode::Popup => (" NORMAL ", theme::ACCENT),
        Mode::Insert => (" INSERT ", theme::SUCCESS),
        Mode::Command => (" COMMAND ", theme::VIEW),
        Mode::Search => (" SEARCH ", theme::VIEW),
        Mode::Filter => (" FILTER ", theme::VIEW),
    };
    let file_name = application
        .cli()
        .database()
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    let mut spans = vec![
        Span::styled(name, theme::badge(colour)),
        Span::raw("  "),
        Span::styled(
            format::truncate(&format::name(&file_name), width / 4),
            theme::bold(),
        ),
    ];
    let source = application.source_name();
    if !source.is_empty() && width >= WIDTH_WITH_SOURCE {
        let source = format::truncate(&source, width / 4);
        spans.push(Span::styled(format!(" › {source}"), theme::muted()));
    }
    spans.push(Span::raw("  "));
    spans.push(Span::styled(" READ-ONLY ", theme::badge(theme::SUCCESS)));
    Line::from(spans)
}

/// What the file holds, the most useful first: those with room show.
fn facts(application: &Application) -> Vec<String> {
    let relations = &application.catalog.relations;
    let tables = relations
        .iter()
        .filter(|relation| relation.kind == RelationKind::Table)
        .count();
    let mut facts = Vec::new();
    facts.extend(application.file_size.map(format::file_size));
    facts.push(format!(
        "{}, {} in {}",
        format::counted(tables, "table", "tables"),
        format::counted(relations.len() - tables, "view", "views"),
        format::counted(application.catalog.schema_count(), "schema", "schemas"),
    ));
    facts.push(format!(
        "{} {}",
        application.engine().name(),
        application.version
    ));
    facts
}

/// The right side: the keys typed so far, a spinner while a query runs, or
/// else the last message. What follows the keys is cut, so that all of it takes
/// `width` and the space that ends the line.
fn message(application: &Application, width: usize) -> Line<'static> {
    let mut spans = Vec::new();
    let mut room = width;
    let pending = application.pending.text();
    if !pending.is_empty() {
        let pending = Span::styled(format!("{pending}  "), theme::key());
        room = room.saturating_sub(pending.width());
        spans.push(pending);
    }
    if application.any_running() && !application.has_warning() {
        let spinner = Span::styled(spinner(application), Style::new().fg(theme::ACCENT));
        let label = format::truncate(" working", room.saturating_sub(spinner.width()));
        spans.push(spinner);
        spans.push(Span::styled(format!("{label} "), theme::muted()));
    } else if let Some(status) = &application.status {
        let style = match status.kind {
            StatusKind::Information => theme::muted(),
            StatusKind::Warning => theme::key(),
            StatusKind::Error => theme::error(),
        };
        let text = format::truncate(&status.text, room);
        spans.push(Span::styled(format!("{text} "), style));
    }
    Line::from(spans)
}

pub fn render_hints(frame: &mut Frame, area: Rect, application: &Application) {
    let typed = match (&application.command_line, application.search.typing) {
        (Some(line), _) => Some((":", line.text.as_str())),
        (None, true) => Some(("/", application.search.text.as_str())),
        _ => None,
    };
    if let Some((prompt, text)) = typed {
        let line = Line::from(vec![
            Span::styled(format!(" {prompt}"), theme::key()),
            Span::raw(text.to_string()),
            Span::styled("▏", Style::new().fg(theme::ACCENT)),
        ]);
        frame.render_widget(Paragraph::new(line), area);
        return;
    }
    let mut line = Line::from(" ");
    for (position, (key, action)) in hints(application).iter().enumerate() {
        let separator = if position == 0 { "" } else { " · " };
        let width = format::width(separator) + format::width(key) + 1 + format::width(action);
        if line.width() + width > usize::from(area.width) {
            break;
        }
        line.push_span(Span::styled(separator, theme::faint()));
        line.push_span(Span::styled(*key, theme::key()));
        line.push_span(Span::styled(format!(" {action}"), theme::muted()));
    }
    frame.render_widget(Paragraph::new(line), area);
}

type Hints = &'static [(&'static str, &'static str)];

fn hints(application: &Application) -> Hints {
    match application.mode() {
        Mode::Popup => popup_hints(application.popup.as_ref()),
        Mode::Filter => &[
            ("type", "a name"),
            ("↑↓", "move"),
            ("⏎", "keep"),
            ("esc", "clear"),
        ],
        Mode::Insert => &[("esc", "normal mode"), ("F5 ⌥⏎", "run")],
        Mode::Command | Mode::Search => &[],
        Mode::Normal => match application.focus {
            Focus::Schema => &[
                ("⏎", "open"),
                ("/", "filter"),
                ("y", "copy name"),
                ("⇥", "next panel"),
                (":", "command"),
                ("?", "help"),
                ("q", "quit"),
            ],
            Focus::History => &[
                ("⏎", "to the SQL panel"),
                ("y", "copy"),
                ("x", "remove"),
                ("⇥", "next panel"),
                ("?", "help"),
            ],
            Focus::Editor => &[
                ("⏎", "run"),
                ("i", "insert"),
                ("dd", "delete line"),
                ("u", "undo"),
                (":explain", "plan"),
                ("⇥", "next panel"),
                ("?", "help"),
            ],
            Focus::Results => tab_hints(application.tab),
        },
    }
}

fn popup_hints(popup: Option<&Popup>) -> Hints {
    match popup {
        Some(Popup::Filters(builder)) if builder.form.is_some() => &[
            ("⇥", "next field"),
            ("←→", "change"),
            ("⏎", "accept"),
            ("esc", "back"),
        ],
        Some(Popup::Filters(_)) => &[
            ("a", "add"),
            ("e", "edit"),
            ("x", "remove"),
            ("⏎", "filter the rows"),
            ("esc", "close"),
        ],
        Some(Popup::References(_)) => &[("jk", "move"), ("⏎", "show the rows"), ("esc", "close")],
        Some(Popup::Chart(_)) => &[
            ("⇥", "next field"),
            ("←→", "change"),
            ("⏎", "draw"),
            ("esc", "close"),
        ],
        Some(Popup::Row { .. }) => &[("jk", "scroll"), ("y", "copy"), ("esc", "close")],
        _ => &[("jk", "scroll"), ("esc", "close")],
    }
}

fn tab_hints(tab: Tab) -> Hints {
    match tab {
        Tab::Results => &[
            ("f", "filter by value"),
            ("s", "sort"),
            ("F", "filters"),
            ("X", "clear"),
            ("⏎", "row"),
            ("K", "value"),
            ("gd", "follow key"),
            ("/", "find"),
            ("y", "copy"),
            ("]", "next tab"),
            ("+", "zoom"),
            ("?", "help"),
        ],
        Tab::Structure => &[
            ("jk", "columns"),
            ("⏎", "referenced table"),
            ("K", "all in full"),
            ("y", "copy definition"),
            ("[ ]", "tabs"),
            ("?", "help"),
        ],
        Tab::Summary => &[
            ("⏎", "run, then row"),
            ("r", "run again"),
            ("[ ]", "tabs"),
            ("?", "help"),
        ],
        Tab::Chart => &[("c", "type and columns"), ("[ ]", "tabs"), ("?", "help")],
        Tab::Explain => &[
            ("⏎", "plan, then step"),
            ("a", "measure"),
            ("[ ]", "tabs"),
            ("?", "help"),
        ],
        Tab::Relations => &[
            ("hjkl", "move"),
            ("⏎", "put in the centre"),
            ("gd", "open its rows"),
            ("^o", "back"),
            ("[ ]", "tabs"),
            ("?", "help"),
        ],
    }
}
