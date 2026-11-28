# Providers

## Alpaca corporate actions

`GET https://data.alpaca.markets/v1/corporate-actions`, with the user's market data keys.

Verified against the endpoint's reference:

- Types asked for: `cash_dividend`, `stock_dividend`, `forward_split`, `reverse_split`.
- `start`/`end` filter by Alpaca's **process date**, not the ex-date. `end` defaults to today, so
  it is set a year ahead to include announced actions.
- `limit` (1000) counts all actions together; further pages come by `next_page_token`.
- With the default `data_quality=complete`, actions already processed are returned even when
  incomplete: such a record is left out, not the whole answer.
- There is **no declaration date and no announcement date** in any record.
- A cash dividend's empty `currency` means USD, not applicable, or unknown: it is kept as unknown.

Not verified:

- How far back the history reaches (asked from 2000-01-01).
- How early an announced action appears. Alpaca states no guarantee.
- Actions are asked for by symbol, so a recycled ticker may carry an earlier company's actions.

Requests keep at least 300 ms between them (the free plan allows 200 a minute). A security's actions
are fresh for an hour.

Amounts are as paid then. They are not restated for later splits.

## Cache

One SQLite file, `fundamentals.sqlite`, in the directory the application names. It holds only what
can be downloaded again: no migrations; a file of another version or a damaged one is deleted.
