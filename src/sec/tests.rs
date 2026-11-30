use super::*;
use crate::testing::{FakeContact, FakeTransport, ManualClock};

#[test]
fn only_an_address_that_can_be_written_to_is_sent() {
    for good in ["me@example.com", " first.last+x@sub.example.org "] {
        assert!(is_contact(good), "{good}");
    }
    for bad in [
        "",
        "me",
        "me@",
        "@example.com",
        "me@localhost",
        "a@b@c.com",
        "me@example.com\r\nX-Injected: 1",
        "Jane Doe <me@example.com>",
    ] {
        assert!(!is_contact(bad), "{bad}");
    }
}

#[test]
fn a_server_error_does_not_quiet_later_requests_but_too_many_requests_does() {
    let transport = FakeTransport::new();
    let clock = ManualClock::at(1_000_000);
    let contact = FakeContact::new(true);
    let access = Access {
        transport: &transport,
        clock: &clock,
        product: "Test/1",
        contact: &contact,
    };
    let sec = Sec::new();
    transport.respond("company_tickers", 503, "");
    assert!(matches!(
        sec.tickers(&access),
        Err(Error::Status { status: 503, .. })
    ));
    assert!(matches!(
        sec.tickers(&access),
        Err(Error::Status { status: 503, .. })
    ));
    transport.respond("company_tickers", 429, "");
    assert!(matches!(
        sec.tickers(&access),
        Err(Error::RateLimited { .. })
    ));
    assert!(matches!(
        sec.tickers(&access),
        Err(Error::RateLimited { .. })
    ));
    assert_eq!(transport.sent().len(), 3, "the fourth was never sent");
    clock.advance(COOL_OFF.as_millis() as i64);
    assert!(matches!(
        sec.tickers(&access),
        Err(Error::RateLimited { .. })
    ));
    assert_eq!(transport.sent().len(), 4);
}

#[test]
fn no_damaged_answer_from_the_sec_makes_a_reader_panic() {
    let tickers = serde_json::json!({"fields": ["cik", "name", "ticker", "exchange"],
        "data": [[320193, "Apple Inc.", "AAPL", "Nasdaq"], [789019, "Microsoft", "MSFT", null]]});
    let columns = serde_json::json!({
        "accessionNumber": ["a-1", "a-2", "a-3"],
        "filingDate": ["2025-01-31", "2024-11-01", "2024-10-30"],
        "reportDate": ["2024-12-28", "2024-09-28", ""],
        "acceptanceDateTime": ["2025-01-31T21:01:00.000Z", "2024-11-01T10:01:36.000Z",
            "2024-10-30T20:30:00.000Z"],
        "form": ["10-Q", "10-K", "8-K"],
        "primaryDocument": ["q.htm", "k.htm", "e.htm"],
        "primaryDocDescription": ["10-Q", "10-K", "8-K"],
        "items": ["", "", "2.02,9.01"]});
    let submissions = serde_json::json!({"name": "Apple Inc.", "tickers": ["AAPL"],
        "sic": "3571", "sicDescription": "Electronic Computers",
        "filings": {"recent": columns, "files": [{"name": "page-001.json",
            "filingTo": "2015-01-01"}]}});
    let mut read = 0;
    for seed in 0..4_000_u64 {
        let mut damage = crate::mutate::Damage::new(seed);
        let rarity = 6 + seed % 60;
        let body = |value| serde_json::to_vec(&value).expect("json");
        let _ = wire::tickers(&body(damage.apply(&tickers, rarity)));
        let _ = wire::filings_page(&body(damage.apply(&columns, rarity)));
        let damaged = body(damage.apply(&submissions, rarity));
        if let Ok(page) = wire::submissions(Cik::new(1), &damaged) {
            read += 1;
            let company = crate::CompanyFilings {
                cik: page.cik,
                name: page.name,
                industry: page.industry,
                filings: page.filings,
            };
            for release in company.results() {
                let _ = (
                    release.public_ms(),
                    release.period_end(),
                    release.is_annual(),
                );
            }
            for filing in &company.filings {
                let _ = (
                    filing.index_url(company.cik),
                    filing.document_url(company.cik),
                );
            }
        }
        // Cut off in the middle, as a dropped connection leaves it.
        let whole = body(submissions.clone());
        let cut = &whole[..(seed as usize * 7) % whole.len()];
        assert!(wire::submissions(Cik::new(1), cut).is_err());
    }
    assert!(read > 100, "enough rounds got past the reader: {read}");
}
