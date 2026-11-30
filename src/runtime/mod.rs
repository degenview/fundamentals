//! The service: what is asked for, when it is fetched again, and what is known now.
//!
//! A caller asks for a security each time it is about to show it. Nothing is fetched that is not
//! asked for, and nothing is scheduled: when nobody asks, nothing happens. Workers read the cache
//! first and publish that, then download what is stale. Data that was good stays until newer data
//! replaces it: a failed download adds an error beside it, and a later request tries again.

mod entries;
mod loads;

use crate::lock::lock;
use crate::pace::Pacer;
use crate::sec::{Sec, TickerList};
use crate::store::{Store, Table};
use crate::{
    AlpacaCredentials, Clock, CompanyFacts, CompanyFilings, CorporateActions, Error, SecContact,
    Symbol, Transport,
};
use entries::{Entries, Job, Payload};
use loads::{ACTIONS_TTL_MS, FACTS_TTL_MS, FILINGS_TTL_MS, dataset, is_fresh};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

const WORKERS: usize = 2;
/// Alpaca's free plan allows 200 requests a minute.
const ALPACA_GAP: Duration = Duration::from_millis(300);

/// What the service is built from.
pub struct Config {
    /// The cache's own directory. Everything in it may be deleted by [`Fundamentals::clear`].
    pub cache_dir: PathBuf,
    /// The network.
    pub transport: Arc<dyn Transport>,
    /// The user's Alpaca keys.
    pub alpaca: Arc<dyn AlpacaCredentials>,
    /// The user's contact address for the SEC.
    pub sec: Arc<dyn SecContact>,
    /// What the application is, for the SEC's `User-Agent`: `DegenView/1.2.3`.
    pub product: String,
    /// The time.
    pub clock: Arc<dyn Clock>,
    /// Called from a worker thread each time a snapshot changes.
    pub on_change: Arc<dyn Fn() + Send + Sync>,
}

/// How much a security is wanted: what the user is looking at goes first.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum Priority {
    /// Wanted, not looked at.
    Background,
    /// Visible, in a list.
    Visible,
    /// The user is looking at it.
    Interactive,
}

/// A value and when its provider gave it.
#[derive(Debug)]
pub struct Dataset<T> {
    /// The data.
    pub value: Arc<T>,
    /// Milliseconds since the Unix epoch.
    pub fetched_at_ms: i64,
}

impl<T> Clone for Dataset<T> {
    fn clone(&self) -> Self {
        Self {
            value: self.value.clone(),
            fetched_at_ms: self.fetched_at_ms,
        }
    }
}

/// Which dataset of a security is wanted.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum Part {
    /// Dividends and splits, from Alpaca.
    Actions,
    /// The company and its filings, from SEC EDGAR.
    Filings,
    /// The company's reported figures, from SEC EDGAR's XBRL facts.
    Facts,
}

/// What is known about one dataset now.
#[derive(Debug)]
pub struct Slot<T> {
    /// From the cache or the last download.
    pub data: Option<Dataset<T>>,
    /// The cache is being read or a download is on its way.
    pub loading: bool,
    /// Why the last download failed. `data` may still hold older data.
    pub error: Option<Error>,
}

impl<T> Default for Slot<T> {
    fn default() -> Self {
        Self {
            data: None,
            loading: false,
            error: None,
        }
    }
}

impl<T> Clone for Slot<T> {
    fn clone(&self) -> Self {
        Self {
            data: self.data.clone(),
            loading: self.loading,
            error: self.error.clone(),
        }
    }
}

/// What is known about one security now.
#[derive(Clone, Debug, Default)]
pub struct Snapshot {
    /// Dividends and splits.
    pub actions: Slot<CorporateActions>,
    /// The company and its filings.
    pub filings: Slot<CompanyFilings>,
    /// The figures it reported.
    pub facts: Slot<CompanyFacts>,
}

struct Inner {
    config: Config,
    store: Mutex<Store>,
    entries: Mutex<Entries>,
    wake: Condvar,
    revision: AtomicU64,
    /// Raised by [`Fundamentals::clear`]: a download that began before it is thrown away.
    generation: AtomicU64,
    alpaca_pace: Pacer,
    sec: Sec,
    /// EDGAR's ticker list.
    tickers: Mutex<Option<HeldTickers>>,
}

/// The ticker list in memory, when it was fetched and the generation of the cache it belongs to.
/// Its lock is held across a download, so a clear does not take it: a list from before one is
/// told by its generation.
struct HeldTickers {
    generation: u64,
    fetched_at: i64,
    list: Arc<TickerList>,
}

/// Stops the workers when the last [`Fundamentals`] is dropped.
struct Owner(Arc<Inner>);

impl Drop for Owner {
    fn drop(&mut self) {
        lock(&self.0.entries).shut_down();
        self.0.wake.notify_all();
    }
}

/// The service. Cheap to clone; no method blocks on the network or the disk except
/// [`Fundamentals::clear`].
#[derive(Clone)]
pub struct Fundamentals {
    owner: Arc<Owner>,
}

impl Fundamentals {
    /// Starts the service. Touches neither disk nor network until something is asked for.
    pub fn new(config: Config) -> Self {
        let inner = Arc::new(Inner {
            store: Mutex::new(Store::new(config.cache_dir.clone())),
            config,
            entries: Mutex::new(Entries::default()),
            wake: Condvar::new(),
            revision: AtomicU64::new(0),
            generation: AtomicU64::new(0),
            alpaca_pace: Pacer::new(ALPACA_GAP),
            sec: Sec::new(),
            tickers: Mutex::new(None),
        });
        for number in 0..WORKERS {
            let worker = inner.clone();
            // A machine that cannot start a thread cannot run the application either.
            std::thread::Builder::new()
                .name(format!("fundamentals-{number}"))
                .spawn(move || worker.work())
                .expect("start a worker thread");
        }
        Self {
            owner: Arc::new(Owner(inner)),
        }
    }

    fn inner(&self) -> &Arc<Inner> {
        &self.owner.0
    }

    /// Asks for one dataset of `symbol`. Cheap and idempotent: call it every time the data is
    /// about to be shown, such as once a frame. Work is queued only when nothing has been read yet
    /// or what is there is stale.
    pub fn request(&self, symbol: &Symbol, part: Part, priority: Priority) {
        let inner = self.inner();
        let now = inner.config.clock.now_ms();
        if lock(&inner.entries).request((symbol.clone(), part), priority, now) {
            inner.wake.notify_one();
        }
    }

    /// What is known about `symbol` now, from memory. A security nobody asked for is empty.
    pub fn snapshot(&self, symbol: &Symbol) -> Snapshot {
        lock(&self.inner().entries).snapshot(symbol)
    }

    /// Rises each time any snapshot changes.
    pub fn revision(&self) -> u64 {
        self.inner().revision.load(Ordering::Acquire)
    }

    /// Lets everything that failed be tried again by its next request, without waiting. Call it
    /// when the user saved keys or the connection came back.
    pub fn retry(&self) {
        lock(&self.inner().entries).retry_failed();
        self.inner().changed();
    }

    /// Deletes the cache and forgets what is in memory. The next request downloads again.
    pub fn clear(&self) -> Result<(), Error> {
        let inner = self.inner();
        let cleared = {
            let mut store = lock(&inner.store);
            inner.generation.fetch_add(1, Ordering::AcqRel);
            store.clear()
        };
        lock(&inner.entries).forget();
        inner.changed();
        cleared
    }
}

impl Inner {
    fn work(&self) {
        loop {
            let job = {
                let mut entries = lock(&self.entries);
                loop {
                    if entries.is_shut_down() {
                        return;
                    }
                    let generation = self.generation.load(Ordering::Acquire);
                    if let Some(job) = entries.claim(generation) {
                        break job;
                    }
                    entries = self
                        .wake
                        .wait(entries)
                        .unwrap_or_else(PoisonError::into_inner);
                }
            };
            self.run(&job);
            lock(&self.entries).finish(&job.key);
            self.changed();
        }
    }

    fn run(&self, job: &Job) {
        let (symbol, part) = &job.key;
        let (table, ttl) = match part {
            Part::Actions => (Table::Actions, ACTIONS_TTL_MS),
            Part::Filings => (Table::Filings, FILINGS_TTL_MS),
            Part::Facts => (Table::Facts, FACTS_TTL_MS),
        };
        if job.read_cache {
            let cached = self.cached(job.generation, symbol, table);
            let now = self.config.clock.now_ms();
            let fresh_until = cached
                .as_ref()
                .filter(|(at, _)| is_fresh(*at, ttl, now))
                .map(|(at, _)| at + ttl);
            self.publish(job, |entry| {
                entry.cached(cached.map(|(_, data)| data), fresh_until)
            });
            if fresh_until.is_some() {
                return;
            }
        }
        let outcome = match part {
            Part::Actions => self.download_actions(symbol).map(|actions| {
                self.keep(job, table, &actions)
                    .map(|(now, error)| (Payload::Actions(dataset(actions, now)), error, now + ttl))
            }),
            Part::Filings => self.download_filings(job.generation, symbol).map(|stored| {
                self.keep(job, table, &stored).map(|(now, error)| {
                    self.hurry_facts(symbol, &stored.company, now);
                    (
                        Payload::Filings(dataset(stored.company, now)),
                        error,
                        now + ttl,
                    )
                })
            }),
            Part::Facts => self
                .download_facts(job.generation, symbol)
                .map(|(facts, complete)| {
                    self.keep(job, table, &facts).map(|(now, error)| {
                        // EDGAR adds a new report's figures a while after the report itself.
                        let ttl = if complete { ttl } else { FILINGS_TTL_MS };
                        (Payload::Facts(dataset(facts, now)), error, now + ttl)
                    })
                }),
        };
        match outcome {
            Ok(Some((data, cache_error, due))) => {
                self.publish(job, |entry| entry.downloaded(data, cache_error, due));
            }
            // The cache was cleared while this ran.
            Ok(None) => {}
            Err(error) => {
                if matches!(error, Error::NoCompany(_))
                    && let Some(mut store) = self.store_of(job.generation)
                {
                    let _ = store.remove(symbol.as_str(), table);
                }
                let now = self.config.clock.now_ms();
                self.publish(job, |entry| entry.failed(error, now));
            }
        }
    }

    /// The cache, for a job that began at `generation`: `None` once it was cleared since. The one
    /// way a job reaches the file, as even a read would create it again.
    fn store_of(&self, generation: u64) -> Option<MutexGuard<'_, Store>> {
        // Cleared under this lock, so the check holds for as long as the guard does.
        let store = lock(&self.store);
        (self.generation.load(Ordering::Acquire) == generation).then_some(store)
    }

    /// Writes a download to the cache unless it was cleared meanwhile. Returns when, and why it
    /// could not be written.
    fn keep<T: serde::Serialize>(
        &self,
        job: &Job,
        table: Table,
        value: &T,
    ) -> Option<(i64, Option<Error>)> {
        let now = self.config.clock.now_ms();
        let mut store = self.store_of(job.generation)?;
        Some((
            now,
            store.write(job.key.0.as_str(), table, now, value).err(),
        ))
    }

    /// Applies `change` unless the cache was cleared since the job began.
    fn publish(&self, job: &Job, change: impl FnOnce(&mut entries::Entry)) {
        {
            let mut entries = lock(&self.entries);
            if self.generation.load(Ordering::Acquire) != job.generation {
                return;
            }
            let Some(entry) = entries.get_mut(&job.key) else {
                return;
            };
            change(entry);
        }
        self.changed();
    }

    fn changed(&self) {
        self.revision.fetch_add(1, Ordering::AcqRel);
        (self.config.on_change)();
    }
}

#[cfg(test)]
mod tests;
