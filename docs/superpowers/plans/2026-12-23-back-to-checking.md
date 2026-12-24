# Back to Checking Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Close a goal "back to checking", so that the next payday moves that much less into its container and zeroes what is owed.

**Architecture:** A marked closed goal keeps its balance; what a container owes is the sum of those balances. `transfer::plan` nets it against the one transfer into that container and carries the repayments on `transfer::Row`; `transfer::execute` writes them in the payday's transaction. Every screen reads the same row.

**Tech Stack:** Rust, rusqlite, ratatui. No new dependencies.

**Spec:** `docs/superpowers/specs/2026-12-23-back-to-checking-design.md`

## Global Constraints

- Exact copy: `— back to checking —` (close-out choice), `Back to checking` (row label), `back to checking` (allocation note).
- `Cents` only; no floats. The reduction is exact to the cent.
- No real figures, institutions, codes or names. Accounts come from the `AGENTS.md` fixture tables.
- Schema changes are a new arm in `db::migration::MIGRATIONS`; never edit `schema.sql`.
- `Db::transaction` is not reentrant.
- Every drawn figure goes through `crate::demo`; the three phrases above are never masked.
- Comments describe the code as it is and carry only the non-obvious why.
- Test names are full sentences. Never weaken an existing test; adding a new field or argument to its fixtures is fine.
- Commit with the `jluszcz:commit` skill on branch `back-to-checking`.
- Before each commit: `cargo fmt`, `cargo test`, and `cargo clippy --all-targets --all-features -- -D warnings`.

## Review Focus

- A typed needle such as `check` or `b` matching both a goal and the new ending: the goal is chosen (Task 2).
- `t` run twice, where the second plan is $5,000 against a $4,850 ledger row: the warning still appears (Task 3).
- A debt with cents: the confirmation shows the exact amount to move at the bank, not a floored one (Task 4).
- Interest posted while a debt is waiting: the interest worksheet's pot excludes the owed money (Task 1).
- A ledger write failing mid-payday: the debt is still owed (Task 3).

---

### Task 1: Record and read the debt

**Files:**
- Modify: `src/db/migration.rs`, `src/db/goal.rs`
- Test: `mod tests` in both

**Interfaces:**
- Produces, in `db::goal`:
  - `pub const REPAID_NOTE: &str = "back to checking"`
  - `pub fn close_back_to_checking(db: &Db, id: GoalId, date: NaiveDate) -> Result<()>`
  - `pub fn owed_to_checking(db: &Db, container: AccountId) -> Result<Vec<(GoalId, Cents)>>`: marked goals with a positive balance, oldest close date first, then id
  - `pub fn repaid_on(db: &Db, container: AccountId, date: NaiveDate) -> Result<Cents>`: positive sum of `REPAID_NOTE` allocations on marked goals of that container dated `date`

- [ ] **Step 1: Write the failing tests**

In `db::goal`, each with a `CHK` account in `Group::Checking` and a `SAV` container:

```rust
fn closing_back_to_checking_keeps_the_balance_owed_and_the_excess_unmoved()
// Couch holds $150. After closing:
//   get(couch).closed; balance(couch) == Cents(15_000)
//   owed_to_checking(savings) == [(couch, Cents(15_000))]
//   container_excess(savings) unchanged, so interest never divides the debt
fn what_a_container_owes_lists_the_oldest_close_first()
// a (lower id) closed 2026-08-10, b closed 2026-08-05 -> [b, a]
fn a_goal_closed_to_unallocated_is_owed_nothing()
fn a_goal_with_nothing_in_it_cannot_go_back_to_checking()
// balances 0 and -$5: Err, goal still open
fn a_goal_held_in_checking_cannot_go_back_to_checking()
fn a_goal_already_closed_cannot_go_back_to_checking()
fn repayments_are_summed_by_container_and_date()
// a -$150 REPAID_NOTE allocation dated 2026-08-18:
//   repaid_on(savings, 08-18) == Cents(15_000); 08-19 and another container == ZERO
```

In `db::migration`:

```rust
fn only_a_closed_goal_may_be_marked_back_to_checking()
// UPDATE goal SET back_to_checking = '2026-08-12' fails on an open goal, succeeds on a closed one
```

- [ ] **Step 2: Run them to make sure they fail**

Run: `cargo test --lib checking`
Expected: compile errors naming the missing functions

- [ ] **Step 3: Add migration arm 24**

```sql
ALTER TABLE goal ADD COLUMN back_to_checking TEXT
  CHECK (back_to_checking IS NULL OR closed = 1)
```

`data: None`. The arm's comment says it is both the mark and the repayment order.

- [ ] **Step 4: Implement the three functions**

`close_back_to_checking` reuses `open_source`, refuses a balance at or below zero, and refuses a container equal to `account::checking(db)?.id`, propagating that function's error. It sets `closed` and `back_to_checking` in one `UPDATE` and writes no allocation. Error text masks goal names through `demo::text`. The column stays off `Goal` and `GoalEdit`, so no row-wide update can clear it.

- [ ] **Step 5: Run the tests**

Run: `cargo test --lib`
Expected: PASS

- [ ] **Step 6: Commit**, including the spec and this plan: `feat(goals): record a closed goal's balance as owed to checking`

---

### Task 2: Offer it on the close-out form

**Files:**
- Modify: `src/tui/goal_form.rs`, `src/tui/app/savings.rs`, `src/tui/help.rs:326`
- Test: `mod tests` in the first two

**Interfaces:**
- Consumes: `goal::close_back_to_checking`
- Produces, in `goal_form`:
  - `pub enum Ending { Unallocated, Goal(GoalId), BackToChecking }`, `Copy`
  - `CloseOut { date: NaiveDate, to: Ending }`
  - `CloseForm::new(goal_id, goal_name, balance, siblings, back_to_checking: bool, today)`

- [ ] **Step 1: Write the failing tests**

```rust
// goal_form
fn back_to_checking_is_the_last_ending_and_one_left_of_the_default()
// offered, one sibling: opens on Ending::Unallocated; Right -> sibling;
// Left from the default -> Ending::BackToChecking, drawn "— back to checking —"
fn back_to_checking_is_absent_when_it_is_not_offered()
fn typing_towards_a_goal_never_lands_on_back_to_checking()
// sibling "Checkup", needle "check" -> Ending::Goal(sibling)
fn typing_back_to_checking_finds_it_when_no_goal_matches()
#[cfg(feature = "demo")]
fn a_demo_leaves_back_to_checking_readable()

// app::savings
fn c_back_to_checking_closes_the_goal_and_leaves_the_remainder_alone()
// app(): on Vacation 2027, `c`, Left, Enter -> only Couch listed, excess unchanged,
// owed_to_checking == $10,000
fn a_goal_with_no_balance_is_not_offered_back_to_checking()
fn no_goal_is_offered_back_to_checking_without_one_checking_account()
```

- [ ] **Step 2: Run them to make sure they fail**

Run: `cargo test --lib back_to_checking`
Expected: compile errors on `Ending`

- [ ] **Step 3: Implement**

- `DestinationPick`'s `fallback: Option<usize>` becomes `endings: Vec<usize>`. `matches` moves every matching ending behind the goals, in list order. `refilter` holds a choice sitting on an ending only when no goal matches.
- `open_close_out` offers it when the balance is positive and `account::checking` is `Ok` with an id other than the goal's container. An `Err` there means not offered.
- `commit_close_out` status: `closed, {demo::figure(balance)} back to checking at the next payday · U undoes the last batch, not this`.
- The Help detail for `c` names the third ending.

- [ ] **Step 4: Run the tests**

Run: `cargo test --lib && cargo test --lib --features demo`
Expected: PASS, with the existing `c_into_another_goal…` keystrokes unchanged

- [ ] **Step 5: Commit**: `feat(tui): close a goal back to checking`

---

### Task 3: Net the payday

**Files:**
- Modify: `src/transfer.rs`, `src/tui/app/planning.rs:105-195`
- Modify (fixtures only): every other `transfer::Row::Transfer { .. }` literal, in `src/tui/planning/confirm.rs` and `src/tui/planning/test_support.rs`
- Test: `mod tests` in `src/transfer.rs` and `src/tui/app/planning.rs`

**Interfaces:**
- Consumes: `goal::{owed_to_checking, repaid_on, REPAID_NOTE}`
- Produces, in `transfer`:
  - `Row::Transfer` gains `repaid: Vec<(GoalId, Cents)>`, positive amounts. `cents` is the net amount the ledger moves; `lines` keep their full amounts.
  - `Row::repaid(&self) -> Cents`: the sum, zero for a withdrawal
  - `Row::gross(&self) -> Cents`: `cents + repaid`

- [ ] **Step 1: Write the failing tests**

In `transfer`, on `configured()` with `Lines { goals: $5,000, ..Lines::default() }` and an extra closed goal in `savings`:

```rust
fn a_payday_moves_less_by_what_its_container_owes_checking()
// $150 owed -> cents $4,850, lines [(Goals, $5,000)], repaid [(goal, $150)], gross $5,000
fn a_debt_with_cents_is_repaid_exactly()
// $149.75 -> Cents(485_025)
fn a_debt_larger_than_the_transfer_leaves_the_rest_owed()
// oldest $4,000 then $2,000 -> cents ZERO, repaid [$4,000, $1,000];
// after execute, owed == [(second, $1,000)]
fn a_debt_in_a_container_with_no_transfer_is_left_alone()
// owed in brokerage -> savings row's repaid is empty; brokerage still owed after execute
fn executing_a_netted_payday_clears_the_debt_and_reconciles()
// container_excess(savings) rises by exactly $5,000; owed is empty; checking falls by $4,850
fn a_transfer_netted_to_zero_writes_no_ledger_rows_and_still_repays()
fn a_payday_that_fails_to_write_leaves_the_debt_owed()
// rows = the netted transfer, then a hand-built Transfer to a nonexistent AccountId ->
// Err; owed and the checking ledger unchanged
fn a_second_run_is_recognised_after_the_first_cleared_the_debt()
// plan, execute on date, plan again ($5,000) -> already_written == [date]
fn a_second_run_is_recognised_after_a_transfer_netted_to_zero()
```

In `app::planning`:

```rust
fn a_netted_paydays_worksheet_divides_the_amount_before_the_reduction()
// planning_app(), $150 owed in Brokerage: press t, Enter -> the Brokerage worksheet's pot
// equals the row's gross, and committing its prefill leaves owed empty
```

- [ ] **Step 2: Run them to make sure they fail**

Run: `cargo test --lib transfer`
Expected: compile errors on `repaid`

- [ ] **Step 3: Net in `plan`**

After the line loop, for each transfer walk `owed_to_checking(to)` in order, taking `min(owed, cents left)` until the transfer is zero, and drop zero takes. Merging lines first is what makes the debt come off the account's whole transfer.

- [ ] **Step 4: Write in `execute`**

Skip `write_transfer` when `cents` is zero. For each repaid goal, `goal::insert_allocation(db, id, date, -amount, Some(REPAID_NOTE), None)` inside the same transaction. No batch, so `U` cannot undo the repayment while the smaller transfer stands.

- [ ] **Step 5: Compare gross amounts in `already_written`**

For a transfer, with `repaid = goal::repaid_on(db, to, date)?` and `leg = row.gross() - repaid`: it clashes when `leg` is positive and both ledger legs carry `leg`, or when `leg` is zero and `repaid` is positive. With nothing repaid that day this is the existing comparison on the gross amount. Extend the doc comment with why gross.

- [ ] **Step 6: Update `app::planning`**

`worksheet_prefills` queues `row.gross()` as the pot. The status counts only rows with a nonzero `cents`, and appends ` · {figure} back to checking` when anything was repaid.

- [ ] **Step 7: Run the tests**

Run: `cargo test`
Expected: PASS

- [ ] **Step 8: Commit**: `feat(planning): net what is owed to checking against the payday transfer`

---

### Task 4: Show it

**Files:**
- Modify: `src/plan_rows.rs`, `src/tui/planning/confirm.rs`, `src/tui/savings.rs`, `src/tui/app/savings.rs`, `src/report/mod.rs`, `src/report/html/savings.rs`, `src/report/html/fixture.rs`
- Modify (docs): `README.md`, `AGENTS.md`, `src/tui/AGENTS.md`, `src/tui/help.rs:364`
- Test: `mod tests` in each source file

**Interfaces:**
- Consumes: `transfer::Row::repaid`, `goal::owed_to_checking`
- Produces:
  - `transfer::BACK_TO_CHECKING: &str = "Back to checking"`
  - `plan_rows::Transfer` gains `repaid: Cents`
  - `tui::savings::Savings::set_owed(&mut self, Vec<(AccountId, Cents)>)`
  - `report::Container` gains `owed: Cents`

- [ ] **Step 1: Write the failing tests**

```rust
// plan_rows
fn a_netted_transfer_draws_its_reduction_under_its_lines()
// labels: Transfers, Rainy Day, Goals, Back to checking; the last is
// Value::Money(-$150), depth 2, no target
fn a_transfer_with_nothing_repaid_draws_no_reduction()

// confirm
fn the_confirmation_shows_the_reduction_and_the_exact_amount_to_move()
// cents 485_025, repaid $149.75 -> contains "4,850.25", "Back to checking", "-149.75"
fn the_confirmation_drops_the_cents_of_a_whole_dollar_transfer()

// tui::savings
fn the_footer_names_what_a_container_owes_checking_only_when_it_owes()
// owed $150 on Rainy Day -> "Rainy Day 0 (150 back to checking)"; Brokerage has no parenthesis

// report::html::savings
fn a_container_owing_checking_says_so_above_its_unallocated_remainder()
// second-last row "c" == ["Back to checking", "150", "", "", ""]; absent when owed is zero
```

Under `#[cfg(feature = "demo")]`, extend the confirm and Savings footer coverage: the figure is masked and the phrase is not.

- [ ] **Step 2: Run them to make sure they fail**

Run: `cargo test --lib`
Expected: compile errors on the new fields

- [ ] **Step 3: Implement**

- `plan_rows::rows` pushes `Row::figure(BACK_TO_CHECKING, -repaid, 2)` after a transfer's lines, so the Planning screen and the report's Planning tab both draw it.
- The confirmation uses `demo::figure` for a figure carrying cents and `demo::whole_figure` otherwise, with the reduction on its own line under the transfer.
- The footer's owed figure uses `demo::truncated_figure`, like the remainder beside it.
- `reload_savings` and the report's container loop sum `owed_to_checking` per container.

- [ ] **Step 4: Update the docs**

- `README.md`: the third ending beside `c`, and the reduction beside the payday paragraphs.
- `AGENTS.md`, under "Goals and allocations": a marked closed goal's balance is money owed to checking; `transfer::plan` nets it, `execute` alone clears it, and `already_written` compares gross because the first run clears the debt. Amend the `goal::move_value` bullet to name the third ending, and the `--replace` bullet to say what is owed is lost with the goals.
- `src/tui/AGENTS.md`: the footer bullet says "and nothing else"; it now also carries what is owed.
- Help for Planning's `t` mentions the reduction.

- [ ] **Step 5: Run everything**

Run: `cargo test && cargo test --all-features && cargo clippy --all-targets -- -D warnings && cargo clippy --all-targets --all-features -- -D warnings`
Expected: PASS, no warnings. If `MM_WORKBOOK` and `MM_ACCOUNTS` are set, also run `MM_REQUIRE_WORKBOOK=1 cargo test --features import`; otherwise report that the workbook tests were skipped.

- [ ] **Step 6: Commit**: `feat: show what is owed to checking on Savings, Planning and the report`
