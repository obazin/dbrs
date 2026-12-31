//! Copying: a value, a row or several rows, as text for the terminal's
//! clipboard. `main` hands it to the terminal.

use super::Application;
use crate::copy_format::{CopyFormat, tab_separated};
use crate::core::query_output::Cell;
use crate::core::sql::browse::Browse;
use crate::core::sql::{qualified_name, quote_identifier};
use crate::format;
use crate::grid::Grid;

/// The most text copied: terminals drop a longer one without a word.
const LARGEST_COPY: usize = 1 << 20;

impl Application {
    pub(super) fn copy(&mut self, text: String, what: &str) {
        if text.len() > LARGEST_COPY {
            self.refuse("too large for the terminal's clipboard: copy less than 1 MiB");
            return;
        }
        self.clipboard = Some(text);
        self.inform(format!("copied {what}"));
    }

    pub(super) fn copy_cell(&mut self) {
        let selected = self.results.shown_grid().and_then(Grid::selected_cell);
        if let Some((_, cell)) = selected {
            let text = match cell {
                Cell::Null => String::new(),
                cell => format::cell_full(cell),
            };
            self.copy(text, "the value; y again copies the row");
        }
    }

    pub(super) fn copy_row(&mut self) {
        let row = self
            .results
            .shown_grid()
            .and_then(|grid| grid.selected_cells())
            .map(tab_separated);
        if let Some(row) = row {
            self.copy(row, "the row");
        }
    }

    /// Copies the marked rows, or every loaded row when none is marked, in
    /// the columns that show.
    pub(super) fn copy_rows(&mut self, copy_format: CopyFormat) {
        let Some(grid) = self.results.shown_grid() else {
            self.refuse("no rows to copy");
            return;
        };
        let columns = grid.shown_columns();
        let names: Vec<&str> = columns
            .iter()
            .map(|index| grid.columns[*index].name.as_str())
            .collect();
        let rows: Vec<Vec<Cell>> = grid
            .rows
            .iter()
            .enumerate()
            .filter(|(index, _)| grid.marked_rows.is_empty() || grid.marked_rows.contains(index))
            .map(|(_, row)| {
                columns
                    .iter()
                    .map(|index| row.get(*index).cloned().unwrap_or(Cell::Null))
                    .collect()
            })
            .collect();
        let rows: Vec<&[Cell]> = rows.iter().map(Vec::as_slice).collect();
        let table = self
            .browse()
            .and_then(Browse::relation_name)
            .map_or_else(|| quote_identifier("query"), qualified_name);
        let text = copy_format.write(&table, &names, &rows);
        let count = format::counted(rows.len(), "row", "rows");
        self.copy(text, &format!("{count} as {}", copy_format.name()));
    }
}
