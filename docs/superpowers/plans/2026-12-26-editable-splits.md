# Editable Splits Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Replace the three hardcoded Planning splits with a list the owner can add to, rename, reorder and delete from, with Goals as the permanent remainder.

**Architecture:** `calc::planning` takes an ordered list of percentages and returns amounts in the same order. Two new tables, `split` and `split_share`, hold the list and each profile's percentages. `plan_line::Line::Split` replaces the three fixed variants, and the screens, transfers, archive check and import read the list.

**Tech Stack:** Rust, rusqlite (only in `src/db/`), ratatui (only in `src/tui/`).

**Spec:** `docs/superpowers/specs/2026-12-26-editable-splits-design.md`

## Global Constraints

- No floats, and no database types in `calc`. Money is `Cents`, shares are `BasisPoints`.
- No real balances, institutions, account codes or identifying goal names in any tracked file. Fixtures use the vocabulary in `AGENTS.md`.
- A split name is trimmed, at most `gate::NAME_LIMIT` (18) characters, and unique in any case across splits, gates and the other Planning lines.
- Each share is 0 to 100%, and a profile's total is at most 100%.
- The migrated list is Future Housing, Retirement, Investment, in that order, with Investment the Fund source.
- Nothing after the import identifies a split by name.
- The gates never draw from Goals.
- Comments describe the code as it is. Documentation lands in the same commit as the behavior it describes.
- Commit with the `jluszcz:commit` skill, on `editable-splits`, with no `Co-Authored-By`.
- Each task ends with these all passing: `cargo test`, `cargo test --all-features`, `cargo clippy --all-targets -- -D warnings`, `cargo clippy --all-targets --all-features -- -D warnings`.
- Arm 27 is written in Task 2 and extended in Task 3. Do not open the real database with this branch until Task 3 is committed.

## Review Focus

- Adding a split when the shares already total 100%: refused with the total in the message, the form stays open, and nothing is written. (Task 5)
- Deleting the last row under the cursor, down to zero splits: the screen draws, the cursor lands on a real row, and `a` still adds a split. (Task 5)
- A payday where a split is a withdrawal, under `--demo`: the split name is masked on the confirmation, and the ledger row stores the real name. (Task 3)
- Two profiles, then reorder: the active profile's gates drain in the new order, and neither profile's percentages move. (Task 5)
- `--replace` where two new goals share the old destination's name: the split becomes a withdrawal and is reported, rather than pointed at either. (Task 4)

## File Structure

| File | Responsibility |
|---|---|
| `src/calc/planning.rs` | The waterfall over an ordered list of shares |
| `src/db/split.rs` (new) | The `split` and `split_share` tables: list, shares, order, destination, Fund source |
| `src/db/split_profile.rs` | Profile name and active flag only |
| `src/db/migration.rs` | Arm 27 |
| `src/plan_line.rs` | `Line::Split`, `Destination::Split`, `Names` for every line |
| `src/plan.rs` | Settings read, and the share and name checks that span tables |
| `src/transfer.rs`, `src/archive.rs`, `src/fund.rs` | Resolve destinations and the Fund source from the list |
| `src/plan_rows.rs` | The Split block's rows |
| `src/tui/planning/split.rs` (new) | The split form |
| `src/tui/destination.rs` | Accounts as choices |
| `src/tui/fund_source.rs` (new) | The list `s` opens on Funds |
| `src/import/mod.rs`, `src/import/savings.rs`, `src/bin/mm.rs` | First import, `--replace`, and what is printed |

---

### Task 1: The waterfall divides a list

**Files:** Modify `src/calc/planning.rs`, `src/plan.rs`, `src/plan_line.rs`, `src/plan_rows.rs`, and any reader of the old fields the compiler names. Test: `mod tests` in `src/calc/planning.rs`.

**Interfaces, produced:**
- `PlanSettings.splits: Vec<BasisPoints>` replaces `future_housing_pct`, `retirement_pct`, `investment_pct`.
- `Lines.splits: Vec<Cents>` and `Plan.splits: Vec<Cents>` replace the three fields on each. `Lines` is `Clone`, no longer `Copy`.
- `Plan.lines.splits.len() == settings.splits.len()` always, including below the Goals Floor. `Plan.shortfall.splits` has the same length, all zero.

- [ ] **Step 1: Write the failing tests.** Build on the module's existing settings and inputs helpers.

```rust
#[test]
fn with_no_splits_goals_takes_the_whole_remainder_and_gates_draw_nothing()
// splits: vec![], one gate short by $500, remainder past the floor
// plan.lines.splits.is_empty(); plan.lines.gates == [ZERO; GATES];
// plan.goals == plan.remainder; plan.lines.total() == plan.excess_used

#[test]
fn gates_empty_the_first_split_before_touching_the_second()
// splits 10% / 10% / 10% / 10%, a gate needing one and a half shares
// lines.splits == [0, half, full, full]; the gate line is its whole need

#[test]
fn one_split_at_a_hundred_percent_leaves_goals_only_the_flooring()
// lines.splits[0] == remainder floored; total() == excess_used

#[test]
fn a_debt_is_absorbed_with_no_splits_at_all()
// compute_absorbing, splits: vec![], absorbed = |l| l.goals: back_to_checking == owed

#[test]
fn four_splits_with_goals_at_zero_never_absorb_more_than_they_repay()
// four at 2_500 bp, every split repaying: back_to_checking <= sum of lines.splits
```

- [ ] **Step 2: Run** `cargo test --lib calc::planning`. Expected: does not compile, no field `splits`.
- [ ] **Step 3: Implement.** `goals_pct` is `ONE` less the sum, saturating. Each share is capped by what the earlier ones left. `draw` runs over the `Vec` in order. `even_split` folds over `settings.splits`, giving 1 when it is empty.
- [ ] **Step 4: Adapt the callers.** Until Task 3, the list is always `[future_housing, retirement, investment]`, and `Line::amount` reads index 0, 1 and 2. No displayed figure changes.
- [ ] **Step 5: Run** the full checks from Global Constraints. Expected: PASS, with existing waterfall assertions changed only in how they name a field.
- [ ] **Step 6: Commit** `refactor(calc): divide the remainder over a list of splits`.

### Task 2: The `split` tables

**Files:** Create `src/db/split.rs`. Modify `src/db/migration.rs`, `src/db/id.rs`, `src/db/mod.rs` (`PRESERVED_TABLES` gains `split` and `split_share`). Test: `mod tests` in `split.rs` and `migration.rs`.

**Interfaces, produced:**

```rust
row_id!(SplitId, "split");

pub enum Destination { Withdrawal, Goal(GoalId), Account(AccountId) }   // Copy
pub struct Split { pub id: SplitId, pub name: String, pub destination: Destination, pub fund_source: bool }

pub fn list(db: &Db) -> Result<Vec<Split>>;                              // by sort, then id
pub fn get(db: &Db, id: SplitId) -> Result<Split>;                       // missing is an error
pub fn shares(db: &Db, profile: SplitProfileId) -> Result<Vec<(Split, BasisPoints)>>; // list order, absent = 0
pub fn insert(db: &Db, name: &str) -> Result<SplitId>;                   // appended, no destination
pub fn rename(db: &Db, id: SplitId, name: &str) -> Result<()>;
pub fn set_share(db: &Db, profile: SplitProfileId, id: SplitId, bp: BasisPoints) -> Result<()>;
pub fn copy_shares(db: &Db, from: SplitProfileId, to: SplitProfileId) -> Result<()>;
pub fn set_destination(db: &Db, id: SplitId, to: Destination) -> Result<()>;
pub fn set_fund_source(db: &Db, id: Option<SplitId>) -> Result<()>;      // own transaction
pub fn reorder(db: &Db, id: SplitId, position: usize) -> Result<()>;     // own transaction, renumber_sort
pub fn delete(db: &Db, id: SplitId) -> Result<()>;                       // own transaction, deletes its shares
```

`set_fund_source` clears `key::PINNED_INVESTMENT` when the source changes, and `delete` clears it when the split was the source. Both do so in the same transaction. `set_destination` with an account calls `account::ensure_open`. `insert`, `rename`, `set_share`, `copy_shares` and `set_destination` open no transaction.

Schema, arm 27:

```sql
CREATE TABLE split (
  id INTEGER PRIMARY KEY,
  name TEXT NOT NULL CHECK (length(trim(name)) > 0),
  sort INTEGER NOT NULL,
  goal_id INTEGER REFERENCES goal(id),
  account_id INTEGER REFERENCES account(id),
  fund_source INTEGER NOT NULL DEFAULT 0 CHECK (fund_source IN (0, 1)),
  CHECK (goal_id IS NULL OR account_id IS NULL)
);
CREATE UNIQUE INDEX split_name ON split (name COLLATE NOCASE);
CREATE UNIQUE INDEX split_one_fund_source ON split (fund_source) WHERE fund_source = 1;
CREATE TABLE split_share (
  split_profile_id INTEGER NOT NULL REFERENCES split_profile(id),
  split_id INTEGER NOT NULL REFERENCES split(id),
  bp INTEGER NOT NULL CHECK (bp BETWEEN 0 AND 10000),
  PRIMARY KEY (split_profile_id, split_id)
);
```

- [ ] **Step 1: Write the failing migration tests**, stopping the chain at arm 26 the way `at_split_profile_arm` does.

```rust
fn the_split_arm_carries_every_profiles_shares_and_each_destination()
// two profiles 3000/2000/1000 and 1000/4000/2000; planning.goal.down_payment_id = a goal;
// planning.account.retirement_id = an account; investment unset
// -> names in order, both profiles' shares, Goal / Account / Withdrawal, Investment the source
fn the_split_arm_refuses_a_destination_naming_a_row_that_is_gone()
// planning.goal.down_payment_id = 999 -> Err whose text contains "planning.goal.down_payment_id"
```

- [ ] **Step 2: Write the failing `split.rs` tests:** `an_absent_share_reads_as_zero`, `deleting_a_split_takes_its_share_from_every_profile_and_leaves_the_others`, `reordering_changes_no_share`, `only_one_split_is_the_fund_source_and_none_is_allowed`, `changing_the_fund_source_clears_the_pinned_investment`, `renaming_leaves_the_pinned_investment`, `an_archived_account_is_refused_as_a_destination`, `a_missing_id_is_an_error`.
- [ ] **Step 3: Run** `cargo test --lib split`. Expected: does not compile.
- [ ] **Step 4: Implement.** The arm's `data` half creates the three splits and copies shares and destinations. In this task it leaves the old columns and settings alone. Follow `split_profile.rs` for the `select_*!` idiom.
- [ ] **Step 5: Run** the full checks. Expected: PASS, including `every_table_the_schema_creates_is_either_cleared_or_deliberately_kept`.
- [ ] **Step 6: Commit** `feat(db): add the split and split_share tables`.

### Task 3: Everything reads the list

**Files:** Modify `src/plan_line.rs`, `src/gate.rs`, `src/plan.rs`, `src/plan_rows.rs`, `src/transfer.rs`, `src/archive.rs`, `src/fund.rs`, `src/db/split_profile.rs`, `src/db/migration.rs`, `src/db/mod.rs`, `src/import/mod.rs`, `src/import/savings.rs`, `src/report/`, `src/tui/planning/`, `src/tui/app/planning.rs`, `src/test_support.rs`, `tests/planning_from_workbook.rs`, `AGENTS.md`, `src/calc/AGENTS.md`.

**Interfaces, consumed:** Tasks 1 and 2. **Produced:**

```rust
// plan_line
pub enum Line { Bills, CurrentHousing, Goals, Gate(Gate), MomAndDad, Split { id: SplitId, index: usize } }
pub enum Destination { Goal(Key<GoalId>), Split(SplitId), Spread }       // Account(Key) goes
impl Line {
    pub fn all(splits: &[Split]) -> Vec<Line>;   // Bills, CurrentHousing, Goals, gates, MomAndDad, splits
    pub fn amount(self, lines: &Lines) -> Cents; // lines.splits[index]
}
pub struct Names { pub gates: gate::Names, splits: Vec<Split> }
impl Names {
    pub fn load(db: &Db) -> Result<Names>;
    pub fn stored(&self, line: Line) -> &str;    // what a ledger row and an error check read
    pub fn drawn(&self, line: Line) -> String;   // owner-typed names through demo::text
}
// transfer
Row::Withdrawal { line: Line, label: String, cents: Cents }              // label is Names::stored
// plan
pub fn check_shares(shares: &[(String, BasisPoints)]) -> Result<()>;
pub fn check_line_name(db: &Db, name: &str, except: Option<Line>) -> Result<String>; // trimmed; gate::rename uses it too
// plan_rows
Target::Split(SplitId)                                                   // replaces the three *Pct variants
// split_profile
pub struct SplitProfile { pub id: SplitProfileId, pub name: String, pub active: bool }
pub fn insert(db: &Db, name: &str) -> Result<SplitProfileId>;            // no shares
pub fn insert_active(db: &Db, name: &str) -> Result<SplitProfileId>;     // copies the active profile's shares
// test_support
pub fn split_named(db: &Db, name: &str) -> SplitId;
```

`Line::label` goes, since a split has no static name. `Split::index` is the position in the list the plan was computed from, so a caller builds `Line::all` from the same read.

- [ ] **Step 1: Write the failing tests.**

```rust
// transfer: a_withdrawn_split_is_masked_when_drawn_and_stored_under_its_real_name
// transfer: a_split_naming_a_closed_goal_stops_a_payday_that_moves_money_through_it
// transfer: a_goal_a_split_names_is_left_out_of_the_goals_spread
// transfer: a_pinned_payday_records_what_the_fund_source_carried   (source = Retirement, not Investment)
// fund:     with_no_fund_source_there_is_no_planned_line_and_the_account_still_answers
// archive:  an_account_a_split_lands_in_cannot_be_archived         (message names the split)
// plan:     a_name_is_refused_in_any_case_against_splits_gates_and_the_fixed_lines
// plan_rows: the_split_block_lists_the_splits_in_order_with_goals_last
// migration: the_split_arm_drops_the_share_columns_and_the_three_destination_settings
```

- [ ] **Step 2: Run** `cargo test --lib`. Expected: does not compile.
- [ ] **Step 3: Extend arm 27:** drop the three `split_profile` columns, and delete `planning.goal.down_payment_id`, `planning.account.retirement_id` and `planning.account.investment_id`.
- [ ] **Step 4: Move the readers.** `plan::settings_from_db` fills `splits` from `split::shares` of the active profile. `split_profile::delete` deletes the profile's shares first. `record_investment` and `fund::investment` follow `fund_source`. Demo confirmation text in `tui/planning/confirm.rs` uses `Names::drawn`.
- [ ] **Step 5: Keep the import working.** `clear_imported_data` sets every `split.goal_id` to NULL before deleting goals. `F25:F27` and the Down Payment match write to the splits named `Future Housing`, `Retirement` and `Investment` when all three exist. Task 4 finishes the rules.
- [ ] **Step 6: Keep the screen working.** `e` on a split still types its percentage alone, through `Target::write`. The destination list still offers goals only, but now for every split, and writes `split::set_destination`.
- [ ] **Step 7: Update the docs** that name the three splits as fixed, including the `FutureHousing` key bullet and the `split_profile` bullet in `AGENTS.md`.
- [ ] **Step 8: Run** the full checks. Then, with the values from the owner, run `MM_REQUIRE_WORKBOOK=1 MM_WORKBOOK=… MM_ACCOUNTS=… cargo test --features import`. Expected: PASS. If the owner has not supplied them, say this was not run.
- [ ] **Step 9: Commit** `refactor(planning): read the splits from their table`.

### Task 4: Import rules

**Files:** Modify `src/import/mod.rs`, `src/import/savings.rs`, `src/bin/mm.rs`, `src/import/AGENTS.md`, `README.md`.

**Interfaces, produced:** `import::Splits { pub sheet_skipped: bool, pub now_withdrawals: Vec<String> }`, held by both `Report::AccountsOnly` and `Full` as `splits`.

- [ ] **Step 1: Write the failing tests.**

```rust
// a_first_import_fills_the_three_original_splits_and_points_future_housing
// a_first_import_over_a_customized_list_keeps_it_and_says_the_sheet_was_skipped
// a_replace_keeps_a_deleted_retirement_deleted_and_every_share
// a_replace_reconnects_a_split_to_the_one_new_goal_with_the_old_ones_name
// a_replace_with_two_goals_of_that_name_makes_the_split_a_withdrawal_and_names_it
// a_replace_with_nothing_imported_reads_the_sheets_splits
// a_replace_keeps_account_destinations_and_the_fund_source
```

- [ ] **Step 2: Run** `cargo test --features import --lib import`. Expected: the customized-list and reconnect tests FAIL.
- [ ] **Step 3: Implement.** Take `had_data = db::has_imported_data(db)?` before the clear. With it false, the sheet applies only when the list's names are exactly the three originals. With it true, the sheet's percentages and Down Payment match are ignored. Read each split's goal name before the clear, and reconnect after `savings::import` on an exact name match with exactly one open goal. A run that stops at `AccountsOnly` reports the splits it left unconnected.
- [ ] **Step 4: Print** from `mm.rs`: `kept your own splits; the sheet's percentages were not read` and `{name} is now a withdrawal: its goal was not found again`.
- [ ] **Step 5: Run** the full checks and the workbook tests as in Task 3. Expected: PASS.
- [ ] **Step 6: Commit** `feat(import): keep the owner's splits across a replace`.

### Task 5: Edit the list on Planning

**Files:** Create `src/tui/planning/split.rs`. Modify `src/tui/app/planning.rs`, `src/tui/modal.rs`, `src/tui/planning/target.rs`, `src/plan_rows.rs`, `src/tui/help.rs`, `src/tui/AGENTS.md`, `README.md`.

**Interfaces, produced:** `SplitForm::add()`, `SplitForm::edit(&Split, BasisPoints)` with fields `Name` and `Share`; `Modal::Split(SplitForm)`; `Confirm::DeleteSplit(SplitId)`; `Target::GoalsSplit`, the selectable Goals row. `Target::in_split_block` is true for `SplitProfile`, `Split(_)` and `GoalsSplit`.

- [ ] **Step 1: Write the failing key tests** in `src/tui/app/planning.rs`.

```rust
// a_on_a_split_or_on_goals_adds_a_split_last_at_zero_in_the_other_profiles
// a_on_the_split_heading_still_adds_a_profile
// e_on_a_split_opens_on_its_percentage_and_writes_both_fields
// a_share_taking_the_total_past_a_hundred_keeps_the_form_open_and_writes_nothing
//     total 100, add 5 -> status contains "105%", split::list unchanged
// d_on_a_split_moves_its_share_to_goals_in_every_profile
// the_delete_confirmation_says_when_the_split_is_the_fund_source
// d_and_e_on_goals_are_refused_with_a_message
// shift_down_moves_a_split_and_the_gates_drain_in_the_new_order      (two profiles; shares unmoved)
// deleting_every_split_leaves_a_screen_that_can_add_one
// arrows_change_profile_from_a_split_and_from_goals
```

And in `src/plan_rows.rs`: `an_unmet_gate_says_so_when_no_split_has_a_share`, for zero splits and for all at 0%, and absent when one split has a share.

- [ ] **Step 2: Run** `cargo test --lib planning`. Expected: does not compile.
- [ ] **Step 3: Implement.** Follow `planning/bill.rs` for the form and `move_gate` for the move. Name and share are checked by `plan::check_line_name` and `plan::check_shares`, and written in one transaction. The gate row carries `Extra::Fault("no split funds it")`.
- [ ] **Step 4: Copy.** Delete label: `{name}  {share}% · goes to Goals in every profile`, with ` · Funds loses its amount` appended for the Fund source. Goals refusals: `Goals takes what the splits leave` for `e`, and `Goals cannot be deleted` for `d`. Move refusal: `only a gate or a split has a place to move`.
- [ ] **Step 5: Update** the Planning help entries, the Split block bullet in `src/tui/AGENTS.md`, and the README's split section.
- [ ] **Step 6: Run** the full checks. Expected: PASS, including `no_panel_entry_runs_longer_than_a_glance`.
- [ ] **Step 7: Commit** `feat(planning): add, edit, move and delete splits`.

### Task 6: Accounts as destinations

**Files:** Modify `src/tui/destination.rs`, `src/tui/app/planning.rs`, `src/tui/planning/view.rs`, `src/tui/AGENTS.md`.

**Interfaces, produced:** `Choice::Account { id: AccountId, name: String, current: bool }`; `Chooser::with_accounts(self, Vec<(AccountId, String)>, current: Option<AccountId>) -> Chooser`.

- [ ] **Step 1: Write the failing tests:** `a_split_is_offered_open_cash_accounts_but_not_checking_or_an_archived_one`, `a_fixed_line_is_offered_goals_only`, `the_list_opens_on_the_account_the_split_already_names`, `choosing_an_account_sends_the_splits_money_there_on_the_next_payday`, `search_matches_an_account_by_name`.
- [ ] **Step 2: Run** `cargo test --lib destination`. Expected: FAIL.
- [ ] **Step 3: Implement.** Order is the current choice, the withdrawal, accounts, then goals. Account names go through the existing mask and tint rules in `src/tui/AGENTS.md`.
- [ ] **Step 4: Run** the full checks. Expected: PASS.
- [ ] **Step 5: Commit** `feat(planning): let a split land in a cash account`.

### Task 7: Choose the Fund source on Funds

**Files:** Create `src/tui/fund_source.rs`. Modify `src/tui/app/funds.rs`, `src/tui/fund.rs`, `src/fund.rs`, `src/tui/modal.rs`, `src/tui/help.rs`, `src/tui/AGENTS.md`, `README.md`.

**Interfaces, produced:** `fund::Investment` gains `source: Option<String>`, the split's stored name, and becomes `Clone` rather than `Copy`. `fund_source::Chooser::new(splits: &[Split]) -> Chooser` with `selected(&self) -> Option<SplitId>`; `Modal::FundSource(Chooser)`.

- [ ] **Step 1: Write the failing tests** in `src/tui/app/funds.rs`.

```rust
// s_opens_on_the_current_source_and_esc_changes_nothing
// choosing_another_split_divides_that_splits_line
// choosing_none_leaves_no_planned_amount_and_i_still_works
// the_summary_names_the_source_split_beside_the_planned_amount     (masked under --demo)
// a_typed_amount_names_no_source
// deleting_the_source_split_under_a_pin_leaves_no_amount
// nothing_on_planning_shows_the_source
```

- [ ] **Step 2: Run** `cargo test --lib funds`. Expected: does not compile.
- [ ] **Step 3: Implement.** The list is `None`, then the splits in order, with no search. `Enter` calls `split::set_fund_source` and reloads. The Allocation title reads ` · {source} ${amount}` where it now reads ` · ${amount}`, and in the single-purchase case the source goes before the ticker.
- [ ] **Step 4: Update the docs.** `s` is a divergence listed in `src/tui/AGENTS.md`: it is a setting of the screen, not of a holding. Help text for `i`, `Esc` and the account form says "the Fund source" where it says "the Investment line".
- [ ] **Step 5: Run** the full checks, and the workbook tests as in Task 3. Expected: PASS.
- [ ] **Step 6: Try it** with `mm --db` on a copy of a scratch database: delete Retirement, raise Investment, press `t` on Planning, then open Funds.
- [ ] **Step 7: Commit** `feat(funds): choose which split funds the next investment`.
