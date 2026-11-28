//! What is held in memory per security and which is due. No clocks, threads or I/O.

use super::{Dataset, Priority, Snapshot};
use crate::{CorporateActions, Error, Symbol};
use std::collections::HashMap;
use std::time::Duration;

/// The most securities kept in memory; the ones nobody demands go first, oldest first.
const CAPACITY: usize = 256;
/// The first wait after a failure that may pass; each further one is four times as long.
const FIRST_BACKOFF_MS: i64 = 30_000;
const MAX_BACKOFF_MS: i64 = 15 * 60 * 1_000;
/// The least a provider that is limiting requests is left alone.
const MIN_RATE_LIMIT_WAIT: Duration = Duration::from_secs(60);
/// A failure only the user can mend: not asked again until [`Entries::retry_failed`].
const NEVER: i64 = i64::MAX;

/// A security to work on, claimed by one worker.
pub(super) struct Job {
    pub(super) symbol: Symbol,
    pub(super) read_cache: bool,
    pub(super) generation: u64,
}

#[derive(Default)]
pub(super) struct Entry {
    snapshot: Snapshot,
    /// Live leases per [`Priority`].
    demand: [u32; 3],
    busy: bool,
    cache_read: bool,
    due_ms: i64,
    failures: u32,
    touched: u64,
}

impl Entry {
    fn priority(&self) -> Option<Priority> {
        [
            Priority::Interactive,
            Priority::Visible,
            Priority::Background,
        ]
        .into_iter()
        .find(|&priority| self.demand[priority as usize] > 0)
    }

    /// The cache answered. `fresh_until` is set when there is nothing to download yet.
    pub(super) fn cached(
        &mut self,
        dataset: Option<Dataset<CorporateActions>>,
        fresh_until: Option<i64>,
    ) {
        self.cache_read = true;
        self.snapshot.actions = dataset;
        if let Some(due) = fresh_until {
            self.due_ms = due;
        }
    }

    pub(super) fn downloaded(
        &mut self,
        dataset: Dataset<CorporateActions>,
        cache_error: Option<Error>,
        due_ms: i64,
    ) {
        self.cache_read = true;
        self.snapshot.actions = Some(dataset);
        self.snapshot.error = cache_error;
        self.failures = 0;
        self.due_ms = due_ms;
    }

    pub(super) fn failed(&mut self, error: Error, now_ms: i64) {
        self.failures = self.failures.saturating_add(1);
        self.due_ms = if let Error::RateLimited { retry_after, .. } = &error {
            let wait = retry_after.unwrap_or_default().max(MIN_RATE_LIMIT_WAIT);
            now_ms.saturating_add(i64::try_from(wait.as_millis()).unwrap_or(i64::MAX))
        } else if error.is_transient() {
            let factor = 4_i64.saturating_pow(self.failures.min(10) - 1);
            now_ms + FIRST_BACKOFF_MS.saturating_mul(factor).min(MAX_BACKOFF_MS)
        } else {
            NEVER
        };
        self.snapshot.error = Some(error);
    }
}

#[derive(Default)]
pub(super) struct Entries {
    map: HashMap<Symbol, Entry>,
    tick: u64,
    shut_down: bool,
}

impl Entries {
    pub(super) fn shut_down(&mut self) {
        self.shut_down = true;
    }

    pub(super) fn is_shut_down(&self) -> bool {
        self.shut_down
    }

    pub(super) fn demand(&mut self, symbol: &Symbol, priority: Priority) {
        self.tick += 1;
        let tick = self.tick;
        let entry = self.map.entry(symbol.clone()).or_default();
        entry.demand[priority as usize] += 1;
        entry.touched = tick;
        if !entry.cache_read {
            entry.snapshot.loading = true;
        }
        self.evict();
    }

    pub(super) fn release(&mut self, symbol: &Symbol, priority: Priority) {
        if let Some(entry) = self.map.get_mut(symbol) {
            let count = &mut entry.demand[priority as usize];
            *count = count.saturating_sub(1);
        }
    }

    fn evict(&mut self) {
        while self.map.len() > CAPACITY {
            let oldest = self
                .map
                .iter()
                .filter(|(_, entry)| entry.priority().is_none() && !entry.busy)
                .min_by_key(|(_, entry)| entry.touched)
                .map(|(symbol, _)| symbol.clone());
            let Some(oldest) = oldest else {
                return;
            };
            self.map.remove(&oldest);
        }
    }

    pub(super) fn snapshot(&self, symbol: &Symbol) -> Snapshot {
        self.map
            .get(symbol)
            .map(|entry| entry.snapshot.clone())
            .unwrap_or_default()
    }

    pub(super) fn get_mut(&mut self, symbol: &Symbol) -> Option<&mut Entry> {
        self.map.get_mut(symbol)
    }

    /// The most wanted security that is due, the longest overdue among equals.
    pub(super) fn claim(&mut self, now_ms: i64, generation: u64) -> Option<Job> {
        let (symbol, entry) = self
            .map
            .iter_mut()
            .filter(|(_, entry)| !entry.busy && entry.due_ms <= now_ms)
            .filter_map(|(symbol, entry)| {
                let priority = entry.priority()?;
                Some(((priority, std::cmp::Reverse(entry.due_ms)), symbol, entry))
            })
            .max_by_key(|(rank, _, _)| *rank)
            .map(|(_, symbol, entry)| (symbol, entry))?;
        entry.busy = true;
        entry.snapshot.loading = true;
        Some(Job {
            symbol: symbol.clone(),
            read_cache: !entry.cache_read,
            generation,
        })
    }

    pub(super) fn finish(&mut self, symbol: &Symbol) {
        if let Some(entry) = self.map.get_mut(symbol) {
            entry.busy = false;
            // Cleared while it ran: it is still due and still loading.
            entry.snapshot.loading = !entry.cache_read;
        }
    }

    /// When the next demanded security that no worker has is due.
    pub(super) fn next_due_ms(&self) -> Option<i64> {
        self.map
            .values()
            .filter(|entry| !entry.busy && entry.priority().is_some())
            .map(|entry| entry.due_ms)
            .min()
    }

    pub(super) fn retry_failed(&mut self) {
        for entry in self.map.values_mut() {
            if entry.snapshot.error.is_some() {
                entry.due_ms = 0;
                entry.failures = 0;
            }
        }
    }

    pub(super) fn forget(&mut self) {
        self.map
            .retain(|_, entry| entry.busy || entry.priority().is_some());
        for entry in self.map.values_mut() {
            *entry = Entry {
                demand: entry.demand,
                busy: entry.busy,
                touched: entry.touched,
                snapshot: Snapshot {
                    loading: true,
                    ..Snapshot::default()
                },
                ..Entry::default()
            };
        }
    }
}
