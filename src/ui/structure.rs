//! The Structure tab: the relation's columns, its constraints, indexes and
//! triggers, and the `CREATE` statement the database keeps for it. What has no
//! room is counted, and `K` opens all of it.

use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Cell, Paragraph, Row, Table, TableState};

use super::highlight::highlight_line;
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

    let width = usize::from(area.width);
    let notes = notes(relation, details);
    let text = format::definition(relation.definition.as_deref().unwrap_or_default());
    let (definition, definition_length) = definition_lines(&text, width, area.height.into());
    let height = |lines: usize| u16::try_from(lines).unwrap_or(u16::MAX).saturating_add(1);
    let definition_height = height(definition_length)
        .min(area.height / 3)
        .max(if area.height < SHORT { 2 } else { 3 });
    let notes_height = if notes.is_empty() {
        0
    } else {
        height(notes.len()).min(area.height / 4).max(2)
    };
    let [columns_area, notes_area, definition_area] = Layout::vertical([
        Constraint::Fill(1),
        Constraint::Length(notes_height),
        Constraint::Length(definition_height),
    ])
    .areas(area);

    let table = columns_table(details, application.focus == Focus::Results, width);
    let mut state = TableState::default().with_selected(Some(application.structure_selected));
    frame.render_stateful_widget(table, columns_area, &mut state);
    let room = usize::from(columns_area.height.saturating_sub(HEADER_HEIGHT));
    let position = position(state.offset(), room, details.columns.len());

    let rule = Block::new()
        .borders(Borders::TOP)
        .border_style(theme::faint());
    let mut definition_rule = rule
        .clone()
        .title(Span::styled(" definition ", theme::muted()));
    if notes.is_empty() {
        definition_rule = definition_rule.title(position);
    } else {
        let length = notes.len();
        let notes = notes.into_iter().map(|line| cut(line, width)).collect();
        render_list(frame, notes_area, rule.title(position), notes, length, "");
    }
    render_list(
        frame,
        definition_area,
        definition_rule,
        definition,
        definition_length,
        " lines",
    );
}

/// Under this height the definition leaves a line to the columns.
const SHORT: u16 = 9;

/// The lines over the rows of the columns: the header, and its margin.
const HEADER_HEIGHT: u16 = 2;

/// ` 3–8 of 60 columns `, when they do not all have room.
fn position(first: usize, room: usize, count: usize) -> Line<'static> {
    if count <= room {
        return Line::default();
    }
    let text = if room == 0 {
        format!(" 0 of {count} columns ")
    } else {
        format!(" {}–{} of {count} columns ", first + 1, first + room)
    };
    Line::styled(text, theme::key()).right_aligned()
}

/// The first of `length` lines under `rule`; those without room are counted on
/// a last one, as so many more `unit`.
fn render_list(
    frame: &mut Frame,
    area: Rect,
    rule: Block,
    mut lines: Vec<Line<'static>>,
    length: usize,
    unit: &str,
) {
    let room = usize::from(rule.inner(area).height);
    if length > room {
        lines.truncate(room.saturating_sub(1));
        let hidden = length - lines.len();
        let more = format!("… {hidden} more{unit}: K opens all");
        lines.push(Line::styled(more, theme::key()));
    }
    frame.render_widget(Paragraph::new(lines).block(rule), area);
}

/// The first `room` lines of `text` in colour, at most `width` columns each,
/// and how many it takes in all.
fn definition_lines(text: &str, width: usize, room: usize) -> (Vec<Line<'static>>, usize) {
    let mut lines = Vec::new();
    let mut length = 0;
    for line in text.lines() {
        let parts = format::wrap(line, width, &mut 0);
        length += parts.len();
        let shown = parts.len().min(room.saturating_sub(lines.len()));
        if shown > 0 {
            lines.extend(wrap(highlight_line(&parts[..shown].concat()), width));
        }
    }
    (lines, length)
}

/// `line` over as many lines of at most `width` columns as it takes.
fn wrap(line: Line<'static>, width: usize) -> Vec<Line<'static>> {
    let mut lines = Vec::new();
    let mut current = Line::default();
    let mut used = 0;
    for span in line.spans {
        let parts = format::wrap(&span.content, width, &mut used);
        for (position, part) in parts.into_iter().enumerate() {
            if position > 0 {
                lines.push(std::mem::take(&mut current));
            }
            current.push_span(Span::styled(part, span.style));
        }
    }
    lines.push(current);
    lines
}

/// `line` cut to `width` columns, with `…` where it was cut.
fn cut(line: Line<'static>, width: usize) -> Line<'static> {
    let mut room = width;
    let mut shown = Line::default().style(line.style);
    for span in line.spans {
        let text = format::truncate(&span.content, room);
        let is_cut = text.len() != span.content.len();
        room = room.saturating_sub(format::width(&text));
        shown.push_span(Span::styled(text, span.style));
        if is_cut {
            break;
        }
    }
    shown
}

/// The lines under the columns: the relation's comment, its constraints, its
/// indexes and its triggers.
fn notes(relation: &Relation, details: &RelationDetails) -> Vec<Line<'static>> {
    let mut notes: Vec<Line> = Vec::new();
    if let Some(comment) = &relation.comment {
        notes.push(Line::styled(
            format!("“{}”", one_line(comment)),
            theme::muted().add_modifier(Modifier::ITALIC),
        ));
    }
    for constraint in &details.constraints {
        notes.push(Line::from(vec![
            Span::styled(
                format!("{:<12}", constraint.kind.to_lowercase()),
                Style::new().fg(theme::ACCENT),
            ),
            Span::raw(one_line(&constraint.text)),
        ]));
    }
    for index in &details.indexes {
        let kind = index.kind();
        notes.push(Line::from(vec![
            Span::styled(format!("{kind:<12}"), Style::new().fg(theme::VIEW)),
            Span::styled(format::name(&index.name), theme::bold()),
            Span::styled(after_name(index.definition.as_deref()), theme::muted()),
        ]));
    }
    for trigger in &details.triggers {
        notes.push(Line::from(vec![
            Span::styled(format!("{:<12}", "trigger"), theme::key()),
            Span::styled(format::name(&trigger.name), theme::bold()),
            Span::styled(after_name(trigger.definition.as_deref()), theme::muted()),
        ]));
    }
    notes
}

/// `text` with its lines brought together, and a mark for what does not show.
/// The spaces inside a line stay: a text may hold them.
fn one_line(text: &str) -> String {
    let lines: Vec<&str> = text
        .split(['\n', '\r'])
        .map(|line| line.trim_matches([' ', '\t']))
        .filter(|line| !line.is_empty())
        .collect();
    format::name(&lines.join(" ").replace('\t', " "))
}

/// A definition after the name it belongs to.
fn after_name(definition: Option<&str>) -> String {
    let definition = one_line(definition.unwrap_or_default());
    if definition.is_empty() {
        definition
    } else {
        format!("  {definition}")
    }
}

/// The room of each text of the columns, and what is between two.
struct Widths {
    position: usize,
    name: usize,
    data_type: usize,
    default: usize,
    comment: usize,
    spacing: u16,
}

impl Widths {
    /// The widths that `width` columns leave: those the texts take, up to a
    /// limit, then less of the widest until all have room.
    fn new(details: &RelationDetails, width: usize) -> Widths {
        const LEAST: usize = 4;
        let widest = |text: fn(&Column) -> &str| {
            let widths = details
                .columns
                .iter()
                .map(|column| format::width(&one_line(text(column))));
            widths.max().unwrap_or(0)
        };
        let comment = widest(|column| column.comment.as_deref().unwrap_or_default()).min(7);
        let position = details.columns.len().to_string().len().max(LEAST);
        let mut shared = [
            widest(|column| &column.name).clamp(6, 32),
            widest(|column| &column.data_type).clamp(LEAST, 28),
            widest(|column| column.default.as_deref().unwrap_or_default()).clamp(7, 16),
        ];
        // The key's mark and `not null`.
        let fixed = 1 + position + 8;
        let room = |spacing: u16| width.saturating_sub(fixed + 6 * usize::from(spacing));
        let spacing: u16 = if room(2) < LEAST * shared.len() + comment {
            1
        } else {
            2
        };
        let room = room(spacing);
        while shared.iter().sum::<usize>() + comment > room {
            let Some(widest) = shared.iter_mut().max().filter(|widest| **widest > LEAST) else {
                break;
            };
            *widest -= 1;
        }
        let [name, data_type, default] = shared;
        Widths {
            position,
            name,
            data_type,
            default,
            comment: room.saturating_sub(shared.iter().sum()),
            spacing,
        }
    }
}

/// The table of columns: primary key mark, position, name, type, nullability,
/// default and comment, each cut to its room in `width` columns.
fn columns_table(details: &RelationDetails, focused: bool, width: usize) -> Table<'static> {
    let widths = Widths::new(details, width);
    let columns = [
        ("", 1),
        ("#", widths.position),
        ("column", widths.name),
        ("type", widths.data_type),
        ("null", 8),
        ("default", widths.default),
        ("comment", widths.comment),
    ];
    let header = Row::new(columns.map(|(title, width)| {
        Cell::from(Span::styled(
            format::truncate(title, width),
            theme::muted().add_modifier(Modifier::BOLD),
        ))
    }))
    .style(Style::new().bg(theme::SURFACE_RAISED))
    .bottom_margin(1);
    let rows: Vec<Row> = details
        .columns
        .iter()
        .enumerate()
        .map(|(position, column)| column_row(position, column, details, &widths))
        .collect();
    let constraints =
        columns.map(|(_, width)| Constraint::Length(u16::try_from(width).unwrap_or(u16::MAX)));
    Table::new(rows, constraints)
        .header(header)
        .column_spacing(widths.spacing)
        .row_highlight_style(if focused {
            Style::new().bg(theme::SELECTION)
        } else {
            Style::new()
        })
}

fn column_row(
    position: usize,
    column: &Column,
    details: &RelationDetails,
    widths: &Widths,
) -> Row<'static> {
    let shown = |text: &str, width: usize| format::truncate(&one_line(text), width);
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
    let default = column.default.as_deref().unwrap_or_default();
    let comment = column.comment.as_deref().unwrap_or_default();
    Row::new(vec![
        Cell::from(Span::styled(key, Style::new().fg(theme::ACCENT))),
        Cell::from(Line::styled((position + 1).to_string(), theme::faint()).right_aligned()),
        Cell::from(Span::styled(
            format::truncate(&format::name(&column.name), widths.name),
            theme::bold(),
        )),
        Cell::from(Span::styled(
            shown(&column.data_type.to_lowercase(), widths.data_type),
            type_style,
        )),
        Cell::from(if column.nullable {
            Span::styled("yes", theme::faint())
        } else {
            Span::styled("not null", Style::new().fg(theme::KEY))
        }),
        Cell::from(Span::styled(shown(default, widths.default), theme::muted())),
        Cell::from(Span::styled(
            shown(comment, widths.comment),
            theme::muted().add_modifier(Modifier::ITALIC),
        )),
    ])
}
