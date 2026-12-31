//! The password of an encrypted file, kept in memory for as long as the file
//! is open: each query is a process of its own, and each needs it.
//!
//! It reaches the CLI through its standard input only. Arguments show to every
//! user of the machine, and the environment to every program of this one.

use std::fmt;

#[derive(Clone, PartialEq, Eq)]
pub struct Password(String);

impl Password {
    pub fn new(typed: impl Into<String>) -> Password {
        Password(typed.into())
    }

    /// The password itself: for the CLI's standard input, and nowhere else.
    pub fn reveal(&self) -> &str {
        &self.0
    }
}

/// Never the password: a value that holds one can be printed.
impl fmt::Debug for Password {
    fn fmt(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
        formatter.write_str("Password(…)")
    }
}
