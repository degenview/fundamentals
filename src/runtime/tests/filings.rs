//! Identity and filings: who a security is, what is fetched, and what is refused.

use super::*;
use crate::{CompanyFilings, NoCompany};
use std::sync::Arc;

const TICKERS: &str = r#"{"fields":["cik","name","ticker","exchange"],"data":[
    [320193,"Apple Inc.","AAPL","Nasdaq"],
    [1067983,"BERKSHIRE HATHAWAY INC","BRK-B","NYSE"]]}"#;
const ASSET: &str = r#"{"symbol":"AAPL","name":"Apple Inc. Common Stock"}"#;

/// Parallel arrays, newest first: (accession, filed, form, period, items).
fn columns(rows: &[(&str, &str, &str, &str, &str)]) -> String {
    let list = |pick: fn(&(&str, &str, &str, &str, &str)) -> String| {
        rows.iter().map(pick).collect::<Vec<_>>().join(",")
    };
    format!(
        r#"{{"accessionNumber":[{}],"filingDate":[{}],"reportDate":[{}],
            "acceptanceDateTime":[{}],"form":[{}],"primaryDocument":[{}],
            "primaryDocDescription":[{}],"items":[{}]}}"#,
        list(|r| format!("\"{}\"", r.0)),
        list(|r| format!("\"{}\"", r.1)),
        list(|r| format!("\"{}\"", r.3)),
        list(|r| format!("\"{}T20:30:00.000Z\"", r.1)),
        list(|r| format!("\"{}\"", r.2)),
        list(|_| "\"doc.htm\"".into()),
        list(|r| format!("\"{}\"", r.2)),
        list(|r| format!("\"{}\"", r.4)),
    )
}

fn submissions(rows: &[(&str, &str, &str, &str, &str)]) -> String {
    format!(
        r#"{{"cik":"0000320193","name":"Apple Inc.","tickers":["AAPL"],"sic":"3571",
            "sicDescription":"Electronic Computers",
            "filings":{{"recent":{},"files":[
                {{"name":"CIK0000320193-submissions-001.json","filingTo":"2015-10-05"}},
                {{"name":"CIK0000320193-submissions-002.json","filingTo":"1998-01-01"}}]}}}}"#,
        columns(rows)
    )
}

const NEWEST: [(&str, &str, &str, &str, &str); 3] = [
    ("a-3", "2024-08-02", "10-Q", "2024-06-29", ""),
    ("a-2", "2024-08-01", "8-K", "2024-08-01", "2.02,9.01"),
    ("a-x", "2024-07-01", "4", "", ""),
];

fn rig() -> Rig {
    let rig = Rig::new();
    // First, since the submissions route's text is also part of a facts address.
    rig.transport.respond("companyfacts", 404, "");
    rig.transport
        .respond("company_tickers_exchange", 200, TICKERS);
    rig.transport.respond("/v2/assets/AAPL", 200, ASSET);
    rig.transport.respond(
        "submissions-001",
        200,
        &columns(&[("a-1", "2015-07-22", "10-Q", "2015-06-27", "")]),
    );
    rig.transport
        .respond("CIK0000320193.json", 200, &submissions(&NEWEST));
    rig
}

fn ask_filings(service: &Fundamentals, changes: &mpsc::Receiver<()>) -> Snapshot {
    service.request(&symbol(), Part::Filings, Priority::Interactive);
    until(service, changes, settled)
}

fn company(snapshot: &Snapshot) -> Arc<CompanyFilings> {
    snapshot
        .filings
        .data
        .as_ref()
        .unwrap_or_else(|| panic!("{:?}", snapshot.filings.error))
        .value
        .clone()
}

fn urls(rig: &Rig) -> Vec<String> {
    rig.transport.sent().into_iter().map(|r| r.url).collect()
}

#[test]
fn a_confirmed_company_has_its_filings_with_older_pages_and_declares_who_asks() {
    let rig = rig();
    let (service, changes) = rig.service();
    let company = company(&ask_filings(&service, &changes));
    assert_eq!(company.cik.to_string(), "0000320193");
    assert_eq!(
        company
            .filings
            .iter()
            .map(|f| f.accession.as_str())
            .collect::<Vec<_>>(),
        ["a-3", "a-2", "a-1"],
        "newest first, without forms that say nothing about results"
    );
    assert_eq!(company.results().len(), 2);
    let sent = rig.transport.sent();
    for request in sent.iter().filter(|r| r.url.contains("sec.gov")) {
        assert_eq!(
            request.headers,
            [("User-Agent", "DegenView/9.9 tester@example.com".to_owned())]
        );
    }
    // The page that ends before prices begin is not read.
    assert!(!urls(&rig).iter().any(|url| url.contains("submissions-002")));
}

#[test]
fn later_filings_are_added_without_reading_the_old_pages_again() {
    let rig = rig();
    let (service, changes) = rig.service();
    ask_filings(&service, &changes);
    let before = rig.requests();
    let mut newer = vec![("a-4", "2024-10-31", "8-K", "2024-10-31", "2.02")];
    newer.extend(NEWEST);
    rig.transport
        .respond("CIK0000320193.json", 200, &submissions(&newer));
    rig.clock.advance(FILINGS_TTL_MS);
    service.request(&symbol(), Part::Filings, Priority::Interactive);
    until(&service, &changes, |snapshot| {
        settled(snapshot)
            && snapshot
                .filings
                .data
                .as_ref()
                .is_some_and(|data| data.value.filings.len() == 4)
    });
    assert_eq!(rig.requests(), before + 1);
}

#[test]
fn without_a_contact_nothing_reaches_the_sec() {
    let rig = rig();
    rig.contact.set_given(false);
    let (service, changes) = rig.service();
    let snapshot = ask_filings(&service, &changes);
    assert_eq!(snapshot.filings.error, Some(Error::MissingContact));
    assert_eq!(rig.requests(), 0);

    rig.contact.set_given(true);
    service.retry();
    assert_eq!(company(&ask_filings(&service, &changes)).name, "Apple Inc.");
}

#[test]
fn a_ticker_under_another_name_shows_nothing() {
    let rig = rig();
    rig.transport.respond(
        "/v2/assets/AAPL",
        200,
        r#"{"symbol":"AAPL","name":"Applied Pallet Co"}"#,
    );
    let (service, changes) = rig.service();
    let snapshot = ask_filings(&service, &changes);
    assert_eq!(
        snapshot.filings.error,
        Some(Error::NoCompany(NoCompany::NameMismatch))
    );
    assert!(snapshot.filings.data.is_none());
    assert!(!urls(&rig).iter().any(|url| url.contains("data.sec.gov")));
}

#[test]
fn a_security_edgar_does_not_list_is_not_looked_up_further() {
    let rig = rig();
    rig.transport.respond(
        "company_tickers_exchange",
        200,
        r#"{"fields":["cik","name","ticker","exchange"],"data":[[1,"Other","ZZZ",null]]}"#,
    );
    let (service, changes) = rig.service();
    assert_eq!(
        ask_filings(&service, &changes).filings.error,
        Some(Error::NoCompany(NoCompany::NotListed))
    );
    assert_eq!(rig.requests(), 1);
}

#[test]
fn a_company_that_stops_claiming_the_ticker_loses_its_cached_filings() {
    let rig = rig();
    let (service, changes) = rig.service();
    ask_filings(&service, &changes);
    rig.transport.respond(
        "CIK0000320193.json",
        200,
        &submissions(&NEWEST).replace(r#"["AAPL"]"#, r#"["APLE"]"#),
    );
    rig.clock.advance(FILINGS_TTL_MS);
    service.request(&symbol(), Part::Filings, Priority::Interactive);
    let snapshot = until(&service, &changes, |s| {
        settled(s) && s.filings.error.is_some()
    });
    assert_eq!(
        snapshot.filings.error,
        Some(Error::NoCompany(NoCompany::TickerNotClaimed))
    );
    assert!(snapshot.filings.data.is_none());
}

#[test]
fn a_refusal_for_asking_too_much_quiets_every_sec_request() {
    let rig = rig();
    rig.transport.respond("company_tickers_exchange", 403, "");
    let (service, changes) = rig.service();
    let snapshot = ask_filings(&service, &changes);
    assert!(
        matches!(
            snapshot.filings.error,
            Some(Error::RateLimited {
                provider: Provider::Sec,
                ..
            })
        ),
        "{:?}",
        snapshot.filings.error
    );
    assert_eq!(rig.requests(), 1);
    rig.transport
        .respond("company_tickers_exchange", 200, TICKERS);
    service.retry();
    ask_filings(&service, &changes);
    quiet();
    assert_eq!(rig.requests(), 1, "still cooling off");
    rig.clock.advance(10 * 60 * 1_000);
    service.retry();
    assert_eq!(company(&ask_filings(&service, &changes)).name, "Apple Inc.");
}

const FACTS_Q3: &str = r#"{"facts":{"us-gaap":{"NetIncomeLoss":{"units":{"USD":[
    {"start":"2024-03-31","end":"2024-06-29","val":21,"accn":"a-3","form":"10-Q",
     "filed":"2024-08-02"}]}}}}}"#;

fn ask_facts(service: &Fundamentals, changes: &mpsc::Receiver<()>) -> Snapshot {
    service.request(&symbol(), Part::Facts, Priority::Interactive);
    until(service, changes, |s| !s.facts.loading)
}

fn facts_requests(rig: &Rig) -> usize {
    urls(rig)
        .iter()
        .filter(|u| u.contains("companyfacts"))
        .count()
}

#[test]
fn facts_are_of_the_confirmed_company_and_public_when_its_filing_was_accepted() {
    use crate::{MetricId, PeriodKind};
    let rig = rig();
    rig.transport.respond("companyfacts", 200, FACTS_Q3);
    let (service, changes) = rig.service();
    let snapshot = ask_facts(&service, &changes);
    let facts = snapshot.facts.data.expect("facts").value;
    assert_eq!(facts.currency.as_deref(), Some("USD"));
    assert_eq!(
        facts.series(MetricId::NetIncome, PeriodKind::Quarter).len(),
        1
    );
    assert!(facts.includes("a-3"));
    assert_eq!(facts_requests(&rig), 1);
}

#[test]
fn a_newer_report_than_the_facts_hold_fetches_them_again() {
    let rig = rig();
    rig.transport.respond("companyfacts", 200, FACTS_Q3);
    let (service, changes) = rig.service();
    ask_facts(&service, &changes);
    ask_filings(&service, &changes);
    assert_eq!(facts_requests(&rig), 1);

    let mut newer = vec![("a-4", "2024-11-01", "10-K", "2024-09-28", "")];
    newer.extend(NEWEST);
    rig.transport
        .respond("CIK0000320193.json", 200, &submissions(&newer));
    rig.clock.advance(FILINGS_TTL_MS);
    service.request(&symbol(), Part::Filings, Priority::Interactive);
    until(&service, &changes, |s| {
        s.filings
            .data
            .as_ref()
            .is_some_and(|d| d.value.filings.len() == 4)
            && !s.filings.loading
    });
    // Well within the day facts are otherwise fresh for.
    ask_facts(&service, &changes);
    until(&service, &changes, |s| !s.facts.loading);
    quiet();
    assert_eq!(facts_requests(&rig), 2);
}

#[test]
fn a_registrant_without_xbrl_has_no_figures_rather_than_an_error() {
    let rig = rig();
    rig.transport.respond("companyfacts", 404, "");
    let (service, changes) = rig.service();
    let snapshot = ask_facts(&service, &changes);
    assert_eq!(snapshot.facts.error, None);
    assert!(snapshot.facts.data.expect("facts").value.is_empty());
}

/// Answers as the script says, but holds the first request for `url_part` until released.
struct Held {
    script: Arc<FakeTransport>,
    url_part: &'static str,
    reached: mpsc::Sender<()>,
    release: std::sync::Mutex<Option<mpsc::Receiver<()>>>,
}

impl crate::Transport for Held {
    fn get(&self, request: &crate::Request) -> Result<crate::Response, crate::TransportError> {
        if request.url.contains(self.url_part) {
            let release = self.release.lock().expect("lock").take();
            if let Some(release) = release {
                self.reached.send(()).expect("the test waits");
                release.recv().expect("released");
            }
        }
        self.script.get(request)
    }
}

/// Every request a facts load makes, in turn, is held while the cache is cleared.
#[test]
fn a_load_running_through_a_clear_does_not_bring_the_cache_back() {
    for url_part in [
        "company_tickers_exchange",
        "/v2/assets/AAPL",
        "CIK0000320193.json",
        "submissions-001",
        "companyfacts",
    ] {
        let rig = rig();
        let (reached, held) = mpsc::channel();
        let (release, released) = mpsc::channel();
        let (changed, changes) = mpsc::channel();
        let service = Fundamentals::new(Config {
            cache_dir: rig.directory.path().to_owned(),
            transport: Arc::new(Held {
                script: rig.transport.clone(),
                url_part,
                reached,
                release: std::sync::Mutex::new(Some(released)),
            }),
            alpaca: rig.alpaca.clone(),
            sec: rig.contact.clone(),
            product: "DegenView/9.9".into(),
            clock: rig.clock.clone(),
            on_change: Arc::new(move || {
                let _ = changed.send(());
            }),
        });
        service.request(&symbol(), Part::Facts, Priority::Interactive);
        held.recv_timeout(Duration::from_secs(5)).expect(url_part);
        service.clear().expect("clear");
        while changes.try_recv().is_ok() {}
        release.send(()).expect("the worker waits");
        // The worker reports once more when its job has ended.
        changes
            .recv_timeout(Duration::from_secs(5))
            .expect(url_part);
        let left: Vec<_> = std::fs::read_dir(rig.directory.path())
            .expect("the directory")
            .map(|entry| entry.expect("entry").file_name())
            .collect();
        assert!(left.is_empty(), "{url_part}: {left:?}");
    }
}
