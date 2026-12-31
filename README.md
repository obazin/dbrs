# ddb-rs

A read-only DuckDB explorer for the terminal. Open a `.duckdb` file and browse its schemas, tables and views: page through the rows, sort and filter them, follow foreign keys, read the structure, summarize or chart a table, explain a query, or run your own SQL. The layout and many of the keys come from [PostuiSQL](https://github.com/Kittease/PostuiSQL), a PostgreSQL client.

```sh
ddb-rs path/to/file.duckdb
```

## How it works

ddb-rs links no database library and calls no foreign code. Every query is one run of the `duckdb` CLI:

```sh
duckdb -readonly -safe -no-init -json <file> -c <sql>
```

- `-readonly` opens the file read-only: a statement that writes (`INSERT`, `CREATE`, `DROP`, …) is refused by DuckDB.
- `-safe` turns off file system access (`COPY … TO`, `ATTACH`, `read_csv`, installing extensions) and the dot commands that reach outside (`.shell`, `.output`), and locks the configuration so no statement turns them back on.
- `-no-init` skips `~/.duckdbrc`, which could change the output format.

A run starts in about ten milliseconds, even on a file of several gigabytes, and each query runs in its own process: moving to another table, or pressing `esc`, kills the query that is no longer wanted. The interface never waits on DuckDB.

A result is read a row at a time and only up to the row limit, and no row is read past 16 MiB as the CLI prints it, so what a result holds is bounded by the row limit times 16 MiB whatever the file holds. A longer row fails its query with a message saying so. Of DuckDB's error message, the first 64 KiB show.

DuckDB lets several read-only processes share a file, but not a file another process holds open for writing: ddb-rs then stops at start with DuckDB's message, which names the process holding the lock.

## The screen

Four numbered panels, then a status line (the mode, the file, what is open, how the last query went) and a line with the most useful keys. It needs a terminal of at least 60x16.

- **1 Schema**: the tables (`▦`) and views (`◫`) grouped by schema, each with DuckDB's estimate of its rows. `/` filters them by name.
- **2 History**: the statements run in this session, and the text you left in the SQL panel without running it. It is not kept once ddb-rs quits.
- **3 SQL**: the statement whose rows show. Opening a table writes its `SELECT` here, and sorting or filtering rewrites it, so what you read is always what ran. Edit it with vim's keys and `⏎` to run your own; a filter or a sort then applies on top of your query.
- **4 Results**, with six tabs:
  - **Results**: the rows, with the filters and sorts above them. A table's rows are read 200 at a time as you scroll; a query of your own stops at `--row-limit` rows.
  - **Structure**: the columns with their type, nullability, default and comment; the constraints and indexes; the `CREATE` statement.
  - **Summary**: DuckDB's `SUMMARIZE` (minimum, maximum, distinct values, nulls, average, quartiles per column), run on `⏎` because it reads every row.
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
| `⏎` `K` | the row, the value in full |
| `y` `yy` | copy the value, the row |
| `space` | mark the row, for `:copy` |
| `gd` | go to the row a foreign key references |
| `gr` | the rows that reference this one |
| `<` `>` | a narrower, wider column |
| `zc` `zo` `z=` | hide the column, show all, reset the widths |
| `r` | read the rows again |

| The other tabs | |
| --- | --- |
| `⏎` `y` | Structure: the table a foreign key references; copy the `CREATE` statement |
| `⏎` `r` | Summary: run, then open a row; run again |
| `c` `r` | Chart: choose its type and its columns; read the rows again |
| `⏎` `a` | Explain: the plan, then a step in full; measure |
| `⏎` `gd` | Relations: put a table in the centre; open its rows |

| Commands, after `:` | |
| --- | --- |
| `:copy csv`, `json`, `sql` or `tsv` | copy the marked rows, or all the loaded ones |
| `:explain`, `:explain analyze` | the plan of the SQL; `analyze` runs it to measure it |
| `:help` | the keys and the commands |
| `:history` | go to the statements of this session |
| `:new` | empty the SQL panel to write a query |
| `:quit` | quit, as `:q` does |
| `:run` | run the SQL panel |
| `:where <condition>` | keep the rows that meet an SQL condition |

`⇥` completes a command and `↑` recalls the last ones.

Copying goes through the terminal (OSC 52), which may have to allow it, and stops at 1 MiB.

## Options

| Option | Default | Meaning |
| --- | --- | --- |
| `--duckdb <path>` | `duckdb` on the `PATH` (or `$DDB_DUCKDB`) | the CLI to run |
| `--row-limit <rows>` | 1000 | rows kept of the result of a query you write |
| `--page-size <rows>` | 200 | rows of a table or view read at a time |

The CLI must be at least as recent as the DuckDB that wrote the file.

## Building

The dev shell (`direnv allow`, or `nix develop`) carries the Rust toolchain and the `duckdb` CLI:

```sh
cargo run -- path/to/file.duckdb
cargo test        # the integration tests run the duckdb CLI on a temporary database
nix build         # the package, its binary wrapped with the duckdb CLI on its PATH
```
