//! The Structure tab: the relation's columns, its constraints, indexes and
//! triggers, and the `CREATE` statement the database keeps for it.

use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Cell, Paragraph, Row, Table, TableState, Wrap};

use super::highlight::highlight_sql;
use super::{render_error, render_waiting};
use crate::application::{Application, Focus, Loadable};
use crate::core::catalog::{Column, Relation, RelationDetails};
use crate::core::runner::Slot;
use crate::format;
use crate::theme;

pub fn render(frame: &mut Frame, area: Rect, application: &Application) {
    let Some(relation) = application.current_relation() else {
        return;
    };
    let details = match &application.details {
        Loadable::Ready(details) => details,
        Loadable::Failed(message) => {
            render_error(frame, area, application.engine(), message);
            return;
        }
        _ => {
            render_waiting(
                frame,
                area,
                application,
                "reading the structure",
                Slot::Details,
            );
            return;
        }
    };

    let notes = notes(relation, details);
    let definition_lines = highlight_sql(relation.definition.as_deref().unwrap_or_default());
    let definition_height = (definition_lines.len() as u16 + 2)
        .min(area.height / 3)
        .max(3);
    let notes_height = if notes.is_empty() {
        0
    } else {
        notes.len() as u16 + 1
    };
    let [columns_area, notes_area, definition_area] = Layout::vertical([
        Constraint::Fill(1),
        Constraint::Length(notes_height.min(area.height / 4)),
        Constraint::Length(definition_height),
    ])
    .areas(area);

    let table = columns_table(details, application.focus == Focus::Results);
    let mut state = TableState::default().with_selected(Some(application.structure_selected));
    frame.render_stateful_widget(table, columns_area, &mut state);

    if !notes.is_empty() {
        let block = Block::new()
            .borders(Borders::TOP)
            .border_style(theme::faint());
        frame.render_widget(Paragraph::new(notes).block(block), notes_area);
    }

    let block = Block::new()
        .borders(Borders::TOP)
        .border_style(theme::faint())
        .title(Span::styled(" definition ", theme::muted()));
    frame.render_widget(
        Paragraph::new(definition_lines)
            .block(block)
            .wrap(Wrap { trim: false }),
        definition_area,
    );
}

/// The lines under the columns: the relation's comment, its constraints, its
/// indexes and its triggers.
fn notes(relation: &Relation, details: &RelationDetails) -> Vec<Line<'static>> {
    let mut notes: Vec<Line> = Vec::new();
    if let Some(comment) = &relation.comment {
        notes.push(Line::styled(
            format!("“{comment}”"),
            theme::muted().add_modifier(Modifier::ITALIC),
        ));
    }
    for constraint in &details.constraints {
        notes.push(Line::from(vec![
            Span::styled(
                format!("{:<12}", constraint.kind.to_lowercase()),
                Style::new().fg(theme::ACCENT),
            ),
            Span::raw(constraint.text.clone()),
        ]));
    }
    for index in &details.indexes {
        let kind = if index.unique {
            "unique index"
        } else {
            "index"
        };
        notes.push(Line::from(vec![
            Span::styled(format!("{kind:<12}"), Style::new().fg(theme::VIEW)),
            Span::styled(index.name.clone(), theme::bold()),
            Span::styled(one_line(index.definition.as_deref()), theme::muted()),
        ]));
    }
    for trigger in &details.triggers {
        notes.push(Line::from(vec![
            Span::styled(format!("{:<12}", "trigger"), theme::key()),
            Span::styled(trigger.name.clone(), theme::bold()),
            Span::styled(one_line(trigger.definition.as_deref()), theme::muted()),
        ]));
    }
    notes
}

/// A definition after the name it belongs to, its lines and spaces brought
/// together.
fn one_line(definition: Option<&str>) -> String {
    let words: Vec<&str> = definition.unwrap_or_default().split_whitespace().collect();
    if words.is_empty() {
        String::new()
    } else {
        format!("  {}", words.join(" "))
    }
}

/// The table of columns: primary key mark, position, name, type, nullability,
/// default and comment.
fn columns_table(details: &RelationDetails, focused: bool) -> Table<'static> {
    let name_width = details
        .columns
        .iter()
        .map(|column| format::width(&column.name))
        .max()
        .unwrap_or(4)
        .clamp(6, 32) as u16;
    let type_width = details
        .columns
        .iter()
        .map(|column| format::width(&column.data_type))
        .max()
        .unwrap_or(4)
        .clamp(4, 28) as u16;
    let header = Row::new(
        ["", "#", "column", "type", "null", "default", "comment"].map(|title| {
            Cell::from(Span::styled(
                title,
                theme::muted().add_modifier(Modifier::BOLD),
            ))
        }),
    )
    .style(Style::new().bg(theme::SURFACE_RAISED))
    .bottom_margin(1);
    let rows: Vec<Row> = details
        .columns
        .iter()
        .enumerate()
        .map(|(position, column)| column_row(position, column, details))
        .collect();
    Table::new(
        rows,
        [
            Constraint::Length(1),
            Constraint::Length(4),
            Constraint::Length(name_width),
            Constraint::Length(type_width),
            Constraint::Length(8),
            Constraint::Length(16),
            Constraint::Fill(1),
        ],
    )
    .header(header)
    .column_spacing(2)
    .row_highlight_style(if focused {
        Style::new().bg(theme::SELECTION)
    } else {
        Style::new()
    })
}

fn column_row(position: usize, column: &Column, details: &RelationDetails) -> Row<'static> {
    let key = if details.is_primary_key(&column.name) {
        "◆"
    } else if details.is_foreign_key(&column.name) {
        "→"
    } else {
        ""
    };
    let type_style = if column.numeric {
        Style::new().fg(theme::NUMBER)
    } else {
        Style::new().fg(theme::NESTED)
    };
    Row::new(vec![
        Cell::from(Span::styled(key, Style::new().fg(theme::ACCENT))),
        Cell::from(Line::styled((position + 1).to_string(), theme::faint()).right_aligned()),
        Cell::from(Span::styled(column.name.clone(), theme::bold())),
        Cell::from(Span::styled(column.data_type.to_lowercase(), type_style)),
        Cell::from(if column.nullable {
            Span::styled("yes", theme::faint())
        } else {
            Span::styled("not null", Style::new().fg(theme::KEY))
        }),
        Cell::from(Span::styled(
            column.default.clone().unwrap_or_default(),
            theme::muted(),
        )),
        Cell::from(Span::styled(
            column.comment.clone().unwrap_or_default(),
            theme::muted().add_modifier(Modifier::ITALIC),
        )),
    ])
}
