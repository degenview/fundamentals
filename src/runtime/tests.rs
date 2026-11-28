use super::*;
use crate::testing::{FakeAlpaca, FakeTransport, ManualClock, TempDir};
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
}

impl Rig {
    fn new() -> Self {
        let rig = Self {
            directory: TempDir::new(),
            transport: Arc::new(FakeTransport::new()),
            clock: Arc::new(ManualClock::at(START_MS)),
            alpaca: Arc::new(FakeAlpaca::new(true)),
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
        .as_ref()
        .map_or(0, |actions| actions.value.dividends.len())
}

fn settled(snapshot: &Snapshot) -> bool {
    !snapshot.loading
}

#[test]
fn nothing_is_asked_until_something_is_demanded() {
    let rig = Rig::new();
    let (service, _changes) = rig.service();
    let snapshot = service.snapshot(&symbol());
    assert!(!snapshot.loading && snapshot.actions.is_none());
    assert_eq!(rig.requests(), 0);
}

#[test]
fn a_demanded_security_is_downloaded_once_and_shared() {
    let rig = Rig::new();
    let (service, changes) = rig.service();
    let _first = service.demand(&symbol(), Priority::Interactive);
    assert!(service.snapshot(&symbol()).loading);
    let _second = service.demand(&symbol(), Priority::Visible);
    let snapshot = until(&service, &changes, settled);
    assert_eq!(dividends(&snapshot), 1);
    assert_eq!(snapshot.error, None);
    assert_eq!(rig.requests(), 1);
}

#[test]
fn it_is_downloaded_again_only_after_an_hour_and_only_while_demanded() {
    let rig = Rig::new();
    let (service, changes) = rig.service();
    let lease = service.demand(&symbol(), Priority::Interactive);
    until(&service, &changes, settled);
    rig.transport
        .respond("corporate-actions", 200, TWO_DIVIDENDS);

    rig.clock.advance(ACTIONS_TTL_MS - 1);
    service.wake();
    std::thread::sleep(Duration::from_millis(30));
    assert_eq!(rig.requests(), 1);

    rig.clock.advance(1);
    service.wake();
    until(&service, &changes, |snapshot| dividends(snapshot) == 2);

    drop(lease);
    rig.clock.advance(ACTIONS_TTL_MS);
    service.wake();
    std::thread::sleep(Duration::from_millis(30));
    assert_eq!(rig.requests(), 2);
}

#[test]
fn the_cache_answers_after_a_restart_without_a_request_while_fresh() {
    let rig = Rig::new();
    {
        let (service, changes) = rig.service();
        let _lease = service.demand(&symbol(), Priority::Interactive);
        until(&service, &changes, settled);
    }
    let (service, changes) = rig.service();
    let _lease = service.demand(&symbol(), Priority::Interactive);
    let snapshot = until(&service, &changes, settled);
    assert_eq!(dividends(&snapshot), 1);
    assert_eq!(rig.requests(), 1);
}

#[test]
fn good_data_stays_when_a_download_fails_and_a_retry_comes_later() {
    let rig = Rig::new();
    let (service, changes) = rig.service();
    let _lease = service.demand(&symbol(), Priority::Interactive);
    until(&service, &changes, settled);

    rig.transport.fail("corporate-actions");
    rig.clock.advance(ACTIONS_TTL_MS);
    service.wake();
    let failed = until(&service, &changes, |snapshot| snapshot.error.is_some());
    assert_eq!(dividends(&failed), 1);
    assert!(matches!(failed.error, Some(Error::Network { .. })));

    rig.transport
        .respond("corporate-actions", 200, TWO_DIVIDENDS);
    rig.clock.advance(30_000);
    service.wake();
    let recovered = until(&service, &changes, |snapshot| dividends(snapshot) == 2);
    assert_eq!(recovered.error, None);
}

#[test]
fn without_keys_nothing_is_sent_until_they_are_saved() {
    let rig = Rig::new();
    rig.alpaca.set_configured(false);
    let (service, changes) = rig.service();
    let _lease = service.demand(&symbol(), Priority::Interactive);
    let snapshot = until(&service, &changes, |snapshot| snapshot.error.is_some());
    assert_eq!(
        snapshot.error,
        Some(Error::MissingCredentials(Provider::Alpaca))
    );
    rig.clock.advance(24 * ACTIONS_TTL_MS);
    service.wake();
    std::thread::sleep(Duration::from_millis(30));
    assert_eq!(rig.requests(), 0);

    rig.alpaca.set_configured(true);
    service.retry();
    let snapshot = until(&service, &changes, |snapshot| dividends(snapshot) == 1);
    assert_eq!(snapshot.error, None);
}

#[test]
fn clearing_deletes_the_cache_and_downloads_again_what_is_demanded() {
    let rig = Rig::new();
    let (service, changes) = rig.service();
    let _lease = service.demand(&symbol(), Priority::Interactive);
    until(&service, &changes, settled);
    service.clear().expect("clear");
    until(&service, &changes, |snapshot| {
        settled(snapshot) && dividends(snapshot) == 1
    });
    assert_eq!(rig.requests(), 2);
}

#[test]
fn the_revision_rises_with_every_change() {
    let rig = Rig::new();
    let (service, changes) = rig.service();
    let before = service.revision();
    let _lease = service.demand(&symbol(), Priority::Interactive);
    until(&service, &changes, settled);
    assert!(service.revision() > before);
}
