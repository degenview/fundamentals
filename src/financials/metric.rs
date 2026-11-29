//! The metric registry: the one list of what is known about a company, the XBRL concepts each
//! figure is read from (in order of preference, per period, since filers change concepts over
//! time) and the identifier Pine's `request.financial` uses for it.

/// A concept of a taxonomy: `us-gaap` or `ifrs-full` or `dei`, and the tag.
pub(super) type Concept = (&'static str, &'static str);

/// How a metric behaves over time.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MetricKind {
    /// Accumulates over a period: revenue, cash flows. Periods can be derived by subtraction and
    /// summed into trailing twelve months.
    Flow,
    /// A balance at a moment: assets, debt. Never differenced or summed.
    Balance,
    /// A figure per share over a period. A period derived by subtraction is only approximate,
    /// since the share count differs between periods.
    PerShare,
    /// A weighted share count over a period: never derived or summed.
    WeightedShares,
    /// One figure of a period over another. Worked out per period, never derived or summed.
    Ratio,
}

/// What a metric is counted in.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MetricUnit {
    /// The reporting currency.
    Money,
    /// The reporting currency per share.
    MoneyPerShare,
    /// A number of shares.
    Shares,
    /// A share of a whole, in percent: 25 is a quarter.
    Percent,
    /// A plain multiple: 1.5 is one and a half times.
    Times,
}

/// How a figure without a concept of its own is worked out, from figures of the same period.
#[derive(Clone, Copy, Debug)]
pub(super) enum Formula {
    /// The first less the others.
    Difference(&'static [MetricId]),
    /// All added.
    Sum(&'static [MetricId]),
    /// A balance some filers do not state, worked out from others of the same date.
    Balance(&'static [Term]),
    /// `numerator / denominator × scale`. None where the denominator is zero or negative:
    /// the ratio would not mean what its name says.
    Quotient {
        numerator: &'static [MetricId],
        /// Subtracted from the numerator.
        less: &'static [MetricId],
        denominator: MetricId,
        scale: f64,
        /// The denominator is the mean of the balance at the start and end of the period, as a
        /// return on it is reckoned. Only for periods of twelve months.
        averaged: bool,
    },
}

const fn percent(numerator: &'static [MetricId], denominator: MetricId) -> Formula {
    Formula::Quotient {
        numerator,
        less: &[],
        denominator,
        scale: 100.0,
        averaged: false,
    }
}

const fn times(
    numerator: &'static [MetricId],
    less: &'static [MetricId],
    denominator: MetricId,
) -> Formula {
    Formula::Quotient {
        numerator,
        less,
        denominator,
        scale: 1.0,
        averaged: false,
    }
}

const fn returned(denominator: MetricId) -> Formula {
    Formula::Quotient {
        numerator: &[MetricId::NetIncome],
        less: &[],
        denominator,
        scale: 100.0,
        averaged: true,
    }
}

pub(super) struct Definition {
    pub kind: MetricKind,
    pub unit: MetricUnit,
    pub pine: Option<&'static str>,
    pub concepts: &'static [Concept],
    /// Used for a period none of the concepts covers.
    pub formula: Option<Formula>,
}

macro_rules! metrics {
    ($($(#[$doc:meta])* $name:ident {
        $kind:ident, $unit:ident, pine: $pine:expr,
        concepts: [$($concept:expr),* $(,)?] $(, formula: $formula:expr)? $(,)?
    })*) => {
        /// A figure about a company.
        #[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
        pub enum MetricId {
            $($(#[$doc])* $name,)*
        }

        impl MetricId {
            /// Every metric, in registry order.
            pub const ALL: &'static [Self] = &[$(Self::$name,)*];

            pub(super) fn definition(self) -> Definition {
                match self {
                    $(Self::$name => Definition {
                        kind: MetricKind::$kind,
                        unit: MetricUnit::$unit,
                        pine: $pine,
                        concepts: const { &[$($concept),*] },
                        formula: metrics!(@formula $($formula)?),
                    },)*
                }
            }
        }
    };
    (@formula) => { None };
    (@formula $formula:expr) => { Some($formula) };
}

/// One term of a [`Formula::Balance`]: the first of its concepts a date has, so concepts that
/// overlap are not both counted.
#[derive(Clone, Copy, Debug)]
pub(super) struct Term {
    /// 1 to add it, -1 to take it away.
    pub sign: f64,
    /// Without it there is no figure. Of the terms that are not, any may be missing.
    pub required: bool,
    pub concepts: &'static [Concept],
}

const fn term(sign: f64, required: bool, concepts: &'static [Concept]) -> Term {
    Term {
        sign,
        required,
        concepts,
    }
}

/// Equity with the share of subsidiaries that others own.
const EQUITY_WITH_NCI: &str =
    "StockholdersEquityIncludingPortionAttributableToNoncontrollingInterest";

/// What short-term debt is made of where it is not stated as one figure.
const SHORT_TERM_DEBT: &[Term] = &[
    term(1.0, false, &[gaap("LongTermDebtCurrent")]),
    // Commercial paper is one of the short-term borrowings.
    term(
        1.0,
        false,
        &[gaap("ShortTermBorrowings"), gaap("CommercialPaper")],
    ),
];

/// The owners' equity where only the total with others' share is stated.
const EQUITY: &[Term] = &[
    term(1.0, true, &[gaap(EQUITY_WITH_NCI)]),
    term(-1.0, false, &[gaap("MinorityInterest")]),
];

/// Liabilities where the balance sheet states only its totals: everything on that side that is
/// neither equity nor between the two.
const LIABILITIES: &[Term] = &[
    term(
        1.0,
        true,
        &[
            gaap("LiabilitiesAndStockholdersEquity"),
            ifrs("EquityAndLiabilities"),
        ],
    ),
    term(
        -1.0,
        true,
        &[
            gaap(EQUITY_WITH_NCI),
            gaap("StockholdersEquity"),
            gaap("PartnersCapitalIncludingPortionAttributableToNoncontrollingInterest"),
            gaap("PartnersCapital"),
            ifrs("Equity"),
        ],
    ),
    term(
        -1.0,
        false,
        &[
            gaap(
                "TemporaryEquityCarryingAmountIncludingPortionAttributableToNoncontrollingInterests",
            ),
            gaap("RedeemableNoncontrollingInterestEquityCarryingAmount"),
            gaap("TemporaryEquityCarryingAmountAttributableToParent"),
        ],
    ),
];

const fn gaap(tag: &'static str) -> Concept {
    ("us-gaap", tag)
}
const fn ifrs(tag: &'static str) -> Concept {
    ("ifrs-full", tag)
}

use Formula::{Balance, Difference, Sum};

metrics! {
    /// Total revenue.
    Revenue { Flow, Money, pine: Some("TOTAL_REVENUE"), concepts: [
        gaap("Revenues"),
        // A bank's total, which several state under no other concept.
        gaap("RevenuesNetOfInterestExpense"),
        // A utility's total; what it tags as revenue from customers is only part, in a note.
        gaap("RegulatedAndUnregulatedOperatingRevenue"),
        gaap("RevenueFromContractWithCustomerExcludingAssessedTax"),
        gaap("RevenueFromContractWithCustomerIncludingAssessedTax"),
        gaap("SalesRevenueNet"),
        ifrs("Revenue"),
        ifrs("RevenueFromContractsWithCustomers"),
    ] }
    /// Cost of the goods and services sold.
    CostOfRevenue { Flow, Money, pine: Some("COST_OF_GOODS"), concepts: [
        gaap("CostOfRevenue"),
        gaap("CostOfGoodsAndServicesSold"),
        gaap("CostOfGoodsSold"),
        ifrs("CostOfSales"),
    ] }
    /// Revenue less cost of revenue.
    GrossProfit { Flow, Money, pine: Some("GROSS_PROFIT"), concepts: [
        gaap("GrossProfit"),
        ifrs("GrossProfit"),
    ], formula: Difference(&[Self::Revenue, Self::CostOfRevenue]) }
    /// Research and development.
    ResearchAndDevelopment { Flow, Money, pine: Some("RESEARCH_AND_DEV"), concepts: [
        gaap("ResearchAndDevelopmentExpense"),
        ifrs("ResearchAndDevelopmentExpense"),
    ] }
    /// Selling, general and administrative expenses.
    SellingGeneralAdmin { Flow, Money, pine: Some("SELL_GEN_ADMIN_EXP_TOTAL"), concepts: [
        gaap("SellingGeneralAndAdministrativeExpense"),
        ifrs("SellingGeneralAndAdministrativeExpense"),
    ] }
    /// Operating expenses without the cost of revenue.
    OperatingExpenses { Flow, Money, pine: Some("OPERATING_EXPENSES"), concepts: [
        gaap("OperatingExpenses"),
        ifrs("OperatingExpense"),
    ] }
    /// Operating income.
    OperatingIncome { Flow, Money, pine: Some("OPER_INCOME"), concepts: [
        gaap("OperatingIncomeLoss"),
        ifrs("ProfitLossFromOperatingActivities"),
    ] }
    /// Depreciation and amortization, from the cash flow statement.
    DepreciationAmortization {
        Flow, Money, pine: Some("CASH_FLOW_DEPRECATION_N_AMORTIZATION"), concepts: [
            gaap("DepreciationDepletionAndAmortization"),
            gaap("DepreciationAmortizationAndAccretionNet"),
            gaap("DepreciationAndAmortization"),
            ifrs("DepreciationAndAmortisationExpense"),
        ]
    }
    /// Operating income plus depreciation and amortization.
    Ebitda { Flow, Money, pine: Some("EBITDA"), concepts: [],
        formula: Sum(&[Self::OperatingIncome, Self::DepreciationAmortization]) }
    /// Income before tax.
    PretaxIncome { Flow, Money, pine: Some("PRETAX_INCOME"), concepts: [
        gaap("IncomeLossFromContinuingOperationsBeforeIncomeTaxesExtraordinaryItemsNoncontrollingInterest"),
        gaap("IncomeLossFromContinuingOperationsBeforeIncomeTaxesMinorityInterestAndIncomeLossFromEquityMethodInvestments"),
        ifrs("ProfitLossBeforeTax"),
    ] }
    /// Income tax expense.
    IncomeTax { Flow, Money, pine: Some("INCOME_TAX"), concepts: [
        gaap("IncomeTaxExpenseBenefit"),
        ifrs("IncomeTaxExpenseContinuingOperations"),
    ] }
    /// Net income attributable to the company's shareholders.
    NetIncome { Flow, Money, pine: Some("NET_INCOME"), concepts: [
        gaap("NetIncomeLoss"),
        ifrs("ProfitLossAttributableToOwnersOfParent"),
        // The owners' share, where only the total with others' share is stated otherwise.
        gaap("NetIncomeLossAvailableToCommonStockholdersBasic"),
        gaap("ProfitLoss"),
        ifrs("ProfitLoss"),
    ] }
    /// Basic earnings per share.
    EpsBasic { PerShare, MoneyPerShare, pine: Some("EARNINGS_PER_SHARE_BASIC"), concepts: [
        gaap("EarningsPerShareBasic"),
        ifrs("BasicEarningsLossPerShare"),
    ] }
    /// Diluted earnings per share.
    EpsDiluted { PerShare, MoneyPerShare, pine: Some("EARNINGS_PER_SHARE_DILUTED"), concepts: [
        gaap("EarningsPerShareDiluted"),
        ifrs("DilutedEarningsLossPerShare"),
    ] }
    /// Diluted weighted average shares.
    DilutedShares { WeightedShares, Shares, pine: Some("DILUTED_SHARES_OUTSTANDING"), concepts: [
        gaap("WeightedAverageNumberOfDilutedSharesOutstanding"),
        ifrs("AdjustedWeightedAverageShares"),
    ] }
    /// Net interest income, banks.
    NetInterestIncome { Flow, Money, pine: None, concepts: [
        gaap("InterestIncomeExpenseNet"),
    ] }
    /// Income that is not interest, banks.
    NoninterestIncome { Flow, Money, pine: None, concepts: [
        gaap("NoninterestIncome"),
    ] }
    /// Provision for credit losses, banks.
    CreditLossProvision { Flow, Money, pine: None, concepts: [
        gaap("ProvisionForLoanLeaseAndOtherLosses"),
        gaap("ProvisionForLoanAndLeaseLosses"),
        gaap("ProvisionForCreditLossExpenseReversal"),
    ] }
    /// Expenses that are not interest, banks.
    NoninterestExpense { Flow, Money, pine: None, concepts: [
        gaap("NoninterestExpense"),
    ] }
    /// Premiums earned, insurers.
    PremiumsEarned { Flow, Money, pine: None, concepts: [
        gaap("PremiumsEarnedNet"),
    ] }
    /// Net investment income, insurers.
    NetInvestmentIncome { Flow, Money, pine: None, concepts: [
        gaap("NetInvestmentIncome"),
    ] }
    /// Claims, losses and benefits, insurers.
    ClaimsAndBenefits { Flow, Money, pine: None, concepts: [
        gaap("PolicyholderBenefitsAndClaimsIncurredNet"),
        gaap("BenefitsLossesAndExpenses"),
    ] }

    /// Total assets.
    TotalAssets { Balance, Money, pine: Some("TOTAL_ASSETS"), concepts: [
        gaap("Assets"),
        ifrs("Assets"),
    ] }
    /// Cash and cash equivalents.
    Cash { Balance, Money, pine: Some("CASH_N_EQUIVALENTS"), concepts: [
        gaap("CashAndCashEquivalentsAtCarryingValue"),
        gaap("CashAndDueFromBanks"),
        gaap("Cash"),
        ifrs("CashAndCashEquivalents"),
        // Some state cash only together with what is restricted.
        gaap("CashCashEquivalentsRestrictedCashAndRestrictedCashEquivalents"),
    ] }
    /// Trade receivables, net.
    Receivables { Balance, Money, pine: Some("ACCOUNTS_RECEIVABLES_NET"), concepts: [
        gaap("AccountsReceivableNetCurrent"),
        gaap("ReceivablesNetCurrent"),
        ifrs("TradeAndOtherCurrentReceivables"),
    ] }
    /// Inventory.
    Inventory { Balance, Money, pine: Some("TOTAL_INVENTORY"), concepts: [
        gaap("InventoryNet"),
        ifrs("Inventories"),
    ] }
    /// Current assets.
    CurrentAssets { Balance, Money, pine: Some("TOTAL_CURRENT_ASSETS"), concepts: [
        gaap("AssetsCurrent"),
        ifrs("CurrentAssets"),
    ] }
    /// Assets that are not current.
    NonCurrentAssets { Balance, Money, pine: Some("TOTAL_NON_CURRENT_ASSETS"), concepts: [
        gaap("AssetsNoncurrent"),
        ifrs("NoncurrentAssets"),
    ], formula: Difference(&[Self::TotalAssets, Self::CurrentAssets]) }
    /// Loans, net, banks.
    Loans { Balance, Money, pine: None, concepts: [
        gaap("FinancingReceivableExcludingAccruedInterestAfterAllowanceForCreditLoss"),
        gaap("LoansAndLeasesReceivableNetReportedAmount"),
    ] }
    /// Deposits, banks.
    Deposits { Balance, Money, pine: None, concepts: [
        gaap("Deposits"),
    ] }
    /// Total liabilities.
    TotalLiabilities { Balance, Money, pine: Some("TOTAL_LIABILITIES"), concepts: [
        gaap("Liabilities"),
        ifrs("Liabilities"),
    ], formula: Balance(LIABILITIES) }
    /// Current liabilities.
    CurrentLiabilities { Balance, Money, pine: Some("TOTAL_CURRENT_LIABILITIES"), concepts: [
        gaap("LiabilitiesCurrent"),
        ifrs("CurrentLiabilities"),
    ] }
    /// Debt due within a year, current portion of long-term debt included.
    ShortTermDebt { Balance, Money, pine: Some("SHORT_TERM_DEBT"), concepts: [
        gaap("DebtCurrent"),
        ifrs("CurrentBorrowingsAndCurrentPortionOfNoncurrentBorrowings"),
        ifrs("CurrentBorrowings"),
    ], formula: Balance(SHORT_TERM_DEBT) }
    /// Debt due after a year.
    LongTermDebt { Balance, Money, pine: Some("LONG_TERM_DEBT"), concepts: [
        gaap("LongTermDebtNoncurrent"),
        gaap("LongTermDebtAndCapitalLeaseObligations"),
        ifrs("NoncurrentPortionOfNoncurrentBorrowings"),
        ifrs("LongtermBorrowings"),
    ] }
    /// Short-term plus long-term debt.
    TotalDebt { Balance, Money, pine: Some("TOTAL_DEBT"), concepts: [],
        formula: Sum(&[Self::ShortTermDebt, Self::LongTermDebt]) }
    /// Shareholders' equity.
    Equity { Balance, Money, pine: Some("SHRHLDRS_EQUITY"), concepts: [
        gaap("StockholdersEquity"),
        // A partnership's.
        gaap("PartnersCapital"),
        ifrs("EquityAttributableToOwnersOfParent"),
        ifrs("Equity"),
    ], formula: Balance(EQUITY) }
    /// Retained earnings.
    RetainedEarnings { Balance, Money, pine: Some("RETAINED_EARNINGS"), concepts: [
        gaap("RetainedEarningsAccumulatedDeficit"),
        ifrs("RetainedEarnings"),
    ] }
    /// Common shares outstanding.
    SharesOutstanding { Balance, Shares, pine: Some("TOTAL_SHARES_OUTSTANDING"), concepts: [
        gaap("CommonStockSharesOutstanding"),
        ("dei", "EntityCommonStockSharesOutstanding"),
        ifrs("NumberOfSharesOutstanding"),
    ] }

    /// Cash from operating activities.
    OperatingCashFlow { Flow, Money, pine: Some("CASH_F_OPERATING_ACTIVITIES"), concepts: [
        gaap("NetCashProvidedByUsedInOperatingActivities"),
        gaap("NetCashProvidedByUsedInOperatingActivitiesContinuingOperations"),
        ifrs("CashFlowsFromUsedInOperatingActivities"),
    ] }
    /// Cash from investing activities.
    InvestingCashFlow { Flow, Money, pine: Some("CASH_F_INVESTING_ACTIVITIES"), concepts: [
        gaap("NetCashProvidedByUsedInInvestingActivities"),
        gaap("NetCashProvidedByUsedInInvestingActivitiesContinuingOperations"),
        ifrs("CashFlowsFromUsedInInvestingActivities"),
    ] }
    /// Cash from financing activities.
    FinancingCashFlow { Flow, Money, pine: Some("CASH_F_FINANCING_ACTIVITIES"), concepts: [
        gaap("NetCashProvidedByUsedInFinancingActivities"),
        gaap("NetCashProvidedByUsedInFinancingActivitiesContinuingOperations"),
        ifrs("CashFlowsFromUsedInFinancingActivities"),
    ] }
    /// Payments for property, plant and equipment, as a positive amount paid.
    CapitalExpenditure { Flow, Money, pine: Some("CAPITAL_EXPENDITURES"), concepts: [
        gaap("PaymentsToAcquirePropertyPlantAndEquipment"),
        gaap("PaymentsToAcquireProductiveAssets"),
        ifrs("PurchaseOfPropertyPlantAndEquipmentClassifiedAsInvestingActivities"),
    ] }
    /// Operating cash flow less capital expenditure.
    FreeCashFlow { Flow, Money, pine: Some("FREE_CASH_FLOW"), concepts: [],
        formula: Difference(&[Self::OperatingCashFlow, Self::CapitalExpenditure]) }
    /// Dividends paid, as a positive amount paid.
    DividendsPaid { Flow, Money, pine: Some("TOTAL_CASH_DIVIDENDS_PAID"), concepts: [
        gaap("PaymentsOfDividends"),
        gaap("PaymentsOfDividendsCommonStock"),
        ifrs("DividendsPaidClassifiedAsFinancingActivities"),
        ifrs("DividendsPaidToEquityHoldersOfParentClassifiedAsFinancingActivities"),
    ] }
    /// Shares bought back, as a positive amount paid.
    ShareRepurchases { Flow, Money, pine: Some("PURCHASE_OF_STOCK"), concepts: [
        gaap("PaymentsForRepurchaseOfCommonStock"),
        ifrs("PaymentsToAcquireOrRedeemEntitysShares"),
    ] }
    /// Change in cash over the period.
    NetChangeInCash { Flow, Money, pine: None, concepts: [
        gaap("CashCashEquivalentsRestrictedCashAndRestrictedCashEquivalentsPeriodIncreaseDecreaseIncludingExchangeRateEffect"),
        gaap("CashAndCashEquivalentsPeriodIncreaseDecrease"),
        ifrs("IncreaseDecreaseInCashAndCashEquivalents"),
    ] }

    /// Dividends declared per share.
    DividendsPerShare { PerShare, MoneyPerShare, pine: Some("DPS_COMMON_STOCK_PRIM_ISSUE"),
        concepts: [
            gaap("CommonStockDividendsPerShareDeclared"),
            gaap("CommonStockDividendsPerShareCashPaid"),
            ifrs("DividendsPaidOrdinarySharesPerShare"),
        ] }
    /// Shareholders' equity per share outstanding.
    BookValuePerShare { Ratio, MoneyPerShare, pine: Some("BOOK_VALUE_PER_SHARE"), concepts: [],
        formula: times(&[Self::Equity], &[], Self::SharesOutstanding) }
    /// EBITDA as a share of revenue.
    EbitdaMargin { Ratio, Percent, pine: Some("EBITDA_MARGIN"), concepts: [],
        formula: percent(&[Self::Ebitda], Self::Revenue) }
    /// Gross profit as a share of revenue.
    GrossMargin { Ratio, Percent, pine: Some("GROSS_MARGIN"), concepts: [],
        formula: percent(&[Self::GrossProfit], Self::Revenue) }
    /// Operating income as a share of revenue.
    OperatingMargin { Ratio, Percent, pine: Some("OPERATING_MARGIN"), concepts: [],
        formula: percent(&[Self::OperatingIncome], Self::Revenue) }
    /// Net income as a share of revenue.
    NetMargin { Ratio, Percent, pine: Some("NET_MARGIN"), concepts: [],
        formula: percent(&[Self::NetIncome], Self::Revenue) }
    /// Free cash flow as a share of revenue.
    FreeCashFlowMargin { Ratio, Percent, pine: Some("FREE_CASH_FLOW_MARGIN"), concepts: [],
        formula: percent(&[Self::FreeCashFlow], Self::Revenue) }
    /// Twelve months' net income over average equity.
    ReturnOnEquity { Ratio, Percent, pine: Some("RETURN_ON_EQUITY"), concepts: [],
        formula: returned(Self::Equity) }
    /// Twelve months' net income over average assets.
    ReturnOnAssets { Ratio, Percent, pine: Some("RETURN_ON_ASSETS"), concepts: [],
        formula: returned(Self::TotalAssets) }
    /// Current assets over current liabilities.
    CurrentRatio { Ratio, Times, pine: Some("CURRENT_RATIO"), concepts: [],
        formula: times(&[Self::CurrentAssets], &[], Self::CurrentLiabilities) }
    /// Current assets without inventory over current liabilities.
    QuickRatio { Ratio, Times, pine: Some("QUICK_RATIO"), concepts: [],
        formula: times(&[Self::CurrentAssets], &[Self::Inventory], Self::CurrentLiabilities) }
    /// Total debt over shareholders' equity.
    DebtToEquity { Ratio, Times, pine: Some("DEBT_TO_EQUITY"), concepts: [],
        formula: times(&[Self::TotalDebt], &[], Self::Equity) }
    /// Total debt over total assets.
    DebtToAssets { Ratio, Times, pine: Some("DEBT_TO_ASSET"), concepts: [],
        formula: times(&[Self::TotalDebt], &[], Self::TotalAssets) }
    /// Total liabilities as a share of total assets.
    LiabilitiesToAssets { Ratio, Percent, pine: None, concepts: [],
        formula: percent(&[Self::TotalLiabilities], Self::TotalAssets) }
    /// Revenue over average assets, twelve months.
    AssetTurnover { Ratio, Times, pine: Some("ASSET_TURNOVER"), concepts: [],
        formula: Formula::Quotient {
            numerator: &[Self::Revenue], less: &[], denominator: Self::TotalAssets,
            scale: 1.0, averaged: true,
        } }
    /// Dividends paid as a share of net income.
    PayoutRatio { Ratio, Percent, pine: Some("DIVIDEND_PAYOUT_RATIO"), concepts: [],
        formula: percent(&[Self::DividendsPaid], Self::NetIncome) }
}

impl MetricId {
    /// How it behaves over time.
    pub fn kind(self) -> MetricKind {
        self.definition().kind
    }

    /// What it is counted in.
    pub fn unit(self) -> MetricUnit {
        self.definition().unit
    }

    /// The identifier `request.financial` uses, if Pine has one.
    pub fn pine_id(self) -> Option<&'static str> {
        self.definition().pine
    }

    /// The metric of a Pine identifier.
    pub fn from_pine_id(id: &str) -> Option<Self> {
        Self::ALL
            .iter()
            .copied()
            .find(|metric| metric.pine_id() == Some(id))
    }
}

/// Every concept any metric reads: the only facts worth keeping.
pub(super) fn concepts() -> impl Iterator<Item = Concept> {
    MetricId::ALL.iter().flat_map(|metric| {
        let definition = metric.definition();
        let terms = match definition.formula {
            Some(Formula::Balance(terms)) => terms,
            _ => &[],
        };
        let of_terms = terms.iter().flat_map(|term| term.concepts);
        definition.concepts.iter().chain(of_terms).copied()
    })
}
