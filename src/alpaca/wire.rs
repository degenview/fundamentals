//! The shapes of the answer and what each record means.
//!
//! Records are read one by one: Alpaca returns actions it has already processed even when they
//! are incomplete, and one such record must not lose a security's whole history. An answer whose
//! records are all unreadable is refused, so a change of format never replaces good data with
//! nothing.

use crate::{CashCharacter, CorporateActions, Day, Dividend, Payment, Split};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

#[derive(Deserialize)]
struct Page {
    corporate_actions: Groups,
    next_page_token: Option<String>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Groups {
    cash_dividends: Vec<Value>,
    stock_dividends: Vec<Value>,
    forward_splits: Vec<Value>,
    reverse_splits: Vec<Value>,
}

#[derive(Deserialize)]
struct Dates {
    id: String,
    ex_date: String,
    record_date: Option<String>,
    payable_date: Option<String>,
}

#[derive(Deserialize)]
struct CashDividend {
    #[serde(flatten)]
    dates: Dates,
    rate: f64,
    currency: Option<String>,
    #[serde(default)]
    special: bool,
    sub_type: Option<String>,
}

#[derive(Deserialize)]
struct StockDividend {
    #[serde(flatten)]
    dates: Dates,
    rate: f64,
}

#[derive(Deserialize)]
struct SplitRecord {
    #[serde(flatten)]
    dates: Dates,
    old_rate: f64,
    new_rate: f64,
}

/// The records of every page read so far.
#[derive(Default)]
pub(super) struct Collected {
    actions: CorporateActions,
    unreadable: usize,
}

impl Collected {
    /// Reads one page and returns the token of the next.
    pub(super) fn add_page(&mut self, body: &[u8]) -> Result<Option<String>, String> {
        let page: Page = serde_json::from_slice(body).map_err(|error| error.to_string())?;
        let groups = page.corporate_actions;
        for record in groups.cash_dividends {
            self.dividend(read(record).and_then(cash_dividend));
        }
        for record in groups.stock_dividends {
            self.dividend(read(record).and_then(stock_dividend));
        }
        for record in groups
            .forward_splits
            .into_iter()
            .chain(groups.reverse_splits)
        {
            match read(record).and_then(split) {
                Some(split) => self.actions.splits.push(split),
                None => self.unreadable += 1,
            }
        }
        Ok(page.next_page_token.filter(|token| !token.is_empty()))
    }

    fn dividend(&mut self, dividend: Option<Dividend>) {
        match dividend {
            Some(dividend) => self.actions.dividends.push(dividend),
            None => self.unreadable += 1,
        }
    }

    pub(super) fn finish(self) -> Result<CorporateActions, String> {
        let empty = self.actions.dividends.is_empty() && self.actions.splits.is_empty();
        if empty && self.unreadable > 0 {
            return Err(format!("none of {} records is readable", self.unreadable));
        }
        Ok(self.actions.normalized())
    }
}

fn read<T: DeserializeOwned>(record: Value) -> Option<T> {
    serde_json::from_value(record).ok()
}

fn day(text: Option<&str>) -> Option<Day> {
    text.and_then(|text| text.parse().ok())
}

/// A rate a provider can mean: a number above zero.
fn rate(value: f64) -> Option<f64> {
    (value.is_finite() && value > 0.0).then_some(value)
}

fn dividend(dates: Dates, payment: Payment) -> Option<Dividend> {
    Some(Dividend {
        ex_date: dates.ex_date.parse().ok()?,
        record_date: day(dates.record_date.as_deref()),
        payable_date: day(dates.payable_date.as_deref()),
        id: dates.id,
        payment,
    })
}

fn cash_dividend(record: CashDividend) -> Option<Dividend> {
    let payment = Payment::Cash {
        amount: rate(record.rate)?,
        currency: record.currency.filter(|code| !code.is_empty()),
        special: record.special,
        character: match record.sub_type.as_deref() {
            Some("return_of_capital") => CashCharacter::ReturnOfCapital,
            Some("interest") => CashCharacter::Interest,
            _ => CashCharacter::Dividend,
        },
    };
    dividend(record.dates, payment)
}

fn stock_dividend(record: StockDividend) -> Option<Dividend> {
    let payment = Payment::Stock {
        shares_per_share: rate(record.rate)?,
    };
    dividend(record.dates, payment)
}

fn split(record: SplitRecord) -> Option<Split> {
    Some(Split {
        ex_date: record.dates.ex_date.parse().ok()?,
        record_date: day(record.dates.record_date.as_deref()),
        payable_date: day(record.dates.payable_date.as_deref()),
        id: record.dates.id,
        old_shares: rate(record.old_rate)?,
        new_shares: rate(record.new_rate)?,
    })
}
