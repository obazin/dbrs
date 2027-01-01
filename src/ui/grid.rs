//! Draws a [`Grid`]: a two-line header (name, then type) over striped rows,
//! values coloured by kind, the selected row and cell lit, a scrollbar, and a
//! line saying where the window is.

use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{
    Cell as TableCell, Row, Scrollbar, ScrollbarOrientation, ScrollbarState, Table,
};

use super::render_centered;
use crate::core::query_output::Cell;
use crate::core::sql::browse::{Sort, SortDirection};
use crate::format;
use crate::grid::{COLUMN_SPACING, Grid, GridColumn};
use crate::theme;

pub struct GridOptions<'a> {
    pub focused: bool,
    pub sorts: &'a [Sort],
    /// There are more rows than those loaded.
    pub more_rows: bool,
    /// The text searched for, in lower case: the cells that have it are lit.
    pub needle: &'a str,
}

/// Draws `grid` in `area`, and gives the line saying which rows and columns
/// show, for the panel's bottom border.
pub fn render(
    frame: &mut Frame,
    area: Rect,
    grid: &mut Grid,
    options: &GridOptions,
) -> Line<'static> {
    if grid.columns.is_empty() {
        render_centered(
            frame,
            area,
            vec![Line::styled("no columns", theme::muted())],
        );
        return Line::default();
    }
    let [table_area, scrollbar_area] =
        Layout::horizontal([Constraint::Fill(1), Constraint::Length(1)]).areas(area);
    let typed = grid.columns.iter().any(|column| column.data_type.is_some());
    let header_height: u16 = if typed { 2 } else { 1 };
    let body_height = table_area.height.saturating_sub(header_height + 1) as usize;

    let window = grid.visible_columns(table_area.width as usize);
    let columns: Vec<usize> = window
        .clone()
        .filter(|index| !grid.columns[*index].hidden)
        .collect();
    let rows = grid.visible_rows(body_height);

    grid.light(options.needle, rows.clone(), &columns);
    let body: Vec<Row> = rows
        .clone()
        .map(|row_index| body_row(grid, row_index, &columns, options))
        .collect();
    let widths = columns
        .iter()
        .map(|index| Constraint::Length(grid.columns[*index].shown_width() as u16));
    let table = Table::new(body, widths)
        .header(header_row(grid, &columns, header_height, options))
        .column_spacing(COLUMN_SPACING as u16);
    frame.render_widget(table, table_area);

    if grid.is_empty() {
        let message_area = Rect {
            y: table_area.y + header_height + 1,
            height: table_area.height.saturating_sub(header_height + 1),
            ..table_area
        };
        render_centered(
            frame,
            message_area,
            vec![Line::styled("no rows", theme::muted())],
        );
    }

    if grid.rows.len() > body_height {
        let scrollbar_area = Rect {
            y: scrollbar_area.y + header_height + 1,
            height: scrollbar_area.height.saturating_sub(header_height + 1),
            ..scrollbar_area
        };
        render_scrollbar(frame, scrollbar_area, grid, body_height, options.focused);
    }

    position_line(
        grid,
        rows.start,
        rows.end,
        window.start,
        window.end,
        options.more_rows,
    )
}

/// The header over the visible `columns`: two lines when the types show.
fn header_row(grid: &Grid, columns: &[usize], height: u16, options: &GridOptions) -> Row<'static> {
    let cells = columns.iter().map(|index| {
        header_cell(
            &grid.columns[*index],
            *index == grid.selected_column,
            height > 1,
            options,
        )
    });
    Row::new(cells)
        .height(height)
        .bottom_margin(1)
        .style(Style::new().bg(theme::SURFACE_RAISED))
}

/// One body row: its cells over the visible `columns`, striped, the selected
/// row lit, and its selected cell too while the grid has the focus.
fn body_row(
    grid: &Grid,
    row_index: usize,
    columns: &[usize],
    options: &GridOptions,
) -> Row<'static> {
    let selected_row = row_index == grid.selected_row;
    let cells: Vec<TableCell> = columns
        .iter()
        .map(|column_index| {
            let cell = grid.rows[row_index]
                .get(*column_index)
                .unwrap_or(&Cell::Null);
            let selected = selected_row && *column_index == grid.selected_column && options.focused;
            let found = grid.is_lit(row_index, *column_index);
            body_cell(cell, &grid.columns[*column_index], selected, found)
        })
        .collect();
    let style = if grid.marked_rows.contains(&row_index) {
        theme::marked()
    } else if selected_row {
        Style::new().bg(theme::SELECTION)
    } else if row_index % 2 == 1 {
        Style::new().bg(theme::STRIPE)
    } else {
        Style::new()
    };
    Row::new(cells).style(style)
}

/// The scrollbar beside the body, its thumb at the window's first row.
fn render_scrollbar(frame: &mut Frame, area: Rect, grid: &Grid, body_height: usize, focused: bool) {
    let mut state =
        ScrollbarState::new(grid.rows.len().saturating_sub(body_height)).position(grid.row_offset);
    let scrollbar = Scrollbar::new(ScrollbarOrientation::VerticalRight)
        .begin_symbol(None)
        .end_symbol(None)
        .track_symbol(Some("│"))
        .track_style(theme::faint())
        .thumb_symbol("┃")
        .thumb_style(Style::new().fg(if focused { theme::ACCENT } else { theme::MUTED }));
    frame.render_stateful_widget(scrollbar, area, &mut state);
}

fn header_cell(
    column: &GridColumn,
    selected: bool,
    typed: bool,
    options: &GridOptions,
) -> TableCell<'static> {
    let sort = options.sorts.iter().find(|sort| sort.column == column.name);
    let sort_mark = match sort.map(|sort| sort.direction) {
        Some(SortDirection::Ascending) => " ↑",
        Some(SortDirection::Descending) => " ↓",
        None => "",
    };
    let name_style = if selected && options.focused {
        Style::new().fg(theme::ACCENT).add_modifier(Modifier::BOLD)
    } else {
        theme::bold()
    };
    let room = column
        .shown_width()
        .saturating_sub(format::width(sort_mark));
    let mut name_line = Line::from(vec![
        Span::styled(
            format::truncate(&format::name(&column.name), room),
            name_style,
        ),
        Span::styled(
            sort_mark,
            Style::new().fg(theme::ACCENT).add_modifier(Modifier::BOLD),
        ),
    ]);
    if column.numeric {
        name_line = name_line.right_aligned();
    }
    let mut lines = vec![name_line];
    if typed {
        let data_type = format::name(column.data_type.as_deref().unwrap_or_default());
        let key = match (column.primary_key, column.foreign_key) {
            (true, _) => "◆ ",
            (false, true) => "→ ",
            (false, false) => "",
        };
        let mut type_line = Line::from(vec![
            Span::styled(key, Style::new().fg(theme::ACCENT)),
            Span::styled(
                format::truncate(
                    &data_type.to_lowercase(),
                    column.shown_width().saturating_sub(format::width(key)),
                ),
                theme::faint(),
            ),
        ]);
        if column.numeric {
            type_line = type_line.right_aligned();
        }
        lines.push(type_line);
    }
    TableCell::from(lines)
}

fn body_cell(cell: &Cell, column: &GridColumn, selected: bool, found: bool) -> TableCell<'static> {
    let text = format::cell_start(cell, column.shown_width());
    let style = match cell {
        Cell::Null => theme::null(),
        Cell::Number(_) => Style::new().fg(theme::NUMBER),
        Cell::Text(_) if column.numeric => Style::new().fg(theme::NUMBER),
        Cell::Boolean(_) => Style::new().fg(theme::BOOLEAN),
        Cell::Nested(_) | Cell::Blob(_) => Style::new().fg(theme::NESTED),
        Cell::Text(_) => Style::new(),
    };
    let style = if found {
        style.patch(theme::found())
    } else {
        style
    };
    let mut line = Line::from(text);
    if column.numeric || matches!(cell, Cell::Number(_)) {
        line = line.right_aligned();
    }
    let mut table_cell = TableCell::from(line).style(style);
    if selected {
        table_cell = table_cell.style(style.bg(theme::ACCENT_DEEP).add_modifier(Modifier::BOLD));
    }
    table_cell
}

/// `rows 1–42 of 1,234+ · columns 3–9 of 12`.
fn position_line(
    grid: &Grid,
    first_row: usize,
    end_row: usize,
    first_column: usize,
    end_column: usize,
    more_rows: bool,
) -> Line<'static> {
    let total_rows = format!(
        "{}{}",
        format::grouped_count(grid.rows.len() as u64),
        if more_rows { "+" } else { "" }
    );
    let rows = if grid.rows.is_empty() {
        "no rows".to_string()
    } else {
        format!(
            "row {} · {}–{} of {total_rows}",
            format::grouped_count(grid.selected_row as u64 + 1),
            format::grouped_count(first_row as u64 + 1),
            format::grouped_count(end_row as u64),
        )
    };
    let mut spans = vec![Span::styled(format!(" {rows}"), theme::muted())];
    if end_column - first_column < grid.columns.len() {
        let left = if first_column > 0 { "◀ " } else { "" };
        let right = if end_column < grid.columns.len() {
            " ▶"
        } else {
            ""
        };
        spans.push(Span::styled("  ·  ", theme::faint()));
        spans.push(Span::styled(
            format!(
                "{left}columns {}–{end_column} of {}{right}",
                first_column + 1,
                grid.columns.len()
            ),
            theme::muted(),
        ));
    }
    let hidden = grid.columns.len() - grid.shown_columns().len();
    if hidden > 0 {
        spans.push(Span::styled(format!("  ·  {hidden} hidden"), theme::key()));
    }
    if !grid.marked_rows.is_empty() {
        let marked = format!("  ·  {} marked", grid.marked_rows.len());
        spans.push(Span::styled(marked, theme::key()));
    }
    spans.push(Span::raw(" "));
    Line::from(spans)
}
