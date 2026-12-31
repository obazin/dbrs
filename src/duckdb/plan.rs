//! DuckDB's plans, from `EXPLAIN (FORMAT json)`, and `ANALYZE` when the query
//! is measured.

use serde_json::Value;

use crate::core::plan::{Plan, Step};
use crate::core::query_output::QueryOutput;

/// The statement that gives the plan of `sql`, measured by running it when
/// `analyze` is set.
pub fn explain_statement(sql: &str, analyze: bool) -> String {
    let options = if analyze {
        "ANALYZE, FORMAT json"
    } else {
        "FORMAT json"
    };
    format!("EXPLAIN ({options}) {sql}")
}

/// Reads the plan the CLI printed as a JSON document: a list for an
/// estimated plan, an object for a measured one.
pub fn read_plan(output: &QueryOutput) -> Result<Plan, String> {
    let text = output
        .last()
        .and_then(|set| set.rows.first()?.first()?.as_text())
        .ok_or("DuckDB gave no plan for this statement")?;
    let root: Value = serde_json::from_str(text).map_err(|error| {
        let message = error.to_string();
        if message.starts_with("recursion limit exceeded") {
            "the plan has too many levels to show".to_string()
        } else {
            format!("cannot read DuckDB's plan: {message}")
        }
    })?;
    let mut plan = Plan {
        analyzed: root.is_object(),
        steps: Vec::new(),
    };
    match &root {
        Value::Array(roots) => {
            for root in roots {
                add(&mut plan, root, 0);
            }
        }
        other => {
            add(&mut plan, other, 0);
        }
    }
    if plan.steps.is_empty() {
        return Err("DuckDB gave no plan for this statement".to_string());
    }
    Ok(plan)
}

/// Adds `node` and the steps below it, and gives their time. What wraps
/// the query's own steps (the measure itself) is left out.
fn add(plan: &mut Plan, node: &Value, depth: usize) -> f64 {
    let name = ["operator_name", "name"]
        .iter()
        .find_map(|key| node.get(key).and_then(Value::as_str))
        .map(str::trim)
        .filter(|name| *name != "EXPLAIN_ANALYZE");
    let position = plan.steps.len();
    if let Some(name) = name {
        plan.steps.push(step(node, name, depth));
    }
    let below = if name.is_some() { depth + 1 } else { depth };
    let mut total = plan
        .steps
        .get(position)
        .and_then(|step| step.seconds)
        .unwrap_or(0.0);
    for child in node
        .get("children")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        total += add(plan, child, below);
    }
    if let Some(step) = plan.steps.get_mut(position) {
        step.total_seconds = total;
    }
    total
}

fn step(node: &Value, name: &str, depth: usize) -> Step {
    let extra = node.get("extra_info").and_then(Value::as_object);
    let mut details = Vec::new();
    let mut estimated_rows = None;
    for (key, value) in extra.into_iter().flatten() {
        let text = detail_text(value);
        if key == "Estimated Cardinality" {
            // DuckDB writes 0 for the steps it adds without estimating them.
            estimated_rows = text.parse().ok().filter(|rows| *rows > 0);
        } else if !text.is_empty() {
            details.push((key.clone(), text));
        }
    }
    Step {
        depth,
        name: name.to_string(),
        details,
        estimated_rows,
        rows: node.get("operator_cardinality").and_then(Value::as_u64),
        seconds: node.get("operator_timing").and_then(Value::as_f64),
        total_seconds: 0.0,
    }
}

fn detail_text(value: &Value) -> String {
    match value {
        Value::String(text) => text.trim().to_string(),
        Value::Array(items) => items.iter().map(detail_text).collect::<Vec<_>>().join("\n"),
        other => other.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;
    use crate::core::query_output::{Flow, Notation, OutputParser};

    fn read(text: &str) -> Result<Plan, String> {
        let mut parser = OutputParser::document(Notation::PLAIN);
        for line in text.lines() {
            if parser.feed_line(line)? == Flow::Complete {
                break;
            }
        }
        read_plan(&parser.finish())
    }

    #[test]
    fn an_estimated_plan_has_no_time_and_ignores_what_follows_it() {
        let plan = read(
            "┌──┐\n└──┘\n[\n{\"name\": \"PROJECTION\", \"children\": [\n\
             {\"name\": \"SEQ_SCAN \", \"children\": [], \"extra_info\": {\"Table\": \"t.main.o\", \"Projections\": [\"a\", \"b\"], \"Estimated Cardinality\": \"50\"}}],\n\
             \"extra_info\": {}}\n][{\"2\":2}]",
        )
        .unwrap();
        assert!(!plan.analyzed);
        assert_eq!(plan.steps.len(), 2);
        let scan = &plan.steps[1];
        assert_eq!((scan.depth, scan.name.as_str()), (1, "SEQ_SCAN"));
        assert_eq!(scan.estimated_rows, Some(50));
        assert_eq!(scan.summary(), "t.main.o · a, b");
        assert_eq!(plan.slowest(), None);
    }

    #[test]
    fn a_measured_plan_adds_the_times_up_and_marks_wrong_estimates() {
        let plan = read(
            "{\"latency\": 0.5, \"children\": [{\"operator_name\": \"EXPLAIN_ANALYZE\", \"operator_timing\": 9.0, \"children\": [\n\
             {\"operator_name\": \"FILTER\", \"operator_timing\": 0.25, \"operator_cardinality\": 5, \"extra_info\": {\"Estimated Cardinality\": \"50\"}, \"children\": [\n\
             {\"operator_name\": \"SEQ_SCAN\", \"operator_timing\": 0.5, \"operator_cardinality\": 60, \"extra_info\": {\"Estimated Cardinality\": \"50\"}, \"children\": []}]}]}]}",
        )
        .unwrap();
        assert!(plan.analyzed);
        assert_eq!(plan.steps.len(), 2);
        assert_eq!(plan.steps[0].depth, 0);
        assert_eq!(plan.steps[0].total_seconds, 0.75);
        assert!(plan.steps[0].is_misestimated());
        assert!(!plan.steps[1].is_misestimated());
        assert_eq!(plan.slowest(), Some(1));
        assert_eq!(plan.total(), Duration::from_millis(750));
    }

    #[test]
    fn an_estimate_of_0_is_no_estimate() {
        let plan = read(
            "{\"operator_name\": \"PROJECTION\", \"operator_cardinality\": 5000, \"extra_info\": {\"Estimated Cardinality\": \"0\"}, \"children\": []}",
        )
        .unwrap();
        assert_eq!(plan.steps[0].estimated_rows, None);
        assert!(!plan.steps[0].is_misestimated());
    }

    #[test]
    fn no_plan_is_an_error() {
        assert!(read("").is_err());
        assert!(read("{\"result\": \"error\"}").is_err());
        assert!(read("[{\"name\": ").is_err());
        let deep = format!("{}{}", "[".repeat(200), "]".repeat(200));
        assert!(read(&deep).unwrap_err().contains("too many levels"));
    }
}
