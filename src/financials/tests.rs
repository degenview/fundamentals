//! Fixtures shaped like EDGAR's answers: a company whose fiscal year ends in late September.

use super::*;
use crate::{CompanyFilings, Filing};
use std::fmt::Write;

/// (start, end, value, accession, form, filed)
type Row<'a> = (&'a str, &'a str, f64, &'a str, &'a str, &'a str);

fn concept(tag: &str, unit: &str, rows: &[Row]) -> String {
    let mut facts = String::new();
    for (start, end, value, accession, form, filed) in rows {
        let start = if start.is_empty() {
            String::new()
        } else {
            format!("\"start\":\"{start}\",")
        };
        let _ = write!(
            facts,
            "{{{start}\"end\":\"{end}\",\"val\":{value},\"accn\":\"{accession}\",\"form\":\"{form}\",\
             \"filed\":\"{filed}\",\"fy\":1999,\"fp\":\"Q9\",\"frame\":\"CY1999\"}},"
        );
    }
    format!(
        "\"{tag}\":{{\"label\":\"x\",\"units\":{{\"{unit}\":[{}]}}}}",
        facts.trim_end_matches(',')
    )
}

fn facts(gaap: &[String]) -> CompanyFacts {
    let body = format!(
        r#"{{"cik":1,"entityName":"Fixture","facts":{{"us-gaap":{{{}}}}}}}"#,
        gaap.join(",")
    );
    parse_facts(body.as_bytes(), &[]).expect("facts")
}

const Q1: (&str, &str) = ("2023-10-01", "2023-12-30");
const Q2: (&str, &str) = ("2023-12-31", "2024-03-30");
const Q3: (&str, &str) = ("2024-03-31", "2024-06-29");
const YEAR: (&str, &str) = ("2023-10-01", "2024-09-28");

fn row(period: (&'static str, &'static str), value: f64, form: &'static str) -> Row<'static> {
    let (accession, filed) = match period.1 {
        "2023-12-30" => ("q1", "2024-02-02"),
        "2024-03-30" => ("q2", "2024-05-03"),
        "2024-06-29" => ("q3", "2024-08-02"),
        _ => ("k", "2024-11-01"),
    };
    (period.0, period.1, value, accession, form, filed)
}

/// Net income as a 10-Q writes it: each quarter, and the year to date.
fn net_income() -> String {
    concept(
        "NetIncomeLoss",
        "USD",
        &[
            row(Q1, 30.0, "10-Q"),
            row(Q2, 20.0, "10-Q"),
            row((Q1.0, Q2.1), 50.0, "10-Q"),
            row(Q3, 25.0, "10-Q"),
            row((Q1.0, Q3.1), 75.0, "10-Q"),
            row(YEAR, 100.0, "10-K"),
        ],
    )
}

/// Cash flows are only ever year to date.
fn cash_flow() -> String {
    concept(
        "NetCashProvidedByUsedInOperatingActivities",
        "USD",
        &[
            row(Q1, 40.0, "10-Q"),
            row((Q1.0, Q2.1), 70.0, "10-Q"),
            row((Q1.0, Q3.1), 90.0, "10-Q"),
            row(YEAR, 130.0, "10-K"),
        ],
    )
}

fn values(observations: &[Observation]) -> Vec<(i32, Option<u8>, f64, bool)> {
    observations
        .iter()
        .map(|o| (o.fiscal_year, o.fiscal_part, o.value(), o.derived))
        .collect()
}

#[test]
fn quarters_come_stated_or_from_year_to_date_figures_and_q4_from_the_year() {
    let facts = facts(&[net_income(), cash_flow()]);
    assert_eq!(
        values(&facts.series(MetricId::NetIncome, PeriodKind::Quarter)),
        [
            (2024, Some(1), 30.0, false),
            (2024, Some(2), 20.0, false),
            (2024, Some(3), 25.0, false),
            (2024, Some(4), 25.0, true),
        ]
    );
    assert_eq!(
        values(&facts.series(MetricId::OperatingCashFlow, PeriodKind::Quarter)),
        [
            (2024, Some(1), 40.0, false),
            (2024, Some(2), 30.0, true),
            (2024, Some(3), 20.0, true),
            (2024, Some(4), 40.0, true),
        ]
    );
    assert_eq!(
        values(&facts.series(MetricId::NetIncome, PeriodKind::Year)),
        [(2024, None, 100.0, false)]
    );
    assert_eq!(
        values(&facts.series(MetricId::OperatingCashFlow, PeriodKind::HalfYear)),
        [(2024, Some(1), 70.0, false), (2024, Some(2), 60.0, true)]
    );
    let ttm = facts.series(
        MetricId::OperatingCashFlow,
        PeriodKind::TrailingTwelveMonths,
    );
    assert_eq!(values(&ttm), [(2024, Some(4), 130.0, true)]);
}

#[test]
fn a_derived_quarter_is_public_only_once_everything_it_needs_is() {
    let facts = facts(&[net_income()]);
    let q4 = facts
        .series(MetricId::NetIncome, PeriodKind::Quarter)
        .pop()
        .expect("q4");
    assert_eq!(q4.first.accession, "k");
    let filed: crate::Day = "2024-11-01".parse().unwrap();
    assert!(q4.first.public_ms >= filed.midnight_utc_ms());
}

#[test]
fn a_restatement_keeps_what_was_first_said() {
    let mut rows = vec![row(Q1, 30.0, "10-Q")];
    rows.push((Q1.0, Q1.1, 28.0, "restated", "10-Q/A", "2024-06-01"));
    // Saying the same again later is not a revision.
    rows.push((Q1.0, Q1.1, 28.0, "again", "10-K", "2024-11-01"));
    rows.push(row(YEAR, 100.0, "10-K"));
    let facts = facts(&[concept("NetIncomeLoss", "USD", &rows)]);
    let quarter = &facts.series(MetricId::NetIncome, PeriodKind::Quarter)[0];
    assert_eq!((quarter.first.value, quarter.value()), (30.0, 28.0));
    assert_eq!(quarter.latest.accession, "restated");
}

#[test]
fn acceptance_times_come_from_the_filings_and_are_otherwise_the_end_of_the_day() {
    let body = format!(
        r#"{{"facts":{{"us-gaap":{{{}}}}}}}"#,
        concept(
            "NetIncomeLoss",
            "USD",
            &[row(Q1, 1.0, "10-Q"), row(YEAR, 4.0, "10-K")]
        )
    );
    let filing = Filing {
        accession: "q1".into(),
        form: "10-Q".into(),
        filed: "2024-02-02".parse().unwrap(),
        period: None,
        accepted_ms: 1_706_900_000_000,
        document: String::new(),
        description: String::new(),
        items: Vec::new(),
    };
    let facts = parse_facts(body.as_bytes(), &[filing]).expect("facts");
    let quarter = &facts.series(MetricId::NetIncome, PeriodKind::Quarter)[0];
    assert_eq!(quarter.first.public_ms, 1_706_900_000_000);
    let year = &facts.series(MetricId::NetIncome, PeriodKind::Year)[0];
    let next: crate::Day = "2024-11-02".parse().unwrap();
    assert_eq!(year.first.public_ms, next.midnight_utc_ms() - 1);
}

#[test]
fn balances_are_read_at_period_ends_and_never_summed() {
    let assets = concept(
        "Assets",
        "USD",
        &[
            ("", Q1.1, 500.0, "q1", "10-Q", "2024-02-02"),
            ("", Q2.1, 520.0, "q2", "10-Q", "2024-05-03"),
            ("", YEAR.1, 600.0, "k", "10-K", "2024-11-01"),
        ],
    );
    let facts = facts(&[net_income(), assets]);
    assert_eq!(
        values(&facts.series(MetricId::TotalAssets, PeriodKind::Quarter)),
        [
            (2024, Some(1), 500.0, false),
            (2024, Some(2), 520.0, false),
            (2024, Some(4), 600.0, false),
        ]
    );
    assert_eq!(
        values(&facts.series(MetricId::TotalAssets, PeriodKind::Year)),
        [(2024, None, 600.0, false)]
    );
    assert!(
        facts
            .series(MetricId::TotalAssets, PeriodKind::TrailingTwelveMonths)
            .is_empty()
    );
}

#[test]
fn a_later_concept_fills_only_the_periods_an_earlier_one_leaves_out() {
    let old = concept(
        "SalesRevenueNet",
        "USD",
        &[row(Q1, 9.0, "10-Q"), row(YEAR, 100.0, "10-K")],
    );
    let new = concept(
        "RevenueFromContractWithCustomerExcludingAssessedTax",
        "USD",
        &[row(Q1, 10.0, "10-Q"), row(Q2, 11.0, "10-Q")],
    );
    let facts = facts(&[old, new]);
    let quarters = facts.series(MetricId::Revenue, PeriodKind::Quarter);
    assert_eq!(
        quarters.iter().map(Observation::value).collect::<Vec<_>>(),
        [10.0, 11.0]
    );
    assert_eq!(
        facts.series(MetricId::Revenue, PeriodKind::Year)[0]
            .concept
            .as_deref(),
        Some("us-gaap:SalesRevenueNet")
    );
}

#[test]
fn formulas_need_every_input_of_the_same_period() {
    let capex = concept(
        "PaymentsToAcquirePropertyPlantAndEquipment",
        "USD",
        &[row(Q1, 15.0, "10-Q"), row(YEAR, 60.0, "10-K")],
    );
    let facts = facts(&[cash_flow(), capex]);
    assert_eq!(
        values(&facts.series(MetricId::FreeCashFlow, PeriodKind::Quarter)),
        [(2024, Some(1), 25.0, true)],
        "no capital expenditure for later quarters, so no free cash flow for them"
    );
    assert_eq!(
        values(&facts.series(MetricId::FreeCashFlow, PeriodKind::Year)),
        [(2024, None, 70.0, true)]
    );
    assert!(facts.series(MetricId::Ebitda, PeriodKind::Year).is_empty());
}

#[test]
fn a_per_share_quarter_got_by_subtraction_says_it_is_approximate() {
    let eps = concept(
        "EarningsPerShareDiluted",
        "USD/shares",
        &[row((Q1.0, Q3.1), 4.5, "10-Q"), row(YEAR, 6.0, "10-K")],
    );
    let facts = facts(&[net_income(), eps]);
    let quarters = facts.series(MetricId::EpsDiluted, PeriodKind::Quarter);
    assert_eq!(values(&quarters), [(2024, Some(4), 1.5, true)]);
    assert!(quarters[0].approximate);
}

#[test]
fn a_cover_page_share_count_belongs_to_the_period_its_report_covers() {
    let body = format!(
        r#"{{"facts":{{"us-gaap":{{{}}},"dei":{{{}}}}}}}"#,
        net_income(),
        concept(
            "EntityCommonStockSharesOutstanding",
            "shares",
            &[("", "2024-01-19", 1000.0, "q1", "10-Q", "2024-02-02")]
        )
    );
    let facts = parse_facts(body.as_bytes(), &[]).expect("facts");
    let shares = facts.series(MetricId::SharesOutstanding, PeriodKind::Quarter);
    assert_eq!(values(&shares), [(2024, Some(1), 1000.0, false)]);
    assert_eq!(shares[0].end.to_string(), "2023-12-30");
}

#[test]
fn figures_in_another_currency_are_the_companys_currency() {
    let revenue = concept("Revenues", "EUR", &[row(YEAR, 5.0, "20-F")]);
    let facts = facts(&[revenue]);
    assert_eq!(facts.currency.as_deref(), Some("EUR"));
    assert_eq!(facts.series(MetricId::Revenue, PeriodKind::Year).len(), 1);
}

#[test]
fn only_the_registrys_concepts_are_kept() {
    let facts = facts(&[concept("SomethingElse", "USD", &[row(YEAR, 5.0, "10-K")])]);
    assert!(facts.is_empty());
}

#[test]
fn pine_identifiers_are_unique_and_found_again() {
    let mut seen = std::collections::HashSet::new();
    for &metric in MetricId::ALL {
        if let Some(id) = metric.pine_id() {
            assert!(seen.insert(id), "{id}");
            assert_eq!(MetricId::from_pine_id(id), Some(metric));
        }
    }
    assert_eq!(
        MetricId::from_pine_id("TOTAL_REVENUE"),
        Some(MetricId::Revenue)
    );
}

#[test]
fn banks_and_insurers_have_statements_of_their_own() {
    assert_eq!(Industry::from_sic("6022"), Industry::Bank);
    assert_eq!(Industry::from_sic("6331"), Industry::Insurer);
    assert_eq!(Industry::from_sic("3571"), Industry::General);
    let bank = Statement::Income.rows(Industry::Bank);
    assert!(bank.iter().all(|row| row.metric != MetricId::GrossProfit));
}

#[test]
fn ratios_come_from_figures_of_the_same_period_and_returns_from_average_balances() {
    let (before_start, before_end) = ("2022-10-02", "2023-09-30");
    let assets = concept(
        "Assets",
        "USD",
        &[
            ("", before_end, 300.0, "k0", "10-K", "2023-11-01"),
            ("", YEAR.1, 500.0, "k", "10-K", "2024-11-01"),
        ],
    );
    let income = concept(
        "NetIncomeLoss",
        "USD",
        &[
            (before_start, before_end, 40.0, "k0", "10-K", "2023-11-01"),
            row(YEAR, 100.0, "10-K"),
        ],
    );
    let revenue = concept("Revenues", "USD", &[row(YEAR, 400.0, "10-K")]);
    let facts = facts(&[assets, income, revenue]);
    let year = |metric| {
        facts
            .series(metric, PeriodKind::Year)
            .iter()
            .map(Observation::value)
            .collect::<Vec<_>>()
    };
    assert_eq!(year(MetricId::NetMargin), [25.0]);
    assert_eq!(
        year(MetricId::ReturnOnAssets),
        [25.0],
        "100 on an average of 400"
    );
    assert!(
        facts
            .series(MetricId::ReturnOnAssets, PeriodKind::Quarter)
            .is_empty(),
        "a quarter's income is not a year's return"
    );
}

#[test]
fn a_ratio_over_a_deficit_is_not_given() {
    let balance = |tag, value| {
        concept(
            tag,
            "USD",
            &[("", YEAR.1, value, "k", "10-K", "2024-11-01")],
        )
    };
    let facts = facts(&[
        net_income(),
        balance("StockholdersEquity", -5.0),
        balance("LongTermDebtNoncurrent", 10.0),
        balance("DebtCurrent", 2.0),
    ]);
    assert!(
        !facts
            .series(MetricId::TotalDebt, PeriodKind::Year)
            .is_empty()
    );
    assert!(
        facts
            .series(MetricId::DebtToEquity, PeriodKind::Year)
            .is_empty()
    );
}

#[test]
fn the_latest_figure_of_a_flow_is_twelve_months_never_one_quarter() {
    let company = facts(&[net_income()]);
    // The fourth quarter and the year end on one day.
    assert_eq!(
        company.latest(MetricId::NetIncome).map(|o| o.value()),
        Some(100.0)
    );
    let one_quarter = facts(&[concept("NetIncomeLoss", "USD", &[row(Q1, 30.0, "10-Q")])]);
    assert!(one_quarter.latest(MetricId::NetIncome).is_none());
}

#[test]
fn a_release_gets_the_quarters_figure_where_the_year_ends_with_it() {
    let company = facts(&[net_income()]);
    let end: crate::Day = YEAR.1.parse().unwrap();
    assert_eq!(
        company.by_period_end(MetricId::NetIncome)[&end].value(),
        25.0
    );
}

#[test]
fn a_table_has_only_reported_rows_and_compares_with_a_year_before() {
    let facts = crate::testing::annual_facts(&[
        ("Revenues", &[(2022, 200.0), (2023, 250.0), (2024, 200.0)]),
        ("NetIncomeLoss", &[(2023, -10.0), (2024, 5.0)]),
    ]);
    let rows = Statement::Income.rows(Industry::General);
    let table = facts.table(rows, PeriodKind::Year, 20);
    assert_eq!(
        table
            .columns
            .iter()
            .map(|c| c.fiscal_year)
            .collect::<Vec<_>>(),
        [2022, 2023, 2024]
    );
    assert_eq!(
        table.rows.iter().map(|r| r.metric).collect::<Vec<_>>(),
        [MetricId::Revenue, MetricId::NetIncome]
    );
    let growth = |row: usize| -> Vec<Option<f64>> {
        table.rows[row]
            .cells
            .iter()
            .map(|cell| cell.as_ref().and_then(|cell| cell.growth))
            .collect()
    };
    assert_eq!(growth(0), [None, Some(0.25), Some(-0.2)]);
    // From a loss of 10 to a profit of 5 is up by one and a half times the loss's size.
    assert_eq!(growth(1), [None, None, Some(1.5)]);
    assert!(table.rows[1].cells[0].is_none(), "not reported, not zero");
    assert!(facts.table(rows, PeriodKind::Quarter, 20).is_empty());
    assert_eq!(facts.table(rows, PeriodKind::Year, 2).columns.len(), 2);
}

#[test]
fn a_figure_the_filer_stopped_reporting_is_not_the_latest() {
    // Cash and earnings per share last tagged years before the income still reported.
    let old = ("2017-01-01", "2017-12-31", 5.0, "old", "10-K", "2018-02-01");
    let facts = facts(&[
        net_income(),
        concept(
            "CashAndCashEquivalentsAtCarryingValue",
            "USD",
            &[("", old.1, 5.0, "old", "10-K", "2018-02-01")],
        ),
        concept("EarningsPerShareBasic", "USD/shares", &[old]),
    ]);
    for (metric, kind) in [
        (MetricId::Cash, PeriodKind::Quarter),
        (MetricId::EpsBasic, PeriodKind::Year),
    ] {
        assert_eq!(facts.series(metric, kind).len(), 1, "{metric:?} is history");
        assert!(facts.latest(metric).is_none(), "{metric:?} is not current");
    }
}

#[test]
fn a_stated_year_wins_over_the_sum_of_quarters_ending_with_it() {
    // The quarters add up to 99; the annual report says 100.
    let facts = facts(&[concept(
        "NetIncomeLoss",
        "USD",
        &[
            row(Q1, 30.0, "10-Q"),
            row(Q2, 20.0, "10-Q"),
            row(Q3, 25.0, "10-Q"),
            row(("2024-06-30", YEAR.1), 24.0, "10-K"),
            row(YEAR, 100.0, "10-K"),
        ],
    )]);
    assert_eq!(
        facts.latest(MetricId::NetIncome).map(|o| o.value()),
        Some(100.0)
    );
}

#[test]
fn debt_stated_in_parts_is_added_without_counting_an_overlap_twice() {
    let balance = |tag: &str, value: f64| {
        concept(
            tag,
            "USD",
            &[("", YEAR.1, value, "k", "10-K", "2024-11-01")],
        )
    };
    let assets = balance("Assets", 1_000.0);
    let facts = facts(&[
        net_income(),
        assets,
        balance("LongTermDebtCurrent", 9.0),
        balance("ShortTermBorrowings", 4.0),
        // Already inside the short-term borrowings.
        balance("CommercialPaper", 3.0),
        balance("LongTermDebtNoncurrent", 68.0),
    ]);
    let latest = |metric| facts.latest(metric).map(|o| (o.value(), o.derived));
    assert_eq!(latest(MetricId::ShortTermDebt), Some((13.0, true)));
    assert_eq!(latest(MetricId::TotalDebt), Some((81.0, true)));
}

#[test]
fn a_registrant_without_an_annual_report_still_has_quarters() {
    let facts = facts(&[concept(
        "NetIncomeLoss",
        "USD",
        &[
            row(Q1, 30.0, "10-Q"),
            row(Q2, 20.0, "10-Q"),
            row((Q1.0, Q2.1), 50.0, "10-Q"),
        ],
    )]);
    assert_eq!(
        values(&facts.series(MetricId::NetIncome, PeriodKind::Quarter)),
        [(2024, Some(1), 30.0, false), (2024, Some(2), 20.0, false)]
    );
}

#[test]
fn a_balance_sheet_of_totals_still_gives_equity_and_liabilities() {
    let balance = |tag: &str, value: f64| {
        concept(
            tag,
            "USD",
            &[("", YEAR.1, value, "k", "10-K", "2024-11-01")],
        )
    };
    let facts = facts(&[
        net_income(),
        balance("LiabilitiesAndStockholdersEquity", 1_000.0),
        balance(
            "StockholdersEquityIncludingPortionAttributableToNoncontrollingInterest",
            400.0,
        ),
        balance("MinorityInterest", 30.0),
        balance("RedeemableNoncontrollingInterestEquityCarryingAmount", 5.0),
    ]);
    let latest = |metric| facts.latest(metric).map(|o| o.value());
    assert_eq!(latest(MetricId::Equity), Some(370.0));
    assert_eq!(latest(MetricId::TotalLiabilities), Some(595.0));
}

#[test]
fn a_report_the_figures_do_not_reach_is_named() {
    let company = |period: &str| CompanyFilings {
        cik: crate::Cik::new(1),
        name: "Fixture".into(),
        industry: None,
        filings: vec![Filing {
            accession: "newer".into(),
            form: "10-Q".into(),
            filed: "2025-02-01".parse().unwrap(),
            period: Some(period.parse().unwrap()),
            accepted_ms: 0,
            document: String::new(),
            description: String::new(),
            items: Vec::new(),
        }],
    };
    // The figures end with the year, 2024-09-28.
    let facts = facts(&[net_income()]);
    assert!(facts.missing_report(&company("2024-09-30")).is_none());
    let behind = company("2024-12-28");
    assert_eq!(
        facts.missing_report(&behind).map(|f| f.accession.as_str()),
        Some("newer")
    );
}

#[test]
fn a_restated_year_less_unrestated_quarters_gives_no_quarter() {
    // The year is restated a year later; the nine months never are.
    let mut later = row(YEAR, 60.0, "10-K");
    later.3 = "k2";
    later.5 = "2025-11-01";
    let facts = facts(&[concept(
        "Revenues",
        "USD",
        &[
            row((Q1.0, Q3.1), 75.0, "10-Q"),
            row(YEAR, 100.0, "10-K"),
            later,
        ],
    )]);
    let year = facts.series(MetricId::Revenue, PeriodKind::Year);
    assert_eq!(year[0].value(), 60.0);
    let quarters = facts.series(MetricId::Revenue, PeriodKind::Quarter);
    assert!(
        quarters.is_empty(),
        "neither -15 nor a figure on the old basis"
    );
}

#[test]
fn a_proxy_statement_does_not_restate_a_figure() {
    let mut proxy = row(YEAR, 0.1, "DEF 14A");
    proxy.3 = "proxy";
    proxy.5 = "2025-04-01";
    let facts = facts(&[concept(
        "NetIncomeLoss",
        "USD",
        &[row(YEAR, 100.0, "10-K"), proxy],
    )]);
    assert_eq!(
        facts.series(MetricId::NetIncome, PeriodKind::Year)[0].value(),
        100.0
    );
}

#[test]
fn quarters_are_not_taken_from_figures_of_another_concept_and_a_zero_yields() {
    let facts = facts(&[
        concept("Revenues", "USD", &[row(YEAR, 0.0, "10-K")]),
        concept(
            "RevenueFromContractWithCustomerExcludingAssessedTax",
            "USD",
            &[row(YEAR, 100.0, "10-K")],
        ),
        concept("NetIncomeLoss", "USD", &[row(YEAR, 100.0, "10-K")]),
        concept("ProfitLoss", "USD", &[row((Q1.0, Q3.1), 90.0, "10-Q")]),
    ]);
    assert_eq!(
        facts.series(MetricId::Revenue, PeriodKind::Year)[0].value(),
        100.0
    );
    assert!(
        facts
            .series(MetricId::NetIncome, PeriodKind::Quarter)
            .is_empty()
    );
}

#[test]
fn a_quarter_is_worked_out_across_two_tags_a_filer_uses_interchangeably() {
    // As JPMorgan: the year under one revenue tag, the nine months under another, and an
    // earlier quarter under both with one value.
    let facts = facts(&[
        concept(
            "Revenues",
            "USD",
            &[row(Q1, 30.0, "10-Q"), row(YEAR, 100.0, "10-K")],
        ),
        concept(
            "RevenuesNetOfInterestExpense",
            "USD",
            &[row(Q1, 30.0, "10-Q"), row((Q1.0, Q3.1), 75.0, "10-Q")],
        ),
    ]);
    let quarters = facts.series(MetricId::Revenue, PeriodKind::Quarter);
    assert_eq!(quarters.last().map(|q| q.value()), Some(25.0));
}

#[test]
fn a_small_restatement_on_one_side_takes_both_as_first_stated() {
    let mut later = row((Q1.0, Q3.1), 74.0, "10-Q");
    later.3 = "q3-again";
    later.5 = "2025-08-01";
    let facts = facts(&[concept(
        "Revenues",
        "USD",
        &[
            row((Q1.0, Q3.1), 75.0, "10-Q"),
            later,
            row(YEAR, 100.0, "10-K"),
        ],
    )]);
    let quarters = facts.series(MetricId::Revenue, PeriodKind::Quarter);
    assert_eq!(quarters.last().map(|q| q.value()), Some(25.0), "not 26");
}

#[test]
fn a_series_asked_for_again_is_the_same_and_a_copy_of_the_facts_keeps_it() {
    let facts = facts(&[net_income(), cash_flow()]);
    let first = facts.series(MetricId::NetIncome, PeriodKind::Quarter);
    assert_eq!(
        first,
        facts.series(MetricId::NetIncome, PeriodKind::Quarter)
    );
    // Another metric and another kind have their own.
    assert_ne!(
        first,
        facts.series(MetricId::OperatingCashFlow, PeriodKind::Quarter)
    );
    assert_ne!(first, facts.series(MetricId::NetIncome, PeriodKind::Year));
    let copy = facts.clone();
    assert_eq!(copy, facts);
    assert_eq!(copy.series(MetricId::NetIncome, PeriodKind::Quarter), first);
}

#[test]
fn no_damaged_facts_make_the_reader_or_any_figure_panic() {
    let body = format!(
        r#"{{"cik":1,"entityName":"Fixture","facts":{{"us-gaap":{{{},{},{}}}}}}}"#,
        net_income(),
        cash_flow(),
        concept(
            "Assets",
            "USD",
            &[("", YEAR.1, 5.0, "k", "10-K", "2024-11-01")]
        ),
    );
    let whole: serde_json::Value = serde_json::from_str(&body).expect("json");
    let mut parsed = 0;
    for seed in 0..3_000_u64 {
        let mut damage = crate::mutate::Damage::new(seed);
        let damaged = serde_json::to_vec(&damage.apply(&whole, 6 + seed % 80)).expect("json");
        let Ok(facts) = parse_facts(&damaged, &[]) else {
            continue;
        };
        parsed += 1;
        every_figure(&facts);
    }
    assert!(parsed > 100, "enough rounds got past the reader: {parsed}");
}

/// Works out everything a host can ask of `facts`.
fn every_figure(facts: &CompanyFacts) {
    let kinds = [
        PeriodKind::Quarter,
        PeriodKind::HalfYear,
        PeriodKind::Year,
        PeriodKind::TrailingTwelveMonths,
    ];
    for &metric in MetricId::ALL {
        let _ = facts.latest(metric);
        let _ = facts.by_period_end(metric);
        for kind in kinds {
            let _ = facts.series(metric, kind);
        }
    }
    for statement in [
        Statement::Income,
        Statement::BalanceSheet,
        Statement::CashFlow,
    ] {
        for kind in kinds {
            let _ = facts.table(statement.rows(Industry::General), kind, 20);
        }
    }
    let company = CompanyFilings {
        cik: crate::Cik::new(1),
        name: "Fixture".into(),
        industry: None,
        filings: Vec::new(),
    };
    let _ = facts.missing_report(&company);
    for price in [0.0, -1.0, 1.0e308, f64::INFINITY, f64::NAN] {
        let _ = crate::valuation(&crate::ValuationInput {
            facts,
            filings: &company,
            actions: None,
            price: Some((price, "USD")),
            today: crate::Day::from_epoch_days(20_000),
        });
    }
}
