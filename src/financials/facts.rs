//! A company's XBRL facts as EDGAR's `companyfacts` gives them, keeping only the concepts the
//! registry reads.
//!
//! The same figure appears once per filing that states it, so a restated figure is there twice.
//! Every statement is kept; which one counts is decided when a series is built. The answer's `fy`,
//! `fp` and `frame` describe the filing or a calendar quarter, not the fact, and are ignored.

use super::metric;
use super::series::{Calendar, SeriesCache};
use crate::{CompanyFilings, Day, Filing};
use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;
use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;

/// One statement of one figure by one filing.
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
pub(super) struct Fact {
    /// `None` for a balance at a moment.
    pub start: Option<Day>,
    pub end: Day,
    pub value: f64,
    pub filed: Day,
    /// When EDGAR accepted the filing; the end of the filing day when that is not known, which
    /// is never earlier than the truth.
    pub public_ms: i64,
    pub accession: String,
    pub form: String,
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
pub(super) struct ConceptFacts {
    pub taxonomy: String,
    pub tag: String,
    /// `USD`, `USD/shares`, `shares`, `EUR`...
    pub unit: String,
    pub facts: Vec<Fact>,
}

/// The facts of one company that metrics are built from.
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct CompanyFacts {
    /// The currency the statements are in, as the facts' units say: `USD`, `EUR`...
    pub currency: Option<String>,
    pub(super) concepts: Vec<ConceptFacts>,
    /// What every series is placed by, read off the facts once: reading them again for each
    /// figure was most of what a figure cost.
    #[serde(skip)]
    pub(super) calendar: OnceLock<Calendar>,
    /// The series already worked out: a valuation asks for the same dozen at every price.
    #[serde(skip)]
    pub(super) cache: SeriesCache,
}

impl PartialEq for CompanyFacts {
    fn eq(&self, other: &Self) -> bool {
        self.currency == other.currency && self.concepts == other.concepts
    }
}

impl CompanyFacts {
    /// No figure of any metric was found.
    pub fn is_empty(&self) -> bool {
        self.concepts.is_empty()
    }

    /// The end of the newest period any figure here is reported for.
    pub fn newest_period(&self) -> Option<Day> {
        self.calendar().newest
    }

    /// The newest 10-Q, 10-K, 20-F or 40-F of `filings` whose period no figure here reaches:
    /// the SEC's figures can be weeks or a year behind its filings, and what is shown is then
    /// older than it looks.
    pub fn missing_report<'a>(&self, filings: &'a CompanyFilings) -> Option<&'a Filing> {
        let report = filings
            .filings
            .iter()
            .filter(|f| ["10-Q", "10-K", "20-F", "40-F"].contains(&f.form.as_str()))
            .filter(|f| f.period.is_some())
            .max_by_key(|f| f.period)?;
        // A report's stated period end can differ from its figures' by a few days.
        let reached = self.newest_period().map(|newest| newest.plus(7));
        (reached < report.period).then_some(report)
    }

    /// Whether any figure here was stated by the filing `accession`.
    pub fn includes(&self, accession: &str) -> bool {
        self.concepts
            .iter()
            .any(|concept| concept.facts.iter().any(|f| f.accession == accession))
    }

    #[cfg(any(test, feature = "testing"))]
    pub(crate) fn set_unit(&mut self, tag: &str, unit: &str) {
        for concept in self.concepts.iter_mut().filter(|c| c.tag == tag) {
            unit.clone_into(&mut concept.unit);
        }
        self.cache = SeriesCache::default();
    }

    pub(super) fn facts_of(&self, taxonomy: &str, tag: &str, unit: &str) -> &[Fact] {
        self.concepts
            .iter()
            .find(|c| c.taxonomy == taxonomy && c.tag == tag && c.unit == unit)
            .map_or(&[], |c| &c.facts)
    }
}

#[derive(Deserialize)]
struct Answer<'a> {
    #[serde(borrow)]
    facts: HashMap<&'a str, HashMap<&'a str, &'a RawValue>>,
}

#[derive(Deserialize)]
struct Units {
    units: HashMap<String, Vec<Stated>>,
}

#[derive(Deserialize)]
struct Stated {
    start: Option<String>,
    end: String,
    val: f64,
    accn: String,
    form: String,
    filed: String,
}

/// Reads an answer, taking each filing's acceptance time from `filings` where it is listed.
pub(crate) fn parse(body: &[u8], filings: &[Filing]) -> Result<CompanyFacts, String> {
    let answer: Answer = serde_json::from_slice(body).map_err(|error| error.to_string())?;
    let accepted: HashMap<&str, i64> = filings
        .iter()
        .map(|filing| (filing.accession.as_str(), filing.accepted_ms))
        .collect();
    let wanted: HashSet<(&str, &str)> = metric::concepts().collect();
    let mut concepts = Vec::new();
    for (taxonomy, tags) in &answer.facts {
        for (tag, raw) in tags {
            if !wanted.contains(&(*taxonomy, *tag)) {
                continue;
            }
            let units: Units =
                serde_json::from_str(raw.get()).map_err(|error| format!("{tag}: {error}"))?;
            for (unit, stated) in units.units {
                let facts: Vec<Fact> = stated
                    .into_iter()
                    .filter_map(|fact| read(fact, &accepted))
                    .collect();
                if !facts.is_empty() {
                    concepts.push(ConceptFacts {
                        taxonomy: (*taxonomy).to_owned(),
                        tag: (*tag).to_owned(),
                        unit,
                        facts,
                    });
                }
            }
        }
    }
    concepts.sort_by(|a, b| (&a.taxonomy, &a.tag, &a.unit).cmp(&(&b.taxonomy, &b.tag, &b.unit)));
    Ok(CompanyFacts {
        calendar: OnceLock::new(),
        cache: SeriesCache::default(),
        currency: currency(&concepts),
        concepts,
    })
}

fn read(fact: Stated, accepted: &HashMap<&str, i64>) -> Option<Fact> {
    let filed: Day = fact.filed.parse().ok()?;
    let start = match fact.start {
        Some(start) => Some(start.parse().ok()?),
        None => None,
    };
    let end: Day = fact.end.parse().ok()?;
    // A proxy statement (DEF 14A and its kin) repeats net income in its pay tables, rounded or
    // in other units: not a statement of the figure.
    if fact.form.contains("14A") || fact.form.contains("14C") {
        return None;
    }
    if !fact.val.is_finite() || start.is_some_and(|start| start > end) {
        return None;
    }
    let public_ms = accepted
        .get(fact.accn.as_str())
        .copied()
        .unwrap_or_else(|| filed.plus(1).midnight_utc_ms() - 1);
    Some(Fact {
        start,
        end,
        value: fact.val,
        filed,
        public_ms,
        accession: fact.accn,
        form: fact.form,
    })
}

/// The currency most figures are stated in. Share counts and ratios have no currency.
fn currency(concepts: &[ConceptFacts]) -> Option<String> {
    let mut counts: HashMap<&str, usize> = HashMap::new();
    for concept in concepts {
        let unit = concept.unit.as_str();
        if unit.len() == 3 && unit.bytes().all(|byte| byte.is_ascii_uppercase()) {
            *counts.entry(unit).or_default() += concept.facts.len();
        }
    }
    counts
        .into_iter()
        .max_by_key(|&(unit, count)| (count, unit == "USD"))
        .map(|(unit, _)| unit.to_owned())
}
