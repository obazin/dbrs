//! Encrypted DuckDB files. The CLI takes no password: only `ATTACH` does, which
//! `-safe` refuses. So the run of an encrypted file is
//!
//! ```sh
//! duckdb -bail -no-init -json :memory: -f /dev/stdin -cmd "$LOCK" -cmd .safe_mode -c <sql>
//! ```
//!
//! - the statements read from standard input attach the file, read-only, with
//!   its password ([`unlock_statements`]);
//! - `LOCK` then turns off file system access, takes the local file system
//!   away and locks the configuration. Without the file system gone, DuckDB
//!   would let the file be detached and attached again to write;
//! - `.safe_mode` turns off the dot commands that reach outside, as `-safe` does.
//!
//! The locks are arguments, so that a run whose password never comes is locked
//! all the same, and `-bail` stops one whose file did not open.

use std::ffi::OsString;
use std::fs::File;
use std::io::{self, Read};
use std::path::Path;

use crate::core::cli::QueryError;
use crate::core::password::Password;
use crate::core::sql::{quote_identifier, quote_literal};

/// What makes the run as locked as `-safe` does, once the file is open.
const LOCK: &str = "SET enable_external_access = false; \
                    SET disabled_filesystems = 'LocalFileSystem'; \
                    SET lock_configuration = true";

/// Where the header keeps its flags: after a checksum of 8 bytes, `DUCK`, and
/// the version of the storage in 8 bytes. The first bit says it is encrypted.
const FLAGS_OFFSET: usize = 20;

/// Whether the file at `path` is a DuckDB database that needs a password.
pub fn is_encrypted(path: &Path) -> io::Result<bool> {
    let header = read_header(path)?;
    let flags = header.get(FLAGS_OFFSET).copied().unwrap_or(0);
    Ok(is_duckdb_header(&header) && flags & 1 == 1)
}

/// Whether the file at `path` is a DuckDB database, encrypted or not.
pub fn is_duckdb_file(path: &Path) -> io::Result<bool> {
    Ok(is_duckdb_header(&read_header(path)?))
}

fn read_header(path: &Path) -> io::Result<Vec<u8>> {
    let mut header = Vec::new();
    File::open(path)?
        .take(FLAGS_OFFSET as u64 + 1)
        .read_to_end(&mut header)?;
    Ok(header)
}

fn is_duckdb_header(header: &[u8]) -> bool {
    header.get(8..12) == Some(b"DUCK")
}

/// Whether `error` says that the password is not the file's.
pub fn is_wrong_password(error: &QueryError) -> bool {
    let QueryError::Database(message) = error else {
        return false;
    };
    ["Wrong encryption key", "Not a valid key"]
        .iter()
        .any(|refusal| message.contains(refusal))
}

/// The arguments to run `sql` once the file has been opened by
/// [`unlock_statements`].
pub fn arguments(sql: &str) -> Vec<OsString> {
    let mut arguments: Vec<OsString> = ["-bail", "-no-init", "-json", ":memory:"]
        .map(OsString::from)
        .to_vec();
    arguments.extend(["-f", "/dev/stdin", "-cmd", LOCK, "-cmd", ".safe_mode"].map(OsString::from));
    arguments.extend(["-c".into(), sql.into()]);
    arguments
}

/// The statements that open `database` read-only with its password, and leave
/// it alone in the run, so that no name of a query is looked up elsewhere. The
/// run is not locked yet: nothing is let load an extension.
pub fn unlock_statements(database: &Path, password: &Password) -> String {
    let name = quote_identifier(&attached_name(database));
    format!(
        "SET autoinstall_known_extensions = false;\n\
         SET autoload_known_extensions = false;\n\
         ATTACH {} AS {name} (TYPE duckdb, READ_ONLY, ENCRYPTION_KEY {});\n\
         USE {name}.main;\n\
         DETACH memory;\n",
        quote_literal(&database.to_string_lossy()),
        quote_literal(&key_text(password.reveal()))
    )
}

/// The name DuckDB gives a file it opens: the file's, up to its first `.`,
/// except for the names of its own databases.
fn attached_name(database: &Path) -> String {
    let file_name = database.file_name().unwrap_or_default().to_string_lossy();
    let name = file_name.split('.').next().unwrap_or_default();
    if ["", "main", "memory", "system", "temp"].contains(&name.to_lowercase().as_str()) {
        format!("{name}_db")
    } else {
        name.to_string()
    }
}

/// `typed` as DuckDB reads a key: ASCII characters, any other byte as `\xC3`.
/// A `\` that starts no such byte is itself. DuckDB would refuse either, with
/// a message that holds the password.
fn key_text(typed: &str) -> String {
    let bytes = typed.as_bytes();
    let is_written_byte = |position: usize| {
        let digits = bytes.get(position + 2..position + 4);
        bytes.get(position + 1) == Some(&b'x')
            && digits.is_some_and(|digits| digits.iter().all(u8::is_ascii_hexdigit))
    };
    bytes
        .iter()
        .enumerate()
        .map(|(position, byte)| match byte {
            b'\\' if is_written_byte(position) => "\\".to_string(),
            b' '..=b'~' if *byte != b'\\' => char::from(*byte).to_string(),
            byte => format!("\\x{byte:02X}"),
        })
        .collect()
}

/// `printed` without the lines `.safe_mode` starts it with: it sets again what
/// `LOCK` has locked, and says that it cannot.
pub fn without_lock_notices(printed: &str) -> &str {
    let mut message = printed;
    while message.starts_with("Failed to execute query \"SET ") {
        message = message.split_once('\n').map_or("", |(_, rest)| rest);
    }
    message
}

/// `message` with what DuckDB leaves out: that dbrs opens the default cipher
/// only, the other not showing that a file was altered, and that the disk is
/// closed, to a sort that does not fit in memory too.
pub fn explained(message: &str) -> String {
    if message.contains("without explicitly specifying the encryption cipher") {
        return "the file is encrypted with another cipher than GCM: dbrs does not open it"
            .to_string();
    }
    if message.contains("File system LocalFileSystem has been disabled") {
        return format!(
            "{message}\n\nA query of an encrypted file reaches no other file, nor the disk for \
             what does not fit in memory."
        );
    }
    message.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_key_holds_ascii_and_written_bytes_only() {
        assert_eq!(key_text("open 'sesame'"), "open 'sesame'");
        assert_eq!(key_text("é\t"), "\\xC3\\xA9\\x09");
        assert_eq!(key_text(r"\xC3\xA9"), r"\xC3\xA9");
        assert_eq!(key_text(r"\q \x4 \"), r"\x5Cq \x5Cx4 \x5C");
    }

    #[test]
    fn the_file_is_attached_under_its_name_unless_duckdb_has_it() {
        let name = |path: &str| attached_name(Path::new(path));
        assert_eq!(name("/data/shop.2026.duckdb"), "shop");
        assert_eq!(name("Memory.duckdb"), "Memory_db");
        assert_eq!(name(".duckdb"), "_db");
        let statements = unlock_statements(Path::new("it's.db"), &Password::new("a'b"));
        let attach =
            "ATTACH 'it''s.db' AS \"it's\" (TYPE duckdb, READ_ONLY, ENCRYPTION_KEY 'a''b');";
        assert!(statements.contains(attach), "{statements}");
        assert!(statements.contains("USE \"it's\".main;"), "{statements}");
    }

    #[test]
    fn the_notices_of_the_lock_are_left_out_of_a_message() {
        let printed = "Failed to execute query \"SET a=false\": locked\n\
                       Failed to execute query \"SET b=true\": locked\nBinder Error: x\ny";
        assert_eq!(without_lock_notices(printed), "Binder Error: x\ny");
        assert_eq!(without_lock_notices("Failed to execute query \"SET a"), "");
        assert_eq!(without_lock_notices("Parser Error: y"), "Parser Error: y");
    }
}
