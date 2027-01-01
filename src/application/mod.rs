//! The explorer's state and what each key does to it. Rendering lives in
//! [`crate::ui`]; this module never draws.
//!
//! The screen has four numbered panels: the schema (the relations) and the
//! history of statements on the left, the SQL above the results on the
//! right. The rows on screen are always those of the statement in the SQL
//! panel: opening a relation writes its `SELECT`, and sorting or filtering
//! writes it again ([`crate::core::sql::browse`]). The results panel has a tab for
//! the rows and one for each other view of the relation or the statement.
//! Moving through the relations loads the one under the cursor once it rests
//! there, so holding a key down does not start a query per step.

mod command;
mod completion;
mod copying;
mod editor;
mod filters;
mod follow;
mod history;
mod keys;
mod motion;
mod opening;
mod panels;
mod popup;
mod results;

use std::time::{Duration, Instant};

use crate::chart::Chart;
use crate::core::catalog::{Catalog, Relation, RelationDetails, Startup};
use crate::core::cli::DatabaseCli;
use crate::core::engine::Engine;
use crate::core::plan::Plan;
use crate::core::runner::{Runner, Slot};
use crate::core::sql::browse::Browse;
use crate::grid::Grid;

pub use command::{COMMANDS, Command, CommandLine};
pub use editor::{EditorMode, SqlEditor};
pub use filters::{ConditionForm, FilterBuilder, FormField};
pub use follow::{ReferenceEntry, ReferenceList, RelationsCursor, Side};
pub use history::{History, HistoryEntry, Outcome};
pub use keys::Pending;
pub use panels::{DrawnSizes, Focus, Panels, Tab};
pub use popup::{ChartForm, Field, FieldLines, Popup};
pub use results::ResultsView;

use opening::Place;

/// How long the sidebar selection rests before its relation loads.
const SELECTION_REST: Duration = Duration::from_millis(120);

/// Something read in the background.
#[derive(Debug, Clone, PartialEq, Default)]
pub enum Loadable<T> {
    #[default]
    Idle,
    Loading,
    Ready(T),
    Failed(String),
}

impl<T> Loadable<T> {
    pub fn ready(&self) -> Option<&T> {
        match self {
            Loadable::Ready(value) => Some(value),
            _ => None,
        }
    }

    pub fn ready_mut(&mut self) -> Option<&mut T> {
        match self {
            Loadable::Ready(value) => Some(value),
            _ => None,
        }
    }

    pub fn is_loading(&self) -> bool {
        matches!(self, Loadable::Loading)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Settings {
    /// Rows kept of the result of a query the user wrote.
    pub row_limit: usize,
    /// Rows of a relation read at a time.
    pub page_size: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StatusKind {
    Information,
    /// It was done, and something of it wants a look.
    Warning,
    Error,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Status {
    pub text: String,
    pub kind: StatusKind,
}

/// What the keys do now, as the status line names it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Normal,
    Insert,
    /// Typing after `:`.
    Command,
    /// Typing what to find in the rows.
    Search,
    /// Typing what the relations' names must have.
    Filter,
    /// A popup has the keys.
    Popup,
}

/// The search in the rows on screen.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Search {
    pub text: String,
    pub typing: bool,
}

pub struct Application {
    pub version: String,
    pub database_name: String,
    pub file_size: Option<u64>,
    pub catalog: Catalog,
    /// The schema panel's filter, and whether keys are typing into it.
    pub filter: String,
    pub filtering: bool,
    /// The relations the filter lets through, as indexes into the catalog.
    pub visible: Vec<usize>,
    /// The selected entry, as an index into `visible`.
    pub sidebar_selected: usize,
    /// The relation the structure, summary and relations tabs are about, as
    /// an index into the catalog. The rows can be those of a query instead.
    pub current: Option<usize>,
    selection_moved: Option<Instant>,
    pub focus: Focus,
    pub tab: Tab,
    pub panels: Panels,
    pub editor: SqlEditor,
    pub results: ResultsView,
    pub search: Search,
    pub details: Loadable<RelationDetails>,
    pub summary: Loadable<Grid>,
    /// The selected column in the Structure tab.
    pub structure_selected: usize,
    pub plan: Loadable<Plan>,
    pub plan_selected: usize,
    /// The chart the user chose; without one, the rows suggest it.
    pub chart: Option<Chart>,
    pub relations_cursor: RelationsCursor,
    pub history: History,
    /// The text after `:`, while it is typed.
    pub command_line: Option<CommandLine>,
    command_history: Vec<String>,
    /// The start of a key sequence: a count, `g`, `z`, …
    pub pending: Pending,
    /// The places `Ctrl+o` goes back to, the last one first left.
    back: Vec<Place>,
    forward: Vec<Place>,
    clipboard: Option<String>,
    pub status: Option<Status>,
    pub popup: Option<Popup>,
    pub should_quit: bool,
    /// Counts ticks, for the spinner.
    pub tick_count: usize,
    runner: Runner,
    settings: Settings,
}

impl Application {
    pub fn new(cli: DatabaseCli, startup: Startup, settings: Settings) -> Application {
        let file_size = std::fs::metadata(cli.database())
            .ok()
            .map(|metadata| metadata.len());
        let mut application = Application {
            version: startup.version,
            database_name: startup.database_name,
            file_size,
            visible: (0..startup.catalog.relations.len()).collect(),
            catalog: startup.catalog,
            filter: String::new(),
            filtering: false,
            sidebar_selected: 0,
            current: None,
            selection_moved: None,
            focus: Focus::Schema,
            tab: Tab::Results,
            panels: Panels::default(),
            editor: SqlEditor::default(),
            results: ResultsView::default(),
            search: Search::default(),
            details: Loadable::Idle,
            summary: Loadable::Idle,
            structure_selected: 0,
            plan: Loadable::Idle,
            plan_selected: 0,
            chart: None,
            relations_cursor: RelationsCursor::default(),
            history: History::default(),
            command_line: None,
            command_history: Vec::new(),
            pending: Pending::default(),
            back: Vec::new(),
            forward: Vec::new(),
            clipboard: None,
            status: None,
            popup: None,
            should_quit: false,
            tick_count: 0,
            runner: Runner::new(cli),
            settings,
        };
        let engine = application.engine();
        if let Some(statement) = engine.estimates_statement(&application.catalog) {
            application
                .runner
                .submit(Slot::Estimates, statement, usize::MAX);
        }
        application.open_selected(false);
        application
    }

    pub fn settings(&self) -> Settings {
        self.settings
    }

    pub fn cli(&self) -> &DatabaseCli {
        self.runner.cli()
    }

    /// The engine of the opened file.
    pub fn engine(&self) -> &'static dyn Engine {
        self.cli().engine()
    }

    /// The relation the structure, summary and relations tabs are about.
    pub fn current_relation(&self) -> Option<&Relation> {
        self.current
            .and_then(|index| self.catalog.relations.get(index))
    }

    /// The relation under the schema panel's cursor.
    pub fn selected_relation_index(&self) -> Option<usize> {
        self.visible.get(self.sidebar_selected).copied()
    }

    pub fn mode(&self) -> Mode {
        if self.popup.is_some() {
            Mode::Popup
        } else if self.command_line.is_some() {
            Mode::Command
        } else if self.search.typing {
            Mode::Search
        } else if self.filtering {
            Mode::Filter
        } else if self.focus == Focus::Editor && self.editor.mode == EditorMode::Insert {
            Mode::Insert
        } else {
            Mode::Normal
        }
    }

    pub fn is_running(&self, slot: Slot) -> bool {
        self.runner.is_running(slot)
    }

    pub fn running_for(&self, slot: Slot) -> Option<Duration> {
        self.runner.running_for(slot)
    }

    pub fn any_running(&self) -> bool {
        self.runner.any_running()
    }

    /// Whether what shows is about to change without a key: a query runs, or
    /// the selection has yet to rest.
    pub fn is_unsettled(&self) -> bool {
        self.any_running() || self.selection_moved.is_some()
    }

    /// Advances time: applies finished queries and loads a rested selection.
    pub fn tick(&mut self) {
        self.tick_count = self.tick_count.wrapping_add(1);
        for completion in self.runner.poll() {
            self.apply(completion);
        }
        if let Some(moved) = self.selection_moved
            && moved.elapsed() >= SELECTION_REST
        {
            self.open_selected(false);
        }
    }

    /// Stops every query, before quitting.
    pub fn shutdown(&mut self) {
        self.runner.cancel_all();
    }

    /// What was copied since the last call, for the terminal's clipboard.
    pub fn take_clipboard(&mut self) -> Option<String> {
        self.clipboard.take()
    }

    /// The statement the rows on screen come from.
    pub fn browse(&self) -> Option<&Browse> {
        self.results.browse.as_ref()
    }

    /// The chart of the rows on screen: the one chosen, or the one they
    /// suggest.
    pub fn shown_chart(&self) -> Option<Chart> {
        let grid = self.results.grid.as_ref()?;
        self.chart.or_else(|| Chart::suggested(grid))
    }

    fn set_status(&mut self, kind: StatusKind, text: impl Into<String>) {
        self.status = Some(Status {
            text: text.into(),
            kind,
        });
    }

    /// Says how something went, unless a warning is still to be read: the next
    /// key takes it away.
    fn inform(&mut self, text: impl Into<String>) {
        if self.has_warning() {
            return;
        }
        self.set_status(StatusKind::Information, text);
    }

    pub fn has_warning(&self) -> bool {
        let status = self.status.as_ref();
        status.is_some_and(|status| status.kind == StatusKind::Warning)
    }

    fn warn(&mut self, text: impl Into<String>) {
        self.set_status(StatusKind::Warning, text);
    }

    fn refuse(&mut self, text: impl Into<String>) {
        self.set_status(StatusKind::Error, text);
    }
}
