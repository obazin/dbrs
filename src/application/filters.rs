//! The filter builder: the conditions of the rows' statement as a list, and a
//! form to add one or change it.

use ratatui::crossterm::event::{KeyCode, KeyEvent};

use super::Application;
use super::motion::Motion;
use crate::core::query_output::Cell;
use crate::core::sql::browse::{Condition, Operator};
use crate::core::sql::is_plain_number;
use crate::grid::GridColumn;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FormField {
    #[default]
    Column,
    Operator,
    Value,
}

impl FormField {
    fn next(self, takes_value: bool) -> FormField {
        match self {
            FormField::Column => FormField::Operator,
            FormField::Operator if takes_value => FormField::Value,
            _ => FormField::Column,
        }
    }

    fn previous(self, takes_value: bool) -> FormField {
        match self {
            FormField::Column if takes_value => FormField::Value,
            FormField::Operator => FormField::Column,
            _ => FormField::Operator,
        }
    }
}

/// A condition being written.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ConditionForm {
    /// An index into the builder's columns.
    pub column: usize,
    /// An index into the builder's operators.
    pub operator: usize,
    pub value: String,
    pub field: FormField,
    /// The condition it takes the place of; without one it is a new one.
    replaces: Option<usize>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct FilterBuilder {
    pub conditions: Vec<Condition>,
    pub selected: usize,
    pub form: Option<ConditionForm>,
    /// The columns' names, and whether they hold numbers.
    pub columns: Vec<(String, bool)>,
    /// The comparisons to choose from.
    pub operators: &'static [Operator],
}

/// What a key asks of the builder.
#[derive(Debug, PartialEq)]
pub(super) enum Answer {
    Stay,
    Close,
    /// Filter the rows by these conditions.
    Apply(Vec<Condition>),
}

fn step(index: usize, length: usize, forward: bool) -> usize {
    let step = if forward { 1 } else { length.max(1) - 1 };
    (index + step) % length.max(1)
}

impl FilterBuilder {
    pub(super) fn new(
        conditions: Vec<Condition>,
        columns: &[GridColumn],
        operators: &'static [Operator],
    ) -> FilterBuilder {
        FilterBuilder {
            conditions,
            operators,
            columns: columns
                .iter()
                .map(|column| (column.name.clone(), column.numeric))
                .collect(),
            ..FilterBuilder::default()
        }
    }

    /// The operator the form has chosen.
    pub fn operator_of(&self, form: &ConditionForm) -> Operator {
        let operator = self.operators.get(form.operator).copied();
        operator.unwrap_or(Operator::Equal)
    }

    pub(super) fn handle_key(&mut self, key: KeyEvent, motion: Option<Motion>) -> Answer {
        if self.form.is_some() {
            self.handle_form_key(key);
            return Answer::Stay;
        }
        if let Some(motion) = motion {
            self.selected = motion.in_list(self.selected, self.conditions.len());
            return Answer::Stay;
        }
        match key.code {
            KeyCode::Esc | KeyCode::Char('q') => return Answer::Close,
            KeyCode::Enter => return Answer::Apply(std::mem::take(&mut self.conditions)),
            KeyCode::Char('a') if !self.columns.is_empty() => {
                self.form = Some(ConditionForm::default());
            }
            KeyCode::Char('e') => self.edit_selected(),
            KeyCode::Char('x') if self.selected < self.conditions.len() => {
                self.conditions.remove(self.selected);
                self.selected = self.selected.min(self.conditions.len().saturating_sub(1));
            }
            _ => {}
        }
        Answer::Stay
    }

    /// Opens the form on the selected condition. One written in SQL has no
    /// column or operator to show, and stays as it is.
    fn edit_selected(&mut self) {
        let Some(Condition::Comparison {
            column,
            operator,
            value,
        }) = self.conditions.get(self.selected)
        else {
            return;
        };
        let position = self.columns.iter().position(|(name, _)| name == column);
        self.form = position.map(|position| ConditionForm {
            column: position,
            operator: self
                .operators
                .iter()
                .position(|other| other == operator)
                .unwrap_or(0),
            value: match value {
                Cell::Boolean(boolean) => boolean.to_string(),
                value => value.as_text().unwrap_or_default().to_string(),
            },
            field: FormField::Operator,
            replaces: Some(self.selected),
        });
    }

    fn handle_form_key(&mut self, key: KeyEvent) {
        let Some(form) = self.form.as_ref() else {
            return;
        };
        let takes_value = self.operator_of(form).takes_value();
        let Some(form) = self.form.as_mut() else {
            return;
        };
        let forward = matches!(key.code, KeyCode::Right | KeyCode::Char('l'));
        let backward = matches!(key.code, KeyCode::Left | KeyCode::Char('h'));
        match key.code {
            KeyCode::Esc => self.form = None,
            KeyCode::Enter => self.accept_form(),
            KeyCode::Tab | KeyCode::Down => form.field = form.field.next(takes_value),
            KeyCode::BackTab | KeyCode::Up => form.field = form.field.previous(takes_value),
            _ => match form.field {
                FormField::Value => {
                    if let Some(value) = Application::typed(&form.value, key) {
                        form.value = value;
                    }
                }
                FormField::Column if forward || backward => {
                    form.column = step(form.column, self.columns.len(), forward);
                }
                FormField::Operator if forward || backward => {
                    form.operator = step(form.operator, self.operators.len(), forward);
                }
                _ => {}
            },
        }
    }

    fn accept_form(&mut self) {
        let Some(form) = self.form.take() else {
            return;
        };
        let Some((column, numeric)) = self.columns.get(form.column) else {
            return;
        };
        let operator = self.operator_of(&form);
        let before = form
            .replaces
            .and_then(|position| self.conditions.get(position));
        let kept = before.and_then(|condition| match condition {
            // Read back from its text, a value `f` took could be another one.
            Condition::Comparison {
                column: same,
                value,
                ..
            } if same == column && value.as_text() == Some(&form.value) => Some(value.clone()),
            _ => None,
        });
        let value = if !operator.takes_value() {
            Cell::Null
        } else if let Some(value) = kept {
            value
        } else if *numeric && is_plain_number(&form.value) {
            Cell::Number(form.value)
        } else {
            Cell::Text(form.value)
        };
        let condition = Condition::Comparison {
            column: column.clone(),
            operator,
            value,
        };
        match form.replaces {
            Some(position) if position < self.conditions.len() => {
                self.conditions[position] = condition;
            }
            _ => {
                self.conditions.push(condition);
                self.selected = self.conditions.len() - 1;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use ratatui::crossterm::event::KeyModifiers;

    use super::*;
    use crate::core::engine::Engine;
    use crate::duckdb::Duckdb;

    fn press(builder: &mut FilterBuilder, code: KeyCode) -> Answer {
        let key = KeyEvent::new(code, KeyModifiers::NONE);
        builder.handle_key(key, Motion::of(key, None, 10))
    }

    fn builder() -> FilterBuilder {
        FilterBuilder {
            columns: vec![("name".into(), false), ("stock".into(), true)],
            operators: Duckdb.operators(),
            ..FilterBuilder::default()
        }
    }

    #[test]
    fn a_condition_is_added_edited_and_applied() {
        let mut builder = builder();
        press(&mut builder, KeyCode::Char('a'));
        press(&mut builder, KeyCode::Left);
        press(&mut builder, KeyCode::Tab);
        press(&mut builder, KeyCode::Tab);
        for character in "12".chars() {
            press(&mut builder, KeyCode::Char(character));
        }
        press(&mut builder, KeyCode::Enter);
        assert_eq!(builder.conditions[0].display(), "stock = 12");

        press(&mut builder, KeyCode::Char('e'));
        press(&mut builder, KeyCode::Left);
        assert_eq!(press(&mut builder, KeyCode::Enter), Answer::Stay);
        assert_eq!(builder.conditions[0].display(), "stock IS NOT NULL");
        let Answer::Apply(conditions) = press(&mut builder, KeyCode::Enter) else {
            panic!("Enter on the list applies it");
        };
        assert_eq!(conditions.len(), 1);
    }

    #[test]
    fn text_in_a_column_of_numbers_stays_text() {
        let mut builder = builder();
        builder.form = Some(ConditionForm {
            column: 1,
            value: "1; DROP".into(),
            ..ConditionForm::default()
        });
        press(&mut builder, KeyCode::Enter);
        assert_eq!(builder.conditions[0].display(), "stock = '1; DROP'");
    }

    #[test]
    fn the_form_goes_round_the_fields_the_operator_has() {
        let mut builder = builder();
        press(&mut builder, KeyCode::Char('a'));
        let field = |builder: &FilterBuilder| builder.form.as_ref().unwrap().field;
        press(&mut builder, KeyCode::BackTab);
        assert_eq!(field(&builder), FormField::Value);
        press(&mut builder, KeyCode::BackTab);
        assert_eq!(field(&builder), FormField::Operator);
        press(&mut builder, KeyCode::Left);
        press(&mut builder, KeyCode::Tab);
        assert_eq!(field(&builder), FormField::Column, "IS NOT NULL: no value");
        press(&mut builder, KeyCode::BackTab);
        assert_eq!(field(&builder), FormField::Operator);
        press(&mut builder, KeyCode::Esc);
        assert!(builder.form.is_none());
        assert_eq!(press(&mut builder, KeyCode::Esc), Answer::Close);
    }
}
