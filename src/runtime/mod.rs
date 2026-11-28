//! The service: what is demanded, when it is fetched again, and what is known now.
//!
//! A security is demanded by holding a [`Lease`]. Workers read its cache first and publish that,
//! then fetch what is stale. Data that was good stays until newer data replaces it: a failed
//! download adds an error beside it and is retried later.

mod entries;

use crate::lock::lock;
use crate::pace::Pacer;
use crate::store::{Part, Store};
use crate::{AlpacaCredentials, Clock, CorporateActions, Day, Error, Provider, Symbol, Transport};
use entries::{Entries, Job};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, PoisonError, Weak};
use std::time::Duration;

const WORKERS: usize = 2;
/// How long corporate actions are fresh.
const ACTIONS_TTL_MS: i64 = 60 * 60 * 1_000;
/// Alpaca's free plan allows 200 requests a minute.
const ALPACA_GAP: Duration = Duration::from_millis(300);
/// The longest a worker sleeps before looking again, so a clock that jumps (a machine that slept)
/// is noticed.
const MAX_NAP: Duration = Duration::from_secs(60);

/// What the service is built from.
pub struct Config {
    /// The cache's own directory. Everything in it may be deleted by [`Fundamentals::clear`].
    pub cache_dir: PathBuf,
    /// The network.
    pub transport: Arc<dyn Transport>,
    /// The user's Alpaca keys.
    pub alpaca: Arc<dyn AlpacaCredentials>,
    /// The time.
    pub clock: Arc<dyn Clock>,
    /// Called from a worker thread each time a snapshot changes.
    pub on_change: Arc<dyn Fn() + Send + Sync>,
}

/// How much a security is wanted: what is on screen goes first.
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

/// What is known about one security now.
#[derive(Clone, Debug, Default)]
pub struct Snapshot {
    /// Dividends and splits, from the cache or the last download.
    pub actions: Option<Dataset<CorporateActions>>,
    /// The cache is being read or a download is on its way.
    pub loading: bool,
    /// Why the last download failed. `actions` may still hold older data.
    pub error: Option<Error>,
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

/// Keeps one security refreshed while it is held.
#[must_use = "a lease that is dropped at once demands nothing"]
pub struct Lease {
    inner: Weak<Inner>,
    symbol: Symbol,
    priority: Priority,
}

impl Drop for Lease {
    fn drop(&mut self) {
        if let Some(inner) = self.inner.upgrade() {
            lock(&inner.entries).release(&self.symbol, self.priority);
        }
    }
}

impl Fundamentals {
    /// Starts the service. Touches neither disk nor network until something is demanded.
    pub fn new(config: Config) -> Self {
        let inner = Arc::new(Inner {
            store: Mutex::new(Store::new(config.cache_dir.clone())),
            config,
            entries: Mutex::new(Entries::default()),
            wake: Condvar::new(),
            revision: AtomicU64::new(0),
            generation: AtomicU64::new(0),
            alpaca_pace: Pacer::new(ALPACA_GAP),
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

    /// Asks for `symbol` to be loaded and kept fresh until the lease is dropped.
    pub fn demand(&self, symbol: &Symbol, priority: Priority) -> Lease {
        lock(&self.inner().entries).demand(symbol, priority);
        self.inner().wake.notify_all();
        Lease {
            inner: Arc::downgrade(self.inner()),
            symbol: symbol.clone(),
            priority,
        }
    }

    /// What is known about `symbol` now, from memory. A security nobody demanded is empty.
    pub fn snapshot(&self, symbol: &Symbol) -> Snapshot {
        lock(&self.inner().entries).snapshot(symbol)
    }

    /// Rises each time any snapshot changes.
    pub fn revision(&self) -> u64 {
        self.inner().revision.load(Ordering::Acquire)
    }

    /// Asks again for everything that failed, without waiting. Call it when the user saved keys
    /// or the connection came back.
    pub fn retry(&self) {
        lock(&self.inner().entries).retry_failed();
        self.inner().wake.notify_all();
    }

    /// Deletes the cache and forgets what is in memory. What is demanded is downloaded again.
    pub fn clear(&self) -> Result<(), Error> {
        let inner = self.inner();
        let cleared = {
            let mut store = lock(&inner.store);
            inner.generation.fetch_add(1, Ordering::AcqRel);
            store.clear()
        };
        lock(&inner.entries).forget();
        inner.changed();
        inner.wake.notify_all();
        cleared
    }

    /// Makes the workers look at the clock again. For tests that move a [`Clock`] by hand.
    #[cfg(any(test, feature = "testing"))]
    pub fn wake(&self) {
        self.inner().wake.notify_all();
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
                    let now = self.config.clock.now_ms();
                    let generation = self.generation.load(Ordering::Acquire);
                    if let Some(job) = entries.claim(now, generation) {
                        break job;
                    }
                    let nap = entries
                        .next_due_ms()
                        .map_or(MAX_NAP, |due| {
                            Duration::from_millis(due.saturating_sub(now).max(1) as u64)
                        })
                        .min(MAX_NAP);
                    entries = self
                        .wake
                        .wait_timeout(entries, nap)
                        .unwrap_or_else(PoisonError::into_inner)
                        .0;
                }
            };
            self.run(&job);
            lock(&self.entries).finish(&job.symbol);
            self.changed();
        }
    }

    fn run(&self, job: &Job) {
        if job.read_cache {
            let cached = lock(&self.store).read::<CorporateActions>(&job.symbol, Part::Actions);
            let dataset = match cached {
                Ok(Some((fetched_at_ms, value))) => Some(Dataset {
                    value: Arc::new(value),
                    fetched_at_ms,
                }),
                // An unreadable cache is no cache: the download below replaces it.
                Ok(None) | Err(_) => None,
            };
            let now = self.config.clock.now_ms();
            let fresh_until = dataset
                .as_ref()
                .map(|dataset| dataset.fetched_at_ms)
                .filter(|&at| at <= now && now - at < ACTIONS_TTL_MS)
                .map(|at| at + ACTIONS_TTL_MS);
            self.publish(job, |entry| entry.cached(dataset, fresh_until));
            if fresh_until.is_some() {
                return;
            }
        }
        let result = self.download(&job.symbol);
        let now = self.config.clock.now_ms();
        match result {
            Ok(actions) => {
                let stored = {
                    let mut store = lock(&self.store);
                    if self.generation.load(Ordering::Acquire) != job.generation {
                        return;
                    }
                    store.write(&job.symbol, Part::Actions, now, &actions)
                };
                let dataset = Dataset {
                    value: Arc::new(actions),
                    fetched_at_ms: now,
                };
                self.publish(job, |entry| {
                    entry.downloaded(dataset, stored.err(), now + ACTIONS_TTL_MS)
                });
            }
            Err(error) => self.publish(job, |entry| entry.failed(error, now)),
        }
    }

    fn download(&self, symbol: &Symbol) -> Result<CorporateActions, Error> {
        let keys = self
            .config
            .alpaca
            .keys()
            .ok_or(Error::MissingCredentials(Provider::Alpaca))?;
        crate::alpaca::corporate_actions(
            self.config.transport.as_ref(),
            &self.alpaca_pace,
            &keys,
            symbol,
            Day::from_unix_ms(self.config.clock.now_ms()),
        )
    }

    /// Applies `change` unless the cache was cleared since the job began.
    fn publish(&self, job: &Job, change: impl FnOnce(&mut entries::Entry)) {
        {
            let mut entries = lock(&self.entries);
            if self.generation.load(Ordering::Acquire) != job.generation {
                return;
            }
            let Some(entry) = entries.get_mut(&job.symbol) else {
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
