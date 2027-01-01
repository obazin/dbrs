//! Draws the explorer: the four numbered panels, the status line and the
//! hint line under them, and the popups over them.
//!
//! Rendering takes the application mutably only for drawing state: a grid or
//! the editor moves its window so that the cursor stays on screen, a popup
//! stops scrolling at its end, and the sizes drawn are kept for the keys that
//! resize a panel or move by a page.

mod chart;
mod editor;
mod explain;
mod forms;
mod grid;
mod help;
mod highlight;
mod history;
mod layout;
mod popup;
mod relations;
mod results;
mod sidebar;
mod status;
mod structure;

use ratatui::Frame;
use ratatui::layout::{Alignment, Margin, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Paragraph, Wrap};

use crate::application::{Application, DrawnSizes, Focus};
use crate::core::engine::Engine;
use crate::core::runner::Slot;
use crate::format;
use crate::theme;

const SPINNER: [&str; 10] = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];

pub fn render(frame: &mut Frame, application: &mut Application) {
    let screen = frame.area();
    let lines = application.editor.lines().len();
    let divided = layout::divide(screen, application.focus, &application.panels, lines);
    let Some(layout) = divided else {
        render_too_small(frame, screen);
        return;
    };
    let before = application.panels.drawn;
    application.panels.drawn = DrawnSizes {
        sidebar_width: layout
            .schema
            .map_or(before.sidebar_width, |area| area.width),
        editor_height: layout
            .editor
            .map_or(before.editor_height, |area| area.height),
        page_height: layout
            .area_of(application.focus)
            .map_or(before.page_height, |area| area.height.saturating_sub(2)),
    };
    if let Some(area) = layout.schema {
        sidebar::render(frame, area, application);
    }
    if let Some(area) = layout.history {
        history::render(frame, area, application);
    }
    if let Some(area) = layout.editor {
        editor::render(frame, area, application);
    }
    if let Some(area) = layout.results {
        results::render(frame, area, application);
    }
    status::render_status(frame, layout.status, application);
    status::render_hints(frame, layout.hints, application);
    popup::render(frame, application);
}

fn render_too_small(frame: &mut Frame, screen: Rect) {
    let text = format!(
        "dbrs needs a terminal of at least {}x{}; this one is {}x{}",
        layout::MINIMUM_WIDTH,
        layout::MINIMUM_HEIGHT,
        screen.width,
        screen.height
    );
    let needed = Paragraph::new(text)
        .alignment(Alignment::Center)
        .wrap(Wrap { trim: true });
    frame.render_widget(needed, screen);
}

pub(crate) fn spinner(application: &Application) -> &'static str {
    SPINNER[(application.tick_count / 2) % SPINNER.len()]
}

/// A rounded panel, its border lit when focused.
pub(crate) fn panel(focused: bool) -> Block<'static> {
    Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(theme::border(focused))
}

/// The start of a numbered panel's title: ` 1 Schema `.
pub(crate) fn numbered_title(panel: Focus, name: &str, focused: bool) -> Vec<Span<'static>> {
    let number = if focused {
        Style::new().fg(theme::ACCENT).add_modifier(Modifier::BOLD)
    } else {
        theme::muted()
    };
    vec![
        Span::styled(format!(" {} ", panel.number()), number),
        Span::styled(format!("{name} "), theme::title(focused)),
    ]
}

/// A short message in the middle of an area.
pub(crate) fn render_centered(frame: &mut Frame, area: Rect, lines: Vec<Line<'static>>) {
    let height = lines.len() as u16;
    let top = area.y + area.height.saturating_sub(height) / 2;
    let target = Rect::new(area.x, top, area.width, height.min(area.height));
    frame.render_widget(
        Paragraph::new(lines)
            .alignment(Alignment::Center)
            .wrap(Wrap { trim: true }),
        target,
    );
}

/// The database's message, as its CLI printed it (its caret under the faulty spot
/// included).
pub(crate) fn render_error(frame: &mut Frame, area: Rect, engine: &dyn Engine, message: &str) {
    let mut lines = vec![
        Line::from(vec![
            Span::styled(" ✗ ", theme::badge(theme::ERROR)),
            Span::styled(
                format!(" {} refused this", engine.name()),
                theme::error().add_modifier(Modifier::BOLD),
            ),
        ]),
        Line::default(),
    ];
    lines.extend(
        format::readable(message)
            .lines()
            .map(|line| Line::styled(line.to_string(), theme::error())),
    );
    let inner = area.inner(Margin::new(2, 1));
    frame.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), inner);
}

/// A waiting message with the spinner and how long it has waited.
pub(crate) fn render_waiting(
    frame: &mut Frame,
    area: Rect,
    application: &Application,
    what: &str,
    slot: Slot,
) {
    let elapsed = application
        .running_for(slot)
        .map(|elapsed| format!(" · {}", format::duration(elapsed)))
        .unwrap_or_default();
    render_centered(
        frame,
        area,
        vec![
            Line::from(vec![
                Span::styled(
                    format!("{} ", spinner(application)),
                    Style::new().fg(theme::ACCENT),
                ),
                Span::raw(what.to_string()),
                Span::styled(elapsed, theme::muted()),
            ]),
            Line::styled("esc cancels", theme::faint()),
        ],
    );
}
