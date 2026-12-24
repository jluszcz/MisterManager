# Archive Accounts Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Let the owner archive an account once nothing uses it, keeping its history.

**Architecture:** `account.archived` is a column. `src/archive.rs` decides whether an account may be archived, because the reasons span settings, goals and recurrence. Each `db` writer refuses an archived account through `account::ensure_open`, so an archived account's balance stays zero and the screens can hide it.

**Tech Stack:** Rust, rusqlite, ratatui; no new dependencies.

**Spec:** `docs/superpowers/specs/2026-12-24-archive-accounts-design.md`

## Global Constraints

- Invented fixtures only: account codes and names from `src/test_support`.
- `schema.sql` is frozen; the change is one arm in `MIGRATIONS`.
- An account or goal name in a message goes through `crate::demo::text`.
- Test names are sentences. Comments describe the code as it is.
- Clippy with `-D warnings` passes with default features and with `--all-features`.

## Review Focus

- Offsetting rows: balance zero today, a row next week. Archiving is refused (Task 2).
- A recurring transaction whose weekend `End` has passed but whose Monday has not. It still blocks (Task 2).
- The ledger filtered to the account being archived. The filter falls back to All, with no panic (Task 4).
- `U` after archiving, where the last batch closed a goal in that account. Refused, not reopened (Task 3).
- `--replace` with a workbook that gives an archived account a balance. It comes back, so Net is whole (Task 5).

---

### Task 1: The column

**Files:** `src/db/migration.rs`, `src/db/account.rs`, and the `Account { .. }` literals in `src/test_support.rs`, `src/account_label.rs`, `src/tui/`.

**Produces:** `Account.archived: bool`; `account::set_archived(&Db, AccountId, bool) -> Result<()>`; `account::ensure_open(&Db, AccountId) -> Result<()>`; `account::list_open_by_kind(&Db, Kind) -> Result<Vec<Account>>`; `list_ledger` omits archived accounts. `list` and `list_by_kind` still return every account.

- [ ] Failing tests in `account.rs`: `an_account_starts_open_and_the_flag_round_trips`; `an_archived_account_is_in_no_list_a_form_picks_from` (absent from `list_ledger` and `list_open_by_kind`, present in `list` and `list_by_kind`); `ensure_open_refuses_an_archived_account_by_name` (error is `Card One is archived -- press 0 and bring it back first`).
- [ ] Add arm 26: `ALTER TABLE account ADD COLUMN archived INTEGER NOT NULL DEFAULT 0 CHECK (archived IN (0, 1))`, `data: None`. Append the column to `select_account!` and `from_row`.
- [ ] `cargo test --lib db::` passes. Commit.

### Task 2: The decision

**Files:** create `src/archive.rs`; modify `src/lib.rs`, `src/recurring_txn.rs`.

**Produces:** `archive::blockers(&Db, AccountId, today: NaiveDate) -> Result<Vec<String>>`; `archive::archive(&Db, AccountId, today: NaiveDate) -> Result<()>`, whose error joins the blockers with `; `; `recurring_txn::has_ended(&RecurringTxn, today: NaiveDate) -> Result<bool>`, extracted from `extend_all`, which then calls it.

- [ ] Failing tests, one per reason in the spec, each asserting the single blocker it expects; plus `every_reason_is_reported_at_once`, `offsetting_future_rows_still_refuse`, `a_weekend_end_blocks_until_its_monday_is_past`, `an_ended_recurring_transaction_does_not_block`, `an_unused_account_archives`.
- [ ] Implement. Settings are read by iterating `Line::ALL` (`Destination::Account` keys), `Source::ALL`, `Block::ALL` and `key::INVESTMENT_ACCOUNT`, so a new variant is covered without an edit here. The band is read from `account.group`, not `account::checking`, which errors when unconfigured.
- [ ] `cargo test --lib archive recurring_txn` equivalents pass. Commit.

### Task 3: The writers

**Files:** `src/db/{txn,goal,holding,recurring_txn}.rs`.

**Consumes:** `account::ensure_open`.

- [ ] Failing tests: an archived account is refused by `txn::insert`, `txn::update` (from it and onto it), `txn::delete`, `goal::insert`, `holding::insert`, `holding::update` (onto it), and `recurring_txn::insert`/`update` (either side); `an_undo_touching_a_goal_in_an_archived_account_is_refused` for `goal::ensure_undoable`, covering both the closed goal and the batch's shares.
- [ ] Add the guards. `txn::update` and `delete` read the stored row's account first.
- [ ] `cargo test --lib` passes. Commit.

### Task 4: The screens

**Files:** `src/overview.rs`, `src/db/goal.rs` (`containers`), `src/tui/accounts.rs`, `src/tui/ledger.rs`, `src/tui/help.rs`, `src/tui/app/{mod,accounts,ledger,funds}.rs`.

**Consumes:** Tasks 1 and 2.

- [ ] Failing tests: `c_archives_the_selected_account_and_c_again_brings_it_back`; `a_refused_archive_says_why_and_changes_nothing`; `e_on_an_archived_account_is_refused`; `an_archived_account_leaves_the_overview_and_net_is_unchanged`; `an_archived_account_leaves_the_tab_filter_but_its_past_rows_keep_its_name`; `archiving_the_filtered_account_falls_back_to_all`; `editing_a_past_row_of_an_archived_account_is_refused`; `a_payment_whose_other_leg_is_archived_opens_unlinked`; `an_archived_account_is_no_savings_container`; `the_band_column_reads_archived`.
- [ ] `Overview::load` and `goal::containers` drop archived accounts. `Ledger` keeps every account for naming and steps `Tab` over the open ones only.
- [ ] Ledger and Funds add/edit forms take `list_open_by_kind`; `open_edit` calls `ensure_open` first.
- [ ] Bind `c` in `accounts_key`, add the `Entry` (`archive`) to `help::ACCOUNTS`, and mark it dead with no selection. Status reads `<name> archived` or `<name> is back`.
- [ ] `cargo test --lib` passes. Commit.

### Task 5: The import, and the docs

**Files:** `src/import/mod.rs`, `src/bin/mm.rs`, `AGENTS.md`, `src/tui/AGENTS.md`, `README.md`.

**Consumes:** `archive::blockers`, `account::set_archived`.

**Produces:** `Full.unarchived: Vec<AccountId>`.

- [ ] Failing tests on two helpers, `lift_archived(&Db) -> Result<Vec<AccountId>>` and `restore_archived(&Db, &[AccountId], today) -> Result<Vec<AccountId>>`: an untouched account is archived again; one given a balance stays open and is returned.
- [ ] Call `lift_archived` first in `import_all`'s transaction and `restore_archived` before both returns. `mm import` prints one line per account that came back.
- [ ] Docs: the invariant in `AGENTS.md`'s Accounts section, `c` in the `src/tui/AGENTS.md` vocabulary, one README sentence under Accounts.
- [ ] Full suite with default features and with `--features import` under `MM_REQUIRE_WORKBOOK=1` if the workbook variables are set (say so if they are not); both clippy runs. Commit.
