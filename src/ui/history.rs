//! The history panel: the statements of the session, the newest first, each
//! with how it ended.

use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use ratatui::widgets::{List, ListItem, ListState};

use super::{numbered_title, panel, render_centered};
use crate::application::{Application, Focus, HistoryEntry, Outcome};
use crate::format;
use crate::theme;

pub fn render(frame: &mut Frame, area: Rect, application: &Application) {
    let focused = application.focus == Focus::History;
    let history = &application.history;
    let mut title = numbered_title(Focus::History, "History", focused);
    if !history.entries.is_empty() {
        let count = format!("({}) ", history.entries.len());
        title.push(Span::styled(count, theme::faint()));
    }
    let block = panel(focused).title(Line::from(title));
    let inner = block.inner(area);
    frame.render_widget(block, area);
    if history.entries.is_empty() {
        let empty = Line::styled("the SQL you run is kept here", theme::faint());
        render_centered(frame, inner, vec![empty]);
        return;
    }
    let width = usize::from(inner.width);
    let items: Vec<ListItem> = history
        .entries
        .iter()
        .map(|entry| ListItem::new(entry_line(entry, width)))
        .collect();
    let highlight = if focused {
        Style::new().bg(theme::SELECTION)
    } else {
        Style::new()
    };
    let mut state = ListState::default().with_selected(Some(history.selected));
    frame.render_stateful_widget(
        List::new(items).highlight_style(highlight),
        inner,
        &mut state,
    );
}

/// `✓ SELECT … ····· 12 rows`: the statement on one line, then its outcome.
fn entry_line(entry: &HistoryEntry, width: usize) -> Line<'static> {
    let (mark, style, outcome) = match entry.outcome {
        Outcome::Draft => ("·", theme::faint(), "draft".to_string()),
        Outcome::Running => ("…", Style::new().fg(theme::ACCENT), String::new()),
        Outcome::Rows { count, .. } => (
            "✓",
            Style::new().fg(theme::SUCCESS),
            format::compact_count(count as u64),
        ),
        Outcome::Failed => ("✗", theme::error(), String::new()),
        Outcome::Cancelled => ("–", theme::muted(), String::new()),
    };
    let sql = entry.sql.split_whitespace().collect::<Vec<_>>().join(" ");
    let room = width.saturating_sub(format::width(&outcome) + 5);
    let sql = format::truncate(&sql, room);
    let padding = room.saturating_sub(format::width(&sql)) + 1;
    Line::from(vec![
        Span::styled(format!(" {mark} "), style),
        Span::raw(sql),
        Span::raw(" ".repeat(padding)),
        Span::styled(outcome, theme::faint()),
    ])
}
