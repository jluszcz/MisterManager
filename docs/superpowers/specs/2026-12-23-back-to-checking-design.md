# Back to checking

## Intent

A closed goal's money sometimes belongs back in checking. Rather than writing an outbound transfer,
the amount waits in the container and the next payday moves that much less into it. Checking keeps
the money; the goals still receive everything Planning gave them.

With a Goals line of $5,000 and $150 going back: $4,850 moves, the goals are allocated $5,000, and
the amount owed is zero afterwards.

## Goals

- Close a goal "back to checking" from the close-out form.
- The next payday's transfer into that container falls by what is owed, and the debt is zeroed.
- What is owed is visible until then, and is never counted as unallocated.

## Non-goals

- Sending back part of a goal that stays open.
- Changing the waterfall. Every Planning line keeps its figure; only the transfer shrinks.
- Undoing a close-out. No ending can be undone today, and this one is the same.

## Approaches

1. **Leave the balance on the closed goal until payday (chosen).** Closed goals are already hidden
   from targets, interest and `$/Pay`, while `container_excess` still counts their allocations, so
   the money cannot read as unallocated. One new column.
2. **A separate record of what is owed.** Every reader of unallocated money would have to subtract
   it, and one that forgot would offer the money twice.
3. **A built-in goal per container.** Visible history for free, but an open goal that paydays,
   gates, interest and pickers would each have to exclude.

## Behavior

### Closing

- `c` offers `— back to checking —` last, after the sibling goals, so it is one `←` from the default
  `— unallocated —` and `→` still reaches the first goal. Typing ranks it behind every matching goal,
  as `— unallocated —` already is, because neither ending can be undone.
- It is offered only for a goal with a positive balance whose container is not the current account.
  With no single current account (`account::checking` errors), it is not offered.
- Closing this way writes no allocation. The goal closes with its balance intact and records the
  form's date in a new nullable `goal` column, which is both the mark and the order debts are
  repaid in. The schema allows the date only on a closed goal.
- What a container owes is the summed balance of its marked goals.

### Payday

- `transfer::plan` nets what a container owes against the one transfer into it, whichever lines that
  transfer carries. The lines keep their full amounts.
- Repayment runs oldest close date first, then by id. A debt larger than the transfer takes it to
  zero and the rest waits for the next payday.
- The reduction is exact to the cent, so a transfer may carry cents and the debt still reaches zero.
- A container with no transfer this payday repays nothing.
- `transfer::execute` writes a negative allocation, noted `back to checking`, on each repaid goal,
  dated as the transfer and in its transaction. It is no batch, so `U` cannot reverse it while the
  smaller transfer stands.
- A transfer netted to zero writes no ledger legs, but still repays and still opens its worksheet.
- The worksheet's pot is the amount before the reduction: the smaller transfer plus the money
  released in the container.

### The duplicate-payday warning

The first run clears the debt, so a second run plans $5,000 against a ledger showing $4,850, and a
match on the ledger amount alone would miss it. `transfer::already_written` therefore compares
amounts before the reduction: the ledger leg plus the container's `back to checking` allocations on
that date.

### Screens

    Savings footer                         Planning, and the t confirmation
      Rainy Day 0 (150 back to checking)     Rainy Day          4,850
                                               Goals            5,000
                                               Back to checking  -150

- The Savings footer and the report's Savings tab show what is owed only when it is not zero.
- The Planning screen, the `t` confirmation and the report's Planning tab show the reduction as its
  own row under the transfer. All of them read it from `plan_rows::transfers`' source rows.
- Figures go through the `--demo` mask. The phrase itself is the app's and does not.

## Known limits

- Money not yet spent from checking counts towards the next excess, as after a real transfer back.
- Deleting a payday's ledger rows by hand does not restore the debt; that money reads as
  unallocated in the container.
- Closed goals appear on no screen, so a repayment is recorded but its history cannot be browsed.
- `mm import --replace` clears goals, and what is owed goes with them.

## Tests

Unit tests with invented figures cover:

- offering and withholding the choice; the goal closing with its balance kept, and unallocated
  unmoved;
- netting: one debt, several in order, one larger than the transfer, cents, a transfer reaching
  zero, and a debt in a container with no transfer;
- the container reconciling after the payday and its worksheet;
- a failed write leaving both ledger and debt untouched;
- the duplicate warning on a second run, including after a transfer netted to zero;
- each screen and the report, masked and unmasked; and the migration.

`AGENTS.md`, `src/tui/AGENTS.md`, the Help panel and `README.md` are updated where they describe
endings, paydays or the Savings footer.

## Left to the builder

Column and type names, exact footer wording and spacing, and how the reduction is carried on
`transfer::Row`.
