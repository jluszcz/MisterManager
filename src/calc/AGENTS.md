# calc — the spreadsheet's formulas

Every function here but `tax` and `compute_absorbing` reproduces something the workbook computes: a
named lambda, or a block of the `Planning` sheet. The workbook is the oracle, but no figure off it may be committed
here, so each `mod tests` carries *invented* inputs and the results recomputed from them by hand.
Those tests record **what** the answer is; this file records the derivations they don't show — why a
formula has the shape it has, and which of its edges are load-bearing.

## The lambdas

| Workbook | Here |
|---|---|
| `Biweekly(monthly)` | `paycheck::biweekly` |
| `PerPaycheck(cur, goal, by)` | `paycheck::per_paycheck` |

**`tax::tax` departs from the workbook's `Tax()` lambda.** The sheet rounds a taxed value of $500
or more up to the next $5; `tax::tax` rounds every taxed value up to the next whole dollar. Imported
goals are untaxed — the sheet's target *is* their base — so the oracle never compares a figure the
two roundings disagree on.

**`PerPaycheck`'s blanks are meaningful.** `None` means an undated goal or one already at or past
its target — not "zero". A dated goal needing nothing this paycheck and an undated goal that never
had a per-paycheck figure are different states, so the Savings screen hides the column rather than
printing `$0`.

**A past-due goal clamps to one paycheck** (`MAX(1, …)`): once the date passes, the remaining
periods go zero or negative, and clamped, the full remainder comes due now.

**The divisor is the lambda's only without a paycheck on record.** `Paydays::Cadence` is the
lambda's days-over-a-period count; `Paydays::Scheduled` counts the paycheck rule's own landing
dates. The day count drifts against real paydays — a goal three weeks out is two periods the day
before a paycheck and one the day after, so its ask doubles overnight — which is the whole reason
for the departure.

**`per_paycheck_over_years` has no lambda behind it.** The recurring-goal block carries a month and
a cadence and no dates, so the runway *is* the cadence. It is the Recurring Goals title's figure and
nothing else's; no money moves on it.

## Rounding direction is not incidental

- **Ceiling** wherever a *requirement* is computed — `tax`, `biweekly`, `per_paycheck`,
  `per_paycheck_over_years` — so the figure covers the thing it sizes. Under-rounding a set-aside
  means missing the goal date.
- **Floor** (`Cents::floor_to_dollar`) on every *transfer instruction* in `planning::compute`: you
  move whole dollars, and never more than you have.
- **Truncation toward zero** on every *display* figure — `fund::targets`' shares — so a percentage
  never claims a hundredth of a point it does not have.

The parts are rounded one way and the total another, which is precisely why the waterfall needs a
plug.

`div_ceil` is in `mod.rs` rather than inlined because `(a + b − 1) / b` under-reports for negative
dividends and can overflow near `i64::MAX`; it takes the `div_euclid` route instead.

## The Planning waterfall, in order

`planning::compute` reproduces `Planning!C1:G41`. The order is the derivation:

```
surplus         = checking@adhoc − target − buffer
excess_actual   = max(0, surplus)
pinnable        = pinned excess, else excess_actual floored to the dollar
excess_used     = pinned excess + back to checking when the pin is above zero,
                  else max(0, surplus + back to checking) floored to the dollar,
                  surplus counted no higher than zero under a pin of zero

− housing_biweekly       Biweekly() over the bill table's Housing rows
− other_bills_biweekly   Biweekly() over the rest
= remaining_excess       (clamped at zero)

  bill_payments = min(cap, pct × remaining_excess)
  mom_and_dad   = min(max(remaining_excess − bill_payments, 0), annual / periods)
= remainder

  with no overhead         to_split = remainder
  with one, goals first    to_split = remainder − min(remainder, asks + overhead)

  no overhead, and
  remainder ≤ goals_floor  → all of it to Goals
  otherwise                → each split's % of to_split, in list order, each
                             capped by what the ones above it left, and Goals
                             takes whatever percentage is left, over what it
                             was given first

then, against the excess itself:

  current_housing = min(housing_biweekly, budget)
  bills           = min(other_bills_biweekly + bill_payments,
                        budget − current_housing)
  goals           = max(0, excess_used − everything above)
```

`budget` is `excess_used` floored to the dollar.

**Why this order:** the biweekly bills are obligations, so they come out before anything
proportional — splitting first would let a good month fund investments while the mortgage went
short. `bill_payments` is capped so a large excess does not pour into it without limit.
`mom_and_dad` is floored by what is left after bills, so it cannot go negative in a thin month.

**An overhead puts Goals first, and is the profile's to set.** The sheet has no such thing. The Goals
Floor does not apply under one: it exists to give Goals a small remainder whole, and Goals has
already been served from it. `compute` is handed the asks because pricing a goal takes the database.

**`checking@adhoc` is the Overview's Paycheck-Eve column**, the first paycheck eve strictly *after*
today. On the eve itself it has already rolled to the next paycheck's eve, so the excess counts a
paycheck that has not landed yet. That is deliberate and not a second decision: the waterfall quotes
the day the Overview shows. Where that is wrong, the scrub moves it and `p` pins the figure shown.

**The split percentages are bounded one at a time and as a set**, at both writers —
`tui::form::parse_percent` and `plan::check_shares` at the form, `plan::check_shares` alone at the
import (`import::cell::as_rate_bp` does not clamp). A share below zero is the case the set rule alone cannot
catch: `BasisPoints::of` does not clamp, and nothing downstream reads a line's sign. Goals' share is
`BasisPoints::ONE.saturating_sub(sum)`, which saturates only on a database written before those
rules; the per-share clamp in `compute` is likewise a **silent** backstop.

**The bills, the target, the buffer, the cap, the annual commitment and the goals floor are refused
below zero**, at both writers, by `plan::check_amount`. A negative claim is excess the account does
not hold, and the `max_zero`s in `compute` clamp what is left rather than what is claimed, so none
of them would catch it.

### The pin

The sheet holds a hand-typed `Excess (Fixed)` snapshot, and the need behind it is real: transfers
land about three days after a paycheck, *before* the ad-hoc date, so entering the first leg drops
`checking@adhoc` and collapses `Excess (Actual)` while the other legs are still unentered. The
waterfall would move underneath you mid-payday.

`p` snapshots the floored actual into `setting` and the waterfall runs off it until `P`; `e` on
`Excess (Used)` writes the same key by hand. Whole dollars, never below zero, held at both writers
(`tui::planning::parse_pinned_excess`, `plan::check_pinned_excess`). The screen shows drift since
the pin, and the answer to a stale pin is a fresh one, not a cleared one.

A pin holds the real excess, never what is owed back to checking: that is added on top, so a pin
carrying it would count it twice.

### What goes back to checking is planned, up to what the payday repays

The sheet has no such thing. A container that owes checking gets a smaller transfer, so checking
keeps money this payday could have placed; `compute_absorbing` adds it to the excess instead. The
bound is **`lines.total() − repaid <= pinnable`**: only lines landing in the owing container shrink a
transfer, and anything added beyond that would leave checking through the other lines out of the
target and buffer. It joins the *signed* surplus, because a checking account already short of those is
owed the difference first. Whole dollars, so the lines stay whole; the repayment itself is exact.

### The transfers never total more than the excess

**`lines.total() <= excess_used`, always**, and equal for any excess the app can produce. That is
the property the tests pin rather than any single figure.

The two lines that could break it are the *fixed* biweekly figures that do not scale with the
excess — `current_housing` and `bills`. Everything under them is a share of `remaining_excess`,
which is clamped at zero. So each is capped by what is left when it is reached, and **housing is
paid first**: `Mortgage + HOA` is the payment least able to wait, so `Bills` takes the cut. `Bills`
is capped against the budget less the *floored* housing, so no cents leak between the two.

### Goals is a plug, and what it absorbs is the flooring

`lines.goals` is `excess_used` minus every other floored line, so it absorbs all the flooring and
the totals reconcile exactly. It still clamps at zero because a negative allocation to a savings
goal is not a thing, though every claim above it is already capped.

There is no checksum: substitute the plug's definition into `Lines::total` and every term cancels,
and a figure provably zero for every input is not a check. What states a gap instead is
`Plan::shortfall` — per line, what that line lost to the cap.

### The gates, in priority order

A gate is its place in the priority order and nothing more: `calc` takes `GateState`s by
`Gate::index` and the owner's order (`gate::PRIORITY`). `plan.rs` resolves each from goal ids in
`setting` — never by name.

- **Each gate takes what its goal still needs and no more**, out of the splits in list order — so a
  split giving any of them nothing still fills it, and Goals is never drawn on. `calc` takes any
  number of splits, and knows each by its place in the list alone.
- **A gate on a closed goal draws nothing, and `transfer::plan` refuses the payday.** The waterfall
  is still drawn, because the Gates block is where the gate is pointed elsewhere.
- **A gate switched off reads as `GateState::Off`, the same as one naming no goal**, and its goal is
  still claimed: like a met gate's, it is not among the goals the plug funds. A closed goal is
  refused even under a gate that is off.
- **A gate's line is summed first and floored once**, so separate floors don't leak a dollar out of
  the total.

Each priority has its own tests, because both branches read false in the ordinary case and a gate
with no exercising test silently rots.

### A split is one destination, floored once

What the gates leave of a split's share is one line. Whether the first lands as a down payment or
a mortgage payment is the layer above's question; dividing it here, the way the sheet's `D35`/`D41`
do, floors twice and can leak a dollar.

## The fund allocation targets

`fund::targets` derives three portfolio-wide shares:

```
bonds       = clamp(0, (age − BONDS_START_AGE) × 100 bp, 10,000 bp)   unknown when no birth date is on record
equity      = 10,000 bp − bonds, or the whole 10,000 bp when bonds is unknown
intl_stock  = equity × clamp(0, intl_equity_share, 10,000 bp) / 10,000
us_stock    = equity − intl_stock
```

An unknown age is a third state beside "young" and "old", neither an error nor a zero: the equity
shares divide the whole rather than being told a bond target that is really a question.

**`intl_equity_share` is clamped here, and this is the only place it is bounded.** The import
stores a ratio of two sheet cells without clamping (a negative `J3` stores a negative share), and
refuses only a pair summing to nothing — unlike the Planning splits, nothing downstream of these
shares moves money. The clamp is silent because no screen can write the setting.

## `pro_rata` splits interest by largest remainder

Shares must be whole dollars *and* sum exactly to the total, so it uses the largest-remainder
(Hamilton) method. Dumping the leftover on the largest share — the way the Planning plug absorbs its
own — is wrong here: when several buckets round up at once the correction can exceed a share
(`$2.00` across four equal buckets gives `$1, $1, $1, −$1`). Sub-dollar residue rides with the
largest fractional remainder among the non-zero weights. A negative total is refused rather than
clamped: it means the caller picked up a withdrawal rather than an interest posting. Weights are the
caller's to clamp: `interest_prefill` counts an overspent goal's negative balance as zero.

## Settings reach divisors

`periods_per_year` is user-editable and lands in denominators. **The clamp lives with the divide**:
`biweekly`, `period_days`, `per_paycheck_over_years` and `planning::compute` each `.max(1)` their own
denominator, so a nonsense value cannot take down a screen. Re-clamping in front of one is a
protection that cannot fire, and reads as though the one behind it were not there.
`tui::planning`'s `parse_periods` refuses the value as it is typed, so these are only ever the
backstop. `div_ceil` errors on a non-positive divisor in *every* build: a `debug_assert!` would
compile out of the one build where it matters.

**The days between two paydays are `period_days` of that same count, never a setting of their own**,
so a per-day runway and a per-period spread cannot describe different cadences. A year of whole
weeks (`364`) rather than 365 days, because a pay cadence counts in weeks and `364` divides exactly
by every whole-week cadence; the floor bites only on semi-monthly and monthly counts, whose paydays
are not a fixed number of days apart anyway.
