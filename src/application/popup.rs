//! What opens over the panels, and its keys: the help, a row or a value in
//! full, the filter builder, the referencing rows, and the chart's form.

use ratatui::crossterm::event::{KeyCode, KeyEvent};

use super::filters::Answer;
use super::motion::Motion;
use super::{Application, FilterBuilder, ReferenceList};
use crate::chart::{Chart, ChartKind};
use crate::core::query_output::Cell;
use crate::core::runner::Slot;
use crate::format;
use crate::grid::GridColumn;

/// One line of the row popup.
#[derive(Debug, Clone, PartialEq)]
pub struct Field {
    pub name: String,
    pub data_type: Option<String>,
    pub value: String,
    pub null: bool,
}

impl Field {
    pub(super) fn of(column: &GridColumn, cell: &Cell) -> Field {
        Field {
            name: column.name.clone(),
            data_type: column.data_type.clone(),
            value: format::cell_indented(cell),
            null: *cell == Cell::Null,
        }
    }
}

/// The form of the Chart tab: the type, the labels, then the values.
#[derive(Debug, Clone, PartialEq)]
pub struct ChartForm {
    pub chart: Chart,
    /// The selected field, from 0.
    pub field: usize,
    /// The names of the rows' columns.
    pub columns: Vec<String>,
    /// The columns that hold numbers, as indexes.
    value_columns: Vec<usize>,
}

impl ChartForm {
    const FIELDS: usize = 3;

    /// Takes the next choice of the selected field, or the one before.
    fn change(&mut self, forward: bool) {
        fn next<T: PartialEq + Copy>(all: &[T], one: T, forward: bool) -> T {
            let position = all.iter().position(|other| *other == one).unwrap_or(0);
            let next = if forward {
                all.iter().cycle().nth(position + 1)
            } else {
                all.iter().rev().cycle().nth(all.len() - position)
            };
            next.copied().unwrap_or(one)
        }
        match self.field {
            0 => self.chart.kind = next(&ChartKind::ALL, self.chart.kind, forward),
            1 => {
                let labels: Vec<usize> = (0..self.columns.len()).collect();
                self.chart.label_column = next(&labels, self.chart.label_column, forward);
            }
            _ => {
                self.chart.value_column =
                    next(&self.value_columns, self.chart.value_column, forward);
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Popup {
    Help {
        scroll: u16,
    },
    /// One row, every column in full, or one value.
    Row {
        title: String,
        fields: Vec<Field>,
        scroll: u16,
    },
    Filters(FilterBuilder),
    References(ReferenceList),
    Chart(ChartForm),
}

impl Application {
    pub(super) fn close_popup(&mut self) {
        self.runner.cancel(Slot::References);
        self.popup = None;
    }

    pub(super) fn handle_popup_key(&mut self, key: KeyEvent) {
        let motion = self.popup_motion(key);
        match self.popup.as_mut() {
            Some(Popup::Filters(builder)) => match builder.handle_key(key, motion) {
                Answer::Stay => {}
                Answer::Close => self.close_popup(),
                Answer::Apply(conditions) => {
                    self.close_popup();
                    self.rewrite(|browse| browse.conditions = conditions);
                }
            },
            Some(Popup::Chart(form)) => match key.code {
                KeyCode::Enter => {
                    self.chart = Some(form.chart);
                    self.close_popup();
                }
                KeyCode::Esc | KeyCode::Char('q') => self.close_popup(),
                KeyCode::Tab | KeyCode::Down | KeyCode::Char('j') => {
                    form.field = (form.field + 1) % ChartForm::FIELDS;
                }
                KeyCode::BackTab | KeyCode::Up | KeyCode::Char('k') => {
                    form.field = (form.field + ChartForm::FIELDS - 1) % ChartForm::FIELDS;
                }
                KeyCode::Right | KeyCode::Char('l') => form.change(true),
                KeyCode::Left | KeyCode::Char('h') => form.change(false),
                _ => {}
            },
            _ if closes(key) => self.close_popup(),
            Some(Popup::References(_)) => self.handle_references_key(key, motion),
            Some(Popup::Row { fields, scroll, .. }) => {
                if let Some(motion) = motion {
                    *scroll = motion.in_scroll(*scroll);
                } else if key.code == KeyCode::Char('y') {
                    let text = match fields.as_slice() {
                        [field] => field.value.clone(),
                        fields => fields
                            .iter()
                            .map(|field| format!("{}: {}\n", field.name, field.value))
                            .collect(),
                    };
                    self.copy(text, "what the popup shows");
                } else if key.code == KeyCode::Enter {
                    self.close_popup();
                }
            }
            Some(Popup::Help { scroll }) => {
                if let Some(motion) = motion {
                    *scroll = motion.in_scroll(*scroll);
                }
            }
            None => {}
        }
    }

    /// The motion of `key` in a popup, where `g` alone goes to the start.
    fn popup_motion(&self, key: KeyEvent) -> Option<Motion> {
        if key.code == KeyCode::Char('g') {
            return Some(Motion::ToRow(0));
        }
        Motion::of(key, None, usize::from(self.panels.drawn.page_height))
    }

    pub(super) fn handle_chart_key(&mut self, key: KeyEvent) {
        if !matches!(key.code, KeyCode::Char('c') | KeyCode::Enter) {
            return;
        }
        let grid = self.results.grid.as_ref();
        let value_columns = grid.map(Chart::value_columns).unwrap_or_default();
        let (Some(chart), Some(grid), false) = (self.shown_chart(), grid, value_columns.is_empty())
        else {
            self.refuse("no column of these rows holds numbers to draw");
            return;
        };
        self.popup = Some(Popup::Chart(ChartForm {
            chart,
            field: 0,
            columns: grid
                .columns
                .iter()
                .map(|column| column.name.clone())
                .collect(),
            value_columns,
        }));
    }
}

/// The keys that close a popup which takes no text.
fn closes(key: KeyEvent) -> bool {
    matches!(
        key.code,
        KeyCode::Esc | KeyCode::Char('q') | KeyCode::Char('?') | KeyCode::Char('K')
    )
}
