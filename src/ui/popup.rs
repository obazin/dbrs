//! The popups: which one shows, the help, and a row or a value in full. Those
//! to choose in are in [`super::forms`].

use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Clear, Paragraph};
use unicode_width::UnicodeWidthChar;

use super::{forms, help, panel};
use crate::application::{Application, Field, Popup};
use crate::format;
use crate::theme;

const HELP_WIDTH: u16 = 84;

pub fn render(frame: &mut Frame, application: &mut Application) {
    match &mut application.popup {
        None => {}
        Some(Popup::Help { scroll }) => {
            render_text(frame, "Keys", help::lines(), HELP_WIDTH, scroll);
        }
        Some(Popup::Row {
            title,
            fields,
            scroll,
        }) => render_row(frame, title, fields, scroll),
        Some(Popup::Filters(builder)) => forms::render_filters(frame, builder),
        Some(Popup::References(list)) => forms::render_references(frame, list),
        Some(Popup::Chart(form)) => forms::render_chart_form(frame, form),
    }
}

/// A `width` × `height` area in the middle of the screen, inside its bounds.
pub(super) fn centered(area: Rect, width: u16, height: u16) -> Rect {
    let width = width.min(area.width.saturating_sub(4));
    let height = height.min(area.height.saturating_sub(2));
    Rect::new(
        area.x + (area.width - width) / 2,
        area.y + (area.height - height) / 2,
        width,
        height,
    )
}

/// Lines in a box as tall as they need, up to four fifths of the screen; past
/// that they scroll, and `scroll` is brought back to the last line.
fn render_text(
    frame: &mut Frame,
    title: &str,
    lines: Vec<Line<'static>>,
    width: u16,
    scroll: &mut u16,
) {
    let screen = frame.area();
    let length = u16::try_from(lines.len()).unwrap_or(u16::MAX);
    let height = length.saturating_add(2).min(screen.height * 4 / 5);
    let area = centered(screen, width, height);
    let shown = area.height.saturating_sub(2);
    *scroll = (*scroll).min(length.saturating_sub(shown));
    frame.render_widget(Clear, area);
    let mut block = panel(true).title(Span::styled(format!(" {title} "), theme::title(true)));
    if length > shown {
        let position = format!(" {}–{} of {length} ", *scroll + 1, *scroll + shown);
        block = block.title_bottom(Line::styled(position, theme::muted()).right_aligned());
    }
    frame.render_widget(
        Paragraph::new(lines).block(block).scroll((*scroll, 0)),
        area,
    );
}

fn render_row(frame: &mut Frame, title: &str, fields: &[Field], scroll: &mut u16) {
    let screen = frame.area();
    let width = (screen.width * 4 / 5).min(screen.width.saturating_sub(4));
    let layout = FieldLayout::new(fields, width.saturating_sub(2) as usize);
    let lines: Vec<Line> = fields
        .iter()
        .flat_map(|field| layout.lines(field))
        .collect();
    render_text(frame, title, lines, width, scroll);
}

/// The row popup's columns: name, type (when the fields have one), then the
/// value, wrapped under itself.
struct FieldLayout {
    name_width: usize,
    type_width: usize,
    value_width: usize,
}

impl FieldLayout {
    fn new(fields: &[Field], inner_width: usize) -> FieldLayout {
        let name_width = fields
            .iter()
            .map(|field| format::width(&field.name))
            .max()
            .unwrap_or(0)
            .min(28);
        let type_width = fields
            .iter()
            .map(|field| field.data_type.as_deref().map(format::width).unwrap_or(0))
            .max()
            .unwrap_or(0)
            .min(16);
        let mut layout = FieldLayout {
            name_width,
            type_width,
            value_width: 0,
        };
        layout.value_width = inner_width.saturating_sub(layout.indent() + 1).max(8);
        layout
    }

    /// Where a value starts: past the name and the type.
    fn indent(&self) -> usize {
        let type_columns = if self.type_width > 0 {
            self.type_width + 2
        } else {
            0
        };
        2 + self.name_width + 2 + type_columns
    }

    /// One field: its name and type on the first line, its value wrapped
    /// under itself.
    fn lines(&self, field: &Field) -> Vec<Line<'static>> {
        let value_style = if field.null {
            theme::null()
        } else {
            Style::new()
        };
        field
            .value
            .split('\n')
            .flat_map(|text_line| wrap(text_line, self.value_width))
            .enumerate()
            .map(|(position, value_line)| {
                let mut spans = if position == 0 {
                    self.label(field)
                } else {
                    vec![Span::raw(" ".repeat(self.indent()))]
                };
                spans.push(Span::styled(value_line, value_style));
                Line::from(spans)
            })
            .collect()
    }

    /// The field's name, and its type when the fields have one.
    fn label(&self, field: &Field) -> Vec<Span<'static>> {
        let name_width = self.name_width;
        let mut spans = vec![Span::styled(
            format!(
                "  {:<name_width$}  ",
                format::truncate(&field.name, name_width)
            ),
            theme::bold(),
        )];
        if self.type_width > 0 {
            let type_width = self.type_width;
            let data_type = field
                .data_type
                .as_deref()
                .unwrap_or_default()
                .to_lowercase();
            spans.push(Span::styled(
                format!(
                    "{:<type_width$}  ",
                    format::truncate(&data_type, type_width)
                ),
                theme::faint(),
            ));
        }
        spans
    }
}

/// `text` cut into lines of at most `width` terminal columns.
fn wrap(text: &str, width: usize) -> Vec<String> {
    let mut lines = Vec::new();
    let mut line = String::new();
    let mut used = 0;
    for character in text.chars() {
        let character_width = character.width().unwrap_or(0);
        if used + character_width > width {
            lines.push(std::mem::take(&mut line));
            used = 0;
        }
        line.push(character);
        used += character_width;
    }
    lines.push(line);
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wrapping_cuts_at_the_width() {
        assert_eq!(wrap("abcdef", 4), ["abcd", "ef"]);
        assert_eq!(wrap("", 4), [""]);
        assert_eq!(wrap("日本語", 4), ["日本", "語"]);
    }
}
