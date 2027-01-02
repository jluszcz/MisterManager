# MisterManager

A terminal application for tracking money, replacing a per-year spreadsheet.

## Usage

```bash
mm            # launch the application
mm --demo     # the same, with figures and names disguised (needs --features demo)
mm report     # write the HTML report without opening the application
mm mixes      # refresh what each fund you hold is made of, from SEC
mm import ... # load a Money.xlsx workbook (needs --features import)
mm --scratch  # run against a throwaway copy of the default database
```

`--scratch` snapshots the default database into a fresh directory under the system temp dir,
readable only by you, and runs against that, so a new migration can be tried on real data before it touches the real file.
It combines with any subcommand but `backup`, prints the copy's path, and leaves the copy behind
for inspection. A scratch run skips the scheduled backup, since it would be indistinguishable from
the real database's, and writes its report into the scratch directory beside the copy -- on quit
and from `mm --scratch report` -- so it can be compared with the real one.

Screens are `1` Overview, `2` Cash, `3` Credit, `4` Savings, `5` Planning, `6` Recurring Goals,
`7` Funds, `8` Retirement, `9` Recurring Txns, `0` Accounts; `q` quits. **`?` opens the key reference for
whichever screen you are on**, and it is where every key is spelled out — what follows is the part
of the app a list of keys cannot tell you. The screens are laid out for a terminal at least 120
columns wide. Accounts read by the name and color you gave them on screen `0`, everywhere but
Recurring Txns, whose columns leave room only for the code.

Three things hold across every screen that offers them. `t` moves money, wherever that is: one row
on a ledger, every row a plan calls for, or a figure crossing between savings goals. `/` searches
the list, matching amounts typed without the separators the column draws — `1234` finds
`$1,234.56`. And `Esc` gives back everything the screen is narrowed by in one press, because a
screen that narrows two ways should not make you work out which of them is hiding the row you are
looking for.

### `1` Overview

Accounts stacked in bands — checking, then savings, then the cards — with a subtotal under each and
a total under each kind.

`←`/`→` scrub the Paycheck-Eve column against the date derived from the paycheck transaction, which
is always a day still ahead of today: on the eve itself the column names the eve of the paycheck
*after* rather than naming today, and it reads today until a transaction is marked on screen `9`.
`Shift` with them moves a week, as it does on every date in the app, and `Esc` puts the column back on
the derived date in one press, however far it was moved. **The scrub reaches Planning**, whose
excess is quoted at whatever the column is left at.

### `2` Cash and `3` Credit

The two ledgers share one month, so `[` and `]` step both and the two always compare the same weeks.
Each title ends with the balance of whatever `Tab` narrows the screen to — `Cash · Aug 2026 · All ·
Today $42,000.00` — and that figure is the to-date balance the Overview quotes, so neither the month
on show nor a search moves it.

Amounts are shown as they are stored, which means the two screens read their signs opposite ways:
Cash counts money held, so a negative row is money gone and draws red; Credit counts money owed, so
a negative row is the card being paid down and draws green. A charge is uncolored on Credit for the
reason money coming in is uncolored on Cash — it is the ordinary case, and a color on every row is a
color nobody reads.

Narrowed to one account, `r` takes the balance a statement says that account holds and the title
carries the difference after it — `… · Today $1,160.00 · Target $1,200.00 · Δ -$40.00`, green on
the side of the target worth being on and red on the other, a `✓` when they match — so a typo or a
missed row shows up while the rows are still being entered. Which side is which turns over on
Credit, where a balance above the statement is more debt than it says rather than more money.
Nothing is written: quitting forgets every target.

Each ledger has one form that moves money, and `t` and `p` both open it. On Cash it is a transfer to
any other account; on Credit it is a card payment. A payment is what spends from the Bill Payments
goal and opens on the card's next due day, so pay a card from Credit: a transfer to one from Cash
does neither.

### `4` Savings

Every open goal with the container it belongs to. `Tab` filters by container, `[` and `]` by goal
date, `a` opens a blank goal, `p` pays into the selected one, `e` edits it in its panel (below), `t` moves part of its value to another
goal in the same container — typing on its `To` field narrows the goals offered, and an
optional note is recorded on both goals' histories; turning on `Lower target` says the money was
spent towards the goal, so its target falls with its balance (a taxed goal's by the pre-tax part),
and `U` restores both — and `c` ends it — returning its value to unallocated, moving it to
another goal in that container, or sending it back to checking. `U` reopens a goal just ended, with
the value it held.

A goal sent back to checking writes no transfer out. Its container owes the amount until the
next payday plans the money and moves that much less into it, which the Planning screen shows. Once
any of it has been repaid that way, `U` no longer reopens the goal.

Goals with no date lead the list, in an order you set with `Shift`+`↑`/`↓`; goals with one follow,
soonest first, since a deadline decides a goal's place for it. `f` marks a goal for the eye, and
`F` narrows the list to the marked ones; the mark is stored on the goal, so unlike an account's
color it does not survive a `--replace`.

An allocation's amount takes `/N` for a fraction of the container's unallocated remainder — `/2` is
half of it, `/12` a twelfth — and the form names the remainder it would divide before committing.
`t`'s amount takes it too, as a fraction of the goal's balance: `/3` moves a third of it.

`Enter` opens the selected goal's panel: its fields, every allocation its balance is the sum of, and
a line saying what they come to against the target, so an audit visibly adds up.
`Shift`+`↑`/`↓` moves between the fields and the allocations, and `e` edits whichever is highlighted; `e` on Savings opens the same
panel already editing the fields, and saving returns to the list. A figure entered wrongly four batches ago is
rewritten in place rather than offset by a second row, and any row is editable whether a payday, an
interest posting or the import wrote it. What a row cannot change is the goal it belongs to: moving
one across containers would move a goal's value with no cash moved between the accounts. A
misdirected allocation is deleted here and re-entered with `p` on the right goal.

`P` opens the payday worksheet for the container — one amount, a line per goal, and a live
remaining counter, committed as a single batch that `U` takes back whole, unless a goal it moved
money for has closed since. `/N` there sets the
selected lines to a fraction of the amount, dividing again as each digit lands, and `Esc` finishes
the divisor. `i` posts interest from
the container's unallocated remainder.

### `5` Planning

The transfer instructions first — one per destination account — then what a pay period costs, over
the waterfall that worked them out: the excess, the monthly bill block with its biweekly column, the
gates, the split — a list of named shares, with `Goals` taking whatever they leave — and where each
line lands. `↑`/`↓` move between the editable constants and skip everything computed except the
split's `Goals` row, which is there to add a split from and to put Goals first. A percentage takes
up to two decimals, so the split can be `10.5 / 20.5 / 69`.
`e` edits the selected row; on a bill it opens the bill's whole form, label and category included.
`Shift`+`↑`/`↓` moves a bill among the housing bills or among the others.

A gate fills its goal before the split's shares reach their own lines, and takes no more than the
goal still needs. The gates draw in the order shown: `Shift`+`↑`/`↓` moves one, and `←`/`→`
switches one off or back on: off, it draws nothing, as if its goal were met, and keeps its goal and
its place. `e` chooses the goal it fills, or none, on a list that opens filtered to its goal's name
until `Esc` clears it; another goal switches the gate back on. `e` again, inside that list, renames
the gate. A gate whose goal has been closed says so, and no payday is
written until it is pointed at another. Where a line lands works the same way: one whose goal has
been closed stops any payday it moves money in, until it is pointed at another goal or cleared, which
makes its money a withdrawal. A split pointed straight at the account the payday leaves from, which
happens when that account becomes the checking one, stops it too, until it is pointed at another
destination; its row reads `paying account`.

The splits are yours to change. On a split, `e` edits its percentage and name, `d` deletes it after a
confirmation, and `Shift`+`↑`/`↓` moves it; `a`, on a split or on `Goals`, adds one at the end of the
list. The percentages may not total over 100, and `Goals` gets the rest, so a deleted split's share
goes there. The gates empty the first split before they take from the second. With no splits, or all
of them at 0%, `Goals` gets everything and a gate that still needs money says `no split funds it`.
A new split leaves as a withdrawal until its line under `Destinations` is pointed somewhere.

The percentages belong to a named **split profile** — one for while a 401k is being funded and one
for once it is maxed, say — and the Split heading names the one in use. The splits and their order
are the same in every profile; a new split is at 0% in the others. With the cursor in the Split
block, `←`/`→` switches profiles. On the heading, `a` adds one copied from the current one, `d`
deletes the current one, and `e` renames it. Outside the block `a` and `d` add and delete bills. A
switch is live: the waterfall, `t` and the report all divide by the profile showing. The first
import writes the workbook's split into the current profile and leaves the others alone, as long as
the splits are still the three the workbook has cells for (`Future Housing`, `Retirement` and
`Investment`). If you have changed that list it keeps yours, and says the percentages were not read.

A profile can also put **Goals first**, for a year when nearly everything you save for has a date.
`e` on `Goals` asks for an `Overhead`: `Goals` then gets what its goals ask of this paycheck — their
`$/Pay` — plus the overhead, and the percentages divide only what is left. If they total less than
100%, the rest goes to `Goals` too, on a row named `Unassigned`. The overhead lands unallocated, to
place by hand. `0` puts Goals first with nothing over its asks; clearing the field
goes back to percentages of everything. On a paycheck too small for both, the splits and the gates
get nothing. A goal that a split or a gate fills is not among those asking, and the `Goals Floor`
does not apply. A taxed goal with no tax rate cannot be priced, so a goals-first profile is refused
until it can be.

`p` pins the excess so the plan stops moving underneath a payday; pressing it again re-pins at
whatever the excess reads now, and `P` unpins. `Excess (Used)` is an editable constant like any
other, so a figure typed there pins that instead of the one `p` computed. Neither includes money
owed back to checking, which is added on top. A pin also holds what the goals asked, so a
goals-first plan stays put while the payday is allocated.

`f` counts the selected row towards **biweekly expenses** — a bill at its biweekly figure, the
bill-payment `Cap` at its own, the `Goals Floor` at the greater of itself and what the goals cost a
paycheck, a goals-first profile's `Overhead` at itself plus that cost, `Mom & Dad`'s `Annual` at its
share of one paycheck. No other row counts, and the screen says so rather than doing nothing if the
key is pressed on one. The `Expenses` line under the transfers is that total rounded up to a whole
hundred, with the year it comes to beside it, and every row it counted is dotted. What the goals
cost is what each goal the `Goals` line funds still lacks, spread over the paychecks until its date
or until the end of this month next year, whichever is later, so a goal due soon does not swell the
year; when that beats the floor, it is drawn beside it. If the goals cannot be read — a taxed one
with no rate set — only the floor or the overhead is counted and the row says `goals unread`. The total is the
owner's own reckoning and nothing reads it back: it moves no money, and no figure above it moves
when a mark does. An import that replaces the bills clears the marks along with them.

A transfer into a container that owes checking falls by what is owed, on a `Back to Checking` row
under its lines (left out when it is under a dollar), and `t` clears the debt. The lines and the
worksheet keep their full amounts, since the container already holds the difference.

The same money is planned in that payday: it is added to the excess, on a `Back to Checking` row
above `Excess (Used)`, and split by the waterfall like the rest. Only as much is added as the
payday's transfers can repay, so they never take more out of checking than its own excess, and the
rest stays owed for the next payday. A checking account below its target and buffer is filled first.

**The transfers never total more than the excess.** On a payday too small for the fixed bills,
housing is paid first and the line that gave way carries the gap beside it. The excess is the
checking balance at Paycheck-Eve, so a scrubbed plan names its date beside `Excess (Actual)`, and
`t` and `p` act on the figures shown rather than on the derived date.

**When the `Goals` line cannot cover what its goals ask**, `t` prefills the nearest deadlines first:
goals on their last paycheck, smallest first so that as many as possible are completed, then goals
with one more paycheck to come, then the rest in proportion to what they ask.

### `6` Recurring Goals

The table each round of goals is created from. `s` opens the picker, where `Space` toggles an entry
and `Enter` creates every ticked one as a goal in the container the Savings screen's `Tab` names,
all in one transaction. `/` searches the picker, and an entry ticked stays ticked when a later search
hides it.

Whatever the month filter is showing opens already ticked and sorted to the top, since a tick alone
is easy to miss in a list dozens long. Every entry is still listed below, so the filter is a
starting point rather than a cage; an entry that already has an open goal opens unticked, and
`Space` still adds it, because a second open goal against one entry is legitimate.

**Each goal is dated for the year ahead**: a year past the next occurrence of the entry's month, so
a September entry created in August 2026 is dated September 2027, and a March one — already past
this year — is dated March 2028. A biennial entry that already has a goal dated this year steps two
years instead, skipping the year between rather than filling it.

`l` links the selected entry to an open goal that was not created from it — an imported goal, or
one typed with `a` on Savings — so it counts in `Open`. Every container's unlinked goals are
offered with their month and year, those named like the entry and dated in its month first. The
entry's existing links are listed above them, marked, and `u` unlinks one; a goal linked to another
entry is never re-pointed.

### `7` Funds

One row per fund you hold: the investment account it sits in, the ticker, the fund's own name, the
balance you typed for it, how much of it is stock, and how the account it sits in is taxed. `a`,
`e` and `d` add, edit and delete a holding, `Tab` and `BackTab` cycle the account filter, and `/`
narrows by ticker, fund name or account. A ticker is stored in capitals however it is typed, since
it is the key a fund's composition is looked up under and one fund under two spellings is two
funds. Nothing here moves money, so a delete moves no balance either — and none of these balances
reaches the Overview or Net, which stay the spendable net worth the dated ledgers add up to. The
border carries what the rows on screen come to, and the date of the oldest filing behind them: the
stalest input is what bounds everything above it.

The `Fund` name is fetched rather than typed — it is what the fund calls itself in the filing its
composition came out of, so two share classes of one fund read alike and the ticker is what tells
them apart.

`g` refreshes the selected row's fund from its latest SEC filing and `G` refreshes every fund you
hold — every one, not only what the account filter and the search are showing. The status line
says which fund, or how many, before the fetch starts, since the fetch freezes the screen until it
returns. Both need a contact in the config file; see [Fund compositions](#fund-compositions), which
is also where `mm mixes` does the same thing without tying up the screen. Until a fund has been
looked up its `Fund` and `Stock%` columns read `—`: a fund nobody has fetched and a fund that
genuinely holds no stock are different states, so the columns say nothing rather than drawing a
zero.

Above the list sits what the whole portfolio is made of, once anything on screen has a composition
behind it: a row per class with what the age rule asks for beside what you hold and the gap between
them, then what each of the three tax treatments holds of that class. The four classes are U.S.
stock, international stock, bonds, and everything the rule says nothing about — cash, and whatever
a filing left unplaced. Under the rows a bar per treatment, and a `Total` over all of them, splits
those same four in the same colors their labels carry, each segment writing its own share inside
itself. A treatment holding nothing gets no bar. The summary narrows with the filters, so `Tab`
asks the same question of one account that the unfiltered screen asks of the portfolio, and it
covers only the funds it has a composition for — when some holding is missing one, the title says
how many of them it is speaking for. The bond target comes from the birth date the workbook import
reads; with none on record, the bond row's target reads `—` rather than claiming a share of
nothing.

One split at a time can be the **Fund source**, whose line on Planning is what there is to invest.
`s` chooses it from a list of your splits, or `None`; it starts as `Investment`. With an investment
account marked as the one the Fund source's line buys into (its `Default` on screen `0`), the
summary's title also names the source and says how to spend this payday's line —
`Investment $3,891 · USM: $2,460 · ISM: $1,431` — and a `Δ After` column shows each class's gap once
those purchases are made. `i` types another amount to divide in its place, and is the only way to get one while
there is no Fund source; choosing another source with `s` clears it. A class the portfolio is short
of gets at least its target share, so it does not fall further behind as the portfolio grows — the one furthest short first, and only where
the payday can deliver that share whole through a fund in the account; what is left goes where the
gaps are widest. Each purchase is whole dollars and at least $500, so a small payday goes to one
fund. The figure follows the Overview's scrub, as the Planning screen's does, and the recommendation
is judged against the whole portfolio — so it is drawn only while no filter narrows the list.

A pinned payday that repays checking is the exception: once written, the amount it withdrew for the
Fund source stands on Funds, marked `withdrawn`, until the plan is re-pinned or unpinned, another
payday is written, or the source is changed or deleted.

### `8` Retirement

The report's Retirement tab, section for section, in two views; `v` switches between them. What
counts is the holdings under investment accounts marked `Retirement` on screen `0`.

The first view is the **spending plan**: the earliest age projected savings cover spending through the
plan's last age, what a target age needs and would need held today (`←`/`→` steps the age, `Esc`
returns to the plan's own), the spending behind it, the same by age, and a chart of needed against
projected.

`e` edits the assumptions — the birth date the age comes from, and what you expect to spend, save and
earn in a year — and `mm import --replace` keeps them. The amounts are always shown in today's dollars:
each January they rise by the `Inflation` you set, healthcare by its own growth as well, and the
mortgage payment not at all. Saving the form keeps the amounts it shows as this year's, so correct any
that prices have outrun. The report lists the same ones, worked out as of when it was written.

The second view is the savings behind the plan: how much is tax-free against an age rule, and the
accounts. The rule is 10% by 35, 15–20% by 45, and every other age read off straight lines through
those two, extended past both. It reads `Short` by how much, `On track` inside the range, or `Ahead`;
the by-age table runs from your age to 55, each row asking its share of what you hold today. An account
that is only partly tax-free, a workplace plan with a Roth side, takes its tax-free part on screen `0`,
as a percentage (to the hundredth, so `15.5` works) or as a dollar amount — typing into either works out
the other from what the account holds, and the one you typed last is what is kept. That part counts as
tax-free here and in the Funds screen's tax columns.

Below the accounts, two charts draw every cash account's and every investment account's balance
month by month. Each `mm` launch records this month's balances — every ledger account's balance on
the month's last day and every fund's typed balance — and again on quit, overwriting the month so far; a month
already over keeps what was recorded in it, until an `mm import --replace` clears the cash and
credit months and rebuilds them from the new ledger — fund history is kept. A cash month nothing was recorded in is worked out from
the ledger, so the cash chart reaches back to the first row on the first run. A fund's balance has
no date, so investment history starts on the first run and grows a point per month the app is
opened. Credit balances are recorded the same way, but not charted. A run with `--today` records
nothing, since it would write a pretended month over a real one. The charts need a terminal about
40 rows tall; on a shorter one they get whatever the boxes above leave.

The report carries the standing and the milestones as its last tab, with the per-account table the
screen gives up for the charts.

### `9` Recurring Transactions

The rows whose amount and date are known in advance — the paycheck and the monthlies. `p` marks the
transaction the Paycheck-Eve column is derived from. `g` regenerates the selected one and `G` every
one, reporting `removed / released / adopted / inserted`. `X` asks for a date and writes every one
that has not ended out to it. A payment due on a weekend end date still lands on the Monday. The
list is ordered by `Next`, the soonest row each one has ahead of it; `Last` is the furthest.

A `To` account on the form makes a recurring transfer: the amount moves out of `Account` and into
`To` on every occurrence, written as two ledger rows signed the way `t` signs them, and the list
names both ends as `CHK → SAV`.

Rules on Cash and Credit accounts share one Amount column, and each figure is colored the way its own
ledger colors it: a negative cash rule is money gone and draws red, a negative credit rule is the
card being paid down and draws green.

Regeneration adopts a matching unclaimed row before inserting, so the first `g` after an import
claims what the workbook already held instead of duplicating it. One occurrence claims one row: a
second identical one beside it is an extra payment, and stays an ordinary ledger row. A row claimed
on a weekend still to come moves to the Monday the payment lands on. A row it owns on a date the
schedule no longer produces — the mortgage moved by hand from the 1st to the 5th — is *released*
back to the ledger rather than deleted, and so are every one of a rule's rows when `d` deletes it. A
delete never moves a balance.

### Typing

Every box that takes text edits with the readline keys — `Ctrl`+`A`/`E`/`B`/`F`/`W`/`U`/`K`/`D`, as
a shell binds them. `Ctrl` means editing text and nothing else anywhere in the app; `Alt` is unused,
since macOS sends `Option` as `Meta` only where the terminal has been told to.

Every date is typed as `YYYY-MM-DD`, as `M/D/YY` or `M/D/YYYY`, or as `M/D`, which takes the year
that puts it nearest today — typed in August, `9/10` is this September and `3/4` is last March;
typed in December, `11/30` is last month and `1/2` is next month. That is what makes backdating a
row a fortnight, even across New Year, a three-keystroke job. `←`/`→` nudge a date a day, `Shift` with them a week, and `[`/`]` a
month, with the day clamped into the month it lands in: the 30th of January steps to the 28th of
February and stays a 28th on the way back out.

A form editing a row opens on that row's own date, and one entering something new opens on today —
bar a handful that open somewhere more useful. The three that write a ledger row open on the date
the last row added this session was written for, since entering a statement is a run of rows landing
on the same few days. A new goal's opens on the first of the next month, since a goal date is a
deadline. `t`'s confirmation opens two business days out, dated for when the transfers land rather
than for when the plan was read, and the worksheets it queues behind that confirmation open on the
date it wrote — an allocation is the transfer read from the container's side, so both carry the one
date. And a recurring transaction's end date opens blank, because blank means something in its own
right: a rule that does not end.

## Importing a workbook

```bash
mm import path/to/Money.xlsx
```

Accepts `--db <path>` (default `~/.local/share/mistermanager/money.db`) and
`--today <YYYY-MM-DD>`.

**The importer is a build-time feature, off by default**, the way demo mode
is:

```bash
cargo install --path . --features import
```

A default build has no `import` subcommand and none of the code behind it,
and `calamine` — named nowhere else in the crate — is not compiled at all.
The workbook is a document the owner imports from once per edit of it, not
something the application reads to open a database, so the binary that runs
day to day need not carry a spreadsheet parser. The rest of this section
describes that build.

**The first import against an empty database takes two runs of that same
command.** The `Savings` sheet identifies its two blocks by position and
carries no account code beside either, so nothing in the workbook says which
account holds which block. The first run therefore imports the accounts and
stops, printing what to do next: open the app, press `0`, and set the
`Savings` field on the two container accounts. Re-run the identical command
and the whole import completes in one pass. Once both fields are set, no later
run takes two steps — the mapping is read before anything is cleared and written
back after, so `--replace` cannot reopen it.

The accounts arrive named after their codes, in the kind's default band. The
name, color, band, position, interest policy, tax treatment and tax-free part, `Savings` block
and which of the two money forms open on the account are all yours, set on
screen `0`, and no import touches them again: `account` is deliberately outside the tables a
`--replace` clears. Neither is `recurring_txn` — the rules you typed, and the
paycheck flag among them, survive a re-import.

Two of those are `setting` keys rather than columns on the row, and the
`Default` field is where both are pointed: `t` opens its `From` on the account
named for a transfer, `p` on the one named for a payment. They are separate
keys because paying a card and moving savings are separate decisions -- which
is also what lets one account answer for both. A key naming an account that is
gone is not an error here, unlike the `Savings` block's: the form opens on the
head of its list, which is a prefill you can see before pressing `Enter` and
correct on the very screen that sets it.

On an investment account the same `Default` field says something else: whether
the Fund source's line is bought into that account, which is where the
Funds screen recommends funds from. One account at a time answers for it, and
it survives a `--replace` the way the two money-form defaults do.

**`c` on screen `0` archives an account you no longer use**, and `c` again brings it back. It leaves
the Overview and every form, while its past rows stay on the ledgers under its name and can no longer
be changed. It is refused while the account holds a balance or anything still uses it, and the reasons
are listed. An archived account that a `--replace` leaves in use comes back, and `mm import` says so.

An account the workbook does not name is yours to create there too: `a` asks a
code, a kind and a name, and writes the same row an import would — default
band, no color, last among its kind. The code is asked there and nowhere else,
because it is what the next import matches the row against, so giving one the
code the sheet later grows means that import adopts the row rather than writing
a second.

Import refuses to run against a database that already holds transactions or
goals -- re-running an import is not additive, so doing so unconditionally
would silently double every row on a second run. Pass `--replace` to clear
the previously imported data and import fresh:

```bash
mm import --replace path/to/Money.xlsx
```

A `--replace` keeps your splits: the list, every profile's percentages, the accounts they
land in and which one is the Fund source, and does not read the workbook's. The goals are
recreated, so a split that landed in one is pointed at the new goal of the same name. If a
`Down Payment` bucket has been renamed, `Future Housing` follows it to the one bucket that still has
those words in its name. A split with no goal to go to, or more than one, becomes a withdrawal and
`mm import` names it. Set both `Savings`
fields before a `--replace`: without them it clears the data and stops after the accounts, and the
next run is a first import again, which reads the workbook's percentages if the splits are still its
three.

A first import that reads those percentages also points `Future Housing` at the workbook's one
`Down Payment` bucket, unless it already lands somewhere. One you left as a withdrawal on purpose is
therefore pointed at that goal, and has to be cleared again under `Destinations`. Two such buckets
stop the import, since either could be the one.

The whole import runs in one SQL transaction, so a failure partway through
(a half-filled bill row, a missing sheet) leaves the database exactly
as it was before the run.

A database written by an older build is migrated on open: `schema.sql` is a
frozen baseline and every change since is an arm in a chain, so an existing
file takes the arms above its version and a new one takes the baseline and
then all of them. A database written by a *newer* build is refused instead,
naming both versions — the arms that produced it do not exist here. The way
out of that one is the same as it ever was: delete the file and re-import.
Every figure comes back out of the workbook; what does not — the recurring
transactions, and the naming, banding and ordering of the accounts — is quick
to re-enter.

## Fund compositions

What a fund is made of is published rather than typed: `mm` reads it out of the fund's latest
N-PORT filing on SEC's EDGAR, classifies each of its holdings, and stores the result against the
ticker — so one lookup prices every account holding that fund. The same filing says what the fund
calls itself, which is where the Funds screen's `Fund` column comes from; it names a series rather
than a share class, and the registrant beside it in the filing is the trust that holds dozens of
unrelated funds, so it is the series name that is kept.

```bash
mm mixes                # every ticker any holding names
mm mixes --ticker USM   # just this one
```

`g` and `G` on the Funds screen do the same thing without leaving the application, at the cost of
freezing it until the fetch returns; `mm mixes` is the route that does not.

SEC refuses a request that does not say who is making it, so this is off until a config file gives
it a contact:

```toml
# ~/.config/mistermanager/config.toml
[sec]
contact = "user@example.com"   # required
```

There is no default. A run without one refuses and says so rather than asking anonymously.

Requests go out one at a time, well under SEC's published limit of ten a second, and a throttled
one backs off and tries again. A ticker that fails — SEC lists no series for it, the filing will
not parse, the request is refused — is reported on its own and leaves the rest of the run alone,
along with whatever composition that ticker already had. A run where every ticker failed exits
non-zero, so a script can tell it from one where some got through.

The classification is a heuristic, and what it cannot place lands in `Unclassified` rather than
being folded into whichever class looks closest. So does what the filing itself leaves out —
holdings coming to 99.3% of a fund rather than 100% is ordinary, and the seven tenths it is short
belongs to no class the filing named. Both reach the summary inside `Other`, the row the age rule
has no opinion on, alongside the cash: a residual is a rounding artefact far more often than a
real miss, and a row of its own reading `-0.03%` on every ordinary portfolio is a row nobody
finishes reading. What the summary will not do is renormalise a gap away across the classes that
*were* placed — `Other` goes negative when a mix claims more than the whole of itself, and the
holdings no filing was fetched for at all are counted out of the denominator and named above the
table.

## Demo mode

```bash
mm --demo
```

Demo mode is a build-time feature, off by default:

```bash
cargo install --path . --features demo
```

A default build has no `--demo` flag, because it carries none of the code
behind it.

Draws the application exactly as an ordinary run does, with every absolute
dollar figure's digits replaced by another figure's digits, and every account
name and code, goal name, recurring-goal name, bill label, split name, split profile name,
fund ticker, fund name and transaction description replaced by a same-length pronounceable pseudoword — both keyed on a salt drawn once
per run, so one amount draws the same everywhere it appears, one word reads
the same wherever it appears, and whole dollars agree with the figure they
came from.

That costs what a fixed-width mask would have hidden: a figure's order of
magnitude and a name's length are both now visible, and a derived figure no
longer reconciles with the ones under it — a scrambled Net is not the sum of
the scrambled bands above it. It is obfuscation for a demonstration, not a
security control: the salt lives only in the process for the run, and
nothing should be built on it.

Percentages, dates, counts, and the app's own words are left alone — a
percentage is the shape of a plan rather than a sum, a scrambled date is not
a date, and a count over rows the reader can see would read as a rendering
fault. Negatives keep their sign, and the color a figure would have had
either way — red on Cash, green on Credit.

Only the drawing changes. What is typed into a form still parses, so the app
can be driven rather than only watched, and the figures behind the mask are the
real ones: a form opened on a row commits what was already there. `mm import`
and `mm backup` take no such flag, because neither prints a figure. `mm report`
refuses it: the mask is installed by the screens, so a report written under the
flag would carry the real figures it exists to block.

## Report

Off until a config file switches it on:

```toml
# ~/.config/mistermanager/config.toml
[report]
dir = "~/Dropbox/money"   # required; absolute, or under ~
```

`mm` writes a self-contained HTML page of the screens to `<dir>/Money.html`
when it quits — one file, no separate stylesheet or
script, sized to read on a phone in light or dark. Pointing `dir` at a synced
folder is what turns "checked the balance on the laptop" into "checked it on
the phone a minute later."

The Cash and Credit tabs carry the current month, the three before it, and
everything dated after it; older rows are on the screens, where `[` reaches
them.

On the Savings tab, tapping a goal's name opens its history — the same
allocations `Enter` lists on the Savings screen, with their total. When two or more
allocations are older than the ledgers' three months, they are summed into one
`Earlier` line.

The write happens after the TUI has already torn its screen down, the same
timing as the scheduled backup, and a failure prints to stderr rather than
making the run fail. `mm --demo` never writes a report: the file it would
overwrite is the one page nothing can regenerate without quitting an ordinary
session. `mm import` and `mm backup` don't write one either, since neither
launches the screens the page is drawn from.

A quit that changed nothing leaves the page already there alone, so long as it
was written the same day: every figure on it would come out identical, and a
rename in a synced folder is an upload and then a download on the phone.

Both halves of that check are approximations. One is SQLite's own count of the
rows this run wrote, which sees only this run; the other is the page's
timestamp, which records when it was written rather than which day its figures
are quoted at. So a page can be left standing behind an `mm import`, a restored
backup, a hand edit, a session held open across midnight, or a `--today` run —
until the next quit that changes something. `mm report` is never skipped: being
asked for outright is the point.

The page carries seven tabs, in the order the screens are numbered: Overview,
Cash, Credit, Savings, Planning, Funds, Retirement. It opens on Overview. The
page is one file with its data and a small script inside it, so it works on a
phone with no network and nothing to load. On a phone the tabs fold into a
menu at the top and each row folds onto two lines; on a wider screen the tabs
run along the top and every row is one line. Each container's goals sit under
its own heading, and tapping a goal opens its history. Funds gives the
portfolio's value beside its allocation, then each account's value; tapping an
account opens its own allocation and tickers. The Planning tab shows
the transfers and the biweekly expenses over the waterfall that produced them,
and the footer says when the page was written. A goal's `%` is colored the way
the Savings screen colors it — red at nothing saved, yellow at halfway, green
at funded, and every shade between — off the same ramp, so a goal is the same
color on the phone as it is in the terminal.

Cash and Credit carry the three months before the current one, the current
one and every future month, with a dropdown that filters to one month at a
time. Their amounts are colored the way the screens color them — red below
zero on Cash, green below zero on Credit, where it is the card being paid
down. They open on the current month — or on all of them, in the first days of
a month with nothing entered in it yet.

The file is minified before it lands, since a page carrying months of
transactions crosses a sync folder on its way to a phone. Nothing about reading it changes;
only viewing its source does.

To write one without opening the application:

```bash
mm report                    # into the configured dir
mm report --dir /tmp/export  # or anywhere else, config or no config
```

`--dir` is what makes the `[report]` section optional: leaving it out says "do
not write a page behind every quit", which is a different thing from "never
write me a page". Asked for outright, a failure is an error exit rather than a
line on stderr — the same way an explicit `mm backup` differs from the
scheduled one.

## Backups

`mm` uploads a copy of the database to S3 when the last upload is older than `interval_days`. The
check runs last, after the TUI has already torn its screen down, so a slow network holds up only
the shell prompt returning, and a failure prints to stderr rather than making the run fail.

The schedule belongs to the default database. A run given `--db` skips the check entirely: the one
state file records when a backup last ran, not which file it ran on, so uploading a scratch copy
would both leave a key indistinguishable from a real backup and hold the real database's next
upload off for a whole interval. `mm backup` still uploads whatever it is pointed at.

Backups are off until a config file switches them on:

```toml
# ~/.config/mistermanager/config.toml
[backup]
bucket        = "..."             # required
profile       = "mistermanager"   # default; a profile in ~/.aws/config
interval_days = 7                 # default
```

A key the file carries that `mm` does not read — a `[charts]` section, a misspelled
`interval_dayz` — is skipped rather than failing the run, so everything the build does understand
still takes effect. What that cannot hide is a misspelled `bucket`, or a misspelled `dir` in
`[report]`, because neither has a default: the one typo that would leave a feature silently
switched off is still an error.

There is no key prefix. A backup is `money-<timestamp>.db.zst`, a zstd-compressed copy of the
database, at the root of the bucket, which the application owns outright and which holds nothing
else — a prefix would name the only thing in there, while being a string the key and the IAM policy would each spell separately, with
`AccessDenied` as the way they announce having come apart. A `prefix` line in the config file is one
of those unread keys, and does nothing.

One-time setup: `terraform apply` creates the bucket, the `mistermanager.backup` role, and a Roles Anywhere profile for it. The
`mistermanager` AWS profile (dotfiles' `~/.aws/config`) exchanges the `CN=finance-backup` certificate in the login
keychain (dotfiles' `roles-anywhere-cert`) for one-hour credentials for that role, so no static key exists:

```ini
[profile mistermanager]
region = us-east-2
credential_process = aws_signing_helper credential-process --cert-selector Key=x509Subject,Value=CN=finance-backup --trust-anchor-arn <from /roles-anywhere/trust-anchor-arn> --profile-arn <terraform output -raw backup_profile_arn> --role-arn <terraform output -raw backup_role_arn>
```

`terraform output -raw backup_bucket` goes in config.toml's `bucket`.

The profile's `region` line is not optional. The region is read from the profile rather than from the config
file above — a second copy could only ever disagree with the first — so without it every upload
fails, and `AWS_REGION` is the only other place the SDK will look.

The bucket is created here too, as `mistermanager-<account id>-<region>-an`. The name is composed
from the caller's own account and region rather than chosen, which is what lets it sit in a public
repository: a name someone picked would say where the owner's finances are backed up, while a
derived one is legible only to whoever already holds the profile. Nothing about it is public —
public access is blocked four ways, and the only identity pointed at it may `PutObject` and nothing
else, and only as a conditional write that refuses to replace an existing object.

Its lifecycle rules move an object to Standard-Infrequent Access at 30 days and delete it at 548 (18 months).
Thirty is IA's own minimum billable duration, so nothing is charged for storage it did not use, and
IA's retrieval charge is only ever paid on a restore, since nothing reads a backup on a schedule.
IA also bills a 128 KB floor per object and S3 declines to transition anything under it, so the rule
is a saving on a database with a ledger in it and a no-op on one without.

`mm backup --status` prints the last upload and the next due date; `mm backup --force` uploads
regardless of the schedule. `mm backup` uploads whatever database it is given, `--db` included, but
never opens it first: a `--db` naming no file is an error, rather than a new empty database
uploaded as a backup.

To restore, quit `mm` first, then list the bucket, download the object you want and decompress it over the database (`zstd` must be installed):

```bash
aws s3 ls s3://<bucket>/
rm -f ~/.local/share/mistermanager/money.db-wal ~/.local/share/mistermanager/money.db-shm
aws s3 cp s3://<bucket>/money-20260820T140305Z.db.zst .
zstd -d -f money-20260820T140305Z.db.zst -o ~/.local/share/mistermanager/money.db
```

Backups written before the prefix was dropped are still under `mistermanager/`, where `aws s3 ls`
shows them as a single `PRE mistermanager/` line rather than as objects — so until the last of them
expires at 548 days, the newest backup may be in there rather than at the root, and
`aws s3 ls s3://<bucket>/mistermanager/` is what lists it. `mm backup --status` names the object it
last wrote, prefix and all. A backup named `.db` rather than `.db.zst` is an uncompressed copy and
is restored with a plain `aws s3 cp`.

The database runs in WAL mode, so a `-wal` file left over from a crash holds writes of its own; if
it is still there, SQLite replays it into the restored file the next time `mm` opens it, which is
why it has to go first.

Both commands use your own identity. The `mistermanager` profile can only `PutObject` — it cannot
read, overwrite, delete, or list backups.

## Layout

A Rust crate whose layering is enforced by module privacy rather than by convention: the
dependencies that would otherwise reach everywhere are confined by name — `ratatui` to `src/tui/`,
`rusqlite` to `src/db/`, `calamine` to `src/import/`, which is what lets that last one be optional
and a default build carry no spreadsheet parser at all — everything outside `src/db/` reaches the
database through the query modules rather than a connection, ids are one type per table, and
`Cents` is the only money type in it. `AGENTS.md` states each of those rules in
full; the module `AGENTS.md` files under `src/import/`, `src/calc/`, `src/tui/`, `src/report/`
and `src/mix/` go a level below it.

## Development

`pre-commit install` wires up the hooks in `.pre-commit-config.yaml`, which run
`cargo fmt --check` and the Terraform `fmt`/`validate` hooks — the latter two need `terraform` on
`PATH` — alongside the usual whitespace and YAML/TOML checks. GitHub Actions builds and tests every
pull request.

## Tests

`cargo test` runs everything a clean checkout can run. The integration tests assert against a live
workbook rather than hardcoded balances, and skip — printing why — when they cannot find it, so
running them for real takes three variables:

```bash
MM_REQUIRE_WORKBOOK=1 MM_WORKBOOK=path/to/Money.xlsx \
  MM_ACCOUNTS=<checking>,<goals>,<buckets> cargo test --features import
```

`MM_WORKBOOK` is the path to the workbook, `MM_ACCOUNTS` the three accounts no cell of it names —
the current account and the two `Savings` block containers — and `MM_REQUIRE_WORKBOOK=1` turns a
skip into a failure. `--features import` is part of that invocation rather than an extra on it:
every one of the workbook binaries is behind the feature, so without it they compile to nothing and the
run goes green having asserted nothing.

Why there is no default path, and the rest of what that sentence is protecting, are in `AGENTS.md`
under "The workbook is the test oracle". `tests/common/mod.rs` is what reads the three variables.

One test has a different oracle: `tests/sec_live.rs` asks SEC about a real fund, and is the only
thing that would notice EDGAR changing a URL or a field name under the fetcher. It runs outside
`--features import`, and it needs a ticker and the contact
[Fund compositions](#fund-compositions) sets up:

```bash
MM_REQUIRE_SEC=1 MM_SEC_TICKER=<ticker> cargo test --test sec_live
```

`MM_SEC_TICKER` names the fund — a ticker is no more committable than an account code — and
`MM_REQUIRE_SEC=1` turns its skip into a failure, exactly as `MM_REQUIRE_WORKBOOK=1` does.
Everything it asserts is structural, so a quarter's worth of new holdings does not turn it red.

## No real data in the repository

This repository is public and the owner's finances are not. Nothing committed here carries a real
balance, a real institution, a real account code, or a goal name traceable to a real person, and the
tests that do assert against real figures read them out of the untracked workbook at run time.
`AGENTS.md` states the rule in full and carries the invented-fixture vocabulary a new test copies
from.
