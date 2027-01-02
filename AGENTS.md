# AGENTS.md

This file provides guidance to AI coding agents when working with code in this repository.

## Commands

```bash
cargo test shortfall                       # single test / substring filter
cargo test --features import --test planning_from_workbook  # one integration test binary
cargo test --lib                           # unit tests only (no workbook needed)
cargo clippy --all-targets -- -D warnings  # CI treats warnings as errors
cargo clippy --all-targets --all-features -- -D warnings  # CI runs this too

# `import` and `demo` are both off by default, so anything touching either is
# checked under the feature as well as without it.
cargo run --features import --bin mm -- --db /tmp/scratch.db --today 2026-08-12 import --replace <workbook>

# The workbook-oracle tests need the workbook *and* the three accounts no cell
# names: the current account, then the two `Savings` block containers, by code.
# Neither the path nor the codes may live in this repository, so both are read
# from the environment.
MM_REQUIRE_WORKBOOK=1 MM_WORKBOOK=<workbook> \
  MM_ACCOUNTS=<checking>,<goals>,<buckets> cargo test --features import

# The live SEC test names a fund the owner holds, which is as unwritable here
# as an account code, and reads its contact out of the config file. `--test`
# names the binary: the test inside it is named for what it asserts, so a bare
# `cargo test sec_live` filter matches nothing and runs nothing.
MM_REQUIRE_SEC=1 MM_SEC_TICKER=<ticker> cargo test --test sec_live
```

## The workbook is the test oracle

The app replaces a `Money.xlsx` workbook. Integration tests in `tests/` open that real workbook and
assert against **its own cached cell values**, not hardcoded balances — the owner keeps editing it,
so literals would rot. The workbook is personal financial data and must never be committed.

`MM_WORKBOOK` says where it is, and there is deliberately no default: where the owner keeps their
finances is the same kind of fact as an account code, and a fallback path would put it back in the
repository the one place nobody would think to grep.

Tests skip loudly when it is unset or the file is absent, so a clean checkout passes.
`MM_REQUIRE_WORKBOOK=1` turns either into a hard failure. When changing anything the importer or
the waterfall touches, run with that set — otherwise the tests that actually exercise it silently
no-op. **`--features import` is part of that same sentence**: every workbook-oracle binary carries
`#![cfg(feature = "import")]`, so without the feature they compile to nothing and
`MM_REQUIRE_WORKBOOK=1` has no test left to fail. CI runs the suite with default features and with
all of them.

The holdings model has no workbook oracle — the sheet never carried `holding` or `fund_mix` — so its
coverage is unit tests against invented fixtures. `tests/backup_cli.rs` and `tests/sec_live.rs` are
not workbook oracles either; the second's oracle is SEC's live service, which is why it asserts
structurally and why its ticker is a variable rather than a literal.

The module files go a level below this one, and each is worth reading before touching its module:
`src/import/AGENTS.md` maps the workbook cells the importer reads; `src/calc/AGENTS.md` carries the
formula derivations, the rounding policy and the Planning waterfall; `src/tui/AGENTS.md` is the key
vocabulary and the rules every screen is held to (nothing about the screens is documented here);
`src/report/AGENTS.md` follows from the page being drawn by its own script and read offline on a
phone; `src/mix/AGENTS.md` carries what no fixture can confirm about SEC's service. The golden values
stay in the tests, asserted against the workbook rather than restated.

## No real data in the repository

The repository is public; the owner's finances are not. **Nothing committed here may carry a real
figure, a real institution, or a name that identifies a real person.** Four categories, banned
outright from every tracked file — source, tests, fixtures, docs, `README.md`, commit messages and
PR text alike:

- **Balances and amounts.** Every money literal in the crate is invented. A figure copied off the
  workbook leaks even as a test fixture, because a fixture that reproduces an asserted result *is*
  the balance it was taken from.
- **Institution names.** No bank, brokerage, or card issuer the owner actually holds — not in a
  fixture, not in a doc example, not in a comment explaining where a number came from.
- **Account codes.** The short codes the workbook's `Constants` sheet carries name real accounts at
  real institutions. They are data, not schema, and they never appear in a tracked file. The
  workbook's own *path* is the same kind of fact — it names where the owner keeps their money — so
  it is read from `MM_WORKBOOK` rather than written down.
- **Goal names traceable to a real person.** A goal named for a family member, an address, or an
  employer. A generic name a real goal happens to share is fine; what is banned is the name that
  identifies someone.

Real data lives in exactly two places, and neither is tracked: the owner's SQLite database, and the
`Money.xlsx` workbook `MM_WORKBOOK` points at. That is what makes this a boundary rather than a ban
on test data.
The workbook-oracle tests in `tests/` still assert against real values — they read them out of the
untracked file at run time instead of restating them. A test that needs to *name* something in the
workbook resolves it structurally instead: through the `setting` key that records the id, or
through a property such as "some goal names repeat" rather than the two names that do.

Invented fixtures draw on one vocabulary, so a new test copies it rather than inventing a second
scheme. Accounts are named by code, per kind:

| Kind | Codes | Names |
|---|---|---|
| Cash | `CHK`, `SAV`, `BKR`, `NST` | `Everyday`, `Rainy Day`, `Brokerage`, `Nest Egg` |
| Credit | `CC1`, `CC2`, `CC3`, and `CHK` again | `Card One`, `Card Two`, `Card Three`, `Everyday Card` |
| Investment | `BRK`, `RET`, `ROTH`, `HSA` | `Holdings`, `Long Haul`, `Untaxed Pot`, `Health Pot` |

A fund is named the same way, by ticker rather than by account code, and the two never share a
codespace:

| Ticker | Fund name |
|---|---|
| `TDF45`, `TDF35` | `Target 2045 Fund`, `Target 2035 Fund` |
| `USM`, `ISM` | `Total Market Index Fund`, `International Stock Index Fund` |
| `USB`, `ISB` | `Total Bond Index Fund`, `International Bond Index Fund` |
| `UNC` | `Overseas Growth Fund` |

`UNC` earns its row: `Overseas` is a near miss for the vocabulary a classifier would read as
international, so it is the fixture that pins an unrecognised name landing in a visible bucket
rather than a plausible one.

**Both tables are code, in `src/test_support::{cash, credit, investment, fund_name}`**, so a
fixture takes a code and gets the name rather than restating the pairing — and a code outside
either panics rather than being quietly named something new. Those builders, `day`,
`walk_until!`, and the helpers that find a split's id or line by name are the whole of what
`mod tests` blocks share: what a module *chose* stays in the module, which is why each `today()` is
still local.

The one exception is `src/tui/app/`, a *family* rather than a second crate-wide seam: its screen
modules test one `App` against one fixture database, whose rows are dated by hand around the
`today()` `test_support` holds beside it. A module wanting a different day builds its own app rather
than moving this one.

`CHK` appears under both kinds deliberately: one code naming two accounts is exactly what
`UNIQUE (code, kind)` exists for, and a fixture set without that property would stop exercising it.
No name here is `Checking`, `Savings`, `Cash` or `Credit`, which are what `Group::label` and
`Kind::label` already print — an account sharing a band's label makes an Overview row ambiguous to
assert against.
Amounts are round invented numbers chosen to make an assertion readable, never lifted from a real
balance — and where several of them feed one asserted result, the result is recomputed from the
invented inputs rather than carried over.

## Architecture

Layered, and the layering is enforced by module privacy rather than convention.

- **Each dependency is named in one place**: `rusqlite` in `src/db/`, `calamine` in `src/import/` (behind the
  `import` feature, so a default build compiles no spreadsheet parser), `reqwest`/`tokio`/`jluszcz_rust_utils` in
  `src/mix/sec.rs`, `ratatui`/`crossterm` in `src/tui/`, and `serde` in `src/config.rs`, `src/mix/sec.rs` and
  `src/report/view.rs`.
- **`Cents(i64)` is the only money type, and no stored figure is a float.** The one exception is the
  retirement plan's arithmetic, in `f64` in `crate::spending_plan`: the projection is rounded as it is drawn, and the
  amounts raised by inflation as they are loaded. `Percent` (/100) and
  `BasisPoints` (/10,000) are distinct types, and each prints itself, so two screens cannot render one share two
  ways.
- **Anything both the TUI and the report draw is computed once, "in neither medium"** — `overview`, `savings`,
  `plan_rows`, `allocation`, `retirement`, `spending_plan`, `balance_history` — and each medium only spells it. The same goes for
  colour (`palette`), descriptions (`description`) and fund names (`fund_label`). A second reader of a rule means
  moving the rule there, not copying it.
- `calc` is pure: no database.
- `demo` (the `--demo` mask over every absolute figure and owner-entered name) compiles only under its Cargo
  feature; anything that puts a figure or name in front of a human goes through it.
- Backup code is `finance-utils`'; what is MisterManager's is under [Backup](#backup).

**`Db` deliberately does not `Deref` to its `Connection`** — handing out a `&Connection` would put
every rusqlite method back within reach of `import` and `plan`. Everything outside `db` reaches the
database through the query modules. `import` re-exports `CellData` and `SheetRange` for the
integration tests, which compile as separate crates and so cannot name `calamine`.

Every query module states the columns its `from_row` reads in a `select_*!` macro beside it and
builds every `SELECT` of that row from it (`concat!`, so queries stay `&'static str`). A query
wanting those columns in another shape takes an arm of the same macro rather than a list of its
own, so what a reader checks the `row.get` indices against stays in one place per table. A new date
column goes through `db::date` rather than restating `%Y-%m-%d`.

**A `get` by id errors when the row is missing; it does not return `None`.** An id held by a caller
came off another row, so a dangling one is a corrupt database. `goal::get` is the one exception and
says why at its definition. A new one follows `account::get`.

**One database, one `Db`, across processes.** `db::open` takes an exclusive lock beside the file, so
a second `mm` against the same path is refused before SQLite migrates anything; `sqlite::Exclusive`
in `jluszcz_finance_utils` says why it is a separate file. `mm backup` never opens a
`Db`, and copies through SQLite, which is safe beside a live session.

**`Db::transaction` is not reentrant** — it issues a bare `BEGIN`, so anything reachable from inside
another `transaction` must not call it. `db::clear_imported_data`, `txn::write_transfer` and
`fund_mix::set_for_ticker` all write with no transaction of their own so that several calls compose
under one caller-owned `transaction` (the import, a payday, a `mix::refresh` batch).

**The schema migrates forward, and `schema.sql` is a frozen baseline rather than the whole truth.**
Adding a schema change means appending an arm to `db::migration::MIGRATIONS` and nothing else; read
`db::migration` before writing one.

**Work that adds a migration is always done in a git worktree, and its builds are only ever run
against a copy (`mm --scratch`) or a throwaway `--db`.** Opening a database migrates it, and nothing
migrates it back. One run of an unmerged build against the real file leaves it at a version `main`
refuses to open, and freezes that arm: it can no longer be edited, only followed by another. The
worktree, with its own `target/`, keeps the main checkout on `main`, so a `cargo run` there cannot be
the unmerged build.

Anything the schema constrains has a Rust type that says the same thing — the enums in `db`, and
one id type per table in `src/db/id.rs` — so the `CHECK` is a backstop rather than the only guard.
A new table or constrained column gets its type too. **The enums are declared by `text_enum!`**,
which generates the order, the writing and the reading back from one list; what it cannot reach is
the schema's own `CHECK` list, so adding a variant still means editing that by hand. A `label`
stays hand-written beside the macro: it is prose a screen shows, free to change without a
migration, where `as_str` is pinned by the schema.

## Invariants worth knowing before editing

This file is loaded into context every session, so a bullet here earns its place by saying what the
code *cannot*: a rule that spans modules, a pairing nothing enforces, a state that means the
opposite of what it looks like. **Where a rule is enforced at one item, this file states the rule
and names the item — the derivation belongs on the item.** Two copies of an explanation are two
places to edit and one place to forget, and the copy that goes stale is always the one further from
the code. The same rule governs each module `AGENTS.md` against the code beneath it.

### Keys, settings and the import

- **Goal names are not unique.** Nothing downstream may key a goal by name. Name matching happens
  exactly once, at import, which records ids into `setting` under the keys `gate::Gate` and
  `plan_line::Line` own; readers resolve by id. Add a gate by adding a `Gate` variant — never by
  writing its key or its substring at a call site, since the point of the type is that the two
  halves cannot be paired wrongly.
- **Settings are the coupling between `import` and `plan`, and are never addressed by a bare
  string.** Each key is a `Key<T>` constant (`db::setting::key`, or on the enum that owns it), so a
  mistyped key cannot read as "not configured". **An unset key means a feature is off; a key
  pointing at a row that no longer exists is a corrupt database** and must be a loud error, never a
  silently disabled gate.
- **An unset destination key and a dangling one mean opposite things.** For a Planning line, unset
  is a supported state — the money leaves the tracked system as a withdrawal. Dangling is corrupt,
  and `transfer::plan` refuses loudly rather than reinterpreting it as a withdrawal, which would
  move real money on the strength of a stale row. A key naming a closed goal is refused too, but
  only when its line moves money; a gate's is refused whatever the amounts. So is a split moving
  money into an account that is now the one the payday leaves from, though a goal held there is not
  refused. **A split's destination is a column rather than a key, and foreign keys hold it**, so it
  can be unset or closed and never dangling. `transfer::wiring` reads the same rules without
  enforcing them, because the Planning screen has to *draw* a database `plan` would refuse; both go
  through `transfer::resolve_line`, which is what makes them one set of rules.
- **Some keys are prefills rather than resolutions, and there a dangling id reads as unset.**
  `default_source::Source` (which account `t`'s and `p`'s `From` open on) and
  `key::INVESTMENT_ACCOUNT` spend nothing on the answer, and the screen a refusal would block is the
  screen the setting is corrected from.
- **`savings_block::Block` owns the key naming each `Savings` block's container**, because the
  sheet names its blocks by position alone; a block recorded under the other's key sends a whole
  sheet's goals to the wrong container. **The current account is the one in the `Checking` band**,
  through `account::checking` — one read, so the waterfall's `Excess (Actual)` and
  `transfer::source` cannot mean different accounts. None, or more than one, is an error the
  Planning screen draws in place of the plan.
- **`mm import` is self-resolving.** With the block mapping unset it imports `Constants` and stops
  with `Report::AccountsOnly`; set, it runs the whole import in one transaction. The mapping is read
  before `clear_imported_data` and written back after, so a `--replace` never reopens the two-step.
  A block key pointing at a gone account is a loud error, never "not configured".
- **Import is not additive**: `import_all` refuses a database already holding transactions or goals.
  **`--replace` clears `IMPORTED_TABLES` and keeps `PRESERVED_TABLES`**, and the two must cover every
  table the schema creates (`every_table_the_schema_creates_is_either_cleared_or_deliberately_kept`).
  What is preserved is what the owner set and the sheet does not carry — `account`, `recurring_txn`
  (losing the paycheck flag would move the waterfall's excess), `split_profile`,
  `split` (a goal it lands in is recreated, so the import finds that again by name or makes the split
  a withdrawal and says so), `split_share`, `holding`,
  `fund_mix`, `holding_snapshot`, `retirement_plan`. `setting` is cleared, so `mm import` carries across by hand the
  keys the sheet does not hold (`Source`, `INVESTMENT_ACCOUNT`, the gate priority,
  names and switches). `balance_snapshot` is cleared although the import never writes it, because every figure
  in it was read off the ledger the replace throws away; `mm import` re-takes it.
- **`goal.favorite`, `goal.floating` and `goal.note` are the owner's, and a `--replace` loses all
  three** with the goals themselves — goal names are not unique, so there is no key to re-attach
  them by. What a container owes checking goes the same way. A lost `floating` flag is the one that moves money (the goal is back in the payday plug
  and behind its gates); a lost note is the one nothing else records.
  The order bills were arranged in goes too, back to the sheet's.
- **A column with no form field has its own one writer.** `goal::set_favorite`,
  `recurring_txn::set_paycheck`, `set_generate_through` and `bill::set_counts_as_expense` exist
  because a form that wrote the whole row would clear a mark the owner never touched. Keep a new
  such column off the row-wide `update`.

### Accounts

- **An account's name, color, order and Overview band are the owner's, not the workbook's.** The
  sheet carries a code per account and nothing else, so the import writes `name = code`, the kind's
  default band, an appended `sort` and no color, and the Accounts screen sets the rest. An account
  created with `a` there is indistinguishable from an imported one, and a later import whose sheet
  grows that code *adopts* it — which is why the code is asked at creation and nowhere else, and why
  **the code match folds case** (`account::by_code` and the index under it).
- **An account's color is a name, and having none is a supported state.** `account.color` is an
  `AccountColor` in `TEXT`, not an index into a palette array, so reordering the array cannot
  repaint a database. `NULL` falls back to `AccountColor::derived`, so the field is an override
  rather than a step the owner has to complete. What a variant looks like is `palette`'s alone. An
  account reaches a glyph only through `account_label::Account`, and `AccountName`/`AccountCode`
  have no `Display` — see `src/tui/AGENTS.md`'s account-color section for the residuals.
- **`account.grp` subdivides `account.kind`, and `set_group` is what holds them together.** The
  schema constrains the columns separately, so a cash row could claim the credit band and be
  subtotalled into the wrong half of Net. (`grp`, not `group`: `GROUP` is a SQL keyword.)
- **An archived account holds nothing and nothing can write to it**, which is what lets the Overview
  drop it without moving Net. `archive::blockers` decides, and every writer of a row, goal, holding or
  rule calls `account::ensure_open`; a new one owes the same, and a new setting naming an account owes
  a blocker. `account::list` and `list_by_kind` still return it, because past rows are named off
  them; a form takes `list_ledger` or `list_open_by_kind`. The import lifts the flag while it runs and
  leaves off any account it gave a balance.
- **Investment-only columns.** `tax_treatment` is present exactly when the kind is `investment`;
  `retirement` may be set only there. Each has one writer and the schema's paired `CHECK` as
  backstop. **An investment account is banded off the Overview** and nothing sums its holdings into
  a balance, so Net keeps meaning spendable net worth from the dated ledger; `overview::load` says
  why such a sum could not be banded in.
- **An account's tax-free part is one fact in two columns** (`tax_free_bp`, `tax_free_cents`), read
  only through `account::TaxFreePart` and its readers. The owner states it whichever way their
  statement does and the other is derived per read. Both readers of a tax split —
  `crate::retirement` and `allocation::apportion` — go through it, so one account is never tax-free
  on one screen and not on the other. It is not paired with `tax_treatment`: `tax_free` means all of
  it whatever the part says.
- **`account.retirement` is the whole of what "retirement savings" means.** `crate::retirement`
  counts the holdings under marked accounts and nothing else. Passed milestones are not drawn: fund
  history starts at the first snapshot, so there is no saying whether one was met *at* that age.
- **A stored retirement plan is in `as_of_year`'s dollars, not today's.** `retirement::load` raises it
  (`spending_plan::in_year`), and everything else reads `Retirement::plan`: a form opened on
  `retirement_plan::get` would save old amounts stamped with a new year, and lose the years between.
- **Sign conventions differ per ledger.** Cash rows are signed naturally; credit rows as debt
  (positive is a charge). Balances are always `SUM(cents) WHERE date <= X`, with future-dated rows
  pre-entered — that is what makes projection and to-date the same query.

### Holdings and the look-through

- **A ticker is uppercased once, where it is typed.** It is a key in `holding`'s unique index,
  `db::holding`'s duplicate guards and `fund_mix`'s primary key, and none of them folds case.
  `tui::fund::HoldingForm::commit` and `mm mixes --ticker` are the two writers that normalise; any
  further writer owes the same before calling `holding::insert`, `update` or `mix::refresh`.
- **`holding.sort` is entry order, and nothing renumbers it** — there is no move key on Funds. Both
  writers therefore owe an append, `update` included for a holding moved into another account.
  Adding a move key means adding `db::renumber_sort` with it.
- **A fund with no `fund_mix` row has never been fetched, which is not the same as holding
  nothing.** Such a holding is outside the look-through's denominator (folding it in would leave
  every class short by an unnamed fraction), and `Allocation::coverage` says so beside the summary.
- **`Unclassified` is a class, not a gap**, and what a filing itself fails to place goes there too;
  `classify` decides which gaps are rounding dust and which are the filing's. **It does not get a
  row of its own**: `allocation::Class::Other` carries cash and the residual together, and every
  class keeps its zero so the row exists whatever it holds. The cost — a misread fund reaches the
  summary inside `Other` — is the owner's decision.
- **The look-through is drawn as four classes, not six, and both mediums read one list.**
  `allocation::Class` owns each class's label, its `AssetClass`es, its color index and whether the
  age rule targets it. **`Class::ALL`'s order and `palette::CLASSES`' order are one statement**:
  reorder one without the other and every segment is repainted. Nothing stores a class as a number,
  so the two move together in one commit.
- **The Δ is `actual − target`**, so a class held under the rule is negative and draws as the
  shortfall. `allocation::SummaryRow::delta` is the one place it is computed.
- **The summary is one grid, rounded once, read two ways.** `apportion` rounds class × tax
  treatment in a single largest-remainder pass so rows and columns both foot; rounding the two
  summaries separately would have them disagree by a point.
- **A fund's name is fetched, not typed, and is the series', not the trust's** — see
  `src/mix/AGENTS.md`. **No rule drops the issuer from the front of it**: the words that would do
  the dropping are the fund families the owner holds, which may not be named here, so the Funds
  screen is sized for the whole name instead.
- **The Fund source's line is split across the chosen account's funds, judged against the whole
  portfolio**, in `allocation::recommend` alone. It is drawn on Funds and deliberately not in the
  report, which is read rather than acted on. The line is that of the one split marked
  `split.fund_source`, and with none marked nothing is recommended. Funds chooses it, and names it
  beside the amount it supplied but never beside one typed. The account is `key::INVESTMENT_ACCOUNT`
  — not the split's own destination, which names where the *cash* lands.
- **A refresh is atomic across every ticker but tolerant of any one of them.** `mix::refresh`
  fetches with no transaction open (a write lock across blocking HTTP would cost something and buy
  nothing), then writes all of them in one. A failed fetch keeps that ticker's previous mix; a
  failed write rolls the whole refresh back.

### Snapshots and history

- **A month's snapshot is written once it is over and never again, short of a `--replace`; today's
  is rewritten by every run.** `balance_history::take` runs at launch, at quit and after a full
  import — and **not at all under `--today`**, since a pretended date would rewrite a closed month or
  record one not yet reached. A ledger month's figure counts every row dated inside it, which is
  deliberately not the Overview's Month-End (quoted on the first of the next month). **The writers
  must not touch an unchanged row**: the report's quit gate reads `Db::wrote_rows`, and a rewrite of
  the same figure would make every run look like one that edited something.
- **The quit path skips a page the day already has.** `finance-utils`' `report::is_due` sets out the
  two proxies it uses and their blind spots; `mm report` is not gated.

### Pay cadence and dates

- **The pay cadence is one setting, `key::PAY_PERIODS_PER_YEAR`, and the days between paydays are
  derived from it** by `calc::period_days`. The workbook states the cadence twice (`Constants!G2`
  and `H2`); only `G2` is imported, because two cells for one fact can disagree, and
  `tests/import_constants.rs` asserts the derivation against `H2`. The same reasoning stores the
  equity split as one ratio key rather than two cells.
- **Nothing holds the pay cadence across a reload.** It is editable on Planning, whose commit
  reloads the app, so a screen that divides by it takes it as an argument per reload (through
  `App::periods_per_year` / `App::paydays`) rather than a field.
- **`$/Pay` counts the paychecks not yet allocated, not the days to the deadline**, once a recurring
  transaction is marked `is_paycheck`; with none, it is the workbook's own lambda, which is what the
  oracle asserts. `Paydays::scheduled` is where claiming a paycheck is argued.
- **User-editable settings reach divisors, and the clamp lives with the divide** — see
  `src/calc/AGENTS.md`. A caller does not clamp again on the way in. Don't reintroduce a bare divide.
- **The ad-hoc projection date is the first paycheck eve strictly after today**, derived in
  `projection::dates`, so it never collapses onto To-Date. **Month-End is derived from the later of
  that eve and today**, in `Dates::new` alone, so the three columns stay one widening horizon; the
  fixtures call it rather than writing the fields out. The `Cadence → Step` match lives in
  `src/recurring_txn.rs`: `calc` never learns that `biweekly` is a string in a column.
- **The scrub reaches Planning.** `App::adhoc` is the one scrubbed date, and the Overview, the
  Planning screen and `t` all take it — `plan::compute_from_db` takes it as an argument rather than
  re-deriving it, so the waterfall quotes the same day as the Overview column the owner just moved.
  `p` pins that figure while `PINNED_AT` stores today. The report never uses the scrub.

### The Planning waterfall

- **The waterfall is one ordered list, `plan_rows::rows`, read twice.** The Planning screen and the
  report's Planning tab each map it into their medium and neither may add, drop, rename or reorder
  a row; `Row::depth` is a number because the two spell indentation differently. The Destinations
  block is the screen's alone, appended after the shared list.
- **Every editable Planning constant is a `plan_rows::Target` variant**, which owns its key — the
  `gate::Gate` construction. Never write a Planning key at a call site.
- **The transfers never total more than the excess**, and **housing is paid first** —
  `src/calc/AGENTS.md` derives both. What a line lost to the cap is `Plan::shortfall`, drawn by both
  sinks.
- **The splits are the owner's list (`split`), and the active profile's shares of it
  (`split_share`) are the whole of what the waterfall divides by.** A split is named by id
  everywhere past the import; `Line::Split`'s `index` is only its place in the list one plan was
  computed from, so a `Line` is built from the same read as the `Lines` it is asked about.
  `transfer::plan` and `plan::compute_restoring` refuse a list of another length, and nothing reads
  a missing split as zero. A missing active profile is corrupt, not unconfigured — the writers
  never leave none. A first import writes the sheet's one unnamed set into the active profile, if
  the list is exactly the three names the sheet has cells for; no later one touches the shares.
  **The shares are bounded one at a time and as a set, at both writers** (the form and the import), because
  `BasisPoints::of` hands a negative share to a line unclamped and nothing reads a line's sign; the
  clamp in `calc::planning` is a silent backstop for a database written before those rules. They
  are `BasisPoints`, so a split can carry a fraction of a point.
- **A profile's `goals_overhead` is a switch as well as an amount.** Null has the splits divide the
  whole remainder; anything else, zero included, serves Goals its asks and the overhead first. Every
  path that changes the active profile, its overhead or the pin's frozen asks owes
  `plan::ensure_plannable`: such a plan fails when a goal cannot be priced, and the failure replaces
  the screen it would be undone from. `split_profile::insert_active` is exempt, since a copy of the
  active profile plans exactly as it did.
- **A pin freezes the asks too** (`key::PINNED_ASKS`), in every profile, because allocating the
  payday it covers lowers them. The plan reads the frozen total and the worksheet divides by the live
  asks. `Unmet Asks` reads the frozen total only between the pinned payday being written and the next
  paycheck landing (`plan::measured_asks`), and the live asks otherwise. `plan::pin` alone sets it; `plan::unpin` and an imported pin clear it, so
  that pin reads live.
- **The Biweekly Expenses figure reads the waterfall and nothing reads it back.** It moves no money
  and gates nothing. A bill carries its mark as a column and a constant as a key owned by
  `Target::counts_as_expense_key`, one key for the Goals Floor and the overhead. A key set to
  `false` reads exactly as an unset one. Both are in imported tables, so `--replace` takes the whole
  reckoning at once. It rounds *up* to a whole hundred (a plan, and a pay period budgeted short is
  the failure to avoid), and the year is the rounded figure annualized so the two on one line agree.
  A marked Goals Floor counts as the greater of itself and `transfer::Asks::level` — a level rate
  rather than this paycheck's asks, because the figure is annualized and a goal due now asks for its
  whole remainder at once. Goals a line claims stay out of it: that line's own constant (`Cap`, for
  Bill Payments) already counts them.
- **The plug's set and the plug's division are separate questions.** `transfer::spread_goals` is the
  set: goals no line claims that are *still short* — a met goal alone in a second container would
  otherwise make the plug ambiguous over money it could never receive. When nothing is short the set
  is all of them, so the plug still has a container. **It is not `unclaimed_goals`**, which the
  destination chooser offers in full; don't collapse the two.
- **A payday prefills what each goal asks and leaves the rest unallocated on purpose.** The ask is
  `savings::paycheck_ask` (the `$/Pay` figure), fitted by `calc::fit`, which on a short payday
  serves the goals with one or two paychecks left first. **Only the plug is priced this way**: a
  line naming a goal hands it the waterfall's own figure. **`transfer::spread_asks` reads the set
  and its pricing in one go**, and `Asks` is the only thing `plan` accepts, so a set assembled any
  other way cannot place a payday. **`transfer::unmet_asks` is the one place a payday is called
  under-funded**, and both sinks read the asks themselves rather than through `transfer::plan`,
  which fails on exactly the payday that row exists for.
- **Two lines may name one goal, and the prefill adds rather than replaces** —
  `tui::app::add_share` merges them as `transfer::plan` does, because `Worksheet::set_lines`
  resolves one line per goal and a second entry would be dropped.
- **The duplicate-payday warning scans a window around the default date**, because that date is
  editable and the case it exists for is a re-run stepped onto the day the first one landed. It is
  a warning, not a block, and is computed once when the modal opens.
- **A line's name has two readers, and only `plan_line::Names` gives them out.** `stored` is what a
  ledger row is written with and a new name is checked against; `drawn` is the same name through the
  `--demo` mask, and every display takes that one. `transfer::Row::Withdrawal` carries the stored
  name as `label`, so a screen drawing the row asks `drawn` for its `line` instead.
- **A line's name and its goal-name substring are different strings on purpose** — `Bills` is
  the name of the line funding "Bill Payments". The substring is read at import and nowhere else.
- **Bills are a table, not a setting**, split into `Housing` and `Other` because only housing reaches
  `current_housing`. A half-filled bill row is an import error, because a dropped bill inflates the
  excess.

### Goals and allocations

- **A goal's target is derived, never stored, and the derived figure is the target everywhere** —
  every gate, percentage, `$/Pay`, plug and overdue mark reads `goal::target`. **A floating goal is
  short by nothing at every balance**; only `savings::rows` names the flag. **A taxed goal with no
  rate on record is refused by every path that *spends* a target and drawn by every path that only
  draws one** — which a caller gets is the `Reading` it passes; `src/reading.rs` argues the split.
- **The allocation target is derived, never stored.** A birthday moves the bond share with no write;
  an unset birth date claims no bond share. See `src/calc/AGENTS.md`.
- **A goal ends; it never becomes its successor.** `goal::move_value` abandons or closes out, into
  the **same container** only (no cash moved between the accounts, so crossing would break both
  reconciliations). `goal::transfer_value` is the same move without the ending and shares its
  refusals. Each is one `Adhoc` batch so `U` reverses it: an ending's batch names the goal it closed
  (`batch.closed_goal_id`), which is what `delete_batch` reopens. A goal closed with no such batch
  stays closed. The transfer's `Lower target` records the lowered base on the
  batch so `delete_batch` can restore it. `goal::close_back_to_checking` is the third ending, and
  the one that moves nothing when it is written.
- **A goal closed back to checking keeps its balance, and that balance is a debt.**
  `goal.back_to_checking` marks it; a closed goal with a balance and no mark owes nothing. The money
  stays inside `container_excess` so no worksheet can place it again. `transfer::plan` nets it off
  the transfer into its container and `transfer::execute` alone clears it, as no batch, so `U`
  cannot restore the debt under the smaller transfer; for the same reason the ending itself stops
  being undoable once any of its debt is repaid. **A payday's allocations divide `Row::gross`,
  not `Row::cents`**, and `already_written` compares gross too, because the first run clears the
  debt a second would have netted. Deleting the payday's rows by hand does not bring the debt back.
- **What is owed to checking is planned in the payday that repays it, and only as far as it does.**
  `plan::compute_from_db` adds it to the excess through `planning::compute_absorbing`, which stops
  where `transfer::Debts::absorbed` does: past that, the other lines would spend the target and
  buffer. So the lines total `excess_used`, but what leaves checking never passes `Plan::pinnable`.
  A pin holds `pinnable` and never the debt, or the debt is counted twice. Writing a pinned payday
  clears the debt its lines were planned with, so `key::PINNED_INVESTMENT` keeps the amount it wrote
  for the Fund source and Funds reads that over the plan. `plan::pin` and `plan::unpin` drop it, so
  a pin is set and cleared through them, and so does moving the Fund source in `db::split`; the
  import alone writes `PINNED_EXCESS` directly, where no payday has been written yet.
- **A container's goals are two blocks, and `goal.sort` orders only the first.** Undated goals lead
  by `sort`; dated goals follow soonest first, with `sort` only a tiebreak. `goal::list` and
  `all_with_balances` state it as one `ORDER BY`. `goal::reorder` refuses a dated goal;
  `db::renumber_sort` is the move both it and `account::reorder` share.
- **Nothing downstream reads a goal's note.** `crate::goal::NOTE_LIMIT` bounds it because the form
  and the history modal must agree on what fits; the derivation is on the constant.
- **One worksheet commit is one `batch`, and every row carries `BatchKind::note` as its
  description.** `U` undoes the most recent batch and **never an `Import` batch**, which holds every
  opening balance. It refuses one that moved money for a goal closed since, other than
  the goal the batch itself closed (`goal::ensure_undoable`). No two kinds may share a note.
- **An allocation never leaves the goal it was written against.** `goal::allocations`,
  `update_allocation` and `delete_allocation` are the only single-row readers and writers; editing
  is allowed whatever wrote the row, re-pointing is not.
- **A card payment out of the Bill Payments goal's container spends from that goal**, in the same
  transaction (`transfer::pay_card`, which says why it is no batch). A transfer to a card, the Cash
  ledger's form, never does.
- **`e` on a card payment's leg edits both legs in step by default and writes any change in amount
  to that goal as a new row** (`transfer::adjust_payment`), under `pay_card`'s condition. A payment
  is recognised by matching alone (`txn::payment_counterpart`) and nothing marks which key wrote a
  pair, so the form draws the link as a toggle: a coincidental match, or a transfer to a card from the
  goal's container, is switched off there rather than excluded by rule. Recurring rows are never
  recognised.
- **The interest prefill is a property of the account** (`account.interest_policy`), set on the
  Accounts screen and never imported. **The policy decides how the total is divided, never who it
  is divided among**: `goal.interest_eligible` is the membership, and `interest_prefill` filters a
  copied batch to it before it weights anything.

### Recurring transactions

- **Regeneration is release, skip, adopt, insert — in that order**, forward of today only, so
  history is never rewritten; `regenerate_within` says what goes wrong without each step. Adoption
  is what makes the first `g` against an imported database duplicate nothing. **A second identical
  row is a real extra payment**, so a leg the release took a row back for is written again rather
  than adopted, and the extra row stays unowned. Nothing records that a row is extra: it is claimed
  if the rule regenerates with no matching row of its own there — its row deleted by hand, or the
  rule pointed elsewhere and back. **Known gap**: a moved correction plus the regenerated occurrence
  is still one row too many — nothing records which occurrence a row replaced (that would need a
  `txn.occurrence_date` column).
- **An occurrence on a weekend lands on the Monday after, and the schedule does not follow it.** A
  row on the weekend *due* date still accounts for its occurrence, which is why
  `schedule::occurrences_due` carries both dates. Adoption moves such a row to the Monday, so the
  next run writes it where it already is — unless it is dated today or earlier, when it is history
  and stays, and a run on that weekend does not release it.
- **`horizon` is a cap and `generate_through` is a floor.** `horizon` (the screen's `End`) caps the
  date a payment is *due*; the rolling window (`today + RECURRING_TXN_HORIZON_MONTHS`, raised to
  `generate_through`) and the ten-year ceiling cap the date it *lands*. So a payment due on a weekend
  `End` is still written on the Monday, and the recurring transaction has not ended until that Monday
  is past. The setting is clamped because every occurrence inside the window is a row written in one
  transaction. The release has no upper bound, so regenerating after the window narrows removes the
  unedited owned rows beyond it, unwritten until the window reaches them again; a correction there
  stays owned, and an unowned row is untouched. The window, the ceiling and `End` limit what is
  written, not which dates the schedule names, so a correction on a weekend due date stays owned when
  its Monday is past the window, as does one on a payment just past a weekend `End`.
- **A recurring transaction with `to_account_id` is a transfer, and `cents` is then a magnitude**,
  each leg signed by `txn::transfer_legs` — the table a typed `t` is signed by. An owned row
  accounts for at most one leg of the occurrence on its date, whichever account it has been moved
  to, and a second row for a leg already taken accounts for none; `recurring_txn::free_legs` holds
  the matching.
- **Deleting a recurring transaction releases its rows** rather than cascading: a delete must never
  move a balance. **At most one is `is_paycheck`**, enforced by `set_paycheck` clearing the others.

### `--demo`

- **`mm --demo` replaces absolute figures and owner-entered text, and nothing else.** Percentages,
  dates, counts, the app's own vocabulary and every match key are untouched. It is display-only and
  installed once before the first frame, so nothing it touches can reach a write: a buffer keeps its
  real text and what is typed still parses. The subcommands do not take the flag. The rules for
  reaching the mask are in `src/tui/AGENTS.md`.

## Backup

The shared invariants are in `finance-utils`' AGENTS.md. The bucket, what it keeps, and what the
backup identity may do are in that repository's `terraform/backup` module, pinned by tag; none of
that is reachable from Rust. What is MisterManager's own:

- **The backup identity may only `PutObject`, and only with `If-None-Match: *`.** The key is
  long-lived and unattended, so the policy is what bounds it: it can add a backup but never replace,
  read, delete or list one. The bucket keeps no versions, so an overwrite would destroy a backup as
  surely as a delete. Restores are done by the owner under their own identity.
- **The bucket name is composed rather than configured**, from the account id and region. A chosen
  name would say where the owner's finances are backed up; a derived one is safe to commit. Owning
  the bucket is what makes the whole-bucket lifecycle resource declarable at all.
- **The lifecycle moves an object to Standard-IA at 30 days** (`transition_to_ia_days`), IA's own
  minimum billable duration, and nothing reads a backup on a schedule, so IA's retrieval charge is a
  cost of restoring rather than of keeping.
- **`--db` opts out of the schedule.** The state file records *when* an upload happened, not *what*
  was uploaded, so a scratch database on the schedule would take the real one's turn. An explicit
  `mm backup` never opens the database first, so a mistyped `--db` is an error rather than a freshly
  seeded file uploaded as a restore point.
- **The backup state file is advisory where a `setting` key is binding.** An unreadable state file
  warns and reads as "never backed up": the worst it costs is one redundant upload, where a
  dangling setting key moves real money.

## Testing conventions

Test names are full sentences describing the scenario
(`shortfall_of_an_overfunded_goal_is_zero_not_negative`, not `test_shortfall_3`). Unit tests live in
`mod tests` at the bottom of the file under test and run against in-memory SQLite
(`db::open_in_memory`); tests that need the real workbook live in `tests/`.

**A test that walks a fixture to a state uses `test_support::walk_until!`, never a bare `while`.**
The state comes first and the step second — `walk_until!(form.focus == field, form.next_field())` —
and it panics after `WALK_LIMIT` steps naming both. A step at the end of a list is a *no-op* rather
than an error, so a state a regression has made unreachable never arrives and a bare `while` spins
forever instead of going red. A loop that terminates on its own arithmetic stays a `while`.
