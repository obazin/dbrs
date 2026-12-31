//! What keeps a run of the CLI off the disk once the file is open, given as
//! arguments before the query's:
//!
//! - `LOCK` turns off file system access (`COPY … TO`, `ATTACH`, `read_csv`,
//!   installing extensions), takes the local file system away and locks the
//!   configuration, so that no statement turns them back on;
//! - `.safe_mode` turns off the dot commands that reach outside (`.shell`,
//!   `.output`).
//!
//! `-safe` alone does not take the file system away: DuckDB keeps the paths of
//! the opened file in reach, and `COPY … TO` writes over it, `-readonly` or not.
//! The two do not go together, `-safe` locking the configuration first.
//!
//! The run needs `-bail`, which stops it before the query when a lock fails.

use std::ffi::OsString;

const LOCK: &str = "SET enable_external_access = false; \
                    SET disabled_filesystems = 'LocalFileSystem'; \
                    SET lock_configuration = true";

/// The arguments that lock the run, then run `sql`.
pub fn locked_query(sql: &str) -> [OsString; 6] {
    ["-cmd", LOCK, "-cmd", ".safe_mode", "-c", sql].map(OsString::from)
}

/// `printed` without the lines `.safe_mode` starts it with: it sets again what
/// `LOCK` has locked, and says that it cannot.
pub fn without_notices(printed: &str) -> &str {
    let mut message = printed;
    while message.starts_with("Failed to execute query \"SET ") {
        message = message.split_once('\n').map_or("", |(_, rest)| rest);
    }
    message
}

/// What to add to a message about the file system being off: a sort that does
/// not fit in memory gets it too, and names no file.
pub fn explanation(message: &str) -> Option<&'static str> {
    message
        .contains("File system LocalFileSystem has been disabled")
        .then_some("A query reaches no other file, nor the disk for what does not fit in memory.")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_notices_of_the_lock_are_left_out_of_a_message() {
        let printed = "Failed to execute query \"SET a=false\": locked\n\
                       Failed to execute query \"SET b=true\": locked\nBinder Error: x\ny";
        assert_eq!(without_notices(printed), "Binder Error: x\ny");
        assert_eq!(without_notices("Failed to execute query \"SET a"), "");
        assert_eq!(without_notices("Parser Error: y"), "Parser Error: y");
    }
}
