//! What a finished query does to the state: each slot's result lands in the
//! view that asked for it, and the status line says how it went.
//!
//! [`Application::tick`] hands every completion the runner reports to
//! [`Application::apply`].

use std::time::Duration;

use super::{Application, Loadable, Outcome, Popup, StatusKind};
use crate::core::catalog::{RelationDetails, RowEstimate};
use crate::core::cli::QueryError;
use crate::core::query_output::{MAX_OUTPUT_BYTES, QueryOutput, ResultSet};
use crate::core::runner::{Completion, Slot};
use crate::core::sql::browse::Browse;
use crate::format;
use crate::grid::Grid;

impl Application {
    pub(super) fn apply(&mut self, completion: Completion) {
        let Completion {
            slot,
            elapsed,
            result,
        } = completion;
        let output = match result {
            Ok(output) => output,
            Err(QueryError::Cancelled) => return,
            Err(error) => {
                self.apply_error(slot, error.to_string());
                return;
            }
        };
        match slot {
            Slot::Details => self.apply_details(&output),
            Slot::Rows => self.apply_rows(output, elapsed),
            Slot::Count => self.apply_count(&output),
            Slot::Summary => self.apply_summary(output, elapsed),
            Slot::Plan => self.apply_plan(&output, elapsed),
            Slot::References => self.apply_references(&output),
            Slot::Estimates => self.apply_estimates(&output),
        }
    }

    /// The structure of the current relation, when the rows on screen are
    /// its own: a query's columns can share a name and not be the same.
    fn details_of_rows(&self) -> Option<&RelationDetails> {
        let rows = self.browse().and_then(Browse::relation_name)?;
        let current = &self.current_relation()?.name;
        self.details.ready().filter(|_| rows == current)
    }

    fn apply_details(&mut self, output: &QueryOutput) {
        match self.engine().read_details(output) {
            Ok(details) => {
                self.details = Loadable::Ready(details);
                let Some(details) = self.details_of_rows().cloned() else {
                    return;
                };
                match self.results.grid.as_mut() {
                    // Rows that came first, and were none, named no columns.
                    Some(grid) if grid.columns.is_empty() => {
                        self.results.grid = Some(self.first_grid(ResultSet::default()));
                    }
                    Some(grid) => grid.apply_details(&details),
                    None => {}
                }
            }
            Err(message) => self.apply_error(Slot::Details, message),
        }
    }

    fn apply_count(&mut self, output: &QueryOutput) {
        let count = output
            .last()
            .and_then(|set| set.rows.first().and_then(|row| set.cell(row, "row_count")))
            .and_then(|cell| cell.as_unsigned());
        self.results.count = match count {
            Some(count) => {
                self.settle_estimate(count);
                Loadable::Ready(count)
            }
            None => Loadable::Failed("no count".into()),
        };
    }

    /// The rows of the tables, for the schema panel.
    fn apply_estimates(&mut self, output: &QueryOutput) {
        for (position, estimate) in self.engine().read_estimates(output) {
            if let Some(relation) = self.catalog.relations.get_mut(position) {
                relation.estimated_rows = Some(estimate);
            }
        }
    }

    /// Puts the exact count of a whole table in place of an estimate that
    /// stopped short of it.
    fn settle_estimate(&mut self, count: u64) {
        let position = self
            .browse()
            .filter(|browse| browse.conditions.is_empty())
            .and_then(Browse::relation_name)
            .and_then(|name| self.catalog.position(name));
        if let Some(relation) = position.and_then(|index| self.catalog.relations.get_mut(index))
            && matches!(relation.estimated_rows, Some(RowEstimate::MoreThan(_)))
        {
            relation.estimated_rows = Some(RowEstimate::About(count));
        }
    }

    /// Rows of the statement on screen: the first ones replace the grid, the
    /// next ones extend it.
    fn apply_rows(&mut self, output: QueryOutput, elapsed: Duration) {
        let offset = self.results.loading_offset.take().unwrap_or(0);
        let paged = self.browse().and_then(Browse::relation_name).is_some();
        self.results.result_count = output.result_sets.len();
        self.results.truncated = output.truncated;
        self.results.oversized = output.oversized;
        self.results.elapsed = Some(elapsed);
        let set = output.result_sets.into_iter().last().unwrap_or_default();
        self.results.exhausted =
            !paged || output.truncated || set.rows.len() < self.settings.page_size;
        match (offset, self.results.grid.as_mut()) {
            (0, _) | (_, None) => self.results.grid = Some(self.first_grid(set)),
            (_, Some(grid)) => grid.append(set.rows),
        }
        let loaded = self.results.grid.as_ref().map_or(0, |grid| grid.rows.len());
        self.finish_in_history(Outcome::Rows {
            count: loaded,
            elapsed,
        });
        let rows = format::grouped_count(loaded as u64);
        let elapsed = format::duration(elapsed);
        self.inform(match (paged, self.results.truncated) {
            _ if self.results.oversized => format!(
                "first {rows} rows: the next ones take more than the {} MiB dbrs reads",
                MAX_OUTPUT_BYTES >> 20
            ),
            (true, _) => format!("{rows} rows loaded · {elapsed}"),
            (false, true) => format!("first {rows} rows · {elapsed}"),
            (false, false) => format!("{rows} rows · {elapsed}"),
        });
    }

    /// The grid of the first rows. A relation without rows still shows its
    /// columns, named from its structure, and a filter that lets nothing
    /// through leaves those that were there. The columns keep the layout they
    /// had before a new sort or filter.
    fn first_grid(&self, set: ResultSet) -> Grid {
        let previous = self.results.grid.as_ref();
        let mut grid = if set.columns.is_empty() {
            let from_details = self.details_of_rows().map(|details| {
                let names = details.columns.iter().map(|column| column.name.clone());
                names.collect::<Vec<_>>()
            });
            let from_before =
                previous.filter(|_| self.browse().is_some_and(|browse| !browse.is_whole()));
            let names = from_details.or(from_before.map(|grid| {
                let names = grid.columns.iter().map(|column| column.name.clone());
                names.collect()
            }));
            Grid::new(names.unwrap_or_default(), Vec::new())
        } else {
            Grid::new(set.columns, set.rows)
        };
        if let Some(details) = self.details_of_rows() {
            grid.apply_details(details);
        }
        for sort in self.browse().iter().flat_map(|browse| &browse.sorts) {
            grid.make_room_for_sort_mark(&sort.column);
        }
        if let Some(previous) = previous {
            grid.keep_layout_of(previous);
        }
        grid
    }

    fn apply_summary(&mut self, output: QueryOutput, elapsed: Duration) {
        let set = output.result_sets.into_iter().last();
        let grid = set.map(Grid::from_result_set).unwrap_or_default();
        self.summary = Loadable::Ready(grid);
        self.inform(format!("summarized · {}", format::duration(elapsed)));
    }

    fn apply_plan(&mut self, output: &QueryOutput, elapsed: Duration) {
        match self.engine().read_plan(output) {
            Ok(plan) => {
                self.plan = Loadable::Ready(plan);
                self.inform(format!("explained · {}", format::duration(elapsed)));
            }
            Err(message) => self.apply_error(Slot::Plan, message),
        }
    }

    /// The counts of the rows behind each entry of the references popup.
    fn apply_references(&mut self, output: &QueryOutput) {
        let (Some(set), Some(Popup::References(list))) = (output.last(), self.popup.as_mut())
        else {
            return;
        };
        for row in &set.rows {
            let number = |name| set.cell(row, name).and_then(|cell| cell.as_unsigned());
            if let (Some(position), Some(count)) = (number("position"), number("row_count"))
                && let Some(entry) = list.entries.get_mut(position as usize)
            {
                entry.rows = Loadable::Ready(count);
            }
        }
    }

    /// A failed query: its view shows the whole message, the status line its
    /// first line.
    fn apply_error(&mut self, slot: Slot, message: String) {
        // The panel goes without counts: what is wrong with a table shows when
        // it is opened.
        if slot == Slot::Estimates {
            return;
        }
        let first_line = format::readable(message.lines().next().unwrap_or_default());
        match slot {
            Slot::Details => self.details = Loadable::Failed(message),
            Slot::Count => self.results.count = Loadable::Failed(message),
            Slot::Rows => {
                if self.results.loading_offset.take() == Some(0) {
                    self.results.exhausted = true;
                }
                self.results.error = Some(message);
                self.finish_in_history(Outcome::Failed);
            }
            Slot::Summary => self.summary = Loadable::Failed(message),
            Slot::Plan => self.plan = Loadable::Failed(message),
            Slot::Estimates => {}
            Slot::References => {
                if let Some(Popup::References(list)) = self.popup.as_mut() {
                    for entry in &mut list.entries {
                        entry.rows = Loadable::Failed(message.clone());
                    }
                }
            }
        }
        self.set_status(StatusKind::Error, first_line);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::application::Settings;
    use crate::core::catalog::Startup;
    use crate::core::cli::DatabaseCli;
    use crate::core::query_output::parse_output;
    use crate::duckdb::Duckdb;

    /// Gives `application` the answer `output` in `slot`.
    fn answer(application: &mut Application, slot: Slot, output: &str) {
        application.apply(Completion {
            slot,
            elapsed: Duration::ZERO,
            result: Ok(parse_output(output).unwrap()),
        });
    }

    #[test]
    fn an_empty_relation_has_its_columns_whichever_answer_comes_first() {
        let startup = "[{\"version\":\"v1\",\"database_name\":\"shop\"}]\n\
             [{\"schema_name\":\"main\",\"relation_name\":\"empty\",\"kind\":\"table\"}]\n[]\n";
        let details = "[{\"column_name\":\"id\",\"data_type\":\"INTEGER\"}]\n[]\n[]\n";
        let rows_first = [(Slot::Rows, "[]\n"), (Slot::Details, details)];
        let details_first = [rows_first[1], rows_first[0]];
        for answers in [rows_first, details_first] {
            let settings = Settings {
                row_limit: 10,
                page_size: 10,
            };
            let mut application = Application::new(
                DatabaseCli::new(&Duckdb, "/nonexistent/duckdb", "/nonexistent/file"),
                Startup::from_output(&parse_output(startup).unwrap()).unwrap(),
                settings,
            );
            for (slot, output) in answers {
                answer(&mut application, slot, output);
            }
            let grid = application.results.grid.unwrap();
            assert_eq!(grid.columns.len(), 1, "{:?} came first", answers[0].0);
            assert_eq!(grid.columns[0].data_type.as_deref(), Some("INTEGER"));
        }
    }

    #[test]
    fn rows_cut_by_their_size_say_so_and_ask_for_no_more() {
        let startup = "[{\"version\":\"v1\",\"database_name\":\"shop\"}]\n\
             [{\"schema_name\":\"main\",\"relation_name\":\"large\",\"kind\":\"table\"}]\n[]\n";
        let settings = Settings {
            row_limit: 10,
            page_size: 10,
        };
        let mut application = Application::new(
            DatabaseCli::new(&Duckdb, "/nonexistent/duckdb", "/nonexistent/file"),
            Startup::from_output(&parse_output(startup).unwrap()).unwrap(),
            settings,
        );
        let mut output = parse_output("[{\"id\":1},\n{\"id\":2}]\n").unwrap();
        output.truncated = true;
        output.oversized = true;
        application.apply(Completion {
            slot: Slot::Rows,
            elapsed: Duration::ZERO,
            result: Ok(output),
        });
        let status = application.status.as_ref().unwrap().text.clone();
        assert!(
            status.contains("first 2 rows") && status.contains("256 MiB"),
            "{status}"
        );
        assert!(application.results.exhausted);
    }
}
