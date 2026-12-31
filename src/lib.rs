//! ddb-rs: a read-only DuckDB explorer for the terminal.
//!
//! It links no database library. Every query is a run of the database's own
//! CLI on the opened file, read-only and without file system access. [`core`]
//! runs it, parses what it prints and holds what the engines share;
//! [`duckdb`] is an engine: the CLI's arguments, the statements that read its
//! catalog, a page, a summary or a plan. [`chart`] picks what a chart draws,
//! and [`copy_format`] turns rows into text to paste. [`application`] holds
//! the state and the keys, and [`ui`] draws it with ratatui.

pub mod application;
pub mod chart;
pub mod copy_format;
pub mod core;
pub mod duckdb;
pub mod format;
pub mod grid;
pub mod theme;
pub mod ui;
