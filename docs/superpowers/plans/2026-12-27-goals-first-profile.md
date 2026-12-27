# Goals-First Split Profiles Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Let a split profile give Goals its per-paycheck asks plus a fixed overhead first, and divide only the rest between the splits.

**Architecture:** A nullable `goals_overhead_cents` on `split_profile` turns the mode on. `plan` reads the asks (`transfer::spread_asks`, or the total frozen by a pin) and hands them to the pure `calc::planning::compute`, which takes one new branch at the remainder. `plan_rows::rows` draws the result for both Planning and the report.

**Tech Stack:** Rust, rusqlite, ratatui. No new dependencies.

**Spec:** `docs/superpowers/specs/2026-12-27-goals-first-profile-design.md`

## Global Constraints

- A profile with no overhead plans exactly today's payday; existing tests change only to add new fields and arguments.
- `lines.total() <= excess_used`, always.
- The overhead is whole dollars, zero or more; zero still puts Goals first; NULL is today's behavior.
- No floats; `calc` names no database type.
- Fixtures use the invented vocabulary and round invented amounts in `AGENTS.md`. No real figures or names.
- Test names are full sentences. Comments describe the code as it is and carry only the non-obvious why.
- Commit with the `jluszcz:commit` skill on `feat/goals-first-profile`, with no `Co-Authored-By` trailer.
- Each task ends with `cargo test`, `cargo clippy --all-targets -- -D warnings` and `cargo clippy --all-targets --all-features -- -D warnings` clean.

## Review Focus

1. Deleting the active profile hands over to a goals-first neighbour whose asks cannot be read: refused, as switching to it is. (Task 5)
2. A remainder carrying cents: every line is whole dollars and the lines still total the excess. (Task 2)
3. An overhead of zero with no asks, on a remainder below the Goals Floor: the splits still get their shares. (Task 2)
4. A pin with no frozen asks (imported, or older than this change): the plan reads them live. (Task 3)
5. A huge typed overhead: Goals takes the whole remainder, with no overflow. (Task 2)

---

### Task 1: Store the overhead on a profile

**Files:**
- Modify: `src/db/migration.rs` (append version 28), `src/db/split_profile.rs`
- Test: `mod tests` in both

**Interfaces:**
- Produces: `SplitProfile { id, name, active, goals_overhead: Option<Cents> }`; `split_profile::set_goals_overhead(db: &Db, id: SplitProfileId, overhead: Option<Cents>) -> Result<()>`; `split_profile::successor(db: &Db, id: SplitProfileId) -> Result<SplitProfile>`, the profile active once `id` is deleted.

- [ ] **Step 1: Write the failing tests** in `split_profile.rs`

```rust
#[test]
fn a_profile_starts_without_an_overhead_and_keeps_a_zero_apart_from_none() {
    let db = db::open_in_memory().unwrap();
    let id = active(&db).unwrap().id;
    assert_eq!(get(&db, id).unwrap().goals_overhead, None);
    set_goals_overhead(&db, id, Some(Cents::ZERO)).unwrap();
    assert_eq!(get(&db, id).unwrap().goals_overhead, Some(Cents::ZERO));
    set_goals_overhead(&db, id, None).unwrap();
    assert_eq!(get(&db, id).unwrap().goals_overhead, None);
}

#[test]
fn a_rename_keeps_the_overhead_and_a_new_profile_copies_it() {
    let db = db::open_in_memory().unwrap();
    let id = active(&db).unwrap().id;
    set_goals_overhead(&db, id, Some(Cents::from_dollars(200))).unwrap();
    rename(&db, id, "Goals First").unwrap();
    let copy = insert_active(&db, "Copy").unwrap();
    for id in [id, copy] {
        assert_eq!(get(&db, id).unwrap().goals_overhead, Some(Cents::from_dollars(200)));
    }
}

#[test]
fn the_successor_is_the_profile_a_delete_leaves_active() {
    let db = db::open_in_memory().unwrap();
    let first = active(&db).unwrap().id;
    let last = insert_active(&db, "Last").unwrap();
    let named = successor(&db, last).unwrap().id;
    assert_eq!(named, first);
    assert_eq!(delete(&db, last).unwrap(), named);
}
```

Also `an_overhead_that_is_negative_or_carries_cents_is_refused`: `Cents(-100)` and `Cents(20_050)` both error and leave `None`; an unknown id errors.

- [ ] **Step 2: Run** `cargo test --lib split_profile`. Expected: compile failure on `goals_overhead`.
- [ ] **Step 3: Implement.** Migration SQL, `data: None`:

```sql
ALTER TABLE split_profile ADD COLUMN goals_overhead_cents INTEGER
  CHECK (goals_overhead_cents >= 0)
```

Add the column to `select_split_profile!` and `from_row`. `insert_active` copies it inside its transaction. `delete` takes its next active profile from `successor`, which carries the refusals `delete` has now (unknown id, last profile).
- [ ] **Step 4: Run** `cargo test --lib db::`. Expected: PASS.
- [ ] **Step 5: Commit**, with the spec and this plan: `feat(db): store a goals overhead on a split profile`

### Task 2: The goals-first branch of the waterfall

**Files:**
- Modify: `src/calc/planning.rs`, `src/calc/AGENTS.md`; every `PlanSettings`/`PlanInputs`/`Plan` literal (`src/plan.rs`, `src/plan_rows.rs`, `src/tui/planning/test_support.rs`, `src/report/html/fixture.rs`)
- Test: `mod tests` in `src/calc/planning.rs`

**Interfaces:**
- Produces: `PlanSettings.goals_overhead: Option<Cents>`; `PlanInputs.goals_asks: Cents` (read only when there is an overhead); `Plan.goals_asks: Cents` (the input echoed); `Plan.to_split: Cents` (what the percentages are of: `remainder` with no overhead).

`settings_from_db` sets `goals_overhead: None` and `compute_restoring` sets `goals_asks: Cents::ZERO` until Task 3.

- [ ] **Step 1: Write the failing tests.** The helper gives a pinned payday with no bills or commitments, so `remainder == pinned`:

```rust
/// A payday whose remainder is `remainder`, under a goals-first profile
/// splitting 60 / 40.
fn goals_first(remainder: Cents, asks: i64, overhead: i64) -> (PlanSettings, PlanInputs) {
    let d = Cents::from_dollars;
    let settings = PlanSettings {
        bill_payment_cap: Cents::ZERO,
        mom_and_dad_annual: Cents::ZERO,
        goals_overhead: Some(d(overhead)),
        splits: vec![BasisPoints(6_000), BasisPoints(4_000)],
        ..plan_settings()
    };
    let inputs = PlanInputs {
        pinned_excess: Some(remainder),
        housing_monthly: vec![],
        other_bills_monthly: vec![],
        goals_asks: d(asks),
        ..plan_inputs()
    };
    (settings, inputs)
}

#[test]
fn goals_takes_its_asks_and_overhead_before_the_splits_divide_the_rest() {
    let d = Cents::from_dollars;
    for (remainder, goals, splits) in [
        (3_000, 1_100, [1_140, 760]),
        (1_100, 1_100, [0, 0]),
        (1_000, 1_000, [0, 0]),
        (500, 500, [0, 0]),
        (0, 0, [0, 0]),
    ] {
        let (settings, inputs) = goals_first(d(remainder), 900, 200);
        let plan = compute(&settings, &inputs).unwrap();
        assert_eq!(plan.lines.goals, d(goals), "of {remainder}");
        assert_eq!(plan.lines.splits, splits.map(d), "of {remainder}");
        assert_eq!(plan.to_split, d(remainder - goals));
        assert_eq!(plan.lines.total(), plan.excess_used);
    }
}

#[test]
fn an_overhead_of_zero_with_nothing_asked_leaves_the_splits_everything_under_the_floor() {
    let d = Cents::from_dollars;
    let (settings, inputs) = goals_first(d(100), 0, 0);
    let plan = compute(&settings, &inputs).unwrap();
    assert!(plan.remainder < settings.goals_floor);
    assert_eq!(plan.lines.splits, [60, 40].map(d));
    assert_eq!(plan.lines.goals, Cents::ZERO);
}
```

Further tests, same helper on $3,000 / 900 / 200 unless said:
  - `goals_keeps_the_percentage_the_splits_leave`: splits 50 / 40 give 950 and 760, Goals 1,290.
  - `goals_first_with_no_splits_gives_goals_everything`: Goals 3,000.
  - `a_gate_waits_behind_goals_in_a_goals_first_plan`: a gate needing 1,000 draws 1,000; splits 140 and 760; Goals 1,100.
  - `a_goals_first_remainder_with_cents_still_moves_whole_dollars`: `housing_monthly: vec![Cents(10_033)]`; every line `% 100 == 0` and the total equals `excess_used`.
  - `an_overhead_past_any_payday_takes_the_remainder_without_overflowing`: `goals_overhead: Some(Cents(i64::MAX))`; Goals 3,000, splits zero.
  - `an_owed_debt_is_absorbed_up_to_what_a_goals_first_payday_repays`: a remainder of 1,500 and 2,000 owed. With `absorbed = |l| l.splits[0].min(d(2_000))`, `plan.back_to_checking` is exactly 600. With `|l| l.goals.min(d(2_000))` it is at least 1,100 and at most `absorbed(&plan.lines)`.

- [ ] **Step 2: Run** `cargo test --lib calc::planning`. Expected: compile failure on the new fields.
- [ ] **Step 3: Implement.** In `compute`:
  - `reserve = Cents(asks.0.saturating_add(overhead.0))`; `held = reserve.min(remainder)` with an overhead, else zero; `to_split = remainder − held`.
  - The all-to-Goals branch applies only with no overhead, on `remainder <= goals_floor` as now.
  - Shares are taken of `to_split`, and `goals = held + goals_pct().of(to_split)`. Gates, caps and the plug are untouched.
  - In `compute_absorbing`, the `splits` predicate is true whenever there is an overhead, and `even` uses `all.to_split` in place of `all.remainder`.
- [ ] **Step 4: Run** `cargo test --lib`. Expected: PASS, existing assertions unchanged.
- [ ] **Step 5: Document** the branch in `src/calc/AGENTS.md`: the waterfall block, and why the floor does not apply (Goals is already first).
- [ ] **Step 6: Commit**: `feat(calc): fund goals before the splits when a profile sets an overhead`

### Task 3: Read the asks, and freeze them under a pin

**Files:**
- Modify: `src/plan.rs`, `src/fund.rs`, `src/db/setting.rs`, `src/report/mod.rs`, `src/tui/app/planning.rs`, `src/tui/app/funds.rs`, and `compute_from_db` callers in tests
- Test: `mod tests` in `src/plan.rs`, `src/tui/app/planning.rs`

**Interfaces:**
- Consumes: Tasks 1 and 2.
- Produces:
  - `key::PINNED_ASKS: Key<Cents> = Key::new("plan.pinned_asks_cents")`
  - `plan::compute_from_db(db, settings, today, adhoc)`, `plan::compute_restoring(db, settings, today, adhoc, restored)`, `plan::already_written(db, settings, today, adhoc, dates, rows)`, `fund::investment(db, today, adhoc)`: each gains `today: NaiveDate` before `adhoc`.
  - `plan::goals_asks(db: &Db, today: NaiveDate) -> Result<Cents>`: `PINNED_ASKS` when `PINNED_EXCESS` is also set, else the live `transfer::spread_asks(..).total()` over `recurring_txn::paydays`.
  - `plan::pin(db, excess, today)` keeps its signature.

- [ ] **Step 1: Write the failing tests** in `plan.rs`. The fixture `goals_first_db()` has a checking account, a savings account, one undated goal, and one goal dated so that it asks $900 on `today`; the active profile has a $200 overhead; split `Investment` is the Fund source.
  - `a_goals_first_plan_reads_its_asks_off_the_goals`: `plan.goals_asks == $900`, `plan.lines.goals == $1,100` on a $3,000 pinned remainder.
  - `a_pin_holds_the_asks_while_the_payday_is_allocated`: `pin`, compute; `goal::insert_allocation` of $900 to the dated goal; compute again. The two `Plan`s are equal. After `unpin`, `PINNED_ASKS` is unset and `plan.goals_asks` is below $900.
  - `a_pin_without_frozen_asks_reads_them_live`: set `PINNED_EXCESS` directly; `goals_asks` follows an allocation.
  - `pinning_with_unreadable_asks_still_pins_the_excess`: a taxed goal and no `TAX_RATE`; `pin` is `Ok`, `PINNED_EXCESS` set, `PINNED_ASKS` unset. Pin once with readable asks first, to show a stale total is cleared.
  - `unreadable_asks_fail_a_goals_first_plan_and_leave_a_percentage_plan_alone`: `compute_from_db` errors containing `goal::NO_TAX_RATE`; with the overhead cleared it is `Ok`.

  In `tui/app/planning.rs`: `a_second_pinned_goals_first_payday_is_warned_about_after_the_first_is_allocated`: pin, `t`, commit, commit the worksheets, `t` again; status contains `already carries matching rows`. The fixture has no bills and no `MOM_AND_DAD_ANNUAL`, so only lines that depend on the asks can match. In the same test, the Funds investment line is equal before and after the first payday.
- [ ] **Step 2: Run** `cargo test --lib plan`. Expected: compile failure on `PINNED_ASKS`.
- [ ] **Step 3: Implement.**
  - `settings_from_db` reads the active profile once, for its shares and its overhead.
  - `compute_restoring` calls `goals_asks` only when `settings.goals_overhead` is set, so a percentage profile never trips the strict read.
  - `pin` reads the live asks before opening its transaction, then sets `PINNED_ASKS` or clears it if that read failed. It must not reuse a frozen total. `unpin` clears it.
  - Add the key to the duplicate-names test in `setting.rs`, and doc-comment who writes it.
  - The TUI passes `self.today`; the report passes its `today`.
- [ ] **Step 4: Run** `cargo test`, then `cargo test --all-features`. Expected: PASS.
- [ ] **Step 5: Commit**: `feat(planning): plan goals-first profiles from the goals' asks`

### Task 4: Draw the Split block goals first

**Files:**
- Modify: `src/plan_rows.rs`, `src/tui/planning/target.rs`, `src/tui/app/planning.rs`, `src/tui/app/mod.rs`
- Test: `mod tests` in `src/plan_rows.rs`, `src/report/html/planning.rs`, `src/tui/app/mod.rs`

**Interfaces:**
- Consumes: `Plan.goals_asks`, `Plan.goals`, `PlanSettings.goals_overhead`.
- Produces: `Target::GoalsOverhead`, for which `is_money()` and `in_split_block()` are true and `counts_as_expense_key()` is `GOALS_FLOOR_COUNTS_AS_EXPENSE`. Its `write` arm bails until Task 5.

- [ ] **Step 1: Write the failing tests** in `plan_rows.rs`, computing the plan with Task 2's $3,000 / 900 / 200 / 60 / 40 figures:
  - `a_goals_first_block_leads_with_goals_its_asks_and_its_overhead`: rows after the heading are `Goals` 1,100 depth 1 `Extra::None`; `Asks` 900 depth 2 with no target; `Overhead` 200 depth 2 with `Target::GoalsOverhead`; then the splits with their percentages. No row is labelled `Goals Floor`.
  - `goals_first_shows_a_percentage_only_when_the_splits_leave_one`: splits 50 / 40 give Goals `Extra::Percent(1_000 bp)`.
  - `a_percentage_block_keeps_goals_last_and_draws_no_overhead`.
  - `a_marked_overhead_counts_the_level_rate_plus_itself`: level 850, overhead 200, only that mark set. `Expenses` is 1,100 (1,050 rounded up), and the Overhead row is counted with `Extra::Biweekly($1,050)`.
  - `a_marked_overhead_says_when_the_goals_were_not_read`: `goals_level: None` gives `Extra::Fault("goals unread")` and counts 200.

  In `report/html/planning.rs`: `the_page_draws_a_goals_first_block_in_the_screens_order`, following the neighbouring order test.
- [ ] **Step 2: Run** `cargo test --lib plan_rows`. Expected: compile failure on `GoalsOverhead`.
- [ ] **Step 3: Implement.**
  - `COUNTABLE_AS_EXPENSE` stays at three: `expense_constants` returns `GoalsFloor` for the shared key, and `rows` applies that mark to whichever of the two rows is drawn. Extend `every_countable_constant_is_in_the_countable_list` to say `GoalsOverhead` shares that key.
  - `counted_biweekly` counts overhead plus level when there is an overhead.
  - `COUNTABLE_ROWS` reads: `only a bill, the Cap, Mom & Dad's Annual and the Goals Floor or Overhead count towards Biweekly Expenses`.
  - `d` on the Overhead row says `Goals cannot be deleted`; its footer hint is `GoalsSplit`'s plus ` · f expense`.
- [ ] **Step 4: Run** `cargo test`, then `cargo test --all-features`. Expected: PASS.
- [ ] **Step 5: Commit**: `feat(planning): draw goals ahead of the splits in a goals-first profile`

### Task 5: Edit the overhead, and refuse a plan that cannot be drawn

**Files:**
- Modify: `src/plan.rs`, `src/tui/planning/target.rs`, `src/tui/app/planning.rs`, `src/tui/app/mod.rs`, `src/tui/modal.rs`, `src/tui/help.rs`, `README.md`, `AGENTS.md`, `src/tui/AGENTS.md`
- Test: `mod tests` in `src/tui/planning/target.rs`, `src/tui/app/planning.rs`; the demo modal sweep in `src/tui/app/mod.rs`

**Interfaces:**
- Consumes: `split_profile::{set_goals_overhead, successor}`, `plan::goals_asks`, `Target::GoalsOverhead`.
- Produces: `plan::ensure_plannable(db: &Db, overhead: Option<Cents>, today: NaiveDate) -> Result<()>`: `Ok` with no overhead, else the error `goals_asks` gives.

- [ ] **Step 1: Write the failing tests.** In `target.rs`:

```rust
#[test]
fn an_overhead_is_typed_as_whole_dollars_and_cleared_by_a_blank() {
    let db = db::open_in_memory().unwrap();
    let today = day(2026, 8, 14);
    let held = || split_profile::active(&db).unwrap().goals_overhead;
    for (raw, stored) in [
        ("200", Some(Cents::from_dollars(200))),
        ("0", Some(Cents::ZERO)),
        ("  ", None),
    ] {
        Target::GoalsOverhead.write(&db, today, raw).unwrap();
        assert_eq!(held(), stored, "{raw:?}");
    }
    for raw in ["-5", "200.50", "lots"] {
        assert!(Target::GoalsOverhead.write(&db, today, raw).is_err(), "{raw:?}");
        assert_eq!(held(), None, "{raw:?}");
    }
}
```

  In `tui/app/planning.rs`, by key presses:
  - `e_on_goals_sets_an_overhead_and_a_blank_returns_to_percentages`: from the Goals row, `e`, type `200`, `Enter`; the block leads with Goals. `e` on the Overhead row opens prefilled `200.00`; clear it, `Enter`; Goals is last again.
  - `switching_profile_changes_which_plan_is_drawn`: a percentage profile and a goals-first one; `→` then `←` returns the original `Plan`.
  - `a_goals_first_profile_that_cannot_be_priced_is_not_switched_to`: a taxed goal with no rate; `→` leaves the active profile alone, and the status contains `goal::NO_TAX_RATE`.
  - `deleting_a_profile_does_not_land_on_one_that_cannot_be_priced`: same fixture; `d` on the active percentage profile's heading opens no dialog and gives the same status.
  - `an_overhead_is_refused_while_the_goals_cannot_be_priced`: the form stays open and nothing is stored.
- [ ] **Step 2: Run** `cargo test --lib planning`. Expected: FAIL, since `write` bails.
- [ ] **Step 3: Implement.**
  - `e` on `GoalsSplit` or `GoalsOverhead` opens `ValueForm::money("Overhead", ..)` for `ValueTarget::Planning(Target::GoalsOverhead)`, prefilled from the active profile, blank when it has none.
  - `write` parses, calls `ensure_plannable`, then stores.
  - `cycle_split_profile` and `open_split_profile_delete` call `ensure_plannable` on the profile that would become active and put a refusal on the status line.
  - Add the overhead form to the demo modal sweep, and the key to Help.
- [ ] **Step 4: Update docs.**
  - `README.md`, Planning section: what a goals-first profile does, `e` on `Goals`, `0` against blank, that the Goals Floor does not apply, that a pin holds the asks, and `f` on Overhead.
  - `AGENTS.md`, waterfall invariants: null overhead means percentages while zero means goals first; `PINNED_ASKS` moves only through `plan::pin`/`unpin`, and why; every path that changes the active profile owes `ensure_plannable`.
  - `src/tui/AGENTS.md`: the Goals row's `e` opens the overhead, replacing "nothing on it can be edited".
- [ ] **Step 5: Run** `cargo test`, `cargo test --all-features`, both clippy commands and `cargo fmt --check`. Expected: clean. Then, if `MM_WORKBOOK` and `MM_ACCOUNTS` are set, `MM_REQUIRE_WORKBOOK=1 cargo test --features import`; if they are not, report that the workbook tests were skipped.
- [ ] **Step 6: Commit**: `feat(planning): set a goals overhead from the Split block`
