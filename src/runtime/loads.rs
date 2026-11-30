//! Fetching each kind of dataset: what a worker does between the cache and the snapshot.

use super::entries::Payload;
use super::{HeldTickers, Inner};
use crate::company::{names_agree, sec_ticker};
use crate::financials::parse_facts;
use crate::lock::lock;
use crate::sec::{Access, TickerList};
use crate::store::{EVERYTHING, Table};
use crate::{
    CompanyFacts, CompanyFilings, Day, Error, Filing, NoCompany, Provider, Symbol, runtime::Dataset,
};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

pub(super) const ACTIONS_TTL_MS: i64 = 60 * 60 * 1_000;
pub(super) const FILINGS_TTL_MS: i64 = 15 * 60 * 1_000;
pub(super) const FACTS_TTL_MS: i64 = 24 * 60 * 60 * 1_000;
/// How long a security's company stays confirmed, and EDGAR's ticker list fresh.
pub(super) const IDENTITY_TTL_MS: i64 = 7 * 24 * 60 * 60 * 1_000;

/// A company as it is cached.
#[derive(Clone, Deserialize, Serialize)]
pub(super) struct StoredFilings {
    /// When the security was last confirmed to be this company's.
    pub verified_at_ms: i64,
    pub company: CompanyFilings,
}

/// Fetched at `at` and still fresh at `now`. A time ahead of the clock is not trusted.
pub(super) fn is_fresh(at: i64, ttl: i64, now: i64) -> bool {
    at <= now && now - at < ttl
}

impl Inner {
    /// The cached dataset of `symbol`, with when it was fetched.
    pub(super) fn cached(
        &self,
        generation: u64,
        symbol: &Symbol,
        table: Table,
    ) -> Option<(i64, Payload)> {
        let mut store = self.store_of(generation)?;
        // An unreadable cache is no cache: the download replaces it.
        match table {
            Table::Actions => {
                let (at, value) = store.read(symbol.as_str(), table).ok()??;
                Some((at, Payload::Actions(dataset(value, at))))
            }
            Table::Filings => {
                let (at, stored) = store.read::<StoredFilings>(symbol.as_str(), table).ok()??;
                Some((at, Payload::Filings(dataset(stored.company, at))))
            }
            Table::Facts => {
                let (at, value) = store.read(symbol.as_str(), table).ok()??;
                Some((at, Payload::Facts(dataset(value, at))))
            }
            Table::Tickers => None,
        }
    }

    /// The filings kept for `symbol`, with when they were fetched.
    fn cached_filings(&self, generation: u64, symbol: &Symbol) -> Option<(i64, StoredFilings)> {
        self.store_of(generation)?
            .read::<StoredFilings>(symbol.as_str(), Table::Filings)
            .ok()
            .flatten()
    }

    pub(super) fn download_actions(
        &self,
        symbol: &Symbol,
    ) -> Result<crate::CorporateActions, Error> {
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

    fn access(&self) -> Access<'_> {
        Access {
            transport: self.config.transport.as_ref(),
            clock: self.config.clock.as_ref(),
            product: &self.config.product,
            contact: self.config.sec.as_ref(),
        }
    }

    /// The company's filings, confirmed to be this security's. New filings are added to what was
    /// cached; older pages are read only when there is nothing to add to.
    pub(super) fn download_filings(
        &self,
        generation: u64,
        symbol: &Symbol,
    ) -> Result<StoredFilings, Error> {
        let now = self.config.clock.now_ms();
        let cached = self
            .cached_filings(generation, symbol)
            .map(|(_, stored)| stored);
        let (cik, verified_at_ms) = match &cached {
            Some(stored) if is_fresh(stored.verified_at_ms, IDENTITY_TTL_MS, now) => {
                (stored.company.cik, stored.verified_at_ms)
            }
            _ => (self.resolve(generation, symbol)?, now),
        };
        let access = self.access();
        let mut submissions = self.sec.submissions(&access, cik)?;
        if !submissions.tickers.contains(&sec_ticker(symbol)) {
            return Err(Error::NoCompany(NoCompany::TickerNotClaimed));
        }
        // What was cached continues only if it is the same company's and the newest page still
        // reaches back to it.
        let known = cached.filter(|stored| {
            let newest = stored
                .company
                .filings
                .first()
                .map(|filing| filing.accepted_ms);
            let oldest = submissions
                .filings
                .iter()
                .map(|filing| filing.accepted_ms)
                .min();
            stored.company.cik == submissions.cik
                && newest
                    .zip(oldest)
                    .is_some_and(|(newest, oldest)| oldest <= newest)
        });
        match known {
            Some(stored) => submissions.filings.extend(stored.company.filings),
            None => self.sec.older(&access, &mut submissions)?,
        }
        Ok(StoredFilings {
            verified_at_ms,
            company: CompanyFilings {
                cik: submissions.cik,
                name: submissions.name,
                industry: submissions.industry,
                filings: newest_first(submissions.filings),
            },
        })
    }

    /// The company's facts, and whether they hold its newest report's figures. The company is
    /// the one its filings were confirmed to be.
    pub(super) fn download_facts(
        &self,
        generation: u64,
        symbol: &Symbol,
    ) -> Result<(CompanyFacts, bool), Error> {
        let now = self.config.clock.now_ms();
        let cached = self
            .cached_filings(generation, symbol)
            .filter(|(at, stored)| {
                is_fresh(*at, FILINGS_TTL_MS, now)
                    && is_fresh(stored.verified_at_ms, IDENTITY_TTL_MS, now)
            })
            .map(|(_, stored)| stored);
        let stored = match cached {
            Some(stored) => stored,
            None => {
                let stored = self.download_filings(generation, symbol)?;
                // Kept for the filings that will be asked for next; a cache that cannot be
                // written only costs that download again.
                if let Some(mut store) = self.store_of(generation) {
                    let _ = store.write(symbol.as_str(), Table::Filings, now, &stored);
                }
                stored
            }
        };
        let company = &stored.company;
        let facts = match self.sec.company_facts(&self.access(), company.cik)? {
            Some(body) => {
                parse_facts(&body, &company.filings).map_err(|detail| Error::Malformed {
                    provider: Provider::Sec,
                    detail,
                })?
            }
            None => CompanyFacts::default(),
        };
        let complete = company
            .latest_report()
            .is_none_or(|report| facts.includes(&report.accession));
        Ok((facts, complete))
    }

    /// A report newer than the facts held makes them due, though not more often than filings
    /// are looked for.
    pub(super) fn hurry_facts(&self, symbol: &Symbol, company: &CompanyFilings, now: i64) {
        if let Some(report) = company.latest_report() {
            lock(&self.entries).hurry_facts(symbol, &report.accession, FILINGS_TTL_MS, now);
        }
    }

    /// The company of `symbol`: EDGAR must list the ticker under a name that agrees with the
    /// one Alpaca gives the security.
    fn resolve(&self, generation: u64, symbol: &Symbol) -> Result<crate::Cik, Error> {
        let list = self.ticker_list(generation)?;
        let (cik, registrant) = list
            .get(&sec_ticker(symbol))
            .ok_or(Error::NoCompany(NoCompany::NotListed))?;
        let keys = self
            .config
            .alpaca
            .keys()
            .ok_or(Error::MissingCredentials(Provider::Alpaca))?;
        let security = crate::alpaca::asset_name(
            self.config.transport.as_ref(),
            &self.alpaca_pace,
            &keys,
            symbol,
        )?;
        if !names_agree(&security, registrant) {
            return Err(Error::NoCompany(NoCompany::NameMismatch));
        }
        Ok(cik)
    }

    /// EDGAR's ticker list, downloaded at most once a week and shared by every security. An old
    /// list serves while a new one cannot be had.
    fn ticker_list(&self, generation: u64) -> Result<Arc<TickerList>, Error> {
        let now = self.config.clock.now_ms();
        // Held across the download, so that one is made however many securities wait for it.
        let mut held = lock(&self.tickers);
        if held
            .as_ref()
            .is_some_and(|held| held.generation < generation)
        {
            *held = None;
        }
        let keep = |fetched_at, list: TickerList| HeldTickers {
            generation,
            fetched_at,
            list: Arc::new(list),
        };
        if held.is_none() {
            *held = self
                .store_of(generation)
                .and_then(|mut store| {
                    store
                        .read::<TickerList>(EVERYTHING, Table::Tickers)
                        .ok()
                        .flatten()
                })
                .map(|(at, list)| keep(at, list));
        }
        if let Some(held) = held.as_ref()
            && is_fresh(held.fetched_at, IDENTITY_TTL_MS, now)
        {
            return Ok(held.list.clone());
        }
        match self.sec.tickers(&self.access()) {
            Ok(list) => {
                // A list that cannot be cached still serves this run.
                if let Some(mut store) = self.store_of(generation) {
                    let _ = store.write(EVERYTHING, Table::Tickers, now, &list);
                }
                let fetched = keep(now, list);
                let list = fetched.list.clone();
                *held = Some(fetched);
                Ok(list)
            }
            Err(error) => match held.as_ref() {
                Some(held) => Ok(held.list.clone()),
                None => Err(error),
            },
        }
    }
}

pub(super) fn dataset<T>(value: T, fetched_at_ms: i64) -> Dataset<T> {
    Dataset {
        value: Arc::new(value),
        fetched_at_ms,
    }
}

/// Each filing once, the one just downloaded winning, newest first.
fn newest_first(mut filings: Vec<Filing>) -> Vec<Filing> {
    let mut seen = std::collections::HashSet::new();
    filings.retain(|filing| seen.insert(filing.accession.clone()));
    filings.sort_by_key(|filing| std::cmp::Reverse(filing.accepted_ms));
    filings
}
