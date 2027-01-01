# Retirement Inflation Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Raise the retirement plan's amounts each January by a rate the owner types.

**Architecture:** Two columns hold the rate and the year the amounts were saved. `spending_plan::in_year` turns the stored plan into a given year's, and `retirement::load` is its one caller, so every reader sees adjusted amounts.

**Tech Stack:** Rust, rusqlite, ratatui. Nothing new.

**Spec:** `docs/superpowers/specs/2027-01-01-retirement-inflation-design.md`

## Global Constraints

- Work in this worktree, and run `mm` only with `--scratch`.
- Migrations 29 and 30 have shipped: append 31 and edit neither.
- Floats stay in `src/spending_plan.rs`. Every fixture amount is invented.

## Review Focus

- A save in a later year that changes only the target age: the amounts neither lose the adjustment nor take it twice. Pinned in Task 2.
- Healthcare after several years: its own growth is kept. Pinned in Task 1.
- `--today` before the stamped year: nothing shrinks, and a save keeps the later year. Pinned in Tasks 1 and 2.
- A high rate over many years: held at `LARGEST` rather than overflowing. Pinned in Task 1.
- An amount typed with cents, saved again the same year: unchanged to the cent. Pinned in Task 1.

---

### Task 1: Store the rate and the year, and adjust the plan as it is loaded

**Files:**
- Modify: `src/db/migration.rs`, `src/db/retirement_plan.rs`, `src/spending_plan.rs`, `src/retirement.rs` (`load`), `src/test_support.rs`, `src/tui/retirement.rs` (`commit`), `tests/import_savings.rs`

**Interfaces:**
- Produces: `Plan::inflation: BasisPoints`, `Plan::as_of_year: i64`, `Assumption::Inflation`, `spending_plan::in_year(plan: &Plan, year: i64) -> Plan`

- [ ] **Step 1: Write the failing tests**

In `src/spending_plan.rs`, from `test_support::retirement_plan()` (which gains 3% inflation and `as_of_year: 2026`):
- `amounts_rise_with_inflation_and_the_mortgage_does_not`: `in_year(&plan, 2028)` has living costs $42,436, mortgage $12,000, healthcare $6,493 and $4,329, Social Security $21,218, savings $10,609 and $21,218, `as_of_year` 2028, and every other field equal.
- `healthcare_at_an_age_costs_the_same_projected_from_a_later_year`: healthcare at 60 from age 37 in 2026, times 1.03², is within $2 of healthcare at 60 from age 39 in 2028.
- `a_plan_read_in_its_own_year_or_before_is_as_typed`: with living costs of `Cents(4_000_029)`, `in_year` for 2026 and for 2020 returns the plan unchanged.
- `a_rate_compounded_for_a_century_stops_at_the_largest_figure`: 100% inflation read in 2126 gives living costs of `LARGEST`.

In `src/retirement.rs`, `a_plan_saved_in_an_earlier_year_loads_in_todays_dollars`: a stored `as_of_year` of 2024, loaded in 2026, gives living costs of $42,436, while `retirement_plan::get` still returns $40,000.

In `src/db/retirement_plan.rs`, give both new fields their own values in the round-trip test, and refuse inflation over 100%.

- [ ] **Step 2: Run `cargo test --lib`.** Expected: does not compile, for want of the new names.

- [ ] **Step 3: Append migration 31**

`inflation_bp INTEGER NOT NULL DEFAULT 250 CHECK (inflation_bp BETWEEN 0 AND 10000)` and `as_of_year INTEGER NOT NULL DEFAULT 2027 CHECK (as_of_year BETWEEN 1900 AND 9999)`.

- [ ] **Step 4: Add the two `Plan` fields**, to the select macro, `from_row`, `set` and `ensure_valid`.

- [ ] **Step 5: Add `Assumption::Inflation`**

Label `Inflation`, unit `a year`, `Kind::Rate`, last in `ALL` after `PlanThrough`. The form's `commit` reads it and sets `as_of_year` from `today`.

- [ ] **Step 6: Implement `in_year`** and call it in `retirement::load` with `today.year()`. An adjusted amount goes through `whole`. Healthcare's factor is (1 + inflation) × (1 + healthcare growth) per year.

- [ ] **Step 7: Run `cargo test --lib`.** Expected: PASS.

- [ ] **Step 8: Commit** with the `jluszcz:commit` skill.

### Task 2: Open the form on adjusted amounts, and keep the year on a save

**Files:**
- Modify: `src/tui/app/retirement.rs` (`e`), `src/tui/retirement.rs` (`RetirementForm`), `README.md`, `AGENTS.md`

**Interfaces:**
- Consumes: `Retirement::plan`, already adjusted by Task 1

- [ ] **Step 1: Write the failing tests** in `src/tui/app/retirement.rs`

- `a_save_in_a_later_year_keeps_the_adjustment_and_takes_it_once`: store the fixture plan with `as_of_year` 2024, open the app in 2026, press `e`, change only the target age to 55, save. The stored plan has living costs of $42,436, `as_of_year` 2026 and target age 55, and the screen's plan equals it.
- `a_save_dated_before_the_plans_year_keeps_that_year`: with `as_of_year` 2030 and the app in 2026, `e` then `Enter` leaves the stored plan unchanged.

- [ ] **Step 2: Run `cargo test --lib a_save_`.** Expected: both FAIL.

- [ ] **Step 3: Implement.** `e` passes `self.retirement.plan.as_ref()` instead of reading the table. The form keeps the opened plan's `as_of_year`, and `commit` stamps the later of it and `today`'s year.

- [ ] **Step 4: Update the docs.** The README says amounts rise by `Inflation` each January, the mortgage aside, and that saving restates them, replacing the line telling the owner to do it by hand. `AGENTS.md` says the stored plan is in `as_of_year`'s dollars and that everything but `load` reads `Retirement::plan`.

- [ ] **Step 5: Verify**

Run: `cargo fmt --check`, `cargo test` and `cargo clippy --all-targets -- -D warnings`, each with default features and with `--all-features`, and the workbook tests with `MM_REQUIRE_WORKBOOK=1`. Then `cargo run --bin mm -- --scratch report`, and check that the page lists `Inflation` at 2.5%.
Expected: all pass, and the real database is untouched.

- [ ] **Step 6: Commit** with the `jluszcz:commit` skill.
