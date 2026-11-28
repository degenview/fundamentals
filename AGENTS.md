# AGENTS.md — degenview-fundamentals

Guidance for AI coding agents working in this repository. The crate states figures people make
financial decisions by; an honest "unavailable" comes before a plausible number.

## Rules

- **Nothing invented.** Never fabricate a value, date or currency; absent is `None`. Never infer an
  earnings surprise, a future date or a missing ratio.
- **Agnostic.** No UI, credential store, application setting or translation here. Errors and states
  are typed variants; the application words them.
- **Never block the caller.** Network and disk work happens on the crate's workers
  (`Fundamentals::clear` excepted).
- **Providers stay inside.** Wire shapes are private; the public API is domain types.
- **Secrets** go only into request headers: never into a URL, an error, `Debug` output or the cache.
- **Verified or said so.** What a provider documents versus what was inferred is written in
  `docs/providers.md`.
- **Public API.** Additive within 0.x; every `pub` item documented.
- **Tests** never reach a provider: use `testing::FakeTransport` or a loopback server.
- **Supply chain.** crates.io dependencies only, `cargo deny check` clean, every workflow `uses:`
  pinned to a commit, job permissions minimal. Never run `cargo publish` or push a tag: the
  maintainer does.

## Before a change is done

`cargo fmt --all`, `cargo clippy --all-targets --all-features -- -D warnings`,
`cargo test --all-features`, `cargo build --no-default-features`, `cargo deny check`.
