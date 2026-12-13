# Providers

## Alpaca corporate actions

`GET https://data.alpaca.markets/v1/corporate-actions`, with the user's market data keys (`APCA-API-KEY-ID`/`APCA-API-SECRET-KEY`) or, when the
application offers a sign-in with Alpaca, the sign-in's OAuth access token (`Authorization: Bearer`).
The bearer form is the one Alpaca documents for its data API under OAuth; it is not yet checked
against this endpoint with a real token (`AlpacaCredentials::auth`).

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

## SEC EDGAR

Every request sends `User-Agent: <product> <the user's contact address>`; without an address
nothing is sent. Requests keep 125 ms between them (8 a second; the SEC's limit is 10). After a 403
or 429 nothing is sent for 10 minutes, or longer if `Retry-After` says so.

| Request | Used for |
| --- | --- |
| `www.sec.gov/files/company_tickers_exchange.json` | Ticker to company (CIK). Shared by every security, fresh for 7 days |
| `data.sec.gov/submissions/CIK##########.json` | The company and its newest filings, fresh for 15 minutes |
| `data.sec.gov/submissions/CIK##########-submissions-NNN.json` | Older filings: read when nothing is cached, at most 12 pages, none ending before 2000 |

Seen in live answers:

- Filings are parallel arrays, newest first; `acceptanceDateTime` is UTC (an Apple 8-K of
  16:30 New York time reads `20:30:..Z` in summer).
- Share classes are written with a dash (`BRK-B`).
- 8-K filings list their items (`2.02,9.01`).
- The submissions answers carry no `ETag` or `Last-Modified`, so they cannot be asked for
  conditionally.

### Which company a security is

All three must hold, else no filings are shown:

1. The ticker, written the SEC's way, is in the ticker list.
2. The company's name there agrees with the name Alpaca gives the security
   (`GET /v2/assets/{symbol}`, paper host then live).
3. The company's own record claims the ticker.

Confirmed for 7 days. A security that fails is asked about again after a day.

### When results came out

The 10-Q or 10-K filing date is not the announcement. The announcement is the latest 8-K with item
2.02 filed after the period ended and no later than the report. Without one, only the filing is
known, and it must be shown as a filing. Not handled: foreign filers announcing by 6-K, and an 8-K
2.02 that is not about a period's results.

## Company facts

`data.sec.gov/api/xbrl/companyfacts/CIK##########.json`, up to 96 MiB. Only the concepts the
registry reads are kept (`src/financials/metric.rs`). A 404 is a registrant without XBRL.
Fresh for 24 hours; again when a newer 10-Q/10-K/20-F/40-F appears in the filings, and every
15 minutes while its figures are not in them yet.

Seen in a live answer: the same figure appears once per filing that states it; `fy` and `fp`
describe the filing, not the fact; 10-Qs give quarters and year-to-date figures, cash flows only
year to date; there is no fourth quarter.

### Normalization

- A period is classed by its length: quarter 75–120 days (12 to 16 weeks), half 160–205, year
  340–385. `fy`, `fp` and `frame` are ignored.
- A fiscal year is named for the calendar year it ends in. Fiscal years come from annual reports;
  a period not yet closed by one belongs to the year after the last.
- Per period, the first concept of a metric's list that has it wins; later ones only fill gaps.
- Quarters missing from the filings are differences of year-to-date figures of one fiscal year;
  the second half is the year less the first. Per-share figures derived so are marked
  approximate; weighted share counts are never derived; balances are never differenced or summed.
- Where only one of the two figures has since been restated, both are taken as first stated; if
  that restatement is over 5% (a business sold or spun off) no difference is taken at all. Nor is
  one taken between concepts that disagree on the newest period both state.
- Proxy statements (DEF 14A) are not statements of a figure: their pay tables repeat net income,
  rounded or in other units.
- Trailing twelve months are four consecutive quarters, else nothing.
- The first and the latest statement of each period are both kept, each with when it became public
  (the filing's acceptance; the end of the filing day when the filing is not listed).
- A formula (gross profit, EBITDA, total debt, free cash flow) needs every input of the same
  period. Short-term debt stated only in parts (the current portion of long-term debt, and
  short-term borrowings or commercial paper) is the sum of the parts reported; a part under a
  concept the registry does not read is missing from it.
- A cover page's share count belongs to the period its report covers.
- A registrant with no annual report yet (new to the market, or newly reorganised, as Exxon was
  in 2026) takes its fiscal years from where its quarterly reports' year-to-date figures start.
  A predecessor's figures, under another CIK, are not joined to it.
- Equity and liabilities a balance sheet does not state are worked out from its totals, equity
  from the figure that includes others' share less that share.

The feed itself can be behind: on 2026-11-29 it lacked NextEra's two latest 10-Qs and Toyota's and
TSMC's latest 20-F. `CompanyFacts::missing_report` names the newest report not reached and
`CompanyFacts::newest_period` says how far the figures do reach.

Not handled: segment (dimensional) facts, a company's own extension concepts, share counts by
class, and figures only in exhibits.

## The latest figure

`CompanyFacts::latest` gives a figure only while it is current: its period ends within 460 days
of the newest period reported. Filers drop concepts (Berkshire Hathaway's share count and
earnings per share are now by class only, so the last undimensioned ones are over a decade old).
Where a fiscal year ends with the trailing twelve months, the year as stated is given, not the sum
of its quarters.

## Checked against filings

On 2026-11-29 the newest statements of AAPL, MSFT, NVDA, JPM, PGR, SAP and BRK.B were compared
with the filings' own statement pages. Known differences:

- A figure is what the filer tagged, even rounded: NVIDIA's second-quarter dividends are tagged
  as 6,000 million in a note, where the year-to-date figures give 6,047 million.
- SAP tags its total operating expenses including cost of revenue.
- SAP's cover share count includes treasury shares, so its book value per share is understated.
- Microsoft states no single depreciation and amortization figure, so no EBITDA is given.
- No Berkshire share count, earnings per share or market value: they are stated by class only.

Also checked on 2026-11-29: 40 more companies, 811 figures of their newest filings looked up
on the filings' statement pages. What was not there was either worked out from totals the pages do
give, or stated only in notes. Seen there:

- GE is not resolved when Alpaca's name for it is "GE Aerospace" (the SEC's is General Electric
  Co); the name used was assumed, not read from Alpaca.
- Disney tags its total segment operating income as operating income.
- Ford, Realty Income, Tesla and others state debt under concepts not read: no total debt.

Also checked on 2026-11-30: consistency of the figures of 160 companies (balance sheets adding
up, quarters adding up to years, earnings per share times shares against net income). What is left
is the filers' own: a full year tagged as a quarter (HF Sinclair), tags off by a factor
(Bruker's share counts), and:

- About one in five companies with operating income has no depreciation figure read, so no
  EBITDA: it is stated as separate depreciation and amortization lines, which are not added up
  here, since a line missed would understate it without saying so.
- Several banks (HSBC, Santander, UBS and others) state no revenue under a concept read.
- Foreign companies traded over the counter and not filing XBRL have no figures at all.

## Ratios and valuation

- Ratio metrics (`MetricId` with a `Quotient` formula) are worked out per period from figures of
  that period; a zero or negative denominator gives nothing. Returns and turnover are for twelve
  months, over the mean of the balance at the start and end.
- Price-based figures (`valuation`) use the latest twelve months (else the latest fiscal year),
  the latest balances and the price given, and follow splits made since a figure was filed.
  Dividend yield counts regular cash dividends with an ex-date in the last 365 days.
- Not given, with the reason: foreign private issuers (20-F; the depositary receipt ratio is not
  in the data), companies with no total share count in the last 200 days (several share classes),
  statements in another currency than the price, enterprise figures of banks and insurers.

## Cache

One SQLite file, `fundamentals.sqlite`, in the directory the application names. It holds only what
can be downloaded again: no migrations; a file of another version or a damaged one is deleted.
