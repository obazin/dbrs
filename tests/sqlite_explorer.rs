//! The explorer end to end on a SQLite file: what `tests/explorer.rs` checks
//! on DuckDB wherever the engines differ, and what only SQLite has.

mod support;

use dbrs::application::{Focus, Loadable, Popup, Tab};
use ratatui::crossterm::event::KeyCode;
use support::explorer::*;
use support::{empty_sqlite_fixture, sqlite_fixture};

fn cell(application: &dbrs::application::Application, row: usize, column: usize) -> String {
    let grid = application.results.grid.as_ref().unwrap();
    dbrs::format::cell_line(&grid.rows[row][column])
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

// ── What a file could hide ──────────────────────────────────────────────

/// Names that differ by what is not drawn are told apart wherever they show.
#[test]
fn names_that_look_alike_are_told_apart() {
    let fixture = empty_sqlite_fixture();
    fixture.write(
        "CREATE TABLE orders(id INTEGER PRIMARY KEY); \
         CREATE TABLE \"orders\u{200B}\"(\"id\u{2060}\" INTEGER PRIMARY KEY, \"at \" REFERENCES orders); \
         INSERT INTO \"orders\u{200B}\" VALUES (7, NULL)",
    );
    for typed in ["orders\u{200B}", "orders·"] {
        let mut application = open(&fixture, 200);
        press(&mut application, KeyCode::Char('/'));
        type_text(&mut application, typed);
        press(&mut application, KeyCode::Enter);
        settle(&mut application);
        assert_eq!(current(&application), "main.orders·", "{typed:?}");
    }
    let mut application = open(&fixture, 200);
    press(&mut application, KeyCode::Char('/'));
    type_text(&mut application, "orders\u{200B}");
    press(&mut application, KeyCode::Enter);
    settle(&mut application);
    assert_shows(
        &mut application,
        &["▦ orders·", "main.orders·", "id·", "at␣"],
    );
    application.set_tab(Tab::Structure);
    settle(&mut application);
    assert_shows(&mut application, &["id·", "at␣", "\"orders·\"("]);
    application.set_tab(Tab::Relations);
    settle(&mut application);
    assert_shows(&mut application, &["main.orders·", "at␣ → id"]);
}

fn crowded_fixture() -> support::Fixture {
    let fixture = empty_sqlite_fixture();
    let checks: String = (0..60)
        .map(|index| format!("c{index} INTEGER CHECK (c{index} <> {index}),\n"))
        .collect();
    let triggers: String = (0..30)
        .map(|index| {
            format!(
                "CREATE TRIGGER watch{index} AFTER INSERT ON crowded BEGIN SELECT 'fired {index}'; END;"
            )
        })
        .collect();
    fixture.write(&format!(
        "CREATE TABLE crowded(id INTEGER PRIMARY KEY,\n{checks}last TEXT DEFAULT 'the very end'); {triggers}"
    ));
    fixture
}

/// What has no room says so, and `K` opens all of it.
#[test]
fn a_crowded_structure_says_what_it_leaves_out() {
    let fixture = crowded_fixture();
    let mut application = open_relation(&fixture, "crowded");
    application.set_tab(Tab::Structure);
    settle(&mut application);
    let before = screen(&mut application);
    assert!(
        !before.contains("watch29"),
        "there is room for all: {before}"
    );
    assert_shows(&mut application, &["more: K", "more lines: K"]);
    press(&mut application, KeyCode::Char('K'));
    assert_shows(&mut application, &["PRIMARY KEY(id)", "watch0"]);
    let mut seen = String::new();
    for _ in 0..20 {
        seen.push_str(&screen(&mut application));
        control(&mut application, 'd');
    }
    press(&mut application, KeyCode::Char('G'));
    seen.push_str(&screen(&mut application));
    for index in 0..30 {
        assert!(seen.contains(&format!("fired {index}'")), "trigger {index}");
    }
    assert!(seen.contains("the very end"));
}

/// A text of more lines than a `u16` counts is read to its end.
#[test]
fn a_very_long_text_opens_to_its_end() {
    let fixture = empty_sqlite_fixture();
    fixture.write("CREATE TABLE pages(note TEXT); INSERT INTO pages VALUES (replace(printf('%070000d', 0), '0', char(10)) || 'the end')");
    let mut application = open_relation(&fixture, "pages");
    press(&mut application, KeyCode::Char('K'));
    screen(&mut application);
    press(&mut application, KeyCode::Char('G'));
    assert_shows(&mut application, &["the end", "of 70,001"]);
}

/// A copy is what is stored, so it says when that is more than shows.
#[test]
fn a_copy_that_hides_characters_says_so() {
    let fixture = empty_sqlite_fixture();
    fixture.write(
        "CREATE TABLE notes(id INTEGER PRIMARY KEY, note TEXT); \
         INSERT INTO notes(note) VALUES ('plain' || char(9, 13, 10) || 'text'), ('ls' || char(27) || '[2K'), \
         ('pay' || char(8203) || 'pal'), ('a' || char(13) || 'b')",
    );
    let mut application = open_relation(&fixture, "notes");
    press(&mut application, KeyCode::Char('l'));
    for (copied, hides) in [
        ("plain\t\r\ntext", false),
        ("ls\u{1b}[2K", true),
        ("pay\u{200B}pal", true),
        ("a\rb", true),
    ] {
        press(&mut application, KeyCode::Char('y'));
        assert_eq!(application.take_clipboard().as_deref(), Some(copied));
        assert_eq!(
            status(&application).contains("hidden characters"),
            hides,
            "{copied:?}"
        );
        press(&mut application, KeyCode::Char('j'));
    }
}

/// Characters that are not drawn mark the values, the charts, the summary and
/// the errors too.
#[test]
fn nothing_hidden_goes_unmarked_past_the_names() {
    let fixture = empty_sqlite_fixture();
    fixture.write(
        "CREATE TABLE notes(\"na\u{200B}me\" TEXT, \"va\u{200B}lue\" INTEGER); \
         INSERT INTO notes VALUES ('pay\u{200B}pal', 3)",
    );
    let mut application = open_relation(&fixture, "notes");
    assert_shows(&mut application, &["pay·pal"]);
    application.set_tab(Tab::Chart);
    settle(&mut application);
    assert_shows(&mut application, &["va·lue by na·me"]);
    application.set_tab(Tab::Summary);
    press(&mut application, KeyCode::Enter);
    settle(&mut application);
    assert_shows(&mut application, &["na·me", "va·lue"]);
    application.set_tab(Tab::Results);
    run_sql(&mut application, "SELECT * FROM \"no\u{200B}pe\"");
    assert!(
        status(&application).contains("no·pe"),
        "{}",
        status(&application)
    );
}

/// What was copied from a value is found again, and so is what shows of it.
#[test]
fn a_search_finds_a_value_as_stored_or_as_shown() {
    let fixture = empty_sqlite_fixture();
    fixture.write(
        "CREATE TABLE notes(id INTEGER PRIMARY KEY, note TEXT); \
         INSERT INTO notes(note) VALUES ('first'), ('pay\u{200B}pal')",
    );
    for typed in ["pay\u{200B}pal", "pay·pal"] {
        let mut application = open_relation(&fixture, "notes");
        press(&mut application, KeyCode::Char('/'));
        type_text(&mut application, typed);
        press(&mut application, KeyCode::Enter);
        let grid = application.results.grid.as_ref().unwrap();
        assert_eq!(grid.selected_row, 1, "{typed:?}");
    }
}

/// Two columns told apart by a space are so in what names them.
#[test]
fn a_structure_marks_unusual_spaces_and_keeps_the_others() {
    let fixture = empty_sqlite_fixture();
    fixture.write(
        "CREATE TABLE lines(\"order\u{A0}id\" INTEGER, \"order id\" TEXT, note TEXT DEFAULT 'a  b', \
         UNIQUE(\"order\u{A0}id\"))",
    );
    let mut application = open_relation(&fixture, "lines");
    application.set_tab(Tab::Structure);
    settle(&mut application);
    let expected = ["UNIQUE(order␣id)", "\"order␣id\" INTEGER", "  'a  b'  "];
    assert_shows(&mut application, &expected);
    press(&mut application, KeyCode::Char('K'));
    assert_shows(
        &mut application,
        &["UNIQUE(order␣id)", "\"order␣id\" INTEGER"],
    );
}

/// What starts with `start` on the first line of `screen` that has it.
fn word<'screen>(screen: &'screen str, start: &str) -> &'screen str {
    let from = screen
        .find(start)
        .map_or("", |position| &screen[position..]);
    let end = from.find([' ', '│', '\n']).unwrap_or(from.len());
    &from[..end]
}

/// At any width, a text of the columns is whole or ends with `…`, and what has
/// no room is counted.
#[test]
fn a_narrow_structure_cuts_nothing_without_a_sign() {
    let fixture = empty_sqlite_fixture();
    let (name, number) = (
        "name_of_a_column_that_is_rather_long",
        "1234567890123456789",
    );
    let columns: String = (1..60).map(|index| format!(", c{index} INTEGER")).collect();
    let indexes: String = (1..10)
        .map(|index| format!("CREATE INDEX index{index} ON wide(c{index});"))
        .collect();
    fixture.write(&format!(
        "CREATE TABLE wide({name} UNSIGNED_BIG_INTEGER DEFAULT {number}{columns}); {indexes}"
    ));
    let mut application = open_relation(&fixture, "wide");
    application.set_tab(Tab::Structure);
    settle(&mut application);
    for width in 60..=150 {
        for height in [16, 24, 40] {
            let screen = screen_of(&mut application, width, height);
            let (columns, _) = screen.split_once(" definition ").expect("a definition");
            assert!(columns.contains(" nam"), "{width}x{height}:\n{screen}");
            for (start, whole) in [
                ("name_", name),
                ("unsi", "unsigned_big_integer"),
                ("1234", number),
            ] {
                let shown = word(columns, start);
                assert!(
                    shown == whole || shown.ends_with('…') || shown.is_empty(),
                    "{width}x{height}: {shown}\n{screen}"
                );
            }
            assert!(
                screen.contains("of 60 columns"),
                "{width}x{height}:\n{screen}"
            );
            assert!(
                screen.contains("more: K") || screen.contains("index9"),
                "{width}x{height}:\n{screen}"
            );
        }
    }
}

#[test]
fn a_long_title_says_that_it_is_cut() {
    let fixture = empty_sqlite_fixture();
    let name = format!("{}_staging", "a".repeat(70));
    fixture.write(&format!("CREATE TABLE {name}(id INTEGER PRIMARY KEY)"));
    let mut application = open_relation(&fixture, &name);
    let titled = |application: &mut dbrs::application::Application, title: &str| {
        let screen = screen_of(application, 80, 24);
        let line = screen
            .lines()
            .find(|line| line.contains(title))
            .unwrap_or_default();
        assert!(line.contains('…'), "{title}:\n{screen}");
    };
    titled(&mut application, "3 SQL");
    application.set_tab(Tab::Relations);
    settle(&mut application);
    titled(&mut application, "no foreign keys");
    application.set_tab(Tab::Structure);
    press(&mut application, KeyCode::Char('K'));
    titled(&mut application, "Structure · main.");
}

/// A definition of characters without width is drawn about as fast as any.
#[test]
fn a_hostile_definition_does_not_freeze_the_screen() {
    let fixture = empty_sqlite_fixture();
    let comment = "\u{301}".repeat(60_000);
    fixture.write(&format!("CREATE TABLE slow(a INTEGER /*{comment}*/)"));
    let mut application = open_relation(&fixture, "slow");
    application.set_tab(Tab::Structure);
    settle(&mut application);
    let started = std::time::Instant::now();
    screen(&mut application);
    let elapsed = started.elapsed();
    assert!(elapsed.as_secs() < 5, "{elapsed:?}");
}

/// The next rows may load as the copy is made: the warning outlives them.
#[test]
fn a_copy_s_warning_stays_until_the_next_key() {
    let fixture = empty_sqlite_fixture();
    fixture.write(
        "CREATE TABLE notes(note TEXT); \
         INSERT INTO notes SELECT 'pay' || char(8203) || 'pal' FROM generate_series(1, 1000)",
    );
    let mut application = open_relation(&fixture, "notes");
    for _ in 0..190 {
        press(&mut application, KeyCode::Char('j'));
    }
    press(&mut application, KeyCode::Char('y'));
    assert!(application.any_running(), "the next rows are loading");
    assert_shows(&mut application, &["copied with hidden characters"]);
    settle(&mut application);
    assert_eq!(row_count(&application), 400);
    assert_shows(&mut application, &["copied with hidden characters"]);
    press(&mut application, KeyCode::Char('k'));
    assert!(!screen(&mut application).contains("copied with"));
}
