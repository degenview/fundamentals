//! SEC EDGAR: the ticker list and a company's submissions, under the SEC's fair-access rules.
//!
//! Every request declares who is asking (a product name and the user's own contact address, which
//! this crate never invents), waits its turn at 8 a second, below the SEC's limit of 10, and after
//! a refusal for asking too much everything stays quiet for a while.

mod wire;

#[cfg(test)]
mod tests;

pub(crate) use wire::{Submissions, TickerList};

use crate::company::Cik;
use crate::lock::lock;
use crate::pace::Pacer;
use crate::transport::{Request, Transport, TransportError};
use crate::{Clock, Day, Error, Provider};
use std::sync::Mutex;
use std::time::Duration;

const TICKERS_URL: &str = "https://www.sec.gov/files/company_tickers_exchange.json";
const DATA_URL: &str = "https://data.sec.gov/submissions";
const FACTS_URL: &str = "https://data.sec.gov/api/xbrl/companyfacts";
/// Between requests: 8 a second.
const GAP: Duration = Duration::from_millis(125);
/// The SEC blocks a client that asks too much for about this long.
const COOL_OFF: Duration = Duration::from_secs(10 * 60);
const MAX_BODY_BYTES: u64 = 16 * 1024 * 1024;
/// A large company's facts run to tens of megabytes.
const MAX_FACTS_BYTES: u64 = 96 * 1024 * 1024;
/// The oldest filings asked for, matching where price histories begin.
const FIRST_YEAR: i32 = 2000;
/// The most older pages read for one company: banks file tens of thousands of prospectuses.
const MAX_OLDER_PAGES: usize = 12;

/// The user's own contact address, which the SEC requires of automated clients.
pub trait SecContact: Send + Sync {
    /// An email address, or `None` when the user gave none. Without it nothing is sent.
    fn contact(&self) -> Option<String>;
}

/// An address that can go into a header: something at something, in printable ASCII.
pub fn is_contact(text: &str) -> bool {
    let text = text.trim();
    text.len() <= 200
        && text.bytes().all(|byte| byte.is_ascii_graphic())
        && text.split_once('@').is_some_and(|(name, host)| {
            !name.is_empty() && host.contains('.') && !host.contains('@')
        })
}

pub(crate) struct Sec {
    pace: Pacer,
    /// Until when nothing is sent, after the SEC refused for asking too much.
    blocked_until_ms: Mutex<i64>,
}

/// What a request needs from the service.
pub(crate) struct Access<'a> {
    pub transport: &'a dyn Transport,
    pub clock: &'a dyn Clock,
    /// `DegenView/1.2.3`.
    pub product: &'a str,
    pub contact: &'a dyn SecContact,
}

impl Sec {
    pub(crate) fn new() -> Self {
        Self {
            pace: Pacer::new(GAP),
            blocked_until_ms: Mutex::new(0),
        }
    }

    pub(crate) fn tickers(&self, access: &Access) -> Result<TickerList, Error> {
        let body = self.get(access, TICKERS_URL.to_owned(), MAX_BODY_BYTES)?;
        wire::tickers(&body).map_err(malformed)
    }

    /// A company's newest filings (at least a year of them, or 1000).
    pub(crate) fn submissions(&self, access: &Access, cik: Cik) -> Result<Submissions, Error> {
        let body = self.get(access, format!("{DATA_URL}/CIK{cik}.json"), MAX_BODY_BYTES)?;
        wire::submissions(cik, &body).map_err(malformed)
    }

    /// Adds the filings of the older pages to `submissions`, newest page first.
    pub(crate) fn older(
        &self,
        access: &Access,
        submissions: &mut Submissions,
    ) -> Result<(), Error> {
        let first = Day::from_ymd(FIRST_YEAR, 1, 1);
        let pages: Vec<String> = submissions
            .older_pages
            .iter()
            .filter(|page| first.is_none_or(|first| page.to.is_none_or(|to| to >= first)))
            .take(MAX_OLDER_PAGES)
            .map(|page| page.name.clone())
            .collect();
        for name in pages {
            let body = self.get(access, format!("{DATA_URL}/{name}"), MAX_BODY_BYTES)?;
            submissions
                .filings
                .extend(wire::filings_page(&body).map_err(malformed)?);
        }
        Ok(())
    }

    /// A company's XBRL facts as sent, or `None` for a registrant that files none.
    pub(crate) fn company_facts(
        &self,
        access: &Access,
        cik: Cik,
    ) -> Result<Option<Vec<u8>>, Error> {
        match self.get(
            access,
            format!("{FACTS_URL}/CIK{cik}.json"),
            MAX_FACTS_BYTES,
        ) {
            Ok(body) => Ok(Some(body)),
            Err(Error::Status { status: 404, .. }) => Ok(None),
            Err(error) => Err(error),
        }
    }

    fn get(&self, access: &Access, url: String, max_body_bytes: u64) -> Result<Vec<u8>, Error> {
        let provider = Provider::Sec;
        let contact = access
            .contact
            .contact()
            .filter(|contact| is_contact(contact))
            .ok_or(Error::MissingContact)?;
        let wait = *lock(&self.blocked_until_ms) - access.clock.now_ms();
        if wait > 0 {
            return Err(Error::RateLimited {
                provider,
                retry_after: Some(Duration::from_millis(wait as u64)),
            });
        }
        self.pace.wait();
        let request = Request {
            url,
            headers: vec![(
                "User-Agent",
                format!("{} {}", access.product, contact.trim()),
            )],
            max_body_bytes,
        };
        let response = access
            .transport
            .get(&request)
            .map_err(|error| match error {
                TransportError::Network(detail) => Error::Network { provider, detail },
                too_large @ TransportError::BodyTooLarge(_) => malformed(too_large.to_string()),
            })?;
        match response.status {
            200..=299 => Ok(response.body),
            // The SEC answers 403 both to a client asking too much and to one it will not serve;
            // either way, asking again at once only extends the block.
            403 | 429 => {
                let asked = response
                    .retry_after
                    .and_then(|text| text.trim().parse().ok())
                    .map(Duration::from_secs);
                let wait = asked.unwrap_or_default().max(COOL_OFF);
                *lock(&self.blocked_until_ms) = access
                    .clock
                    .now_ms()
                    .saturating_add(i64::try_from(wait.as_millis()).unwrap_or(i64::MAX));
                Err(Error::RateLimited {
                    provider,
                    retry_after: Some(wait),
                })
            }
            status => Err(Error::Status { provider, status }),
        }
    }
}

fn malformed(detail: String) -> Error {
    Error::Malformed {
        provider: Provider::Sec,
        detail,
    }
}
