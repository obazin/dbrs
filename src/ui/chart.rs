//! The Chart tab: the rows on screen as horizontal bars or as a line.

use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::Style;
use ratatui::symbols::Marker;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Axis, Chart as LineChart, Dataset, GraphType, Paragraph};

use super::results::render_unread;
use super::{render_centered, render_waiting};
use crate::application::Application;
use crate::chart::ChartKind;
use crate::core::runner::Slot;
use crate::format;
use crate::theme;

/// The widest label beside a bar.
const WIDEST_LABEL: usize = 28;

/// Draws the chart; gives a line saying how many of the rows it has.
pub fn render(frame: &mut Frame, area: Rect, application: &Application) -> Option<Line<'static>> {
    if render_unread(frame, area, application) {
        return None;
    }
    let Some(grid) = application.results.grid.as_ref() else {
        render_waiting(frame, area, application, "reading the rows", Slot::Rows);
        return None;
    };
    let points = application
        .shown_chart()
        .map(|chart| (chart, chart.points(grid)))
        .filter(|(_, points)| !points.is_empty());
    let Some((chart, points)) = points else {
        let message = "No column of these rows holds numbers to draw.";
        render_centered(frame, area, vec![Line::styled(message, theme::muted())]);
        return None;
    };
    let [title_area, chart_area] =
        Layout::vertical([Constraint::Length(2), Constraint::Fill(1)]).areas(area);
    let title = Line::from(vec![
        Span::styled(format!(" {}", chart.title(grid)), theme::bold()),
        Span::styled(format!("  {}", chart.kind.label()), theme::muted()),
    ]);
    frame.render_widget(Paragraph::new(title), title_area);
    let drawn = match chart.kind {
        ChartKind::Bars => render_bars(frame, chart_area, &points),
        ChartKind::Line => render_line(frame, chart_area, &points),
    };
    let more = !application.results.exhausted || application.results.truncated;
    Some(Line::styled(
        format!(
            " {} of the {}{} loaded rows ",
            format::grouped_count(drawn as u64),
            format::grouped_count(grid.rows.len() as u64),
            if more { "+" } else { "" }
        ),
        theme::muted(),
    ))
}

/// One bar a line, from a zero they share; gives how many had room.
fn render_bars(frame: &mut Frame, area: Rect, points: &[(String, f64)]) -> usize {
    let shown = &points[..points.len().min(usize::from(area.height))];
    let widest = |widths: &mut dyn Iterator<Item = usize>| widths.max().unwrap_or(0);
    let label_width =
        widest(&mut shown.iter().map(|(label, _)| format::width(label))).min(WIDEST_LABEL);
    let numbers: Vec<String> = shown
        .iter()
        .map(|(_, value)| format::compact_number(*value))
        .collect();
    let number_width = widest(&mut numbers.iter().map(|number| format::width(number)));
    let room = usize::from(area.width).saturating_sub(label_width + number_width + 5);
    let low = shown.iter().map(|(_, value)| *value).fold(0.0, f64::min);
    let high = shown.iter().map(|(_, value)| *value).fold(0.0, f64::max);
    let cells = |value: f64| {
        let span = high - low;
        if span > 0.0 {
            (value / span * room as f64).round() as usize
        } else {
            0
        }
    };
    let zero = cells(-low);
    let lines: Vec<Line> = shown
        .iter()
        .zip(&numbers)
        .map(|((label, value), number)| {
            let label = format::truncate(label, label_width);
            let gap = label_width.saturating_sub(format::width(&label));
            let length = cells(value.abs()).max(usize::from(*value != 0.0));
            let (start, colour) = if *value < 0.0 {
                (zero.saturating_sub(length), theme::ERROR)
            } else {
                (zero, theme::ACCENT)
            };
            Line::from(vec![
                Span::styled(format!(" {}{label} ", " ".repeat(gap)), theme::muted()),
                Span::raw(" ".repeat(start)),
                Span::styled("█".repeat(length), Style::new().fg(colour)),
                Span::raw(format!(" {number}")),
            ])
        })
        .collect();
    frame.render_widget(Paragraph::new(lines), area);
    shown.len()
}

/// A line through the values, in the order of the rows.
fn render_line(frame: &mut Frame, area: Rect, points: &[(String, f64)]) -> usize {
    let data: Vec<(f64, f64)> = points
        .iter()
        .enumerate()
        .map(|(position, (_, value))| (position as f64, *value))
        .collect();
    let low = data
        .iter()
        .map(|(_, value)| *value)
        .fold(f64::MAX, f64::min);
    let high = data
        .iter()
        .map(|(_, value)| *value)
        .fold(f64::MIN, f64::max);
    // A flat line is drawn in the middle.
    let (low, high) = if low == high {
        (low - 1.0, high + 1.0)
    } else {
        (low, high)
    };
    let label = |position: usize| {
        let label = points.get(position).map(|(label, _)| label.as_str());
        format::truncate(label.unwrap_or_default(), WIDEST_LABEL)
    };
    let last = points.len() - 1;
    let dataset = Dataset::default()
        .marker(Marker::Braille)
        .graph_type(GraphType::Line)
        .style(Style::new().fg(theme::ACCENT))
        .data(&data);
    let chart = LineChart::new(vec![dataset])
        .x_axis(
            Axis::default()
                .style(theme::faint())
                .bounds([0.0, last.max(1) as f64])
                .labels([label(0), label(last / 2), label(last)]),
        )
        .y_axis(
            Axis::default()
                .style(theme::faint())
                .bounds([low, high])
                .labels([low, f64::midpoint(low, high), high].map(format::compact_number)),
        );
    frame.render_widget(chart, area);
    points.len()
}
