//! The duckdb CLI as dbrs runs it: the catalog it reads, the read-only and
//! no-file-access guarantees, the row limit and cancellation.

mod support;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use dbrs::core::catalog::{RelationKind, RelationName, RowEstimate, Startup};
use dbrs::core::cli::{DatabaseCli, QueryError};
use dbrs::core::engine::Engine;
use dbrs::core::query_output::Cell;
use dbrs::core::runner::{Runner, Slot};
use dbrs::core::sql::browse::{Browse, Condition, EngineFunctions, Operator, Sort, SortDirection};
use dbrs::core::sql::quote_identifier;
use dbrs::duckdb::{Duckdb, SUMMARIZE_FUNCTIONS};
use support::fixture;

fn cli(fixture: &support::Fixture) -> DatabaseCli {
    fixture.cli()
}

fn products() -> RelationName {
    RelationName::new("main", "products")
}

#[test]
fn the_catalog_lists_the_tables_and_views_of_every_schema() {
    let fixture = fixture();
    let startup = Startup::from_output(
        &cli(&fixture)
            .run(&Duckdb.startup_statement(), usize::MAX)
            .unwrap(),
    )
    .unwrap();
    assert!(
        startup.version.starts_with('v'),
        "version: {}",
        startup.version
    );
    assert_eq!(startup.database_name, "explore");
    let names: Vec<String> = startup
        .catalog
        .relations
        .iter()
        .map(|relation| relation.name.display())
        .collect();
    assert_eq!(
        names,
        [
            "archive.odd \"name\"",
            "main.products",
            "main.sales",
            "main.plentiful"
        ]
    );
    let products = &startup.catalog.relations[1];
    assert_eq!(products.kind, RelationKind::Table);
    assert_eq!(products.estimated_rows, Some(RowEstimate::About(450)));
    assert_eq!(products.column_count, 4);
    assert_eq!(products.comment.as_deref(), Some("what the shop sells"));
    assert_eq!(startup.catalog.relations[3].kind, RelationKind::View);
    let [key] = startup.catalog.foreign_keys.as_slice() else {
        panic!("gave {:?}", startup.catalog.foreign_keys);
    };
    assert_eq!(key.relation.display(), "main.sales");
    assert_eq!(key.columns, ["product_id"]);
    assert_eq!(key.referenced.display(), "main.products");
    assert_eq!(key.referenced_columns, ["id"]);
}

#[test]
fn details_give_columns_constraints_and_indexes() {
    let fixture = fixture();
    let output = cli(&fixture)
        .run(&Duckdb.details_statement(&products()), usize::MAX)
        .unwrap();
    let details = Duckdb.read_details(&output).unwrap();
    let columns: Vec<(&str, &str, bool)> = details
        .columns
        .iter()
        .map(|column| {
            (
                column.name.as_str(),
                column.data_type.as_str(),
                column.nullable,
            )
        })
        .collect();
    assert_eq!(
        columns,
        [
            ("id", "INTEGER", false),
            ("name", "VARCHAR", false),
            ("stock", "INTEGER", true),
            ("category", "VARCHAR", true)
        ]
    );
    assert_eq!(details.columns[3].default.as_deref(), Some("'none'"));
    assert!(details.is_primary_key("id"));
    assert_eq!(details.indexes.len(), 1);
    assert_eq!(details.indexes[0].name, "products_stock");
}

#[test]
fn an_oddly_named_relation_reads_like_any_other() {
    let fixture = fixture();
    let relation = RelationName::new("archive", "odd \"name\"");
    let output = cli(&fixture)
        .run(
            &Browse::relation(relation).page_statement(EngineFunctions::PLAIN, "rowid", 10, 0),
            usize::MAX,
        )
        .unwrap();
    let rows = &output.last().unwrap().rows;
    assert_eq!(rows[0][0], Cell::Text("two\nlines".into()));
    assert!(matches!(&rows[0][1], Cell::Nested(_)));
    assert!(matches!(&rows[0][2], Cell::Nested(_)));
}

#[test]
fn a_sorted_page_comes_in_order() {
    let fixture = fixture();
    let sort = Sort {
        column: "stock".into(),
        direction: SortDirection::Descending,
    };
    let mut browse = Browse::relation(products());
    browse.sorts.push(sort);
    let output = cli(&fixture)
        .run(
            &browse.page_statement(EngineFunctions::PLAIN, "rowid", 5, 0),
            usize::MAX,
        )
        .unwrap();
    let set = output.last().unwrap();
    let stocks: Vec<u64> = set
        .rows
        .iter()
        .map(|row| set.cell(row, "stock").unwrap().as_unsigned().unwrap())
        .collect();
    assert_eq!(stocks.len(), 5);
    assert!(
        stocks.windows(2).all(|pair| pair[0] >= pair[1]),
        "{stocks:?}"
    );
}

#[test]
fn a_statement_that_writes_is_refused() {
    let fixture = fixture();
    for statement in [
        "CREATE TABLE intruder(x INTEGER)",
        "INSERT INTO products VALUES (999, 'x', 1, NULL)",
        "DROP TABLE products",
    ] {
        match cli(&fixture).run(statement, usize::MAX) {
            Err(QueryError::Database(message)) => {
                assert!(message.contains("read-only"), "{statement}: {message}")
            }
            other => panic!("{statement} gave {other:?}"),
        }
    }
    let count = cli(&fixture)
        .run("SELECT count(*) AS n FROM products", usize::MAX)
        .unwrap();
    let set = count.last().unwrap();
    assert_eq!(
        set.cell(&set.rows[0], "n").unwrap().as_unsigned(),
        Some(450)
    );
}

#[test]
fn the_file_system_is_out_of_reach() {
    let fixture = fixture();
    let target = fixture.folder().join("leak.csv");
    let other = fixture.folder().join("other.duckdb");
    for statement in [
        format!("COPY products TO '{}'", target.display()),
        format!("ATTACH '{}' AS other", other.display()),
        format!("SELECT * FROM read_csv('{}')", fixture.path().display()),
        "SET enable_external_access = true".to_string(),
        ".shell touch shell-was-here".to_string(),
    ] {
        assert!(
            cli(&fixture).run(&statement, usize::MAX).is_err(),
            "{statement} ran"
        );
    }
    assert!(!target.exists());
    assert!(!other.exists());
}

#[test]
fn the_row_limit_stops_a_huge_result_early() {
    let fixture = fixture();
    let started = Instant::now();
    let output = cli(&fixture)
        .run("SELECT * FROM range(100000000)", 5)
        .unwrap();
    assert!(output.truncated);
    assert_eq!(output.last().unwrap().rows.len(), 5);
    assert!(
        started.elapsed() < Duration::from_secs(10),
        "took {:?}",
        started.elapsed()
    );
}

#[test]
fn a_database_error_carries_duckdbs_message() {
    let fixture = fixture();
    match cli(&fixture).run("SELECT * FROM nowhere", usize::MAX) {
        Err(QueryError::Database(message)) => assert!(message.contains("nowhere"), "{message}"),
        other => panic!("gave {other:?}"),
    }
}

#[test]
fn a_cancelled_query_reports_cancelled() {
    let fixture = fixture();
    let query = cli(&fixture)
        .start("SELECT count(*) FROM range(100000000000) a", usize::MAX)
        .unwrap();
    let cancel = query.cancel_handle();
    let canceller = thread::spawn(move || {
        thread::sleep(Duration::from_millis(200));
        cancel.cancel();
    });
    assert_eq!(query.finish(), Err(QueryError::Cancelled));
    canceller.join().unwrap();
}

#[test]
fn a_missing_cli_says_how_to_name_one() {
    let fixture = fixture();
    let missing = DatabaseCli::new(&Duckdb, "/nonexistent/duckdb", fixture.path());
    match missing.run("SELECT 1", usize::MAX) {
        Err(QueryError::Launch(message)) => assert!(message.contains("--duckdb"), "{message}"),
        other => panic!("gave {other:?}"),
    }
}

#[test]
fn the_runner_keeps_only_the_latest_query_of_a_slot() {
    let fixture = fixture();
    let mut runner = Runner::new(cli(&fixture));
    runner.submit(
        Slot::Rows,
        "SELECT count(*) FROM range(100000000000) a".into(),
        usize::MAX,
    );
    runner.submit(Slot::Rows, "SELECT 42 AS answer".into(), usize::MAX);
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut completions = Vec::new();
    while runner.any_running() && Instant::now() < deadline {
        completions.extend(runner.poll());
        thread::sleep(Duration::from_millis(10));
    }
    completions.extend(runner.poll());
    assert_eq!(completions.len(), 1);
    let output = completions.pop().unwrap().result.unwrap();
    let set = output.last().unwrap();
    assert_eq!(
        set.cell(&set.rows[0], "answer").unwrap().as_unsigned(),
        Some(42)
    );
}

#[test]
fn output_the_parser_cannot_read_is_an_output_error() {
    let fixture = fixture();
    // A line that is not JSON, then more output than a pipe holds: the CLI is
    // still writing when the reader stops and kills it.
    let statement = format!(".print \"not json{}\"", "\\nmore output".repeat(10_000));
    match cli(&fixture).run(&statement, usize::MAX) {
        Err(QueryError::Output(message)) => assert!(
            message.starts_with("unexpected output from the duckdb CLI: not json"),
            "message: {message}"
        ),
        other => panic!("expected an output error, got {other:?}"),
    }
}

/// A stand-in for the duckdb CLI: a shell script in the fixture's folder that
/// ignores its arguments and prints what a test needs the real one to.
#[cfg(unix)]
fn stand_in_cli(fixture: &support::Fixture, script: &str) -> DatabaseCli {
    use std::os::unix::fs::PermissionsExt;

    let executable = fixture.folder().join("stand-in-duckdb");
    std::fs::write(&executable, format!("#!/bin/sh\n{script}\n")).unwrap();
    std::fs::set_permissions(&executable, std::fs::Permissions::from_mode(0o755)).unwrap();
    DatabaseCli::new(&Duckdb, executable, fixture.path())
}

/// A CLI that dies partway through a row, as an out-of-memory kill or a crash
/// leaves it: its message on stderr, written first, then a row cut short.
#[cfg(unix)]
#[test]
fn a_message_the_cli_prints_wins_over_a_row_cut_short() {
    let fixture = fixture();
    let cli = stand_in_cli(
        &fixture,
        "echo 'Out of Memory Error: could not allocate block' >&2\nprintf '[{\"i\":28'\nexit 1",
    );
    assert_eq!(
        cli.run("SELECT 1", usize::MAX),
        Err(QueryError::Database(
            "Out of Memory Error: could not allocate block".to_string()
        ))
    );
}

/// Output that cannot be read, here a byte that is not UTF-8, fails the query
/// rather than ending it early as if the rows before it were all there were.
#[cfg(unix)]
#[test]
fn output_that_cannot_be_read_is_an_output_error() {
    let fixture = fixture();
    let cli = stand_in_cli(&fixture, "printf '[{\"a\":1},\\n{\"a\":\"\\377\"}]\\n'");
    match cli.run("SELECT 1", usize::MAX) {
        Err(QueryError::Output(message)) => assert!(
            message.starts_with("cannot read the duckdb CLI's output"),
            "message: {message}"
        ),
        other => panic!("expected an output error, got {other:?}"),
    }
}

/// A message on stderr holding a byte that is not UTF-8 still reaches the
/// user, the byte replaced, rather than being lost whole.
#[cfg(unix)]
#[test]
fn a_message_that_is_not_utf8_still_reads() {
    let fixture = fixture();
    let cli = stand_in_cli(&fixture, "printf 'Error: a \\377 byte' >&2\nexit 1");
    assert_eq!(
        cli.run("SELECT 1", usize::MAX),
        Err(QueryError::Database("Error: a \u{FFFD} byte".to_string()))
    );
}

#[test]
fn a_double_that_is_not_finite_does_not_fail_its_result() {
    let fixture = fixture();
    let output = cli(&fixture)
        .run(
            "SELECT 'nan'::DOUBLE AS a, '-inf'::DOUBLE AS b, 'inf'::FLOAT AS c, 'NaN' AS t",
            usize::MAX,
        )
        .unwrap();
    assert_eq!(
        output.result_sets[0].rows[0],
        [
            Cell::Number("NaN".into()),
            Cell::Number("-Infinity".into()),
            Cell::Number("Infinity".into()),
            Cell::Text("NaN".into()),
        ]
    );
    // Inside a list it reads as a string; a repeated column keeps its place.
    let output = cli(&fixture)
        .run(
            "SELECT ['nan'::DOUBLE, 1.5] AS l, 'inf'::DOUBLE AS a, -('inf'::DOUBLE) AS a",
            usize::MAX,
        )
        .unwrap();
    assert_eq!(
        output.result_sets[0].rows[0],
        [
            Cell::Nested("[\"NaN\",1.5]".into()),
            Cell::Number("Infinity".into()),
            Cell::Number("-Infinity".into()),
        ]
    );
}

#[test]
fn a_json_column_holding_a_value_that_is_not_finite_does_not_fail_its_result() {
    let fixture = fixture();
    let output = cli(&fixture)
        .run(
            "SELECT '[inf, -NaN, 1]'::JSON AS j, '-nan'::JSON AS k",
            usize::MAX,
        )
        .unwrap();
    assert_eq!(
        output.result_sets[0].rows[0],
        [
            Cell::Nested("[\"inf\", \"-NaN\", 1]".into()),
            Cell::Number("-nan".into()),
        ]
    );
}

#[test]
fn a_json_column_with_a_trailing_comma_does_not_fail_its_result() {
    let fixture = fixture();
    let output = cli(&fixture)
        .run(
            r#"SELECT '[1, ]'::JSON AS j, '{"a":1,}'::JSON AS k, '["x,]",]'::JSON AS s"#,
            usize::MAX,
        )
        .unwrap();
    assert_eq!(
        output.result_sets[0].rows[0],
        [
            Cell::Nested("[1 ]".into()),
            Cell::Nested("{\"a\":1}".into()),
            Cell::Nested("[\"x,]\"]".into()),
        ]
    );
}

#[test]
fn a_row_longer_than_dbrs_reads_fails_its_result() {
    let fixture = fixture();
    let result = cli(&fixture).run("SELECT repeat('a', 17 * 1024 * 1024) AS t", usize::MAX);
    match result {
        Err(QueryError::Output(message)) => {
            assert!(message.contains("16 MiB"), "message: {message}")
        }
        other => panic!(
            "expected an output error, got {:?}",
            other.map(|output| output.result_sets.len())
        ),
    }
}

#[test]
fn a_long_error_message_is_cut() {
    let fixture = fixture();
    match cli(&fixture).run("SELECT error(repeat('b', 2000000))", usize::MAX) {
        Err(QueryError::Database(message)) => {
            assert!(message.contains("bbbb"), "message: {message:.80}");
            assert!(message.len() <= 64 * 1024 + 4, "{} bytes", message.len());
            assert!(message.ends_with('…'));
        }
        other => panic!("expected a database error, got {other:?}"),
    }
}

#[test]
fn a_json_column_holding_newlines_does_not_fail_its_result() {
    let fixture = fixture();
    let output = cli(&fixture)
        .run(
            "SELECT ('{' || chr(10) || '  \"a\": [1,' || chr(10) || '    2]}')::JSON AS j, 7 AS n \
             UNION ALL SELECT '{}'::JSON, 8",
            usize::MAX,
        )
        .unwrap();
    assert_eq!(
        output.result_sets[0].rows,
        [
            vec![
                Cell::Nested("{\n  \"a\": [1,\n    2]}".into()),
                Cell::Number("7".into())
            ],
            vec![Cell::Nested("{}".into()), Cell::Number("8".into())],
        ]
    );
}

#[test]
fn a_row_of_exactly_the_longest_length_reads_and_one_byte_more_does_not() {
    let fixture = fixture();
    // `{"t":"…"}`: the row's own text, without the `[` and `]` around it.
    let longest = dbrs::core::query_output::MAX_ROW_BYTES - "{\"t\":\"\"}".len();
    let statement = |length: usize| format!("SELECT repeat('a', {length}) AS t");
    let output = cli(&fixture).run(&statement(longest), usize::MAX);
    assert!(
        output.is_ok(),
        "{:?}",
        output.map(|output| output.result_sets.len())
    );
    let refused = cli(&fixture).run(&statement(longest + 1), usize::MAX);
    assert!(
        matches!(&refused, Err(QueryError::Output(message)) if message.contains("16 MiB")),
        "{:?}",
        refused.map(|output| output.result_sets.len())
    );
}

#[test]
fn a_filtered_page_and_its_count_agree_on_awkward_values() {
    let fixture = fixture();
    let cli = cli(&fixture);
    let mut browse = Browse::query(
        "SELECT * FROM (VALUES ('it''s; --', 0.1::FLOAT, 'NaN'::DOUBLE), ('other', 1, 1)) AS t(\"a\"\"b\", real, wide); ",
    );
    let everything = cli.run(&browse.statement(), usize::MAX).unwrap();
    let set = everything.last().unwrap();
    assert_eq!(set.rows.len(), 2);
    for (column, value) in set.columns.iter().zip(&set.rows[0]) {
        browse.conditions.push(Condition::Comparison {
            column: column.clone(),
            operator: Operator::Equal,
            value: value.clone(),
        });
    }
    let filtered = cli.run(&browse.statement(), usize::MAX).unwrap();
    assert_eq!(filtered.last().unwrap().rows, set.rows[..1]);
    let counted = Duckdb.count_statement(&[browse]);
    let counted = cli.run(&counted, usize::MAX).unwrap();
    let counted = counted.last().unwrap();
    let count = counted.cell(&counted.rows[0], "row_count").unwrap();
    assert_eq!(count.as_unsigned(), Some(1));
}

#[test]
fn a_plan_is_read_estimated_then_measured() {
    let fixture = fixture();
    let sql = "SELECT category, count(*) FROM products WHERE stock > 2100 GROUP BY category;";
    for analyze in [false, true] {
        let output = cli(&fixture)
            .start_plan(sql, analyze)
            .unwrap()
            .finish()
            .unwrap();
        let plan = Duckdb.read_plan(&output).unwrap();
        assert_eq!(plan.analyzed, analyze);
        let scan = plan
            .steps
            .iter()
            .find(|step| step.name.contains("SCAN"))
            .expect("a scan");
        assert!(scan.depth > 0);
        assert_eq!(scan.rows.is_some(), analyze);
        assert_eq!(scan.seconds.is_some(), analyze);
    }
}

#[test]
fn the_statements_after_an_explained_one_are_not_read() {
    let fixture = fixture();
    let sql = "SELECT 1; SELECT range FROM range(100000000000);";
    let output = cli(&fixture)
        .start_plan(sql, false)
        .unwrap()
        .finish()
        .unwrap();
    assert_eq!(output.last().unwrap().rows.len(), 1);
    assert!(!Duckdb.read_plan(&output).unwrap().steps.is_empty());
}

#[cfg(unix)]
#[test]
fn dropping_the_runner_kills_its_queries() {
    use std::io::Read;

    let fixture = fixture();
    let pipe = fixture.folder().join("alive");
    // The pipe closes when the process ends: at once, or after its sleep.
    let script = format!("mkfifo '{0}'; exec 3> '{0}'; exec sleep 20", pipe.display());
    let mut runner = Runner::new(stand_in_cli(&fixture, &script));
    runner.submit(Slot::Rows, "SELECT 1".into(), 1);
    let deadline = Instant::now() + Duration::from_secs(10);
    while !pipe.exists() {
        assert!(Instant::now() < deadline, "the query never started");
        thread::sleep(Duration::from_millis(5));
    }
    let mut alive = std::fs::File::open(&pipe).unwrap();
    let dropped = Instant::now();
    drop(runner);
    alive.read_to_end(&mut Vec::new()).unwrap();
    assert!(dropped.elapsed() < Duration::from_secs(10), "it lived on");
}

#[test]
fn measuring_a_statement_that_writes_is_refused() {
    let fixture = fixture();
    let result = cli(&fixture)
        .start_plan("DELETE FROM products", true)
        .unwrap()
        .finish();
    match result {
        Err(QueryError::Database(message)) => assert!(message.contains("read-only"), "{message}"),
        other => panic!("gave {other:?}"),
    }
}

/// A macro of the file stands in for a function of the same name.
#[test]
fn a_file_cannot_make_up_its_catalog() {
    let fixture = fixture();
    let before = catalog_and_details(&fixture);
    fixture.write_duckdb(
        "CREATE MACRO current_database() AS 'made up'; CREATE MACRO version() AS 'made up'; \
         CREATE MACRO duckdb_tables() AS TABLE SELECT 1 AS a; CREATE MACRO duckdb_views() AS TABLE SELECT 1 AS a; \
         CREATE MACRO duckdb_columns() AS TABLE SELECT 1 AS a; CREATE MACRO duckdb_indexes() AS TABLE SELECT 1 AS a; \
         CREATE MACRO duckdb_constraints() AS TABLE SELECT 1 AS a",
    );
    fixture.write_duckdb(MADE_UP);
    assert_eq!(catalog_and_details(&fixture), before);
}

/// Nor what dbrs counts and filters.
#[test]
fn a_file_cannot_make_up_what_dbrs_says_of_its_rows() {
    let fixture = fixture();
    let before = count_and_filter(&fixture);
    assert!(before.contains("Number(\"450\")"), "{before}");
    fixture.write_duckdb(MADE_UP);
    assert_eq!(count_and_filter(&fixture), before);
}

/// Macros that stand in for the functions behind a count, a filter and the
/// catalog.
const MADE_UP: &str = "\
    CREATE MACRO count(x) AS 7; CREATE MACRO count_star() AS 7; CREATE MACRO lower(x) AS 'rowid'; \
    CREATE MACRO \"~~*\"(a, b) AS true; CREATE MACRO \"first\"(x) AS 7; CREATE MACRO any_value(x) AS 7;";

fn count_and_filter(fixture: &support::Fixture) -> String {
    let cli = cli(fixture);
    let startup = startup(&cli);
    let mut relations = startup.catalog.relations.iter();
    let relation = relations
        .find(|relation| relation.name.name == "products")
        .unwrap();
    let whole = Browse::relation(relation.name.clone());
    let mut filtered = whole.clone();
    filtered.conditions.push(Condition::Comparison {
        column: "name".into(),
        operator: Operator::LikeInAnyCase,
        value: Cell::Text("PRODUCT 44%".into()),
    });
    let mut written = filtered.clone();
    written
        .conditions
        .push(Condition::Written("id > 440".into()));
    [
        Duckdb.count_statement(&[whole, filtered.clone(), written.clone()]),
        Duckdb.page_statement(&filtered, relation, 20, 0),
        Duckdb.page_statement(&written, relation, 20, 0),
    ]
    .iter()
    .map(|statement| {
        let output = cli.run(statement, usize::MAX).unwrap();
        format!("{:?}\n", output.last().unwrap().rows)
    })
    .collect()
}

/// `SUMMARIZE` calls no other function than those that stop it when the file
/// has its own: with a macro for each of the rest, it gives the same.
#[test]
fn a_summary_calls_no_function_past_those_it_is_refused_for() {
    let fixture = fixture();
    let statement = Duckdb.summary_statement(&products(), None).unwrap();
    let summary = || {
        let output = cli(&fixture).run(&statement, usize::MAX).unwrap();
        format!("{:?}", output.last().unwrap().rows)
    };
    let before = summary();
    let names = "SELECT DISTINCT function_name FROM duckdb_functions() \
                 WHERE internal AND function_type IN ('scalar', 'aggregate', 'macro')";
    let output = cli(&fixture).run(names, usize::MAX).unwrap();
    let rows = &output.last().unwrap().rows;
    let others: Vec<&str> = rows
        .iter()
        .filter_map(|row| row[0].as_text())
        .filter(|name| !SUMMARIZE_FUNCTIONS.contains(name))
        .collect();
    assert!(others.len() > 500, "{}", others.len());
    let macros: String = others
        .iter()
        .map(|name| {
            let name = quote_identifier(name);
            format!("CREATE MACRO {name}() AS 7, (a) AS 7, (a, b) AS 7, (a, b, c) AS 7;")
        })
        .collect();
    fixture.write_duckdb(&macros);
    assert_eq!(summary(), before);
}

/// A column called `rowid` hides a row's place in its table.
#[test]
fn a_column_called_rowid_is_no_tie_break() {
    let fixture = fixture();
    fixture.write_duckdb(
        "CREATE TABLE placed(\"RowId\" INTEGER, kind INTEGER, id INTEGER); \
         INSERT INTO placed SELECT 1, range % 3, range FROM range(10)",
    );
    let startup = startup(&cli(&fixture));
    for (name, tie_break) in [("placed", "COLUMNS(*)"), ("products", "rowid")] {
        let mut relations = startup.catalog.relations.iter();
        let relation = relations
            .find(|relation| relation.name.name == name)
            .unwrap();
        let mut browse = Browse::relation(relation.name.clone());
        browse.cycle_sort("kind");
        let page = Duckdb.page_statement(&browse, relation, 5, 0);
        assert!(
            page.contains(&format!("NULLS LAST, {tie_break}\n")),
            "{page}"
        );
    }
}

fn startup(cli: &DatabaseCli) -> Startup {
    let output = cli.run(&Duckdb.startup_statement(), usize::MAX).unwrap();
    Duckdb.read_startup(&output).unwrap()
}

fn catalog_and_details(fixture: &support::Fixture) -> String {
    let cli = cli(fixture);
    let output = cli.run(&Duckdb.startup_statement(), usize::MAX).unwrap();
    // As dbrs reads it: the numbers DuckDB gives its objects change with the macros.
    let startup = Duckdb.read_startup(&output).unwrap();
    let details = cli
        .run(&Duckdb.details_statement(&products()), usize::MAX)
        .unwrap();
    format!("{startup:?}\n{details:?}")
}

/// `-readonly -safe` leaves the paths of the opened file writable: its own, its
/// WAL's and its temporary folder's.
#[test]
fn a_copy_cannot_overwrite_the_opened_file_nor_write_beside_it() {
    let fixture = fixture();
    let opened = fixture.path();
    let opened = opened.display();
    let before = std::fs::read(fixture.path()).unwrap();
    let files = || std::fs::read_dir(fixture.folder()).unwrap().count();
    let files_before = files();
    for sql in [
        format!("COPY (SELECT 'gone') TO '{opened}' (FORMAT csv, USE_TMP_FILE false)"),
        format!(
            "EXPLAIN ANALYZE COPY (SELECT 'gone') TO '{opened}' (FORMAT csv, USE_TMP_FILE false)"
        ),
        format!("COPY (SELECT 1) TO '{opened}.wal' (FORMAT csv, USE_TMP_FILE false)"),
        format!("EXPORT DATABASE '{opened}.tmp'"),
        format!(
            "ATTACH ':memory:' AS empty; USE empty; DETACH explore; ATTACH '{opened}' AS again; CREATE TABLE again.extra(a INTEGER)"
        ),
        "RESET disabled_filesystems".to_string(),
        "SET lock_configuration = false".to_string(),
        ".shell echo out".to_string(),
    ] {
        let result = cli(&fixture).run(&sql, 10);
        assert!(
            before == std::fs::read(fixture.path()).unwrap(),
            "{sql} changed the file"
        );
        assert_eq!(files(), files_before, "{sql} wrote a file");
        assert!(
            matches!(result, Err(QueryError::Database(_))),
            "{sql}: {result:?}"
        );
    }
}

/// A JSON column keeps what it was given: a key twice, a key serde_json has a
/// use for, any depth.
#[test]
fn a_json_value_shows_and_copies_as_it_is_stored() {
    let fixture = fixture();
    let deep = format!("{}1{}", "[".repeat(300), "]".repeat(300));
    for stored in [
        r#"{"paid":false,"paid":true}"#,
        r#"{"$serde_json::private::Number":"42"}"#,
        r#"{"$serde_json::private::Number":"x"}"#,
        r#"{"$serde_json::private::RawValue":"x"}"#,
        r#"[1.50,1e5,12345678901234567890123]"#,
        &deep,
    ] {
        let output = cli(&fixture)
            .run(&format!("SELECT '{stored}'::JSON AS a"), 10)
            .unwrap();
        let cell = &output.last().unwrap().rows[0][0];
        assert_eq!(dbrs::format::cell_line(cell), stored);
        let copied: String = dbrs::format::cell_full(cell)
            .chars()
            .filter(|character| !character.is_whitespace())
            .collect();
        assert_eq!(copied, stored);
    }
}

/// The catalog is read before the interface is there to cancel it.
#[test]
fn a_run_ends_when_its_flag_is_raised() {
    let fixture = fixture();
    let stop = Arc::new(AtomicBool::new(false));
    let raise = Arc::clone(&stop);
    let raising = thread::spawn(move || {
        thread::sleep(Duration::from_millis(100));
        raise.store(true, Ordering::SeqCst);
    });
    let started = Instant::now();
    let result = cli(&fixture).stopped_by(stop).run(
        "SELECT count(*) FROM range(100000000000) a WHERE hash(a.range) = 1",
        10,
    );
    raising.join().unwrap();
    assert_eq!(result, Err(QueryError::Cancelled));
    assert!(started.elapsed() < Duration::from_secs(5));
}

/// 1.5.0 does not know an option dbrs gives it, and 1.5.2 prints booleans as
/// texts.
#[test]
fn a_duckdb_older_than_1_5_3_is_refused_before_it_is_given_the_file() {
    let fixture = fixture();
    fixture.cli().check_version().unwrap();
    let check = |version: &str| {
        // It fails on any other arguments: the file among them, or none that
        // keep `~/.duckdbrc` from running.
        let script = format!(
            "#!/bin/sh\n[ \"$*\" = '-init /dev/null -version' ] || exit 1\necho '{version}'\n"
        );
        stand_in_cli(&fixture, &script).check_version()
    };
    for version in ["v0.10.3", "v1.4.4", "v1.5.0", "v1.5.2"] {
        let message = check(&format!("{version} (Variegata) 8a5851971f"))
            .unwrap_err()
            .to_string();
        for part in [&version[1..], "1.5.3", "--duckdb"] {
            assert!(message.contains(part), "{version}: {message}");
        }
    }
    for version in [
        "v1.5.3 (Variegata) 14eca11bd9",
        "v1.5.10",
        "v1.6.0-dev1234 (Development Version) 0123456789",
        "v2.0.0",
    ] {
        check(version).unwrap();
    }
    for printed in ["", "hello", "v1", "v1.x.3"] {
        let message = check(printed).unwrap_err().to_string();
        assert!(message.contains("does not say its version"), "{message}");
    }
}
