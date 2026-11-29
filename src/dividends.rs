//! A security's regular cash dividends summed up. Special dividends, returns of capital,
//! interest and stock dividends are not counted. Amounts are restated for splits made since, so
//! years compare.

use crate::{CashCharacter, CorporateActions, Day, Dividend, Payment, Split, split_factor};

/// How often regular dividends came in the last year.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Frequency {
    /// About every month.
    Monthly,
    /// About every quarter.
    Quarterly,
    /// Twice a year.
    SemiAnnual,
    /// Once a year.
    Annual,
}

/// What the regular dividends add up to.
#[derive(Clone, Debug, Default)]
pub struct DividendSummary {
    /// Per share, with an ex-date in the last 365 days.
    pub last_year: f64,
    /// `None` when there was none in that time.
    pub frequency: Option<Frequency>,
    /// Totals by calendar year of the ex-date, oldest first; the current year is not over.
    pub by_year: Vec<(i32, f64)>,
    /// The last complete year's total against the one before, as a fraction.
    pub growth: Option<f64>,
    /// The latest regular cash dividend that has gone ex, as it was paid.
    pub last: Option<Dividend>,
    /// The next dividend announced, of any kind.
    pub next: Option<Dividend>,
}

/// A regular cash dividend's amount per share in today's shares, and its currency.
fn regular<'a>(
    dividend: &'a Dividend,
    splits: &[Split],
    today: Day,
) -> Option<(f64, Option<&'a str>)> {
    match &dividend.payment {
        Payment::Cash {
            amount,
            currency,
            special: false,
            character: CashCharacter::Dividend,
        } => Some((
            amount / split_factor(splits, dividend.ex_date, today),
            currency.as_deref(),
        )),
        _ => None,
    }
}

impl CorporateActions {
    /// Regular cash dividends with an ex-date in the last 365 days, per share in today's shares:
    /// those paid in `currency`, or all when `None`.
    pub(crate) fn regular_last_year(&self, today: Day, currency: Option<&str>) -> Vec<f64> {
        let since = today.plus(-365);
        self.dividends
            .iter()
            .filter(|dividend| dividend.ex_date > since && dividend.ex_date <= today)
            .filter_map(|dividend| regular(dividend, &self.splits, today))
            .filter(|(_, paid_in)| {
                currency.is_none_or(|wanted| paid_in.is_none_or(|paid_in| paid_in == wanted))
            })
            .map(|(amount, _)| amount)
            .collect()
    }

    /// The regular dividends summed up as of `today`.
    pub fn dividend_summary(&self, today: Day) -> DividendSummary {
        let recent = self.regular_last_year(today, None);
        let frequency = match recent.len() {
            0 => None,
            1 => Some(Frequency::Annual),
            2 => Some(Frequency::SemiAnnual),
            3..=5 => Some(Frequency::Quarterly),
            _ => Some(Frequency::Monthly),
        };
        let mut by_year: Vec<(i32, f64)> = Vec::new();
        for dividend in self.dividends.iter().filter(|d| d.ex_date <= today) {
            let Some((amount, _)) = regular(dividend, &self.splits, today) else {
                continue;
            };
            let year = dividend.ex_date.ymd().0;
            match by_year.last_mut() {
                Some((last, total)) if *last == year => *total += amount,
                _ => by_year.push((year, amount)),
            }
        }
        let this_year = today.ymd().0;
        let total = |year: i32| by_year.iter().find(|(y, _)| *y == year).map(|(_, t)| *t);
        let growth = total(this_year - 1)
            .zip(total(this_year - 2))
            .filter(|(_, before)| *before > 0.0)
            .map(|(last, before)| (last - before) / before);
        DividendSummary {
            last_year: recent.iter().sum(),
            frequency,
            growth,
            last: self
                .dividends
                .iter()
                .rev()
                .find(|d| d.ex_date <= today && regular(d, &self.splits, today).is_some())
                .cloned(),
            next: self.dividends.iter().find(|d| d.ex_date > today).cloned(),
            by_year,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn day(text: &str) -> Day {
        text.parse().expect(text)
    }

    fn dividend(ex_date: &str, amount: f64, special: bool) -> Dividend {
        Dividend {
            id: ex_date.into(),
            ex_date: day(ex_date),
            record_date: None,
            payable_date: None,
            payment: Payment::Cash {
                amount,
                currency: Some("USD".into()),
                special,
                character: CashCharacter::Dividend,
            },
        }
    }

    #[test]
    fn years_compare_across_a_split_and_leave_out_specials_and_the_future() {
        let actions = CorporateActions {
            dividends: vec![
                dividend("2023-03-01", 4.0, false),
                dividend("2023-09-01", 4.0, false),
                dividend("2024-03-01", 1.1, false),
                dividend("2024-05-01", 5.0, true),
                dividend("2024-09-01", 1.1, false),
                dividend("2025-03-01", 1.2, false),
                dividend("2025-09-01", 1.2, false),
            ],
            splits: vec![Split {
                id: "s".into(),
                ex_date: day("2024-01-02"),
                record_date: None,
                payable_date: None,
                old_shares: 1.0,
                new_shares: 4.0,
            }],
        };
        let summary = actions.dividend_summary(day("2025-06-01"));
        assert_eq!(summary.by_year, [(2023, 2.0), (2024, 2.2), (2025, 1.2)]);
        assert!((summary.growth.expect("growth") - 0.1).abs() < 1e-9);
        assert_eq!(summary.frequency, Some(Frequency::SemiAnnual));
        assert!((summary.last_year - 2.3).abs() < 1e-9);
        assert_eq!(summary.next.expect("announced").ex_date, day("2025-09-01"));
        assert_eq!(summary.last.expect("paid").ex_date, day("2025-03-01"));
        // A special dividend is not the last regular one.
        let after_special = actions.dividend_summary(day("2024-06-01"));
        assert_eq!(after_special.last.expect("paid").ex_date, day("2024-03-01"));
    }
}
