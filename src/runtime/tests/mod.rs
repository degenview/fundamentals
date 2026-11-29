use super::*;
use crate::Provider;
use crate::runtime::loads::FILINGS_TTL_MS;
use crate::testing::{FakeAlpaca, FakeContact, FakeTransport, ManualClock, TempDir};
use std::sync::mpsc;
use std::time::Instant;

const ONE_DIVIDEND: &str = r#"{"corporate_actions":{"cash_dividends":[
    {"id":"d1","ex_date":"2024-05-10","rate":0.25,"currency":"USD"}]}}"#;
const TWO_DIVIDENDS: &str = r#"{"corporate_actions":{"cash_dividends":[
    {"id":"d1","ex_date":"2024-05-10","rate":0.25,"currency":"USD"},
    {"id":"d2","ex_date":"2024-08-09","rate":0.25,"currency":"USD"}]}}"#;
const START_MS: i64 = 1_700_000_000_000;

struct Rig {
    directory: TempDir,
    transport: Arc<FakeTransport>,
    clock: Arc<ManualClock>,
    alpaca: Arc<FakeAlpaca>,
    contact: Arc<FakeContact>,
}

impl Rig {
    fn new() -> Self {
        let rig = Self {
            directory: TempDir::new(),
            transport: Arc::new(FakeTransport::new()),
            clock: Arc::new(ManualClock::at(START_MS)),
            alpaca: Arc::new(FakeAlpaca::new(true)),
            contact: Arc::new(FakeContact::new(true)),
        };
        rig.transport
            .respond("corporate-actions", 200, ONE_DIVIDEND);
        rig
    }

    fn service(&self) -> (Fundamentals, mpsc::Receiver<()>) {
        let (changed, changes) = mpsc::channel();
        let service = Fundamentals::new(Config {
            cache_dir: self.directory.path().to_owned(),
            transport: self.transport.clone(),
            alpaca: self.alpaca.clone(),
            sec: self.contact.clone(),
            product: "DegenView/9.9".into(),
            clock: self.clock.clone(),
            on_change: Arc::new(move || {
                let _ = changed.send(());
            }),
        });
        (service, changes)
    }

    fn requests(&self) -> usize {
        self.transport.sent().len()
    }
}

fn symbol() -> Symbol {
    Symbol::new("AAPL").unwrap()
}

/// Waits for the snapshot to satisfy `done`.
fn until(
    service: &Fundamentals,
    changes: &mpsc::Receiver<()>,
    done: impl Fn(&Snapshot) -> bool,
) -> Snapshot {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let snapshot = service.snapshot(&symbol());
        if done(&snapshot) {
            return snapshot;
        }
        assert!(Instant::now() < deadline, "never settled: {snapshot:?}");
        let _ = changes.recv_timeout(Duration::from_millis(10));
    }
}

fn dividends(snapshot: &Snapshot) -> usize {
    snapshot
        .actions
        .data
        .as_ref()
        .map_or(0, |actions| actions.value.dividends.len())
}

fn settled(snapshot: &Snapshot) -> bool {
    !snapshot.actions.loading && !snapshot.filings.loading
}

/// Asks, as a caller showing the data would, and waits for the answer.
fn ask(service: &Fundamentals, changes: &mpsc::Receiver<()>) -> Snapshot {
    service.request(&symbol(), Part::Actions, Priority::Interactive);
    until(service, changes, settled)
}

/// Gives a worker the chance to send something it should not.
fn quiet() {
    std::thread::sleep(Duration::from_millis(30));
}

#[test]
fn nothing_is_fetched_until_something_is_asked_for() {
    let rig = Rig::new();
    let (service, _changes) = rig.service();
    let snapshot = service.snapshot(&symbol());
    assert!(!snapshot.actions.loading && snapshot.actions.data.is_none());
    assert_eq!(rig.requests(), 0);
}

#[test]
fn asking_over_and_over_downloads_once() {
    let rig = Rig::new();
    let (service, changes) = rig.service();
    service.request(&symbol(), Part::Actions, Priority::Visible);
    assert!(service.snapshot(&symbol()).actions.loading);
    for _ in 0..100 {
        service.request(&symbol(), Part::Actions, Priority::Interactive);
    }
    let snapshot = until(&service, &changes, settled);
    assert_eq!(dividends(&snapshot), 1);
    assert_eq!(snapshot.actions.error, None);
    ask(&service, &changes);
    quiet();
    assert_eq!(rig.requests(), 1);
}

#[test]
fn it_is_downloaded_again_after_an_hour_and_only_when_asked_for() {
    let rig = Rig::new();
    let (service, changes) = rig.service();
    ask(&service, &changes);
    rig.transport
        .respond("corporate-actions", 200, TWO_DIVIDENDS);

    rig.clock.advance(ACTIONS_TTL_MS - 1);
    ask(&service, &changes);
    quiet();
    assert_eq!(rig.requests(), 1);

    rig.clock.advance(1);
    quiet();
    assert_eq!(rig.requests(), 1, "nobody asked");
    service.request(&symbol(), Part::Actions, Priority::Interactive);
    until(&service, &changes, |snapshot| dividends(snapshot) == 2);
}

#[test]
fn the_cache_answers_after_a_restart_without_a_request_while_fresh() {
    let rig = Rig::new();
    {
        let (service, changes) = rig.service();
        ask(&service, &changes);
    }
    let (service, changes) = rig.service();
    let snapshot = ask(&service, &changes);
    assert_eq!(dividends(&snapshot), 1);
    assert_eq!(rig.requests(), 1);
}

#[test]
fn good_data_stays_when_a_download_fails_and_a_retry_comes_later() {
    let rig = Rig::new();
    let (service, changes) = rig.service();
    ask(&service, &changes);

    rig.transport.fail("corporate-actions");
    rig.clock.advance(ACTIONS_TTL_MS);
    service.request(&symbol(), Part::Actions, Priority::Interactive);
    let failed = until(&service, &changes, |snapshot| {
        snapshot.actions.error.is_some()
    });
    assert_eq!(dividends(&failed), 1);
    assert!(matches!(failed.actions.error, Some(Error::Network { .. })));

    rig.transport
        .respond("corporate-actions", 200, TWO_DIVIDENDS);
    rig.clock.advance(29_999);
    ask(&service, &changes);
    quiet();
    assert_eq!(rig.requests(), 2, "still backing off");
    rig.clock.advance(1);
    service.request(&symbol(), Part::Actions, Priority::Interactive);
    let recovered = until(&service, &changes, |snapshot| dividends(snapshot) == 2);
    assert_eq!(recovered.actions.error, None);
}

#[test]
fn without_keys_nothing_is_sent_until_they_are_saved() {
    let rig = Rig::new();
    rig.alpaca.set_configured(false);
    let (service, changes) = rig.service();
    let snapshot = ask(&service, &changes);
    assert_eq!(
        snapshot.actions.error,
        Some(Error::MissingCredentials(Provider::Alpaca))
    );
    rig.clock.advance(24 * ACTIONS_TTL_MS);
    ask(&service, &changes);
    quiet();
    assert_eq!(rig.requests(), 0);

    rig.alpaca.set_configured(true);
    service.retry();
    service.request(&symbol(), Part::Actions, Priority::Interactive);
    let snapshot = until(&service, &changes, |snapshot| dividends(snapshot) == 1);
    assert_eq!(snapshot.actions.error, None);
}

#[test]
fn clearing_deletes_the_cache_and_the_next_request_downloads_again() {
    let rig = Rig::new();
    let (service, changes) = rig.service();
    ask(&service, &changes);
    service.clear().expect("clear");
    assert!(service.snapshot(&symbol()).actions.data.is_none());
    let snapshot = ask(&service, &changes);
    assert_eq!(dividends(&snapshot), 1);
    assert_eq!(rig.requests(), 2);
}

#[test]
fn the_revision_rises_with_every_change() {
    let rig = Rig::new();
    let (service, changes) = rig.service();
    let before = service.revision();
    ask(&service, &changes);
    assert!(service.revision() > before);
}

mod filings;
