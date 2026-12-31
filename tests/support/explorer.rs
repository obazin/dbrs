//! The explorer driven by keys and drawn into an offscreen terminal, over a
//! fixture's database.

use std::thread;
use std::time::{Duration, Instant};

use ddb_rs::application::{Application, Focus, Settings};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use super::Fixture;

pub fn open(fixture: &Fixture, page_size: usize) -> Application {
    let cli = fixture.cli();
    let engine = cli.engine();
    let output = cli.run(&engine.startup_statement(), usize::MAX).unwrap();
    let startup = engine.read_startup(&output).unwrap();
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
pub fn open_relation(fixture: &Fixture, name: &str) -> Application {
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
pub fn settle(application: &mut Application) {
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

pub fn press(application: &mut Application, code: KeyCode) {
    application.handle_key(KeyEvent::new(code, KeyModifiers::NONE));
}

pub fn control(application: &mut Application, character: char) {
    application.handle_key(KeyEvent::new(
        KeyCode::Char(character),
        KeyModifiers::CONTROL,
    ));
}

pub fn type_text(application: &mut Application, text: &str) {
    for character in text.chars() {
        press(application, KeyCode::Char(character));
    }
}

/// Types `:text` and runs it.
pub fn command(application: &mut Application, text: &str) {
    type_text(application, ":");
    type_text(application, text);
    press(application, KeyCode::Enter);
    settle(application);
}

/// Replaces the editor's text and runs it.
pub fn run_sql(application: &mut Application, text: &str) {
    application.editor.set_text(text);
    press(application, KeyCode::F(5));
    settle(application);
}

pub fn screen(application: &mut Application) -> String {
    screen_of(application, 140, 40)
}

pub fn screen_of(application: &mut Application, width: u16, height: u16) -> String {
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

pub fn assert_shows(application: &mut Application, expected: &[&str]) {
    let screen = screen(application);
    for text in expected {
        assert!(screen.contains(text), "{text} missing:\n{screen}");
    }
}

pub fn current(application: &Application) -> String {
    application.current_relation().unwrap().name.display()
}

pub fn row_count(application: &Application) -> usize {
    application.results.grid.as_ref().unwrap().rows.len()
}

pub fn status(application: &Application) -> &str {
    &application.status.as_ref().expect("a status").text
}
