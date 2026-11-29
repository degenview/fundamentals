//! Figures that depend on the share price. They are worked out locally from the company's latest
//! reported figures and the price given, so a new price never needs anything downloaded.
//!
//! A figure that cannot be worked out soundly says why instead of being approximated:
//!
//! - A foreign private issuer (annual report on form 20-F) lists depositary receipts whose ratio
//!   to ordinary shares EDGAR's structured data does not give, so nothing per share is compared
//!   with the receipt's price.
//! - A company with several share classes reports its counts by class, which the structured data
//!   leaves out; without a recent total there is no market value.
//! - Statements in another currency than the price are not converted here.

#[cfg(test)]
mod tests;

use crate::{
    CompanyFacts, CompanyFilings, CorporateActions, Day, Industry, MetricId, Observation, Payment,
    PeriodKind, Split,
};

/// A price-dependent figure.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum ValuationId {
    /// Shares outstanding times price.
    MarketCap,
    /// Market value plus debt less cash.
    EnterpriseValue,
    /// Price over twelve months' diluted earnings per share.
    PriceToEarnings,
    /// Market value over twelve months' revenue.
    PriceToSales,
    /// Market value over shareholders' equity.
    PriceToBook,
    /// Enterprise value over twelve months' EBITDA.
    EvToEbitda,
    /// Twelve months' earnings per share over price, in percent.
    EarningsYield,
    /// Twelve months' regular cash dividends per share over price, in percent.
    DividendYield,
    /// Twelve months' free cash flow over market value, in percent.
    FreeCashFlowYield,
}

impl ValuationId {
    /// Every figure, in the order shown.
    pub const ALL: [Self; 9] = [
        Self::MarketCap,
        Self::EnterpriseValue,
        Self::PriceToEarnings,
        Self::PriceToSales,
        Self::PriceToBook,
        Self::EvToEbitda,
        Self::EarningsYield,
        Self::DividendYield,
        Self::FreeCashFlowYield,
    ];
}

/// Why a figure is not given.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Unavailable {
    /// No price.
    NoPrice,
    /// A figure it needs was not reported.
    NotReported,
    /// It would be a ratio over nothing or a loss.
    NotMeaningful,
    /// No recent total of shares outstanding, as with several share classes.
    SharesUnknown,
    /// The listing is a depositary receipt of unknown ratio.
    DepositaryReceipt,
    /// The statements are in another currency than the price.
    CurrencyDiffers,
    /// The figure says nothing about a business of this kind.
    NotForIndustry,
}

/// What the figures are worked out from.
#[derive(Clone, Copy, Debug)]
pub struct ValuationInput<'a> {
    /// The company's figures.
    pub facts: &'a CompanyFacts,
    /// The company's filings.
    pub filings: &'a CompanyFilings,
    /// Splits and dividends of the security.
    pub actions: Option<&'a CorporateActions>,
    /// The share price and its ISO 4217 currency.
    pub price: Option<(f64, &'a str)>,
    /// Today, for how far back twelve months of dividends reach and how recent a share count
    /// must be.
    pub today: Day,
}

/// Every figure, each with its value or why there is none.
pub type Valuation = Vec<(ValuationId, Result<f64, Unavailable>)>;

/// A share count older than this does not describe the company today.
const SHARES_MAX_AGE_DAYS: i32 = 200;

/// The latest twelve months' figure: trailing, else the latest fiscal year (which is all some
/// filers report).
fn twelve_months(facts: &CompanyFacts, metric: MetricId) -> Option<Observation> {
    let trailing = facts.series(metric, PeriodKind::TrailingTwelveMonths).pop();
    let year = facts.series(metric, PeriodKind::Year).pop();
    match (trailing, year) {
        (Some(trailing), Some(year)) if year.end > trailing.end => Some(year),
        (Some(trailing), _) => Some(trailing),
        (None, year) => year,
    }
}

/// The latest balance.
fn latest(facts: &CompanyFacts, metric: MetricId) -> Option<Observation> {
    facts.series(metric, PeriodKind::Quarter).pop()
}

/// New shares per old share from every split after `day`: what turns a share count stated then
/// into today's, and divides a per-share figure stated then.
pub(crate) fn split_factor(splits: &[Split], day: Day, today: Day) -> f64 {
    splits
        .iter()
        .filter(|split| split.ex_date > day && split.ex_date <= today)
        .map(Split::factor)
        .product()
}

/// Annual report forms of a foreign private issuer whose US listing is depositary receipts.
fn lists_receipts(filings: &CompanyFilings) -> bool {
    filings
        .latest_report()
        .is_some_and(|report| report.form == "20-F")
}

/// The figures of `input`.
pub fn valuation(input: &ValuationInput) -> Valuation {
    ValuationId::ALL
        .into_iter()
        .map(|id| (id, one(input, id)))
        .collect()
}

fn one(input: &ValuationInput, id: ValuationId) -> Result<f64, Unavailable> {
    use Unavailable as U;
    use ValuationId as V;
    let ValuationInput {
        facts,
        filings,
        actions,
        price,
        today,
    } = *input;
    let (price, currency) = price
        .filter(|(price, _)| price.is_finite() && *price > 0.0)
        .ok_or(U::NoPrice)?;
    let splits = actions.map_or(&[][..], |actions| &actions.splits);
    // Dividends are the security's own and need no company figure.
    if id == V::DividendYield {
        let actions = actions.ok_or(U::NotReported)?;
        let since = today.plus(-365);
        let paid: f64 = actions
            .dividends
            .iter()
            .filter(|dividend| dividend.ex_date > since && dividend.ex_date <= today)
            .filter_map(|dividend| match &dividend.payment {
                Payment::Cash {
                    amount,
                    special: false,
                    currency: paid_in,
                    ..
                } if paid_in.as_deref().is_none_or(|paid_in| paid_in == currency) => {
                    Some(amount / split_factor(splits, dividend.ex_date, today))
                }
                _ => None,
            })
            .sum();
        return Ok(paid / price * 100.0);
    }
    if lists_receipts(filings) {
        return Err(U::DepositaryReceipt);
    }
    if facts.currency.as_deref() != Some(currency) {
        return Err(U::CurrencyDiffers);
    }
    let industry = filings
        .industry
        .as_ref()
        .map_or_else(Industry::default, |(code, _)| Industry::from_sic(code));
    let value = |observation: Option<Observation>| {
        observation
            .map(|observation| observation.value())
            .ok_or(U::NotReported)
    };
    let positive = |value: f64| (value > 0.0).then_some(value).ok_or(U::NotMeaningful);
    let earnings_per_share = || -> Result<f64, U> {
        let eps = twelve_months(facts, MetricId::EpsDiluted).ok_or(U::NotReported)?;
        // A filing made after a split already states it split; one made before does not.
        Ok(eps.value() / split_factor(splits, eps.latest.filed, today))
    };
    let market_cap = || -> Result<f64, U> {
        let shares = latest(facts, MetricId::SharesOutstanding)
            .filter(|shares| today.epoch_days() - shares.end.epoch_days() <= SHARES_MAX_AGE_DAYS)
            .ok_or(U::SharesUnknown)?;
        let count = shares.value() * split_factor(splits, shares.latest.filed, today);
        Ok(count * price)
    };
    let enterprise = || -> Result<f64, U> {
        if industry != Industry::General {
            // Debt is a bank's raw material, not its financing.
            return Err(U::NotForIndustry);
        }
        let debt = value(latest(facts, MetricId::TotalDebt))?;
        let cash = value(latest(facts, MetricId::Cash))?;
        Ok(market_cap()? + debt - cash)
    };
    match id {
        V::MarketCap => market_cap(),
        V::EnterpriseValue => enterprise(),
        V::PriceToEarnings => Ok(price / positive(earnings_per_share()?)?),
        V::PriceToSales => {
            let revenue = value(twelve_months(facts, MetricId::Revenue))?;
            Ok(market_cap()? / positive(revenue)?)
        }
        V::PriceToBook => {
            let equity = value(latest(facts, MetricId::Equity))?;
            Ok(market_cap()? / positive(equity)?)
        }
        V::EvToEbitda => {
            let enterprise = enterprise()?;
            let ebitda = value(twelve_months(facts, MetricId::Ebitda))?;
            Ok(enterprise / positive(ebitda)?)
        }
        V::EarningsYield => Ok(earnings_per_share()? / price * 100.0),
        V::FreeCashFlowYield => {
            if industry != Industry::General {
                return Err(U::NotForIndustry);
            }
            let free = value(twelve_months(facts, MetricId::FreeCashFlow))?;
            Ok(free / market_cap()? * 100.0)
        }
        V::DividendYield => Err(U::NotReported),
    }
}
