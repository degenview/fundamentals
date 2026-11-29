//! A company as its securities regulator knows it: its id, its filings and when its results came
//! out.

mod identity;
mod releases;
#[cfg(test)]
mod tests;

pub(crate) use identity::{names_agree, sec_ticker};
pub use releases::ResultsRelease;

use crate::Day;
use serde::{Deserialize, Serialize};
use std::fmt;

/// The SEC's Central Index Key.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq, Deserialize, Serialize)]
#[serde(transparent)]
pub struct Cik(u64);

impl Cik {
    /// The key `number`.
    pub fn new(number: u64) -> Self {
        Self(number)
    }

    /// The key as a number, as `Archives` paths write it.
    pub fn number(self) -> u64 {
        self.0
    }
}

/// Ten digits, zero padded, as the data API's paths write it.
impl fmt::Display for Cik {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:010}", self.0)
    }
}

/// One filing.
#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
pub struct Filing {
    /// The accession number, with its dashes.
    pub accession: String,
    /// The form, as filed: `10-K`, `8-K`, `10-Q/A`.
    pub form: String,
    /// The day it was filed.
    pub filed: Day,
    /// The period it reports on, if it names one.
    pub period: Option<Day>,
    /// When EDGAR accepted it, which is when it became public: milliseconds since the Unix epoch.
    pub accepted_ms: i64,
    /// The primary document's file name; empty when the filing names none.
    pub document: String,
    /// What the filer or EDGAR calls the document.
    pub description: String,
    /// The items of an 8-K (`2.02`, `9.01`).
    pub items: Vec<String>,
}

impl Filing {
    fn folder(&self, cik: Cik) -> String {
        format!(
            "https://www.sec.gov/Archives/edgar/data/{}/{}",
            cik.number(),
            self.accession.replace('-', "")
        )
    }

    /// The filing's index of documents and exhibits on `sec.gov`.
    pub fn index_url(&self, cik: Cik) -> String {
        format!("{}/{}-index.htm", self.folder(cik), self.accession)
    }

    /// The primary document on `sec.gov`, or the index when the filing names none.
    pub fn document_url(&self, cik: Cik) -> String {
        if self.document.is_empty() {
            self.index_url(cik)
        } else {
            format!("{}/{}", self.folder(cik), self.document)
        }
    }
}

/// A company and the filings that report on its results, newest first.
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
pub struct CompanyFilings {
    /// Its key.
    pub cik: Cik,
    /// Its name as the SEC writes it.
    pub name: String,
    /// The Standard Industrial Classification code, and its name.
    pub industry: Option<(String, String)>,
    /// Periodic reports and current reports (10-K, 10-Q, 8-K, 20-F, 40-F, 6-K and amendments).
    pub filings: Vec<Filing>,
}

impl CompanyFilings {
    /// The newest 10-Q, 10-K, 20-F or 40-F, whose figures the facts should hold.
    pub fn latest_report(&self) -> Option<&Filing> {
        self.filings
            .iter()
            .filter(|filing| releases::PERIODIC.contains(&filing.form.as_str()))
            .max_by_key(|filing| filing.accepted_ms)
    }

    /// When results came out, newest first.
    pub fn results(&self) -> Vec<ResultsRelease> {
        releases::match_releases(&self.filings)
    }
}
