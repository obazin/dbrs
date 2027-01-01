//! The popups: which one shows, the help, and a row or a value in full. Those
//! to choose in are in [`super::forms`].

use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Clear, Paragraph};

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
    scroll: &mut usize,
) {
    let screen = frame.area();
    let length = lines.len();
    let height = u16::try_from(length)
        .unwrap_or(u16::MAX)
        .saturating_add(2)
        .min(screen.height * 4 / 5);
    let area = centered(screen, width, height);
    let shown = usize::from(area.height.saturating_sub(2));
    *scroll = (*scroll).min(length.saturating_sub(shown));
    frame.render_widget(Clear, area);
    let mut block = panel(true).title(Span::styled(
        format!(
            " {} ",
            format::truncate(title, usize::from(area.width.saturating_sub(4)))
        ),
        theme::title(true),
    ));
    if length > shown {
        let count = |count: usize| format::grouped_count(count as u64);
        let (first, last) = (count(*scroll + 1), count(*scroll + shown));
        let position = format!(" {first}–{last} of {} ", count(length));
        block = block.title_bottom(Line::styled(position, theme::muted()).right_aligned());
    }
    let lines: Vec<Line> = lines.into_iter().skip(*scroll).take(shown).collect();
    frame.render_widget(Paragraph::new(lines).block(block), area);
}

fn render_row(frame: &mut Frame, title: &str, fields: &[Field], scroll: &mut usize) {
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
            .map(|field| format::width(&format::name(&field.name)))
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
        let value = if field.definition {
            format::definition(&field.value)
        } else {
            format::readable(&field.value)
        };
        value
            .split('\n')
            .flat_map(|text_line| format::wrap(text_line, self.value_width, &mut 0))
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
                "  {}  ",
                format::pad(
                    &format::truncate(&format::name(&field.name), name_width),
                    name_width
                )
            ),
            theme::bold(),
        )];
        if self.type_width > 0 {
            let type_width = self.type_width;
            let data_type = format::name(field.data_type.as_deref().unwrap_or_default());
            let data_type = data_type.to_lowercase();
            spans.push(Span::styled(
                format!(
                    "{}  ",
                    format::pad(&format::truncate(&data_type, type_width), type_width)
                ),
                theme::faint(),
            ));
        }
        spans
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Wide characters take two columns: nothing of the value goes past the
    /// edge.
    #[test]
    fn a_field_with_a_wide_name_keeps_to_its_width() {
        let field = Field {
            name: "データベースの列".into(),
            data_type: Some("種類".into()),
            value: "0123456789".repeat(8),
            definition: false,
            null: false,
        };
        let fields = [field];
        let layout = FieldLayout::new(&fields, 60);
        let lines = layout.lines(&fields[0]);
        assert!(lines.iter().all(|line| line.width() <= 60), "{lines:?}");
    }
}
