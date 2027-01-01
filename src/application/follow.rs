//! Foreign keys: from a value to the row it references, from a row to those
//! that reference it, and the tables around one another.

use ratatui::crossterm::event::{KeyCode, KeyEvent};

use super::motion::Motion;
use super::{Application, Focus, Loadable, Popup, Tab};
use crate::core::catalog::{ForeignKey, RelationName};
use crate::core::engine::Engine;
use crate::core::query_output::Cell;
use crate::core::runner::Slot;
use crate::core::sql::browse::{Browse, Condition, Operator};

/// The rows that reference one row by one foreign key.
#[derive(Debug, Clone, PartialEq)]
pub struct ReferenceEntry {
    pub foreign_key: ForeignKey,
    /// Those rows.
    pub browse: Browse,
    pub rows: Loadable<u64>,
}

/// What `gr` lists.
#[derive(Debug, Clone, PartialEq)]
pub struct ReferenceList {
    pub title: String,
    pub entries: Vec<ReferenceEntry>,
    pub selected: usize,
}

/// A column of the diagram of the Relations tab.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Side {
    /// The tables the current one references.
    References,
    #[default]
    Center,
    /// The tables that reference the current one.
    ReferencedBy,
}

/// The selected table of the Relations tab.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct RelationsCursor {
    pub side: Side,
    pub index: usize,
}

/// The rows of `relation` whose `columns` have these values, or why they cannot
/// be asked for. A NULL is equal to nothing: a key that holds one has no rows.
fn rows_with(
    relation: &RelationName,
    columns: &[String],
    values: &[Cell],
    engine: &dyn Engine,
) -> Result<Browse, &'static str> {
    let mut browse = Browse::relation(relation.clone());
    browse.conditions = columns
        .iter()
        .zip(values)
        .map(|(column, value)| match value {
            Cell::Null => Ok(Condition::Comparison {
                column: column.clone(),
                operator: Operator::Equal,
                value: Cell::Null,
            }),
            value => Condition::equal_to(column, value, engine),
        })
        .collect::<Result<_, _>>()?;
    Ok(browse)
}

impl Application {
    /// The selected row's values in `columns`; `None` when one of them is not
    /// among the columns.
    fn selected_values(&self, columns: &[String]) -> Option<Vec<Cell>> {
        let grid = self.results.shown_grid()?;
        let cells = grid.selected_cells()?;
        columns
            .iter()
            .map(|name| {
                let index = grid
                    .columns
                    .iter()
                    .position(|column| column.name == *name)?;
                cells.get(index).cloned()
            })
            .collect()
    }

    /// The relation whose rows are on screen, in the Results tab.
    fn rows_relation(&self) -> Option<RelationName> {
        self.browse()
            .and_then(Browse::relation_name)
            .filter(|_| self.tab == Tab::Results)
            .cloned()
    }

    /// `gd`: goes to the row the selected value references, or, in the
    /// Relations tab, to the rows of the selected table.
    pub(super) fn follow(&mut self) {
        if self.tab == Tab::Relations {
            self.open_related();
            self.set_tab(Tab::Results);
            return;
        }
        if self.tab == Tab::Structure {
            self.open_referenced_by_column();
            return;
        }
        let key = self.rows_relation().and_then(|relation| {
            let grid = self.results.shown_grid()?;
            let column = &grid.columns.get(grid.selected_column)?.name;
            self.catalog
                .references(&relation)
                .into_iter()
                .find(|key| key.columns.contains(column))
                .cloned()
        });
        let Some(key) = key else {
            self.refuse("no foreign key on this column");
            return;
        };
        let Some(values) = self.selected_values(&key.columns) else {
            return;
        };
        if values.contains(&Cell::Null) {
            self.refuse("this value is NULL: it references no row");
            return;
        }
        match rows_with(
            &key.referenced,
            &key.referenced_columns,
            &values,
            self.engine(),
        ) {
            Ok(browse) => self.open_rows(browse),
            Err(reason) => self.refuse(reason),
        }
    }

    /// `gr`: lists the foreign keys that point to the selected row, and counts
    /// the rows behind each.
    pub(super) fn list_references(&mut self) {
        let Some(relation) = self.rows_relation() else {
            self.refuse("only a table's own rows have rows that reference them");
            return;
        };
        let keys: Vec<ForeignKey> = self
            .catalog
            .referenced_by(&relation)
            .into_iter()
            .cloned()
            .collect();
        if keys.is_empty() {
            self.refuse(format!("no foreign key references {}", relation.display()));
            return;
        }
        let entries: Vec<ReferenceEntry> = keys
            .into_iter()
            .filter_map(|foreign_key| {
                let values = self.selected_values(&foreign_key.referenced_columns)?;
                let rows = rows_with(
                    &foreign_key.relation,
                    &foreign_key.columns,
                    &values,
                    self.engine(),
                );
                Some(ReferenceEntry {
                    browse: rows.ok()?,
                    foreign_key,
                    rows: Loadable::Loading,
                })
            })
            .collect();
        if entries.is_empty() {
            self.refuse("no row to look for, or its key cannot be compared");
            return;
        }
        let browses: Vec<Browse> = entries.iter().map(|entry| entry.browse.clone()).collect();
        let statement = self.engine().count_statement(&browses);
        self.runner.submit(Slot::References, statement, usize::MAX);
        self.popup = Some(Popup::References(ReferenceList {
            title: format!("Rows that reference this one · {}", relation.display()),
            entries,
            selected: 0,
        }));
    }

    pub(super) fn handle_references_key(&mut self, key: KeyEvent, motion: Option<Motion>) {
        let Some(Popup::References(list)) = self.popup.as_mut() else {
            return;
        };
        if let Some(motion) = motion {
            list.selected = motion.in_list(list.selected, list.entries.len());
        } else if key.code == KeyCode::Enter {
            let browse = list
                .entries
                .get(list.selected)
                .map(|entry| entry.browse.clone());
            self.close_popup();
            if let Some(browse) = browse {
                self.open_rows(browse);
            }
        }
    }

    fn open_rows(&mut self, browse: Browse) {
        self.show(browse, true);
        self.set_tab(Tab::Results);
        self.focus = Focus::Results;
    }

    /// In the Structure tab, opens the table the selected column references.
    pub(super) fn open_referenced_by_column(&mut self) {
        let referenced = self.current_relation().and_then(|relation| {
            let details = self.details.ready()?;
            let column = &details.columns.get(self.structure_selected)?.name;
            self.catalog
                .references(&relation.name)
                .into_iter()
                .find(|key| key.columns.contains(column))
                .map(|key| key.referenced.clone())
        });
        match referenced {
            Some(name) => self.show(Browse::relation(name), true),
            None => self.refuse("no foreign key on this column"),
        }
    }

    // ── The Relations tab ───────────────────────────────────────────────

    /// The foreign keys on a side of the current relation.
    pub fn related(&self, side: Side) -> Vec<&ForeignKey> {
        let Some(relation) = self.current_relation() else {
            return Vec::new();
        };
        match side {
            Side::References => self.catalog.references(&relation.name),
            Side::Center => Vec::new(),
            Side::ReferencedBy => self.catalog.referenced_by(&relation.name),
        }
    }

    pub(super) fn move_in_relations(&mut self, motion: Motion) {
        let RelationsCursor { side, index } = self.relations_cursor;
        if let Motion::Columns(delta) = motion {
            let next = match (side, delta > 0) {
                (Side::Center, false) => Side::References,
                (Side::Center, true) => Side::ReferencedBy,
                (Side::References, true) | (Side::ReferencedBy, false) => Side::Center,
                _ => side,
            };
            if next == Side::Center || !self.related(next).is_empty() {
                self.relations_cursor = RelationsCursor {
                    side: next,
                    index: 0,
                };
            }
        } else {
            self.relations_cursor.index = motion.in_list(index, self.related(side).len());
        }
    }

    pub(super) fn handle_relations_key(&mut self, key: KeyEvent) {
        if key.code == KeyCode::Enter {
            self.open_related();
        }
    }

    /// Opens the selected table of the diagram, which puts it in the centre.
    fn open_related(&mut self) {
        let RelationsCursor { side, index } = self.relations_cursor;
        let name = self.related(side).get(index).map(|key| match side {
            Side::References => key.referenced.clone(),
            _ => key.relation.clone(),
        });
        if let Some(name) = name {
            self.show(Browse::relation(name), true);
        }
    }
}
