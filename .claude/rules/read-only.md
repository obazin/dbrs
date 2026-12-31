# The read-only boundary

dbrs never changes the file it opens. That holds because it links no database library and every query is one run of the database's own CLI, which `src/core/cli.rs` starts with the arguments its engine gives: `-bail -readonly -no-init -json` then the lock for duckdb (`src/duckdb/mod.rs`, `src/duckdb/lock.rs`), `-readonly -safe -init /dev/null -batch -bail -json` then `PRAGMA query_only = ON` for sqlite3 (`src/sqlite/mod.rs`) (README.md, "How it works").

## Mandatory

- Every query goes through `DatabaseCli`: `start` or `start_plan` for a query the interface may cancel (through the runner), `run` for the catalog read before the terminal is taken.
- The query's process keeps its engine's flags (`-bail`, `-readonly`, `-no-init` and the lock for duckdb; `-readonly`, `-safe`, `-init /dev/null` and the `query_only` pragma for sqlite3), and its standard input stays closed, but for the password of an encrypted DuckDB file.
- Every duckdb run is locked by its arguments, before any query: file system access off, the local file system disabled, the configuration locked, then `.safe_mode` (`src/duckdb/lock.rs`). `-safe` does not replace the lock: it leaves the opened file's own paths writable by `COPY … TO`.
- An encrypted DuckDB file, and no other, is opened by one `ATTACH` with `READ_ONLY`, since DuckDB takes a password no other way (`src/duckdb/encryption.rs`). The statement comes through standard input, and the lock follows it. `-bail` stops a run whose file did not open.
- A password (`core::password::Password`) goes to the CLI's standard input and nowhere else: not to an argument, the environment, a file, a message or a `Debug` text.
- A sqlite3 older than 3.53 is refused before it is given the file (`DatabaseCli::check_version`): before 3.40.1, `-safe` lets `writefile()` write any file.
- SQL for sqlite3 is an argument that starts with a space, so that it is neither an option nor a dot command.
- A statement that could get around sqlite3's safe mode is refused before a process starts (`Engine::refusal`, `src/sqlite/statements.rs`): the `fsdir` and `zipfile` tables, the pragmas that make a file or say where one goes (`lock_proxy_file`, `temp_store_directory`), what could lift `query_only`, what runs or prepares SQL held in a text (`sha1_query`, `sha3_query`, `tables_used`, `bytecode`), and variables. A file that holds a virtual table made with those tables is not opened.
- SQLite's `pragma_…` functions are read as `temp.pragma_…`: a table of the opened file could stand in for them otherwise.
- A name goes into SQL through `sql::quote_identifier` or `sql::qualified_name`, a text value through `sql::quote_literal`, even when it comes from the catalog.
- A result is read up to a row limit (`--row-limit`, `--page-size`), so memory stays bounded whatever the relation holds.
- A query no longer wanted is cancelled, which kills its process.
- After any edit to `src/core/`, `src/duckdb/` or `src/sqlite/`, run the `database-cli-reviewer` agent.

## Forbidden

- `std::process::Command::new` outside `src/core/cli.rs`: `clippy.toml` refuses it, and the test fixtures that write their databases carry an `expect`.
- A database crate among the dependencies (`duckdb`, `rusqlite`, …), and `unsafe` code (`Cargo.toml` forbids it).
- An option, key or setting that turns a flag off, attaches another file than the opened one or reaches the file system.
- Formatting a name or a value into SQL by hand.
