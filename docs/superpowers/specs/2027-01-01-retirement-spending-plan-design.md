# Retirement targets come from spending

**Intent:** the owner wants the Retirement tab to say when savings cover the life they live. A
multiple of salary ignores what they spend.

**Goal:** the earliest age projected savings cover spending through a last age, what each target
age needs.

**Non-goals:** the other tabs; counting cash; reading transactions to measure spending, which no source here carries.

## Approaches

1. **The calculation in Rust, inputs in the database** (chosen). The screen and the page draw one
   answer, and the page is a read-only snapshot like every other tab.
2. **The calculation in the page's script, for live what-ifs.** Rejected: the screen could not show
   the answer without a second copy of the formulas.

## Design

- `retirement_plan` holds one row: every input but the balance and the age, which stay live. It is a
  preserved table, so `mm import --replace` keeps it. The salary setting is deleted.
- `e` on the Retirement screen edits the row and the birth date. The page lists it.
- `src/spending_plan.rs` is the calculation, and the rows, labels and units both mediums draw. Money is
  a float there alone, and nothing it computes is stored.
- The screen draws the page's sections in two views, `v` between them: the plan, then the savings.
- Nothing is rounded before it is drawn.
- The tax-free target is its share-by-age of what is actually held.
- Salary multiples, their milestones and the withdrawal rates are gone from the screen and the page.

## Tests

Unit tests in `spending_plan` run invented inputs whose results are worked out by hand.
