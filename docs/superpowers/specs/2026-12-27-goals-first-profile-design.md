# Goals-first split profiles

## Intent

Most of what the owner saves for is now a Savings goal with a date. Next year's paychecks should cover
those goals first, plus a fixed overhead to place by hand on ad-hoc or undated goals, and only then
divide the rest between Investment and Future Housing. Front-loaded 401(k) contributions will make
the first paychecks of the year small, and a percentage of a small paycheck would leave the dated
goals short.

This is a choice per split profile, so switching back restores today's plan.

## Goals

- A profile can put Goals first: what the goals ask of this paycheck, plus an overhead.
- The splits' percentages then divide what is left.
- A profile without an overhead plans exactly the payday it plans today. Every existing profile is one.

## Non-goals

- Reordering the rest of the waterfall, or a general list of steps.
- An overhead that shrinks or waits on a small paycheck. It always comes before the splits.
- Placing the overhead automatically.
- A different list of splits per profile.
- Switching profiles by date.

## Approaches

1. **An optional overhead on each profile (chosen).** Its presence puts Goals first. A small schema
   change and one new branch in the waterfall, for exactly one alternative ordering.
2. **A configurable list of steps per profile.** Covers any future model, but rewrites the waterfall
   and needs a new editor, for flexibility nobody has asked for.
3. **Goals Floor as a guaranteed minimum.** The least to draw, but the floor is shared by every
   profile, so it would change today's plan, and it blurs what the percentages are a share of.

## Behavior

### The waterfall

Nothing down to Remainder changes. From there, in a goals-first profile:

```
goals      = min(remainder, asks + overhead)
to split   = remainder − goals
each split = its % of `to split`
Goals also takes any percentage the splits leave, and the flooring
```

With invented numbers, for asks of $900, an overhead of $200 and splits of 60 / 40:

| Remainder | Goals | Investment | Future Housing |
|---|---|---|---|
| $3,000 | $1,100 | $1,140 | $760 |
| $1,000 | $1,000 | $0 | $0 |

- **The asks are the `$/Pay` total of the goals a payday spreads over**, `transfer::Asks::total`. A goal
  that a gate or a split names is not among them, even at 0%, as now.
- **The overhead is whole dollars, zero or more.** Zero still puts Goals first. It stays unallocated
  in the payday's worksheet, as money above the asks does now. When Goals cannot have both, the asks
  are served first.
- **The gates draw from the splits as now**, so they wait behind Goals too.
- **The Goals Floor does not apply** in a goals-first profile.
- What is owed back to checking is still planned as far as the payday repays it. The search for that
  amount has to use `to split`, not Remainder, and has no floor to step over.
- The transfers still never total more than the excess.

### Under a pin

Writing a payday and allocating it lowers the asks. Read live, they would move a pinned plan: the
splits would grow, Funds would quote more than was invested, and a second run would not match the
first, so the duplicate-payday warning could miss it.

So pinning also freezes the asks total, and unpinning clears it. `p` and `e` on `Excess (Used)` both
do this, in every profile, so that switching profile under a pin is steady too. If the asks cannot be
read, the pin holds the excess alone. A pin with no frozen asks, which includes one made before this
change or by the import, reads them live. The worksheet always divides by the live asks.

### When the asks cannot be read

A taxed goal with no tax rate makes the asks unreadable. A goals-first plan then has no figure to work
from, so Planning and the report show the reason in place of the plan, as they do with no checking
account. A profile that is not goals-first is unaffected.

Switching to a goals-first profile, or typing an overhead, is refused with that reason when the asks
cannot be read, so that the owner is not moved onto a screen they cannot switch back from. If it
happens later, the message says which goal needs a tax rate, and turning that goal's tax off on
Savings clears it.

## Planning screen

```
Split · Goals First
  Goals              1,100
    Asks               900
    Overhead           200
  Investment         1,140   60%
  Future Housing       760   40%
```

- Goals leads the block in a goals-first profile and stays last in any other. What the
  splits leave it is an `Unassigned` row under the overhead, with its percentage, drawn only when
  they total less than 100%.
- `e` on Goals, which is refused today, opens a one-field form, `Overhead`. An amount puts Goals
  first; blank returns the profile to percentages. `e` on the Overhead row opens the same form.
- `Asks` is read-only. It shows the total the plan used, so the frozen one under a pin.
- `a`, `←`/`→` and the other keys of the block work on the new rows as they do on Goals.
- The Goals Floor row is not drawn in a goals-first profile. Its `f` mark moves to the Overhead row,
  under the same key, and there counts the goals' level rate plus the overhead towards Expenses.
- A new profile copies the active one's overhead with its percentages.
- The report draws the same rows in the same order. `--demo` masks the new amounts.

## Data

- `split_profile` gains a nullable overhead in cents, not below zero. Null is today's behavior. The
  migration adds the column and sets nothing.
- It has its own writer, so renaming a profile cannot clear it.
- A new setting holds the asks frozen by the pin. `plan::pin` sets it; `plan::unpin`
  and the import's own pin clear it.
- `calc` stays pure: it is handed the reserve (asks plus overhead), or nothing.
- The import never writes the overhead, and `--replace` keeps it.

## Testing

- A profile with no overhead plans the same payday before and after, and the workbook tests pass
  unchanged.
- Goals first: a large payday, one that covers the asks but not the overhead, one that does not cover
  the asks, an overhead of zero, no splits, and splits totalling under 100%.
- The transfers total the excess in each, including with gates open and with a debt to checking.
- A pinned payday, once written and allocated, leaves the plan and Funds unchanged, and a second run
  is warned about.
- Unreadable asks: the reason on Planning and in the report, the refused switch, and an unaffected
  percentage profile.
- The report and Planning draw the same rows.

## Left to the builder

Names in code, how the asks reach the waterfall from its three callers (Planning, Funds and the
report), and the wording of messages.
