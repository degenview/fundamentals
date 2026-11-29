use super::*;
use crate::Symbol;

fn filing(form: &str, filed: &str, period: &str, items: &[&str]) -> Filing {
    let day: Day = filed.parse().expect(filed);
    Filing {
        accession: format!("0000320193-24-{}", day.epoch_days()),
        form: form.into(),
        filed: day,
        period: period.parse().ok(),
        accepted_ms: day.midnight_utc_ms(),
        document: "doc.htm".into(),
        description: form.into(),
        items: items.iter().map(|item| (*item).to_owned()).collect(),
    }
}

/// The days (announced, reported) of each release.
fn days(filings: Vec<Filing>) -> Vec<(Option<String>, Option<String>)> {
    releases::match_releases(&filings)
        .into_iter()
        .map(|release| {
            let day = |filing: Option<Filing>| filing.map(|f| f.filed.to_string());
            (day(release.announcement), day(release.report))
        })
        .collect()
}

fn day(text: &str) -> Option<String> {
    Some(text.to_owned())
}

#[test]
fn results_are_dated_by_the_announcement_before_each_report() {
    let filings = vec![
        filing("8-K", "2024-10-31", "2024-10-31", &["2.02", "9.01"]),
        filing("8-K", "2024-08-20", "", &["5.02"]),
        filing("10-Q", "2024-08-02", "2024-06-29", &[]),
        filing("8-K", "2024-08-01", "", &["2.02"]),
        filing("10-Q", "2024-05-03", "2024-03-30", &[]),
        filing("8-K", "2024-05-02", "", &["2.02"]),
        // A preliminary figure before the full release: the release is the later one.
        filing("8-K", "2024-04-05", "", &["2.02"]),
    ];
    assert_eq!(
        days(filings),
        [
            (day("2024-10-31"), None),
            (day("2024-08-01"), day("2024-08-02")),
            (day("2024-05-02"), day("2024-05-03")),
        ]
    );
}

#[test]
fn without_an_announcement_only_the_filing_is_known() {
    let filings = vec![
        filing("20-F", "2024-03-01", "2023-12-31", &[]),
        filing("6-K", "2024-02-10", "", &[]),
        filing("10-K/A", "2024-04-01", "2023-12-31", &[]),
    ];
    assert_eq!(days(filings), [(None, day("2024-03-01"))]);
}

#[test]
fn an_announcement_from_before_the_period_ended_is_not_its_release() {
    let filings = vec![
        filing("10-Q", "2024-08-02", "2024-06-29", &[]),
        filing("8-K", "2024-06-01", "", &["2.02"]),
    ];
    assert_eq!(days(filings), [(None, day("2024-08-02"))]);
}

#[test]
fn a_company_is_confirmed_by_its_name_not_only_its_ticker() {
    for (security, registrant) in [
        ("Apple Inc. Common Stock", "Apple Inc."),
        ("Berkshire Hathaway Inc.", "BERKSHIRE HATHAWAY INC"),
        ("Alphabet Inc. Class C Capital Stock", "Alphabet Inc."),
        ("JP Morgan Chase & Co.", "JPMORGAN CHASE & CO"),
        (
            "Taiwan Semiconductor Manufacturing Company Ltd. American Depositary Shares",
            "TAIWAN SEMICONDUCTOR MANUFACTURING CO LTD",
        ),
        ("Brown-Forman Corporation Class B", "BROWN FORMAN CORP"),
    ] {
        assert!(
            names_agree(security, registrant),
            "{security} / {registrant}"
        );
    }
    for (security, registrant) in [
        ("Meta Platforms, Inc.", "Meta Materials Inc."),
        ("Sirius XM Holdings", "SiriusPoint Ltd"),
        ("The Company", "Holdings Corp"),
        ("", "Apple Inc."),
    ] {
        assert!(
            !names_agree(security, registrant),
            "{security} / {registrant}"
        );
    }
}

#[test]
fn keys_and_tickers_are_written_the_way_the_sec_writes_them() {
    assert_eq!(Cik::new(320_193).to_string(), "0000320193");
    assert_eq!(sec_ticker(&Symbol::new("BRK.B").unwrap()), "BRK-B");
    let filing = filing("8-K", "2024-08-01", "", &[]);
    assert_eq!(
        filing.index_url(Cik::new(320_193)),
        format!(
            "https://www.sec.gov/Archives/edgar/data/320193/{}/{}-index.htm",
            filing.accession.replace('-', ""),
            filing.accession
        )
    );
}
