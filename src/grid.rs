//! A table of results on screen: its columns and their widths, its rows, the
//! selected cell, and the window of rows and columns that fits the screen.
//!
//! The Results and Summary tabs each own one. Widths are measured from the
//! header and the rows, capped so one long text does not push every other
//! column off screen; the full value is one keystroke away (the row popup).

use std::borrow::Cow;
use std::collections::{BTreeSet, HashMap};
use std::ops::Range;

use crate::core::catalog::RelationDetails;
use crate::core::query_output::{Cell, ResultSet};
use crate::format;
use crate::json_text;

/// No column is wider than this; a wider value is cut with `…`.
pub const MAXIMUM_COLUMN_WIDTH: usize = 40;
const MINIMUM_COLUMN_WIDTH: usize = 4;
/// The widest a column can be made by hand.
const WIDEST_CHOSEN_WIDTH: usize = 200;
/// The gap between two columns.
pub const COLUMN_SPACING: usize = 1;
/// Widths are measured on this many rows at most.
const MEASURED_ROWS: usize = 500;

#[derive(Debug, Clone, PartialEq)]
pub struct GridColumn {
    pub name: String,
    /// The type, when the catalog says it (a relation's rows).
    pub data_type: Option<String>,
    /// The width its header and values ask for.
    pub width: usize,
    /// The width the user gave it instead.
    pub chosen_width: Option<usize>,
    pub hidden: bool,
    /// Numbers read right-aligned.
    pub numeric: bool,
    pub primary_key: bool,
    pub foreign_key: bool,
}

impl GridColumn {
    /// The width it has on screen.
    pub fn shown_width(&self) -> usize {
        self.chosen_width.unwrap_or(self.width)
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Grid {
    pub columns: Vec<GridColumn>,
    pub rows: Vec<Vec<Cell>>,
    pub selected_row: usize,
    pub selected_column: usize,
    /// The rows marked to be copied together.
    pub marked_rows: BTreeSet<usize>,
    /// The first column on screen.
    pub column_offset: usize,
    /// The first row on screen.
    pub row_offset: usize,
    lit: LitCells,
}

/// Which of the cells that were on screen have the text searched for, so that
/// each is read once for it.
#[derive(Debug, Clone, PartialEq, Default)]
struct LitCells {
    needle: String,
    cells: HashMap<(usize, usize), bool>,
}

impl Grid {
    pub fn new(column_names: Vec<String>, rows: Vec<Vec<Cell>>) -> Grid {
        let columns = column_names
            .into_iter()
            .map(|name| GridColumn {
                width: format::width(&format::name(&name)).max(MINIMUM_COLUMN_WIDTH),
                name,
                data_type: None,
                chosen_width: None,
                hidden: false,
                numeric: false,
                primary_key: false,
                foreign_key: false,
            })
            .collect();
        let mut grid = Grid {
            columns,
            rows,
            ..Grid::default()
        };
        grid.measure(0);
        grid.infer_numeric_columns();
        grid
    }

    pub fn from_result_set(result_set: ResultSet) -> Grid {
        Grid::new(result_set.columns, result_set.rows)
    }

    /// Adds the rows of a further page.
    pub fn append(&mut self, rows: Vec<Vec<Cell>>) {
        let first_new = self.rows.len();
        self.rows.extend(rows);
        self.measure(first_new);
    }

    /// Takes each column's type from the catalog: numeric types read
    /// right-aligned, and the header shows the type and the primary key.
    pub fn apply_details(&mut self, details: &RelationDetails) {
        for column in &mut self.columns {
            if let Some(catalog_column) = details.column(&column.name) {
                column.data_type = Some(catalog_column.data_type.clone());
                // Without a type, the values say it.
                if !catalog_column.data_type.is_empty() {
                    column.numeric = catalog_column.numeric;
                }
                column.primary_key = details.is_primary_key(&column.name);
                column.foreign_key = details.is_foreign_key(&column.name);
                // The type line carries `◆ ` or `→ ` before a key's type.
                let marker = if column.primary_key || column.foreign_key {
                    2
                } else {
                    0
                };
                let type_width = format::width(&format::name(&catalog_column.data_type)) + marker;
                column.width = column.width.max(type_width.min(MAXIMUM_COLUMN_WIDTH));
            }
        }
    }

    /// Makes room in a column's header for the sort arrow (` ↑`), so the
    /// sorted column keeps its whole name.
    pub fn make_room_for_sort_mark(&mut self, column_name: &str) {
        if let Some(column) = self
            .columns
            .iter_mut()
            .find(|column| column.name == column_name)
        {
            column.width = column
                .width
                .max(format::width(&format::name(&column.name)) + 2);
        }
    }

    /// Widens the columns to fit rows from `first_row` on.
    fn measure(&mut self, first_row: usize) {
        let last_row = self.rows.len().min(first_row.max(MEASURED_ROWS));
        for row in self.rows.get(first_row..last_row).unwrap_or_default() {
            for (column, cell) in self.columns.iter_mut().zip(row) {
                let cell_width = format::cell_width(cell, MAXIMUM_COLUMN_WIDTH);
                column.width = column.width.max(cell_width);
            }
        }
    }

    /// Without a type from the catalog, a column whose values are all numbers
    /// (or NULL) reads right-aligned.
    fn infer_numeric_columns(&mut self) {
        for (index, column) in self.columns.iter_mut().enumerate() {
            let mut values = self
                .rows
                .iter()
                .filter_map(|row| row.get(index))
                .filter(|cell| **cell != Cell::Null);
            let first = values.next();
            column.numeric = first.is_some_and(|cell| matches!(cell, Cell::Number(_)))
                && values.all(|cell| matches!(cell, Cell::Number(_)));
        }
    }

    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    pub fn selected_cells(&self) -> Option<&[Cell]> {
        self.rows.get(self.selected_row).map(Vec::as_slice)
    }

    pub fn move_row(&mut self, delta: isize) {
        if self.rows.is_empty() {
            return;
        }
        let last = self.rows.len() - 1;
        self.selected_row = self.selected_row.saturating_add_signed(delta).min(last);
    }

    /// Moves by `delta` columns among those that show.
    pub fn move_column(&mut self, delta: isize) {
        let shown = self.shown_columns();
        let position = shown.partition_point(|index| *index < self.selected_column);
        let last = shown.len().saturating_sub(1);
        if let Some(index) = shown.get(position.saturating_add_signed(delta).min(last)) {
            self.selected_column = *index;
        }
    }

    /// The columns that are not hidden, as indexes.
    pub fn shown_columns(&self) -> Vec<usize> {
        (0..self.columns.len())
            .filter(|index| !self.columns[*index].hidden)
            .collect()
    }

    pub fn move_to_row(&mut self, row: usize) {
        self.selected_row = row.min(self.rows.len().saturating_sub(1));
    }

    pub fn first_row(&mut self) {
        self.selected_row = 0;
    }

    pub fn last_row(&mut self) {
        self.selected_row = self.rows.len().saturating_sub(1);
    }

    pub fn first_column(&mut self) {
        self.move_column(isize::MIN / 2);
    }

    pub fn last_column(&mut self) {
        self.move_column(isize::MAX / 2);
    }

    pub fn selected_cell(&self) -> Option<(&GridColumn, &Cell)> {
        let column = self.columns.get(self.selected_column)?;
        let cell = self.selected_cells()?.get(self.selected_column)?;
        Some((column, cell))
    }

    /// Makes the selected column wider, or narrower when `delta` is negative.
    pub fn resize_column(&mut self, delta: isize) {
        if let Some(column) = self.columns.get_mut(self.selected_column) {
            let width = column.shown_width().saturating_add_signed(delta);
            column.chosen_width = Some(width.clamp(MINIMUM_COLUMN_WIDTH, WIDEST_CHOSEN_WIDTH));
        }
    }

    pub fn reset_widths(&mut self) {
        for column in &mut self.columns {
            column.chosen_width = None;
        }
    }

    /// Hides the selected column, unless it is the only one left, and selects
    /// the next.
    pub fn hide_column(&mut self) -> bool {
        if self.shown_columns().len() < 2 {
            return false;
        }
        let hidden = self.selected_column;
        self.columns[hidden].hidden = true;
        let shown = self.shown_columns();
        let next = shown.iter().find(|index| **index > hidden);
        self.selected_column = next.or(shown.last()).copied().unwrap_or(0);
        true
    }

    pub fn show_every_column(&mut self) {
        for column in &mut self.columns {
            column.hidden = false;
        }
    }

    /// Marks the selected row, or takes its mark off.
    pub fn toggle_mark(&mut self) {
        if !self.marked_rows.remove(&self.selected_row) && !self.rows.is_empty() {
            self.marked_rows.insert(self.selected_row);
        }
    }

    /// Takes over how `previous`, a grid of the same source, was laid out: the
    /// selected column, the widths given by hand and the hidden columns.
    pub fn keep_layout_of(&mut self, previous: &Grid) {
        for column in &mut self.columns {
            if let Some(before) = previous.columns.iter().find(|old| old.name == column.name) {
                column.chosen_width = before.chosen_width;
                column.hidden = before.hidden;
            }
        }
        if previous.selected_column < self.columns.len() {
            self.selected_column = previous.selected_column;
        }
    }

    /// Selects the nearest cell whose text has `needle` (in lower case), past
    /// the selected one or, with `include_current`, from it; the search goes
    /// on at the other end. Says whether there is one.
    pub fn find(&mut self, needle: &str, forward: bool, include_current: bool) -> bool {
        let shown = self.shown_columns();
        let total = self.rows.len() * shown.len();
        if total == 0 || needle.is_empty() {
            return false;
        }
        let column = shown.partition_point(|index| *index < self.selected_column);
        let start = self.selected_row * shown.len() + column;
        let first = usize::from(!include_current);
        let found = (first..=total)
            .map(|step| {
                if forward {
                    (start + step) % total
                } else {
                    (start + total - step) % total
                }
            })
            .map(|cell| (cell / shown.len(), shown[cell % shown.len()]))
            .find(|(row, column)| {
                self.rows[*row]
                    .get(*column)
                    .is_some_and(|cell| cell_matches(cell, needle))
            });
        if let Some((row, column)) = found {
            self.selected_row = row;
            self.selected_column = column;
        }
        found.is_some()
    }

    /// Looks for `needle`, in lower case, in the cells of `rows` and `columns`.
    pub fn light(&mut self, needle: &str, rows: Range<usize>, columns: &[usize]) {
        if self.lit.needle != needle {
            self.lit = LitCells {
                needle: needle.to_string(),
                cells: HashMap::new(),
            };
        }
        if needle.is_empty() {
            return;
        }
        for row in rows {
            for column in columns {
                if let Some(cell) = self.rows[row].get(*column) {
                    let lit = self.lit.cells.entry((row, *column));
                    lit.or_insert_with(|| cell_matches(cell, needle));
                }
            }
        }
    }

    /// Whether [`Grid::light`] found its text in the cell.
    pub fn is_lit(&self, row: usize, column: usize) -> bool {
        self.lit.cells.get(&(row, column)) == Some(&true)
    }

    /// The columns that fit in `available` terminal columns, scrolled so the
    /// selected one is among them. The hidden ones between them count for
    /// nothing, and are not to be drawn.
    pub fn visible_columns(&mut self, available: usize) -> Range<usize> {
        if self.columns.is_empty() {
            return 0..0;
        }
        self.selected_column = self.selected_column.min(self.columns.len() - 1);
        self.column_offset = self.column_offset.min(self.selected_column);
        loop {
            let end = self.fitting_end(self.column_offset, available);
            if self.selected_column < end || self.column_offset == self.selected_column {
                return self.column_offset..end.max(self.column_offset + 1);
            }
            self.column_offset += 1;
        }
    }

    /// The end of the run of columns from `start` that fits in `available`.
    fn fitting_end(&self, start: usize, available: usize) -> usize {
        let mut used = 0;
        for (index, column) in self.columns.iter().enumerate().skip(start) {
            if column.hidden {
                continue;
            }
            let needed = if used == 0 {
                column.shown_width()
            } else {
                column.shown_width() + COLUMN_SPACING
            };
            if used + needed > available && used > 0 {
                return index;
            }
            used += needed;
        }
        self.columns.len()
    }

    /// The rows that fit in `height` lines, scrolled so the selected one is
    /// among them.
    pub fn visible_rows(&mut self, height: usize) -> Range<usize> {
        if self.rows.is_empty() || height == 0 {
            return 0..0;
        }
        self.selected_row = self.selected_row.min(self.rows.len() - 1);
        if self.selected_row < self.row_offset {
            self.row_offset = self.selected_row;
        } else if self.selected_row >= self.row_offset + height {
            self.row_offset = self.selected_row + 1 - height;
        }
        self.row_offset..(self.row_offset + height).min(self.rows.len())
    }
}

/// Whether the text of `cell` has `needle`, given in lower case.
fn cell_matches(cell: &Cell, needle: &str) -> bool {
    let text = match cell {
        Cell::Text(text) | Cell::Number(text) => Cow::Borrowed(text.as_str()),
        Cell::Nested(json) => Cow::Owned(json_text::compact(json)),
        other => Cow::Owned(format::cell_line(other)),
    };
    if text.is_ascii() && needle.is_ascii() {
        // No mark is ASCII, so what is found is in the text itself.
        return holds_ascii(text.as_bytes(), needle.as_bytes());
    }
    // As it shows, and as it is copied.
    let holds = |text: String| text.to_lowercase().contains(needle);
    !needle.is_empty() && (holds(format::cell_line(cell)) || holds(format::cell_copied(cell)))
}

/// Whether `text` has `needle`, which is in lower case, in any case.
fn holds_ascii(text: &[u8], needle: &[u8]) -> bool {
    let Some(first) = needle.first() else {
        return false;
    };
    let starts = |byte: &u8| byte.to_ascii_lowercase() == *first;
    // A block is passed over at once when no match can start in it.
    const BLOCK: usize = 64;
    text.chunks(BLOCK).enumerate().any(|(block, bytes)| {
        bytes.iter().fold(false, |found, byte| found | starts(byte))
            && bytes.iter().enumerate().any(|(position, byte)| {
                let start = block * BLOCK + position;
                starts(byte)
                    && text
                        .get(start..start + needle.len())
                        .is_some_and(|part| part.eq_ignore_ascii_case(needle))
            })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::catalog::Column;

    fn number(text: &str) -> Cell {
        Cell::Number(text.into())
    }

    fn grid_of_widths(widths: &[usize]) -> Grid {
        let mut grid = Grid::new(
            widths.iter().map(|width| "x".repeat(*width)).collect(),
            vec![],
        );
        for (column, width) in grid.columns.iter_mut().zip(widths) {
            column.width = *width;
        }
        grid
    }

    #[test]
    fn a_column_is_as_wide_as_its_longest_value_up_to_a_limit() {
        let width_of = |text: String| {
            let grid = Grid::new(vec!["a".into()], vec![vec![Cell::Text(text)]]);
            grid.columns[0].width
        };
        let family = "👨\u{200D}👩";
        assert_eq!(width_of(family.repeat(5)), 10);
        for long in [family.repeat(30), "デ".repeat(30), "x".repeat(41)] {
            assert_eq!(width_of(long.clone()), MAXIMUM_COLUMN_WIDTH, "{long}");
        }
    }

    #[test]
    fn a_search_reads_ascii_as_it_reads_any_text() {
        let text = format!("{}The End of it\n", "nothing here ".repeat(20));
        for needle in [
            "the end", "of it", "n", "it", "nothing", "here t", "ends", "↵", "it↵", "zq",
        ] {
            let slow = format::cell_line(&Cell::Text(text.clone())).to_lowercase();
            let expected = slow.contains(needle);
            assert_eq!(
                cell_matches(&Cell::Text(text.clone()), needle),
                expected,
                "{needle}"
            );
        }
        let json = Cell::Nested("{\"Word\": [1, 2, \"a  b\"]}".into());
        for (needle, found) in [("\"word\":[1,2", true), ("a  b", true), ("1, 2", false)] {
            assert_eq!(cell_matches(&json, needle), found, "{needle}");
        }
        assert!(!cell_matches(&Cell::Text(text), ""));
    }

    #[test]
    fn a_new_search_forgets_what_the_last_one_lit() {
        let rows = vec![
            vec![Cell::Text("one".into())],
            vec![Cell::Text("two".into())],
        ];
        let mut grid = Grid::new(vec!["word".into()], rows);
        let lit = |grid: &Grid| [grid.is_lit(0, 0), grid.is_lit(1, 0)];
        grid.light("one", 0..2, &[0]);
        assert_eq!(lit(&grid), [true, false]);
        grid.light("two", 0..2, &[0]);
        assert_eq!(lit(&grid), [false, true]);
        grid.light("", 0..2, &[0]);
        assert_eq!(lit(&grid), [false, false]);
    }

    #[test]
    fn widths_fit_the_header_and_the_values_up_to_the_cap() {
        let long = "y".repeat(100);
        let grid = Grid::new(
            vec!["id".into(), "text".into()],
            vec![vec![number("123456"), Cell::Text(long)]],
        );
        assert_eq!(grid.columns[0].width, 6);
        assert_eq!(grid.columns[1].width, MAXIMUM_COLUMN_WIDTH);
    }

    #[test]
    fn a_column_of_numbers_reads_right_aligned_without_a_type() {
        let grid = Grid::new(
            vec!["n".into(), "t".into()],
            vec![
                vec![number("1"), Cell::Text("a".into())],
                vec![Cell::Null, Cell::Text("b".into())],
            ],
        );
        assert!(grid.columns[0].numeric);
        assert!(!grid.columns[1].numeric);
    }

    #[test]
    fn catalog_types_mark_numbers_and_primary_keys() {
        let mut grid = Grid::new(vec!["id".into(), "price".into()], vec![]);
        let details = RelationDetails {
            columns: vec![
                Column {
                    name: "id".into(),
                    data_type: "INTEGER".into(),
                    numeric: true,
                    nullable: false,
                    default: None,
                    comment: None,
                },
                Column {
                    name: "price".into(),
                    data_type: "DECIMAL(10,2)".into(),
                    numeric: true,
                    nullable: true,
                    default: None,
                    comment: None,
                },
            ],
            triggers: vec![],
            constraints: vec![crate::core::catalog::Constraint {
                kind: "PRIMARY KEY".into(),
                text: "PRIMARY KEY(id)".into(),
                columns: vec!["id".into()],
            }],
            indexes: vec![],
        };
        grid.apply_details(&details);
        assert!(grid.columns[0].primary_key);
        assert!(grid.columns[1].numeric);
        assert_eq!(grid.columns[1].width, "DECIMAL(10,2)".len());
    }

    #[test]
    fn the_column_window_follows_the_selection() {
        let mut grid = grid_of_widths(&[10, 10, 10, 10]);
        assert_eq!(grid.visible_columns(21), 0..2);
        grid.selected_column = 3;
        assert_eq!(grid.visible_columns(21), 2..4);
        grid.selected_column = 0;
        assert_eq!(grid.visible_columns(21), 0..2);
    }

    #[test]
    fn a_column_wider_than_the_screen_still_shows() {
        let mut grid = grid_of_widths(&[50, 10]);
        assert_eq!(grid.visible_columns(20), 0..1);
        grid.selected_column = 1;
        assert_eq!(grid.visible_columns(20), 1..2);
    }

    #[test]
    fn the_row_window_follows_the_selection() {
        let mut grid = Grid::new(
            vec!["n".into()],
            (0..10)
                .map(|index| vec![number(&index.to_string())])
                .collect(),
        );
        assert_eq!(grid.visible_rows(3), 0..3);
        grid.selected_row = 5;
        assert_eq!(grid.visible_rows(3), 3..6);
        grid.move_row(-5);
        assert_eq!(grid.visible_rows(3), 0..3);
        grid.move_row(100);
        assert_eq!(grid.selected_row, 9);
    }

    #[test]
    fn a_sorted_column_has_room_for_its_arrow() {
        let mut grid = Grid::new(vec!["stock".into()], vec![vec![number("2600")]]);
        assert_eq!(grid.columns[0].width, 5);
        grid.make_room_for_sort_mark("stock");
        assert_eq!(grid.columns[0].width, 7);
    }

    #[test]
    fn appended_rows_widen_their_columns() {
        let mut grid = Grid::new(vec!["n".into()], vec![vec![number("1")]]);
        grid.append(vec![vec![number("1234567")]]);
        assert_eq!(grid.rows.len(), 2);
        assert_eq!(grid.columns[0].width, 7);
    }

    #[test]
    fn a_hidden_column_is_stepped_over_until_it_is_shown_again() {
        let mut grid = grid_of_widths(&[10, 10, 10, 10]);
        grid.selected_column = 1;
        assert!(grid.hide_column());
        assert_eq!(grid.selected_column, 2);
        grid.move_column(-1);
        assert_eq!(grid.selected_column, 0);
        assert_eq!(grid.visible_columns(21), 0..3, "the hidden one is free");
        grid.show_every_column();
        assert_eq!(grid.visible_columns(21), 0..2);
        let mut single = grid_of_widths(&[10]);
        assert!(!single.hide_column(), "the last column stays");
    }

    #[test]
    fn a_search_goes_round_the_cells_both_ways() {
        let text = |text: &str| Cell::Text(text.into());
        let mut grid = Grid::new(
            vec!["a".into(), "b".into()],
            vec![
                vec![text("Pen"), text("ink")],
                vec![text("ink"), text("pen")],
            ],
        );
        assert!(grid.find("pen", true, true));
        assert_eq!((grid.selected_row, grid.selected_column), (0, 0));
        assert!(grid.find("pen", true, false));
        assert_eq!((grid.selected_row, grid.selected_column), (1, 1));
        assert!(grid.find("pen", true, false));
        assert_eq!((grid.selected_row, grid.selected_column), (0, 0));
        assert!(grid.find("ink", false, false));
        assert_eq!((grid.selected_row, grid.selected_column), (1, 0));
        assert!(!grid.find("paper", true, true));
    }

    #[test]
    fn a_new_grid_keeps_the_layout_of_the_one_before() {
        let mut before = grid_of_widths(&[4, 5, 6]);
        before.selected_column = 2;
        before.resize_column(9);
        before.columns[0].hidden = true;
        let mut after = grid_of_widths(&[4, 5, 6]);
        after.keep_layout_of(&before);
        assert_eq!(after.selected_column, 2);
        assert_eq!(after.columns[2].shown_width(), 15);
        assert!(after.columns[0].hidden);
    }
}
