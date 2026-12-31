//! `ddb-rs <file>`: opens the explorer on a DuckDB or SQLite file.

use std::io;
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Duration;

use anyhow::{Context, bail};
use clap::Parser;
use crossterm::clipboard::CopyToClipboard;
use crossterm::execute;
use ddb_rs::application::{Application, Settings};
use ddb_rs::core::cli::DatabaseCli;
use ddb_rs::core::engine::Engine;
use ddb_rs::duckdb::Duckdb;
use ddb_rs::sqlite::{Sqlite, is_sqlite_file};
use ratatui::DefaultTerminal;
use ratatui::crossterm::event::{self, Event, KeyEventKind};

/// Browse the tables, schema and data of a DuckDB or SQLite file, read-only.
///
/// Every query runs through the duckdb or the sqlite3 CLI with the file open read-only and
/// file system access turned off: nothing ddb-rs does can change the file.
#[derive(Debug, Parser)]
#[command(version)]
struct Arguments {
    /// The DuckDB or SQLite file to open: its first bytes say which it is.
    database: PathBuf,

    /// The duckdb CLI to run, for a DuckDB file.
    #[arg(long, env = "DDB_DUCKDB", default_value = "duckdb")]
    duckdb: PathBuf,

    /// The sqlite3 CLI to run, for a SQLite file.
    #[arg(long, env = "DDB_SQLITE", default_value = "sqlite3")]
    sqlite: PathBuf,

    /// Rows kept of the result of a query you write.
    #[arg(long, default_value_t = 1000)]
    row_limit: usize,

    /// Rows of a table or view read at a time.
    #[arg(long, default_value_t = 200)]
    page_size: usize,
}

fn main() -> ExitCode {
    match run(Arguments::parse()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("ddb-rs: {error:#}");
            ExitCode::FAILURE
        }
    }
}

fn run(arguments: Arguments) -> anyhow::Result<()> {
    if !arguments.database.is_file() {
        bail!("{} is not a file", arguments.database.display());
    }
    if arguments.row_limit == 0 || arguments.page_size == 0 {
        bail!("--row-limit and --page-size take a number above zero");
    }
    let is_sqlite = is_sqlite_file(&arguments.database)
        .with_context(|| format!("cannot read {}", arguments.database.display()))?;
    let (engine, executable): (&'static dyn Engine, _) = if is_sqlite {
        (&Sqlite, &arguments.sqlite)
    } else {
        (&Duckdb, &arguments.duckdb)
    };
    let cli = DatabaseCli::new(engine, executable, &arguments.database);
    // Read the catalog before taking over the terminal: a missing CLI, a file
    // that is no database or one another process holds open fails here, with
    // the database's own message.
    let output = cli
        .run(&engine.startup_statement(), usize::MAX)
        .with_context(|| format!("cannot open {}", arguments.database.display()))?;
    let startup = engine.read_startup(&output).map_err(anyhow::Error::msg)?;
    let settings = Settings {
        row_limit: arguments.row_limit,
        page_size: arguments.page_size,
    };
    let mut application = Application::new(cli, startup, settings);

    let mut terminal = ratatui::init();
    let result = event_loop(&mut terminal, &mut application);
    ratatui::restore();
    application.shutdown();
    result
}

fn event_loop(terminal: &mut DefaultTerminal, application: &mut Application) -> anyhow::Result<()> {
    while !application.should_quit {
        terminal.draw(|frame| ddb_rs::ui::render(frame, application))?;
        if event::poll(Duration::from_millis(50))?
            && let Event::Key(key) = event::read()?
            && key.kind == KeyEventKind::Press
        {
            application.handle_key(key);
        }
        if let Some(text) = application.take_clipboard() {
            execute!(io::stdout(), CopyToClipboard::to_clipboard_from(text))?;
        }
        application.tick();
    }
    Ok(())
}
