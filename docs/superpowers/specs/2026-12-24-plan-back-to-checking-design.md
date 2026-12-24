# Planning what goes back to checking

## Intent

Money owed back to checking only shrinks the payday's transfer into its container, so it sits idle in
checking until the next payday's excess counts it. It should be planned in the same payday: added to
the excess, split by the waterfall, and netted off the transfer that would have carried it.

With a real excess of $4,000, $1,000 owed and 70% of the plan landing in the container:

| | Netting alone | With this |
|---|---|---|
| Waterfall runs on | 4,000 | 5,000 |
| Transfer into the container | 2,800 − 1,000 = 1,800 | 3,500 − 1,000 = 2,500 |
| Everything else | 1,200 | 1,500 |
| Leaves checking | 3,000 | 4,000 |

## Goals

- What is owed is split by the waterfall in the payday that repays it.
- The rows a payday writes never take more out of checking than the real excess.

## Non-goals

- A transfer from a container back to checking.
- Any change to closing a goal, to undo, or to how a repayment is recorded.

## Approaches

1. **Count only what this payday's transfers can absorb (chosen).** The rest stays owed.
2. **Count everything owed**, with a real transfer back for whatever does not fit. This adds the
   outbound transfer that closing back to checking exists to avoid.
3. **Count everything owed and let checking cover the gap.** This spends the target and buffer.

## Behavior

- **Order.** The amount joins the excess ahead of the waterfall, so housing and bills come first,
  then the splits and gates. If checking is below target plus buffer, it fills that gap first.
- **Limit.** It is the largest whole-dollar amount that raises the excess by no more than the
  payday repays. With $4,000 of excess, $1,000 owed and only 10% landing in the container, that is
  $445. Two things may leave it below the largest: the lines' flooring, by a few dollars, and the
  goals floor, where Goals' share falls as the excess rises. It never breaks the limit.
- **Containers.** Only what is owed by a container that one of this payday's lines lands in counts.
- **Pin.** A pin holds the real excess and the amount is added on top. `e` on `Excess (Used)` opens
  on the figure without it, so pressing Enter unchanged never counts it twice. A pin of zero still
  fills a checking shortfall first, so pinning never moves the plan.
- **Display.** A `Back to Checking` row between `Excess (Actual)` and `Excess (Used)`, on the
  Planning screen and the report, shows how much the excess rose. It is absent at zero. The
  reduction under the transfer stays.
- **Funds.** The investment recommendation follows, because it reads the same plan.
- **Duplicate-payday warning.** The first run clears the debt, so a pinned second run plans less.
  A date that carries repayments is compared with the plan as it stood before them.
- With nothing owed, every figure is what it is without this feature.

## Known limits

- After the payday is written, a pinned plan falls back to the pin alone.
- A goal closed back to checking between two runs of one payday changes the plan the warning
  rebuilds, so that second run may go unwarned.

## Tests

Invented figures cover the worked example, the limit, cents, a checking shortfall, a pin and its
prefill, a container no line lands in, an unresolved plan, the rows on screen, and a pinned second run.
