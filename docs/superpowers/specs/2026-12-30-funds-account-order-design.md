# Funds list follows the Accounts order

**Intent:** the owner wants to choose the order investment accounts appear in on the Funds screen.
Accounts already sets that order (`Shift`+`↑`/`↓`, stored in `account.sort`), and the Funds `Tab`
filter, the account picker and the report follow it. The Funds list does not: `holding::list` sorts
by `account_id`.

**Goal:** moving an investment account on Accounts moves its block of holdings on Funds.

**Non-goals:** a move key on Funds; reordering holdings within an account; schema changes.

## Approaches

1. **`holding::list` orders by the account's `sort`, then `code`** (chosen). One order, set in one
   place, and the same `ORDER BY` as `account::list_by_kind`.
2. **Also add `Shift`+`↑`/`↓` on Funds.** Rejected: rows there are holdings, so the key would move a
   whole block rather than the selected row, and would duplicate what Accounts does.

## Design

- `holding::list` sorts by `account.sort`, `account.code`, then `holding.sort`, `holding.id`, reusing
  `select_holding!`'s columns. Its other callers, in `balance_history`, do not depend on order.
- `App::move_account` already reloads the whole app, so Funds needs no new wiring.
- Tests: one on the query in `db::holding`; one in `tui::app::accounts` that moves an investment
  account and checks the Funds rows.
