# Retirement amounts keep up with inflation

**Intent:** the owner types what they spend, save and expect once, and the plan still reads in
today's dollars years later without retyping every amount.

**Goal:** amounts step up each January by a rate the owner sets, from the year they last saved them.

**Non-goals:** real price data; adjusting within a year; lowering the mortgage in the years ahead.

## Approaches

1. **A rate the owner types** (chosen). Works offline and is one more field. It is an estimate, so it
   drifts from real prices until the amounts are saved again.
2. **Actual CPI, fetched.** Rejected: another outside service, a stored index and a fallback for a
   figure not yet published, for a plan whose other rates are estimates too.

## Design

- `retirement_plan` gains `inflation_bp` and `as_of_year`. A plan already stored takes 2.5% and the
  year it is migrated in.
- Living costs, both savings and Social Security rise by inflation. Healthcare rises by inflation and
  its own growth, which a projection starting at today's age would otherwise lose. The mortgage does
  not move: principal and interest are fixed.
- The adjustment is made where the plan is loaded, so the screen, the report and the form read one
  adjusted plan, and no reader can take the stored one by mistake.
- `e` opens on the adjusted amounts, and saving stamps the year. Opening on the stored ones would have
  a save that changed only the target age stamp old amounts with a new year.
- The form and the page's Assumptions list `Inflation`. The year is not shown or typed.
- An adjusted amount is rounded to the dollar. In the year it was saved, it is as typed, to the cent.
- A day before the stamped year, which only `--today` reaches, adjusts nothing, and a save then keeps
  the later year. A day in a later year than the real one refuses the save.

## Tests

Invented amounts with results worked out by hand, a healthcare check that a later year's projection
agrees with an earlier one's, and a save in a later year that changes nothing twice.
