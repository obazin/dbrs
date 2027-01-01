//! What a chart draws: which columns of the rows it takes, and the labels and
//! numbers it reads from them.

use crate::core::query_output::Cell;
use crate::format;
use crate::grid::Grid;

/// The widest label beside a bar.
pub const WIDEST_LABEL: usize = 28;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ChartKind {
    #[default]
    Bars,
    Line,
}

impl ChartKind {
    pub const ALL: [ChartKind; 2] = [ChartKind::Bars, ChartKind::Line];

    pub fn label(self) -> &'static str {
        match self {
            ChartKind::Bars => "bars",
            ChartKind::Line => "line",
        }
    }
}

/// A chart of a grid: its columns are indexes into the grid's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Chart {
    pub kind: ChartKind,
    pub label_column: usize,
    pub value_column: usize,
}

impl Chart {
    /// The columns a chart can draw: those that hold numbers.
    pub fn value_columns(grid: &Grid) -> Vec<usize> {
        (0..grid.columns.len())
            .filter(|index| grid.columns[*index].numeric)
            .collect()
    }

    /// A chart of the first numbers that are not a key, by the first column
    /// that is not a number; `None` when nothing in the grid is a number.
    pub fn suggested(grid: &Grid) -> Option<Chart> {
        let values = Chart::value_columns(grid);
        let is_key = |index: &usize| {
            let column = &grid.columns[*index];
            column.primary_key || column.foreign_key
        };
        let value_column = values
            .iter()
            .find(|index| !is_key(index))
            .or(values.first())
            .copied()?;
        let label_column = (0..grid.columns.len())
            .find(|index| !grid.columns[*index].numeric)
            .unwrap_or(0);
        Some(Chart {
            kind: ChartKind::default(),
            label_column,
            value_column,
        })
    }

    /// Each row's label and number, in the order of the rows. A row without a
    /// finite number has nothing to draw and is left out.
    pub fn points(&self, grid: &Grid) -> Vec<(String, f64)> {
        grid.rows
            .iter()
            .filter_map(|row| {
                let value = row.get(self.value_column).and_then(Cell::as_text)?;
                let value: f64 = value.parse().ok()?;
                let label = row
                    .get(self.label_column)
                    .map(|cell| format::cell_start(cell, WIDEST_LABEL))
                    .unwrap_or_default();
                value.is_finite().then_some((label, value))
            })
            .collect()
    }

    /// `stock by category`.
    pub fn title(&self, grid: &Grid) -> String {
        let name = |index: usize| {
            grid.columns
                .get(index)
                .map(|column| format::name(&column.name))
                .unwrap_or_default()
        };
        format!("{} by {}", name(self.value_column), name(self.label_column))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn number(text: &str) -> Cell {
        Cell::Number(text.into())
    }

    #[test]
    fn the_suggestion_skips_the_key_and_labels_with_the_text() {
        let mut grid = Grid::new(
            vec!["id".into(), "name".into(), "stock".into()],
            vec![
                vec![number("1"), Cell::Text("pens".into()), number("4")],
                vec![number("2"), Cell::Text("inks".into()), Cell::Null],
                vec![number("3"), Cell::Null, number("2.5")],
            ],
        );
        grid.columns[0].primary_key = true;
        let chart = Chart::suggested(&grid).unwrap();
        assert_eq!((chart.label_column, chart.value_column), (1, 2));
        assert_eq!(chart.title(&grid), "stock by name");
        assert_eq!(
            chart.points(&grid),
            [("pens".to_string(), 4.0), ("NULL".to_string(), 2.5)]
        );
    }

    #[test]
    fn rows_without_a_number_have_no_chart() {
        let grid = Grid::new(vec!["name".into()], vec![vec![Cell::Text("a".into())]]);
        assert_eq!(Chart::suggested(&grid), None);
    }
}
