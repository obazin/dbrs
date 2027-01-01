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

const TOO_LARGE: &str = "too large for the terminal's clipboard: copy less than 1 MiB";

/// Said of a value that was not read whole: a copy of its start would pass for
/// all of it.
const CUT_VALUE: &str = "only the start of a long value was read: it cannot be copied";

fn is_cut(cell: &Cell) -> bool {
    matches!(cell, Cell::Blob(blob) if !blob.is_whole())
}

impl Application {
    pub(super) fn copy(&mut self, text: String, what: &str) {
        if text.len() > LARGEST_COPY {
            self.refuse(TOO_LARGE);
            return;
        }
        // Copied as it is stored: pasted in a terminal, what does not show here
        // can act there.
        if format::holds_hidden(&text) {
            self.warn(format!(
                "copied with hidden characters, mind where you paste: {what}"
            ));
        } else {
            self.inform(format!("copied {what}"));
        }
        self.clipboard = Some(text);
    }

    pub(super) fn copy_cell(&mut self) {
        let selected = self.results.shown_grid().and_then(Grid::selected_cell);
        if let Some((_, cell)) = selected {
            if is_cut(cell) {
                self.refuse(CUT_VALUE);
                return;
            }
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
            .map(|cells| (!cells.iter().any(is_cut)).then(|| tab_separated(cells)));
        match row {
            Some(Some(row)) => self.copy(row, "the row"),
            Some(None) => self.refuse(CUT_VALUE),
            None => {}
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
        let chosen = || {
            let rows = grid.rows.iter().enumerate();
            rows.filter(|(index, _)| {
                grid.marked_rows.is_empty() || grid.marked_rows.contains(index)
            })
        };
        // Before anything is written: no format is shorter than its values.
        let length: usize = chosen()
            .flat_map(|(_, row)| columns.iter().filter_map(|index| row.get(*index)))
            .map(Cell::text_length)
            .sum();
        if length > LARGEST_COPY {
            self.refuse(TOO_LARGE);
            return;
        }
        let rows: Vec<Vec<Cell>> = chosen()
            .map(|(_, row)| {
                columns
                    .iter()
                    .map(|index| row.get(*index).cloned().unwrap_or(Cell::Null))
                    .collect()
            })
            .collect();
        if rows.iter().flatten().any(is_cut) {
            self.refuse(CUT_VALUE);
            return;
        }
        let rows: Vec<&[Cell]> = rows.iter().map(Vec::as_slice).collect();
        let table = self
            .browse()
            .and_then(Browse::relation_name)
            .map_or_else(|| quote_identifier("query"), qualified_name);
        let text = copy_format.write(self.engine(), &table, &names, &rows);
        let count = format::counted(rows.len(), "row", "rows");
        self.copy(text, &format!("{count} as {}", copy_format.name()));
    }
}
