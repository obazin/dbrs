//! The sqlite3 CLI as dbrs runs it: the catalog it reads, the read-only and
//! no-file-access guarantees, and the values SQLite writes in its own way.

mod support;

use dbrs::core::catalog::{Relation, RelationKind, RelationName, RowEstimate, Startup};
use dbrs::core::cli::DatabaseCli;
use dbrs::core::engine::Engine;
use dbrs::core::query_output::{Blob, Cell};
use dbrs::core::sql::browse::{Browse, Condition};
use dbrs::sqlite::{Sqlite, is_sqlite_file};
use support::{Fixture, empty_sqlite_fixture, fixture, sqlite_fixture};

fn startup(fixture: &Fixture) -> Startup {
    let output = fixture
        .cli()
        .run(&Sqlite.startup_statement(), usize::MAX)
        .unwrap();
    Sqlite.read_startup(&output).unwrap()
}

fn main_name(name: &str) -> RelationName {
    RelationName {
        schema: "main".into(),
        name: name.into(),
    }
}

fn relation(fixture: &Fixture, name: &str) -> Relation {
    let catalog = startup(fixture).catalog;
    let position = catalog.position(&main_name(name)).unwrap();
    catalog.relations[position].clone()
}

/// The first page of `browse`, a table's or a view's rows.
fn page(fixture: &Fixture, browse: &Browse, limit: usize, offset: usize) -> Vec<Vec<Cell>> {
    let relation = relation(fixture, &browse.relation_name().unwrap().name);
    let statement = Sqlite.page_statement(browse, &relation, limit, offset);
    let output = fixture.cli().run(&statement, limit).unwrap();
    output
        .last()
        .map(|set| set.rows.clone())
        .unwrap_or_default()
}

fn number(text: &str) -> Cell {
    Cell::Number(text.into())
}

fn text(text: &str) -> Cell {
    Cell::Text(text.into())
}

fn refused(fixture: &Fixture, sql: &str) -> String {
    match fixture.cli().run(sql, 10) {
        Err(error) => error.to_string(),
        Ok(output) => panic!("{sql} ran: {output:?}"),
    }
}

// ── The catalog ─────────────────────────────────────────────────────────

#[test]
fn a_file_says_which_engine_it_is_for() {
    let sqlite = sqlite_fixture();
    assert!(is_sqlite_file(&sqlite.path()).unwrap());
    assert!(!is_sqlite_file(&fixture().path()).unwrap());
    let empty = sqlite.folder().join("empty");
    std::fs::write(&empty, "").unwrap();
    assert!(!is_sqlite_file(&empty).unwrap());
}

#[test]
fn the_catalog_lists_the_tables_then_the_views_without_sqlites_own() {
    let fixture = sqlite_fixture();
    let startup = startup(&fixture);
    assert!(startup.version.starts_with("3."), "{}", startup.version);
    let names: Vec<&str> = startup
        .catalog
        .relations
        .iter()
        .map(|relation| relation.name.name.as_str())
        .collect();
    assert_eq!(
        names,
        [
            "archives",
            "codes",
            "hollow",
            "labels",
            "many",
            "odd \"name\"",
            "pages",
            "products",
            "sales",
            "samples",
            "broken",
            "plentiful"
        ]
    );
    let products = relation(&fixture, "products");
    assert_eq!(products.kind, RelationKind::Table);
    assert_eq!(products.column_count, 4);
    assert!(
        products
            .definition
            .unwrap()
            .starts_with("CREATE TABLE products")
    );
    assert_eq!(relation(&fixture, "plentiful").kind, RelationKind::View);
}

#[test]
fn a_foreign_key_that_names_no_column_goes_to_the_primary_key() {
    let fixture = sqlite_fixture();
    let catalog = startup(&fixture).catalog;
    let references = catalog.references(&main_name("sales"));
    assert_eq!(references.len(), 1);
    assert_eq!(references[0].columns, ["product_id"]);
    assert_eq!(references[0].referenced, main_name("products"));
    assert_eq!(references[0].referenced_columns, ["id"]);
    let references = catalog.references(&main_name("labels"));
    assert_eq!(references[0].columns, ["zone", "area"]);
    assert_eq!(references[0].referenced_columns, ["kind", "code"]);
}

/// What it references has no column to name: the key shows as it is written.
#[test]
fn a_foreign_key_to_nothing_keeps_its_text() {
    let fixture = empty_sqlite_fixture();
    fixture.write(
        "CREATE TABLE plain(a); CREATE TABLE single(id INTEGER PRIMARY KEY); \
         CREATE TABLE lost(a REFERENCES nowhere ON DELETE CASCADE, b REFERENCES plain, \
         c REFERENCES nowhere(x), d REFERENCES single, FOREIGN KEY(a, b) REFERENCES single)",
    );
    let statement = Sqlite.details_statement(&main_name("lost"));
    let output = fixture.cli().run(&statement, usize::MAX).unwrap();
    let details = Sqlite.read_details(&output).unwrap();
    let mut texts: Vec<&str> = details
        .constraints
        .iter()
        .map(|constraint| constraint.text.as_str())
        .collect();
    texts.sort_unstable();
    assert_eq!(
        texts,
        [
            "FOREIGN KEY(a) REFERENCES nowhere ON DELETE CASCADE",
            "FOREIGN KEY(a, b) REFERENCES single",
            "FOREIGN KEY(b) REFERENCES plain",
            "FOREIGN KEY(c) REFERENCES nowhere(x)",
            "FOREIGN KEY(d) REFERENCES single(id)",
        ]
    );
}

/// A view that lost its table fails whatever reads its columns.
#[test]
fn a_foreign_key_to_a_broken_view_keeps_the_structure() {
    let fixture = empty_sqlite_fixture();
    fixture.write(
        "CREATE TABLE gone(a); CREATE VIEW broken AS SELECT a FROM gone; \
         CREATE TABLE holder(a REFERENCES broken); DROP TABLE gone",
    );
    let statement = Sqlite.details_statement(&main_name("holder"));
    let output = fixture.cli().run(&statement, usize::MAX).unwrap();
    let details = Sqlite.read_details(&output).unwrap();
    assert_eq!(details.columns.len(), 1);
    assert_eq!(
        details.constraints[0].text,
        "FOREIGN KEY(a) REFERENCES broken"
    );
}

/// By table, then as SQLite numbers the keys of one, whatever they reference.
#[test]
fn the_foreign_keys_come_in_one_order() {
    let fixture = empty_sqlite_fixture();
    fixture.write(
        "CREATE TABLE zebra(id INTEGER PRIMARY KEY); CREATE TABLE pair(a, b, PRIMARY KEY(b, a)); \
         CREATE TABLE gamma(r REFERENCES zebra); \
         CREATE TABLE beta(x REFERENCES zebra, y REFERENCES zebra, p, q, FOREIGN KEY(p, q) REFERENCES pair); \
         CREATE TABLE Alpha(z REFERENCES zebra)",
    );
    let keys: Vec<String> = startup(&fixture)
        .catalog
        .foreign_keys
        .iter()
        .map(|key| format!("{} {}", key.relation.name, key.columns.join(" ")))
        .collect();
    assert_eq!(keys, ["Alpha z", "beta p q", "beta y", "beta x", "gamma r"]);
}

/// SQLite calls it a mismatch: it pairs with no part of the primary key.
#[test]
fn a_foreign_key_shorter_than_the_primary_key_pairs_with_nothing() {
    let fixture = empty_sqlite_fixture();
    fixture.write(
        "CREATE TABLE pair(code, kind, PRIMARY KEY(code, kind)); \
         CREATE TABLE short(a REFERENCES pair); \
         CREATE TABLE whole(a, b, FOREIGN KEY(a, b) REFERENCES Pair)",
    );
    let catalog = startup(&fixture).catalog;
    assert!(catalog.references(&main_name("short")).is_empty());
    let whole = catalog.references(&main_name("whole"));
    assert_eq!(whole[0].referenced_columns, ["code", "kind"]);
    let text = |name: &str| {
        let statement = Sqlite.details_statement(&main_name(name));
        let output = fixture.cli().run(&statement, usize::MAX).unwrap();
        let details = Sqlite.read_details(&output).unwrap();
        details.constraints[0].text.clone()
    };
    assert_eq!(text("short"), "FOREIGN KEY(a) REFERENCES pair");
    assert_eq!(
        text("whole"),
        "FOREIGN KEY(a, b) REFERENCES pair(code, kind)"
    );
}

#[test]
fn the_tables_are_counted_up_to_a_limit() {
    let fixture = sqlite_fixture();
    let catalog = startup(&fixture).catalog;
    let statement = Sqlite.estimates_statement(&catalog).unwrap();
    let output = fixture.cli().run(&statement, usize::MAX).unwrap();
    let estimates = Sqlite.read_estimates(&output);
    let of = |name: &str| {
        let position = catalog.position(&main_name(name)).unwrap();
        estimates
            .iter()
            .find(|(relation, _)| *relation == position)
            .map(|(_, estimate)| *estimate)
    };
    assert_eq!(of("products"), Some(RowEstimate::About(450)));
    assert_eq!(of("hollow"), Some(RowEstimate::About(0)));
    assert_eq!(of("many"), Some(RowEstimate::MoreThan(10_000)));
    assert_eq!(of("plentiful"), None, "a view is not counted");
}

#[test]
fn details_give_columns_keys_indexes_and_triggers() {
    let fixture = sqlite_fixture();
    let details = |name: &str| {
        let statement = Sqlite.details_statement(&main_name(name));
        let output = fixture.cli().run(&statement, usize::MAX).unwrap();
        Sqlite.read_details(&output).unwrap()
    };
    let products = details("products");
    let described: Vec<(&str, &str, bool, bool)> = products
        .columns
        .iter()
        .map(|column| {
            let data_type = column.data_type.as_str();
            (
                column.name.as_str(),
                data_type,
                column.nullable,
                column.numeric,
            )
        })
        .collect();
    assert_eq!(
        described,
        [
            ("id", "INTEGER", false, true),
            ("name", "TEXT", false, false),
            ("stock", "INTEGER", true, true),
            ("category", "TEXT", true, false),
        ]
    );
    assert_eq!(products.columns[3].default.as_deref(), Some("'none'"));
    assert!(products.is_primary_key("id"));
    assert_eq!(products.indexes.len(), 1);
    assert_eq!(products.indexes[0].name, "products_stock");
    assert!(!products.indexes[0].unique);

    let sales = details("sales");
    assert!(sales.is_foreign_key("product_id"));
    let key = &sales.constraints[1];
    assert_eq!(
        key.text,
        "FOREIGN KEY(product_id) REFERENCES products(id) ON DELETE CASCADE"
    );
    assert_eq!(sales.triggers.len(), 1);
    assert_eq!(sales.triggers[0].name, "sales_guard");

    let labels = details("labels");
    let texts: Vec<&str> = labels
        .constraints
        .iter()
        .map(|constraint| constraint.text.as_str())
        .collect();
    assert_eq!(
        texts,
        [
            "UNIQUE(zone, note, area)",
            "FOREIGN KEY(zone, area) REFERENCES codes(kind, code)"
        ]
    );

    let codes = details("codes");
    let texts: Vec<&str> = codes
        .constraints
        .iter()
        .map(|constraint| constraint.text.as_str())
        .collect();
    assert_eq!(texts, ["PRIMARY KEY(kind, code)", "UNIQUE(label)"]);
    assert!(!codes.columns[0].nullable, "a key without a rowid");
    assert!(codes.indexes.is_empty());
}

// ── Read-only, and away from the file system ────────────────────────────

#[test]
fn a_statement_that_writes_is_refused_and_the_file_stays_the_same() {
    let fixture = sqlite_fixture();
    let before = std::fs::read(fixture.path()).unwrap();
    for sql in [
        "INSERT INTO products VALUES (999, 'x', 1, 'y')",
        "DELETE FROM sales",
        "DROP TABLE sales",
        "CREATE TABLE extra(a INTEGER)",
        "PRAGMA journal_mode = wal",
        "PRAGMA user_version = 7",
        "PRAGMA writable_schema = ON; DELETE FROM sqlite_schema",
        "UPDATE sqlite_dbpage SET data = zeroblob(4096) WHERE pgno = 1",
        "VACUUM",
    ] {
        refused(&fixture, sql);
    }
    assert!(before == std::fs::read(fixture.path()).unwrap());
}

#[test]
fn the_file_system_is_out_of_reach() {
    let fixture = sqlite_fixture();
    let target = fixture.folder().join("written");
    let target = target.display();
    let opened = fixture.path();
    let opened = opened.display();
    for sql in [
        format!("ATTACH '{target}' AS other; CREATE TABLE other.t(a)"),
        format!("VACUUM INTO '{target}'"),
        format!("SELECT writefile('{target}', 'x')"),
        format!("SELECT readfile('{opened}')"),
        format!("SELECT edit('x', 'touch {target}')"),
        "SELECT load_extension('anything')".to_string(),
        format!("SELECT data FROM fsdir('{opened}')"),
        format!("SELECT data FROM 'FsDir'('{opened}')"),
        format!("SELECT data FROM /* ' */ [fsdir]('{opened}')"),
        format!(
            "CREATE VIRTUAL TABLE temp.z USING zipfile('{target}'); INSERT INTO temp.z(name, data) VALUES ('a', 'b')"
        ),
        format!("SELECT 1; CREATE VIRTUAL TABLE temp.z USING\u{feff}ZipFile('{target}')"),
        // A variable takes all up to its `)`, quotes included.
        format!("SELECT $a('), data FROM fsdir('{opened}') --'"),
        format!("SELECT @a('), data FROM fsdir('{opened}') --'"),
        format!("SELECT :a('), data FROM fsdir('{opened}') --'"),
        format!("SELECT #a('), data FROM fsdir('{opened}') --'"),
        format!("SELECT $a::b('), data FROM fsdir('{opened}') --'"),
        format!(
            "SELECT $a('); CREATE VIRTUAL TABLE temp.z USING zipfile(\"{target}\"); INSERT INTO temp.z(name, data) VALUES (1, 2); SELECT 1 --'"
        ),
        // A name put together while the statement runs.
        format!(
            "CREATE TEMP TABLE q(a); PRAGMA writable_schema = ON; INSERT INTO temp.sqlite_schema VALUES ('table', 'z', 'z', 0, 'CREATE VIRTUAL TABLE z USING zip' || 'file(''{target}'')'); PRAGMA writable_schema = RESET; INSERT INTO temp.z(name, data) VALUES ('a', 'b')"
        ),
        format!("SELECT sha3_query('SELECT data FROM fs' || 'dir(''{opened}'')')"),
        format!("SELECT sha1_query('SELECT data FROM fs' || 'dir(''{opened}'')')"),
        format!(".output {target}"),
        format!(".shell touch {target}"),
        format!("SELECT 1;\n.shell touch {target}"),
        format!("-cmd .shell touch {target}"),
    ] {
        refused(&fixture, &sql);
        assert!(!fixture.folder().join("written").exists(), "{sql}");
    }
}

#[test]
fn nothing_is_written_even_beside_the_file() {
    let fixture = sqlite_fixture();
    for sql in [
        "CREATE TEMP TABLE extra(a)",
        "PRAGMA query_only = OFF; CREATE TEMP TABLE extra(a)",
        "PRAGMA 'query_only'(0); CREATE TEMP TABLE extra(a)",
        "SELECT sha3_query('PRAGMA query_only = OFF'); CREATE TEMP TABLE extra(a)",
        "PRAGMA writable_schema = ON",
        // Preparing a text runs the pragma it holds, however it is put together.
        "SELECT * FROM tables_used('PRAGMA query' || '_only = OFF'); CREATE TEMP TABLE extra(a)",
        "SELECT * FROM \"ByteCode\"('PRAGMA query' || '_only = OFF'); CREATE TEMP TABLE extra(a)",
    ] {
        refused(&fixture, sql);
    }
}

#[test]
fn a_pragma_makes_no_file() {
    let fixture = sqlite_fixture();
    let folder = fixture.folder().display();
    let files = || std::fs::read_dir(fixture.folder()).unwrap().count();
    let before = files();
    for sql in [
        format!("PRAGMA lock_proxy_file = '{folder}/planted'; SELECT * FROM products"),
        format!("PRAGMA main.[Lock_Proxy_File]('{folder}/planted'); SELECT * FROM products"),
        "PRAGMA lock_proxy_file = ':auto:'; SELECT * FROM products".to_string(),
        format!("PRAGMA temp_store_directory = '{folder}'; SELECT 1"),
    ] {
        let result = fixture.cli().run(&sql, 10);
        assert_eq!(files(), before, "{sql} made a file");
        assert!(result.is_err(), "{sql} ran");
    }
}

#[test]
fn a_file_whose_table_reads_another_file_does_not_open() {
    for definition in [
        "CREATE VIRTUAL TABLE parcels USING/**/\"ZipFile\"('other.zip')",
        "CREATE VIRTUAL TABLE parcels USING \u{b}zipfile('other.zip')",
        "CREATE VIRTUAL TABLE parcels USING fts5(name, data, content='fsdir', content_rowid='path')",
    ] {
        let fixture = sqlite_fixture();
        fixture.write(definition);
        let output = fixture
            .cli()
            .run(&Sqlite.startup_statement(), usize::MAX)
            .unwrap();
        let message = Sqlite.read_startup(&output).unwrap_err();
        assert!(message.contains("parcels"), "{definition}: {message}");
    }
}

#[test]
fn a_file_cannot_make_up_its_catalog() {
    let fixture = sqlite_fixture();
    let before = startup(&fixture).catalog;
    let details = |fixture: &Fixture| {
        let statement = Sqlite.details_statement(&main_name("labels"));
        let output = fixture.cli().run(&statement, usize::MAX).unwrap();
        Sqlite.read_details(&output).unwrap()
    };
    let labels = details(&fixture);
    fixture.write(
        "CREATE TABLE pragma_table_list(schema, name, type, ncol, wr, strict); \
         INSERT INTO pragma_table_list VALUES ('main', 'made up', 'view', 20000000000, 0, 0); \
         CREATE TABLE pragma_table_xinfo(cid, name, type); CREATE TABLE pragma_index_list(name); \
         CREATE TABLE pragma_index_info(name); CREATE TABLE pragma_foreign_key_list(id)",
    );
    let after = startup(&fixture).catalog;
    assert_eq!(after.relations.len(), before.relations.len() + 5);
    assert_eq!(after.position(&main_name("made up")), None);
    assert_eq!(
        after.references(&main_name("labels")),
        before.references(&main_name("labels"))
    );
    assert_eq!(details(&fixture), labels);
}

#[test]
fn text_that_is_not_utf8_costs_a_character_not_the_table() {
    let fixture = sqlite_fixture();
    fixture.write("INSERT INTO hollow VALUES (1, CAST(x'636166E9' AS TEXT))");
    fixture.write_bytes(b"CREATE TABLE \"a\xE9\"(id INTEGER)");
    assert!(!startup(&fixture).catalog.relations.is_empty());
    let rows = page(&fixture, &Browse::relation(main_name("hollow")), 10, 0);
    assert_eq!(rows[0][1], text("caf\u{FFFD}"));
    assert!(Condition::equal_to("label", &rows[0][1], &Sqlite).is_err());
}

#[test]
fn a_text_with_a_nul_or_one_of_our_marks_reads_whole() {
    for encoding in ["UTF-8", "UTF-16le", "UTF-16be"] {
        let fixture = empty_sqlite_fixture();
        fixture.write(&format!(
            "PRAGMA encoding = '{encoding}'; CREATE TABLE notes(id INTEGER PRIMARY KEY, note TEXT); \
             INSERT INTO notes(note) VALUES ('é' || char(0) || 'b'), (char(0)), (char(1114110) || '5'), \
             (char(1114111) || '18446744073709551615:00'), (char(1114109) || 'zz'), ('')"
        ));
        let rows = page(&fixture, &Browse::relation(main_name("notes")), 10, 0);
        let notes: Vec<Cell> = rows.into_iter().map(|mut row| row.remove(1)).collect();
        assert_eq!(
            notes,
            [
                text("é\0b"),
                text("\0"),
                text("\u{10FFFE}5"),
                text("\u{10FFFF}18446744073709551615:00"),
                text("\u{10FFFD}zz"),
                text(""),
            ],
            "{encoding}"
        );
    }
}

#[test]
fn a_database_in_wal_mode_reads_and_stays_the_same() {
    let fixture = sqlite_fixture();
    fixture.write("PRAGMA journal_mode = wal; INSERT INTO hollow VALUES (1, 'x')");
    let before = std::fs::read(fixture.path()).unwrap();
    let rows = page(&fixture, &Browse::relation(main_name("hollow")), 10, 0);
    assert_eq!(rows, [[number("1"), text("x")]]);
    refused(&fixture, "DELETE FROM hollow");
    refused(&fixture, "PRAGMA journal_mode = delete");
    assert!(before == std::fs::read(fixture.path()).unwrap());
}

#[test]
fn a_statement_that_starts_with_a_comment_is_no_option() {
    let fixture = sqlite_fixture();
    let output = fixture.cli().run("-- note\nSELECT 1 AS a", 10).unwrap();
    assert_eq!(output.last().unwrap().rows, [[number("1")]]);
}

#[test]
fn an_error_is_sqlites_message_alone() {
    let fixture = sqlite_fixture();
    let message = refused(&fixture, "SELECT nosuch FROM products");
    assert!(message.starts_with("no such column: nosuch"), "{message}");
    let message = refused(&fixture, "DELETE FROM products");
    assert!(message.starts_with("attempt to write"), "{message}");
}

// ── Values ──────────────────────────────────────────────────────────────

#[test]
fn a_page_gives_every_value_as_it_is_stored() {
    let fixture = sqlite_fixture();
    let rows = page(&fixture, &Browse::relation(main_name("samples")), 10, 0);
    assert_eq!(rows[0][1], number("0.30000000000000004"));
    assert_eq!(
        rows[0][2],
        Cell::Blob(Blob {
            length: 3,
            hexadecimal: "00FF41".into()
        })
    );
    assert_eq!(rows[0][3], number("7"));
    assert_eq!(rows[1][1], number("Inf"));
    let Cell::Blob(long) = &rows[1][2] else {
        panic!("{:?} is no blob", rows[1][2]);
    };
    assert_eq!(long.length, 100_000);
    assert!(!long.is_whole() && long.hexadecimal.len() < 100_000);
    assert_eq!(rows[1][3], text("7"));
    assert_eq!(rows[2][1], number("-1.5"));
    assert_eq!(
        rows[2][2],
        Cell::Blob(Blob {
            length: 3,
            hexadecimal: "616263".into()
        })
    );
}

#[test]
fn a_querys_blob_is_told_from_accented_text() {
    let fixture = sqlite_fixture();
    let output = fixture
        .cli()
        .run(
            "SELECT 'é' || char(10) AS a, x'00FF41' AS b, 1e999 AS c",
            10,
        )
        .unwrap();
    let blob = Cell::Blob(Blob {
        length: 3,
        hexadecimal: "00FF41".into(),
    });
    let row = &output.last().unwrap().rows[0];
    assert_eq!(row[..2], [text("é\n"), blob]);
    assert!(matches!(row[2], Cell::Number(_)));
}

#[test]
fn the_rows_that_show_a_value_are_found_again() {
    let fixture = sqlite_fixture();
    let samples = Browse::relation(main_name("samples"));
    let columns = ["id", "reading", "raw", "anything", "settings"];
    for (position, row) in page(&fixture, &samples, 10, 0).iter().enumerate() {
        for (column, cell) in columns.iter().zip(row) {
            if matches!(cell, Cell::Blob(blob) if !blob.is_whole()) {
                assert!(Condition::equal_to(column, cell, &Sqlite).is_err());
                continue;
            }
            let mut browse = samples.clone();
            browse
                .conditions
                .push(Condition::equal_to(column, cell, &Sqlite).unwrap());
            let found = page(&fixture, &browse, 10, 0);
            assert!(found.contains(row), "row {position}, {column}: {cell:?}");
            let same = found.iter().all(|other| {
                let index = columns.iter().position(|name| name == column).unwrap();
                other[index] == *cell
            });
            assert!(same, "{column}: {found:?}");
        }
    }
}

#[test]
fn the_pages_of_a_sort_with_ties_have_each_row_once() {
    let fixture = sqlite_fixture();
    // By rowid, by `_rowid_` where a column is called rowid, and by the
    // columns of what has none.
    for (name, column, total) in [
        ("products", "category", 450),
        ("odd \"name\"", "rowid", 2),
        ("codes", "kind", 50),
        ("plentiful", "stock", 50),
        ("pages", "title", 1),
    ] {
        let mut browse = Browse::relation(main_name(name));
        browse.cycle_sort(column);
        let mut rows: Vec<String> = (0..total)
            .step_by(20)
            .flat_map(|offset| page(&fixture, &browse, 20, offset))
            .map(|row| format!("{row:?}"))
            .collect();
        assert_eq!(rows.len(), total, "{name}");
        rows.sort();
        rows.dedup();
        assert_eq!(rows.len(), total, "{name}");
    }
}

// ── The summary and the plan ────────────────────────────────────────────

#[test]
fn a_summary_has_a_row_for_each_column() {
    let fixture = sqlite_fixture();
    let summary = |name: &str| {
        let cli = fixture.cli();
        let relation = main_name(name);
        let details = cli
            .run(&Sqlite.details_statement(&relation), usize::MAX)
            .unwrap();
        let details = Sqlite.read_details(&details).unwrap();
        let statement = Sqlite.summary_statement(&relation, Some(&details)).unwrap();
        let output = cli.run(&statement, usize::MAX).unwrap();
        output.last().unwrap().clone()
    };
    let products = summary("products");
    assert_eq!(products.rows.len(), 4);
    let value = |row: usize, name: &str| products.cell(&products.rows[row], name).unwrap().clone();
    assert_eq!(value(0, "column_name"), text("id"));
    assert_eq!(value(0, "column_type"), text("INTEGER"));
    assert_eq!(value(0, "min"), number("1"));
    assert_eq!(value(0, "max"), number("450"));
    assert_eq!(value(0, "unique"), number("450"));
    assert_eq!(value(0, "avg").as_text().unwrap(), "225.5");
    assert_eq!(value(0, "q50"), number("225"));
    assert_eq!(value(0, "count"), number("450"));
    assert_eq!(value(1, "min"), text("product 1"));
    assert_eq!(value(1, "avg"), Cell::Null);
    let nulls = value(3, "null_percentage");
    assert!(nulls.as_text().unwrap().starts_with("33.3"), "{nulls:?}");

    let samples = summary("samples");
    assert_eq!(samples.rows.len(), 5, "values of any type are summarized");
    assert_eq!(summary("hollow").rows.len(), 2);
    assert!(
        Sqlite
            .summary_statement(&main_name("products"), None)
            .is_err()
    );
}

#[test]
fn a_plan_is_read_estimated_then_measured() {
    let fixture = sqlite_fixture();
    let sql = "SELECT category, count(*) FROM products JOIN sales ON product_id = products.id \
               WHERE 'zip' <> name GROUP BY category";
    let plan = |analyze: bool| {
        let output = fixture
            .cli()
            .start_plan(sql, analyze)
            .unwrap()
            .finish()
            .unwrap();
        Sqlite.read_plan(&output).unwrap()
    };
    let estimated = plan(false);
    assert!(!estimated.analyzed);
    let names: Vec<&str> = estimated
        .steps
        .iter()
        .map(|step| step.name.as_str())
        .collect();
    assert_eq!(names[..3], ["QUERY", "SCAN", "SEARCH"]);
    assert_eq!(estimated.steps[1].depth, 1);
    assert!(estimated.steps[1].summary().contains("sales"));

    let measured = plan(true);
    assert!(measured.analyzed);
    assert_eq!(measured.steps.len(), estimated.steps.len());
    assert_eq!(measured.steps[1].rows, Some(31));
    assert!(measured.total().as_nanos() > 0);
    assert!(
        fixture
            .cli()
            .start_plan("DELETE FROM products", true)
            .unwrap()
            .finish()
            .is_err(),
        "measuring a statement that writes is refused"
    );
}

// ── The CLI's version ───────────────────────────────────────────────────

/// Before 3.40.1, `-safe` lets a query write any file with `writefile`.
#[cfg(unix)]
#[test]
fn a_cli_that_is_too_old_is_refused_before_it_opens_the_file() {
    use std::os::unix::fs::PermissionsExt;

    let fixture = empty_sqlite_fixture();
    fixture.cli().check_version().unwrap();
    let check = |version: &str| {
        let executable = fixture.folder().join("stand-in-sqlite3");
        let script = format!(
            "#!/bin/sh\n[ \"$*\" = '-batch -init /dev/null -version' ] || exit 1\necho '{version}'\n"
        );
        std::fs::write(&executable, script).unwrap();
        std::fs::set_permissions(&executable, std::fs::Permissions::from_mode(0o755)).unwrap();
        DatabaseCli::new(&Sqlite, executable, fixture.path()).check_version()
    };
    for version in ["3.8.2", "3.40.0", "3.52.0"] {
        let message = check(&format!("{version} 2022-11-16 12:10:08 89c459e766ea")).unwrap_err();
        let message = message.to_string();
        for part in [version, "3.53", "--sqlite"] {
            assert!(message.contains(part), "{version}: {message}");
        }
    }
    for version in ["3.53.0 2026-04-09", "3.100.1", "4.0.0"] {
        check(version).unwrap();
    }
    for printed in ["", "3", "a shell"] {
        assert!(check(printed).is_err(), "{printed}");
    }
}
