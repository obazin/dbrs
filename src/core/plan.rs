//! A query's plan: its steps from the result down to the scans, each with the
//! rows the engine expected, when it says, and, when the query was measured,
//! the rows and the time it really took.

use std::time::Duration;

/// The factor past which an estimate counts as wrong.
const WRONG_FACTOR: u64 = 10;

/// One operator of a plan.
#[derive(Debug, Clone, PartialEq)]
pub struct Step {
    /// How far below the plan's first step it is.
    pub depth: usize,
    pub name: String,
    /// What it works on: its table, filters, conditions, …
    pub details: Vec<(String, String)>,
    pub estimated_rows: Option<u64>,
    /// The rows it gave, once measured.
    pub rows: Option<u64>,
    /// The time spent in it alone, once measured.
    pub seconds: Option<f64>,
    /// Its time and that of the steps below it.
    pub total_seconds: f64,
}

impl Step {
    /// Whether the engine expected ten times more rows than came, or ten times
    /// fewer.
    pub fn is_misestimated(&self) -> bool {
        let (Some(estimated), Some(rows)) = (self.estimated_rows, self.rows) else {
            return false;
        };
        let (low, high) = (estimated.min(rows).max(1), estimated.max(rows).max(1));
        high / low >= WRONG_FACTOR
    }

    /// The first details, on one line.
    pub fn summary(&self) -> String {
        self.details
            .iter()
            .map(|(_, text)| text.replace('\n', ", "))
            .collect::<Vec<_>>()
            .join(" · ")
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Plan {
    /// The query ran to measure its steps.
    pub analyzed: bool,
    /// The steps, each before those it reads from.
    pub steps: Vec<Step>,
}

impl Plan {
    /// The time of every step together.
    pub fn total(&self) -> Duration {
        let seconds: f64 = self.steps.iter().filter_map(|step| step.seconds).sum();
        Duration::try_from_secs_f64(seconds).unwrap_or_default()
    }

    /// The step that took the most time of its own.
    pub fn slowest(&self) -> Option<usize> {
        self.steps
            .iter()
            .enumerate()
            .filter_map(|(index, step)| step.seconds.map(|seconds| (index, seconds)))
            .max_by(|(_, first), (_, second)| first.total_cmp(second))
            .map(|(index, _)| index)
    }
}
