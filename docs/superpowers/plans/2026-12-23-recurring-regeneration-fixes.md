# Recurring Regeneration Fixes Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** `g` on a recurring transaction writes each scheduled payment exactly once: never a second
row for one already in the ledger, and never short of the payment its End date allows.

**Architecture:** All three defects are in `regenerate_within` and `horizon` in
`src/recurring_txn.rs`. `db::recurring_txn` changes only in what it reports about owned rows.
`calc::schedule` and `calc::paycheck` keep their behaviour.

**Tech Stack:** Rust, rusqlite (only in `src/db/`), chrono.

**Spec:** none; the defects and the rules that settle them are stated per task.

## Global Constraints

- No migration and no schema change.
- `rusqlite` is named only in `src/db/`; `src/recurring_txn.rs` reaches rows through `db::recurring_txn`.
- History is never rewritten: no row dated before `today` is deleted, released or re-dated.
  (Adopting an unowned row on the weekend due date, as the code does, stays as it is.)
- Regenerating twice produces identical rows. Every new test regenerates a second time and asserts it.
- `schedule::occurrences` and `schedule::occurrences_due` keep their semantics: the window is tested
  against the landed date. `calc::paycheck` depends on it.
- Never weaken or delete an existing test. If one contradicts a task, stop and report it.
- Comments and docs describe the code as it is, never how it got there: no "previously", "changed to".
- Test names are full sentences describing the scenario. Fixtures use the AGENTS.md vocabulary
  (`CHK`/`Everyday`, `SAV`/`Rainy Day`, `CC1`/`Card One`, `CC2`/`Card Two`) and round invented amounts.
- `cargo clippy --all-targets -- -D warnings` and
  `cargo clippy --all-targets --all-features -- -D warnings` are both clean.
- Commit with the `jluszcz:commit` skill, on the branch already checked out. Do not push.

---

### Task 1: An owned row on a past weekend due date accounts for its occurrence

**Files:**
- Modify: `src/recurring_txn.rs` (`regenerate_within`; tests in its `mod tests`, beside
  `an_owned_correction_on_the_weekend_due_date_still_accounts_for_it`)

**Defect:** `owned_dates(.., today)` reads rows from `today`, but an occurrence due on Saturday and
landing on Monday is still in the window on Sunday and Monday. A row owned on the Saturday is not
read, `adopt` refuses it because it is owned, and a second row is inserted on the Monday.

**Rule:** Read owned rows from the earliest `due` among this run's occurrences, or `today` if that is
earlier. This means computing the occurrences before reading the owned rows. The wider read only
answers "is this occurrence accounted for"; the stranded set in step 1b takes only rows dated `today`
or later, so nothing in the past is released.

- [ ] **Step 1: Write the failing tests.** The November mortgage is due Sunday 2026-11-01 and lands
  Monday 2026-11-02. Each writes an unowned `Mortgage` row on 2026-11-01 and regenerates at `today()`
  so it is adopted.
  - `a_row_owned_on_a_weekend_due_date_now_past_is_not_paid_again_on_the_monday`: regenerate with
    today = 2026-11-02 -> exactly one owned row among 11-01 and 11-02, and it is the 11-01 one.
  - `a_correction_owned_on_a_weekend_due_date_now_past_is_not_paid_again`: the same with the row
    written at `-300_000` cents, so it is adopted as `edited`; it stays owned, edited and at its amount.
  - `a_past_row_off_the_schedule_is_never_released`: with an anchor on Saturday 2026-08-15 and
    today = Monday 2026-08-17, a row the rule owns on Sunday 2026-08-16 (adopt it directly with
    `recurring_txn::adopt`, at an amount that marks it edited) is still owned after regenerating, and
    `released` is 0.
- [ ] **Step 2: Run** `cargo test --lib recurring_txn::tests` and see the first two fail with two rows.
- [ ] **Step 3: Implement.** Document the why at the read: a row on the due day is behind today by
  the time its occurrence lands.
- [ ] **Step 4: Run** the same command, then the full suite and both clippy commands.
- [ ] **Step 5: Commit.**

### Task 2: A generated row moved to another account accounts for its occurrence

**Files:**
- Modify: `src/db/recurring_txn.rs` (`owned_dates` and its two tests)
- Modify: `src/recurring_txn.rs` (`regenerate_within`; tests beside
  `a_transfer_missing_one_leg_gets_only_that_leg_back`)
- Modify: `AGENTS.md` ("Ownership is per `(date, account)`" under *Recurring transactions*)

**Defect:** Accounted-for legs are matched on `(date, account)`. Editing a generated row's account in
the ledger keeps its owner and date, so it is not stranded, but it matches no leg, and the payment is
written again on the original account.

**Rule:** Match owned rows to legs per occurrence, over the owned rows on either of its dates (`due`
or `lands`). Each row accounts for at most one leg and each leg takes at most one row:
1. A row on a leg's own account and of that leg's sign takes that leg, if it is still free. The sign
   matters because step 1 has already deleted the unedited legs: a leg moved onto the other leg's
   account is alone there, and by account alone it would take the wrong one.
2. Each row left over takes a leg that is still free, preferring one whose account has the same
   `Kind` as the row's account and whose amount has the same sign, then the one on the row's own
   account (a leg corrected to zero has no sign to match), then the first free leg in `legs` order.
3. Only legs still free are adopted or inserted.

Put the matching in its own function that returns the free legs. `owned_dates` must also report each
row's `cents`; give it a small named struct and a name that fits what it returns, and update its
callers and docs. Account kinds come through `account::get`.

A transfer with one leg deleted by hand still gets only that leg back.

- [ ] **Step 1: Write the failing tests.** Move rows with `txn::update`, as
  `a_rule_owned_row_moved_off_its_occurrence_is_released_rather_than_duplicated` does.
  - `a_generated_row_moved_to_another_account_is_not_written_again_on_the_first`: a `CC1` monthly
    subscription; move September's row to `CC2` -> one row for that date, on `CC2`, still owned.
  - `a_transfers_leg_moved_to_another_account_is_not_written_again`: `CHK` to `CC1`; move the cash leg
    to `SAV` -> two rows on that date, on `SAV` and `CC1`. Also the card leg moved to `CC2`.
  - `a_transfer_with_one_leg_moved_and_the_other_deleted_gets_the_deleted_one_back`: `CHK` to `CC1`;
    move the card leg to `CC2` and delete the cash leg -> `CHK` is written back and `CC1` is not.
  - `a_transfers_leg_moved_onto_the_other_legs_account_is_not_written_again`: `CHK` to `SAV`; move the
    `CHK` leg to `SAV` -> two rows on that date, both on `SAV`.
  - `a_transfers_leg_corrected_to_zero_still_accounts_for_its_own_leg`: `CHK` to `SAV`; correct the
    `SAV` leg to zero -> the zero row stays on `SAV` and `CHK` alone is written back.
- [ ] **Step 2: Run** `cargo test --lib recurring_txn` and see them fail with an extra or wrong row.
- [ ] **Step 3: Implement**, and state the rule in AGENTS.md in place of the `(date, account)`
  sentence: one or two sentences, naming the function that holds it.
- [ ] **Step 4: Run** the same command, then the full suite and both clippy commands.
- [ ] **Step 5: Commit.**

### Task 3: An End date on a weekend keeps its final payment

**Files:**
- Modify: `src/recurring_txn.rs` (`horizon`, `regenerate_within`, `extend_all`; tests beside
  `a_rules_own_horizon_cuts_the_run_short`)
- Modify: `AGENTS.md` (the "`horizon` is a cap" bullet)

**Defect:** The End date is used as the last *landed* date, so a payment due on a Saturday End date,
landing the Monday after, is never written.

**Rule:** End caps the date a payment is *due*; the rolling window, `generate_through` and the
ten-year ceiling cap the date it *lands*.
- `horizon` returns `min(reach, business_day::on_or_after(end))`, so step 1b's bound also covers the
  days between a weekend End and the Monday.
- `regenerate_within` keeps only occurrences with `due <= end`. Without this, one due on the Sunday or
  Monday after a Saturday End would get in through the later bound.
- `extend_all` counts a recurring transaction as ended only when `on_or_after(end) < today`: on the
  Monday its final payment lands, there is still a row to write.

- [ ] **Step 1: Write the failing tests.** 2026-08-15 is a Saturday.
  - `a_payment_due_on_a_weekend_end_date_is_still_written_on_the_monday`: monthly, anchored
    2026-07-15, End 2026-08-15, today 2026-08-01 -> one row on 2026-08-17.
  - `a_payment_due_after_a_weekend_end_date_is_not_written`: monthly, anchored Monday 2026-08-17, End
    Saturday 2026-08-15, today 2026-08-01 -> no rows. Repeat anchored Sunday 2026-08-16.
  - `extending_on_the_monday_after_a_weekend_end_writes_the_final_payment`: anchored 2026-07-15, End
    2026-08-15, `extend_all` until 2026-12-01 with today 2026-08-17 -> `extended` 1, `ended` 0, one
    row on 2026-08-17. With today 2026-08-18 -> `extended` 0, `ended` 1, no rows.
- [ ] **Step 2: Run** `cargo test --lib recurring_txn::tests` and see the first and third fail.
- [ ] **Step 3: Implement**, updating the docs on `horizon`, `Extended::ended` and `extend_all`, and
  the AGENTS.md bullet, to say which date each cap applies to.
- [ ] **Step 4: Run** the same command, then the full suite and both clippy commands.
- [ ] **Step 5: Commit.**
