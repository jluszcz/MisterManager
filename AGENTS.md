# AGENTS.md

This file provides guidance to AI coding agents when working with code in this repository.

## Commands

```bash
cargo build
cargo test
cargo test shortfall                       # single test / substring filter
cargo test --features import --test planning_from_workbook  # one integration test binary
cargo test --lib                           # unit tests only (no workbook needed)
cargo fmt                                  # pre-commit hook runs `cargo fmt --check`
cargo clippy --all-targets -- -D warnings  # CI treats warnings as errors
cargo clippy --all-targets --all-features -- -D warnings  # CI runs this too

# `import` and `demo` are both off by default, so anything touching either is
# checked under the feature as well as without it.
cargo run --features import --bin mm -- import <workbook>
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
repository the one place nobody would think to grep. `tests/common/mod.rs` is what reads it.

Tests skip loudly when it is unset or the file is absent, so a clean checkout passes.
`MM_REQUIRE_WORKBOOK=1` turns either into a hard failure instead. When changing anything the
importer or the waterfall touches, run with that set — otherwise the tests that actually exercise
it silently no-op.

**`--features import` is part of that same sentence.** Every workbook-oracle binary in `tests/`
carries `#![cfg(feature = "import")]`, because the importer is what puts the workbook into a
database to assert against. Without the feature they compile to nothing, and `MM_REQUIRE_WORKBOOK=1`
then has no test left to fail — the one thing it exists to prevent. CI runs the suite twice, default
features and all of them, which is what keeps the feature from rotting; a local run meant to
exercise the importer passes it explicitly.

The workbook's own layout and formulas are documented next to the code that reproduces them:
`src/import/AGENTS.md` maps every sheet, block, and cell reference the importer reads;
`src/calc/AGENTS.md` carries the formula derivations, the rounding policy, and the Planning
waterfall's ordering and gates. Read the relevant one before touching either module. The golden
values themselves stay in the tests, where they are asserted against the workbook rather than
restated.

The holdings model has no workbook oracle: `holding` and `fund_mix` carry data the sheet never
carried, so their coverage is unit tests against invented fixtures.

**Two binaries in `tests/` are not workbook oracles.** `tests/backup_cli.rs` runs `mm backup`
against scratch paths and an AWS environment that can reach nothing. `tests/sec_live.rs` is
outside the `import` feature because what it exercises — the fetcher behind `fund_mix` — is in an
ordinary build. Its oracle is SEC's live service, so it asserts structurally rather than against
any figure, and it skips on an unset `MM_SEC_TICKER` the way the others skip on `MM_WORKBOOK`,
with `MM_REQUIRE_SEC=1` as its own turn-the-skip-into-a-failure. Which funds the owner holds is the
same kind of fact as an account code, which is why the ticker is a variable and not a literal.
`src/mix/AGENTS.md` is where it is set out, including the one constant in that module no fixture
can confirm.

`src/tui/AGENTS.md` sits beside those two and answers a different set of questions: what a key is
allowed to mean, what each screen owns, and how much width it may spend. The app is driven entirely
by single keystrokes, so the same action takes the same key on every screen that offers it. Read it
before touching anything under `src/tui/` — nothing about the screens is documented here.

`src/report/AGENTS.md` and `src/mix/AGENTS.md` complete the set. The report's invariants follow
from two facts — the page is drawn by its own script from a payload in which Rust has already
made every decision, and it is read offline on a phone. The backup has no
directory of its own: its code is `finance-utils`', and what is MisterManager's is under
[Backup](#backup) below, most of it in `mistermanager.tf` at the repository root. The mix's follow
from one fact of their own: the service on the other end is SEC's, so that
file carries what no fixture here can confirm alongside the rules that span the module and the
places a refresh is triggered from.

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
either panics rather than being quietly named something new. Those builders, `day`, and `walk_until!` are the whole of what `mod tests`
blocks share: what a module *chose* stays in the module, which is why each `today()` is still
local, naming the day that module's schedules and deadlines turn on.

The one exception is `src/tui/app/`, and it is a *family* rather than a second crate-wide seam:
the screen modules there test one `App` against one fixture database, so `test_support` holds the
fixture and the `today()` that indexes into it. The rows `app()` writes are dated around that day
by hand, so a per-module `today()` would be a copy free to drift from the fixture it reads — the
day is a property of the shared fixture, not a choice each screen makes. A module wanting a
different day builds its own app rather than moving this one.

`CHK` appears under both kinds deliberately: one code naming two accounts is exactly what
`UNIQUE (code, kind)` exists for, and a fixture set without that property would stop exercising it.
No name here is `Checking`, `Savings`, `Cash` or `Credit`, which are what `Group::label` and
`Kind::label` already print — an account sharing a band's label makes an Overview row ambiguous to
assert against.
Amounts are round invented numbers chosen to make an assertion readable, never lifted from a real
balance — and where several of them feed one asserted result, the result is recomputed from the
invented inputs rather than carried over.

## Architecture

Layered, and the layering is enforced by module privacy rather than convention:

| Path | Responsibility |
|---|---|
| `src/account_label.rs` | `Account` and `Label` — an account on its way to a display, in any medium. `render_with` is the only reader of its text, and hands the resolved color alongside. |
| `src/money.rs` | `Cents(i64)` — the only money type. No floats anywhere in the crate. |
| `src/palette.rs` | What a color *is*, in numbers: the eight account colors, the negative and positive colors and which side of zero wears each (`Sense` — Credit's ledger runs as debt on the screen and the page alike), and the funding ramp — how funded a goal is, red through yellow to green — and the Total line a balance chart draws over its accounts, as `(u8, u8, u8)`. `tui::style` wraps them for a terminal; `report` spells them as `#rrggbb`. |
| `src/rate.rs` | `Percent` (/100) and `BasisPoints` (/10,000) — the two scalings, as distinct types. `BasisPoints` prints itself as a percentage with two decimals, on the type rather than beside a screen, so the Funds screen and the report cannot render one share two ways; `whole_percent` is the second spelling, on the type for the same reason, for a share read down a column rather than against the target beside it, and `exact_percent` the one a Planning split and an account's tax-free part are drawn and prefilled in. `Percent` is a goal's funded share; the Planning splits and an account's tax-free part are `BasisPoints`. |
| `src/gate.rs` | `Gate` — the Planning gates, each owning its setting key and goal-name substring; and `Priority` and `Names`, the order the owner has them draw in and what they are called, which `mm import` carries across a `--replace`. A display spells a gate through `Names::drawn` or `Line::drawn`, never `label`. |
| `src/reading.rs` | `Reading` — whether a reader refuses a row it cannot resolve or draws past it. One parameter rather than a strict function and a tolerant twin, so the two readings differ in nothing but the thing they name. Taken by `goal::all_with_balances` and by the `transfer` readers built on it. |
| `src/savings_block.rs` | `Block` — the two blocks of the `Savings` sheet, each owning the setting key naming its container account. |
| `src/default_source.rs` | `Source` — the two money forms, `t` and `p`, each owning the setting key naming the account its `From` opens on. |
| `src/config.rs` | The TOML config file. `serde` is named here, in `src/mix/sec.rs`, and in `src/report/view.rs`, the payload `src/report/html` serializes with `serde_json`; `toml` only in tests (`src/config.rs`, `src/report/mod.rs`). |
| `src/plan_line.rs` | Every Planning line: its label, the amount it moves, and the setting key that says where it lands. |
| `src/plan_rows.rs` | The Planning waterfall as an ordered list of rows, in neither medium -- a peer of `overview` and `savings`. The order, the labels, the grouping, the two footers outside the transfers block, and `Target`, the constant a row *is*. The Planning screen and the report's Planning tab both read it, and each spends `Row::depth` in its own units. |
| `src/calc/` | Pure formulas: `tax`, `biweekly`, `per_paycheck`, `per_paycheck_over_years`, `period_days`, `pro_rata`, the Planning waterfall, `fund` (the age-based allocation target), `retirement` (where retirement savings should stand at an age), `schedule` (when a recurring thing happens), `Month` (a calendar month, which the ledger window steps by and a snapshot is keyed on). No database. |
| `src/description.rs` | What a transaction's description reads as, in any medium: the stored text, or `—` when there is none. One rule rather than one per sink, the same split `palette` makes for color — `tui`'s ledger, status line and delete confirmation read it, and so does `report::html::ledger`. |
| `src/demo/` | `mm --demo`: the mask every absolute figure and owner-entered name is drawn through, and the once-per-run salt that turns it on. `mask` is the pure scrambling and pseudoword rules; `mod.rs` is the API every layer that puts a figure or a name in front of a human calls — `tui`, `transfer`'s prose, and the refusals `goal` and `db` build for a screen to print verbatim. Compiles only under the `demo` Cargo feature. |
| `src/db/` | Schema and queries — one module per aggregate. |
| `src/db/migration.rs` | The frozen v1 baseline and the chain of arms above it, as the `DATABASE` schema `finance-utils`' `sqlite::migrate` applies, with what the owner is told when it cannot. |
| `src/db/date.rs` | The stored date format, in one place: `iso` writes it, `parse`/`parse_opt` read it back for a `from_row`. |
| `src/db/bill.rs` | The monthly bill block, labelled — the `Planning!C6:E12` rows, and the owner's mark saying which of them the Biweekly Expenses figure counts. |
| `src/db/split_profile.rs` | The `split_profile` table — named sets of the three Planning splits, exactly one of them active, which is the set the waterfall divides by. |
| `src/db/holding.rs` | The `holding` table — a fund held in an investment account, and the balance the owner typed. |
| `src/db/fund_mix.rs` | The `fund_mix` table — one fund's composition by asset class, plus the name the fund files under, as of the filing both were read from. |
| `src/db/balance_snapshot.rs` | The `balance_snapshot` and `holding_snapshot` tables — a ledger account's balance per month, and a fund's per account per month. Its writers leave an unchanged figure unwritten, so a run that edits nothing still reads as one that wrote no rows. |
| `src/db/recurring_txn.rs` | The `recurring_txn` table — rows whose amount and date are known in advance. CRUD plus the queries regeneration needs. |
| `src/import/` | Reads `Money.xlsx` via `calamine`. Behind the non-default `import` Cargo feature — it is the only module naming `calamine`, which is what lets that dependency be `optional`, so a default build compiles no spreadsheet parser and offers no `mm import`. |
| `src/mix/` | A fund's composition, read out of SEC's N-PORT filings and written to `db::fund_mix`. `sec` is the network client — the only place `reqwest`, `jluszcz_rust_utils` and `tokio` are named; `classify` is pure, with neither a network nor a database in it; `mod.rs` is the policy over the two. `mm mixes` and the Funds screen's `g`/`G` are the only things that run it. |
| `src/overview.rs` | Reads balances at the three projection dates out of `db` and bands them into the Overview's sections and Net. Read by the Overview screen and by `report`. |
| `src/savings.rs` | A goal's derived columns — `%`, `$/Pay`, expired — and what a container has left unallocated. Read by the Savings screen and by `report`. |
| `src/plan.rs` | Reads settings and balances out of `db`, feeds `calc::planning::compute`. |
| `src/fund_label.rs` | What a fund's filed name reads as, in any medium — `seriesName` with its trailing `Fund` dropped and its shouting undone, and the initialisms inside it left alone. A peer of `description.rs`, and for its reason: the Funds screen draws these and the report's holdings table is the obvious second reader. |
| `src/fund.rs` | Reads the birth date and the international-equity split out of `db`, feeds `calc::fund::targets`; and `investment`, the account the Planning `Investment` line buys into beside what the waterfall puts on that line. |
| `src/allocation.rs` | The look-through: each holding's balance apportioned by its fund's composition and summed by asset class, against what the age rule asks for. A peer of `overview`, `savings` and `plan_rows`, in neither medium — the Funds screen and the report's Funds tab both read it, so the apportioning, the row order, the four-class bar's classes and the combining of the two bond classes are stated once here. It is a share of what it *covers*: a holding whose fund has no composition on record is outside the denominator, and `Allocation::coverage` is what says so. `recommend` is the one place the Planning `Investment` line is matched to funds. |
| `src/balance_history.rs` | What each account stood at, month by month: `take` records today's month (and fills every earlier ledger month the table has no figure for) on every `mm` launch and quit, and `load` reads it back as one series per account, by kind, with today's month read live. `Charts` is the cash and investment series cut to a span of months, a Total each, and one scale both share, in neither medium -- the Retirement screen draws it across its window and the report's Retirement tab across the whole history. The credit series is kept and drawn nowhere. |
| `src/retirement.rs` | Retirement savings against the age rule, in neither medium: what the retirement-marked accounts hold, as a multiple of `key::ANNUAL_SALARY`, as a tax-free share and as a year's withdrawal, and the milestone table from the owner's age on. The Retirement screen and the report's Retirement tab both draw it. |
| `src/goal.rs` | Reads the `goal` table and the sales tax rate out of `db`, feeds `calc::tax`. The one place a goal's stored base becomes the target every screen funds it to. |
| `src/transfer.rs` | The policy over `db::txn`: resolving lines to destinations, grouping, and writing a payday atomically. `wiring` and `diagnose` are the same rules read rather than enforced, for the screen that has to draw a database `plan` would refuse. `spread_asks` prices the plug's set, and `unmet_asks` says when the plug falls short of it. |
| `src/recurring_txn.rs` | The policy over `db::recurring_txn`: horizons, adoption order, what a cadence *is*, and regeneration. |
| `src/report/` | The standing HTML report: `Snapshot` reads the Overview, both ledgers, Savings, Planning, the allocation and Retirement in one pass, `view` is the serializable payload every tab is built as -- one `html` module per tab, the way `tui` keeps one per screen -- and `html` puts it in `finance-utils`' shell beside `report.js`, which draws it, and `report.css`, as one self-contained page; `write` hands that page to `finance-utils`, which minifies it and puts it on the disk atomically, and `write_if_enabled` is the quit path's gate over it. Its Overview, Savings and Planning tabs are spellings of `overview`, `savings` and `plan_rows` rather than readings of their own, and its Funds tab of `allocation`, with one stacked section per account where the screen cycles them with `Tab`, and its Retirement tab of `retirement` and `balance_history::Charts`. |
| `src/projection.rs` | The dates every balance is quoted at: to-date, ad-hoc, month-end. |
| `src/lib.rs` | `BACKUP`, the `finance-utils` `backup::Spec` naming the app and the key stem. The schedule, the upload, the state file and `mm backup`'s behavior are all the crate's; `db::snapshot` makes the copy, so `rusqlite` stays in `src/db/`. See [Backup](#backup). |
| `src/tui/` | The screens. `ratatui`/`crossterm` are named only here. An account reaches a screen through `account_label::Account`, which colors it, everywhere but a short, named list of residuals in `src/tui/AGENTS.md`'s account-color section. View-state types hold no ratatui; render functions only draw, and what every screen shares lives in `tui/mod.rs` rather than in whichever screen needed it first. `app` is a directory, one module per screen over one `App`. Which module is which screen, what a key may mean, and how wide a screen is laid out for are all in `src/tui/AGENTS.md`. |
| `src/bin/mm.rs` | clap CLI. No subcommand launches the TUI; `report`, `mixes` and `backup` are always subcommands, and `import` is a fourth behind the `import` feature -- a default build does not offer it. |

**`rusqlite` is named only inside `src/db/`.** `Db` holds a private `Connection` and deliberately does
not `Deref` to it — handing out a `&Connection` would put every rusqlite method back within reach of
`import` and `plan`. Everything outside `db` reaches the database through
`db::{account, bill, goal, recurring_goal, recurring_txn, setting, txn}`. Likewise `calamine` is named only inside `src/import/`,
which re-exports `CellData` and `SheetRange` for callers (including integration tests, which compile
as separate crates).

Every query module states the columns its `from_row` reads in a `select_*!` macro beside it, and
builds every `SELECT` of that row from it — `concat!` at compile time, so the queries stay
`&'static str`. A query wanting those columns in another shape — `select_goal!`'s `with_balance`
arm, table-qualified for a join and carrying the allocation sum — takes an arm of the same macro
rather than a list of its own, so what a reader checks the `row.get` indices against stays in one
place per table. A new query module follows the same shape; so does a new date column, which goes
through `db::date` rather than restating `%Y-%m-%d`.

**A `get` by id errors when the row is missing; it does not return `None`.** An id held by a caller
came off another row, so a dangling one is a corrupt database rather than an ordinary absence, and
every such reader would otherwise write the same `.context("… is gone")` back. `goal::get` is the
one exception and says so at its definition: `transfer::wiring` must *draw* a dangling setting key
instead of refusing, and the destination picker opens on a line's goal even once it is closed — both
tell "gone" from "corrupt" using context only they hold. A new one follows `account::get`.

**One database, one `Db`, across processes.** `db::open` takes an exclusive lock on `<db>.lock`
beside the file and `Db` holds it until dropped, so a second `mm` against the same path — any
subcommand that opens it, the TUI included — is refused before SQLite migrates anything. Why it is
a separate file and not a lock on the database is on `db::open`. `mm backup` never opens a `Db`,
so it is not refused; it copies through SQLite, which is safe beside a live session.

Multi-statement writes go through `Db::transaction`, which commits only if its closure returns `Ok`.
It issues a bare `BEGIN` and is **not reentrant** — anything reachable from inside another
`transaction` must not call it. `db::clear_imported_data` is the standing example: it relies on its
one caller already being inside the import's transaction. `txn::write_transfer` is the second: it
writes both legs of a transfer with no transaction of its own, so several calls compose into one
atomic payday under a single caller-owned `transaction`. `txn::insert_transfer` is the wrapper that
opens that transaction for a single transfer. `fund_mix::set_for_ticker` is the third, and composes
the same way under the one `mix::refresh` owns for a whole batch of tickers.

**The schema migrates forward, and `schema.sql` is a frozen baseline rather than the whole truth.**
Every change since version 1 is an arm in `db::migration::MIGRATIONS` — a fresh database takes the
baseline and then the whole chain, an existing one takes the tail — so adding a schema change means
appending an arm and nothing else. What binds an arm, why one code path is the point, and why the
chain is periodically squashed back into `schema.sql` are stated on `db::migration` and on
`MIGRATIONS`; read them before writing one. The runner is `finance-utils`' `sqlite::migrate`.

Anything the schema constrains has a Rust type that says the same thing, so the
`CHECK` is a backstop rather than the only guard: `account::Kind`, `account::Group`,
`account::TaxTreatment`, `recurring_goal::Cadence`, `goal::BatchKind`, and one id type per table
(`db::AccountId`, `db::GoalId`, …, `db::HoldingId`, in `src/db/id.rs`, which carry their own
`ToSql`/`FromSql`). When you add a table or a constrained column, add the type too.

**Each of those enums is declared by `text_enum!`, one variant-to-token list per enum**, which
generates `ALL`, `as_str`, `index` and `FromStr` from it. Written out they are three lists — the
order, the writing, the reading back — and a variant added to two of the three stores and never
reads back, or reads back and is offered by no screen, with nothing failing to compile. What the
macro cannot reach is the schema's own `CHECK` list, which is not Rust: adding a variant still
means checking that list, since nothing but a test ties the two together. A `label` stays
hand-written beside the macro — it is prose a screen shows, free to change without a migration,
where `as_str` is pinned by the schema.

## Invariants worth knowing before editing

This file is loaded into context every session, so a bullet here earns its place by saying what the
code *cannot*: a rule that spans modules, a pairing nothing enforces, a state that means the
opposite of what it looks like. **Where a rule is enforced at one item, this file states the rule
and names the item — the derivation belongs on the item.** Two copies of an explanation are two
places to edit and one place to forget, and the copy that goes stale is always the one further from
the code. The same rule governs each module `AGENTS.md` against the code beneath it.

- **Goal names are not unique.** "Lego" names several goals in the workbook, "Dropbox" more than
  one. Nothing downstream may key a goal by name. Name matching happens exactly once, at import,
  which records ids into `setting` under the keys `gate::Gate` owns; readers resolve by id. Add a
  gate by adding a `Gate` variant — never by writing its key or its substring at a call site, since
  the whole point of the type is that the two halves cannot be paired wrongly. `plan_line::Line`
  owns such keys of its own — one per line matched at import — built the same way and for the same
  reason.
- **An account's name, color, order, and Overview band are the owner's, not the workbook's.** The
  sheet carries a short code per account in its own column order and nothing else — no longer name,
  no band, no order, no color. So the import writes a row per code and stops: `name = code`, the
  kind's `default_group`, a `sort` appending to whatever that kind already holds, and no color at
  all. The Accounts screen is where all four are then set, and `account` is **not** in
  `IMPORTED_TABLES`, so what is set there outlives every `mm import --replace`. A code the sheet grows later is not an error: it
  arrives the same way, named after itself, and sorts past the accounts already placed.
  **An account the sheet never names arrives the same way too**: `a` on the Accounts screen asks
  the code, the kind and a name, and writes exactly that row — default band, no color, appended
  last — so an account the owner creates is indistinguishable from one the import wrote, and
  `PRESERVED_TABLES` keeps it across a `--replace` for the same reason it keeps the naming. The
  code is asked there and nowhere else, because it is what the next import matches the row
  against: a hand-created account whose code the workbook later grows is *adopted* by that import
  rather than duplicated, since `import::constants` skips a code the kind already holds.
  The code match **folds case**, in `account::by_code` and in the index under it, or a code typed
  `chk` against a sheet that later spells it `CHK` would split one real account across two rows.
  What `insert`, `by_code` and `reorder` each refuse they say at their own definitions in
  `db::account`; why a reorder takes a *position* rather than a raw `sort` is
  `db::renumber_sort`'s, which is the move itself.
- **An account's color is a name, and having none is a supported state rather than a gap.**
  `account.color` holds an `account::AccountColor` as `TEXT` with the schema's `CHECK` behind it —
  the construction `kind`, `grp` and `interest_policy` already use — because an index into a
  palette would leave the database holding a number whose meaning lived in one array in `src/tui/`,
  and reordering that array would silently repaint every account. `NULL` is what every row starts
  at and what the Accounts screen's `—` writes back: `tui::style::account_color` falls back to
  `AccountColor::derived`, so a freshly imported database is already distinguishable and the field
  is an *override* rather than a step the owner has to complete first. The derivation lives on the
  enum because it is a fact about *it* — which variant an id lands on — while what a variant looks
  like is `tui::style::palette`'s to say and nothing else's, which is what keeps colour decided in
  one module.
  Which screens honour that is not left to each screen: an account reaches a glyph through
  `account_label::Account`, which colors what it draws, everywhere but the residual list in
  `src/tui/AGENTS.md`'s account-color section, and `AccountName`/`AccountCode` have no `Display`,
  so an account cannot be flattened into a `String` on the way.
- **Which account answers for what is in no cell of the workbook, and every one of those answers
  is configured on the Accounts screen.** The `Savings` sheet names its two blocks by *position* --
  `A:E` and `I:K` -- with no account code beside either; nothing anywhere says which account is
  the current one; and no cell says which account a transfer leaves or which one settles a card.
  So:
  - `savings_block::Block` owns a `Key<AccountId>` per block, the same construction as
    `gate::Gate`: one value carries the key and what it means, because a block recorded under the
    other block's key sends a whole sheet's goals to the wrong container and every balance, gate and
    destination below follows it there.
  - **The current account is the one in the `Checking` band**, through `account::checking` — the one
    read, so that the waterfall's `Excess (Actual)` and `transfer::source` cannot come to mean
    different accounts. None is a database nobody has finished configuring; more than one is an
    ambiguity only the owner can settle. Both are errors saying what to do, and the Planning screen
    renders the message in place of the plan, exactly as it does for every other unresolvable plan.
  - `default_source::Source` owns a `Key<AccountId>` per money form, the same construction a third
    time: `t`'s `From` opens on `Source::Transfer`'s account and `p`'s on `Source::Payment`'s, and
    a key holds one id, so at most one account answers for each. Two keys rather than one, because
    the account savings leave and the account that settles a card are two decisions — which is also
    what lets one account be both. Unlike the two above, **a key naming an account that is gone is
    not an error here**: nothing is spent on the answer, the form opens on the head of its list
    instead, and the screen it would otherwise refuse to open is the screen the setting is
    corrected from. Unset and stale are therefore one state, and it is the state every database
    starts in.
- **`mm import` is self-resolving, not two commands.** With the block mapping unset it imports
  `Constants`, commits the accounts, and stops with `Report::AccountsOnly`; with it set it runs the
  whole import in one pass. Only the first import against an empty database is ever two steps: the
  mapping is read *before* `clear_imported_data` and written back after, so a `--replace` — which
  does clear `setting` — cannot reopen the two-step. A block key pointing at an account that is
  gone is a corrupt database and a loud error naming the key, never a silent return to "not
  configured", which would import a whole sheet into a container the owner never chose.
- **`account.grp` and `account.kind` say overlapping things, and `set_group` is what holds them
  together.** A `Group` subdivides exactly one `Kind`: cash splits into `Checking` and `Savings`,
  credit does not split, so `Group::Credit` *is* the kind. The schema constrains the two columns
  separately, so a cash row could claim the credit band and be subtotalled into the wrong half of
  Net; `account::set_group` refuses a group whose `kind()` disagrees, and `insert` only ever writes
  the kind's default. Those two are the only writers. (`grp`, not `group`: `GROUP` is a SQL
  keyword.)
- **Settings are the coupling between `import` and `plan`.** Stored as `TEXT` key/value, but never
  addressed by a bare string: each key is a `Key<T>` constant in `db::setting::key` (or, for the two
  gates, on `gate::Gate`), so `setting::get`/`set` infer the value type from the key. Add a setting by
  adding a constant — a literal at a call site defeats the point, because every reader has a fallback
  and a mistyped key reads as "not configured". An *unset* key means a feature is off; a key pointing
  at a row that no longer exists is a corrupt database and must be a loud error, never a silently
  disabled gate. Storing a new type means implementing `setting::Value` for it.
- **Bills are a table, not a setting.** `Planning!C6:E12` is `db::bill`, split into
  `Category::{Housing, Other}` because `calc::planning` reports `housing_biweekly` and
  `other_bills_biweekly` separately and only the first reaches `lines.current_housing`. `calc` still
  takes two bare `Vec<Cents>`; `plan::compute_from_db` fills them from `bill::amounts`. A half-filled
  row in the sheet is an import error, because a dropped bill inflates the excess the waterfall has
  left to allocate.
- **The allocation target is derived, never stored.** The bond share is `(age − 30)` points and a
  birthday moves it with no write, so storing it would go stale in the night. What is stored is the
  birth date and one split — `key::INTL_EQUITY_SHARE`, the international share of the equity
  remainder — and `calc::fund::targets` turns the pair into three shares on every read. **An unset
  birth date claims no bond share**, so the two equity shares divide the whole 100% rather than
  being told a bond target that is really a question.
- **One key holds the equity split, not two.** Domestic is the remainder. The importer reads
  `Planning!J3` and `J4` and stores their ratio, because two stored values for one fact can
  disagree — the same reason only `Constants!G2` is imported for the pay cadence while `H2` is
  merely asserted against it.
- **An investment account is banded off the Overview, and no balance of one is drawn there.**
  `kind = 'investment'` means an account the Overview skips: `overview::load` filters them before
  banding, so Net keeps meaning spendable net worth derived from the dated ledger. What such an
  account holds is the `holding` rows beneath it, a balance each and none of them dated; nothing
  sums them into a balance for the account, and `overview::load`'s own comment says why such a sum
  could not be banded in if it did. What reusing `account` buys is naming, colors, ordering and the
  Accounts screen, deliberately not the balance model.
- **`account.tax_treatment` is present exactly when the kind is `investment`**, which the schema's
  paired `CHECK` is the backstop for and the Accounts screen's conditional field is the guard.
  `account::set_tax_treatment` is its one writer, for the reason `set_interest_policy` is its
  column's.
- **An account's tax-free part is one fact in two columns, `account.tax_free_bp` and
  `account.tax_free_cents`, and is read as `account::TaxFreePart` through
  `account::tax_free_amount`/`tax_free_share`, never directly.** The owner states it whichever way
  their statement does — a percentage to the hundredth strictly between 0 and 100, or a whole-dollar amount —
  and that is what is stored; the other is derived against what the account's holdings come to on
  every read, so a share stays a share as the account grows and an amount stays an amount, capped
  at the balance. The schema's `CHECK` holds at most one set, and `set_tax_free` is the one writer,
  setting both in one statement. Neither is paired with `tax_treatment`: a treatment switched to
  `tax_free` under a part leaves it standing, and the readers take `tax_free` as all of it whatever
  the part says. Both readers of a tax split go through them — `crate::retirement`'s tax-free total
  and `allocation::apportion`'s grid, which puts the account's share of each holding in the
  tax-free column — so one account is never tax-free on one screen and not on the other. The
  Accounts form offers both as editable fields: typing into either rewrites the other, and the one
  typed last is what is stored.
- **`account.retirement` is the owner's, investment-only, and the whole of what "retirement
  savings" means.** Only an investment account can carry it — the schema's `CHECK` is the backstop
  and `account::set_retirement` the one writer, for `set_tax_treatment`'s reason — and `account`
  being in `PRESERVED_TABLES` keeps it across a `--replace`. `crate::retirement` counts the
  holdings under marked accounts and nothing else; a taxable brokerage the owner does not mean to
  retire on stays out by being unmarked. `key::ANNUAL_SALARY` beside it is in `setting`, which a
  `--replace` clears, so `mm import` carries it across beside `INVESTMENT_ACCOUNT`. The birth
  date on the same form is not carried: it is `Constants!K2`, so a `--replace` takes it back from
  the workbook, which is what `e`'s panel entry says. Passed
  milestones are not drawn: fund history starts at the first snapshot, so there is no saying whether one was met *at*
  that age.
- **`holding` and `fund_mix` are in `PRESERVED_TABLES`**, and the reason is uniform: the workbook
  carries neither, so a `--replace` has nothing to say about them. `holding_snapshot` is there
  too, being history nothing could regenerate. `balance_snapshot` is not: it is in
  `IMPORTED_TABLES` although the import never writes it, because every figure in it was read off
  the ledger the replace throws away, and `mm import` re-takes the snapshot once the new ledger is
  in.
- **A month's snapshot is written once it is over and never again, short of a `--replace`; today's
  is rewritten by every run.** `balance_history::take` runs before the TUI opens and after it
  closes, and after a full `mm import`, on whatever database `--db` names — and **not at all under
  `--today`**: `take` writes the month it is handed as the current one, so a pretended date would
  rewrite a month already over, fund history included, or record one not yet reached. The Retirement
  screen still draws under `--today`, reading the stored months before it and its own month live.
  A month is a `calc::Month`, which cannot name any day but the first; the schema's `CHECK` is the
  backstop under it. A past ledger month with no figure is
  recovered from the ledger, a past month with one keeps it whatever the ledger has become since,
  and a fund month is only ever recorded, since a holding carries no date to recover one from. A
  ledger month's figure is its balance on the month's last day, every row dated inside the month
  counted — deliberately not the Overview's Month-End, which is quoted on the first of the next
  month and so would count that first toward the month before. **The writers must not touch an unchanged row**: the report's
  quit gate reads `Db::wrote_rows`, and a snapshot that re-stored the same figure would make every
  run look like one that edited something.
- **`holding.sort` is the order the holdings were entered in, and the Funds screen binds no key
  that changes it.** A fund's place in a list is not an arrangement worth making — what a reader
  wants from that screen is the summary above it and the search across it — so unlike `account`
  and `goal` there is no `reorder` here and nothing ever renumbers the column. That makes the two
  writers the whole of its story, and both owe an append: `holding::insert` places a new row past
  what its account already holds, and `holding::update` does the same for one moved *into* an
  account, since a `sort` carried across from the account it left names a place among rows it has
  never been beside and leaves the destination holding that value twice. A holding staying put
  keeps its place. Adding a move key means adding the renumbering with it — `db::renumber_sort` is
  what `account` and `goal` reach for — and not before.
- **A ticker is uppercased once, where it is typed.** It is a key in three places and not one of
  them folds case: `holding`'s `UNIQUE (account_id, ticker)`, `db::holding`'s `insert` and `update`
  duplicate guards, and `fund_mix`'s `PRIMARY KEY (ticker, asset_class)`, which is looked up by the
  string a holding carries. So `usm` and `USM` would be two holdings in one account, two entries in
  `holding::tickers`, and two independent compositions — a mix fetched under one spelling never
  reaching a holding typed in the other. It is the failure `account::by_code` folds case against,
  answered the other way round: a ticker is normalised once, where it is typed, so the three keys
  agree by construction. `tui::fund::HoldingForm::commit` is where the form does it, and
  `mm mixes --ticker` is the other — the one route that refreshes a composition without reading
  `holding` first, so it has nothing already normalised to read. Any further writer owes the same
  before it calls `holding::insert`, `holding::update` or `mix::refresh`.
- **`Unclassified` is a class, not a gap.** A holding the classifier cannot place is stored under
  it rather than folded into a neighbour — the stance `transfer::resolve` takes toward a dangling
  key, and `classify` is where it is argued. **What a filing itself fails to place goes there too,
  and the same function decides which of the two a gap is.** A total inside `classify`'s own
  conversion rounding is dust and lands on the largest slice, where a point either way is
  invisible; a wider one came from the filing — an N-PORT footing to 99.3% is ordinary — and is
  `Unclassified`, positive where the filing under-reports and negative where it over-foots.
  `allocation::apportion` answers a `fund_mix` row the same way for the row no refresh wrote, the
  table constraining no footing of its own, so the summary foots *and* keeps what it could not
  place in a labelled bucket.
  **What it does not get is a row of its own.** `allocation::Class::Other` is the row, and it
  carries cash and the residual together: two rows about what the age rule is not asking about is
  a third of the panel spent saying nothing, and the residual is a rounding artefact far more
  often than a real miss. The cost is real and is the owner's decision — a fund the classifier
  silently misreads now reaches the summary inside `Other` rather than under a name that says
  what went wrong. What still surfaces is the arithmetic: `Other` states a negative share when a
  mix over-foots, and `Allocation::coverage` goes on naming the holdings no filing was fetched
  for at all.
- **Every class keeps its zero, the residual included.** `slices` carries one entry per
  `AssetClass` whatever the portfolio holds, because the six are the vocabulary the targets and
  the bar are stated in. The residual used to be dropped when it was nothing, the way the two
  Planning transfer footers are; it is not, now that `Other` draws it beside the cash and the row
  exists whatever it holds.
- **The look-through is drawn as four classes, not six, and the two mediums read one list.**
  `allocation::Class` is that list — the two equities, `Bonds`, and `Other` — and it owns each
  one's label, the `AssetClass`es behind it, its place in `palette::CLASSES`, and whether the age
  rule targets it. The summary's rows and every bar's segments are spellings of it, so a segment
  and the row above it are one statement; before it they were two lists, and the bar split a bond
  number the row beside it could not. `AssetClass` keeps all six variants, `fund_mix` still stores
  the bond split and `mix::classify` still finds it — what collapses is the drawing.
  **`Class::ALL`'s order and `palette::CLASSES`' order are one statement too**, the colors being
  reached by `Class::index`. Reordering the enum without reordering the array repaints every
  segment rather than moving it, which is the one thing an index-keyed table can get wrong — and
  what keeps it safe is that nothing *stores* a class as a number, so the two move together in one
  commit or not at all.
- **The Δ is `actual - target`, so its sign is a direction on the portfolio rather than a
  correction to it.** A class held past what the age rule asks is a positive number; one held
  under it is negative, which is the shortfall both sinks spell in `palette::NEGATIVE`.
  Subtracted the other way the figure reads as what would have to be moved, and it paints red
  exactly the classes a reader is already over on. `allocation::SummaryRow::delta` is the one
  place it is computed; the Funds screen and the report's Funds tab both draw that field and
  neither re-derives it.
- **The summary is one grid, rounded once, read two ways.** `apportion` apportions over class ×
  tax treatment in a single largest-remainder pass, so a class's three tax columns foot to its
  `Actual` and a treatment's four classes foot to what that treatment holds. Rounding the two
  summaries separately would have each foot on its own and disagree with the other by the point
  one of them rounded differently, which is the one thing a table read in both directions cannot
  afford. A holding whose account states no treatment is in the classes and in no column, so the
  columns visibly sum short rather than landing somewhere the database never said; the schema's
  paired `CHECK` is what makes that unreachable through the app.
- **A fund's name is fetched, not typed, and is the fund's own rather than its trust's.** It is
  `genInfo/seriesName` out of the same filing the composition comes from, stored on `fund_mix`
  beside `report_date` and drawn as the Funds screen's `Fund` column. `Option` throughout: a
  filing carrying none still yields a usable composition, and a mix written before the column
  existed reads the same way until the next `g`. It names a *series*, so two share classes of one
  fund carry one name and the ticker is what tells them apart — which is why the ticker stays the
  row's identity and the column that is never truncated. `src/mix/AGENTS.md` is where the choice
  of element is argued, and `fund_label::short` is how it is drawn — a trailing `Fund` is dropped,
  being the word the column is already headed with; a filer who shouts is title-cased and a filer
  who cased their own name is left alone; and what is stored is untouched by either rule. **No rule drops the issuer from the front of it**, which is what would let that
  column be narrow: the words that do the dropping are the fund families the owner holds, which
  are brokerages, and no institution they hold may be named here. The screen is sized for the
  whole name instead.
- **The `Investment` line is split across the chosen account's funds, judged against the whole
  portfolio.** `allocation::recommend` is the one place the split is made, and where how it is
  scored, what it reserves first and why no slice falls under `MIN_PURCHASE_DOLLARS` are argued.
  It is drawn on the Funds screen and deliberately not on the report's Funds tab: the report is
  read, not acted on, and the recommendation exists for the moment a payday's transfers are made.
  Which account is chosen is `key::INVESTMENT_ACCOUNT`, set as the investment account's `Default`
  on the Accounts screen — not `Line::Investment`'s destination key, which names the *cash*
  account the money lands in, or nothing when it leaves as a withdrawal. Like
  `default_source::Source`, nothing is spent on the answer, so a stale id reads as unset, and
  `mm import` carries the key across a `--replace` beside those two. The amount is quoted at the
  ad-hoc date for the reason `plan::compute_from_db` takes it, so a scrub moves it. `i` on Funds
  overrides the amount for the session without writing it, and that override is divided even
  where the waterfall puts nothing on the line, so long as the account is chosen.
- **A fund with no `fund_mix` row has never been fetched, which is not the same as holding
  nothing.** `tui::fund::Row::stock_percent` and `Row::as_of` are `Option` for that reason, and
  both sinks draw their own "nothing here" rather than a zero — a fund genuinely reported to hold
  no stock is `Some(BasisPoints::ZERO)`. Such a holding is outside the look-through's denominator
  entirely, because folding it in would leave every class short by the same unnamed fraction, which
  reads as an allocation rather than as a gap; what it costs the summary is `Allocation::coverage`,
  drawn beside it. The remedy is one keystroke away: `G` is pressed from the screen that says so.
- **A refresh is atomic across every ticker but tolerant of any one of them.** `mix::refresh`
  fetches and classifies every ticker first, sequentially and with no transaction open at all, and
  only then opens the one that writes them — a SQLite write lock spanning a batch of blocking HTTP
  requests would serialize against nothing here and cost something. A ticker whose *fetch* failed
  is collected into `Refreshed::failed` rather than propagated, so one throttled fund cannot
  discard nine good results and its previous mix stands untouched; a *write* failure is a database
  problem and rolls the whole refresh back. Both halves are `mix::fetch_and_write`'s to derive.
- **The pay cadence is one setting, and the days between paydays are derived from it.**
  `key::PAY_PERIODS_PER_YEAR` is the count; `calc::period_days` divides a year of whole weeks
  (`52 × 7`) by it, clamped at both ends, and that is what `calc::per_paycheck` counts a deadline's
  runway in when no paycheck is on record. Weeks rather than the calendar's 365 days because a pay cadence counts in weeks — `364`
  divides exactly by every whole-week cadence, and the 365th day belongs to no pay period. The workbook states the
  cadence twice — `Constants!G2` and `Constants!H2` — and only `G2` is imported, because two cells
  for one fact can disagree: `26` beside `15` is a pay cadence nobody works, and it would have every
  goal's `$/Pay` divided by one cadence while every annual cost was spread over the other.
  `tests/import_constants.rs` still asserts the derivation against `H2`, which is what would catch a
  workbook where the pair has come apart.
- **Nothing holds the pay cadence across a reload.** It is editable on the Planning screen —
  `Target::PeriodsPerYear` — and that commit calls `App::reload`, so a copy taken at startup is a
  screen quoting a cadence the rest of the app has moved off. `App::periods_per_year` reads it, and
  the two screens that divide by it take it as an argument per reload rather than as a field:
  `savings::Savings::set_goals` beside its goals, `recurring_goal::RecurringGoals::set_entries`
  beside its tax rate, exactly as that rate already arrived. Both writers are pinned by an
  `editing_the_pay_period_count_moves_…` test. What `set_goals` takes is `calc::Paydays`, through
  `App::paydays`, since `$/Pay` counts the paycheck's own dates when one is flagged — see below.
- **`$/Pay` counts the paychecks not yet allocated, not the days to the deadline.** With a
  recurring transaction marked `is_paycheck`, `recurring_txn::paydays` hands `calc::per_paycheck`
  that rule's schedule, and the runway is the paychecks landing from the first one no `Paycheck`
  batch has claimed through the goal date, both ends counted. A batch claims the paycheck its date
  is nearest, so a payday allocated the Monday after the paycheck landed, or on its eve, or dated
  for when the transfers land, all retire the paycheck they were for — and a paycheck that landed
  unallocated goes on counting until one does — or until the next paycheck lands, since only the
  last paycheck to land can be owed that way. A paycheck skipped outright is given up on then, and a
  database with no payday batch at all counts one, not every paycheck since the anchor.
  `Paydays::scheduled` is where the claiming is argued. With nothing flagged it is
  `Paydays::Cadence`, the workbook's own lambda, which is what a freshly imported database reads
  and so what the workbook oracle still asserts. The horizon is ignored for `next_paycheck`'s
  reason.
- **The Planning waterfall is one ordered list, read twice.** `plan_rows::rows` is the sequence —
  which blocks there are, what they are headed, what each row is called, and which of them the two
  footers sit under. `tui::planning::view::build` maps it into a terminal `Row` and `report::html::planning`
  into a payload row, and neither may add, drop, rename or reorder one: what a sink adds is only what its
  own medium has, which is a cursor, a tint and an editor for the screen and a class for the page.
  The two were hand-transcriptions of each other until they read one list, and they had already come
  to disagree about which blocks are headed at all — the same duplication `transfer::unmet_asks`
  exists to prevent for the figure drawn *into* those rows.
  - **`Row::depth` is the one thing the two mediums genuinely spell differently**, which is why it
    is a number: the screen spends two spaces a level and the page spends it as an indent its
    script sets per row, and neither spelling belongs in a list both of them read. Each medium
    keeps indenting for as long as the number goes, since a page that collapsed every level past
    the first onto one indent would draw flat a row the screen draws nested.
  - **The Destinations block is the screen's alone**, and is appended after the shared list rather
    than carried in it: a destination is a thing the owner *changes*, and the page has no way to
    offer that.
- **The transfers never total more than the excess.** `lines.total() <= excess_used` is the one
  rule the whole waterfall answers to, and the two lines that could break it are the fixed biweekly
  bills — `current_housing` and `bills` — which do not scale with the excess. Each is capped by what
  is left when it is reached, and **housing is paid first**: the waterfall is an ordered priority
  list and `Mortgage + HOA` is the payment least able to wait. What a line lost to that cap is
  `Plan::shortfall`, one `Cents` per line, which the screen and the report each draw as a `Δ` in the
  cut line's own extra cell — and, where that line leaves as a withdrawal instead, in neither, since
  a withdrawal's line is one line under a head repeating its own figure and both sinks draw it
  plain. So the transfers block foots with a `Shortfall` row carrying the whole total, drawn outside
  the `match` a failure empties: the payday the figure exists for is the one where the fixed bills
  took everything, which is also the payday `transfer::plan` finds nothing to move on, with not a
  line in the block to hang a `Δ` off. There is no checksum: it reported exactly the condition the
  caps now prevent, and a figure provably zero for every input is not a check.
- **The Biweekly Expenses figure reads the waterfall and nothing reads it back.** It is the owner's
  own reckoning of what a pay period has to carry: a sum over what they have marked, drawn on the
  Planning screen and the report's Planning tab as one line — `Expenses`, standing at the depth a
  heading would since there is nothing beneath it to head — with the year it comes to beside it. It
  moves no money, gates nothing, and no figure above it moves when a mark does: the waterfall does
  not know it exists, which is what makes marking a constant safe to do while reading one.
  - **It sits under the transfers, above every block it counts.** Both are answers rather than
    working, and the blocks below are what produced them — an owner who wants to know what a pay
    period costs should not have to read the whole waterfall to reach the figure, even though every
    input it counts is down there.
  - **A bill carries its mark as a column and a constant carries it as a key**, because a bill has a
    row of its own and a constant has none. `bill.counts_as_expense` is the first, and
    `bill::set_counts_as_expense` is its one writer for the reason `goal::set_favorite` is its
    column's: the bill form has no box for it, so `e` would clear a mark the owner never touched.
    The second is `plan_rows::Target::counts_as_expense_key`, which owns both the key and the
    per-period figure the constant contributes — the `gate::Gate` construction, so no call site ever
    pairs them, and `Target::COUNTABLE_AS_EXPENSE` is the list `plan::expense_constants` walks.
    `f` on Planning presses both.
  - **Each side reaches a per-paycheck figure before being added.** A bill is stored by the month
    and counts as its biweekly column; the Cap and the Goals Floor are already per paycheck; Mom &
    Dad is stored as a year's commitment, so counting what is stored would put a year of it into
    every pay period. What no constant contributes is a percentage, or Target, Buffer and the
    pinned excess — a share is a shape rather than a sum, and those three are cash to hold rather
    than money that leaves.
  - **A key set to `false` is not a mark, and reads exactly as an unset one.** A reader taking any
    stored value for a mark would go on counting a constant the owner had turned off.
  - **`--replace` takes the whole reckoning at once.** `bill` and `setting` are both in
    `IMPORTED_TABLES`, so an import that replaces the bills clears the three keys with them rather
    than leaving half a figure standing. Nothing can re-attach the bills' marks afterwards: bill
    labels are no more a key than goal names are.
  - **It rounds up to a whole hundred, and the year is the *rounded* figure annualized.** A plan
    rather than a measurement: a pay period budgeted short is the failure worth avoiding, and
    nobody budgets to the dollar, so `Cents::ceil_to_hundred_dollars` is the rounding and `up` is
    the direction. The year follows the rounded figure rather than rounding the raw sum a second
    time, because the two sit on one line and a reader who multiplies the first by the pay cadence
    has to land on the second. `plan_rows::counted_biweekly` is the sum before any of that, which
    is what the arithmetic is asserted against.
  - **The line is drawn only when something is marked**, the way the two transfer footers are. A
    figure nobody has chosen the inputs to is not a figure, and a row reading zero on every
    unconfigured database is a row nobody reads.
- **The Planning percentages are `BasisPoints`, not `Percent`**, so a split can be `10.5 / 20.5 / 69`.
  `tui::form::parse_percent` is the one place one is typed, and both sinks draw it through
  `BasisPoints::exact_percent`, which is also what `e` prefills.
- **The three discretionary splits live in `split_profile`, not `setting`, and the active row is
  the whole of what the waterfall divides by.** The owner keeps several named sets — one while a
  401k is being funded, one once it is maxed — and switches between them on the Planning screen.
  The table is in `PRESERVED_TABLES` because the sheet carries one unnamed set: an import writes
  `F25:F27` into the *active* profile (`import::splits`) and leaves the rest alone. Exactly one row
  is active — the schema's partial index holds at most one, and `split_profile::{set_active,
  delete}` never leave none, which is why a missing active row is a corrupt database rather than
  an unconfigured one and the waterfall has no default to fall back on. Migration arm 23 seeded
  the first row, `Default`, out of the three settings it then deleted.
- **The three discretionary splits are bounded as a set and one at a time, at both writers.** Goals
  takes `100 − (fh + rt + inv)`, so a set over 100 leaves it nothing and sends every discretionary
  dollar elsewhere. `tui::planning::write_split` refuses one percentage at a time — the shape the
  form writes, where `parse_percent` has already refused anything outside `0..=100` — and
  `plan::check_shares` refuses both, the shape an import writes, because `import::cell::as_rate_bp`
  reads whatever the sheet carries and does not clamp. Both exist because both are writers, and the
  per-field half is what makes the set half mean anything: `150 / -60 / 5` totals 95, and
  `BasisPoints::of` hands that negative to a line unclamped — a real transfer instruction moving money
  the wrong way, since `transfer::plan` skips a line at zero and nothing reads its sign.
  `calc::planning` clamps each share against what the ones above it left,
  but that is a backstop for a database written before those rules, and it is deliberately silent:
  the state cannot be reached through the app, so there is nothing for a screen to report.
- **`lines.goals` in the waterfall is a plug**, clamped at zero. It is `excess_used` minus every
  other floored line, so it absorbs all the flooring and the totals reconcile exactly. The clamp is
  a formality now that every claim above it is capped, and it stays because a negative allocation to
  a savings goal is not a thing whatever the arithmetic says.
- **The plug's set and the plug's division are two separate questions, answered in two places.**
  `transfer::spread_goals` is the set: the goals no line claims that are *still short*. A goal
  sitting at its target needs nothing, so it is offered nothing — and, because the same set decides
  *where* the plug lands, it does not pull the spread into its container either. That second half is
  not an optimisation: a met goal alone in a second container used to make the plug ambiguous over
  money it could never have received, which is what a line switched to a withdrawal leaves behind.
  When *nothing* is short the set is all of them rather than none, so the plug still has a container;
  their asks are then all zero and the money ends up unallocated, which is the right answer when
  everything is funded.
  - **The set is not `unclaimed_goals`, and the two must not be collapsed.** A met goal is still a
    perfectly good destination for a line, and the destination chooser, which offers every open
    goal, keeps offering it.
  - The reading reaching the set differs by caller — `plan` refuses a dangling key, `wiring` has to
    report one and draw the screen anyway — so it arrives as a `Reading` and `shares_of` takes an
    already-filtered set rather than reaching for the database itself.
- **A payday prefills what each goal asks, and leaves the rest unallocated on purpose.** The ask is
  `savings::paycheck_ask` — the same figure the Savings screen shows in `$/Pay`, which is the whole
  reason it is a function rather than an unpacking each caller repeats — and `calc::fit` is what
  puts the asks against the money there is. Both say at their own definitions why a remainder is
  left over and why the weighting is the ask rather than the raw shortfall.
  - **Only the plug is priced this way.** A line that names a goal hands it the waterfall's own
    figure — Bills hands "Bill Payments" the whole of `lines.bills` — and a per-paycheck ask must
    never overwrite an amount computed for that goal specifically.
  - **The plug's set and its pricing come off one read, `transfer::spread_asks`**, so the figure the
    Planning screen measures the Goals line against and the asks `calc::fit` is about to divide
    cannot be answers to two different questions about which goals. That is what `Asks` is: the type
    that read returns and the only thing `plan` accepts, because the refusals a dangling key and a
    rateless taxed goal earn are made where the set is read, and a set assembled any other way would
    place a payday in a container nothing had validated.
  - **`transfer::unmet_asks` is the one place a payday is called under-funded**, drawn as an
    `Unmet Asks` row footing the transfers block on the Planning screen and as a payload row by
    `report::html::planning`. **Both sinks read the asks themselves and never chain them to
    `transfer::plan`**: that call is what a payday with every line at zero *fails*, so asks read
    through it would be zero exactly where the row exists to be drawn. A failure of the asks' own
    read is omitted rather than propagated — it would take a whole screen down over a figure beside
    the plan rather than in it.
  - **Two lines may name one goal, and the prefill adds rather than replaces.** The destination
    chooser offers every open goal, claimed or not, and `transfer::plan` merges two lines sharing a
    destination into one transfer. `tui::app::add_share` merges them the same way, because
    `Worksheet::set_lines` resolves its one-per-goal lines by the first match — a second entry under
    the same id would be dropped, leaving the sheet short by an amount the owner cannot tell from
    the remainder the line above leaves on purpose.
- **The duplicate-payday warning scans a window, because the date it is checked against is
  editable.** `t` looks `DUPLICATE_SCAN_DAYS` business days either side of the two-business-day
  default, through `transfer::already_written` — which takes a set of dates and reports the ones
  that clash, since they are days the form is not showing. Checking the default alone checks the
  one date the case it exists for moves off: a first run dated wrongly, and a second stepped onto
  the day that one landed. Two days reaches that day and still cannot reach the previous payday,
  ten business days back. It stays a warning rather than a block — these are ordinary ledger rows
  and a corrected re-run is a real case — and it is computed once, when the modal opens, so a date
  stepped clean outside the window is written unwarned.
- **An unset destination key and a dangling one mean opposite things, and must never be
  conflated.** `plan_line::Line::destination` and `gate::Gate::key` both resolve through `setting`,
  and for a destination key "unset" is a real, supported state: the money leaves the tracked system
  as a withdrawal, same as an owner who has not yet opened a Retirement account. A key pointing at a
  goal or account that no longer exists is a corrupt database instead, and `transfer::plan` reports
  it as a loud error naming the key — never as a silently reinterpreted withdrawal, which would move
  real money to the wrong place on the strength of a stale row. The Planning screen has to *show*
  both, so `transfer::wiring` is the same rules read rather than enforced: it reports a dangling key
  as `Landing::Dangling` instead of refusing, because a screen cannot decline to draw itself the way
  `plan` declines to move money. Both read `transfer::resolve`, which is where the three states are
  told apart; what each does with the dangling one is all that differs, which is what makes "the
  same rules" a property of there being one reader rather than a promise two of them keep. What the
  two states mean does not change — the block renders the unset one as the withdrawal it is, in no
  color at all, and the dangling one in the red it shares with a plan that cannot run.
- **An unset destination offers no goal by name.** Unset is a withdrawal the owner may well have
  chosen — Future Housing paying principal outside the tracked system — so the Destinations block
  draws it plain and the chooser opens on the withdrawal. A line's goal-name substring is read at
  import and nowhere else, which keeps name matching confined there.
- **`Line::FutureHousing`'s key is the down-payment/mortgage switch, and its stored string still says
  `down_payment` on purpose.** Set, the line's money lands in the bucket-block goal it names — a down
  payment. Unset, it leaves as a withdrawal — a mortgage payment made outside the tracked system. It
  is the key an existing database already holds that goal's id under, so renaming the stored string
  would silently disconnect every such database from the goal it names.
- **`Line::label` and a line's goal-name substring are different strings on purpose.** The label is
  what the screens show; the substring is what the sheet's goal name must contain at import. `Bills`
  is the screen label for the line that funds "Bill Payments" — matching substring to label would
  make the substring unreadable as a label and the label too broad to match safely.
- **Import is not additive.** `import_all` refuses to run against a database already holding
  transactions or goals; `--replace` clears the imported tables first. The whole import runs in one
  SQL transaction.
- **`--replace` clears every table whose rows the old ledger or workbook produced, and keeps the
  rest.** `IMPORTED_TABLES` is the clear list and `PRESERVED_TABLES` names the exceptions;
  between them they must cover every table the schema creates — baseline and chain alike — which
  is what `every_table_the_schema_creates_is_either_cleared_or_deliberately_kept` holds up. `account` is
  kept because its naming, banding and ordering are the owner's. `recurring_txn` is kept because
  the only reason it was ever cleared was that its `NOT NULL REFERENCES account(id)` pointed at
  rows the replace rebuilt — with those rows surviving, so do the rules, and the `txn` rows they
  own come back out of the workbook for `g` to adopt. Losing the paycheck flag would revert
  Paycheck-Eve to today and move the Planning waterfall's excess, so keeping it is the point
  rather than a side effect.
- **`mm --demo` replaces absolute figures and owner-entered text, and nothing else.** Every
  absolute dollar figure draws with another figure's digits, keyed on a per-run salt so one amount
  reads the same everywhere; every account name and code, goal name, goal note, recurring-goal name,
  bill label, split profile name, gate name, fund ticker, fund name and transaction description draws as a same-length pronounceable pseudoword,
  keyed the same way so one word reads the same all run. Percentages, dates, counts, the app's own vocabulary, and every match key are
  untouched: a percentage is a shape rather than a sum, a scrambled date is not a date, and a count
  over a list of rows the reader can see would read as a fault. It is display-only and installed
  once, before the first frame, so nothing it touches can reach a write: what is typed into a form
  still parses, every buffer keeps its real text, and the status line that reports a write reports
  a masked figure over a real row. `mm import`, `mm mixes` and `mm backup` do not take the flag,
  because none of them prints a figure. It compiles only under the non-default `demo` Cargo
  feature, so a default build has no `--demo` flag and none of the code behind it. The rules for reaching the
  mask — and the one place a caller has to say whether its figure is money — are in
  `src/tui/AGENTS.md`.
- **The quit path skips a page the day already has.** `finance-utils`' `report::is_due` rewrites
  only when this run wrote a row -- `db::Db::wrote_rows`, over SQLite's own counter -- or when the report directory
  holds no page whose mtime falls on the day this run is quoting. Both halves are proxies with a
  blind spot, and both are set out on `is_due`. `mm report` is not gated, for the reason an unset
  `[report]` section does not stop it either.
- **Sign conventions differ per ledger.** Cash rows are signed naturally (positive is inflow); credit
  rows are signed as debt (positive is a charge). Balances are always `SUM(cents) WHERE date <= X`,
  with future-dated rows pre-entered — that is what makes projection and to-date the same query.
- **User-editable settings reach divisors, and the clamp lives with the divide.** `div_ceil` rejects
  a non-positive divisor as an error rather than a `debug_assert!`, and each function that divides by
  `periods_per_year` clamps its own denominator with `.max(1)` — `calc::biweekly`, `period_days`,
  `per_paycheck_over_years`, `calc::planning::compute` — so a nonsense setting cannot take down a
  whole screen. A caller does not clamp again on the way in: a second clamp in front of one of those
  is a protection that cannot fire, and it reads as though the one behind it were not there. Don't
  reintroduce a bare divide.
- **A goal ends; it never becomes its successor.** `goal::move_value` is both endings — abandon
  (`to: None`, value back to unallocated) and close out (`to: Some(id)`, value to another goal in
  the **same container**) — and it closes the goal itself, in one transaction. The next round of a
  recurring goal is created from the `recurring_goal` table. Crossing containers is refused: no cash moved between
  the accounts, so allowing it would break both reconciliations at once.
  - **`goal::transfer_value` is the same move without the ending**, and `t` on Savings is where it
    is pressed: a typed amount rather than the whole balance, and both goals still open afterwards.
    The two share their refusals — `open_source` and `open_destination` — so where value may land is
    one rule read twice rather than two that can drift. What it does *not* share is the batch: a
    transfer's two rows are one `BatchKind::Adhoc` batch, so `U` reverses it whole, while an ending
    is deliberately no batch because an undo could not reopen the goal it closed. Returning part of
    a goal's value to unallocated has no key of its own: that is `a` with a negative amount, and a
    second spelling of it on the transfer form would be a second spelling of an ending.
  - **`Lower target` on that form is money spent towards the source goal, and it lowers the base
    in the same write.** `crate::goal::transfer_value` prices the reduction through
    `goal::spent_base` — the amount itself, or a taxed goal's pre-tax part floored to a whole
    dollar, since a target is `calc::tax` of the base and no base taxes to an arbitrary figure —
    and `db::goal::transfer_value` writes it, past zero if the spend outran the target. The base is
    a column rather than a row in the batch, so the batch records what it took in
    `batch.lowered_goal_id`/`lowered_base_cents`, and `delete_batch` adds it back: without that,
    `U` would return the money under a target that stayed lowered.
- **A goal's target is derived, never stored, and the derived figure is the target everywhere.**
  `goal::target` turns `base_cents`, `taxed` and `floating` into a figure on every read, and that
  figure is what the shortfall behind a Planning gate, the percentage complete, `$/Pay`, the payday
  plug's "still short" and Savings' overdue mark are all computed against. Which branch is taken in
  what order, why a taxed goal with no rate on record is an error, and why the base is shown as
  itself in only the two forms that edit it are `src/goal.rs`'s to say.
  - **A floating goal is short by nothing at every balance**, so a Planning gate behind one never
    opens, `transfer::spread_goals` never offers it a penny of the plug, `$/Pay` is blank and it is
    never overdue. Nothing downstream knows the flag exists; the one reader that names it is
    `savings::rows`, which states `100%` rather than dividing `current` by itself. The base and the
    `taxed` flag beside it are kept rather than cleared, so turning the flag off restores the goal
    the owner was funding towards.
  - **Both writers refuse to *create* a taxed goal with no rate on record**, in the same sentence
    the read side refuses with — `goal::NO_TAX_RATE`, from the goal form's commit and from the
    recurring-goal picker, which hands the flag across rather than computing anything and so has to
    ask before `insert_all` runs.
  - **That refusal binds every path that *spends* a target, and no path that only *draws* one**, and
    which one a caller gets is the `Reading` it passes. Strict: `transfer::plan` through
    `spread_goals`, both worksheet prefills, and `progress` behind every Planning gate. Tolerant:
    the Savings screen, `wiring`, and the report. `src/reading.rs` is where the split is argued.
- **A container's goals are two blocks, and `goal.sort` orders only the first.** Undated goals lead,
  in `sort` order; dated goals follow, soonest first. The halves are arranged by different things — a
  deadline decides a goal's place for it, a goal without one is placed by hand — so `goal::list` and
  `goal::all_with_balances` say it once as an `ORDER BY` and every screen reading them agrees.
  Among dated goals `sort` survives only as a tiebreak between two falling on the same day, which is
  what stops an arrangement made in the undated block from reordering a deadline; a dated goal keeps
  whatever `sort` it carries, and that is what it falls back on if the date is ever cleared.
  `goal::reorder` is the block's one writer, and refuses a dated goal rather than renumbering
  around it. What it shares with `account::reorder` is `db::renumber_sort`: each decides which rows
  form its block and what it refuses, and the move itself — a position rather than a raw `sort`,
  clamped past the end — is stated once there.
- **`goal.favorite`, `goal.floating` and `goal.note` are the owner's, and a `--replace` takes all
  three away.** None is a fact the sheet carries and none is written by any import. `f` on Savings
  toggles the first, and `goal::set_favorite` is that column's one writer — not a field on
  `GoalEdit`, for the reason `recurring_txn::set_paycheck` is not one on `update`: the goal form has
  no field for it, so an edit that wrote the whole row would clear a mark the owner never touched.
  `floating` and `note` *are* fields on that form, and so are on `GoalEdit`, which is the whole
  difference between them and the favorite. The comparison worth drawing is `account.color`, which is
  also the owner's and also absent from the sheet — but `account` is in `PRESERVED_TABLES` and `goal`
  is not, so a `--replace` keeps a color and loses all three of these along with the goals
  themselves. Nothing can fix that: goal names are not unique, so there is no key to re-attach any of
  them by.
  - **What the loss costs is not the same for the three.** A favorite is a highlight and nothing
    else — it moves no money, gates nothing, and changes no figure on any screen, so losing one
    costs a keystroke. A lost `floating` flag leaves the goal funded towards whatever base the
    sheet carries, which puts it back in the payday plug's set and back behind every Planning gate
    it sits under, so it is worth re-setting after a `--replace` rather than re-noticing a payday
    later. A lost note moves nothing either, but unlike a favorite it cannot be retyped from what
    is on screen: it is the only thing in the database nothing else records.
  - **Nothing downstream reads the note.** It is drawn on the goal form that writes it and above the
    rows in that goal's history, on the screen and in the report's Savings tab alike, and nowhere
    else — not on a Savings row. One
    number bounds it, `crate::goal::NOTE_LIMIT`, because the form that refuses an over-long note and
    the modal that draws one on a single line have to agree about what fits. **The form is what
    bounds it**, being the narrower of the two and having no horizontal scrolling: a longer limit
    would let the owner type past the right edge of a field the commit then accepts. The derivation
    is on the constant — including the column the caret spends past the last character, which is why
    the figure is odd — and `a_note_at_the_limit_is_drawn_whole_on_the_form` is what ties the number
    to the width. That test focuses the Note field, because the caret is only drawn on the line that
    has focus and an unfocused one would pass at any limit a column too wide.
- **A card payment out of the Bill Payments goal's container spends from that goal.** `p` on a
  ledger writes through `transfer::pay_card`, which deducts the payment from `Line::Bills`' goal
  in the same transaction when the `From` account holds it, noted `<card name> Payment`. `t` never
  does, even to a card. The deduction is no batch, so `U` cannot strip it from a payment that
  stands; why, and why a dangling key refuses the payment, are on `pay_card`.
  The form opens dated a month after that card's last payment, rolled off a weekend
  (`transfer::next_payments`), rather than on today; a payment is found by its two legs, not its
  description, which `txn::last_payments` says why.
- **One worksheet commit is one `batch`.** `goal::insert_allocations` opens the batch itself, so a
  fumbled payday is one `delete_batch` rather than dozens of deletions. `U` undoes the most recent
  batch by insert order and **never an `Import` batch** — that one holds every opening balance in the
  database. A worksheet is scoped to one container: payday runs it twice.
  **Every row it writes carries `BatchKind::note` as its description**, because a batch knows its
  kind and an allocation does not: the history modal shows a note, so a payday row with none reads
  as the same em dash as a row nobody said anything about. `as_str` is the token the column holds
  and `note` is the sentence a person reads — they may coincide, as `paycheck` does, but no two
  kinds may share a note, and `import` writes its rows through the same constant rather than a
  literal of its own.
- **An allocation is editable whatever wrote it, and a history is scoped to one goal.**
  `goal::allocations`, `update_allocation` and `delete_allocation` are the only readers and writers
  of a *single* `allocation` row in the crate, the first read by the history modal and by the
  report's Savings tab alike; everything else wants the sum. **A row never leaves
  the goal it was written against**: re-pointing one across containers would move a goal's value
  with no cash moved between the accounts, the boundary `goal::move_value` already refuses to
  cross, so the form offers no field that could. What the modal over those rows does with them is
  `src/tui/AGENTS.md`'s.
- **The interest prefill is a property of the account, not a setting.** `account.interest_policy` is
  `pro_rata` or `manual` (which is also what `NULL` reads as), because a per-container setting key
  cannot be a `Key<T>` constant. It is set on the Accounts screen and no import ever writes it: which
  of the two a container wants is a judgment about that account, not a fact the sheet
  carries. `manual` prefills from the container's previous `Interest` batch, rescaled
  through `pro_rata`, and falls back to `pro_rata` when there is none. **The policy decides how the
  total is divided, never who it is divided among**: `goal.interest_eligible` is the membership, and
  `tui::worksheet::interest_prefill` filters the previous batch to it before that batch can weight
  anything. Without that filter the flag would be inert on exactly the container whose prefill is a
  copy — a goal made ineligible would keep drawing last month's share.
- **Regeneration is release, skip, adopt, insert — in that order**, and it runs forward of today
  only, so history is never rewritten. Releasing a correction the schedule no longer produces is
  bounded to `[today, horizon]` as well, or shrinking the horizon would sweep up rows beyond it as a
  side effect. Adoption is what makes `g` idempotent from the first press against an imported
  database, which already holds every future occurrence; an adopted row whose amount differs is
  flagged `edited`, so the next run never takes it back. `regenerate_within` is where the release
  and the skip say what goes wrong without them.
  **What this does not do:** a moved correction plus the regenerated occurrence is still four rows
  where the schedule says three. Ownership is coherent and the released row is an ordinary ledger
  row the owner can keep or delete, but nothing decides that a moved row *consumes* its original
  occurrence — that needs the transaction↔occurrence link recorded (a `txn.occurrence_date` column),
  which is not there.
- **An occurrence on a weekend lands on the Monday after, and the schedule does not follow it.**
  `calc::schedule` rolls each occurrence through `business_day::on_or_after` and counts every one
  from the anchor, so a monthly 10th that lands on the 12th is back on the 10th the month after.
  Both regeneration and `recurring_txn::next_paycheck` read the landed date, so Paycheck-Eve is the
  eve of the day the row is on; the horizon caps the landed date too. **A row on the weekend due
  date still accounts for its occurrence** -- adopted if unclaimed, kept if owned -- because the
  workbook and any correction made on that day put it there; `schedule::occurrences_due` carries
  both dates so `regenerate_within` can tell, and reading the landed date alone would write a
  second payment beside it.
- **A recurring transaction's horizon is `min(recurring_txn.horizon,
  max(today + RECURRING_TXN_HORIZON_MONTHS, recurring_txn.generate_through))`**, the setting clamped
  `1..=120` months — the upper end matters too, since every occurrence inside the horizon is a row
  written in one transaction. Rows pre-entered beyond it stay unclaimed and untouched, because
  regeneration only ever touches rows it owns.
- **The two dates on a recurring transaction pull opposite ways.** `horizon` is a *cap* — the row
  stops existing there. `generate_through` is a *floor*, what `x` writes: how far past the rolling
  window this one has been asked to reach, clamped by the same ten years, and spent once the window
  overtakes it. Neither can stand in for the other, which is why they are two columns.
  `recurring_txn::update` writes neither the extension nor `is_paycheck`, for the same reason: the
  form that calls it has a field for neither, so `set_generate_through` and `set_paycheck` are each
  their column's one writer. `x` asks for one date and `recurring_txn::extend_all` writes it as the
  floor of every recurring transaction whose end has not passed, in one transaction; a date the ten
  years would clamp is refused rather than clamped, and an extension never lowers a floor already
  further out.
- **A recurring transaction with `to_account_id` set is a transfer, and `cents` then means the
  magnitude moved rather than a ledger figure.** Each occurrence is two rows, one per account, both
  owned by the one rule and each signed off its own account's kind by `txn::transfer_legs` — the
  table `txn::write_transfer` signs a `t` by, so a scheduled transfer and a typed one cannot land
  opposite ways round. Ownership is therefore per `(date, account)` rather than per date:
  `regenerate_within` writes back a missing leg without doubling the one still there. The schema's
  `CHECK` holds the magnitude positive and the two accounts apart; `set_paycheck` refuses a
  transfer, since a paycheck is income arriving.
- **Deleting a recurring transaction releases its rows** (`recurring_txn_id = NULL`, `edited = 0`)
  rather than cascading. A
  delete must never move a balance.
- **At most one recurring transaction is `is_paycheck`**, enforced by
  `recurring_txn::set_paycheck` clearing every other one in the same transaction — by the write,
  not by the reader. `recurring_txn::update` deliberately does not
  touch the flag.
- **The ad-hoc projection date is derived**, by `projection::dates` through `recurring_txn::next_paycheck`,
  as the first paycheck eve **strictly after today** — so the eve is the day the column *rolls
  over*, naming the eve of the paycheck after rather than naming itself. Derived from today it
  would collapse onto To-Date for that one day, repeating the balance beside it under another name
  exactly when the runway it exists to show is shortest; the eve and the payday after it therefore
  quote the same date, and the rollover happens once per cadence rather than twice. `projection`
  asks `next_paycheck` from *tomorrow*, which is what keeps that rule in the module that already
  owns the day-before subtraction: `next_paycheck` goes on meaning the next paycheck. It falls
  back to today when nothing carries the flag. The
  Overview scrub is pure view state and persists nothing. The one `Cadence → Step` match lives in
  `src/recurring_txn.rs`: `calc` never learns that `biweekly` is a string in a column.
  - **Month-End is derived from the eve, not from today.** `Dates::new` is the one place that
    derivation lives and `Dates::with_adhoc` is how a scrub re-runs it, so the two are the same
    rule read twice rather than a screen recomputing one of them. The three columns are one
    widening horizon; pinned to today, the third names a date *before* the second the moment the
    eve crosses a month boundary — `8/28, 9/10, 9/1` — quoting a nearer balance under the name of
    the furthest column. It is the *later* of the eve and today that the column is derived from,
    since the scrub runs backwards too and an eve dragged into last month is that same inversion
    against To-Date; Month-End therefore never retreats behind the date today alone would put it
    at. `Dates::new` is the only place a `Dates` is built — the fixtures call it rather than
    writing the three fields out, so no test can pin a pairing the derivation cannot produce. The
    `*` on the Overview header stays on the ad-hoc column alone, because Month-End moving is that
    mark's consequence rather than a second scrubbed date.
- **The scrub reaches Planning, and `plan::compute_from_db` takes the ad-hoc date as an argument
  rather than re-deriving it.** `Excess (Actual)` *is* the checking balance at that date, so a
  waterfall that re-derived it would quote a different day than the Overview column the owner just
  moved. `App::adhoc` is the one scrubbed value, and all three readers take it: the Overview, the
  Planning screen, and `t`, which recomputes the plan to build its confirmation. `p` therefore pins
  the scrubbed figure — the number on the row it was pressed on — while `PINNED_AT` goes on storing
  today, since it records when the owner pinned and not which day the balance came from. Planning
  marks a scrubbed plan by naming the date in the `Excess (Actual)` extra column, the way the
  Overview marks its column header: this screen has no header to hang it off, and a screen quoting a
  hypothetical balance must say so.

## Backup

The shared invariants — `interval_days` clamped before `TimeDelta::days`, the real clock rather
than `--today`, no key prefix, the snapshot removed on both paths — are in `finance-utils`'
AGENTS.md. Read `mistermanager.tf` before changing the bucket, what it keeps, or what the backup
identity may do, since none of that is reachable from Rust. What is MisterManager's own:

- **The backup identity may only `PutObject`, and only with `If-None-Match: *`**, which the
  crate's upload sends. The key in the `mistermanager` profile is long-lived and unattended, so the
  policy is what bounds it: it can add a backup but never replace one, read one, delete one, or
  list the bucket. The bucket keeps no versions, so an overwrite would destroy a backup as surely
  as a delete. Restores are done by the owner under their own identity.
- **The bucket is this repository's own, and its name is composed rather than configured.**
  `mistermanager-<account id>-<region>-an`, built in `mistermanager.tf` from `aws_caller_identity`
  and `var.aws_region`. A name that had to be *chosen* would say where the owner's finances are
  backed up and would have to reach Terraform out of band to stay unsaid; one derived from the
  profile is safe to commit. Owning the bucket is what makes the lifecycle rules declarable at all:
  `aws_s3_bucket_lifecycle_configuration` is a whole-bucket resource, so two repositories declaring
  one would revert each other on every apply.
- **The lifecycle rules move an object to Standard-Infrequent Access at 30 days and expire it at
  365.** 30 is IA's own minimum billable duration, so an object never pays for storage it did not
  use, and nothing reads a backup on a schedule, which makes IA's retrieval charge a cost of
  restoring rather than of keeping.
- **`--db` opts out of the schedule.** The scheduled check runs after every arm but `backup`, and
  only on the default database: the state file records *when* an upload last happened, not *what*
  was uploaded, so a scratch database on the schedule would take the real one's turn and leave an
  object nothing distinguishes from a real backup. An explicit `mm backup` uploads whatever it is
  pointed at, and never opens the database first, so a mistyped `--db` is an error rather than a
  freshly seeded file uploaded as a restore point.
- **A backup is `money-<timestamp>.db.zst`**, compressed by the crate's upload; `BACKUP.stem` is
  the part before the timestamp and the crate owns the rest of the name. Restoring needs `zstd -d`,
  which the README spells out.
- **The backup state file is advisory where a `setting` key is binding.** An unreadable
  `~/.local/state/mistermanager/backup.toml` warns and reads as "never backed up", where a dangling
  `setting` key refuses. The asymmetry is in the consequence: a dangling setting key moves real
  money to the wrong place, while a corrupt state file costs one redundant upload.

## Testing conventions

Test names are full sentences describing the scenario
(`shortfall_of_an_overfunded_goal_is_zero_not_negative`, not `test_shortfall_3`). Unit tests live in
`mod tests` at the bottom of the file under test and run against in-memory SQLite
(`db::open_in_memory`); tests that need the real workbook live in `tests/`.

**A test that walks a fixture to a state uses `test_support::walk_until!`, never a bare `while`.**
The state comes first and the step meant to reach it second —
`walk_until!(form.focus == field, form.next_field())` — and after `WALK_LIMIT` steps it panics
naming both. The bound is the whole point: a step at the end of a list is a *no-op* rather than an
error, since `next_field` past the last field and `select_next` on the last row each leave the
fixture exactly where it was. So a state a regression has made unreachable never arrives, the
condition never holds, and a bare `while` spins at full speed instead of going red — a hung test
reports nothing, and its process outlives the run that abandoned it. A loop that terminates on its
own arithmetic is a different thing and stays a `while`: `calc::business_day` counts a decreasing
`left` down, and `calc::schedule` walks until the calendar runs out.
