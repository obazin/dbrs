//! What every database engine shares: [`engine`] says what one has to answer,
//! [`cli`] runs its CLI, one read-only process per query, [`runner`] keeps
//! those off the interface thread, and [`query_output`] parses what they
//! print. [`version`] is which CLIs will do. [`catalog`] and [`plan`] are what an engine reads into, and [`sql`]
//! is the SQL they have in common.
//!
//! Nothing here names an engine: an engine's module builds on this one, not the
//! other way round.

pub mod catalog;
pub mod cli;
pub mod engine;
pub mod password;
pub mod plan;
pub mod query_output;
pub mod runner;
pub mod sql;
pub mod version;
