# import — the workbook's shape

This module is the one place that knows where anything lives in `Money.xlsx`; everything downstream
sees `db` rows and `setting` keys. Being the only module naming `calamine` is what lets the whole
module sit behind the non-default `import` feature — so anything added here, its tests included, is
reachable only under `--features import`.

The whole import runs inside one SQL transaction opened by `import_all`, in dependency order:
`Constants` → `Planning` → the ledgers → `Savings`. A failure partway leaves the database exactly as
it was. Nothing here may call `Db::transaction` again; it is not reentrant.

**`import_all` stops after the accounts when the `Savings` block mapping is unset** — the blocks
carry no account code, so which account each belongs to is the owner's to say on the Accounts screen.
The root `AGENTS.md` sets out the two-step and why a dangling key is a loud error. The mapping is read
**before** `clear_imported_data` and written back after, because `setting` is cleared by a
`--replace` and the accounts it names are not. A `Constants`-only pass writes no transaction or goal,
so `has_imported_data` stays false and the second pass needs no flag.

## Sheet map

The code reaches cells by zero-based index (`at(row, col)`); this is the A1 view of the same map. The
two line up because `import::sheet` makes every range start at A1, where calamine's own starts at the
first used cell. **Read a sheet through it and nothing else.**

### `Constants` → accounts and settings

| Cell | Becomes |
|---|---|
| `A2:A` | cash account codes |
| `C2:C` | credit account codes |
| `E2` | `key::TAX_RATE`, refused below zero and at 100% or more |
| `G2` | `key::PAY_PERIODS_PER_YEAR`, checked by `plan::check_periods_per_year` |
| `H2` | nothing — asserted against by `tests/import_constants.rs` only |
| `J2` / `K2` | today / birth date, each optional but refused when filled with anything but a date |

**A code can appear in both columns** — a checking account and a card at the same bank — which is why
accounts are keyed by `(code, kind)`. `account::by_code` folds case, so a code the owner typed on the
Accounts screen meets the one the sheet spells rather than splitting one account across two rows. A
code already present is skipped. Each new code becomes an account named after itself and nothing else
(see the root file). **A filled cell in either column that is not text is a hard error naming it**
(`cell::text_or_blank`), a code stored as a number included: it has already lost its leading zeros,
so it is not converted.

**`H2` is read by nothing.** The pay cadence is one fact stated twice — a count and a length — and two
cells can disagree; `26` beside `15` is a cadence nobody works. Only the count is imported, and
`calc::period_days` derives the length.

Rates become `BasisPoints` (`E2`, and the Planning percentages, which may carry a fraction of a
point). Nothing is read at `Percent`; `as_percent` is for `tests/savings_from_workbook.rs`.

### `Cash` and `Credit` → `txn`

`A=Date, B=Amount, C=Acct, D=Description`, header in row 1. One shape, two sign conventions, nothing
normalized on the way in. Opening balances and future-dated rows arrive as ordinary rows.

A row whose date won't parse is reported as skipped only when it carries an amount, a code or a
description, readable or not: trailing blank rows inside the used range are normal, but a real row
with a bad date must never be dropped quietly. A code that is filled but not text is skipped too, and
the report shows what it holds; only a blank one is a missing account.

**A description never costs a row its import**, because the amount is in the balance whatever `D`
says. A number, a date or a boolean becomes its text (`cell::as_description`); a cell with no text to
take, an error above all, imports as an empty description and is listed in
`ledger::Imported::undescribed`, which is printed apart from `skipped` because the row is there.

### `Savings` → goals, buckets, and the recurring goals

Independent blocks, scanned from row 6:

| Columns | Contents | `savings_block::Block` |
|---|---|---|
| `A:E` | Goals — `A` name, `B` current, `C` goal, `E` goal date | `Goals` |
| `I:K` | Buckets — `I` name, `J` current, `K` goal | `Buckets` |
| `O:Q` | The recurring goals — `O` name, `P` date, `Q` amount | — |

**The two blocks are scanned by different rules, on purpose.** The goal block has a gap in it, so it
runs the full height and skips incomplete rows, listing them. The bucket block is contiguous, so
`bucket_rows` stops at the first row blank in all three columns — the goal rule there would import
stray text further down column I as a phantom bucket carrying a real allocation. The live workbook
doesn't exhibit this, so a unit test against a hand-built range does.

That contiguity cuts the other way too: **half a bucket row is a hard error, not a skip** — a named
row inside the block is a bucket missing a figure, and dropping it would skew the unallocated
remainder. A figure with no name is refused for the same reason and a worse one, since ending the
scan there would drop every bucket below. The block's total is above it, in `J1`, so none can sit
under the last bucket and stop the import. The goal block cannot be strict, because text in `A`
alone is indistinguishable from a heading.

**A filled cell that cannot be read is refused in both blocks**, named with what it holds
(`cell::number_or_blank`, `cell::text_or_blank`). In the goal block the row has to be a goal first
(`is_heading`): text in `A` with a readable figure or an error in `B` or `C` makes it one. `E` is
read only once the row is a goal, since a header row carries its title there; blank, the goal is
undated.

**A goal-block row with anything in `B` or `C` is a goal or is listed as skipped**, beside the
ledgers' own (`savings::Imported::skipped`). A year's total, a repeated header row and a total under
the block look the same as a goal somebody mistyped, so nothing here can tell which to refuse. A row
with both blank is a heading or a gap and is not listed. A row whose name cannot be read is listed
even with an error beside it, because nothing says it is a goal.

Each imported balance becomes **one opening allocation** in a single `Import` batch — `Current` is
derived from the allocation ledger, never stored — which is why `U` never undoes that batch.

A bucket is interest-ineligible when its name contains `"Down Payment"`, reproducing `Planning!J7`'s
forced-zero weight. That is the *opening* value; the goal form edits it, and a `--replace` reruns
the rule. The substring is deliberately a separate constant from `FUTURE_HOUSING_SUBSTRING` even though
the text matches: one answers "does interest allocate here", the other "which bucket does the split
land in", and collapsing them couples the day either needs to change.

**Nothing here writes `account.interest_policy`** — it is a judgment about the account, not a sheet
fact.

**A row below a cadence header with anything in `P` or `Q` is a recurring goal or is listed as
skipped**, by the goal block's rule: a name alone is a heading, and a name that is blank or cannot be
read lists its row whatever is beside it. A named row's `P` or `Q` that is filled but cannot be read
is refused, unless the row could be a title: text with only text or a blank beside it is listed.

The recurring goals' cadence comes from header rows in column O, whose own `P` and `Q` are not read.
**The workbook's "Biannual" means every two years**, so it maps to `Cadence::Biennial`.

### `Planning` → settings and `bill`

| Cell | Becomes |
|---|---|
| `D1` | `key::PLANNING_TARGET` |
| `D3` | `key::PINNED_EXCESS` — the sheet's hand-typed `Excess (Fixed)`, checked by `plan::check_pinned_excess` |
| `J11` | `key::PLANNING_BUFFER` |
| `E19` / `F19` | `key::BILL_PAYMENT_CAP` / `key::BILL_PAYMENT_PCT`, the second checked by `plan::check_share` |
| `E20` | `key::MOM_AND_DAD_ANNUAL` |
| `E24` | `key::GOALS_FLOOR` |
| `F25:F27` | the split percentages, into the active split profile, each checked by `plan::check_share` and the set by `plan::check_shares`; read only by a first import over the untouched list (below) |
| `C7:D12` | the `bill` table — `C7:C8` Housing, `C9:C12` Other |
| `J3:J4` | `key::INTL_EQUITY_SHARE` — `J3 / (J3 + J4)`; both cells required |

`C6` is the housing *subtotal*, not a bill; reading it would count housing twice.

**A negative amount is a hard error naming its cell** (`plan::check_amount`), in the bills and in
every `Planning` constant above: the sheet states each as a positive claim on the excess.

**A cell that is filled but is not a number is a hard error naming it and what it holds**
(`cell::number_or_blank`), in the bills and in every optional constant above: `"30%"` typed as text,
or a `#REF!`, is not the owner leaving the cell out. A blank one, an empty or whitespace-only string
included, writes nothing.

A bill's label is held to the same rule through `cell::text_or_blank`.

**Half a bill row is a hard error**, because a dropped bill inflates the excess the waterfall has to
allocate. Blank in both columns is the end of the block.

**Only the ratio of `J3` and `J4` is stored.** Both are shares of the whole portfolio, and the bond
target moves with a birthday, so cached shares would go stale; one ratio has nothing to drift.

## Goal matching happens here, once

Goal names repeat, so nothing downstream may key a goal by name. `GoalMatch` offers each freshly
inserted goal to a destination and a substring — a gate's key, a `Line`'s, or the Future Housing
split — and the winner's **id** goes into `setting`, or onto the split. The split is matched only
where `F25:F27` are read, and only while it is a withdrawal: a destination is the owner's.

**Each key is offered goals from one block only** — the Roth gate, `Line::Bills` and
`Line::CurrentHousing` from the goal block; the Emergency Fund gate, the Future Housing split and
`Line::MomAndDad` from the bucket block — so a goal-block goal named "Emergency Dental" cannot hijack
the bucket side.

Matching is by substring. **A second match is a hard error**, not "first wins": choosing wrongly
sends a whole line's money to the wrong place silently, the failure this indirection exists to
remove. **No match writes nothing**, which reads downstream as "not configured".

## The splits are the sheet's once

**A first import is one that finds no transaction and no goal**, `--replace` or not, read before the
clear; the run that stops at `AccountsOnly` leaves the next one a first import still. Only then does
the sheet have a say, and only while the list is exactly `SHEET_SPLITS` in any order: `F25:F27` go
into the active profile, and Future Housing is matched to its goal unless it already lands somewhere.
Nothing tells a withdrawal left on purpose from one nobody has set, so that one is repointed. Over
any other list neither is read, and `Splits::sheet_skipped` has `mm import` say so.

**Over imported data the sheet's splits are ignored**, the three original names included, because the
shares under them may have been edited since. That is the expected result, so nothing is printed.

**A split's goal is the one thing a `--replace` has to find again**, and it is found by the old
goal's exact name rather than by a substring, closed or not: `reconnect` takes it when exactly one
new goal has that name. Future Housing alone falls back to the substring, where its old goal matched
it and no new goal has the name, because that bucket gets renamed in the sheet. None or several
makes the split a withdrawal, which `Splits::now_withdrawals` names. A split that landed in an
account, or nowhere, is untouched and never listed.

## Cell coercion

`cell.rs` is the only place Excel's types are interpreted, and `cell::at` reads everything past the
used range as `Data::Empty`, so a block scan can run to `range.height()` without bounds checks.

Excel stores money as `f64`; every real amount is exact to the cent, so rounding at 2dp is lossless,
and that is the last float in the pipeline.

The numeric readers accept `Int` as well as `Float`, because a cell hand-edited to a whole number
round-trips as an integer; reading only `Float` would return `None`, which a caller with a default
reads as "not configured" — a silent revert to a default is worse than a loud error. They answer
`None` for text and errors as much as for a blank, so a caller that skips on `None` reads through
`number_or_blank` to tell the two apart, and `date_or_blank` and `text_or_blank` do the same for the
other two readers.

`as_date` uses `to_ymd_hms_milli` rather than `as_datetime`, which needs calamine's `chrono` feature.
**A date is a date only by its cell's number format**: one formatted as a plain number arrives as a
`Float`, so `date_or_blank` refuses it, as it does a date typed as text. **A date cell holding zero is
a blank date**, being what a formula pointing at an empty cell returns; calamine would read it as
1899-12-31. That holds for the date readers alone (`as_date`, `date_or_blank`, `is_blank_date`):
`is_blank` still calls the cell filled, because zero is a figure where a number belongs. A time with
no day is refused.

## Parity is checked by tests, not a command

There is no `reconcile` command. The integration tests in `tests/` assert every imported balance,
the goal rows, both container reconciliations and the whole waterfall against the workbook's **own
cached values**. `tests/common/mod.rs` reads `MM_ACCOUNTS`, configures the database the way the
Accounts screen would, and runs the two-pass first import. Run them with
`MM_REQUIRE_WORKBOOK=1 ... --features import` when changing anything here — see the root file.
