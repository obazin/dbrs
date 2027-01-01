//! What shows: opening a relation or a query, reading its rows a page at a
//! time, cancelling, and going back to what was shown before.

use std::time::Instant;

use ratatui::crossterm::event::{KeyCode, KeyEvent};

use super::motion::Motion;
use super::{Application, Focus, Loadable, Outcome, RelationsCursor, ResultsView, Tab};
use crate::core::catalog::RelationName;
use crate::core::runner::Slot;
use crate::core::sql::{self, browse::Browse, browse::Source};

/// Rows left below the selection when the next page is asked for.
const PAGE_LOOKAHEAD: usize = 20;

/// The places `Ctrl+o` can go back to. Each keeps its rows, so there are few.
const MOST_PLACES: usize = 10;

/// Something that was on screen, kept as it was left.
pub(super) struct Place {
    current: Option<usize>,
    results: ResultsView,
}

impl Application {
    // ── The schema panel ────────────────────────────────────────────────

    pub(super) fn handle_schema_key(&mut self, key: KeyEvent) {
        match key.code {
            KeyCode::Char('/') => self.filtering = true,
            KeyCode::Enter => {
                self.open_selected(true);
                if self.tab == Tab::Explain {
                    self.set_tab(Tab::Results);
                }
                self.focus = Focus::Results;
            }
            KeyCode::Char('y') => {
                let name = self
                    .selected_relation_index()
                    .map(|index| sql::qualified_name(&self.catalog.relations[index].name));
                if let Some(name) = name {
                    self.copy(name, "the name");
                }
            }
            _ => {}
        }
    }

    pub(super) fn handle_filter_key(&mut self, key: KeyEvent) {
        match key.code {
            KeyCode::Esc => {
                self.filtering = false;
                self.set_filter(String::new());
            }
            KeyCode::Enter => self.filtering = false,
            KeyCode::Down => self.move_sidebar(Motion::Rows(1)),
            KeyCode::Up => self.move_sidebar(Motion::Rows(-1)),
            _ => {
                if let Some(filter) = Application::typed(&self.filter, key) {
                    self.set_filter(filter);
                }
            }
        }
    }

    /// Changes the schema panel's filter, keeping the selected relation when
    /// it still shows.
    pub fn set_filter(&mut self, filter: String) {
        let selected = self.selected_relation_index();
        self.filter = filter;
        let needle = self.filter.to_lowercase();
        self.visible = self
            .catalog
            .relations
            .iter()
            .enumerate()
            .filter(|(_, relation)| {
                let name = &relation.name;
                // As it is stored, and as it shows.
                let texts = [format!("{}.{}", name.schema, name.name), name.display()];
                texts
                    .iter()
                    .any(|text| text.to_lowercase().contains(&needle))
            })
            .map(|(index, _)| index)
            .collect();
        self.sidebar_selected = 0;
        if let Some(selected) = selected.or(self.current) {
            self.select_in_sidebar(selected);
        }
        if self.selected_relation_index() != selected {
            self.selection_moved = Some(Instant::now());
        }
    }

    pub(super) fn move_sidebar(&mut self, motion: Motion) {
        let selected = motion.in_list(self.sidebar_selected, self.visible.len());
        if selected != self.sidebar_selected {
            self.sidebar_selected = selected;
            self.selection_moved = Some(Instant::now());
        }
    }

    fn select_in_sidebar(&mut self, relation: usize) {
        if let Some(position) = self.visible.iter().position(|index| *index == relation) {
            self.sidebar_selected = position;
        }
    }

    /// Opens the relation under the schema panel's cursor, unless its rows
    /// already show. `remember` lets `Ctrl+o` come back to what showed.
    pub(super) fn open_selected(&mut self, remember: bool) {
        self.selection_moved = None;
        let Some(index) = self.selected_relation_index() else {
            return;
        };
        let name = self.catalog.relations[index].name.clone();
        let shows = self.browse().and_then(Browse::relation_name) == Some(&name);
        if !shows {
            self.show(Browse::relation(name), remember);
        }
    }

    // ── What shows ──────────────────────────────────────────────────────

    /// Shows the rows of `browse`, and its relation in the other tabs.
    pub(super) fn show(&mut self, browse: Browse, remember: bool) {
        if remember {
            self.leave();
            self.forward.clear();
        }
        self.keep_draft(&browse.statement());
        let relation = browse
            .relation_name()
            .and_then(|name| self.catalog.position(name));
        if let Some(index) = relation {
            self.set_current(index);
        }
        self.abandon_rows();
        self.results = ResultsView::of(browse);
        self.chart = None;
        self.search.text.clear();
        self.read_again();
    }

    /// Reads the statement's rows from the first one, after a change to it or
    /// to see them again. The rows on screen stay until the new ones come.
    pub(super) fn read_again(&mut self) {
        let Some(browse) = self.browse() else {
            return;
        };
        self.editor.write(&browse.statement());
        self.runner.cancel(Slot::Plan);
        self.plan = Loadable::Idle;
        self.plan_selected = 0;
        self.results.exhausted = false;
        self.request_rows(0);
        self.request_count();
    }

    /// Reads the rows from `offset` on: a page of a relation, or the whole
    /// result of a query, up to the row limit.
    fn request_rows(&mut self, offset: usize) {
        let Some(browse) = self.browse() else {
            return;
        };
        let (statement, limit) = match &browse.source {
            Source::Relation(name) => {
                let page_size = self.settings.page_size;
                let Some(index) = self.catalog.position(name) else {
                    return;
                };
                let relation = &self.catalog.relations[index];
                let engine = self.engine();
                let statement = engine.page_statement(browse, relation, page_size, offset);
                (statement, page_size)
            }
            Source::Query(_) => (browse.statement(), self.settings.row_limit),
        };
        self.results.loading_offset = Some(offset);
        self.results.error = None;
        self.results.cancelled = false;
        self.runner.submit(Slot::Rows, statement, limit);
    }

    /// Counts the rows of a relation; a query's are only read, since counting
    /// them would run it twice.
    fn request_count(&mut self) {
        self.runner.cancel(Slot::Count);
        self.results.count = Loadable::Idle;
        if let Some(browse) = self.browse()
            && browse.relation_name().is_some()
        {
            let statement = self.engine().count_statement(std::slice::from_ref(browse));
            self.results.count = Loadable::Loading;
            self.runner.submit(Slot::Count, statement, 1);
        }
    }

    pub(super) fn load_more_if_near_end(&mut self) {
        let Some(grid) = self.results.grid.as_ref() else {
            return;
        };
        let near_end = grid.selected_row + PAGE_LOOKAHEAD >= grid.rows.len();
        let more = !self.results.exhausted && self.results.loading_offset.is_none();
        if near_end && more && !grid.is_empty() {
            let offset = grid.rows.len();
            self.request_rows(offset);
        }
    }

    /// Makes `index` the relation of the structure, summary and relations
    /// tabs, and reads its structure.
    fn set_current(&mut self, index: usize) {
        if !self.filtering {
            self.select_in_sidebar(index);
        }
        if self.current == Some(index) {
            return;
        }
        self.current = Some(index);
        self.details = Loadable::Loading;
        self.summary = Loadable::Idle;
        self.runner.cancel(Slot::Summary);
        self.structure_selected = 0;
        self.relations_cursor = RelationsCursor::default();
        let statement = self
            .engine()
            .details_statement(&self.catalog.relations[index].name);
        self.runner.submit(Slot::Details, statement, usize::MAX);
    }

    fn current_name(&self) -> Option<RelationName> {
        self.current_relation()
            .map(|relation| relation.name.clone())
    }

    /// Runs the text of the SQL panel. The statement of the rows on screen
    /// reads them again; any other is a query of its own.
    pub(super) fn run_editor(&mut self) {
        if self.editor.is_blank() {
            self.refuse("nothing to run: the SQL panel is empty");
            return;
        }
        let text = self.editor.text();
        let first_word = text.split_whitespace().next().unwrap_or_default();
        if first_word.eq_ignore_ascii_case("explain") {
            self.refuse("write the query alone, then :explain or :explain analyze");
            return;
        }
        if !matches!(self.tab, Tab::Results | Tab::Chart) {
            self.set_tab(Tab::Results);
        }
        let edited = self.editor.is_edited();
        if edited {
            self.history.record(&text, Outcome::Running);
            self.show(Browse::query(text), true);
        } else {
            self.read_again();
        }
    }

    /// Keeps the text of the SQL panel in the history when `statement` is
    /// about to replace it and it is the user's own.
    pub(super) fn keep_draft(&mut self, statement: &str) {
        let text = self.editor.text();
        if self.editor.is_edited() && !self.editor.is_blank() && text != statement {
            self.history.keep_draft(&text);
        }
    }

    pub(super) fn run_summary(&mut self) {
        let Some(name) = self.current_name() else {
            return;
        };
        let details = self.details.ready();
        match self.engine().summary_statement(&name, details) {
            Ok(statement) => {
                self.summary = Loadable::Loading;
                self.runner.submit(Slot::Summary, statement, usize::MAX);
            }
            Err(reason) => self.refuse(reason),
        }
    }

    /// Shows the plan of the SQL panel's text, measured by running it when
    /// `analyze` is set.
    pub(super) fn explain(&mut self, analyze: bool) {
        if self.editor.is_blank() {
            self.refuse("nothing to explain: the SQL panel is empty");
            return;
        }
        let text = self.editor.text();
        if self.engine().holds_several_statements(&text) {
            self.refuse("only one statement can be explained at a time");
            return;
        }
        self.set_tab(Tab::Explain);
        self.plan = Loadable::Loading;
        self.plan_selected = 0;
        self.runner.submit_plan(Slot::Plan, &text, analyze);
    }

    // ── Going back ──────────────────────────────────────────────────────

    /// Puts what shows among the places `Ctrl+o` goes back to.
    fn leave(&mut self) {
        if let Some(place) = self.take_place() {
            self.back.push(place);
            if self.back.len() > MOST_PLACES {
                self.back.remove(0);
            }
        }
    }

    fn take_place(&mut self) -> Option<Place> {
        self.results.browse.as_ref()?;
        self.abandon_rows();
        self.runner.cancel(Slot::Count);
        Some(Place {
            current: self.current,
            results: std::mem::take(&mut self.results),
        })
    }

    pub(super) fn go_back(&mut self) {
        match self.back.pop() {
            Some(place) => {
                let left = self.take_place();
                self.forward.extend(left);
                self.return_to(place);
            }
            None => self.inform("nothing was shown before"),
        }
    }

    pub(super) fn go_forward(&mut self) {
        match self.forward.pop() {
            Some(place) => {
                let left = self.take_place();
                self.back.extend(left);
                self.return_to(place);
            }
            None => self.inform("nothing was shown after"),
        }
    }

    /// Shows a place again with the rows it had, and reads what it was still
    /// waiting for when it was left.
    fn return_to(&mut self, place: Place) {
        self.selection_moved = None;
        if let Some(index) = place.current {
            self.set_current(index);
        }
        self.results = place.results;
        self.chart = None;
        self.runner.cancel(Slot::Plan);
        self.plan = Loadable::Idle;
        let statement = self.browse().map(Browse::statement).unwrap_or_default();
        self.keep_draft(&statement);
        self.editor.write(&statement);
        if let Some(offset) = self.results.loading_offset {
            self.request_rows(offset);
        }
        if self.results.count.is_loading() {
            self.request_count();
        }
        self.status = None;
    }

    // ── Cancelling ──────────────────────────────────────────────────────

    /// Cancels what the visible tab is waiting for.
    pub(super) fn cancel_visible(&mut self) -> bool {
        let slot = match self.tab {
            Tab::Results | Tab::Chart => Slot::Rows,
            Tab::Structure | Tab::Relations => Slot::Details,
            Tab::Summary => Slot::Summary,
            Tab::Explain => Slot::Plan,
        };
        self.cancel(&[slot])
    }

    pub(super) fn cancel_everything(&mut self) -> bool {
        self.cancel(&[
            Slot::Rows,
            Slot::Count,
            Slot::Details,
            Slot::Summary,
            Slot::Plan,
            Slot::References,
            Slot::Estimates,
        ])
    }

    /// Cancels the queries running in `slots`; says whether there was one.
    fn cancel(&mut self, slots: &[Slot]) -> bool {
        let running: Vec<Slot> = slots
            .iter()
            .copied()
            .filter(|slot| self.runner.is_running(*slot))
            .collect();
        for slot in &running {
            self.runner.cancel(*slot);
            self.forget(*slot);
        }
        if !running.is_empty() {
            self.inform("cancelled");
        }
        !running.is_empty()
    }

    /// Stops showing that a cancelled query is awaited.
    fn forget(&mut self, slot: Slot) {
        match slot {
            Slot::Rows => {
                // The rows on screen are not those of this statement: no page
                // of it may follow them.
                if self.results.loading_offset.take() == Some(0) {
                    self.results.cancelled = true;
                    self.results.exhausted = true;
                }
                self.finish_in_history(Outcome::Cancelled);
            }
            Slot::Count => self.results.count = Loadable::Idle,
            Slot::Details => self.details = Loadable::Failed("cancelled".into()),
            Slot::Summary => self.summary = Loadable::Idle,
            Slot::Plan => self.plan = Loadable::Idle,
            Slot::References | Slot::Estimates => {}
        }
    }

    /// Cancels the rows being read, before another statement takes the place
    /// of theirs.
    pub(super) fn abandon_rows(&mut self) {
        if self.runner.is_running(Slot::Rows) {
            self.runner.cancel(Slot::Rows);
            self.finish_in_history(Outcome::Cancelled);
        }
    }

    /// Says in the history how the query on screen ended.
    pub(super) fn finish_in_history(&mut self, outcome: Outcome) {
        if let Some(browse) = self.results.browse.as_ref()
            && browse.is_whole()
            && let Source::Query(text) = &browse.source
        {
            self.history.finish(text, outcome);
        }
    }
}
