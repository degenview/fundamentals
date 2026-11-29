//! A scripted network, a clock moved by hand and a throwaway directory.

use crate::lock::lock;
use crate::{
    AlpacaCredentials, AlpacaKeys, Clock, Request, Response, SecContact, Transport, TransportError,
};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering};

#[derive(Default)]
struct Script {
    /// Text a URL must contain, and what it is answered with. The first that matches answers.
    routes: Vec<(String, Result<Response, TransportError>)>,
    sent: Vec<Request>,
}

/// Answers requests from a script and records them. A request nothing matches fails.
#[derive(Default)]
pub struct FakeTransport {
    script: Mutex<Script>,
}

impl FakeTransport {
    /// With an empty script.
    pub fn new() -> Self {
        Self::default()
    }

    fn route(&self, url_part: &str, answer: Result<Response, TransportError>) {
        let mut script = lock(&self.script);
        match script.routes.iter_mut().find(|(part, _)| part == url_part) {
            Some(route) => route.1 = answer,
            None => script.routes.push((url_part.to_owned(), answer)),
        }
    }

    /// Answers URLs containing `url_part` with `status` and `body`. Set the more specific parts
    /// first.
    pub fn respond(&self, url_part: &str, status: u16, body: &str) {
        self.route(
            url_part,
            Ok(Response {
                status,
                body: body.as_bytes().to_vec(),
                retry_after: None,
            }),
        );
    }

    /// Fails URLs containing `url_part` as an unreachable network does.
    pub fn fail(&self, url_part: &str) {
        self.route(url_part, Err(TransportError::Network("offline".into())));
    }

    /// Every request sent, in order.
    pub fn sent(&self) -> Vec<Request> {
        lock(&self.script).sent.clone()
    }
}

impl Transport for FakeTransport {
    fn get(&self, request: &Request) -> Result<Response, TransportError> {
        let mut script = lock(&self.script);
        script.sent.push(request.clone());
        script
            .routes
            .iter()
            .find(|(part, _)| request.url.contains(part.as_str()))
            .map_or_else(
                || Err(TransportError::Network("no scripted answer".into())),
                |(_, answer)| answer.clone(),
            )
    }
}

/// A clock that moves only when told.
#[derive(Debug, Default)]
pub struct ManualClock(AtomicI64);

impl ManualClock {
    /// Set to `now_ms`.
    pub fn at(now_ms: i64) -> Self {
        Self(AtomicI64::new(now_ms))
    }

    /// Moves forward by `ms`.
    pub fn advance(&self, ms: i64) {
        self.0.fetch_add(ms, Ordering::SeqCst);
    }
}

impl Clock for ManualClock {
    fn now_ms(&self) -> i64 {
        self.0.load(Ordering::SeqCst)
    }
}

/// Alpaca keys that can be taken away.
#[derive(Debug)]
pub struct FakeAlpaca(AtomicBool);

impl FakeAlpaca {
    /// With keys saved, or without.
    pub fn new(configured: bool) -> Self {
        Self(AtomicBool::new(configured))
    }

    /// Saves or removes the keys.
    pub fn set_configured(&self, configured: bool) {
        self.0.store(configured, Ordering::SeqCst);
    }
}

impl AlpacaCredentials for FakeAlpaca {
    fn keys(&self) -> Option<AlpacaKeys> {
        self.0.load(Ordering::SeqCst).then(|| AlpacaKeys {
            key_id: "test-key".into(),
            secret: "test-secret".into(),
        })
    }
}

/// A contact address that can be taken away.
#[derive(Debug)]
pub struct FakeContact(AtomicBool);

impl FakeContact {
    /// With an address given, or without.
    pub fn new(given: bool) -> Self {
        Self(AtomicBool::new(given))
    }

    /// Gives or withdraws the address.
    pub fn set_given(&self, given: bool) {
        self.0.store(given, Ordering::SeqCst);
    }
}

impl SecContact for FakeContact {
    fn contact(&self) -> Option<String> {
        self.0
            .load(Ordering::SeqCst)
            .then(|| "tester@example.com".to_owned())
    }
}

/// A directory that is removed when dropped.
#[derive(Debug)]
pub struct TempDir(PathBuf);

impl TempDir {
    /// Creates a new, empty one.
    ///
    /// # Panics
    /// When the temporary directory cannot be written.
    pub fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "degenview-fundamentals-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::SeqCst)
        ));
        std::fs::create_dir_all(&path).expect("create a temporary directory");
        Self(path)
    }

    /// Where it is.
    pub fn path(&self) -> &Path {
        &self.0
    }
}

impl Default for TempDir {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        // Leaving a temporary directory behind is harmless.
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Facts of annual figures in US dollars for calendar years: for each `us-gaap` tag, the value
/// of each year. For an application's tests of what it shows.
///
/// # Panics
/// Never, for years 1 to 9999.
pub fn annual_facts(concepts: &[(&str, &[(i32, f64)])]) -> crate::CompanyFacts {
    let concepts: Vec<String> = concepts
        .iter()
        .map(|(tag, values)| {
            let facts: Vec<String> = values
                .iter()
                .map(|(year, value)| {
                    format!(
                        "{{\"start\":\"{year}-01-01\",\"end\":\"{year}-12-31\",\"val\":{value},\
                         \"accn\":\"k{year}\",\"form\":\"10-K\",\"filed\":\"{}-02-01\"}}",
                        year + 1
                    )
                })
                .collect();
            format!("\"{tag}\":{{\"units\":{{\"USD\":[{}]}}}}", facts.join(","))
        })
        .collect();
    let body = format!("{{\"facts\":{{\"us-gaap\":{{{}}}}}}}", concepts.join(","));
    crate::financials::parse_facts(body.as_bytes(), &[]).expect("facts")
}

impl crate::CompanyFacts {
    /// Moves a concept's facts to another unit, which [`annual_facts`] always writes as `USD`.
    pub fn relabel(&mut self, tag: &str, unit: &str) {
        self.set_unit(tag, unit);
    }
}
