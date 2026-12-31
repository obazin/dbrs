//! A DuckDB file and a SQLite file to explore, written by the CLIs on the PATH
//! (the dev shell's, or those the Nix build provides), or by those
//! `DDB_DUCKDB` and `DDB_SQLITE` name.

// Each test crate compiles this module apart and uses part of it.
#![allow(dead_code)]

pub mod explorer;

use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use ddb_rs::core::cli::DatabaseCli;
use ddb_rs::core::engine::Engine;
use ddb_rs::duckdb::Duckdb;
use ddb_rs::sqlite::Sqlite;
use tempfile::TempDir;

/// A temporary folder holding a database, removed on drop.
pub struct Fixture {
    folder: TempDir,
    engine: &'static dyn Engine,
    file_name: &'static str,
}

impl Fixture {
    pub fn path(&self) -> PathBuf {
        self.folder.path().join(self.file_name)
    }

    pub fn folder(&self) -> &Path {
        self.folder.path()
    }

    pub fn cli(&self) -> DatabaseCli {
        DatabaseCli::new(self.engine, executable(self.engine), self.path())
    }

    /// Changes a SQLite fixture, as another process would.
    pub fn write(&self, sql: &str) {
        self.run_writing(&[OsStr::new(sql)]);
    }

    /// The same, with SQL that may not be UTF-8.
    pub fn write_bytes(&self, sql: &[u8]) {
        self.run_writing(&[OsStr::from_bytes(sql)]);
    }

    fn run_writing(&self, arguments: &[impl AsRef<OsStr>]) {
        #[expect(
            clippy::disallowed_methods,
            reason = "the fixture writes its database, so it runs the CLI without the read-only flags"
        )]
        let output = Command::new(executable(self.engine))
            .arg(self.path())
            .args(arguments)
            .output()
            .expect("the CLI runs: enter the dev shell, or set DDB_DUCKDB and DDB_SQLITE");
        let message = String::from_utf8_lossy(&output.stderr);
        assert!(
            output.status.success(),
            "the fixture was not written: {message}"
        );
    }
}

fn executable(engine: &dyn Engine) -> PathBuf {
    let variable = match engine.program() {
        "duckdb" => "DDB_DUCKDB",
        _ => "DDB_SQLITE",
    };
    std::env::var_os(variable).map_or_else(|| PathBuf::from(engine.program()), PathBuf::from)
}

const DUCKDB_SCHEMA: &str = "
CREATE TABLE products(id INTEGER PRIMARY KEY, name VARCHAR NOT NULL, stock INTEGER, category VARCHAR DEFAULT 'none');
COMMENT ON TABLE products IS 'what the shop sells';
INSERT INTO products SELECT range, 'product ' || range, 2000 + range % 700, CASE WHEN range % 3 = 0 THEN NULL ELSE 'tools' END FROM range(1, 451);
CREATE INDEX products_stock ON products(stock);
CREATE TABLE sales(id INTEGER PRIMARY KEY, product_id INTEGER REFERENCES products(id), quantity INTEGER);
INSERT INTO sales SELECT range, 1 + range % 3, range * 10 FROM range(1, 31);
INSERT INTO sales VALUES (31, NULL, 5);
CREATE SCHEMA archive;
CREATE TABLE archive.\"odd \"\"name\"\"\"(note VARCHAR, tags VARCHAR[], details STRUCT(a INTEGER, b VARCHAR));
INSERT INTO archive.\"odd \"\"name\"\"\" VALUES ('two\nlines', ['x', 'y'], {'a': 1, 'b': 'z'});
CREATE VIEW plentiful AS SELECT name, stock FROM products WHERE stock >= 2600;
";

/// The shop of the DuckDB fixture, and what only SQLite has: values of any
/// type in a column, blobs, a table without a rowid, a key that names no
/// column, a trigger, a full-text table, and a view of a table that is gone.
const SQLITE_SCHEMA: &str = "
CREATE TABLE products(id INTEGER PRIMARY KEY, name TEXT NOT NULL, stock INTEGER, category TEXT DEFAULT 'none');
INSERT INTO products SELECT value, 'product ' || value, 2000 + value % 700, CASE WHEN value % 3 = 0 THEN NULL ELSE 'tools' END FROM generate_series(1, 450);
CREATE INDEX products_stock ON products(stock);
CREATE TABLE sales(id INTEGER PRIMARY KEY, product_id INTEGER REFERENCES Products ON DELETE CASCADE, quantity INTEGER, CHECK (quantity > 0));
INSERT INTO sales SELECT value, 1 + value % 3, value * 10 FROM generate_series(1, 30);
INSERT INTO sales VALUES (31, NULL, 5);
CREATE TRIGGER sales_guard BEFORE DELETE ON sales BEGIN SELECT raise(ABORT, 'kept'); END;
CREATE TABLE samples(id INTEGER PRIMARY KEY, reading REAL, raw BLOB, anything, settings TEXT);
INSERT INTO samples VALUES (1, 0.1 + 0.2, x'00FF41', 7, '{\"a\":[1,2]}'), (2, 9e999, zeroblob(100000), '7', NULL), (3, -1.5, x'616263', NULL, 'plain');
CREATE TABLE archives(id INTEGER PRIMARY KEY, zipfile TEXT);
INSERT INTO archives VALUES (1, 'a.zip');
CREATE TABLE codes(kind TEXT, code TEXT, label TEXT UNIQUE, PRIMARY KEY (kind, code)) WITHOUT ROWID;
INSERT INTO codes SELECT 'k' || (value % 2), 'c' || value, 'label ' || value FROM generate_series(1, 50);
CREATE TABLE labels(note TEXT, zone TEXT, area TEXT, UNIQUE (zone, note, area), FOREIGN KEY (zone, area) REFERENCES codes);
CREATE TABLE \"odd \"\"name\"\"\"(\"a\"\"b\" TEXT, rowid TEXT);
INSERT INTO \"odd \"\"name\"\"\" VALUES ('two' || char(10) || 'lines', 'same'), ('é', 'same');
CREATE TABLE hollow(id INTEGER PRIMARY KEY, label TEXT);
CREATE TABLE many(id INTEGER PRIMARY KEY);
INSERT INTO many SELECT value FROM generate_series(1, 10500);
CREATE VIEW plentiful AS SELECT name, stock FROM products WHERE stock > 2400;
CREATE TABLE gone(id INTEGER);
CREATE VIEW broken AS SELECT id FROM gone;
CREATE VIRTUAL TABLE pages USING fts5(title, body);
INSERT INTO pages VALUES ('one', 'first page');
PRAGMA writable_schema = ON;
DROP TABLE gone;
";

pub fn fixture() -> Fixture {
    written(&Duckdb, "explore.duckdb", &["-c", DUCKDB_SCHEMA])
}

pub fn sqlite_fixture() -> Fixture {
    written(&Sqlite, "explore.sqlite", &[SQLITE_SCHEMA])
}

/// A SQLite file with nothing in it yet, for a test to write.
pub fn empty_sqlite_fixture() -> Fixture {
    written(&Sqlite, "explore.sqlite", &[""])
}

/// The database `arguments` write with the engine's CLI.
fn written(engine: &'static dyn Engine, file_name: &'static str, arguments: &[&str]) -> Fixture {
    let fixture = Fixture {
        folder: tempfile::tempdir().expect("a temporary folder"),
        engine,
        file_name,
    };
    fixture.run_writing(arguments);
    fixture
}
