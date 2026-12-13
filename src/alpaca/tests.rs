use super::*;
use crate::testing::FakeTransport;
use crate::{CashCharacter, Payment};

fn keys() -> AlpacaKeys {
    AlpacaKeys {
        key_id: "id".into(),
        secret: "secret".into(),
    }
}

fn fetch(transport: &FakeTransport) -> Result<CorporateActions, Error> {
    fetch_with(transport, &AlpacaAuth::Keys(keys()))
}

fn fetch_with(transport: &FakeTransport, auth: &AlpacaAuth) -> Result<CorporateActions, Error> {
    corporate_actions(
        transport,
        &Pacer::unpaced(),
        auth,
        &Symbol::new("AAPL").unwrap(),
        "2024-08-01".parse().unwrap(),
    )
}

const FIRST: &str = r#"{"corporate_actions":{
  "cash_dividends":[
    {"id":"d2","symbol":"AAPL","ex_date":"2024-05-10","record_date":"2024-05-13",
     "payable_date":"2024-05-16","rate":0.25,"currency":"USD","special":false,"foreign":false},
    {"id":"d1","ex_date":"2023-02-10","rate":1.5,"currency":"","special":true,
     "sub_type":"return_of_capital"}],
  "forward_splits":[{"id":"s1","ex_date":"2020-08-31","old_rate":1,"new_rate":4}]
},"next_page_token":"a+b="}"#;

const LAST: &str = r#"{"corporate_actions":{
  "reverse_splits":[{"id":"s2","ex_date":"2021-01-04","old_rate":10,"new_rate":1}],
  "stock_dividends":[{"id":"d3","ex_date":"2022-03-01","rate":0.05}],
  "cash_dividends":[{"id":"d2","ex_date":"2024-05-10","rate":0.25}]
},"next_page_token":null}"#;

#[test]
fn every_page_is_read_and_actions_come_out_in_ex_date_order_once() {
    let transport = FakeTransport::new();
    transport.respond("page_token=a%2Bb%3D", 200, LAST);
    transport.respond("corporate-actions", 200, FIRST);
    let actions = fetch(&transport).expect("actions");

    let ids: Vec<&str> = actions.dividends.iter().map(|d| d.id.as_str()).collect();
    assert_eq!(ids, ["d3", "d1", "d2"]);
    assert_eq!(
        actions.dividends[1].payment,
        Payment::Cash {
            amount: 1.5,
            currency: None,
            special: true,
            character: CashCharacter::ReturnOfCapital,
        }
    );
    assert_eq!(
        actions.dividends[0].payment,
        Payment::Stock {
            shares_per_share: 0.05
        }
    );
    assert_eq!(actions.splits.len(), 2);
    assert_eq!(actions.splits[0].factor(), 4.0);
    assert!(actions.splits[1].is_reverse());

    let sent = transport.sent();
    assert_eq!(
        sent[0].url,
        "https://data.alpaca.markets/v1/corporate-actions?symbols=AAPL\
         &types=cash_dividend,stock_dividend,forward_split,reverse_split\
         &start=2000-01-01&end=2025-08-02&limit=1000&sort=asc"
    );
    assert!(sent[1].url.ends_with("&sort=asc&page_token=a%2Bb%3D"));
    assert_eq!(
        sent[1].headers,
        [
            ("APCA-API-KEY-ID", "id".to_owned()),
            ("APCA-API-SECRET-KEY", "secret".to_owned())
        ]
    );
}

#[test]
fn a_sign_in_token_is_sent_as_a_bearer_and_never_as_keys() {
    let transport = FakeTransport::new();
    transport.respond("corporate-actions", 200, r#"{"corporate_actions":{}}"#);
    fetch_with(&transport, &AlpacaAuth::Token("tok-1".into())).expect("an empty answer is fine");
    assert_eq!(
        transport.sent()[0].headers,
        [("Authorization", "Bearer tok-1".to_owned())]
    );
}

#[test]
fn credentials_that_only_know_keys_are_sent_as_keys() {
    struct OnlyKeys;
    impl AlpacaCredentials for OnlyKeys {
        fn keys(&self) -> Option<AlpacaKeys> {
            Some(keys())
        }
    }
    let auth = OnlyKeys.auth().expect("the keys");
    assert_eq!(
        auth.headers(),
        [
            ("APCA-API-KEY-ID", "id".to_owned()),
            ("APCA-API-SECRET-KEY", "secret".to_owned())
        ]
    );
}

#[test]
fn what_prints_a_credential_shows_none_of_it() {
    let token = AlpacaAuth::Token("tok-secret".into());
    let keys = AlpacaAuth::Keys(keys());
    assert!(!format!("{token:?}{keys:?}").contains("secret"));
}

#[test]
fn an_incomplete_record_is_left_out_without_losing_the_rest() {
    let transport = FakeTransport::new();
    transport.respond(
        "corporate-actions",
        200,
        r#"{"corporate_actions":{"cash_dividends":[
            {"id":"no-date","rate":0.2},
            {"id":"zero","ex_date":"2024-01-02","rate":0},
            {"id":"good","ex_date":"2024-01-03","rate":0.2}]}}"#,
    );
    let actions = fetch(&transport).expect("actions");
    assert_eq!(actions.dividends.len(), 1);
    assert_eq!(actions.dividends[0].id, "good");
}

#[test]
fn a_security_with_no_actions_is_an_empty_history() {
    let transport = FakeTransport::new();
    transport.respond("corporate-actions", 200, r#"{"corporate_actions":{}}"#);
    assert_eq!(fetch(&transport), Ok(CorporateActions::default()));
}

#[test]
fn an_answer_in_another_shape_is_refused() {
    for body in [
        "<html>",
        r#"{"dividends":[]}"#,
        r#"{"corporate_actions":{"cash_dividends":[{"identifier":"x"}]}}"#,
    ] {
        let transport = FakeTransport::new();
        transport.respond("corporate-actions", 200, body);
        assert!(
            matches!(fetch(&transport), Err(Error::Malformed { .. })),
            "{body}"
        );
    }
}

#[test]
fn each_refusal_says_what_the_user_can_do_about_it() {
    let provider = Provider::Alpaca;
    for (status, expected) in [
        (401, Error::Unauthorized(provider)),
        (403, Error::Forbidden(provider)),
        (
            429,
            Error::RateLimited {
                provider,
                retry_after: None,
            },
        ),
        (
            502,
            Error::Status {
                provider,
                status: 502,
            },
        ),
    ] {
        let transport = FakeTransport::new();
        transport.respond("corporate-actions", status, "{}");
        assert_eq!(fetch(&transport), Err(expected), "{status}");
    }
}

#[test]
fn pagination_that_never_ends_is_refused_rather_than_cut_short() {
    let transport = FakeTransport::new();
    transport.respond(
        "corporate-actions",
        200,
        r#"{"corporate_actions":{},"next_page_token":"again"}"#,
    );
    assert!(matches!(fetch(&transport), Err(Error::Malformed { .. })));
    assert_eq!(transport.sent().len(), MAX_PAGES);
}

#[test]
fn no_damaged_page_of_actions_makes_the_reader_or_the_summary_panic() {
    let page: serde_json::Value = serde_json::from_str(FIRST).expect("json");
    let today: crate::Day = "2025-06-01".parse().expect("a date");
    for seed in 0..4_000_u64 {
        let mut damage = crate::mutate::Damage::new(seed);
        let body = serde_json::to_vec(&damage.apply(&page, 2 + seed % 12)).expect("json");
        let mut collected = wire::Collected::default();
        if collected.add_page(&body).is_err() {
            continue;
        }
        if let Ok(actions) = collected.finish() {
            let summary = actions.dividend_summary(today);
            assert!(summary.by_year.len() <= actions.dividends.len());
            for day in [today, crate::Day::from_epoch_days(-700_000)] {
                let _ = crate::split_factor(&actions.splits, day, today);
            }
        }
    }
}
