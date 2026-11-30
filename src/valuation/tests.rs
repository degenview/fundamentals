use super::*;
use crate::testing::annual_facts;
use crate::{Cik, Dividend, Filing, Payment};

fn day(text: &str) -> Day {
    text.parse().expect(text)
}

fn filings(form: &str, sic: &str) -> CompanyFilings {
    CompanyFilings {
        cik: Cik::new(1),
        name: "Fixture".into(),
        industry: Some((sic.into(), "x".into())),
        filings: vec![Filing {
            accession: "k2024".into(),
            form: form.into(),
            filed: day("2025-02-01"),
            period: Some(day("2024-12-31")),
            accepted_ms: 0,
            document: String::new(),
            description: String::new(),
            items: Vec::new(),
        }],
    }
}

fn facts(net_income: f64, eps: f64) -> CompanyFacts {
    annual_facts(&[
        ("Revenues", &[(2024, 1000.0)]),
        ("NetIncomeLoss", &[(2024, net_income)]),
        ("EarningsPerShareDiluted", &[(2024, eps)]),
    ])
}

fn get(
    facts: &CompanyFacts,
    filings: &CompanyFilings,
    actions: Option<&CorporateActions>,
    price: Option<(f64, &str)>,
    id: ValuationId,
) -> Result<f64, Unavailable> {
    valuation(&ValuationInput {
        facts,
        filings,
        actions,
        price,
        today: day("2025-03-01"),
    })
    .into_iter()
    .find(|(found, _)| *found == id)
    .map(|(_, value)| value)
    .expect("every figure")
}

/// `annual_facts` states per-share figures in dollars; this moves them to dollars per share.
fn per_share(mut facts: CompanyFacts) -> CompanyFacts {
    facts.relabel("EarningsPerShareDiluted", "USD/shares");
    facts
}

/// A security with no split or dividend.
fn none() -> CorporateActions {
    CorporateActions {
        dividends: Vec::new(),
        splits: Vec::new(),
    }
}

#[test]
fn nothing_that_depends_on_a_split_is_given_while_the_actions_are_unknown() {
    let facts = per_share(annual_facts(&[
        ("Revenues", &[(2024, 1000.0)]),
        ("NetIncomeLoss", &[(2024, 100.0)]),
        ("EarningsPerShareDiluted", &[(2024, 8.0)]),
    ]));
    let filings = filings("10-K", "3571");
    for id in ValuationId::ALL {
        let value = get(&facts, &filings, None, Some((40.0, "USD")), id);
        assert!(value.is_err(), "{id:?}: {value:?}");
    }
}

#[test]
fn price_over_earnings_follows_a_split_made_since_the_figure_was_filed() {
    let facts = per_share(facts(100.0, 8.0));
    let filings = filings("10-K", "3571");
    let price = Some((40.0, "USD"));
    let pe = ValuationId::PriceToEarnings;
    // Not knowing the splits is not knowing there were none.
    assert_eq!(
        get(&facts, &filings, None, price, pe),
        Err(Unavailable::ActionsUnknown)
    );
    assert_eq!(get(&facts, &filings, Some(&none()), price, pe), Ok(5.0));
    let split = CorporateActions {
        dividends: Vec::new(),
        splits: vec![Split {
            id: "s".into(),
            ex_date: day("2025-02-15"),
            record_date: None,
            payable_date: None,
            old_shares: 1.0,
            new_shares: 4.0,
        }],
    };
    // 8 a share before a 4-for-1 is 2 a share now.
    assert_eq!(get(&facts, &filings, Some(&split), price, pe), Ok(20.0));
}

#[test]
fn what_cannot_be_compared_says_why() {
    let loss = per_share(facts(-10.0, -1.0));
    let us = filings("10-K", "3571");
    let price = Some((40.0, "USD"));
    let pe = ValuationId::PriceToEarnings;
    assert_eq!(
        get(&loss, &us, Some(&none()), price, pe),
        Err(Unavailable::NotMeaningful)
    );
    // Reasons that no later answer changes are given while the actions are still unknown.
    assert_eq!(get(&loss, &us, None, None, pe), Err(Unavailable::NoPrice));
    assert_eq!(
        get(&loss, &us, None, Some((40.0, "CHF")), pe),
        Err(Unavailable::CurrencyDiffers)
    );
    assert_eq!(
        get(&loss, &filings("20-F", "3571"), None, price, pe),
        Err(Unavailable::DepositaryReceipt)
    );
    assert_eq!(
        get(&loss, &us, None, price, ValuationId::MarketCap),
        Err(Unavailable::SharesUnknown)
    );
    assert_eq!(
        get(
            &loss,
            &filings("10-K", "6022"),
            None,
            price,
            ValuationId::EnterpriseValue
        ),
        Err(Unavailable::NotForIndustry)
    );
}

#[test]
fn the_yield_counts_a_year_of_regular_cash_dividends_only() {
    let dividend = |id: &str, ex_date: &str, amount: f64, special: bool| Dividend {
        id: id.into(),
        ex_date: day(ex_date),
        record_date: None,
        payable_date: None,
        payment: Payment::Cash {
            amount,
            currency: Some("USD".into()),
            special,
            character: Default::default(),
        },
    };
    let actions = CorporateActions {
        dividends: vec![
            dividend("old", "2024-02-01", 9.0, false),
            dividend("a", "2024-05-10", 0.5, false),
            dividend("b", "2024-11-08", 0.5, false),
            dividend("special", "2024-12-01", 7.0, true),
            dividend("future", "2025-05-09", 0.5, false),
        ],
        splits: Vec::new(),
    };
    let facts = facts(1.0, 1.0);
    assert_eq!(
        get(
            &facts,
            &filings("10-K", "3571"),
            Some(&actions),
            Some((50.0, "USD")),
            ValuationId::DividendYield
        ),
        Ok(2.0)
    );
}
