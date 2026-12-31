//! `dbrs <file>`: opens the explorer on a DuckDB or SQLite file.

use std::io::{self, IsTerminal};
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use anyhow::{Context, bail};
use clap::Parser;
use crossterm::clipboard::CopyToClipboard;
use crossterm::execute;
use dbrs::application::{Application, Settings};
use dbrs::core::catalog::Startup;
use dbrs::core::cli::DatabaseCli;
use dbrs::core::engine::Engine;
use dbrs::core::password::Password;
use dbrs::duckdb::{Duckdb, is_duckdb_file, is_encrypted, is_wrong_password};
use dbrs::format::printable;
use dbrs::password_prompt::{Answer, PasswordPrompt};
use dbrs::sqlite::{Sqlite, is_sqlite_file};
use ratatui::DefaultTerminal;
use ratatui::crossterm::event::{self, Event, KeyEventKind};
use ratatui::crossterm::terminal::{disable_raw_mode, enable_raw_mode};
use signal_hook::consts::{SIGINT, SIGTERM};
use signal_hook::flag;

/// Browse the tables, schema and data of a DuckDB or SQLite file, read-only.
///
/// Every query runs through the duckdb or the sqlite3 CLI with the file open read-only and
/// file system access turned off: nothing dbrs does can change the file.
#[derive(Debug, Parser)]
#[command(version)]
struct Arguments {
    /// The DuckDB or SQLite file to open: its first bytes say which it is.
    database: PathBuf,

    /// The duckdb CLI to run, for a DuckDB file.
    #[arg(long, env = "DBRS_DUCKDB", default_value = "duckdb")]
    duckdb: PathBuf,

    /// The sqlite3 CLI to run, for a SQLite file.
    #[arg(long, env = "DBRS_SQLITE", default_value = "sqlite3")]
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
            // It can quote the name and the content of the file.
            eprintln!("dbrs: {}", printable(&format!("{error:#}")));
            ExitCode::FAILURE
        }
    }
}

fn run(arguments: Arguments) -> anyhow::Result<()> {
    let stop = stop_on_signals()?;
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
    let cli =
        DatabaseCli::new(engine, executable, &arguments.database).stopped_by(Arc::clone(&stop));
    let is_known = is_sqlite || is_duckdb_file(&arguments.database)?;
    let (cli, startup) = open(cli, &stop)
        .map_err(|error| {
            // A file whose opening was stopped was not judged.
            if is_known || stop.load(Ordering::SeqCst) {
                error
            } else {
                error.context(UNKNOWN_FILE)
            }
        })
        .with_context(|| format!("cannot open {}", arguments.database.display()))?;
    let settings = Settings {
        row_limit: arguments.row_limit,
        page_size: arguments.page_size,
    };
    let mut application = Application::new(cli, startup, settings);

    let mut terminal = ratatui::init();
    let result = event_loop(&mut terminal, &mut application, &stop);
    // The queries first: the terminal may be gone.
    application.shutdown();
    ratatui::restore();
    if stop.load(Ordering::SeqCst) {
        bail!(STOPPED);
    }
    result
}

const STOPPED: &str = "stopped by a signal";

/// A flag that SIGINT and SIGTERM raise, so that dbrs ends by itself:
/// its queries, each a process of its own, would outlive it otherwise, and the
/// terminal would stay as the interface left it. A second one ends dbrs there
/// and then.
///
/// SIGHUP is left alone: it comes when the terminal closes, to the queries too,
/// and crossterm never returns from reading a terminal that is gone.
fn stop_on_signals() -> io::Result<Arc<AtomicBool>> {
    let stop = Arc::new(AtomicBool::new(false));
    for signal in [SIGINT, SIGTERM] {
        flag::register_conditional_shutdown(signal, 1, Arc::clone(&stop))?;
        flag::register(signal, Arc::clone(&stop))?;
    }
    Ok(stop)
}

/// Reads the catalog before taking over the terminal: a missing CLI, a file
/// that is no database or one another process holds open fails here, with the
/// database's own message. The password of an encrypted file is asked for first.
fn open(cli: DatabaseCli, stop: &AtomicBool) -> anyhow::Result<(DatabaseCli, Startup)> {
    let read_catalog = |cli: &DatabaseCli| -> anyhow::Result<_> {
        let result = cli.run(&cli.engine().startup_statement(), usize::MAX);
        // Whatever the CLI said: a ^C reaches it too.
        if stop.load(Ordering::SeqCst) {
            bail!(STOPPED);
        }
        Ok(result)
    };
    let checked = cli.check_version();
    if stop.load(Ordering::SeqCst) {
        bail!(STOPPED);
    }
    checked?;
    let (cli, output) = if is_encrypted(cli.database())? {
        let mut attempt = 1;
        loop {
            let unlocked = cli.clone().with_password(ask_password(stop)?);
            match read_catalog(&unlocked)? {
                Ok(output) => break (unlocked, output),
                Err(error) if is_wrong_password(&error) && attempt < PASSWORD_ATTEMPTS => {
                    attempt += 1;
                    eprintln!("This is not its password.");
                }
                Err(error) if is_wrong_password(&error) => bail!("this is not its password"),
                Err(error) => return Err(error.into()),
            }
        }
    } else {
        let output = read_catalog(&cli)??;
        (cli, output)
    };
    let startup = cli
        .engine()
        .read_startup(&output)
        .map_err(anyhow::Error::msg)?;
    Ok((cli, startup))
}

/// Said of a file that starts as neither database does.
const UNKNOWN_FILE: &str =
    "it is no DuckDB or SQLite file, or a SQLite file that is encrypted, which dbrs does not open";

/// How many times a password is asked for.
const PASSWORD_ATTEMPTS: usize = 3;

/// Asks for the password on the terminal, which shows none of what is typed.
fn ask_password(stop: &AtomicBool) -> anyhow::Result<Password> {
    if !(io::stdin().is_terminal() && io::stderr().is_terminal()) {
        bail!("it is encrypted, and its password can only be typed in a terminal");
    }
    eprint!("The file is encrypted. Password: ");
    let answer = {
        let _hidden = RawMode::enable()?;
        read_password(stop)
    };
    eprintln!();
    if stop.load(Ordering::SeqCst) {
        bail!(STOPPED);
    }
    answer?.context("no password was given")
}

/// The terminal showing nothing of what is typed, until this is dropped, by a
/// panic too.
struct RawMode;

impl RawMode {
    fn enable() -> io::Result<RawMode> {
        enable_raw_mode()?;
        Ok(RawMode)
    }
}

impl Drop for RawMode {
    fn drop(&mut self) {
        let _ = disable_raw_mode();
    }
}

/// Reads the keys up to a password, or `None` when it is given up.
fn read_password(stop: &AtomicBool) -> io::Result<Option<Password>> {
    let mut prompt = PasswordPrompt::default();
    while !stop.load(Ordering::SeqCst) {
        if event::poll(Duration::from_millis(50))?
            && let Event::Key(key) = event::read()?
            && key.kind == KeyEventKind::Press
        {
            match prompt.handle_key(key) {
                Answer::Typing => {}
                Answer::Given(password) => return Ok(Some(password)),
                Answer::Cancelled => return Ok(None),
            }
        }
    }
    Ok(None)
}

fn event_loop(
    terminal: &mut DefaultTerminal,
    application: &mut Application,
    stop: &AtomicBool,
) -> anyhow::Result<()> {
    while !application.should_quit && !stop.load(Ordering::SeqCst) {
        terminal.draw(|frame| dbrs::ui::render(frame, application))?;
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
