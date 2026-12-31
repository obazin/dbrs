//! The statements of this session: those run from the SQL panel, and the
//! texts that opening something else replaced before they ran, so that
//! nothing typed is lost. Nothing is kept past the session.

use std::time::Duration;

/// The most statements kept.
const LONGEST_HISTORY: usize = 200;

/// How a statement ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    /// Never run.
    Draft,
    Running,
    Rows {
        count: usize,
        elapsed: Duration,
    },
    Failed,
    Cancelled,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HistoryEntry {
    pub sql: String,
    pub outcome: Outcome,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct History {
    /// Each statement once, the newest first.
    pub entries: Vec<HistoryEntry>,
    pub selected: usize,
}

impl History {
    /// Puts `sql` first, in place of what was known of it.
    pub(super) fn record(&mut self, sql: &str, outcome: Outcome) {
        self.entries.retain(|entry| entry.sql != sql);
        self.entries.insert(
            0,
            HistoryEntry {
                sql: sql.to_string(),
                outcome,
            },
        );
        self.entries.truncate(LONGEST_HISTORY);
        self.selected = 0;
    }

    /// Keeps a text that never ran, unless the history has it already.
    pub(super) fn keep_draft(&mut self, sql: &str) {
        if !self.entries.iter().any(|entry| entry.sql == sql) {
            self.record(sql, Outcome::Draft);
        }
    }

    /// Says how the run of `sql` ended.
    pub(super) fn finish(&mut self, sql: &str, outcome: Outcome) {
        if let Some(entry) = self.entries.iter_mut().find(|entry| entry.sql == sql) {
            entry.outcome = outcome;
        }
    }

    pub fn selected_sql(&self) -> Option<&str> {
        self.entries
            .get(self.selected)
            .map(|entry| entry.sql.as_str())
    }

    pub(super) fn remove_selected(&mut self) {
        if self.selected < self.entries.len() {
            self.entries.remove(self.selected);
        }
        self.selected = self.selected.min(self.entries.len().saturating_sub(1));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_statement_is_kept_once_the_newest_first() {
        let mut history = History::default();
        history.record("SELECT 1", Outcome::Running);
        history.record("SELECT 2", Outcome::Failed);
        history.record("SELECT 1", Outcome::Running);
        history.finish("SELECT 1", Outcome::Cancelled);
        history.keep_draft("SELECT 2");
        assert_eq!(history.entries.len(), 2);
        assert_eq!(history.selected_sql(), Some("SELECT 1"));
        assert_eq!(history.entries[0].outcome, Outcome::Cancelled);
        assert_eq!(history.entries[1].outcome, Outcome::Failed);
        history.remove_selected();
        history.remove_selected();
        history.remove_selected();
        assert_eq!(history.selected_sql(), None);
    }

    #[test]
    fn the_oldest_statements_go_first() {
        let mut history = History::default();
        for number in 0..LONGEST_HISTORY + 5 {
            history.record(&number.to_string(), Outcome::Draft);
        }
        assert_eq!(history.entries.len(), LONGEST_HISTORY);
        assert_eq!(history.entries.last().unwrap().sql, "5");
    }
}
