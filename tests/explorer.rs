//! The explorer end to end: keys in, a screen out, rendered into an
//! offscreen terminal over a real database.

mod support;

use std::thread;
use std::time::{Duration, Instant};

use ddb_rs::application::{
    Application, EditorMode, Focus, Loadable, Outcome, Popup, Settings, Tab,
};
use ddb_rs::core::cli::DatabaseCli;
use ddb_rs::core::engine::Engine;
use ddb_rs::duckdb::Duckdb;
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use support::{Fixture, duckdb_executable, fixture};

fn open(fixture: &Fixture, page_size: usize) -> Application {
    let cli = DatabaseCli::new(&Duckdb, duckdb_executable(), fixture.path());
    let startup = Duckdb
        .read_startup(&cli.run(&Duckdb.startup_statement(), usize::MAX).unwrap())
        .unwrap();
    let mut application = Application::new(
        cli,
        startup,
        Settings {
            row_limit: 100,
            page_size,
        },
    );
    settle(&mut application);
    application
}

/// The explorer on `main.<name>`, its rows read and the focus on them.
fn open_relation(fixture: &Fixture, name: &str) -> Application {
    let mut application = open(fixture, 200);
    press(&mut application, KeyCode::Char('/'));
    type_text(&mut application, name);
    press(&mut application, KeyCode::Enter);
    press(&mut application, KeyCode::Enter);
    application.set_filter(String::new());
    settle(&mut application);
    assert_eq!(current(&application), format!("main.{name}"));
    assert_eq!(application.focus, Focus::Results);
    application
}

/// Ticks until every query has answered and the selection has loaded.
fn settle(application: &mut Application) {
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        application.tick();
        if !application.is_unsettled() {
            break;
        }
        assert!(Instant::now() < deadline, "the explorer never settled");
        thread::sleep(Duration::from_millis(5));
    }
}

fn press(application: &mut Application, code: KeyCode) {
    application.handle_key(KeyEvent::new(code, KeyModifiers::NONE));
}

fn control(application: &mut Application, character: char) {
    application.handle_key(KeyEvent::new(
        KeyCode::Char(character),
        KeyModifiers::CONTROL,
    ));
}

fn type_text(application: &mut Application, text: &str) {
    for character in text.chars() {
        press(application, KeyCode::Char(character));
    }
}

/// Types `:text` and runs it.
fn command(application: &mut Application, text: &str) {
    type_text(application, ":");
    type_text(application, text);
    press(application, KeyCode::Enter);
    settle(application);
}

/// Replaces the editor's text and runs it.
fn run_sql(application: &mut Application, text: &str) {
    application.editor.set_text(text);
    press(application, KeyCode::F(5));
    settle(application);
}

fn screen(application: &mut Application) -> String {
    screen_of(application, 140, 40)
}

fn screen_of(application: &mut Application, width: u16, height: u16) -> String {
    let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
    terminal
        .draw(|frame| ddb_rs::ui::render(frame, application))
        .unwrap();
    let buffer = terminal.backend().buffer();
    (0..buffer.area.height)
        .map(|row| {
            (0..buffer.area.width)
                .map(|column| buffer[(column, row)].symbol().to_string())
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn assert_shows(application: &mut Application, expected: &[&str]) {
    let screen = screen(application);
    for text in expected {
        assert!(screen.contains(text), "{text} missing:\n{screen}");
    }
}

fn current(application: &Application) -> String {
    application.current_relation().unwrap().name.display()
}

fn row_count(application: &Application) -> usize {
    application.results.grid.as_ref().unwrap().rows.len()
}

fn status(application: &Application) -> &str {
    &application.status.as_ref().expect("a status").text
}

// ── The layout ──────────────────────────────────────────────────────────

#[test]
fn it_opens_on_the_first_relation_with_its_rows() {
    let fixture = fixture();
    let mut application = open(&fixture, 200);
    assert_eq!(current(&application), "archive.odd \"name\"");
    assert_shows(
        &mut application,
        &[
            "READ-ONLY",
            "explore.duckdb",
            "products",
            "two↵lines",
            "NORMAL",
        ],
    );
}

#[test]
fn the_panels_are_numbered_and_the_sql_stands_above_the_rows() {
    let fixture = fixture();
    let mut application = open_relation(&fixture, "products");
    let screen = screen(&mut application);
    let line_of = |text: &str| {
        screen
            .lines()
            .position(|line| line.contains(text))
            .unwrap_or_else(|| panic!("{text} missing:\n{screen}"))
    };
    assert!(line_of("1 Schema") < line_of("2 History"));
    assert_eq!(line_of("1 Schema"), line_of("3 SQL"));
    assert!(line_of("FROM \"main\".\"products\"") < line_of("4  Results"));
    assert!(line_of("4  Results") < line_of("product 1"));
}

#[test]
fn a_small_terminal_asks_for_more_room() {
    let fixture = fixture();
    let mut application = open(&fixture, 200);
    let screen = screen_of(&mut application, 50, 10);
    assert!(screen.contains("at least 60x16"), "{screen}");
}

#[test]
fn a_short_terminal_folds_the_side_panel_without_the_focus() {
    let fixture = fixture();
    let mut application = open(&fixture, 200);
    let folded = screen_of(&mut application, 100, 20);
    let history = folded
        .lines()
        .position(|line| line.contains("2 History"))
        .unwrap();
    assert_eq!(
        history, 15,
        "three lines above the two bottom lines: {folded}"
    );
}

#[test]
fn a_narrow_screen_keeps_every_tab_or_names_the_shown_one() {
    let fixture = fixture();
    let mut application = open_relation(&fixture, "products");
    let narrow = screen_of(&mut application, 100, 24);
    for tab in Tab::ALL {
        assert!(narrow.contains(tab.title()), "{tab:?} missing:\n{narrow}");
    }
    application.set_tab(Tab::Relations);
    let narrowest = screen_of(&mut application, 60, 16);
    assert!(narrowest.contains("‹ Relations ›"), "{narrowest}");
}

#[test]
fn a_long_message_never_covers_the_read_only_badge() {
    let fixture = fixture();
    let mut application = open_relation(&fixture, "products");
    command(&mut application, "nonsense");
    let narrow = screen_of(&mut application, 60, 16);
    assert!(narrow.contains(" READ-ONLY  no command"), "{narrow}");
    assert_shows(&mut application, &["explore.duckdb › main.products"]);
}

#[test]
fn the_sql_panel_names_the_key_that_runs_it_in_each_mode() {
    let fixture = fixture();
    let mut application = open_relation(&fixture, "products");
    type_text(&mut application, "g3ix");
    assert_shows(&mut application, &["edited: F5 runs it"]);
    press(&mut application, KeyCode::Esc);
    assert_shows(&mut application, &["edited: ⏎ runs it"]);
}

#[test]
fn plus_zooms_the_focused_panel_and_puts_the_others_back() {
    let fixture = fixture();
    let mut application = open_relation(&fixture, "products");
    press(&mut application, KeyCode::Char('+'));
    let zoomed = screen(&mut application);
    assert!(!zoomed.contains("1 Schema"), "{zoomed}");
    assert!(zoomed.contains("product 1"), "{zoomed}");
    press(&mut application, KeyCode::Char('+'));
    assert_shows(&mut application, &["1 Schema"]);
}

#[test]
fn control_w_resizes_the_panels_and_resets_them() {
    let fixture = fixture();
    let mut application = open_relation(&fixture, "products");
    screen(&mut application);
    let before = application.panels.drawn.sidebar_width;
    control(&mut application, 'w');
    type_text(&mut application, "<");
    screen(&mut application);
    assert_eq!(application.panels.drawn.sidebar_width, before + 1);
    type_text(&mut application, "5");
    control(&mut application, 'w');
    type_text(&mut application, "<");
    screen(&mut application);
    assert_eq!(application.panels.drawn.sidebar_width, before + 6);
    control(&mut application, 'w');
    type_text(&mut application, "=");
    screen(&mut application);
    assert_eq!(application.panels.drawn.sidebar_width, before);
}

#[test]
fn focus_moves_by_number_by_side_and_in_turn() {
    let fixture = fixture();
    let mut application = open(&fixture, 200);
    assert_eq!(application.focus, Focus::Schema);
    type_text(&mut application, "g4");
    assert_eq!(application.focus, Focus::Results);
    control(&mut application, 'k');
    assert_eq!(application.focus, Focus::Editor);
    control(&mut application, 'h');
    assert_eq!(application.focus, Focus::Schema);
    press(&mut application, KeyCode::Tab);
    assert_eq!(application.focus, Focus::History);
    press(&mut application, KeyCode::BackTab);
    assert_eq!(application.focus, Focus::Schema);
}

// ── The schema panel ────────────────────────────────────────────────────

#[test]
fn moving_in_the_sidebar_loads_the_relation_once_it_rests() {
    let fixture = fixture();
    let mut application = open(&fixture, 200);
    press(&mut application, KeyCode::Char('j'));
    settle(&mut application);
    assert_eq!(current(&application), "main.products");
    assert_eq!(application.results.count, Loadable::Ready(450));
    assert_shows(&mut application, &["450 rows", "product 1", "◆"]);
}

#[test]
fn the_filter_narrows_the_sidebar() {
    let fixture = fixture();
    let mut application = open(&fixture, 200);
    press(&mut application, KeyCode::Char('/'));
    type_text(&mut application, "plen");
    press(&mut application, KeyCode::Enter);
    settle(&mut application);
    assert_eq!(application.visible.len(), 1);
    assert_eq!(current(&application), "main.plentiful");
    press(&mut application, KeyCode::Esc);
    assert_eq!(application.visible.len(), 4);
}

// ── The rows ────────────────────────────────────────────────────────────

#[test]
fn the_rows_are_read_further_as_the_cursor_nears_the_end() {
    let fixture = fixture();
    let mut application = open(&fixture, 100);
    press(&mut application, KeyCode::Char('j'));
    settle(&mut application);
    press(&mut application, KeyCode::Enter);
    assert_eq!(application.focus, Focus::Results);
    assert_eq!(row_count(&application), 100);
    for _ in 0..4 {
        press(&mut application, KeyCode::Char('G'));
        settle(&mut application);
    }
    assert_eq!(row_count(&application), 450);
    assert!(application.results.exhausted);
}

#[test]
fn a_count_repeats_a_motion_and_names_a_row() {
    let fixture = fixture();
    let mut application = open_relation(&fixture, "products");
    let row = |application: &Application| application.results.grid.as_ref().unwrap().selected_row;
    type_text(&mut application, "12j");
    assert_eq!(row(&application), 12);
    type_text(&mut application, "2k");
    assert_eq!(row(&application), 10);
    type_text(&mut application, "40G");
    assert_eq!(row(&application), 39);
    type_text(&mut application, "gg");
    assert_eq!(row(&application), 0);
}

#[test]
fn sorting_cycles_up_down_and_off_and_rewrites_the_sql() {
    let fixture = fixture();
    let mut application = open_relation(&fixture, "products");
    type_text(&mut application, "2l");
    press(&mut application, KeyCode::Char('s'));
    settle(&mut application);
    assert!(
        application
            .editor
            .text()
            .contains("ORDER BY \"stock\" ASC NULLS LAST"),
        "{}",
        application.editor.text()
    );
    assert_shows(&mut application, &["stock ↑"]);
    press(&mut application, KeyCode::Char('s'));
    settle(&mut application);
    assert_shows(&mut application, &["stock ↓"]);
    let grid = application.results.grid.as_ref().unwrap();
    // Stocks run from 2001 to 2450 (`2000 + range % 700` over 1–450).
    assert_eq!(grid.rows[0][2].as_unsigned(), Some(2450));
    press(&mut application, KeyCode::Char('s'));
    settle(&mut application);
    assert!(!application.editor.text().contains("ORDER BY"));
}

#[test]
fn f_keeps_the_rows_with_the_value_and_x_shows_them_all_again() {
    let fixture = fixture();
    let mut application = open_relation(&fixture, "sales");
    type_text(&mut application, "lf");
    settle(&mut application);
    assert_eq!(application.results.count, Loadable::Ready(10));
    assert_eq!(row_count(&application), 10);
    assert!(
        application
            .editor
            .text()
            .contains("WHERE \"product_id\" = 2"),
        "{}",
        application.editor.text()
    );
    assert_shows(&mut application, &["product_id = 2"]);
    press(&mut application, KeyCode::Char('X'));
    settle(&mut application);
    assert_eq!(row_count(&application), 31);
}

#[test]
fn f_on_null_keeps_the_nulls() {
    let fixture = fixture();
    let mut application = open_relation(&fixture, "sales");
    type_text(&mut application, "Glf");
    settle(&mut application);
    assert!(application.editor.text().contains("IS NULL"));
    assert_eq!(row_count(&application), 1);
}

#[test]
fn f_on_a_nested_value_says_why_it_cannot() {
    let fixture = fixture();
    let mut application = open(&fixture, 200);
    type_text(&mut application, "g4lf");
    settle(&mut application);
    assert!(
        status(&application).contains("nested"),
        "{}",
        status(&application)
    );
    assert_eq!(row_count(&application), 1);
}

#[test]
fn the_filter_builder_adds_a_condition_on_any_column() {
    let fixture = fixture();
    let mut application = open_relation(&fixture, "sales");
    type_text(&mut application, "F");
    assert_shows(&mut application, &["Filter builder", "every row is shown"]);
    type_text(&mut application, "a");
    // The column: id, then product_id, then quantity.
    type_text(&mut application, "ll");
    press(&mut application, KeyCode::Tab);
    // The operator: =, <>, <, <=, >.
    type_text(&mut application, "llll");
    press(&mut application, KeyCode::Tab);
    type_text(&mut application, "250");
    press(&mut application, KeyCode::Enter);
    assert_shows(&mut application, &["quantity > 250"]);
    press(&mut application, KeyCode::Enter);
    settle(&mut application);
    assert!(application.popup.is_none());
    assert_eq!(row_count(&application), 5);

    type_text(&mut application, "Fx");
    press(&mut application, KeyCode::Enter);
    settle(&mut application);
    assert_eq!(row_count(&application), 31);
}

#[test]
fn filters_wrap_a_written_query_and_come_off_again() {
    let fixture = fixture();
    let mut application = open_relation(&fixture, "products");
    let written = "SELECT id, stock FROM products WHERE id < 6 -- few";
    run_sql(&mut application, written);
    assert_eq!(row_count(&application), 5);
    type_text(&mut application, "g4f");
    settle(&mut application);
    assert!(
        application.results.error.is_none(),
        "{:?}",
        application.results.error
    );
    assert_eq!(row_count(&application), 1);
    press(&mut application, KeyCode::Char('X'));
    settle(&mut application);
    assert_eq!(application.editor.text(), written);
    assert_eq!(row_count(&application), 5);
}

#[test]
fn an_edited_statement_is_not_overwritten_by_a_filter() {
    let fixture = fixture();
    let mut application = open_relation(&fixture, "products");
    application.editor.set_text("SELECT 1");
    press(&mut application, KeyCode::Char('f'));
    assert_eq!(application.editor.text(), "SELECT 1");
    assert!(
        status(&application).contains("edited"),
        "{}",
        status(&application)
    );
}

#[test]
fn a_search_goes_from_match_to_match_in_the_rows() {
    let fixture = fixture();
    let mut application = open_relation(&fixture, "products");
    let cell = |application: &Application| {
        let grid = application.results.grid.as_ref().unwrap();
        (grid.selected_row, grid.selected_column)
    };
    type_text(&mut application, "/product 19");
    press(&mut application, KeyCode::Enter);
    assert_eq!(cell(&application), (18, 1));
    press(&mut application, KeyCode::Char('n'));
    assert_eq!(cell(&application), (189, 1));
    press(&mut application, KeyCode::Char('N'));
    assert_eq!(cell(&application), (18, 1));
}

#[test]
fn columns_widen_hide_and_come_back() {
    let fixture = fixture();
    let mut application = open_relation(&fixture, "products");
    let width = |application: &Application| {
        application.results.grid.as_ref().unwrap().columns[1].shown_width()
    };
    type_text(&mut application, "l");
    let before = width(&application);
    type_text(&mut application, "3>");
    assert_eq!(width(&application), before + 3);
    type_text(&mut application, "z=");
    assert_eq!(width(&application), before);
    type_text(&mut application, "zc");
    assert!(!screen(&mut application).contains("product 1"));
    type_text(&mut application, "zo");
    assert_shows(&mut application, &["product 1"]);
}

#[test]
fn enter_opens_the_row_and_k_the_cell_in_full() {
    let fixture = fixture();
    let mut application = open(&fixture, 200);
    type_text(&mut application, "g4");
    press(&mut application, KeyCode::Enter);
    match &application.popup {
        Some(Popup::Row { fields, .. }) => {
            assert_eq!(fields[0].value, "two\nlines");
            assert!(fields[2].value.contains("\"b\": \"z\""));
        }
        other => panic!("gave {other:?}"),
    }
    assert_shows(&mut application, &["Row 1"]);
    press(&mut application, KeyCode::Esc);
    assert!(application.popup.is_none());
    type_text(&mut application, "K");
    match &application.popup {
        Some(Popup::Row { fields, .. }) => assert_eq!(fields.len(), 1),
        other => panic!("gave {other:?}"),
    }
}

// ── Copying ─────────────────────────────────────────────────────────────

#[test]
fn y_copies_the_value_then_the_row_and_copy_the_marked_rows() {
    let fixture = fixture();
    let mut application = open_relation(&fixture, "products");
    type_text(&mut application, "ly");
    assert_eq!(
        application.take_clipboard().as_deref(),
        Some("product 1"),
        "the value"
    );
    type_text(&mut application, "y");
    assert_eq!(
        application.take_clipboard().as_deref(),
        Some("1\tproduct 1\t2001\ttools\n"),
        "the row"
    );
    type_text(&mut application, " jj ");
    command(&mut application, "copy csv");
    assert_eq!(
        application.take_clipboard().as_deref(),
        Some("id,name,stock,category\n1,product 1,2001,tools\n3,product 3,2003,\n")
    );
}

// ── Foreign keys ────────────────────────────────────────────────────────

#[test]
fn gd_follows_a_foreign_key_and_control_o_comes_back() {
    let fixture = fixture();
    let mut application = open_relation(&fixture, "sales");
    type_text(&mut application, "4jlgd");
    settle(&mut application);
    assert_eq!(current(&application), "main.products");
    assert_eq!(row_count(&application), 1);
    assert!(application.editor.text().contains("WHERE \"id\" = 3"));
    control(&mut application, 'o');
    settle(&mut application);
    assert_eq!(current(&application), "main.sales");
    let grid = application.results.grid.as_ref().unwrap();
    assert_eq!((grid.selected_row, grid.selected_column), (4, 1));
    assert!(application.editor.text().contains("\"sales\""));
    type_text(&mut application, "gi");
    settle(&mut application);
    assert_eq!(current(&application), "main.products");
}

#[test]
fn gd_outside_a_foreign_key_says_so() {
    let fixture = fixture();
    let mut application = open_relation(&fixture, "sales");
    type_text(&mut application, "gd");
    assert!(
        status(&application).contains("no foreign key"),
        "{}",
        status(&application)
    );
    type_text(&mut application, "Glgd");
    assert!(
        status(&application).contains("NULL"),
        "{}",
        status(&application)
    );
    assert_eq!(current(&application), "main.sales");
}

#[test]
fn gr_lists_the_rows_that_reference_this_one_with_their_count() {
    let fixture = fixture();
    let mut application = open_relation(&fixture, "products");
    type_text(&mut application, "gr");
    settle(&mut application);
    assert_shows(&mut application, &["main.sales", "product_id", "10 rows"]);
    press(&mut application, KeyCode::Enter);
    settle(&mut application);
    assert_eq!(current(&application), "main.sales");
    assert_eq!(row_count(&application), 10);
}

#[test]
fn the_relations_tab_draws_the_tables_around_this_one() {
    let fixture = fixture();
    let mut application = open_relation(&fixture, "products");
    application.set_tab(Tab::Relations);
    assert_shows(
        &mut application,
        &["references ◀ this table ◀ referenced by", "product_id → id"],
    );
    press(&mut application, KeyCode::Char('l'));
    press(&mut application, KeyCode::Enter);
    settle(&mut application);
    assert_eq!(current(&application), "main.sales");
    assert_eq!(application.tab, Tab::Relations);
}

// ── The other tabs ──────────────────────────────────────────────────────

#[test]
fn the_structure_tab_shows_columns_constraints_indexes_and_the_definition() {
    let fixture = fixture();
    let mut application = open_relation(&fixture, "products");
    press(&mut application, KeyCode::Char(']'));
    assert_eq!(application.tab, Tab::Structure);
    assert_shows(
        &mut application,
        &[
            "stock",
            "not null",
            "'none'",
            "products_stock",
            "primary key",
            "CREATE TABLE products",
            "what the shop sells",
        ],
    );
}

#[test]
fn the_summary_runs_on_request() {
    let fixture = fixture();
    let mut application = open_relation(&fixture, "products");
    type_text(&mut application, "]]");
    assert_eq!(application.tab, Tab::Summary);
    assert_eq!(application.summary, Loadable::Idle);
    assert_shows(&mut application, &["SUMMARIZE main.products"]);
    press(&mut application, KeyCode::Enter);
    settle(&mut application);
    let grid = application.summary.ready().expect("the summary ran");
    assert_eq!(grid.rows.len(), 4);
    assert!(
        grid.columns
            .iter()
            .any(|column| column.name == "approx_unique")
    );
}

#[test]
fn the_chart_tab_draws_the_rows_and_its_form_changes_the_columns() {
    let fixture = fixture();
    let mut application = open_relation(&fixture, "products");
    run_sql(
        &mut application,
        "SELECT 'pens' AS kind, 10 AS sold, 99 AS stock UNION ALL SELECT 'inks', 40, 11 ORDER BY sold",
    );
    application.set_tab(Tab::Chart);
    assert_shows(&mut application, &["pens", "inks", "█", "40"]);
    type_text(&mut application, "g4c");
    assert_shows(&mut application, &["Chart", "bars", "sold"]);
    // The type, the labels, then the values: sold, then stock.
    press(&mut application, KeyCode::Tab);
    press(&mut application, KeyCode::Tab);
    type_text(&mut application, "l");
    press(&mut application, KeyCode::Enter);
    assert_shows(&mut application, &["stock by kind", "99"]);
}

#[test]
fn explain_shows_the_plan_and_analyze_measures_it() {
    let fixture = fixture();
    let mut application = open_relation(&fixture, "products");
    command(&mut application, "explain");
    assert_eq!(application.tab, Tab::Explain);
    let plan = application.plan.ready().expect("a plan");
    assert!(!plan.analyzed);
    assert_shows(&mut application, &["SCAN", "products"]);
    command(&mut application, "explain analyze");
    let plan = application.plan.ready().expect("a measured plan");
    assert!(plan.analyzed);
    assert_shows(&mut application, &["own", "below"]);
}

// ── The SQL panel ───────────────────────────────────────────────────────

#[test]
fn the_sql_panel_runs_its_text_and_refuses_writes() {
    let fixture = fixture();
    let mut application = open_relation(&fixture, "products");
    run_sql(&mut application, "SELECT id FROM products");
    assert_eq!(row_count(&application), 100);
    assert!(application.results.truncated);
    assert_shows(&mut application, &["stopped at 100 rows"]);

    run_sql(&mut application, "DELETE FROM products");
    let error = application.results.error.clone().expect("refused");
    assert!(error.contains("read-only"), "{error}");
    assert_shows(&mut application, &["DuckDB refused this"]);
}

#[test]
fn the_editor_has_a_normal_and_an_insert_mode() {
    let fixture = fixture();
    let mut application = open(&fixture, 200);
    application.editor.set_text("SELECT one two\nFROM x");
    type_text(&mut application, "g3");
    assert_eq!(application.editor.mode, EditorMode::Normal);
    type_text(&mut application, "wdw");
    assert_eq!(application.editor.text(), "SELECT two\nFROM x");
    type_text(&mut application, "jdd");
    assert_eq!(application.editor.text(), "SELECT two");
    type_text(&mut application, "u");
    assert_eq!(application.editor.text(), "SELECT two\nFROM x");
    type_text(&mut application, "ggA, q");
    assert_eq!(application.editor.mode, EditorMode::Insert);
    assert!(!application.should_quit, "q is text in insert mode");
    assert_shows(&mut application, &["INSERT"]);
    press(&mut application, KeyCode::Esc);
    assert_eq!(application.editor.text(), "SELECT two, q\nFROM x");
    press(&mut application, KeyCode::Char('q'));
    assert!(application.should_quit);
}

#[test]
fn enter_in_normal_mode_runs_and_the_history_keeps_the_statement() {
    let fixture = fixture();
    let mut application = open_relation(&fixture, "products");
    application.editor.set_text("SELECT 41 + 1 AS answer");
    type_text(&mut application, "g3");
    press(&mut application, KeyCode::Enter);
    settle(&mut application);
    assert_shows(&mut application, &["answer", "42"]);

    application.editor.set_text("SELECT 'never run'");
    type_text(&mut application, "g1k");
    settle(&mut application);
    assert!(
        application.editor.text().contains("archive"),
        "the relation's own SQL replaced the draft"
    );
    let kept: Vec<&str> = application
        .history
        .entries
        .iter()
        .map(|entry| entry.sql.as_str())
        .collect();
    assert_eq!(kept, ["SELECT 'never run'", "SELECT 41 + 1 AS answer"]);

    type_text(&mut application, "g2j");
    press(&mut application, KeyCode::Enter);
    assert_eq!(application.editor.text(), "SELECT 41 + 1 AS answer");
    assert_eq!(application.focus, Focus::Editor);
}

// ── The command line ────────────────────────────────────────────────────

#[test]
fn where_filters_the_rows_by_a_written_condition() {
    let fixture = fixture();
    let mut application = open_relation(&fixture, "products");
    command(&mut application, "where stock > 2440 AND id % 2 = 0");
    assert_eq!(row_count(&application), 5);
    assert!(
        application
            .editor
            .text()
            .contains("stock > 2440 AND id % 2 = 0")
    );
}

#[test]
fn the_command_line_completes_recalls_and_refuses_what_it_does_not_know() {
    let fixture = fixture();
    let mut application = open_relation(&fixture, "products");
    type_text(&mut application, ":expl");
    press(&mut application, KeyCode::Tab);
    assert_shows(&mut application, &[":explain", "COMMAND"]);
    press(&mut application, KeyCode::Esc);
    command(&mut application, "nonsense");
    assert!(
        status(&application).contains("nonsense"),
        "{}",
        status(&application)
    );
    type_text(&mut application, ":");
    press(&mut application, KeyCode::Up);
    assert_shows(&mut application, &[":nonsense"]);
    press(&mut application, KeyCode::Esc);
    command(&mut application, "q");
    assert!(application.should_quit);
}

#[test]
fn the_help_lists_the_keys_and_the_commands() {
    let fixture = fixture();
    let mut application = open(&fixture, 200);
    type_text(&mut application, "?");
    assert_shows(&mut application, &["Everywhere", "zoom"]);
    type_text(&mut application, "G");
    assert_shows(&mut application, &[":explain"]);
    press(&mut application, KeyCode::Esc);
    assert!(application.popup.is_none());
}

// ── What goes wrong ─────────────────────────────────────────────────────

#[test]
fn a_chart_form_needs_a_column_of_numbers() {
    let fixture = fixture();
    let mut application = open_relation(&fixture, "products");
    run_sql(&mut application, "SELECT id, name FROM products LIMIT 5");
    application.focus = Focus::Results;
    application.set_tab(Tab::Chart);
    type_text(&mut application, "c");
    press(&mut application, KeyCode::Enter);
    command(&mut application, "where id < 0");
    type_text(&mut application, "cjjl");
    assert_eq!(application.popup, None);
    assert!(status(&application).contains("no column"));
}

#[test]
fn a_cancelled_sort_never_mixes_rows_of_two_statements() {
    let fixture = fixture();
    let mut application = open_relation(&fixture, "products");
    type_text(&mut application, "ss");
    press(&mut application, KeyCode::Esc);
    assert_shows(&mut application, &["cancelled", "r reads the rows"]);
    type_text(&mut application, "G");
    settle(&mut application);
    assert_eq!(row_count(&application), 200);
    application.set_tab(Tab::Chart);
    type_text(&mut application, "r");
    settle(&mut application);
    let grid = application.results.grid.as_ref().unwrap();
    assert_eq!(grid.rows[0][0].as_unsigned(), Some(450));
}

#[test]
fn a_refused_filter_never_mixes_rows_of_two_statements() {
    let fixture = fixture();
    let mut application = open_relation(&fixture, "products");
    command(&mut application, "where nope = 1");
    assert_shows(&mut application, &["DuckDB refused this"]);
    type_text(&mut application, "G");
    assert!(!application.is_unsettled(), "it asked for more rows");
    type_text(&mut application, "X");
    settle(&mut application);
    assert_eq!(row_count(&application), 200);
    assert_eq!(application.results.error, None);
}

#[test]
fn the_pages_of_a_sort_with_ties_have_each_row_once() {
    let fixture = fixture();
    let mut application = open(&fixture, 50);
    command(&mut application, "history");
    type_text(&mut application, "g1/products");
    press(&mut application, KeyCode::Enter);
    press(&mut application, KeyCode::Enter);
    settle(&mut application);
    type_text(&mut application, "$s");
    settle(&mut application);
    while !application.results.exhausted {
        type_text(&mut application, "G");
        settle(&mut application);
    }
    let grid = application.results.grid.as_ref().unwrap();
    let identifiers: std::collections::BTreeSet<_> =
        grid.rows.iter().map(|row| row[0].as_unsigned()).collect();
    assert_eq!((grid.rows.len(), identifiers.len()), (450, 450));
}

#[test]
fn a_view_sorts_too() {
    let fixture = fixture();
    let mut application = open_relation(&fixture, "plentiful");
    type_text(&mut application, "s");
    settle(&mut application);
    assert_eq!(application.results.error, None);
    assert_eq!(application.browse().unwrap().sorts.len(), 1);
}

#[test]
fn a_second_statement_is_refused_in_a_condition_and_in_a_plan() {
    let fixture = fixture();
    let mut application = open_relation(&fixture, "products");
    command(
        &mut application,
        "where true); SELECT * FROM products WHERE (true",
    );
    assert!(application.browse().unwrap().is_whole());
    assert!(status(&application).contains("one condition"));
    application.editor.set_text("SELECT 1; SELECT 2");
    command(&mut application, "explain");
    assert!(matches!(application.plan, Loadable::Idle));
    assert!(status(&application).contains("one statement"));
}

#[test]
fn f_finds_the_row_of_a_single_precision_value() {
    let fixture = fixture();
    let mut application = open_relation(&fixture, "products");
    run_sql(
        &mut application,
        "SELECT unnest([0.7, 0.1])::FLOAT AS ratio",
    );
    application.focus = Focus::Results;
    type_text(&mut application, "f");
    settle(&mut application);
    assert_eq!(row_count(&application), 1);
}

#[test]
fn f_refuses_a_value_the_cli_cannot_be_given() {
    let fixture = fixture();
    let mut application = open_relation(&fixture, "products");
    for value in ["'a' || chr(0)", "repeat('a', 100000)"] {
        run_sql(&mut application, &format!("SELECT {value} AS value"));
        application.focus = Focus::Results;
        type_text(&mut application, "f");
        settle(&mut application);
        assert!(application.browse().unwrap().is_whole(), "{value}");
        assert!(status(&application).contains(":where"), "{value}");
    }
}

#[test]
fn leaving_a_running_query_says_so_in_the_history() {
    let fixture = fixture();
    let mut application = open_relation(&fixture, "products");
    application
        .editor
        .set_text("SELECT count(*) FROM range(100000000000)");
    press(&mut application, KeyCode::F(5));
    control(&mut application, 'o');
    let outcome = &application.history.entries[0].outcome;
    assert!(matches!(outcome, Outcome::Cancelled), "{outcome:?}");
}

#[test]
fn a_copy_too_large_for_a_terminal_is_refused() {
    let fixture = fixture();
    let mut application = open_relation(&fixture, "products");
    run_sql(&mut application, "SELECT repeat('a', 2000000) AS value");
    application.focus = Focus::Results;
    type_text(&mut application, "y");
    assert_eq!(application.take_clipboard(), None);
    assert!(status(&application).contains("too large"));
}

#[test]
fn the_keys_leave_the_rows_a_failed_statement_hides() {
    let fixture = fixture();
    let mut application = open_relation(&fixture, "products");
    command(&mut application, "where nope = 1");
    let conditions = application.browse().unwrap().conditions.len();
    for keys in ["y", "yy", "f", "K", "gr", "s"] {
        type_text(&mut application, keys);
        settle(&mut application);
        assert_eq!(application.take_clipboard(), None, "{keys}");
        assert_eq!(application.popup, None, "{keys}");
    }
    press(&mut application, KeyCode::Enter);
    assert_eq!(application.popup, None);
    command(&mut application, "copy csv");
    assert_eq!(application.take_clipboard(), None);
    let browse = application.browse().unwrap();
    assert_eq!(
        (browse.conditions.len(), browse.sorts.len()),
        (conditions, 0)
    );
}

#[test]
fn accepting_an_unchanged_condition_keeps_its_value() {
    let fixture = fixture();
    let mut application = open_relation(&fixture, "products");
    run_sql(
        &mut application,
        "SELECT unnest([0.7, 0.1])::FLOAT AS ratio",
    );
    application.focus = Focus::Results;
    type_text(&mut application, "f");
    settle(&mut application);
    type_text(&mut application, "Fe");
    press(&mut application, KeyCode::Enter);
    press(&mut application, KeyCode::Enter);
    settle(&mut application);
    assert_eq!(row_count(&application), 1);
}

#[test]
fn a_query_replaced_while_it_runs_is_cancelled_in_the_history() {
    let fixture = fixture();
    let long = "SELECT count(*) AS total FROM range(100000000000)";
    for replaced_by in ["schema", "filter"] {
        let mut application = open_relation(&fixture, "products");
        application.editor.set_text(long);
        press(&mut application, KeyCode::F(5));
        if replaced_by == "schema" {
            type_text(&mut application, "g1k");
            settle(&mut application);
        } else {
            type_text(&mut application, ":where total < 0");
            press(&mut application, KeyCode::Enter);
        }
        let outcome = &application.history.entries[0].outcome;
        assert!(
            matches!(outcome, Outcome::Cancelled),
            "{replaced_by}: {outcome:?}"
        );
    }
}
