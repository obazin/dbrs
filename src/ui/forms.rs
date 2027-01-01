//! The popups to choose in: the filter builder, the chart's form, and the
//! rows that reference another.

use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Clear, List, ListItem, ListState, Paragraph};

use super::panel;
use super::popup::centered;
use crate::application::{
    ChartForm, ConditionForm, FilterBuilder, FormField, Loadable, ReferenceList,
};
use crate::format;
use crate::theme;

const WIDTH: u16 = 76;

/// Draws an empty box titled `title` for `height` lines; gives its inside.
fn open_box(frame: &mut Frame, title: &str, height: usize) -> Rect {
    let height = u16::try_from(height).unwrap_or(u16::MAX).saturating_add(2);
    let area = centered(frame.area(), WIDTH, height);
    let block = panel(true).title(Span::styled(format!(" {title} "), theme::title(true)));
    let inner = block.inner(area);
    frame.render_widget(Clear, area);
    frame.render_widget(block, area);
    inner
}

fn render_list(frame: &mut Frame, area: Rect, lines: Vec<Line<'static>>, selected: usize) {
    let items: Vec<ListItem> = lines.into_iter().map(ListItem::new).collect();
    let list = List::new(items)
        .highlight_symbol("› ")
        .highlight_style(Style::new().bg(theme::SELECTION));
    let mut state = ListState::default().with_selected(Some(selected));
    frame.render_stateful_widget(list, area, &mut state);
}

/// A field of a form: its name, then its value between arrows when the keys
/// change it.
fn field(name: &str, value: &str, selected: bool, changes: bool) -> Line<'static> {
    let (left, right) = match (selected, changes) {
        (true, true) => ("‹ ", " ›"),
        (true, false) => ("  ", "▏"),
        _ => ("  ", ""),
    };
    let style = if selected {
        Style::new().fg(theme::ACCENT).add_modifier(Modifier::BOLD)
    } else {
        Style::new()
    };
    let mark = if selected { "›" } else { " " };
    Line::from(vec![
        Span::styled(format!(" {mark} {name:<10}"), theme::muted()),
        Span::styled(format!("{left}{value}{right}"), style),
    ])
}

pub fn render_filters(frame: &mut Frame, builder: &FilterBuilder) {
    if let Some(form) = &builder.form {
        render_condition_form(frame, builder, form);
        return;
    }
    let inner = open_box(frame, "Filter builder", builder.conditions.len().max(1));
    if builder.conditions.is_empty() {
        let empty = " No condition: every row is shown. a adds one.";
        let line = Line::styled(empty, theme::muted());
        frame.render_widget(Paragraph::new(line), inner);
        return;
    }
    let lines = builder
        .conditions
        .iter()
        .enumerate()
        .map(|(position, condition)| {
            let link = if position == 0 { "where " } else { "  and " };
            Line::from(vec![
                Span::styled(link, theme::muted()),
                Span::raw(condition.display()),
            ])
        })
        .collect();
    render_list(frame, inner, lines, builder.selected);
}

fn render_condition_form(frame: &mut Frame, builder: &FilterBuilder, form: &ConditionForm) {
    let column = builder
        .columns
        .get(form.column)
        .map(|(name, _)| name.as_str())
        .unwrap_or_default();
    let operator = builder.operator_of(form);
    let selected = |one: FormField| form.field == one;
    let mut lines = vec![
        field(
            "column",
            &format::name(column),
            selected(FormField::Column),
            true,
        ),
        field(
            "operator",
            operator.sql(),
            selected(FormField::Operator),
            true,
        ),
    ];
    if operator.takes_value() {
        lines.push(field(
            "value",
            &form.value,
            selected(FormField::Value),
            false,
        ));
    }
    let inner = open_box(frame, "Filter builder · condition", 3);
    frame.render_widget(Paragraph::new(lines), inner);
}

pub fn render_chart_form(frame: &mut Frame, form: &ChartForm) {
    let name = |index: usize| {
        form.columns
            .get(index)
            .map(|name| format::name(name))
            .unwrap_or_default()
    };
    let lines = vec![
        field("type", form.chart.kind.label(), form.field == 0, true),
        field(
            "labels",
            &name(form.chart.label_column),
            form.field == 1,
            true,
        ),
        field(
            "values",
            &name(form.chart.value_column),
            form.field == 2,
            true,
        ),
    ];
    let inner = open_box(frame, "Chart", lines.len());
    frame.render_widget(Paragraph::new(lines), inner);
}

pub fn render_references(frame: &mut Frame, list: &ReferenceList) {
    let lines = list
        .entries
        .iter()
        .map(|entry| {
            let rows = match &entry.rows {
                Loadable::Ready(count) => format!("{} rows", format::grouped_count(*count)),
                Loadable::Failed(_) => "not counted".to_string(),
                _ => "counting…".to_string(),
            };
            Line::from(vec![
                Span::styled(entry.foreign_key.relation.display(), theme::bold()),
                Span::styled(
                    format!(
                        "  {}  ",
                        format::name(&entry.foreign_key.columns.join(", "))
                    ),
                    theme::muted(),
                ),
                Span::styled(rows, Style::new().fg(theme::NUMBER)),
            ])
        })
        .collect();
    let inner = open_box(frame, &list.title, list.entries.len());
    render_list(frame, inner, lines, list.selected);
}
