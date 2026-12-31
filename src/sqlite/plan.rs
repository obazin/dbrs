//! SQLite's plans, from `EXPLAIN QUERY PLAN`. To measure one, the CLI runs the
//! query with its rows left out, counts what each step gave and times the
//! whole; most builds also share the time between the steps.
//!
//! SQLite expects no number of rows that it says.

use std::ffi::OsString;

use super::sql_argument;
use crate::core::plan::{Plan, Step};
use crate::core::query_output::{Cell, QueryOutput, ResultSet, parse_output};

/// The step over the others: the query as a whole.
const WHOLE: &str = "QUERY";

/// What the CLI runs to give the plan of `sql`: its steps as rows, then, when
/// `analyze` is set, the query with `.scanstats` and `.timer` on.
pub fn plan_commands(sql: &str, analyze: bool) -> Vec<OsString> {
    let steps = sql_argument(&format!("EXPLAIN QUERY PLAN {sql}"));
    let mut commands = vec![".explain off".into(), steps];
    if analyze {
        commands.extend([".mode off", ".scanstats on", ".timer on"].map(OsString::from));
        commands.push(sql_argument(sql));
    }
    commands
}

pub fn read_plan(output: &QueryOutput) -> Result<Plan, String> {
    let text = output
        .last()
        .and_then(|set| set.rows.first()?.first()?.as_text())
        .ok_or("SQLite gave no plan for this statement")?;
    // The rows of the steps end their list; what was measured follows.
    let end = text
        .split_inclusive('\n')
        .scan(0, |offset, line| {
            *offset += line.len();
            Some((*offset, line))
        })
        .find(|(_, line)| line.trim_end().ends_with("}]"))
        .map(|(offset, _)| offset)
        .unwrap_or(0);
    let (rows, measured) = text.split_at(end);
    let rows = parse_output(rows)?;
    let mut steps = vec![Step {
        depth: 0,
        name: WHOLE.to_string(),
        details: Vec::new(),
        estimated_rows: None,
        rows: None,
        seconds: None,
        total_seconds: 0.0,
    }];
    // A statement with nothing to look up, such as `SELECT 1`, may have none.
    if let Some(set) = rows.last() {
        add_steps(&mut steps, set);
    }
    let whole_seconds = measured.lines().find_map(run_time);
    if let Some(seconds) = whole_seconds {
        add_measures(&mut steps, measured, seconds);
    }
    Ok(Plan {
        analyzed: whole_seconds.is_some(),
        steps,
    })
}

/// Adds the rows of `EXPLAIN QUERY PLAN`, which come each before those under
/// it and name the one they are under.
fn add_steps(steps: &mut Vec<Step>, set: &ResultSet) {
    let mut depths = vec![(0, 0)];
    for row in &set.rows {
        let number = |name| set.cell(row, name).and_then(Cell::as_unsigned);
        let parent = number("parent").unwrap_or(0);
        let depth = depths
            .iter()
            .rev()
            .find(|(identifier, _)| *identifier == parent)
            .map_or(1, |(_, depth)| depth + 1);
        depths.push((number("id").unwrap_or(0), depth));
        let detail = set.cell(row, "detail").and_then(Cell::as_text);
        steps.push(step(detail.unwrap_or_default(), depth));
    }
}

/// The words a step can start with before what it works on.
const STEPS_ON_SOMETHING: [&str; 4] = ["SCAN", "SEARCH", "CO-ROUTINE", "MATERIALIZE"];

/// `SEARCH c USING INDEX i (a=?)`: the step, its table, and how it reads it.
fn step(detail: &str, depth: usize) -> Step {
    let (name, rest) = detail
        .split_once(' ')
        .filter(|(name, _)| STEPS_ON_SOMETHING.contains(name))
        .unwrap_or((detail, ""));
    let mut details = Vec::new();
    if !rest.is_empty() {
        let (source, method) = rest.split_once(" USING ").unwrap_or((rest, ""));
        details.push(("Source".to_string(), source.to_string()));
        if !method.is_empty() {
            details.push(("Using".to_string(), method.to_string()));
        }
    }
    Step {
        depth,
        name: name.to_string(),
        details,
        estimated_rows: None,
        rows: None,
        seconds: None,
        total_seconds: 0.0,
    }
}

/// The seconds of `Run Time: real 0.000051 user …`.
fn run_time(line: &str) -> Option<f64> {
    let rest = line.strip_prefix("Run Time: real ")?;
    rest.split_whitespace().next()?.parse().ok()
}

/// What `.scanstats` prints of a step.
#[derive(Debug, Default, PartialEq)]
struct Measure {
    /// The processor's cycles, in the builds that count them.
    cycles: Option<f64>,
    rows: Option<u64>,
}

/// Reads the numbers after a step's detail: `285 61% 1 1`, the cycles, their
/// share, the loops and the rows, or the last two alone.
fn measure(numbers: &str) -> Measure {
    let words: Vec<&str> = numbers.split_whitespace().collect();
    let timed = words.get(1).is_some_and(|share| share.ends_with('%'));
    let counted = &words[if timed { 2 } else { 0 }..];
    Measure {
        cycles: words
            .first()
            .filter(|_| timed)
            .and_then(|cycles| short_number(cycles)),
        rows: counted
            .get(1)
            .and_then(|rows| short_number(rows))
            .map(|rows| rows as u64),
    }
}

/// `1234`, or `1.04M` as the CLI shortens a long one.
fn short_number(text: &str) -> Option<f64> {
    const UNITS: [(char, f64); 4] = [('K', 1e3), ('M', 1e6), ('G', 1e9), ('T', 1e12)];
    let unit = UNITS.iter().find(|(unit, _)| text.ends_with(*unit));
    let (digits, factor) = match unit {
        Some((_, factor)) => (&text[..text.len() - 1], *factor),
        None => (text, 1.0),
    };
    digits.parse::<f64>().ok().map(|number| number * factor)
}

/// Gives each step the rows and the time `measured` has for it. Its lines are
/// a drawing of the same steps in the same order, so a step's detail says
/// where its numbers start. What no step took is the query's own.
fn add_measures(steps: &mut [Step], measured: &str, whole_seconds: f64) {
    let mut lines = measured
        .lines()
        .skip_while(|line| !line.starts_with("QUERY PLAN"));
    let whole = lines.next().and_then(|line| {
        let cycles = measure(line.trim_start_matches("QUERY PLAN")).cycles;
        cycles.filter(|cycles| *cycles > 0.0)
    });
    let mut shared = 0.0;
    for (step, line) in steps.iter_mut().skip(1).zip(lines) {
        let drawing = |character: char| " |`-".contains(character);
        let line = line.trim_start_matches(drawing);
        let Some(numbers) = line.strip_prefix(detail(step).as_str()) else {
            break;
        };
        let Measure { cycles, rows } = measure(numbers);
        step.rows = rows;
        step.seconds = cycles
            .zip(whole)
            .map(|(cycles, whole)| (cycles / whole).min(1.0) * whole_seconds);
        shared += step.seconds.unwrap_or(0.0);
    }
    if let Some(query) = steps.first_mut() {
        query.seconds = Some((whole_seconds - shared).max(0.0));
    }
    for position in 0..steps.len() {
        let depth = steps[position].depth;
        let below = steps[position + 1..]
            .iter()
            .take_while(|step| step.depth > depth)
            .filter_map(|step| step.seconds);
        steps[position].total_seconds = steps[position].seconds.unwrap_or(0.0) + below.sum::<f64>();
    }
}

/// The detail SQLite gave for `step`, as [`step`] split it.
fn detail(step: &Step) -> String {
    let values: Vec<&str> = step.details.iter().map(|(_, text)| text.as_str()).collect();
    let rest = values.join(" USING ");
    if rest.is_empty() {
        step.name.clone()
    } else {
        format!("{} {rest}", step.name)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const STEPS: &str = "\
[{\"id\":1,\"parent\":0,\"notused\":0,\"detail\":\"CO-ROUTINE q\"},
{\"id\":4,\"parent\":1,\"notused\":216,\"detail\":\"SCAN orders\"},
{\"id\":6,\"parent\":0,\"notused\":45,\"detail\":\"SEARCH c USING INTEGER PRIMARY KEY (rowid=?)\"}]
";

    fn read(text: &str) -> Result<Plan, String> {
        read_plan(&QueryOutput {
            result_sets: vec![ResultSet {
                columns: vec!["text".into()],
                rows: vec![vec![Cell::Text(text.into())]],
            }],
            truncated: false,
            oversized: false,
        })
    }

    #[test]
    fn the_steps_stand_under_the_query() {
        let plan = read(STEPS).unwrap();
        assert!(!plan.analyzed);
        let drawn: Vec<(usize, &str, String)> = plan
            .steps
            .iter()
            .map(|step| (step.depth, step.name.as_str(), step.summary()))
            .collect();
        assert_eq!(
            drawn,
            [
                (0, "QUERY", String::new()),
                (1, "CO-ROUTINE", "q".into()),
                (2, "SCAN", "orders".into()),
                (1, "SEARCH", "c · INTEGER PRIMARY KEY (rowid=?)".into()),
            ]
        );
        assert_eq!(plan.slowest(), None);
        assert_eq!(read("").unwrap().steps.len(), 1);
    }

    #[test]
    fn a_measured_plan_shares_the_time_by_the_cycles() {
        let plan = read(&format!(
            "{STEPS}                Cycles      Loops  Rows\n                ----------  -----  -----\n\
             QUERY PLAN      1000  100%\n\
             |--CO-ROUTINE q\n\
             |  `--SCAN orders    600   60%     1  1.04M\n\
             `--SEARCH c USING INTEGER PRIMARY KEY (rowid=?)     200   20%     2      2\n\
             Run Time: real 0.500000 user 0.4 sys 0.1\n"
        ))
        .unwrap();
        assert!(plan.analyzed);
        assert_eq!(plan.steps[2].rows, Some(1_040_000));
        assert_eq!(plan.steps[3].rows, Some(2));
        assert!((plan.steps[2].seconds.unwrap() - 0.3).abs() < 1e-9);
        assert!((plan.steps[1].total_seconds - 0.3).abs() < 1e-9);
        assert!((plan.total().as_secs_f64() - 0.5).abs() < 1e-9);
        assert_eq!(plan.slowest(), Some(2));
    }

    #[test]
    fn a_build_that_counts_no_cycles_times_the_whole() {
        let plan = read(&format!(
            "{STEPS}QUERY PLAN\n|--CO-ROUTINE q\n|  `--SCAN orders      1      7\n\
             `--SEARCH c USING INTEGER PRIMARY KEY (rowid=?)     7      7\n\
             Run Time: real 0.25 user 0.2 sys 0.1\n"
        ))
        .unwrap();
        assert_eq!(plan.steps[2].rows, Some(7));
        assert_eq!(plan.steps[2].seconds, None);
        assert_eq!(plan.steps[0].seconds, Some(0.25));
        assert_eq!(plan.slowest(), Some(0));
    }
}
