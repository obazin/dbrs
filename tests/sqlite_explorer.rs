//! The explorer end to end on a SQLite file: what `tests/explorer.rs` checks
//! on DuckDB wherever the engines differ, and what only SQLite has.

mod support;

use ddb_rs::application::{Focus, Loadable, Popup, Tab};
use ratatui::crossterm::event::KeyCode;
use support::explorer::*;
use support::sqlite_fixture;

fn cell(application: &ddb_rs::application::Application, row: usize, column: usize) -> String {
    let grid = application.results.grid.as_ref().unwrap();
    ddb_rs::format::cell_line(&grid.rows[row][column])
}

// ── The schema and the rows ─────────────────────────────────────────────

#[test]
fn the_schema_counts_the_tables_and_the_first_one_opens() {
    let fixture = sqlite_fixture();
    let mut application = open(&fixture, 200);
    assert_eq!(current(&application), "main.archives");
    assert_eq!(row_count(&application), 1);
    assert_shows(
        &mut application,
        &[
            "explore.sqlite",
            "READ-ONLY",
            "products",
            "450",
            "10k+",
            "broken",
        ],
    );
}

#[test]
fn an_exact_count_takes_the_place_of_one_that_stopped() {
    let fixture = sqlite_fixture();
    let mut application = open_relation(&fixture, "many");
    let screen = screen(&mut application);
    assert!(!screen.contains("10k+"), "{screen}");
    assert_eq!(application.results.count, Loadable::Ready(10_500));
}

#[test]
fn the_rows_are_read_further_as_the_cursor_nears_the_end() {
    let fixture = sqlite_fixture();
    let mut application = open_relation(&fixture, "products");
    assert_eq!(row_count(&application), 200);
    press(&mut application, KeyCode::Char('G'));
    settle(&mut application);
    assert_eq!(row_count(&application), 400);
    assert_eq!(cell(&application, 399, 0), "400");
}

#[test]
fn an_empty_table_opens_with_its_columns() {
    let fixture = sqlite_fixture();
    let mut application = open_relation(&fixture, "hollow");
    assert!(!matches!(application.results.count, Loadable::Failed(_)));
    assert_shows(&mut application, &["no rows"]);
}

#[test]
fn a_view_of_a_table_that_is_gone_says_so_and_the_others_open() {
    let fixture = sqlite_fixture();
    let mut application = open(&fixture, 200);
    type_text(&mut application, "/broken");
    press(&mut application, KeyCode::Enter);
    press(&mut application, KeyCode::Enter);
    settle(&mut application);
    assert_shows(&mut application, &["no such table: main.gone"]);
    let mut application = open_relation(&fixture, "plentiful");
    assert_eq!(row_count(&application), 50);
    assert_shows(&mut application, &["product 401"]);
}

#[test]
fn a_column_named_as_a_table_that_reads_files_keeps_no_table_shut() {
    let fixture = sqlite_fixture();
    let mut application = open_relation(&fixture, "archives");
    assert_eq!(row_count(&application), 1);
    assert_shows(&mut application, &["a.zip"]);
}

#[test]
fn a_full_text_table_opens() {
    let fixture = sqlite_fixture();
    let mut application = open_relation(&fixture, "pages");
    assert_shows(&mut application, &["first page"]);
}

// ── Sorts, filters and foreign keys ─────────────────────────────────────

#[test]
fn sorting_and_filtering_rewrite_the_sql() {
    let fixture = sqlite_fixture();
    let mut application = open_relation(&fixture, "products");
    type_text(&mut application, "ss");
    settle(&mut application);
    assert_eq!(cell(&application, 0, 0), "450");
    type_text(&mut application, "$f");
    settle(&mut application);
    assert_eq!(application.results.count, Loadable::Ready(150));
    assert!(application.editor.text().contains("IS NULL"));
    type_text(&mut application, "X");
    settle(&mut application);
    assert_eq!(application.results.count, Loadable::Ready(450));
}

#[test]
fn f_finds_blobs_reals_and_infinity_again() {
    let fixture = sqlite_fixture();
    for (row, column) in [(0, 1), (0, 2), (1, 1), (1, 3), (2, 2)] {
        let mut application = open_relation(&fixture, "samples");
        let shown = cell(&application, row, column);
        type_text(&mut application, &"j".repeat(row));
        type_text(&mut application, &"l".repeat(column));
        type_text(&mut application, "f");
        settle(&mut application);
        assert_eq!(row_count(&application), 1, "{shown}");
        assert_eq!(cell(&application, 0, column), shown);
    }
    let mut application = open_relation(&fixture, "samples");
    type_text(&mut application, "jllf");
    assert!(status(&application).contains("only the start"));
}

#[test]
fn the_filter_builder_offers_like() {
    let fixture = sqlite_fixture();
    let mut application = open_relation(&fixture, "products");
    type_text(&mut application, "F");
    let Some(Popup::Filters(builder)) = &application.popup else {
        panic!("no filter builder");
    };
    let operators: Vec<&str> = builder.operators.iter().map(|one| one.sql()).collect();
    assert!(operators.contains(&"LIKE") && !operators.contains(&"ILIKE"));
}

#[test]
fn a_condition_holds_one_statement_and_reads_no_file() {
    let fixture = sqlite_fixture();
    let mut application = open_relation(&fixture, "products");
    command(&mut application, "where stock > 2440");
    assert_eq!(application.results.count, Loadable::Ready(10));
    command(
        &mut application,
        "where true); SELECT * FROM sales WHERE (true",
    );
    assert!(
        status(&application).contains("one condition"),
        "{}",
        status(&application)
    );
    command(
        &mut application,
        "where name IN (SELECT name FROM fsdir('.'))",
    );
    assert_shows(&mut application, &["fsdir"]);
    assert_ne!(application.results.count, Loadable::Ready(450));
}

#[test]
fn foreign_keys_lead_there_and_back() {
    let fixture = sqlite_fixture();
    let mut application = open_relation(&fixture, "sales");
    type_text(&mut application, "lgd");
    settle(&mut application);
    assert_eq!(current(&application), "main.products");
    assert_eq!(cell(&application, 0, 0), "2");
    type_text(&mut application, "gr");
    settle(&mut application);
    assert_shows(&mut application, &["sales", "10"]);
}

// ── Values in full, and copies ──────────────────────────────────────────

#[test]
fn a_text_of_json_is_indented_in_the_popup_and_copied_as_it_is() {
    let fixture = sqlite_fixture();
    let mut application = open_relation(&fixture, "samples");
    type_text(&mut application, "$y");
    assert_eq!(
        application.take_clipboard().as_deref(),
        Some("{\"a\":[1,2]}")
    );
    type_text(&mut application, "K");
    let Some(Popup::Row { fields, .. }) = &application.popup else {
        panic!("no value popup");
    };
    assert_eq!(fields[0].value, "{\n  \"a\": [\n    1,\n    2\n  ]\n}");
}

#[test]
fn rows_copy_as_sql_sqlite_reads_and_as_markdown() {
    let fixture = sqlite_fixture();
    let mut application = open_relation(&fixture, "samples");
    command(&mut application, "copy sql");
    assert_eq!(application.take_clipboard(), None);
    assert!(status(&application).contains("only the start"));
    type_text(&mut application, " ");
    command(&mut application, "copy sql");
    let copied = application.take_clipboard().unwrap();
    assert!(
        copied.contains("VALUES (1, 0.30000000000000004, X'00FF41', 7, '{\"a\":[1,2]}')"),
        "{copied}"
    );
    run_sql(&mut application, "SELECT 1e999 AS most, 'a|b' AS note");
    command(&mut application, "copy sql");
    let copied = application.take_clipboard().unwrap();
    assert!(copied.contains("(9e999, 'a|b')"), "{copied}");
    command(&mut application, "copy markdown");
    let copied = application.take_clipboard().unwrap();
    assert!(
        copied.starts_with("| most | note |\n| ---: | --- |\n| "),
        "{copied}"
    );
    assert!(copied.ends_with("| a\\|b |\n"), "{copied}");
}

// ── The other tabs ──────────────────────────────────────────────────────

#[test]
fn the_structure_shows_the_keys_the_index_the_trigger_and_the_definition() {
    let fixture = sqlite_fixture();
    let mut application = open_relation(&fixture, "sales");
    application.set_tab(Tab::Structure);
    settle(&mut application);
    assert_shows(
        &mut application,
        &[
            "PRIMARY KEY",
            "REFERENCES products(id) ON DELETE CASCADE",
            "sales_guard",
            "CHECK (quantity > 0)",
        ],
    );
}

#[test]
fn the_summary_runs_on_request() {
    let fixture = sqlite_fixture();
    let mut application = open_relation(&fixture, "products");
    application.set_tab(Tab::Summary);
    let before = screen(&mut application);
    assert!(!before.contains("SUMMARIZE"), "SQLite has none: {before}");
    press(&mut application, KeyCode::Enter);
    settle(&mut application);
    assert_shows(&mut application, &["225.5", "product 99"]);
    let grid = application.summary.ready().expect("the summary ran");
    let last = grid.columns.last().unwrap();
    assert_eq!(last.name, "null_percentage");
    let nulls = grid.rows[3].last().unwrap().as_text().unwrap();
    assert_eq!(nulls, "33.33");
}

#[test]
fn the_chart_draws_the_rows() {
    let fixture = sqlite_fixture();
    let mut application = open_relation(&fixture, "products");
    application.set_tab(Tab::Chart);
    settle(&mut application);
    assert_shows(&mut application, &["stock"]);
}

#[test]
fn the_relations_tab_draws_the_tables_around_this_one() {
    let fixture = sqlite_fixture();
    let mut application = open_relation(&fixture, "products");
    application.set_tab(Tab::Relations);
    settle(&mut application);
    assert_shows(&mut application, &["product_id → id", "sales"]);
}

#[test]
fn explain_shows_the_plan_and_a_measures_it() {
    let fixture = sqlite_fixture();
    let mut application = open_relation(&fixture, "products");
    command(&mut application, "explain");
    assert_shows(&mut application, &["QUERY", "SCAN", "products"]);
    command(&mut application, "explain analyze");
    let Loadable::Ready(plan) = &application.plan else {
        panic!("{:?}", application.plan);
    };
    assert!(plan.analyzed);
}

// ── SQL ─────────────────────────────────────────────────────────────────

#[test]
fn written_sql_runs_and_what_writes_is_refused() {
    let fixture = sqlite_fixture();
    let before = std::fs::read(fixture.path()).unwrap();
    let mut application = open_relation(&fixture, "products");
    run_sql(&mut application, "SELECT count(*) AS total FROM sales");
    assert_eq!(cell(&application, 0, 0), "31");
    run_sql(&mut application, "SELECT 1 AS none WHERE false");
    assert_shows(&mut application, &["returned no rows"]);
    run_sql(&mut application, "DELETE FROM products");
    assert_shows(&mut application, &["attempt to write a readonly database"]);
    assert!(before == std::fs::read(fixture.path()).unwrap());
    application.focus = Focus::Results;
}
