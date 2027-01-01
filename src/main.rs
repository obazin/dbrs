//! `dbrs <file>`: opens the explorer on a DuckDB or SQLite file.

use std::io::{self, IsTerminal, Write};
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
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
use dbrs::password_prompt::{Answer, LONGEST_PASSWORD, PasswordPrompt};
use dbrs::sqlite::{Sqlite, is_sqlite_file};
use ratatui::DefaultTerminal;
use ratatui::crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use ratatui::crossterm::terminal::{disable_raw_mode, enable_raw_mode};
use signal_hook::consts::{SIGHUP, SIGINT, SIGTERM};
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
            let message = printable(&format!("{error:#}"));
            // The terminal may be gone.
            let _ = writeln!(io::stderr(), "dbrs: {message}");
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
    let (cli, startup, hidden) = open(cli, &stop)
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

    if !io::stdout().is_terminal() {
        bail!("it needs a terminal to show the explorer on");
    }
    let mut terminal = ratatui::try_init().context("it cannot use this terminal")?;
    // From here on, `restore` is what leaves raw mode.
    std::mem::forget(hidden);
    let result = event_loop(&mut terminal, &mut application, &stop);
    // The queries first: the terminal may be gone.
    application.shutdown();
    let _ = ratatui::try_restore();
    if stop.load(Ordering::SeqCst) {
        bail!(STOPPED);
    }
    result
}

const STOPPED: &str = "stopped by a signal";

/// A flag that SIGINT, SIGTERM and SIGHUP raise, so that dbrs ends by itself:
/// its queries, each a process of its own, would outlive it otherwise, and the
/// terminal would stay as the interface left it. A second one ends dbrs there
/// and then.
fn stop_on_signals() -> io::Result<Arc<AtomicBool>> {
    let stop = Arc::new(AtomicBool::new(false));
    for signal in [SIGINT, SIGTERM, SIGHUP] {
        flag::register_conditional_shutdown(signal, 1, Arc::clone(&stop))?;
        flag::register(signal, Arc::clone(&stop))?;
    }
    let hung_up = Arc::new(AtomicBool::new(false));
    flag::register(SIGHUP, Arc::clone(&hung_up))?;
    thread::spawn(move || end_after(&hung_up));
    Ok(stop)
}

/// Ends dbrs when it has not ended by itself a second after `hung_up`: crossterm
/// never returns from reading a terminal that is closed, which sends the signal
/// to the queries too.
fn end_after(hung_up: &AtomicBool) {
    while !hung_up.load(Ordering::SeqCst) {
        thread::sleep(Duration::from_millis(100));
    }
    thread::sleep(Duration::from_secs(1));
    std::process::exit(1);
}

/// Reads the catalog before taking over the terminal: a missing CLI, a file
/// that is no database or one another process holds open fails here, with the
/// database's own message. The password of an encrypted file is asked for first,
/// and the terminal then shows nothing of what is typed until the interface
/// takes it over.
fn open(
    cli: DatabaseCli,
    stop: &AtomicBool,
) -> anyhow::Result<(DatabaseCli, Startup, Option<RawMode>)> {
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
    let (cli, output, hidden) = if is_encrypted(cli.database())? {
        if !(io::stdin().is_terminal() && io::stderr().is_terminal()) {
            bail!("it is encrypted, and its password can only be typed in a terminal");
        }
        let hidden = RawMode::enable()?;
        let mut attempt = 1;
        loop {
            let unlocked = cli.clone().with_password(ask_password(&hidden, stop)?);
            match without_keys(stop, || read_catalog(&unlocked))? {
                Ok(output) => break (unlocked, output, Some(hidden)),
                Err(error) if is_wrong_password(&error) && attempt < PASSWORD_ATTEMPTS => {
                    attempt += 1;
                    hidden.say("This is not its password.");
                }
                Err(error) if is_wrong_password(&error) => bail!("this is not its password"),
                Err(error) => return Err(error.into()),
            }
        }
    } else {
        let output = read_catalog(&cli)??;
        (cli, output, None)
    };
    let startup = cli
        .engine()
        .read_startup(&output)
        .map_err(anyhow::Error::msg)?;
    Ok((cli, startup, hidden))
}

/// Said of a file that starts as neither database does.
const UNKNOWN_FILE: &str =
    "it is no DuckDB or SQLite file, or a SQLite file that is encrypted, which dbrs does not open";

/// How many times a password is asked for.
const PASSWORD_ATTEMPTS: usize = 3;

/// The terminal showing nothing of what is typed, until this is dropped, by a
/// panic too. A ^C is then a key, and no signal.
struct RawMode;

impl RawMode {
    fn enable() -> io::Result<RawMode> {
        enable_raw_mode()?;
        Ok(RawMode)
    }

    /// A line of its own: raw mode leaves the cursor in its column.
    fn say(&self, text: &str) {
        eprint!("{text}\r\n");
    }
}

impl Drop for RawMode {
    fn drop(&mut self) {
        let _ = disable_raw_mode();
    }
}

/// Asks for the password on the terminal, which `hidden` keeps from showing
/// what is typed.
fn ask_password(hidden: &RawMode, stop: &AtomicBool) -> anyhow::Result<Password> {
    let mut prompt = PasswordPrompt::default();
    eprint!("{PASSWORD_QUESTION}");
    while !stop.load(Ordering::SeqCst) {
        let Some(key) = next_key(Duration::from_millis(50))? else {
            continue;
        };
        match prompt.handle_key(key) {
            Answer::Typing => {}
            Answer::Given(password) => {
                hidden.say("");
                return Ok(password);
            }
            Answer::TooLong => {
                hidden.say("");
                hidden.say(&format!(
                    "dbrs takes a password of up to {LONGEST_PASSWORD} characters."
                ));
                eprint!("{PASSWORD_QUESTION}");
            }
            Answer::Cancelled => {
                hidden.say("");
                bail!("no password was given");
            }
        }
    }
    hidden.say("");
    bail!(STOPPED);
}

const PASSWORD_QUESTION: &str = "The file is encrypted. Password: ";

/// Does `work` while the keys typed are dropped, but for a ^C, which stops it.
fn without_keys<T>(stop: &AtomicBool, work: impl FnOnce() -> T) -> T {
    /// Raises its flag when it is dropped, by a panic too.
    struct Done<'a>(&'a AtomicBool);
    impl Drop for Done<'_> {
        fn drop(&mut self) {
            self.0.store(true, Ordering::SeqCst);
        }
    }

    let done = AtomicBool::new(false);
    thread::scope(|scope| {
        scope.spawn(|| {
            while !done.load(Ordering::SeqCst) {
                match next_key(Duration::from_millis(10)) {
                    Ok(Some(key)) if is_control_c(key) => stop.store(true, Ordering::SeqCst),
                    Ok(_) => {}
                    Err(_) => break,
                }
            }
        });
        let _done = Done(&done);
        work()
    })
}

fn is_control_c(key: KeyEvent) -> bool {
    key.code == KeyCode::Char('c') && key.modifiers.contains(KeyModifiers::CONTROL)
}

/// The next key pressed, if one is within `wait`.
fn next_key(wait: Duration) -> io::Result<Option<KeyEvent>> {
    if event::poll(wait)?
        && let Event::Key(key) = event::read()?
        && key.kind == KeyEventKind::Press
    {
        return Ok(Some(key));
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
        if let Some(key) = next_key(Duration::from_millis(50))? {
            application.handle_key(key);
        }
        if let Some(text) = application.take_clipboard() {
            execute!(io::stdout(), CopyToClipboard::to_clipboard_from(text))?;
        }
        application.tick();
    }
    Ok(())
}
