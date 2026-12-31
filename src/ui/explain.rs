//! The Explain tab: a plan as a tree, a line for each step with a bar: its
//! own time, then that of the steps below it. A plan that was not measured
//! has the rows DuckDB expects instead of a bar.

use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{List, ListItem, ListState, Paragraph};

use super::{render_centered, render_error, render_waiting};
use crate::application::{Application, Focus, Loadable};
use crate::format;
use crate::plan::{Plan, Step};
use crate::runner::Slot;
use crate::theme;

const TIME_WIDTH: usize = 11;
const ROWS_WIDTH: usize = 16;

/// Draws the plan; gives a line about the selected step.
pub fn render(frame: &mut Frame, area: Rect, application: &Application) -> Option<Line<'static>> {
    let plan = match &application.plan {
        Loadable::Ready(plan) => plan,
        Loadable::Idle => {
            render_centered(frame, area, invitation());
            return None;
        }
        Loadable::Loading => {
            render_waiting(frame, area, application, "explaining", Slot::Plan);
            return None;
        }
        Loadable::Failed(message) => {
            render_error(frame, area, message);
            return None;
        }
    };
    let [heading_area, steps_area] =
        Layout::vertical([Constraint::Length(2), Constraint::Fill(1)]).areas(area);
    frame.render_widget(Paragraph::new(heading(plan)), heading_area);
    let widths = Widths::of(usize::from(steps_area.width), plan.analyzed);
    let slowest = plan.slowest();
    let total = plan.total().as_secs_f64();
    let items: Vec<ListItem> = plan
        .steps
        .iter()
        .enumerate()
        .map(|(index, step)| ListItem::new(step_line(step, &widths, slowest == Some(index), total)))
        .collect();
    let highlight = if application.focus == Focus::Results {
        Style::new().bg(theme::SELECTION)
    } else {
        Style::new()
    };
    let mut state = ListState::default().with_selected(Some(application.plan_selected));
    let list = List::new(items).highlight_style(highlight);
    frame.render_stateful_widget(list, steps_area, &mut state);
    let selected = plan.steps.get(application.plan_selected)?;
    selected.is_misestimated().then(|| {
        let expected = selected.estimated_rows.unwrap_or_default();
        let text = format!(
            " ! DuckDB expected {} rows here ",
            format::grouped_count(expected)
        );
        Line::styled(text, theme::key())
    })
}

fn invitation() -> Vec<Line<'static>> {
    let key = |key: &'static str, action: &'static str| {
        Line::from(vec![
            Span::styled(key, theme::key()),
            Span::styled(action, theme::muted()),
        ])
    };
    vec![
        key("⏎", "  shows how DuckDB would run the SQL panel's query"),
        key("a", "  runs it, and measures each step"),
    ]
}

/// What the columns are, and for a measured plan its time and what the bars
/// mean.
fn heading(plan: &Plan) -> Line<'static> {
    let steps = format::counted(plan.steps.len(), "step", "steps");
    if !plan.analyzed {
        return Line::styled(
            format!(" {steps} · the rows are DuckDB's estimate"),
            theme::muted(),
        );
    }
    let total = format::seconds(plan.total().as_secs_f64());
    Line::from(vec![
        Span::styled(format!(" {total} over {steps}   "), theme::muted()),
        Span::styled("█", Style::new().fg(theme::ACCENT)),
        Span::styled(" own  ", theme::muted()),
        Span::styled("░ below", theme::muted()),
        Span::styled("   * the slowest   ! a wrong estimate", theme::faint()),
    ])
}

/// The widths of the columns after the step's name; 0 for one left out.
struct Widths {
    label: usize,
    bar: usize,
    time: usize,
    rows: usize,
}

impl Widths {
    fn of(width: usize, analyzed: bool) -> Widths {
        let (bar, time) = match (analyzed, width) {
            (false, _) => (0, 0),
            (true, 70..) => ((width / 6).min(24), TIME_WIDTH),
            (true, _) => (0, TIME_WIDTH),
        };
        Widths {
            label: width.saturating_sub(bar + time + ROWS_WIDTH + 1),
            bar,
            time,
            rows: ROWS_WIDTH,
        }
    }
}

fn step_line(step: &Step, widths: &Widths, slowest: bool, total: f64) -> Line<'static> {
    // Past half of the room, deeper steps are no further to the right.
    let indent = (step.depth * 2).min(widths.label / 2);
    let name = format::truncate(&step.name, widths.label.saturating_sub(indent + 1));
    let room = widths
        .label
        .saturating_sub(indent + 1 + format::width(&name) + 2 + 1);
    let summary = format::truncate(&step.summary(), room);
    let used = indent + 1 + format::width(&name) + 2 + format::width(&summary);
    let name_style = if slowest {
        theme::error().add_modifier(Modifier::BOLD)
    } else {
        theme::bold()
    };
    let mut spans = vec![
        Span::raw(" ".repeat(indent + 1)),
        Span::styled(name, name_style),
        Span::styled(format!("  {summary}"), theme::muted()),
        Span::raw(" ".repeat(widths.label.saturating_sub(used))),
    ];
    if widths.bar > 0 {
        let cells = |seconds: f64| {
            let part = if total > 0.0 { seconds / total } else { 0.0 };
            let least = usize::from(seconds > 0.0);
            ((part * widths.bar as f64).round() as usize).clamp(least, widths.bar)
        };
        let all = cells(step.total_seconds);
        let own = cells(step.seconds.unwrap_or(0.0)).min(all);
        let colour = if slowest { theme::ERROR } else { theme::ACCENT };
        spans.push(Span::styled("█".repeat(own), Style::new().fg(colour)));
        spans.push(Span::styled("░".repeat(all - own), theme::muted()));
        spans.push(Span::raw(" ".repeat(widths.bar - all)));
    }
    if widths.time > 0 {
        let mark = if slowest { "*" } else { "" };
        let time = step.seconds.map(format::seconds).unwrap_or_default();
        let width = widths.time;
        spans.push(Span::styled(
            format!("{:>width$}", format!("{mark}{time}")),
            name_style.remove_modifier(Modifier::BOLD),
        ));
    }
    let (mark, style) = if step.is_misestimated() {
        ("!", theme::key())
    } else {
        ("", theme::muted())
    };
    let rows = step
        .rows
        .or(step.estimated_rows)
        .map(|rows| format!("{mark}{} rows", format::compact_count(rows)))
        .unwrap_or_default();
    let width = widths.rows;
    spans.push(Span::styled(format!("{rows:>width$}"), style));
    Line::from(spans)
}
