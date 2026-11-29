//! Which metrics each statement shows, and in what order, per kind of business. A bank or an
//! insurer is not forced into an industrial company's statements.

use super::MetricId;

/// The kind of business, which decides the shape of its statements.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Industry {
    /// Anything that is not below.
    #[default]
    General,
    /// Banks and other deposit takers.
    Bank,
    /// Insurers.
    Insurer,
}

impl Industry {
    /// From a Standard Industrial Classification code.
    pub fn from_sic(code: &str) -> Self {
        match code.parse::<u32>() {
            Ok(6000..=6199) => Self::Bank,
            Ok(6300..=6411) => Self::Insurer,
            _ => Self::General,
        }
    }
}

/// One of the three statements.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Statement {
    /// What was earned.
    Income,
    /// What is owned and owed.
    BalanceSheet,
    /// Where cash went.
    CashFlow,
    /// Ratios: margins, returns, liquidity and debt.
    Ratios,
}

/// One line of a statement.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct StatementRow {
    /// The figure.
    pub metric: MetricId,
    /// A part of the line above it, shown when that line is expanded.
    pub part: bool,
}

const fn line(metric: MetricId) -> StatementRow {
    StatementRow {
        metric,
        part: false,
    }
}
const fn part(metric: MetricId) -> StatementRow {
    StatementRow { metric, part: true }
}

impl Statement {
    /// Its lines for a business of `industry`.
    pub fn rows(self, industry: Industry) -> &'static [StatementRow] {
        use Industry::{Bank, General, Insurer};
        use MetricId as M;
        match (self, industry) {
            (Self::Income, General) => {
                const {
                    &[
                        line(M::Revenue),
                        part(M::CostOfRevenue),
                        line(M::GrossProfit),
                        line(M::OperatingExpenses),
                        part(M::ResearchAndDevelopment),
                        part(M::SellingGeneralAdmin),
                        line(M::OperatingIncome),
                        line(M::Ebitda),
                        part(M::DepreciationAmortization),
                        line(M::PretaxIncome),
                        line(M::IncomeTax),
                        line(M::NetIncome),
                        line(M::EpsBasic),
                        line(M::EpsDiluted),
                        line(M::DilutedShares),
                    ]
                }
            }
            (Self::Income, Bank) => {
                const {
                    &[
                        line(M::Revenue),
                        part(M::NetInterestIncome),
                        part(M::NoninterestIncome),
                        line(M::CreditLossProvision),
                        line(M::NoninterestExpense),
                        line(M::PretaxIncome),
                        line(M::IncomeTax),
                        line(M::NetIncome),
                        line(M::EpsBasic),
                        line(M::EpsDiluted),
                        line(M::DilutedShares),
                    ]
                }
            }
            (Self::Income, Insurer) => {
                const {
                    &[
                        line(M::Revenue),
                        part(M::PremiumsEarned),
                        part(M::NetInvestmentIncome),
                        line(M::ClaimsAndBenefits),
                        line(M::PretaxIncome),
                        line(M::IncomeTax),
                        line(M::NetIncome),
                        line(M::EpsBasic),
                        line(M::EpsDiluted),
                        line(M::DilutedShares),
                    ]
                }
            }
            (Self::BalanceSheet, General) => {
                const {
                    &[
                        line(M::TotalAssets),
                        line(M::CurrentAssets),
                        part(M::Cash),
                        part(M::Receivables),
                        part(M::Inventory),
                        line(M::NonCurrentAssets),
                        line(M::TotalLiabilities),
                        line(M::CurrentLiabilities),
                        line(M::TotalDebt),
                        part(M::ShortTermDebt),
                        part(M::LongTermDebt),
                        line(M::Equity),
                        part(M::RetainedEarnings),
                        line(M::SharesOutstanding),
                    ]
                }
            }
            (Self::BalanceSheet, Bank) => {
                const {
                    &[
                        line(M::TotalAssets),
                        part(M::Cash),
                        part(M::Loans),
                        line(M::TotalLiabilities),
                        part(M::Deposits),
                        part(M::LongTermDebt),
                        line(M::Equity),
                        part(M::RetainedEarnings),
                        line(M::SharesOutstanding),
                    ]
                }
            }
            (Self::BalanceSheet, Insurer) => {
                const {
                    &[
                        line(M::TotalAssets),
                        part(M::Cash),
                        line(M::TotalLiabilities),
                        part(M::LongTermDebt),
                        line(M::Equity),
                        part(M::RetainedEarnings),
                        line(M::SharesOutstanding),
                    ]
                }
            }
            (Self::Ratios, General) => {
                const {
                    &[
                        line(M::GrossMargin),
                        line(M::OperatingMargin),
                        line(M::NetMargin),
                        line(M::FreeCashFlowMargin),
                        line(M::ReturnOnEquity),
                        line(M::ReturnOnAssets),
                        line(M::CurrentRatio),
                        line(M::QuickRatio),
                        line(M::DebtToEquity),
                        line(M::DebtToAssets),
                        line(M::AssetTurnover),
                        line(M::PayoutRatio),
                    ]
                }
            }
            // Margins on sales and current ratios say nothing about a bank or an insurer.
            (Self::Ratios, Bank | Insurer) => {
                const {
                    &[
                        line(M::NetMargin),
                        line(M::ReturnOnEquity),
                        line(M::ReturnOnAssets),
                        line(M::PayoutRatio),
                    ]
                }
            }
            (Self::CashFlow, _) => {
                const {
                    &[
                        line(M::OperatingCashFlow),
                        part(M::DepreciationAmortization),
                        line(M::InvestingCashFlow),
                        part(M::CapitalExpenditure),
                        line(M::FinancingCashFlow),
                        part(M::DividendsPaid),
                        part(M::ShareRepurchases),
                        line(M::NetChangeInCash),
                        line(M::FreeCashFlow),
                    ]
                }
            }
        }
    }
}
