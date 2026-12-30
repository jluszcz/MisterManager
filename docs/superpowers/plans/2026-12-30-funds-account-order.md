# Funds Account Order Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** The Funds list orders its accounts the way the Accounts screen does.

**Architecture:** `db::holding::list` takes its account order from `account.sort` and `account.code`. `App::move_account` already reloads every screen, so nothing else is wired.

**Tech Stack:** Rust, rusqlite.

**Spec:** `docs/superpowers/specs/2026-12-30-funds-account-order-design.md`

## Global Constraints

- No new key, no schema change; holdings keep entry order within an account.
- Fixtures use only the invented codes and tickers in `AGENTS.md`.
- Commits go through the `jluszcz:commit` skill.

## Review Focus

- Two accounts sharing a `sort` (the column is not unique): their holdings must stay in separate blocks, ordered by code. Pinned in Task 1, Step 1.

---

### Task 1: Order holdings by their account's place

**Files:**
- Modify: `src/db/holding.rs` (`list`), `src/tui/AGENTS.md` ("No move key on Funds")
- Test: `src/db/holding.rs`, `src/tui/app/accounts.rs`

**Interfaces:**
- Consumes: `account::reorder(&Db, AccountId, usize) -> Result<()>`, `app_with_holdings()`, `shift_press`
- Produces: `holding::list(&Db) -> Result<Vec<Holding>>`, signature unchanged

- [ ] **Step 1: Write the failing tests**

In `src/db/holding.rs`:
- `holdings_are_listed_in_their_accounts_order_and_then_as_entered`: `RET` (sort 0) holds `USM` then `USB`, `BRK` (sort 1) holds `ISM`. After `account::reorder(&db, brk, 0)`, the tickers from `list` are `["ISM", "USM", "USB"]`.
- `accounts_tied_for_a_place_keep_their_holdings_apart_in_code_order`: `RET` and `BRK` are both inserted at sort 0, and holdings are entered `RET`/`USM`, `BRK`/`ISM`, `RET`/`USB`, `BRK`/`USM`. The account ids from `list` are `[brk, brk, ret, ret]`.

In `src/tui/app/accounts.rs`:
- `moving_an_investment_account_moves_its_holdings_on_funds`: from `app_with_holdings()`, press `0`, select the second investment account with `app.accounts.select_account(id)`, `shift_press` `Up`. The first of `app.funds.rows()` has that `account_id`, and its ticker is `ISM`.

- [ ] **Step 2: Run them and see all three fail on the order**

Run: `cargo test --lib holdings` and `cargo test --lib accounts_tied`

- [ ] **Step 3: Change the `ORDER BY` in `holding::list`**

Sort by the account's `sort`, its `code`, then `holding.sort`, `holding.id`. Read the account's two columns through scalar subqueries in the `ORDER BY`: a join would make `select_holding!`'s bare `id` and `sort` ambiguous.

- [ ] **Step 4: Update the "No move key on Funds" bullet**

It says that a fund's place within its account is entry order, and that the accounts follow the order set on Accounts.

- [ ] **Step 5: Verify**

Run: `cargo fmt --check`, `cargo test`, `cargo test --all-features`, `cargo clippy --all-targets -- -D warnings`, `cargo clippy --all-targets --all-features -- -D warnings`
Expected: all pass. The workbook tests skip unless `MM_WORKBOOK` is set.

- [ ] **Step 6: Commit** as `fix(funds): list holdings in the Accounts screen's order`
