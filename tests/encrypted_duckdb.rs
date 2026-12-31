//! An encrypted DuckDB file: what its password opens, that it goes nowhere it
//! can be read, and that the run is as locked as any other.

mod support;

use dbrs::application::Loadable;
use dbrs::core::cli::QueryError;
use dbrs::core::engine::Engine;
use dbrs::core::password::Password;
use dbrs::duckdb::{Duckdb, is_duckdb_file, is_encrypted, is_wrong_password};
use dbrs::sqlite::is_sqlite_file;
use support::explorer::*;
use support::{Fixture, encrypted_fixture, encrypted_with_cipher, fixture, sqlite_fixture};

const PASSWORD: &str = "open sesame";

fn refused(fixture: &Fixture, sql: &str) -> String {
    match fixture.cli().run(sql, 10) {
        Err(error) => error.to_string(),
        Ok(output) => panic!("{sql} ran: {output:?}"),
    }
}

#[test]
fn a_file_says_whether_it_is_encrypted() {
    let encrypted = encrypted_fixture(PASSWORD, PASSWORD);
    assert!(is_encrypted(&encrypted.path()).unwrap());
    assert!(!is_sqlite_file(&encrypted.path()).unwrap());
    let (fixture, sqlite) = (fixture(), sqlite_fixture());
    assert!(!is_encrypted(&fixture.path()).unwrap());
    assert!(!is_encrypted(&sqlite.path()).unwrap());
    let short = encrypted.folder().join("short");
    std::fs::write(&short, "12345678DUCK").unwrap();
    assert!(!is_encrypted(&short).unwrap());
    for (path, expected) in [
        (encrypted.path(), true),
        (fixture.path(), true),
        (sqlite.path(), false),
        (short, true),
    ] {
        assert_eq!(is_duckdb_file(&path).unwrap(), expected, "{path:?}");
    }
}

#[test]
fn the_password_opens_the_file_with_every_view() {
    let fixture = encrypted_fixture(PASSWORD, PASSWORD);
    let mut application = open_relation(&fixture, "products");
    assert_eq!(application.results.count, Loadable::Ready(450));
    assert_shows(&mut application, &["product 1", "READ-ONLY", "plentiful"]);
    type_text(&mut application, "ss");
    settle(&mut application);
    command(&mut application, "where stock > 2440");
    assert_eq!(application.results.count, Loadable::Ready(10));
    command(&mut application, "explain analyze");
    let Loadable::Ready(plan) = &application.plan else {
        panic!("{:?}", application.plan);
    };
    assert!(plan.analyzed);
    run_sql(&mut application, "SELECT nosuch");
    // Without what locking the run prints before it.
    let screen = screen(&mut application);
    assert!(screen.contains("nosuch"), "{screen}");
    assert!(!screen.contains("Failed to execute query"), "{screen}");
}

#[test]
fn a_wrong_password_is_told_from_another_failure() {
    let fixture = encrypted_fixture(PASSWORD, PASSWORD);
    for wrong in ["open sesame ", "", "it's \\q \u{e9}", "\\x4"] {
        let cli = fixture.cli().with_password(Password::new(wrong));
        let error = cli.run("SELECT 1 AS went_on", 10).unwrap_err();
        assert!(is_wrong_password(&error), "{wrong:?}: {error}");
        let shown = wrong.len() < 2 || !error.to_string().contains(wrong);
        assert!(shown, "the message holds the password: {error}");
    }
    let error = fixture.cli().run("SELECT nosuch", 10).unwrap_err();
    assert!(!is_wrong_password(&error), "{error}");
}

#[test]
fn a_password_is_taken_as_it_is_typed() {
    let fixture = encrypted_fixture("it's \"\\xC3\\xA9\" \\x5Cq;--", "it's \"é\" \\q;--");
    let output = fixture.cli().run("SELECT 1 AS a", 10).unwrap();
    assert_eq!(output.last().unwrap().rows.len(), 1);
    // As it was written in SQL when the file was made.
    let written = Password::new("it's \"\\xC3\\xA9\" \\x5Cq;--");
    fixture
        .cli()
        .with_password(written)
        .run("SELECT 1 AS a", 10)
        .unwrap();
}

#[test]
fn the_password_shows_in_no_argument_and_no_debug_text() {
    let fixture = encrypted_fixture(PASSWORD, PASSWORD);
    let shown = format!("{:?}", fixture.cli());
    assert!(!shown.contains(PASSWORD), "{shown}");
    let password = Password::new(PASSWORD);
    let path = fixture.path();
    for arguments in [
        Duckdb.arguments(&path, Some(&password), "SELECT 1"),
        Duckdb.plan_arguments(&path, Some(&password), "SELECT 1", true),
    ] {
        let shown = format!("{arguments:?}");
        assert!(!shown.contains(PASSWORD), "{shown}");
        assert!(shown.contains(".safe_mode"), "{shown}");
    }
}

#[test]
fn nothing_writes_and_no_other_file_is_in_reach() {
    let fixture = encrypted_fixture(PASSWORD, PASSWORD);
    let before = std::fs::read(fixture.path()).unwrap();
    let opened = fixture.path();
    let opened = opened.display();
    let target = fixture.folder().join("written");
    let target = target.display();
    for sql in [
        "INSERT INTO products VALUES (999, 'x', 1, 'y')".to_string(),
        "DROP TABLE sales".to_string(),
        "CREATE TABLE extra(a INTEGER)".to_string(),
        "CHECKPOINT explore; FORCE CHECKPOINT explore; DELETE FROM sales".to_string(),
        format!("ATTACH '{target}' AS other"),
        format!("COPY products TO '{target}'"),
        format!("EXPORT DATABASE '{target}'"),
        format!("SELECT * FROM read_text('{opened}')"),
        "SELECT * FROM glob('*')".to_string(),
        "SELECT getenv('HOME')".to_string(),
        "SET enable_external_access = true".to_string(),
        "SET lock_configuration = false".to_string(),
        "RESET disabled_filesystems".to_string(),
        "INSTALL httpfs".to_string(),
        "LOAD httpfs".to_string(),
        format!(".shell touch {target}"),
        format!(".system touch {target}"),
        format!(".output {target}"),
        format!(".once {target}"),
        format!(".open {target}"),
        format!(".read {opened}"),
        format!(".import {opened} products"),
        format!(".log {target}"),
    ] {
        refused(&fixture, &sql);
        assert!(!fixture.folder().join("written").exists(), "{sql}");
    }
    assert!(before == std::fs::read(fixture.path()).unwrap());
}

/// DuckDB lets a file it has had open be opened again, writable this time.
/// What refuses it is the file system being off, not the file's encryption.
#[test]
fn the_file_cannot_be_opened_again_to_write() {
    let fixture = encrypted_fixture(PASSWORD, PASSWORD);
    let opened = fixture.path();
    let message = refused(
        &fixture,
        &format!(
            "ATTACH ':memory:' AS empty; USE empty; DETACH explore; \
             ATTACH '{}' AS again (ENCRYPTION_KEY '{PASSWORD}'); CREATE TABLE again.extra(a INTEGER)",
            opened.display()
        ),
    );
    assert!(message.contains("LocalFileSystem"), "{message}");
}

#[test]
fn a_file_opens_whatever_duckdb_calls_its_own() {
    let fixture = encrypted_fixture(PASSWORD, PASSWORD);
    for file_name in [
        "information_schema.duckdb",
        "pg_catalog.db",
        "MAIN.duckdb",
        "main.duckdb",
        "memory.duckdb",
        "temp",
        "archive.duckdb",
    ] {
        let cli = fixture.renamed(file_name);
        let output = cli.run(&Duckdb.startup_statement(), usize::MAX).unwrap();
        let startup = Duckdb.read_startup(&output).unwrap();
        assert_eq!(startup.catalog.relations.len(), 4, "{file_name}");
        let output = cli.run("SELECT * FROM \"main\".\"sales\"", 100).unwrap();
        assert_eq!(output.last().unwrap().rows.len(), 31, "{file_name}");
    }
}

#[test]
fn a_query_that_needs_the_disk_says_that_it_is_closed() {
    let fixture = encrypted_fixture(PASSWORD, PASSWORD);
    let message = refused(&fixture, "SELECT * FROM read_text('/etc/hosts')");
    assert!(message.contains("no other file, nor"), "{message}");
}

#[test]
fn a_file_of_another_cipher_says_that_it_is_not_opened() {
    let other = encrypted_with_cipher("CTR", PASSWORD, PASSWORD);
    let message = refused(&other, "SELECT 1");
    assert!(message.contains("another cipher than GCM"), "{message}");
}

/// DuckDB quotes the query in its message.
#[test]
fn a_query_that_quotes_the_cipher_message_keeps_its_own_error() {
    let sql = "SELECT 'without explicitly specifying the encryption cipher', nosuch";
    for fixture in [fixture(), encrypted_fixture(PASSWORD, PASSWORD)] {
        let message = refused(&fixture, sql);
        assert!(message.starts_with("Binder Error"), "{message}");
    }
}

/// The lock leaves notices on the CLI's error output: they are no error of the
/// database, and must not stand in for what went wrong.
#[test]
fn output_that_cannot_be_read_is_not_taken_for_an_empty_error() {
    let fixture = encrypted_fixture(PASSWORD, PASSWORD);
    let statement = format!(".print \"not json{}\"", "\\nmore output".repeat(10_000));
    let error = fixture.cli().run(&statement, usize::MAX).unwrap_err();
    assert!(matches!(error, QueryError::Output(_)), "{error:?}");
}

#[test]
fn a_run_that_does_not_get_its_password_runs_nothing() {
    let fixture = fixture();
    // Not encrypted, so DuckDB refuses the key: the statement must not go on
    // to run on the empty database that stands behind.
    let cli = fixture.cli().with_password(Password::new(PASSWORD));
    let error = cli.run("SELECT 1 AS went_on", 10).unwrap_err();
    assert!(matches!(error, QueryError::Database(_)), "{error:?}");
}
