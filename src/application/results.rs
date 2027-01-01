//! The rows on screen: sorting and filtering them, which rewrites their
//! statement, searching them, and laying out their columns.

use ratatui::crossterm::event::{KeyCode, KeyEvent};

use super::keys::{Pending, Prefix};
use super::{Application, Field, FieldLines, FilterBuilder, Loadable, Popup, Tab};
use crate::core::sql::browse::{Browse, Condition, Source};
use crate::format;
use crate::grid::Grid;

/// The rows of a relation, read a page at a time, or the result of a query.
#[derive(Debug, Default)]
pub struct ResultsView {
    /// The statement the rows come from.
    pub browse: Option<Browse>,
    pub grid: Option<Grid>,
    /// How many rows the statement has in all, for a relation's.
    pub count: Loadable<u64>,
    /// There are no more rows to read.
    pub exhausted: bool,
    /// The offset of the rows being read.
    pub loading_offset: Option<usize>,
    pub error: Option<String>,
    /// The first rows of the statement were cancelled: the grid, if any, still
    /// holds those of the one before.
    pub cancelled: bool,
    /// The rows are only the first ones: the row limit stopped the query, or
    /// what the rows take in memory.
    pub truncated: bool,
    /// It was what they take in memory.
    pub oversized: bool,
    /// How many statements returned rows; the last result shows.
    pub result_count: usize,
    pub elapsed: Option<std::time::Duration>,
}

impl ResultsView {
    /// The rows to read and copy from: none while the grid holds those of the
    /// statement before one that failed or was cancelled.
    pub fn shown_grid(&self) -> Option<&Grid> {
        let hidden = self.error.is_some() || self.cancelled;
        self.grid.as_ref().filter(|_| !hidden)
    }

    fn shown_grid_mut(&mut self) -> Option<&mut Grid> {
        let hidden = self.error.is_some() || self.cancelled;
        self.grid.as_mut().filter(|_| !hidden)
    }

    pub(super) fn of(browse: Browse) -> ResultsView {
        ResultsView {
            browse: Some(browse),
            ..ResultsView::default()
        }
    }

    /// Takes the marks off the rows; says whether there were any.
    pub(super) fn unmark(&mut self) -> bool {
        self.grid
            .as_mut()
            .is_some_and(|grid| !std::mem::take(&mut grid.marked_rows).is_empty())
    }
}

impl Application {
    pub(super) fn handle_rows_key(&mut self, key: KeyEvent, count: usize) {
        let steps = count.min(isize::MAX as usize) as isize;
        match key.code {
            KeyCode::Char('s') => self.cycle_sort(),
            KeyCode::Char('f') => self.filter_by_value(),
            KeyCode::Char('F') => self.open_filter_builder(),
            KeyCode::Char('X') => self.clear_filters(),
            KeyCode::Char('r' | 'R') => self.read_again(),
            KeyCode::Char('/') => {
                self.search.typing = true;
                self.search.text.clear();
            }
            KeyCode::Char('n') => self.find_match(true, false),
            KeyCode::Char('N') => self.find_match(false, false),
            KeyCode::Enter => self.open_row(Tab::Results),
            KeyCode::Char('K') => self.open_cell(),
            KeyCode::Char('y') => {
                self.copy_cell();
                self.pending = Pending {
                    count: None,
                    prefix: Some(Prefix::Copy),
                };
            }
            _ => {
                if let Some(grid) = self.results.shown_grid_mut() {
                    match key.code {
                        KeyCode::Char(' ') => grid.toggle_mark(),
                        KeyCode::Char('>') => grid.resize_column(steps),
                        KeyCode::Char('<') => grid.resize_column(-steps),
                        _ => {}
                    }
                }
            }
        }
    }

    /// The key after `z`: hides, shows and resets the columns.
    pub(super) fn handle_columns_key(&mut self, character: char) {
        let Some(grid) = self.results.grid.as_mut() else {
            return;
        };
        match character {
            'c' if !grid.hide_column() => self.refuse("the last column stays"),
            'o' => grid.show_every_column(),
            '=' => grid.reset_widths(),
            _ => {}
        }
    }

    // ── Sorting and filtering ───────────────────────────────────────────

    /// Changes the statement of the rows and reads them again, unless the
    /// SQL panel has something else, which that would overwrite.
    pub(super) fn rewrite(&mut self, change: impl FnOnce(&mut Browse)) {
        if self.editor.is_edited() {
            self.refuse("the SQL was edited: run it first, then filter or sort its rows");
            return;
        }
        let several = self.results.result_count > 1;
        if several && self.browse().is_some_and(Browse::is_whole) {
            self.refuse("these rows are the last of several results: run their statement alone");
            return;
        }
        self.abandon_rows();
        let Some(browse) = self.results.browse.as_mut() else {
            return;
        };
        change(browse);
        if let Some(grid) = self.results.grid.as_mut() {
            grid.first_row();
            grid.marked_rows.clear();
        }
        self.read_again();
    }

    fn cycle_sort(&mut self) {
        let column = self
            .results
            .shown_grid()
            .and_then(|grid| grid.columns.get(grid.selected_column))
            .map(|column| column.name.clone());
        if let Some(column) = column {
            self.rewrite(|browse| browse.cycle_sort(&column));
        }
    }

    /// Keeps the rows that have the value under the cursor.
    fn filter_by_value(&mut self) {
        let selected = self.results.shown_grid().and_then(Grid::selected_cell);
        let Some((column, cell)) = selected else {
            return;
        };
        let condition = match Condition::equal_to(&column.name, cell, self.engine()) {
            Ok(condition) => condition,
            Err(reason) => {
                self.refuse(format!("{reason}: filter with :where"));
                return;
            }
        };
        self.rewrite(|browse| {
            if !browse.conditions.contains(&condition) {
                browse.conditions.push(condition);
            }
        });
    }

    fn clear_filters(&mut self) {
        if self.browse().is_some_and(Browse::is_whole) {
            self.inform("no filter and no sort to clear");
            return;
        }
        self.rewrite(|browse| {
            browse.conditions.clear();
            browse.sorts.clear();
        });
    }

    fn open_filter_builder(&mut self) {
        let (Some(browse), Some(grid)) = (self.browse(), self.results.grid.as_ref()) else {
            return;
        };
        let builder = FilterBuilder::new(
            browse.conditions.clone(),
            &grid.columns,
            self.engine().operators(),
        );
        self.popup = Some(Popup::Filters(builder));
    }

    // ── Searching ───────────────────────────────────────────────────────

    pub(super) fn handle_search_key(&mut self, key: KeyEvent) {
        match key.code {
            KeyCode::Esc => {
                self.search.typing = false;
                self.search.text.clear();
            }
            KeyCode::Enter => {
                self.search.typing = false;
                self.find_match(true, true);
            }
            _ => {
                if let Some(text) = Application::typed(&self.search.text, key) {
                    self.search.text = text;
                }
            }
        }
    }

    fn find_match(&mut self, forward: bool, include_current: bool) {
        let needle = self.search.text.to_lowercase();
        if needle.is_empty() {
            return;
        }
        let found = self
            .results
            .shown_grid_mut()
            .is_some_and(|grid| grid.find(&needle, forward, include_current));
        if found {
            self.load_more_if_near_end();
        } else {
            let text = format!("no loaded row has “{}”", self.search.text);
            self.refuse(text);
        }
    }

    // ── In full ─────────────────────────────────────────────────────────

    /// What the rows on screen are of, for a title.
    pub fn source_name(&self) -> String {
        match self.browse().map(|browse| &browse.source) {
            Some(Source::Relation(name)) => name.display(),
            Some(Source::Query(_)) => "query".to_string(),
            None => String::new(),
        }
    }

    /// Opens the selected row of a tab's grid, every value in full.
    pub(super) fn open_row(&mut self, tab: Tab) {
        let (grid, source) = if tab == Tab::Summary {
            let relation = self.current_relation();
            let name = relation.map(|relation| relation.name.display());
            (self.summary.ready(), name.unwrap_or_default())
        } else {
            (self.results.shown_grid(), self.source_name())
        };
        let Some(grid) = grid else { return };
        let Some(cells) = grid.selected_cells() else {
            return;
        };
        let fields = grid
            .columns
            .iter()
            .zip(cells)
            .map(|(column, cell)| Field::of(column, cell))
            .collect();
        let number = format::grouped_count(grid.selected_row as u64 + 1);
        self.popup = Some(Popup::Row {
            title: format!("Row {number} · {source}"),
            fields,
            scroll: 0,
            lines: FieldLines::default(),
        });
    }

    fn open_cell(&mut self) {
        let selected = self.results.shown_grid().and_then(Grid::selected_cell);
        if let Some((column, cell)) = selected {
            self.popup = Some(Popup::Row {
                title: format::name(&column.name),
                fields: vec![Field::of(column, cell)],
                scroll: 0,
                lines: FieldLines::default(),
            });
        }
    }

    /// Opens the selected step of the plan, every detail in full.
    pub(super) fn open_step(&mut self) {
        let step = self
            .plan
            .ready()
            .and_then(|plan| plan.steps.get(self.plan_selected));
        let Some(step) = step else { return };
        let count = |count: Option<u64>| count.map(format::grouped_count);
        let facts = [
            ("rows", count(step.rows)),
            ("estimated rows", count(step.estimated_rows)),
            ("own time", step.seconds.map(format::seconds)),
        ];
        let facts = facts
            .into_iter()
            .filter_map(|(name, value)| Some((name.to_string(), value?)));
        let fields = facts
            .chain(step.details.iter().cloned())
            .map(|(name, value)| Field {
                name,
                data_type: None,
                value,
                definition: false,
                null: false,
            })
            .collect();
        self.popup = Some(Popup::Row {
            title: format::name(&step.name),
            fields,
            scroll: 0,
            lines: FieldLines::default(),
        });
    }
}
