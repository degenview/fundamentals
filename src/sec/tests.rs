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
