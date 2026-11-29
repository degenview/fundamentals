//! When a company's results came out.
//!
//! A periodic report's filing date is not the day results were announced. US companies announce
//! with an 8-K carrying item 2.02, "Results of Operations and Financial Condition", usually a day
//! or some weeks before the 10-Q or 10-K. Where no such 8-K is found, all that is known is when
//! the report was filed, and it is said so.

use super::Filing;
use crate::Day;

/// The reports that close a period, as first filed.
pub(super) const PERIODIC: &[&str] = &["10-Q", "10-K", "20-F", "40-F"];
const ANNUAL: &[&str] = &["10-K", "20-F", "40-F"];
const RESULTS_ITEM: &str = "2.02";

/// One period's results becoming public.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ResultsRelease {
    /// The 8-K that announced them, if one was found.
    pub announcement: Option<Filing>,
    /// The periodic report, once filed.
    pub report: Option<Filing>,
}

impl ResultsRelease {
    /// When they became public: the announcement, else the report. Milliseconds since the epoch.
    pub fn public_ms(&self) -> i64 {
        self.announcement
            .as_ref()
            .or(self.report.as_ref())
            .map_or(0, |filing| filing.accepted_ms)
    }

    /// The last day of the period reported, once the report says.
    pub fn period_end(&self) -> Option<Day> {
        self.report.as_ref().and_then(|report| report.period)
    }

    /// An annual report, as opposed to an interim one. `None` until the report is filed.
    pub fn is_annual(&self) -> Option<bool> {
        self.report
            .as_ref()
            .map(|report| ANNUAL.contains(&report.form.as_str()))
    }
}

fn announces(filing: &Filing) -> bool {
    filing.form == "8-K" && filing.items.iter().any(|item| item == RESULTS_ITEM)
}

/// Each periodic report with the latest results 8-K filed after its period and no later than it,
/// and the 8-Ks newer than every report, whose report is still to come. Newest first.
pub(super) fn match_releases(filings: &[Filing]) -> Vec<ResultsRelease> {
    let mut announcements: Vec<&Filing> = filings.iter().filter(|f| announces(f)).collect();
    announcements.sort_by_key(|filing| filing.accepted_ms);
    let mut reports: Vec<&Filing> = filings
        .iter()
        .filter(|filing| PERIODIC.contains(&filing.form.as_str()))
        .collect();
    reports.sort_by_key(|filing| filing.accepted_ms);

    let mut releases: Vec<ResultsRelease> = reports
        .iter()
        .map(|report| {
            let announcement = report.period.and_then(|period| {
                announcements
                    .iter()
                    .rev()
                    .find(|filing| filing.filed > period && filing.filed <= report.filed)
            });
            ResultsRelease {
                announcement: announcement.map(|&filing| filing.clone()),
                report: Some((*report).clone()),
            }
        })
        .collect();

    let last_report = reports.last().map(|report| report.filed);
    releases.extend(
        announcements
            .iter()
            .filter(|filing| last_report.is_none_or(|filed| filing.filed > filed))
            .map(|&filing| ResultsRelease {
                announcement: Some(filing.clone()),
                report: None,
            }),
    );
    releases.sort_by_key(|release| std::cmp::Reverse(release.public_ms()));
    releases
}
