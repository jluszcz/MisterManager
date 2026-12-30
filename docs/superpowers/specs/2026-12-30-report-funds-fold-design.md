# The report's Funds tab folds its accounts

**Intent:** the owner opens Funds to read the portfolio's allocation and what it is worth. The
per-account sections bury that, and no total is on the page.

**Goal:** the portfolio's value beside "Allocation", and each account collapsed until tapped.

**Non-goals:** the Funds screen; remembering which accounts were open.

## Approaches

1. **Native `<details>`** (chosen). Works offline, with keyboard and screen-reader support built in.
2. **A scripted toggle.** Rejected: rebuilds what the element already does.
3. **The goal-history dialog.** Rejected: only one account could be open at a time.

## Design

- A heading may carry a value; a `Fold` block carries a heading, a value and the blocks it hides.
- Values are whole dollars over every holding, including funds with no composition, and are computed
  in Rust like every other figure. The total is drawn even when no composition has been fetched.
- Each account's heading carries its own value, since folding would otherwise hide it.
- Tests: the values, and that every account's tables sit inside its fold.
