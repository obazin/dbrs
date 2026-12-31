//! Runs queries in the background, one slot per thing the screen shows.
//!
//! Each slot (the selected relation's details, the rows on screen and their
//! count, the summary, the plan, the counts of referencing rows and of the
//! tables' rows) holds at most
//! one running query. A new query in a slot cancels the one before it, and a
//! result that arrives for a query no longer current is dropped, so the screen
//! only ever shows the answer to the latest question. Dropping the runner, even
//! in a panic, kills what still runs.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::{Duration, Instant};

use super::cli::{CancelHandle, DatabaseCli, QueryError, RunningQuery};
use super::query_output::QueryOutput;

/// What a query is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Slot {
    /// The structure of the current relation.
    Details,
    /// The rows on screen: a relation's page, or a query's result.
    Rows,
    /// How many rows the statement on screen has in all.
    Count,
    Summary,
    Plan,
    /// How many rows reference the selected one, for each foreign key.
    References,
    /// How many rows the tables have, for the schema panel.
    Estimates,
}

/// A finished query.
#[derive(Debug)]
pub struct Completion {
    pub slot: Slot,
    pub elapsed: Duration,
    pub result: Result<QueryOutput, QueryError>,
}

struct Ticketed {
    ticket: u64,
    completion: Completion,
}

struct Running {
    ticket: u64,
    cancel: Option<CancelHandle>,
    started: Instant,
}

pub struct Runner {
    cli: Arc<DatabaseCli>,
    sender: Sender<Ticketed>,
    receiver: Receiver<Ticketed>,
    running: HashMap<Slot, Running>,
    next_ticket: u64,
}

impl Runner {
    pub fn new(cli: DatabaseCli) -> Runner {
        let (sender, receiver) = mpsc::channel();
        Runner {
            cli: Arc::new(cli),
            sender,
            receiver,
            running: HashMap::new(),
            next_ticket: 0,
        }
    }

    pub fn cli(&self) -> &DatabaseCli {
        &self.cli
    }

    /// Starts `sql` in `slot`, cancelling what ran there.
    pub fn submit(&mut self, slot: Slot, sql: String, row_limit: usize) {
        self.replace(slot, |cli| cli.start(&sql, row_limit));
    }

    /// As [`Runner::submit`], for the plan of `sql`
    /// ([`DatabaseCli::start_plan`]).
    pub fn submit_plan(&mut self, slot: Slot, sql: &str, analyze: bool) {
        self.replace(slot, |cli| cli.start_plan(sql, analyze));
    }

    /// Cancels what runs in `slot` and puts there the query `start` starts.
    fn replace(
        &mut self,
        slot: Slot,
        start: impl FnOnce(&DatabaseCli) -> Result<RunningQuery, QueryError>,
    ) {
        self.cancel(slot);
        self.next_ticket += 1;
        let ticket = self.next_ticket;
        let started = Instant::now();
        let sender = self.sender.clone();
        match start(&self.cli) {
            Ok(query) => {
                let cancel = query.cancel_handle();
                thread::spawn(move || {
                    let result = query.finish();
                    let completion = Completion {
                        slot,
                        elapsed: started.elapsed(),
                        result,
                    };
                    let _ = sender.send(Ticketed { ticket, completion });
                });
                self.running.insert(
                    slot,
                    Running {
                        ticket,
                        cancel: Some(cancel),
                        started,
                    },
                );
            }
            Err(error) => {
                let completion = Completion {
                    slot,
                    elapsed: started.elapsed(),
                    result: Err(error),
                };
                let _ = sender.send(Ticketed { ticket, completion });
                self.running.insert(
                    slot,
                    Running {
                        ticket,
                        cancel: None,
                        started,
                    },
                );
            }
        }
    }

    /// Stops the query running in `slot`, if any; its result never arrives.
    pub fn cancel(&mut self, slot: Slot) {
        if let Some(running) = self.running.remove(&slot)
            && let Some(cancel) = running.cancel
        {
            cancel.cancel();
        }
    }

    pub fn cancel_all(&mut self) {
        let slots: Vec<Slot> = self.running.keys().copied().collect();
        for slot in slots {
            self.cancel(slot);
        }
    }

    pub fn is_running(&self, slot: Slot) -> bool {
        self.running.contains_key(&slot)
    }

    pub fn any_running(&self) -> bool {
        !self.running.is_empty()
    }

    /// How long the query in `slot` has been running.
    pub fn running_for(&self, slot: Slot) -> Option<Duration> {
        self.running
            .get(&slot)
            .map(|running| running.started.elapsed())
    }

    /// The queries finished since the last call, current ones only.
    pub fn poll(&mut self) -> Vec<Completion> {
        let mut completions = Vec::new();
        while let Ok(ticketed) = self.receiver.try_recv() {
            let slot = ticketed.completion.slot;
            let current = self
                .running
                .get(&slot)
                .is_some_and(|running| running.ticket == ticketed.ticket);
            if current {
                self.running.remove(&slot);
                completions.push(ticketed.completion);
            }
        }
        completions
    }
}

impl Drop for Runner {
    fn drop(&mut self) {
        self.cancel_all();
    }
}
