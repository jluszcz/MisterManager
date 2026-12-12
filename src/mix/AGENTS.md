# mix — a fund's composition, from SEC

`classify` is pure; `sec` is the network client; `mod.rs` joins them and is the only writer of
`db::fund_mix`. What the composition is *for* is `src/allocation.rs`.

Everything below is either a fact about SEC's own service, which no test in a clean checkout can
confirm, or a rule that spans this directory and the places a refresh is triggered from.

## Three hops, and the one that is easy to get wrong

A ticker becomes a filing's holdings in three requests, in this order: the mutual-fund ticker file
for the series, that series' Atom feed for its newest NPORT-P, and the filing's `primary_doc.xml`.

**The series id goes in `browse-edgar`'s `CIK` slot**, which reads as a mistake and is the fact the
middle hop turns on: a trust's own CIK there answers with every series the trust has filed for.
`browse_edgar_url_puts_the_series_id_in_the_cik_slot` holds it up.

**Nothing about the three is enforced by a type.** A URL shape, a field name, a feed element: each
is a string SEC's service answers to, and a fixture only confirms the parser reads the document it
was handed. `tests/sec_live.rs` is the only test that can notice the hops coming apart.

## Invariants

- **Every request declares a contact, and it is configuration rather than a constant.** SEC refuses
  an anonymous `User-Agent`, and a real address may not be a literal in a tracked file, so
  `[sec] contact` in the config file is the only source; a run without one refuses. Both callers say
  what to do through the one `config::ADD_SEC_CONTACT`.
- **Nothing refreshes a mix on its own** — no schedule, no cache. A filing is published on the fund
  family's calendar and nothing here can tell stale from current without fetching, so `fund_mix`
  stores a `report_date` and both sinks draw it.
- **A composition is keyed on the ticker and nothing else.** A refresh of "everything" reads
  `holding::tickers`, not the rows a screen shows. `mm mixes --ticker` is the one route that reads no
  holding, so it normalises its own argument (see the root file on tickers).
- **A refresh with no tickers touches neither SEC nor the database** — the first hop downloads the
  whole ticker file whatever it is handed.
- **A failure reason that names a ticker masks it where it is built**, because the Funds screen
  prints reasons verbatim beside the masked ticker. Every other reason names a URL, series id or
  element, none of them the owner's.
- **Which classification path a filing takes is decided by its holdings count**, not by anything it
  says about itself: `assetCat` is a regulatory category, and a fund-of-funds' holdings are funds
  whose own category says nothing about what they hold. `FUND_OF_FUNDS_MAX` is the fork and carries
  the measurement behind it.
- **A weight the parser cannot believe is refused at the seam** (`sec::PCT_VAL_LIMIT`, applied in
  `PendingHolding::finish`), because `classify` sums into an `i64` and an infinity would saturate and
  overflow it — a composition quietly wrong, with no filing left to name by then. A range rather than
  `is_finite` so it refuses `NaN` too.
- **A filing's fund name is `genInfo/seriesName`, not `regName`.** The registrant is the trust, which
  holds dozens of unrelated funds; the series is the fund. It names a series, never a share class, so
  the ticker is what tells two classes apart. It is `Option` because a composition without a name
  still answers what `g` asks. It is stored on `fund_mix` beside `report_date`, both rewritten
  together by `set_for_ticker`.

## Checking it against the live service

```sh
MM_REQUIRE_SEC=1 MM_SEC_TICKER=<ticker> cargo test --test sec_live
```

It asserts structurally and never a figure, so a fund's holdings turning over does not turn it red.
There is deliberately no default ticker: which funds the owner holds is the same kind of fact as an
account code.

**`THROTTLE_MARKER` is a guess, and this run is what confirms it.** SEC answers a throttled request
with a 403 — which `query::send` treats as permanent — carrying prose that says so, and
`is_sec_throttle` looks for that prose. It was written without a throttled response to read. Before
changing it: **the marker has to appear in the first kilobyte of the body**, because `query::send`
truncates the body to that before it reaches an error. It degrades safely both ways — too narrow, a
real throttle fails on the first attempt with an error naming the 403; too broad, a permanent 403
costs three extra requests — and neither can hammer SEC, since every request runs sequentially.

Two facts about the shared client, not visible from this crate:

- **The client outlives the runtime that built it.** `query::http_client()` is a process-wide
  `OnceLock`, while each function in `sec.rs` opens and drops its own current-thread runtime. If the
  live test fails with a transport or `Canceled` error rather than a parse error, that is the cause,
  not `THROTTLE_MARKER`.
- **`gzip` is on end to end**, so the multi-megabyte filing `parse_filing` is sized against is a much
  smaller transfer, and the 30-second request timeout is less tight than it reads.
