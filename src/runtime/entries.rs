//! What is held in memory per dataset and which is due. No clocks, threads or I/O.

use super::{Dataset, Part, Priority, Slot, Snapshot};
use crate::{CompanyFacts, CompanyFilings, CorporateActions, Error, Symbol};
use std::collections::HashMap;
use std::time::Duration;

/// The most datasets kept in memory; those not asked for longest go first.
const CAPACITY: usize = 512;
/// The first wait after a failure that may pass; each further one is four times as long.
const FIRST_BACKOFF_MS: i64 = 30_000;
const MAX_BACKOFF_MS: i64 = 15 * 60 * 1_000;
/// The least a provider that is limiting requests is left alone.
const MIN_RATE_LIMIT_WAIT: Duration = Duration::from_secs(60);
/// A security with no company may get one when EDGAR's list is renewed.
const NO_COMPANY_MS: i64 = 24 * 60 * 60 * 1_000;
/// A failure only the user can mend: not tried again until [`Entries::retry_failed`].
const NEVER: i64 = i64::MAX;

pub(super) type Key = (Symbol, Part);

/// What an entry holds, by its [`Part`].
#[derive(Clone)]
pub(super) enum Payload {
    Actions(Dataset<CorporateActions>),
    Filings(Dataset<CompanyFilings>),
    Facts(Dataset<CompanyFacts>),
}

/// A dataset to work on, claimed by one worker.
pub(super) struct Job {
    pub(super) key: Key,
    pub(super) read_cache: bool,
    pub(super) generation: u64,
}

#[derive(Default)]
pub(super) struct Entry {
    data: Option<Payload>,
    loading: bool,
    error: Option<Error>,
    /// Waiting for a worker, at this priority.
    queued: Option<Priority>,
    busy: bool,
    cache_read: bool,
    due_ms: i64,
    failures: u32,
    touched: u64,
}

impl Entry {
    /// The cache answered. `fresh_until` is set when there is nothing to download yet.
    pub(super) fn cached(&mut self, data: Option<Payload>, fresh_until: Option<i64>) {
        self.cache_read = true;
        self.data = data;
        if let Some(due) = fresh_until {
            self.due_ms = due;
        }
    }

    pub(super) fn downloaded(&mut self, data: Payload, cache_error: Option<Error>, due_ms: i64) {
        self.cache_read = true;
        self.data = Some(data);
        self.error = cache_error;
        self.failures = 0;
        self.due_ms = due_ms;
    }

    pub(super) fn failed(&mut self, error: Error, now_ms: i64) {
        self.cache_read = true;
        self.failures = self.failures.saturating_add(1);
        self.due_ms = match &error {
            Error::RateLimited { retry_after, .. } => {
                let wait = retry_after.unwrap_or_default().max(MIN_RATE_LIMIT_WAIT);
                now_ms.saturating_add(i64::try_from(wait.as_millis()).unwrap_or(i64::MAX))
            }
            // What was shown for a company that no longer is the security's must go.
            Error::NoCompany(_) => {
                self.data = None;
                now_ms + NO_COMPANY_MS
            }
            error if error.is_transient() => {
                let factor = 4_i64.saturating_pow(self.failures.min(10) - 1);
                now_ms + FIRST_BACKOFF_MS.saturating_mul(factor).min(MAX_BACKOFF_MS)
            }
            _ => NEVER,
        };
        self.error = Some(error);
    }

    fn slot<T>(&self, pick: impl Fn(&Payload) -> Option<Dataset<T>>) -> Slot<T> {
        Slot {
            data: self.data.as_ref().and_then(pick),
            loading: self.loading,
            error: self.error.clone(),
        }
    }
}

#[derive(Default)]
pub(super) struct Entries {
    map: HashMap<Key, Entry>,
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

    /// Notes that a dataset is wanted. Returns whether this queued work.
    pub(super) fn request(&mut self, key: Key, priority: Priority, now_ms: i64) -> bool {
        self.tick += 1;
        let tick = self.tick;
        let entry = self.map.entry(key).or_default();
        entry.touched = tick;
        let wanted = !entry.busy && (!entry.cache_read || now_ms >= entry.due_ms);
        let queued = wanted && entry.queued.is_none();
        if wanted {
            entry.queued = entry.queued.max(Some(priority));
            // On its way from this moment, not only once a worker has it.
            entry.loading = true;
        }
        self.evict();
        queued
    }

    fn evict(&mut self) {
        while self.map.len() > CAPACITY {
            let oldest = self
                .map
                .iter()
                .filter(|(_, entry)| entry.queued.is_none() && !entry.busy)
                .min_by_key(|(_, entry)| entry.touched)
                .map(|(key, _)| key.clone());
            let Some(oldest) = oldest else {
                return;
            };
            self.map.remove(&oldest);
        }
    }

    pub(super) fn snapshot(&self, symbol: &Symbol) -> Snapshot {
        let entry = |part| self.map.get(&(symbol.clone(), part));
        Snapshot {
            actions: entry(Part::Actions).map_or_else(Slot::default, |entry| {
                entry.slot(|data| match data {
                    Payload::Actions(dataset) => Some(dataset.clone()),
                    _ => None,
                })
            }),
            filings: entry(Part::Filings).map_or_else(Slot::default, |entry| {
                entry.slot(|data| match data {
                    Payload::Filings(dataset) => Some(dataset.clone()),
                    _ => None,
                })
            }),
            facts: entry(Part::Facts).map_or_else(Slot::default, |entry| {
                entry.slot(|data| match data {
                    Payload::Facts(dataset) => Some(dataset.clone()),
                    _ => None,
                })
            }),
        }
    }

    /// Facts held without the figures of the filing `accession` are due again, once they are
    /// older than `age_ms`.
    pub(super) fn hurry_facts(&mut self, symbol: &Symbol, accession: &str, age_ms: i64, now: i64) {
        if let Some(entry) = self.map.get_mut(&(symbol.clone(), Part::Facts))
            && let Some(Payload::Facts(held)) = &entry.data
            && now - held.fetched_at_ms >= age_ms
            && !held.value.includes(accession)
        {
            entry.due_ms = entry.due_ms.min(now);
        }
    }

    pub(super) fn get_mut(&mut self, key: &Key) -> Option<&mut Entry> {
        self.map.get_mut(key)
    }

    /// The most wanted queued dataset, the one asked for last among equals: what the user is
    /// looking at now.
    pub(super) fn claim(&mut self, generation: u64) -> Option<Job> {
        let (key, entry) = self
            .map
            .iter_mut()
            .filter_map(|(key, entry)| {
                let rank = (entry.queued?, entry.touched);
                Some((rank, key, entry))
            })
            .max_by_key(|(rank, _, _)| *rank)
            .map(|(_, key, entry)| (key, entry))?;
        entry.queued = None;
        entry.busy = true;
        entry.loading = true;
        Some(Job {
            key: key.clone(),
            read_cache: !entry.cache_read,
            generation,
        })
    }

    pub(super) fn finish(&mut self, key: &Key) {
        if let Some(entry) = self.map.get_mut(key) {
            entry.busy = false;
            entry.loading = false;
        }
    }

    pub(super) fn retry_failed(&mut self) {
        for entry in self.map.values_mut() {
            if entry.error.is_some() {
                entry.due_ms = 0;
                entry.failures = 0;
            }
        }
    }

    /// Drops everything. What a worker holds is kept, emptied, until it lets go.
    pub(super) fn forget(&mut self) {
        self.map.retain(|_, entry| entry.busy);
        for entry in self.map.values_mut() {
            *entry = Entry {
                busy: true,
                touched: entry.touched,
                ..Entry::default()
            };
        }
    }
}
