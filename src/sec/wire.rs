//! The shapes of EDGAR's answers. `submissions` lists filings as parallel arrays, one entry per
//! filing, newest first; older pages hold the same arrays at the top level.

use crate::Day;
use crate::company::{Cik, Filing};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// The forms kept: reports on results and the current reports that announce them.
const FORMS: &[&str] = &["10-K", "10-Q", "8-K", "20-F", "40-F", "6-K"];

/// Every ticker EDGAR lists, with its registrant.
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub(crate) struct TickerList(HashMap<String, (Cik, String)>);

impl TickerList {
    /// The registrant of `ticker`, written the SEC's way.
    pub(crate) fn get(&self, ticker: &str) -> Option<(Cik, &str)> {
        self.0.get(ticker).map(|(cik, name)| (*cik, name.as_str()))
    }
}

pub(super) fn tickers(body: &[u8]) -> Result<TickerList, String> {
    #[derive(Deserialize)]
    struct Table {
        fields: Vec<String>,
        data: Vec<Vec<serde_json::Value>>,
    }
    let table: Table = serde_json::from_slice(body).map_err(|error| error.to_string())?;
    let column = |name: &str| {
        table
            .fields
            .iter()
            .position(|field| field == name)
            .ok_or_else(|| format!("no {name} column"))
    };
    let (cik, name, ticker) = (column("cik")?, column("name")?, column("ticker")?);
    let list: HashMap<_, _> = table
        .data
        .iter()
        .filter_map(|row| {
            Some((
                row.get(ticker)?.as_str()?.to_ascii_uppercase(),
                (
                    Cik::new(row.get(cik)?.as_u64()?),
                    row.get(name)?.as_str()?.to_owned(),
                ),
            ))
        })
        .collect();
    if list.is_empty() {
        return Err("no tickers".into());
    }
    Ok(TickerList(list))
}

pub(crate) struct OlderPage {
    pub name: String,
    pub to: Option<Day>,
}

pub(crate) struct Submissions {
    pub cik: Cik,
    pub name: String,
    pub tickers: Vec<String>,
    pub industry: Option<(String, String)>,
    pub filings: Vec<Filing>,
    pub older_pages: Vec<OlderPage>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Columns {
    accession_number: Vec<String>,
    filing_date: Vec<String>,
    report_date: Vec<String>,
    acceptance_date_time: Vec<String>,
    form: Vec<String>,
    primary_document: Vec<String>,
    primary_doc_description: Vec<String>,
    items: Vec<String>,
}

impl Columns {
    fn filings(self) -> Result<Vec<Filing>, String> {
        let count = self.accession_number.len();
        let lengths = [
            self.filing_date.len(),
            self.report_date.len(),
            self.acceptance_date_time.len(),
            self.form.len(),
            self.primary_document.len(),
            self.primary_doc_description.len(),
            self.items.len(),
        ];
        if lengths.iter().any(|&length| length != count) {
            return Err("the columns differ in length".into());
        }
        let mut filings = Vec::new();
        for (at, form) in self.form.iter().enumerate() {
            let base = form.strip_suffix("/A").unwrap_or(form);
            if !FORMS.contains(&base) {
                continue;
            }
            let (Ok(filed), Some(accepted_ms)) = (
                self.filing_date[at].parse(),
                instant(&self.acceptance_date_time[at]),
            ) else {
                continue;
            };
            filings.push(Filing {
                accession: self.accession_number[at].clone(),
                form: form.clone(),
                filed,
                period: self.report_date[at].parse().ok(),
                accepted_ms,
                document: self.primary_document[at].clone(),
                description: self.primary_doc_description[at].clone(),
                items: self.items[at]
                    .split(',')
                    .map(str::trim)
                    .filter(|item| !item.is_empty())
                    .map(str::to_owned)
                    .collect(),
            });
        }
        Ok(filings)
    }
}

/// `2024-08-01T20:30:23.000Z` as milliseconds since the Unix epoch.
fn instant(text: &str) -> Option<i64> {
    let day: Day = text.get(..10)?.parse().ok()?;
    let time = text.get(10..)?.strip_prefix('T')?.strip_suffix('Z')?;
    let time = time.split('.').next()?;
    let mut parts = time.split(':').map(|part| part.parse::<i64>().ok());
    let (hour, minute, second) = (parts.next()??, parts.next()??, parts.next()??);
    if parts.next().is_some() || hour > 23 || minute > 59 || second > 60 {
        return None;
    }
    Some(day.midnight_utc_ms() + (hour * 3600 + minute * 60 + second) * 1_000)
}

pub(super) fn submissions(cik: Cik, body: &[u8]) -> Result<Submissions, String> {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Page {
        name: String,
        #[serde(default)]
        tickers: Vec<String>,
        sic: Option<String>,
        sic_description: Option<String>,
        filings: Lists,
    }
    #[derive(Deserialize)]
    struct Lists {
        recent: Columns,
        #[serde(default)]
        files: Vec<File>,
    }
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct File {
        name: String,
        filing_to: Option<String>,
    }
    let page: Page = serde_json::from_slice(body).map_err(|error| error.to_string())?;
    Ok(Submissions {
        cik,
        name: page.name,
        tickers: page
            .tickers
            .iter()
            .map(|ticker| ticker.to_ascii_uppercase())
            .collect(),
        industry: page
            .sic
            .filter(|code| !code.is_empty())
            .zip(page.sic_description),
        filings: page.filings.recent.filings()?,
        older_pages: page
            .filings
            .files
            .into_iter()
            // A name is a file beside the company's own, never a path.
            .filter(|file| !file.name.contains(['/', '\\']))
            .map(|file| OlderPage {
                to: file.filing_to.and_then(|day| day.parse().ok()),
                name: file.name,
            })
            .collect(),
    })
}

pub(super) fn filings_page(body: &[u8]) -> Result<Vec<Filing>, String> {
    serde_json::from_slice::<Columns>(body)
        .map_err(|error| error.to_string())?
        .filings()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_acceptance_time_is_utc() {
        let day: Day = "2024-08-01".parse().unwrap();
        assert_eq!(
            instant("2024-08-01T20:30:23.000Z"),
            Some(day.midnight_utc_ms() + (20 * 3600 + 30 * 60 + 23) * 1_000)
        );
        for text in [
            "2024-08-01",
            "2024-08-01T20:30Z",
            "2024-08-01T20:30:23-04:00",
        ] {
            assert_eq!(instant(text), None, "{text}");
        }
    }
}
