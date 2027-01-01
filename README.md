# dbrs

A read-only DuckDB and SQLite explorer for the terminal. Open a database file and browse its schemas, tables and views: page through the rows, sort and filter them, follow foreign keys, read the structure, summarize or chart a table, explain a query, or run your own SQL. The layout and many of the keys come from [PostuiSQL](https://github.com/Kittease/PostuiSQL), a PostgreSQL client.

```sh
dbrs path/to/file.duckdb
dbrs path/to/file.sqlite
```

The file's first bytes say which database it is, whatever its name. Both have the same views and the same keys.

## How it works

dbrs links no database library and calls no foreign code. Every query is one run of the database's own CLI, `duckdb` or `sqlite3`, in its own process: moving to another table, or pressing `esc`, kills the query that is no longer wanted. The interface never waits on the database.

A result is read a row at a time and only up to the row limit, and no row is read past 16 MiB as the CLI prints it, and a query's results stop at 256 MiB of memory, about: the rows read so far show, and the screen says that more were left. A longer row fails its query with a message saying so. Of the database's error message, the first 64 KiB show.

### DuckDB

```sh
duckdb -bail -readonly -no-init -json <file> -cmd "$LOCK" -cmd .safe_mode -c <sql>
```

- `-readonly` opens the file read-only: a statement that writes (`INSERT`, `CREATE`, `DROP`, …) is refused by DuckDB.
- `$LOCK` is three settings, made once the file is open and before the query runs: file system access is turned off (`COPY … TO`, `ATTACH`, `read_csv`, installing extensions), the local file system is taken away, and the configuration is locked so no statement turns them back on. DuckDB's `-safe` option leaves the second out, and lets `COPY … TO` write over the opened file.
- `.safe_mode` turns off the dot commands that reach outside (`.shell`, `.output`).
- `-bail` stops a run that could not be locked.
- `-no-init` skips `~/.duckdbrc`, which could change the output format.

A DuckDB file can hold macros with the names of DuckDB's own functions. The counts and filters dbrs writes name DuckDB's function in full, so no macro of the file stands in for it, and a summary is refused where one would. SQL you write or explain calls the file's macros first, as it does in DuckDB's own shell, and so do the file's own views and generated columns.

The disk being out of reach, a query that does not fit in the memory DuckDB allows itself, 80% of the machine's by default, fails instead of using temporary files.

A run starts in about ten milliseconds, even on a file of several gigabytes.

DuckDB lets several read-only processes share a file, but not a file another process holds open for writing: dbrs then stops at start with DuckDB's message, which names the process holding the lock.

An encrypted file is recognised by its header, and dbrs asks for its password in the terminal before the interface opens, showing nothing of what is typed (up to 1,024 characters). The password is kept in memory while the file is open and reaches the CLI through its standard input: it is in no argument, no environment variable and no file. DuckDB takes a password from `ATTACH` only, which a locked run refuses, so such a file is opened another way, then locked the same:

```sh
duckdb -bail -no-init -json :memory: -f /dev/stdin -cmd "$LOCK" -cmd .safe_mode -c <sql>
```

- Standard input holds one `ATTACH … (READ_ONLY, …)` of the opened file, with the loading of extensions off, and what makes it the only database of the run.
- `-bail` also stops a run whose file did not open.

A file encrypted with another cipher than DuckDB's default, GCM, is not opened.

### SQLite

```sh
sqlite3 -readonly -safe -init /dev/null -batch -bail -json -cmd '.timeout 5000' <file> 'PRAGMA query_only = ON' ' <sql>'
```

- `-readonly` opens the file read-only: a statement that writes is refused by SQLite.
- `-safe` turns off what reaches other files: `ATTACH`, `VACUUM INTO`, `readfile()`, `writefile()`, loading extensions, and the dot commands that do (`.shell`, `.output`).
- `query_only` refuses every write, to temporary tables too.
- `-init /dev/null` skips `~/.sqliterc`, which could change the output format, and `.timeout` waits up to five seconds for another process to finish writing.

Safe mode lets two tables through that reach other files, `fsdir` and `zipfile`. dbrs runs no statement that names them, nor one that names what could get around the check (`sha1_query`, `sha3_query`, `tables_used`, `bytecode`, `query_only`, `writable_schema`), or make a file elsewhere (`lock_proxy_file`, `temp_store_directory`), or holds a variable (`$a`, `@a`, `:a`), which would have no value. This goes for a column of that name too: its table still opens, but sorting or filtering by it is refused. A table of that name, such as `bytecode`, does not open. A file that holds a virtual table defined with `fsdir` or `zipfile` is not opened, since reading that table can read another file.

An encrypted SQLite file is not opened: the `sqlite3` CLI has no encryption.

Beside a database in WAL mode, SQLite itself may leave its `-shm` and `-wal` files, and it cannot open one without them in a folder it cannot write to. The database file does not change.

What SQLite does differently shows:

- A table's rows are counted at start up to 10,000, then `10k+` shows until the table is opened: SQLite keeps no estimate.
- A blob reads as `X'00FF'`. Of one longer than 16 KiB only the start is read, and it cannot be copied or filtered by. In a query of your own, a blob of ASCII characters only reads as text, and a number shows with the digits the CLI prints. A character that is not valid UTF-8 shows, and copies, as `�`; a text that holds one cannot be filtered by.
- A plan has no estimated rows. Measuring gives each step its rows and, when the CLI counts the processor's cycles, its share of the time.
- Summary takes at most 200 columns, and reads the table once, then once more for each column.

## The screen

Four numbered panels, then a status line (the mode, the file, what is open, how the last query went) and a line with the most useful keys. It needs a terminal of at least 60x16.

- **1 Schema**: the tables (`▦`) and views (`◫`) grouped by schema, each with an estimate of its rows. `/` filters them by name.
- **2 History**: the statements run in this session, and the text you left in the SQL panel without running it. It is not kept once dbrs quits.
- **3 SQL**: the statement whose rows show. Opening a table writes its `SELECT` here, and sorting or filtering rewrites it, so what you read is always what ran. Edit it with vim's keys and `⏎` to run your own; a filter or a sort then applies on top of your query.
- **4 Results**, with six tabs:
  - **Results**: the rows, with the filters and sorts above them. A table's rows are read 200 at a time as you scroll; a query of your own stops at `--row-limit` rows.
  - **Structure**: the columns with their type, nullability, default and comment; the constraints, indexes and triggers; the `CREATE` statement. What has no room is counted, and `K` opens all of it.
  - **Summary**: the minimum, maximum, distinct values, nulls, average and quartiles of each column (DuckDB's `SUMMARIZE`, refused on a file that has a macro with the name of a function it calls), run on `⏎` because it reads every row.
  - **Chart**: the loaded rows as bars or as a line.
  - **Explain**: the plan of the SQL panel's statement as a tree. `a` runs the statement and measures each step.
  - **Relations**: the current table between those it references and those that reference it.

On a short terminal, Schema and History share the left side: the one without the focus folds to a line.

## Keys

`?` shows this list. A count goes before a motion: `5j`, `40G`.

| Everywhere | |
| --- | --- |
| `⇥` `⇧⇥` | next, previous panel |
| `g1` … `g4` | Schema, History, SQL, Results |
| `^h` `^j` `^k` `^l` | the panel on that side |
| `[` `]` | previous, next tab of the results |
| `+` | zoom the panel, or put the others back |
| `^w` then `+` `-` `>` `<` `=` | resize the panel; `=` puts the sizes back |
| `^o` `gi` | back to what was shown before, forward again |
| `F5` | run the SQL panel |
| `:` | type a command |
| `esc` | cancel what the tab waits for, or clear |
| `^c` | cancel everything that runs |
| `?` | the help |
| `q` `^q` | quit |

| Moving | |
| --- | --- |
| `h` `j` `k` `l`, the arrows | by one |
| `gg` `G` | first, last loaded row |
| `0` `$` | first, last column |
| `^d` `^u` `^f` `^b` | half a page, a page, down and up |

| Schema and History | |
| --- | --- |
| `/` | Schema: filter by name |
| `⏎` | Schema: go to the rows; History: put the statement in the SQL panel |
| `y` | copy the name, or the statement |
| `x` | History: remove the statement |

| SQL | |
| --- | --- |
| `⏎` `F5` `⌥⏎` | run; `F5` and `⌥⏎` work in insert mode too |
| `i` `a` `I` `A` `o` `O` | insert mode; `esc` leaves it |
| `w` `b` `e` `^` `{` `}` | by word, to the text, by block |
| `d` `c` `y` | delete, change, copy: with a motion, or twice for the line |
| `x` `D` `C` `p` | delete, delete or change to the end, paste |
| `u` `^r` | undo, redo |

| Results | |
| --- | --- |
| `s` | sort by the column: up, down, off |
| `f` | keep the rows with this value |
| `F` | the filter builder |
| `X` | clear the filters and the sort |
| `/` `n` `N` | find in the loaded rows, next, previous |
| `⏎` `K` | the row, the value in full, a JSON text indented |
| `y` `yy` | copy the value, the row |
| `space` | mark the row, for `:copy` |
| `gd` | go to the row a foreign key references |
| `gr` | the rows that reference this one |
| `<` `>` | a narrower, wider column |
| `zc` `zo` `z=` | hide the column, show all, reset the widths |
| `r` | read the rows again |

| The other tabs | |
| --- | --- |
| `⏎` `K` `y` | Structure: the table a foreign key references; the comments, constraints, indexes, triggers and `CREATE` statement in full; copy the `CREATE` statement |
| `⏎` `r` | Summary: run, then open a row; run again |
| `c` `r` | Chart: choose its type and its columns; read the rows again |
| `⏎` `a` | Explain: the plan, then a step in full; measure |
| `⏎` `gd` | Relations: put a table in the centre; open its rows |

| Commands, after `:` | |
| --- | --- |
| `:copy csv`, `json`, `markdown`, `sql` or `tsv` | copy the marked rows, or all the loaded ones |
| `:explain`, `:explain analyze` | the plan of the SQL; `analyze` runs it to measure it |
| `:help` | the keys and the commands |
| `:history` | go to the statements of this session |
| `:new` | empty the SQL panel to write a query |
| `:quit` | quit, as `:q` does |
| `:run` | run the SQL panel |
| `:where <condition>` | keep the rows that meet an SQL condition |

`⇥` completes a command and `↑` recalls the last ones.

Copying goes through the terminal (OSC 52), which may have to allow it, and stops at 1 MiB. A copy is what is stored; the status line says when it holds characters that do not show, which a terminal could act on when they are pasted.

Wherever the file's names and values show, a mark (`·`) takes the place of a character that does not show; in a name or a definition, another (`␣`) takes that of an unusual space. A name which holds some is then not taken for another. The SQL panel keeps the statement as it runs.

## Options

| Option | Default | Meaning |
| --- | --- | --- |
| `--duckdb <path>` | `duckdb` on the `PATH` (or `$DBRS_DUCKDB`) | the CLI to run for a DuckDB file |
| `--sqlite <path>` | `sqlite3` on the `PATH` (or `$DBRS_SQLITE`) | the CLI to run for a SQLite file |
| `--row-limit <rows>` | 1000 | rows kept of the result of a query you write |
| `--page-size <rows>` | 200 | rows of a table or view read at a time |

The `duckdb` CLI must be 1.5.3 or later, and at least as recent as the DuckDB that wrote the file: up to 1.5.0 it does not know an option dbrs gives it, and up to 1.5.2 it prints some results in ways dbrs misreads. `sqlite3` must be 3.53 or later: before 3.40.1, its safe mode lets a query write files, and up to 3.52 it prints some values in other ways. dbrs checks the version of the CLI before it gives it the file, and stops on an older one.

## Building

The dev shell (`direnv allow`, or `nix develop`) carries the Rust toolchain and the `duckdb` and `sqlite3` CLIs:

```sh
cargo run -- path/to/file.duckdb
cargo test        # the integration tests run both CLIs on temporary databases
nix build         # the package, its binary wrapped with both CLIs on its PATH
```
