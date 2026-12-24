# Planning What Goes Back to Checking: Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Split what a container owes checking through the waterfall in the same payday that repays it.

**Architecture:** `calc::planning` stays pure: it takes the amount to add and, separately, searches for the largest amount the payday can absorb through a closure. `transfer` answers what a set of lines would absorb. `plan::compute_from_db` joins the two, so Planning, the report and Funds all follow.

**Tech Stack:** Rust, rusqlite, ratatui. No new dependencies.

**Spec:** `docs/superpowers/specs/2026-12-24-plan-back-to-checking-design.md`

## Global Constraints

- `Cents` only; no floats. The amount added is whole dollars; the repayment stays exact to the cent.
- The row label is `transfer::BACK_TO_CHECKING` (`Back to Checking`).
- `calc` never touches the database or names a `Line`.
- No schema change.
- No real figures, institutions, codes or names; accounts come from the `AGENTS.md` fixture tables.
- Comments describe the code as it is and carry only the non-obvious why. Test names are full sentences.
- Never weaken an existing test; adding the new field to a fixture is fine.
- Before each commit: `cargo fmt`, `cargo test`, `cargo clippy --all-targets -- -D warnings`, `cargo clippy --all-targets --all-features -- -D warnings`. Commit with the `jluszcz:commit` skill on `feat/plan-back-to-checking`.

## Review Focus

- More is owed than lands in the container: checking still sends no more than the real excess (Tasks 1, 2).
- Enter pressed unchanged on `Excess (Used)`: the owed money is not baked into the pin (Task 3).
- A pinned payday run twice: the warning still appears (Task 4).
- Unclaimed goals spanning two containers while money is owed: Planning still draws, with its usual refusal (Task 2).
- Checking below target plus buffer: the owed money fills the gap before any line gets it (Task 1).

---

### Task 1: The waterfall with an added amount

**Files:**
- Modify and test: `src/calc/planning.rs`
- Modify (new field at `Cents::ZERO`): the `PlanInputs` literals in `src/plan.rs`, `src/plan_rows.rs`, `src/tui/planning/test_support.rs`, `src/report/html/fixture.rs`

**Interfaces:**
- `PlanInputs.back_to_checking: Cents`: whole dollars to add to the excess.
- `Plan.pinnable: Cents`: the pin, else `excess_actual` floored. It is what the excess is without the added amount.
- `Plan.back_to_checking: Cents`: `excess_used - pinnable`.
- `pub fn compute_absorbing(settings: &PlanSettings, inputs: &PlanInputs, owed: Cents, absorbed: impl Fn(&Lines) -> Cents) -> Result<Plan>`

- [ ] **Step 1: Write the failing tests**

Fixture: target, buffer, bills, cap, annual commitment and goals floor all zero; gates off; Investment takes the stated share and Goals the rest. `absorbed = |l| owed.min(l.goals)`.

```rust
fn what_is_owed_is_split_by_the_waterfall()
// checking 4,000, Investment 30%, owed 1,000
//   excess_actual 4,000; pinnable 4,000; back_to_checking 1,000; excess_used 5,000
//   lines.goals 3,500; lines.investment 1,500
fn only_what_the_payday_absorbs_is_added()
// checking 4,000, Investment 90%, owed 1,000
//   back_to_checking 445; lines.goals 445; lines.investment 4,000
fn cents_owed_are_not_added()
// checking 4,000, Investment 30%, owed 150.50 -> back_to_checking 150, excess_used 4,150
fn what_is_owed_fills_a_checking_shortfall_first()
// target 1,000, checking 0, Investment 0%, owed 1,500
//   excess_actual 0; back_to_checking 500; excess_used 500; lines.goals 500
fn what_is_owed_is_added_on_top_of_a_pin()
// checking 4,300, pinned 4,000, Investment 30%, owed 1,000
//   excess_actual 4,300; pinnable 4,000; excess_used 5,000
fn the_transfers_never_take_more_from_checking_than_the_real_excess()
// for checking 0..=6,000 step 250, Investment 0/30/90/100%, goals floor 0 and 400,
// owed 0/137/1,000/9,000:
//   lines.total() - absorbed(&lines) <= pinnable
```

- [ ] **Step 2: Run** `cargo test --lib calc::planning`. Expected: compile failure on the missing names.

- [ ] **Step 3: Implement**

In `compute`, the added amount joins the *signed* surplus, before the clamp:

```rust
let surplus = inputs.checking_at_adhoc - settings.target - settings.buffer;
let excess_actual = max_zero(surplus);
let pinnable = inputs.pinned_excess.unwrap_or(excess_actual.floor_to_dollar());
let excess_used = match inputs.pinned_excess {
    Some(pinned) => pinned + inputs.back_to_checking,
    None => max_zero(surplus + inputs.back_to_checking).floor_to_dollar(),
};
```

`compute_absorbing` starts from everything owed and steps down by the overshoot:

```rust
let mut adding = max_zero(owed).floor_to_dollar();
loop {
    let plan = compute(settings, &PlanInputs { back_to_checking: adding, ..inputs.clone() })?;
    let over = plan.back_to_checking - absorbed(&plan.lines);
    if adding == Cents::ZERO || over <= Cents::ZERO {
        return Ok(plan);
    }
    // whole dollars, rounded up, never below zero
    adding = max_zero(Cents((adding - over).0.div_euclid(100) * 100));
}
```

Comment why it terminates (each step drops at least a dollar) and why it does not skip the largest answer (a dollar more excess never raises the overshoot by more than a dollar, except across the goals floor).

- [ ] **Step 4: Run** `cargo test --lib`. Expected: PASS, with no existing assertion edited.

- [ ] **Step 5: Document and commit.** Update the formula block, "The pin" and "The transfers never total more than the excess" in `src/calc/AGENTS.md`.

### Task 2: Feed it from the database

**Files:**
- Modify and test: `src/transfer.rs`, `src/plan.rs`
- Modify: `AGENTS.md`, `README.md`

**Interfaces:**
- Consumes: `planning::compute_absorbing`.
- Produces, in `transfer`:
  - `pub struct Debts` (private fields: what each container owes, and the container each line lands in)
  - `pub fn debts(db: &Db, restored: Option<NaiveDate>) -> Result<Debts>`: `restored` adds back `goal::repaid_on` for that date
  - `Debts::total(&self) -> Cents`: owed by containers some line lands in
  - `Debts::absorbed(&self, lines: &Lines) -> Cents`: per container, the lesser of what it owes and what lands there, summed
- Produces, in `plan`: `pub fn compute_restoring(db: &Db, settings: &PlanSettings, adhoc: NaiveDate, restored: Option<NaiveDate>) -> Result<planning::Plan>`. `compute_from_db` keeps its signature and passes `None`.

- [ ] **Step 1: Write the failing tests**

In `transfer`, using `configured()` and `owe()`:

```rust
fn what_the_debts_absorb_is_what_the_plan_repays()
// owe 150.00 and 6,000.00 in turn: debts(None).absorbed(&lines)
//   == sum of Row::repaid over plan(&db, &lines, None)
fn a_debt_no_line_lands_beside_is_not_counted()
// owed only in a cash account no line names -> total() == Cents::ZERO
```

In `plan`, with `CHK` in the Checking band holding 19,000 (target 10,000 and buffer 5,000 by default), one open undated `SAV` goal short of its target, Investment 30% and the other splits, bill share, annual commitment and goals floor zero, and a second `SAV` goal closed back to checking holding 1,000:

```rust
fn money_owed_to_checking_is_planned_in_the_payday_that_repays_it()
// excess_used 5,000; transfer::plan rows: SAV cents 2,500, repaid 1,000;
// Investment withdrawal 1,500; the rows' cents total 4,000
fn a_plan_with_an_ambiguous_plug_still_computes_with_money_owed()
// a further unclaimed short goal in BKR: compute_from_db is Ok and
// back_to_checking is 0; transfer::plan is Err
```

- [ ] **Step 2: Run** `cargo test --lib owed` and `cargo test --lib debts`. Expected: compile failure.

- [ ] **Step 3: Implement**

`debts` reads what each cash account owes through `goal::owed_to_checking`. When nothing is owed it returns empty without calling `wiring`, which would be wasted on the ordinary payday. Otherwise landings come from `wiring`, whose tolerant read lets a database `plan` refuses still draw: `Landing::Goal`, `Account` and `Spread` give a container, and the rest give none.

- [ ] **Step 4: Run** `cargo test`, then `cargo test --features import`. Expected: PASS. If `MM_WORKBOOK` and `MM_ACCOUNTS` are set, run with `MM_REQUIRE_WORKBOOK=1`; otherwise report that the oracle tests skipped.

- [ ] **Step 5: Document and commit.** In `AGENTS.md`, extend the "keeps its balance, and that balance is a debt" bullet with the rule and its limit, naming `compute_absorbing`. Update the matching `README.md` paragraphs near lines 80, 150 and 155.

### Task 3: Show it

**Files:**
- Modify and test: `src/plan_rows.rs`, `src/tui/app/planning.rs`
- Modify: `src/tui/help.rs`

**Interfaces:**
- Consumes: `Plan.back_to_checking`, `Plan.pinnable`.

- [ ] **Step 1: Write the failing tests**

```rust
// plan_rows
fn what_is_owed_to_checking_is_drawn_between_the_two_excess_rows()
// back_to_checking 1,000: labels run Excess (Actual), Back to Checking, Excess (Used)
fn an_excess_with_nothing_owed_draws_no_back_to_checking_row()
fn the_excess_used_row_opens_on_the_figure_without_what_is_owed()
// pinnable 4,000, excess_used 5,000 -> edit == Cents::from_dollars(4_000).to_string()
// tui::app::planning
fn entering_excess_used_unchanged_does_not_pin_what_is_owed()
// with money owed: `e`, Enter on Excess (Used); PINNED_EXCESS equals the floored
// excess_actual, and excess_used is the same before and after
```

- [ ] **Step 2: Run** `cargo test --lib plan_rows` and `cargo test --lib entering_excess_used`. Expected: FAIL.

- [ ] **Step 3: Implement.** In `rows`, add `Row::figure(transfer::BACK_TO_CHECKING, p.back_to_checking, 1)` when it is not zero, and set the `Excess (Used)` row's `edit` from `p.pinnable`. Both sinks draw the shared list, so neither needs a change of its own. In `help.rs`, the pin and `e` details say that a pin leaves out what is owed.

- [ ] **Step 4: Run** `cargo test` and `cargo test --all-features`. Expected: PASS.

- [ ] **Step 5: Commit.**

### Task 4: Recognise a second run

**Files:**
- Modify and test: `src/plan.rs`, `src/tui/app/planning.rs`
- Modify: `src/transfer.rs` (the `already_written` doc comment)

**Interfaces:**
- Consumes: `compute_restoring`, `transfer::already_written`.
- Produces, in `plan`: `pub fn already_written(db: &Db, settings: &PlanSettings, adhoc: NaiveDate, dates: &[NaiveDate], rows: &[transfer::Row]) -> Result<Vec<NaiveDate>>`, in the order asked.

- [ ] **Step 1: Write the failing tests**

```rust
// plan, on Task 2's fixture with PINNED_EXCESS 4,000
fn a_pinned_second_run_is_recognised_after_the_first_repaid_checking()
// execute the first plan on a date, recompute and re-plan: already_written == [date]
fn a_partly_repaid_debt_is_restored_to_what_it_was()
// Investment 90%: the first run repays 445 and leaves 555 owed; same assertion
fn a_date_with_no_payday_on_it_is_not_reported()
// tui::app::planning
fn a_second_t_on_a_pinned_payday_warns_after_checking_was_repaid()
// `p`, `t`, Enter, Esc every worksheet, `t`: status contains "matching rows"
```

- [ ] **Step 2: Run** `cargo test --lib second`. Expected: FAIL.

- [ ] **Step 3: Implement.** For each date on which any cash container has a nonzero `goal::repaid_on`, build rows from `compute_restoring(.., Some(date))` through `transfer::plan` and pass those to `transfer::already_written`; if they do not resolve, or nothing was repaid, pass the rows given. The source is `transfer::source(db)`. `open_plan_transfers` calls this in place of `transfer::already_written`.

- [ ] **Step 4: Run** the full pre-commit set from Global Constraints. Expected: PASS.

- [ ] **Step 5: Commit.**
