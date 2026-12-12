# tui — one keyboard across every screen

There is no mouse and no command line: every action in the app is one keystroke, and the owner uses
every screen in a sitting. What that buys is reflexes — the hand that knows `d` deletes the
selected thing does not stop to read the footer — and reflexes are built across screens, not within
one. So the rule the screens are held to runs in one direction: **the same action takes the same
key.** Moving money is `t` wherever a screen offers it, whether that is one row on the cash ledger,
every row a plan calls for, or a figure crossing from one savings goal to another.

The converse does not follow, and holding to it would cost more than it buys. A key is only ever
pressed on one screen, so a letter may mean unrelated things on two of them without ever making the
hand hesitate: `p` pays a card on the ledgers and pins a plan on Planning, and no reflex is caught
between them, because paying and pinning have nothing to do with each other. What breaks a reflex is
the opposite — one action wearing two letters, so that the hand has to remember which screen it is
on before it can act. Reaching for a fresh key because the obvious one is "not quite the same thing"
is the way that happens: the distinction is real to whoever writes the screen and invisible to
whoever presses the key.

**What belongs in this file is what spans screens.** A rule enforced at one item — what a constant
is for, what a form's own prefill does, why one function refuses — is written on that item and
named here, never restated. Two copies of a sentence are two places to edit and one place to
forget, and the copy that goes stale is always the one further from the code.

## The vocabulary a new screen picks from

| Key | Means |
|---|---|
| `a` / `e` / `d` | add, edit, delete — the selected row, or the thing the screen is about |
| `t` | move money from one place to another: between accounts on the ledgers and on Planning, between two goals of one container on Savings |
| `p` | pay a card on the ledgers, pin a plan on Planning — unrelated actions, so the letter is free to serve both |
| `P` | unpin a plan on Planning, mark the paycheck on Recurring Txns — likewise |
| `f` | the owner's own mark on the selected row: a favorite on Savings, a biweekly expense on Planning — one verb, two things worth marking |
| `F` | narrow to the rows `f` has marked, on Savings — a filter `Esc` clears with the screen's others |
| `r` | reconcile the ledgers' filtered account against a statement |
| `l` | link the selected recurring goal entry to an existing goal, on Recurring Goals — no relative elsewhere, so a letter of its own |
| `[` / `]` | step a month: the filter a screen narrows by, or the date a field holds |
| `←` / `→` | move the caret in a text field, step a date a day at a time, or cycle the focused selector — see the invariant below; on a screen, the Overview's scrub, the Planning Split block's profile switch and Retirement's withdrawal rate |
| `Shift`+`←` / `Shift`+`→` | the same nudge, a week at a time on a date; one choice on a selector |
| `Shift`+`↑` / `Shift`+`↓` | move the selected row one place in an order kept by hand: a goal on Savings, an account on Accounts, a gate on Planning |
| `Ctrl`+a letter | edit the text under the caret, in every box in the app — see the invariant below |
| `Esc` | back out of the innermost thing: a form, a search box, a filter, the Overview's scrub, the panel |
| `Tab` | cycle the screen's filter, or move to the next field in a form |
| `BackTab` | the same cycle or field order backwards — `Shift`+`Tab` steps back wherever `Tab` steps forward |
| `/` | filter by typing — and, where a screen has a pot to divide, `/N` takes 1/N of it |
| `Enter` | open a list's choice, or the long form of something the screen only had a cell for |
| `1`-`9`, `q`, `?`/`F1` | switch screens, quit, open Help — answered in `App::dispatch`, above every screen handler, so no screen table names them |

A capital is the same verb on a wider or a second object: `A` opens a whole payday where `a`
allocates one goal, `G` regenerates every recurring transaction where `g` regenerates the selected
one. `g`/`G` is
that same pair on Funds, over a second object — bring what is stored up to date with what it is
derived from, a schedule on the eighth screen and a published filing on the sixth. **The one
divergence is what "every" means there**: `G` on Funds refreshes every ticker any holding names
rather than the rows the account filter and the search have left standing, which is the reading
`mm mixes` takes as well, and `app::funds::refresh_every_mix` is where it is stated.

A new screen takes what it needs from that list before inventing a letter, and invents one only for
an action with no relative anywhere else — or when the obvious key is already spoken for on that
screen by something older. Either way the divergence is written down *here*, not in that key's
`help::Entry` detail. The panel answers "what does this key do", in the fewest sentences that
answer it; "why is it this key" is a maintainer's question, and this file is where a maintainer
looks. `help::tests::no_panel_entry_runs_longer_than_a_glance` is what holds the split up — an
entry that outgrows eight wrapped lines has started answering the second question.

**A `detail` quotes a single-character key it names** — `'a'`, `'s'`, `'y'` — because a bare one
reads as the word it also is ("opening on the same date a does") or as a stray letter where it is
not ("are s on screen 6"). `Tab`, `Esc` and `Enter` are unambiguous already and stay bare. Nothing
enforces this: the article "a" and the key `a` are the same character, so no test can tell them
apart.

`Enter` is the one entry above that a screen answers rather than a modal, and two screens answer it.
On Planning it opens the full account of an unresolved plan — a screen key, not a row key, because
that cursor only ever lands on rows `e` acts on, and making the `unresolved` row selectable would
park the cursor somewhere `e` does nothing with no way to tell that from a key that failed. On
Savings it opens the selected goal's allocation history, which is the long form of the balance cell
that row already carries — the same entry read the other way round, a row key rather than a screen
key, because a balance is a property of the row the cursor is on.

**Inside that history `Enter` is deliberately unbound.** It commits the editor a keystroke away, and
one key that opens an editor in one mode and commits it in the next is exactly the reflex-breaking
case these rules exist to prevent.

## What the footers and the panel share

`help` owns both, so a key cannot be called one thing in a footer and another in the panel. The
app-wide keys are footer chrome rather than table entries — every screen has them, and a copy of
"Switch screens." in every screen's table would crowd out the sentences a reader opened the panel
for. The scroll keys are absent from both, for the same reason and one better:
`cursor::scroll_key` answers them identically on every list in the app.

**The chrome is one string for the whole app, and it is drawn against the right edge.**
`help::chrome` states `0-9 screens · q quit` once — no screen has a say in it, because `0-9` and `q`
are answered in `App::dispatch` above every screen handler — and `App::render` splits the footer row
in two, a screen's own keys filling the left and the chrome holding exactly its own width on the
right. The two keys every screen answers are therefore found in the same place whatever the screen in
front of them costs, and the half ratatui truncates when a terminal is narrower than `MIN_WIDTH` is
the screen's own, not `q quit`.

Who *shows* it is a separate question, and the rule is that the chrome appears only where `dispatch`
actually answers those two keys. `Topic::answers_app_wide_keys` states it — the nine screen topics, and
nothing else — and `App::footer_chrome` asks it through `App::topic`, so one question covers every
modal and all seven search boxes rather than a list of screens re-derived at the call site. That
`dispatch` returns into `modal_key` *above* its `q` and `0-9` arms is what makes the answer false
under a modal: a digit typed into a worksheet's `/` box is part of the needle, a `q` under a confirm
dialog is one of the "any key" that cancels it, and naming a key that does nothing is worse than
naming none. The open Help panel is the one context outside that match — it is not a `Topic`, and
`dispatch` returns into `help_key` above everything — so `footer_chrome` asks about it separately. A
status message withholds the chrome for an unrelated reason: it borrows the whole line for
`STATUS_TTL` and gives it back.

**The shared filter keys lead every footer that has them but the Overview's, in one order, under one
word each.**
`Tab acct`, `[ ] month`, `Esc clear`, `/ search` — `help::FILTERS` states the order and the four
words, and a table reaches them through `help::filter_entry` rather than writing a `Label::Own` of its
own, so a filter over the same thing cannot be called two names by two screens. What a screen still
writes is the `detail`: `Esc` genuinely clears to different places — All and today's window on the
ledgers, All on Savings and Recurring Goals, the derived Paycheck-Eve on the Overview — and the panel is where that difference belongs, which is why
the shared word is `clear` rather than one screen's answer imposed on the others. Two tests hold it
up: `every_filter_key_is_labelled_with_its_shared_word` over every topic there is, and
`the_shared_filters_lead_every_screen_footer_in_one_order` over the nine with footers, less the
Overview's `Esc`, which clears a scrub rather than a filter and follows the arrows it undoes, and
Retirement's, which clears the charts' window and follows the keys that move it. Retirement's `[ ]`
is the one filter key exempt from its shared word: it is labelled `graph start` beside `{ } graph
end`, since `month` would name one edge of a pair.

**A footer must fit `MIN_WIDTH`, and the budget is what decides how a key is labelled.** ratatui
truncates a `Paragraph` from the right, so an over-wide left half runs into the chrome and drops its
own last keys with nothing on screen to say a word went missing.
`help::tests::every_screen_footer_fits_the_minimum_width` measures every screen topic against both
halves plus the separator; `app`'s own width tests measure what `App::footer` composes at
runtime, which a `Topic` alone does not see. The first lever when a screen runs out of room is
`Label::Shared`: several keys join under one word naming what they act *on* — `a/A/i/t money` and `n/e/c/f/F/Enter/⇧↑↓ goal` on Savings, `a/t/p money` on the ledgers,
where the three keys that write new rows join against the `e` and `d` that act on the one selected —
which buys back a whole item's separator per key absorbed, and the verbs it costs are a keystroke
away in the panel, which has room for them. A shorter word is the smaller adjustment beside it —
the `acct` every screen's `Tab` takes. What neither of them does is drop a key: a key nothing
advertises is a key nobody presses, so `Label::Hidden` stays for the entries a footer word would
only say twice, `BackTab` being the one.

**A footer names only the keys that would do something where the cursor stands.** `App::idle_keys`
lists the rest from the selected row and the view state, and `Topic::footer_without` leaves them
out; the panel keeps every key, and a hidden key pressed anyway is still answered by its handler's
own refusal. With no row selected, the keys that act on one go too. A table
puts its other contextual keys last — the ones that follow state, such as `P unpin`, ahead of the
ones that follow the cursor, and inside a `Shared` run at its end — so moving the cursor reflows as
little as possible. The shared filters are never hidden, bar the Overview's `Esc`. A refusal that
only the database can decide is not asked for, since a footer is composed on every draw. Planning's
whole table is wider than `MIN_WIDTH` and may be: its `←/→`, `f` and `⇧↑↓` belong to different
rows, so no one footer holds them together.

**`Shift` is spelled `⇧` wherever a key is printed** — a footer, a panel row — the glyph macOS
prints for it, and one column where the word is six. `⇧↑↓` is what let Savings' move keys into its
`goal` run at all. The arrows under it drop their slash (`⇧←→`, not `⇧←/→`): inside a `Shared` run
the slash is what separates keys, so `n/e/c/⇧↑/↓` would read as two.

**Savings' footer is the one closest to the edge**, at two columns of slack, so the next key that
needs a group is likelier to be its than any other screen's — and both its levers are spent: every
key it has that writes or acts on one goal is already inside `a/A/i/t money` or
`n/e/c/f/F/Enter/⇧↑↓ goal`, which is what bought `Enter`, `t` and `F` their places there, and the
first of those took the ledgers' `money` over `allocate` for the three columns `F` needed. The
ledgers' is the next widest, and both of *its* levers are spent too, the
grouping on `a/t/p` and the shorter word on `Tab`. A footer that overflows has nothing left to fall
back on but a shorter word somewhere.

A status message — a write's result, a parse error, a "nothing selected" — borrows the footer rather
than owning it, and gives it back on its own after `app::STATUS_TTL`. A key press still clears it
sooner, since `on_key` clears before it dispatches; the timeout is for the owner who reads the
message and then does nothing, and would otherwise sit in front of a screen whose keys are missing.
The clock is started in one place, `on_key`, from whatever `dispatch` left behind, so the fifty-odd
sites that write a message do not each have to remember to start it — and it is not started at all
while a modal is open. A message under a modal qualifies the question the modal is asking: the
duplicate rows a payday would land on top of, the field a form refused. No modal repeats it, so one
that faded would leave the question to be answered without it, and under a modal the next key press
is the very thing being waited for. `App::expire_status` is what
drops an expired one, called by `finance-utils`' event loop (`tui::app::run`) before the draw rather than by `footer`, which only
reads: the message leaves the app rather than being hidden inside the one function that shows it.
Expiry is therefore only as prompt as that loop's tick, which is a quarter second.

**The draw is owed rather than unconditional**, and an expiry is one of the three things that owe
one. A frame rebuilds every visible row's strings, so an idle app drawing four times a second is
work for a buffer ratatui is about to find unchanged. What earns a frame is a key press, a resize,
and `expire_status` reporting that it dropped a message — which is why that function answers `bool`,
and why the tick goes on firing whether or not anything is drawn. The loop's `redraws` is the one
place an *event* is asked, and it answers for a key press without asking what the app did with it:
`on_key` clears the status message before it dispatches, so even a key nothing is bound to takes the
footer back, and a list kept per handler would be a list to keep in step with every screen. A missed
frame is a stale screen, which is worse than the wasted one this avoids — so the over-approximation
is the safe side to err on and the direction to keep erring in. Which is also why the loop asks
`is_press` for both the redraw decision and the dispatch beneath it: the two have to widen
together, or a key the app answers earns no frame.

## Which module is which screen

`overview` is the first screen; `ledger` backs both the second and the third, Cash and Credit, from
one type, and `ledger_form` holds the two forms they open — `a`/`e`'s `TxnForm` and `t`/`p`'s
`TransferForm` — beside it, the way `goal_form` sits beside `savings`. `savings` and `goal_form`
are the fourth screen and its forms, the goal form serving `e` and `n` alike and
`GoalTransferForm` backing `t` — named apart from `ledger_form::TransferForm`, the cash transfer
the ledgers open, since one moves money between accounts and the other moves none at all;
`worksheet` backs `A`/`i`, and `picker` backs `s` on the sixth screen. `planning` is the fifth
screen, and the one screen that is a directory rather than a file: `planning/mod.rs` is the screen
state and the cursor that walks it, `planning/view.rs` the waterfall as rows, `planning/target.rs`
what a constant may be edited to and where it lands, and `planning/bill.rs` and
`planning/confirm.rs` the two modals it opens -- `Enter`, which opens the long form of a plan that
will not resolve, and `t`, which confirms a computed plan, writes its payday through
`transfer::execute`, and opens the allocation worksheets prefilled. `planning/test_support.rs` is
the one plan and wiring the other four test against, for the reason `app/test_support.rs` is one
fixture rather than nine. `destination` is the list `e` opens on one of its destination rows, and
`link` the list `l` opens on Recurring Goals. `fund` is the seventh screen and its form: one row
per holding, filtered by investment account and by a
search over ticker and account, with `a`/`e`/`d` adding, editing and deleting one and `g`/`G`
refreshing what a fund is made of. **No move key**, deliberately: a fund's place in the list is the
order it was entered in rather than an arrangement worth making, which is why `db::holding` has no
`reorder` where `db::account` and `db::goal` do. Above that list it draws the allocation summary — the portfolio
by asset class against what the age rule asks for, over whatever the filters have left — whose rows
and apportioning are `crate::allocation`'s rather than this module's, the report's Funds tab
spelling the same ones. The panel also names where this payday's `Investment` line is best
spent — `$TOTAL · TICKER: $N · TICKER: $M` in its title, the total left off when there is one
purchase, and a `Δ After` column beside the `Δ` — and draws both only while no filter narrows the
rows: the purchases are judged against the whole portfolio, so beside one account's `Δ` the figure
would be on another denominator.
`Funds::recommendation` is where that gate is. `i` types the amount divided in place of the
line -- view state like the Overview's scrub, marked `*` in the title the way a scrubbed column is,
surviving reloads and written nowhere -- and `Esc` takes it back to the line once the search and
the account filter are clear, last because a filter hides the recommendation it moves. A letter of
its own, *investment*: `e` is the selected holding's, and `i` on Savings, interest, is an unrelated
action on another screen. `recurring_goal` is the sixth screen, before Funds
so that the screens a payday is worked from sit together. `retirement` is the eighth, beside Funds
because both read the investment accounts: retirement savings against the age rule, read from
`crate::retirement` and drawn with no cursor, and under it two charts of what the cash and
investment accounts held month by month, read from `crate::balance_history`, each with a `Total`
line summing its accounts on the same axis wherever there are two to sum, in the terminal's own foreground, since black would
vanish on a dark theme. The two charts share one scale — the same
months across whichever of them recorded fewer, and the same dollars up — so they read as one
picture rather than two; that scale, the windowing and the Totals are `balance_history::Charts`,
which the report's Retirement tab draws too, so the screen decides only glyphs and the window. An account reaches a
chart through `account_label::account_series`, the third exit beside `account_cell` and
`label_line`, so a line and its legend entry are the account's own color by construction. `e` edits the salary and the birth
date — the first editor the birth date has, pressed here rather than on Funds, whose target the
same date sets, because this is the first screen that needs both. `←`/`→` cycle the rate a
year's withdrawal is stated at, view state too, which `Esc` leaves alone. The rest of its keys move
the charts' window, which is view state like the Overview's scrub: `[`/`]` step its start a month,
the vocabulary's month step; `{`/`}` step its end, the same keys
shifted for the window's other edge, which nothing else in the vocabulary has; `Esc` clears it
back to the whole history; and `w` types both edges into a form — a new letter, because `E`
would read as the full form of what `e` edits rather than a second object. `recurring_txn` is the ninth,
closing out the app's CRUD coverage, and `accounts` is screen `0`, last in the bar because that is
where the key sits on the keyboard and because it is the screen visited least: `a`, which creates
an account the workbook does not name, and `e`, over everything the workbook does not say about
one.

`history` is the modal `Enter` opens on a Savings row: one goal's allocation rows, oldest first,
and the two writes that correct one. It and the report's Savings tab, which draws the same rows
read-only, are the only readers of an `allocation` row in the crate — everything else wants the
sum — and it carries its three modes inside the one type rather than as a
modal over a modal, so `Esc` peels one layer at a time with no flag on `App` saying what to return
to.

`month` is the `[`/`]` filter Savings and Recurring Goals share. `style` is where color is decided —
`ratatui::style::Color` is *decided* there and nowhere else, so no screen grows its own opinion
about what red means. The helpers that carry one of those decisions to a cell — `tui::tinted`,
`widget::field_line_tinted` — have to name the type to pass it, and they reach it as `style::Color`,
which `style` re-exports: every mention is then visibly routed through the module that owns the
choice, and the plumbing stays visibly plumbing. `help` is where the screen footers are joined from — one `Topic` per context,
so a footer cannot drift from the panel that explains it; modal border titles are still written
where they are drawn. `cursor` (finance-utils' `tui::cursor`, shared with Funder) answers the
scroll keys for every list at once, `text` is the line of text under the caret and the keys that
edit one — every box in the app is one — `form` is the
field framework every form in the app is built out of, and the one-field `ValueForm` that belongs
to no single screen; `widget` is how any of them is *drawn* — the centered box, its labelled
lines, and the caret over the character the focused field is on — which is why the help panel and
the destination chooser reach for it too, neither of them being a form at all.
`search` is the `/` box the ledgers, Savings, Funds, Recurring Goals, the worksheet, the
destination chooser and the link list share: the box, its keys, and `Matcher`, which is what a
needle *means* on all seven. All three are finance-utils' `tui::search`, shared with Funder;
`search.rs` adds only `search_spans`, the needle drawn with this app's caret. What every screen
shares lives in `tui/mod.rs`, not in whichever screen needed it first.

`app` is a directory rather than a file, and it is split the same way this section reads: one
module per screen — `app/ledger.rs`, `app/savings.rs`, `app/planning.rs`, `app/funds.rs`,
`app/accounts.rs`, `app/recurring.rs` — and one per modal carrying handlers of its own,
`app/worksheet.rs` and `app/history.rs`. Each is an `impl App` block carrying that screen's or
modal's key handler, its `open_*` forms, its `commit_*` writes and its `reload_*`, with its own
tests beneath it. `app/mod.rs` keeps what is about the application rather than about a screen: the
struct, `dispatch`, `render`, `footer`, `reload`, and the modal, form and help plumbing every
screen borrows. **The exhaustive `match self.screen` blocks stay there deliberately** — a tenth
screen has to be answered in each of them before the crate compiles, and that is the guarantee a
trait object per screen would trade away, so the split is by file and never by `dyn`.
`app/test_support.rs` is what those test modules share: the fixture app, the keystroke helpers and
the accessors that name the open modal, in one place rather than one copy per module.

`modal` is not a screen but the layer over one: the `Modal` enum, which of its variants carry form
fields, which `Topic` each is showing, how each one draws, and what a `Confirm` asks and writes.
`app` keeps the `Option<Modal>` itself and `modal_key`, which says which handler answers a modal's
keys — every arm of it is a call into a handler `app` owns, so that one match stays with them.
Everything else about adding a modal is one file.

The tab bar abbreviates screens six and nine as `6 Goals` and `9 Txns`. It is a row of shortcuts
rather than a set of headings, and the screens title themselves in full the moment they are opened.

## How wide a screen is

`tui::MIN_WIDTH` is the narrowest terminal the screens are laid out for, and its own doc says what
that does and does not enforce. What matters across screens is that every one of them is held to
it by a width test, and that a test writes `MIN_WIDTH` and never the number — so the contract is
stated once and the next retarget is a one-line edit.

Every table gives its fixed columns a `Constraint::Length` sized for their true content — dates at
11, money at 10 to 16 — and hands exactly one column a `Constraint::Min`, which absorbs whatever is
left over. A wider terminal therefore spends all of its extra columns on that one column, and no
screen carries a second layout.

One column of every screen's width is spent before any of that: `tui::GUTTER`, which holds the rows
off the border to their right so the scroll indicator is read against a space rather than against
the last digit of a figure. It comes out of the `Constraint::Min` column with the rest of the
slack, it is spent whether or not a list is long enough to scroll, and it is the row's own right
edge — so the selection bar and the favorite band stop with it.

**A bar spends a fixed count of cells, never a share of its column** — Funds draws four,
`SUMMARY_BAR_WIDTH` wide under the allocation summary, and the constant carries its own reasoning.
`palette::CLASSES` is where the colours are, the same table the report's Funds tab spells in CSS,
so the terminal and the phone cannot disagree about what bonds look like. What the four classes
leave over is the unfilled track rather than a fifth segment — `BAR_REST` is that glyph — and with
`Class::Other` among the four there is normally nothing left for it on the `Total` bar.

**A segment is a background, not a run of `█`.** A full block has no room inside it for the share
it represents, and those figures are what let a reader take a number off a bar instead of tracking
a segment up to the table. A filled background and a run of blocks are the same rectangle, so
nothing is lost; the track keeps its own glyph, being the one part of the bar that is not a
quantity. `style::on_class` is the ink, over `palette::on` — near-black on a light ground and
near-white on a dark one, by Rec. 601 luma, which is what puts `CLASSES`' green and its darker blue
on the same side of the line.

**A share is written inside its segment only where a column of space fits either side of it.**
`segment_text` is that rule and `BAR_TEXT_PADDING` is the column: flush against the join, a figure
reads as belonging to whichever of the two neighbouring colours the eye lands on first. Below that
width the segment says what it always said — its length against the three beside it — and the table
above states every figure exactly, so nothing is unavailable, only uncrowded.

**The bars under `Total` are the tax columns asked the other way round.** A column states one
treatment's classes against the *whole* portfolio, which is what makes `apportion`'s grid foot in
both directions and what stops a reader comparing one treatment's shape to another's without
dividing. Each bar does that division, normalised to what its own pot holds, so "is the Roth
stock-heavier than the 401k" is answered by looking. `BAR_LABEL_WIDTH` is the one column every
name sits in, so the bars share a left edge and can be read down as well as across.

**How many bars there are is a property of the data, not a constant** — `fund::bars` is the list
and `summary_lines` counts it rather than restating it, so the panel shrinks and hands the list
its lines back. **A treatment holding nothing gets no bar**: an empty row of track states what its
own tax column already states, and it is the ordinary case the moment `Tab` narrows to one
account, since an account carries exactly one treatment. **`Total` is drawn only where more than
one treatment is left**, because with one it *is* that treatment's bar — same four shares, same
denominator, the whole of what is on screen being what that pot holds — and two identical bars ask
a reader to compare something with itself. Nothing qualifying at all leaves `Total` alone, which
is the drawing of a database the schema's paired `CHECK` makes unreachable.

**A blank line separates the class rows from the bars**, `BAR_GAP`. The table is figures and the
bars are pictures of those figures; with nothing between them the left-hand labels run straight on
and `Other` reads as one more row of the same list. It is what a panel with one border to spend
has instead of a second.

**The bars carry no legend: the class labels in the table above them are tinted instead.** A legend
is a third copy of the four words — the rows already name them, in the order the segments run — and
it spent the line beside the bar, which on a narrow terminal is the first thing to truncate. So a
segment is paired with its row directly, and the name a reader looks up is the one carrying the
colour. The report's Funds tab keeps its legend and leaves its labels plain, having the width for
one; either way a class is named in its own colour exactly once. `palette`'s
`no_class_color_is_the_negative_color` is what keeps a tinted label from reading as the shortfall
the Δ column beside it spells in red, and `every_class_color_takes_a_readable_ink` is what keeps a
share written on one legible.

**Funds is the one screen whose list pays for a panel above it**, where Savings and Planning spend
their extra lines on a footer below. What the allocation summary costs the rows is
`fund::summary_lines`'s to count.

Why those tests are worth their weight: **a right-aligned cell that gets truncated loses its
*leading* characters.** A `Goal Date` column one column short turns `2026-11-27` into a wrong year,
and a money column one short turns a figure into a smaller figure — a wrong number rather than a
visible ellipsis. That is also why widening one column is paid for out of another on the same
screen rather than out of the terminal, and why a test that pins a cell by absolute position must
derive it from `MIN_WIDTH` rather than write the offset out.

**A column holding one of a closed set of labels takes its width from that set, never from a
number.** `tui::label_width` is that measurement and `accounts::widths` is where the screen's
seven are assembled — five of them off `TaxTreatment::ALL`, `Group::ALL`, `InterestPolicy::ALL`,
`Block::ALL` and `Source::ALL`, the same lists the cells are drawn from. A hardcoded width is a
second statement of how long the longest label is, and a variant added or renamed moves one of the
two; what it costs is not an ellipsis but a word that still reads, so `Investment` reported itself
as `Investme` with nothing on screen saying it had been cut.

The claim is checked against `widths()` rather than against a drawn table, in
`every_column_is_as_wide_as_the_widest_label_it_can_hold`. A drawn table cannot make it: a
`contains` check passes on a cut cell wherever some other column spells the same word whole, which
is how `Investment` stood as `Investme` for as long as it did — `Kind` and `Band` both held it, and
the fixture behind `every_column_fits_the_minimum_width` held no investment account at all. That
test still earns its place, being the one that holds the seven to `MIN_WIDTH` together;
`an_investment_account_spells_its_band_whole` pins the widest of them in a drawn row, and
`an_investment_account_spells_its_tax_treatment_whole` the one column whose header is shorter than
every label it can hold.

`label_width` sits in `tui/mod.rs` rather than on the screen that first needed it, for
`right_header`'s reason and one better: **the Accounts and Funds screens both draw a column off
`tui::tax_labels`** — every treatment, and the widest `NN% tax-free` a part-tax-free account
draws in its place — and a number on one of them is a width the other's list can outgrow in
silence. That is not hypothetical — the Funds column was a hardcoded `13` against a longest label
of twelve, with the only test over it naming `Taxable`, seven: one character of slack, unmeasured.
`fund::the_widest_tax_treatment_is_drawn_whole_at_the_minimum_width` is what asks after the widest
of the set now, on the screen that had no such question.

**`Band` is a reading of the kind as well, which is why there is no `Kind` column.** `Group::kind`
is total — `Checking` and `Savings` are the two bands cash breaks into, and credit and investment
break into nothing, so their band *is* their kind — and `account::set_group` is what refuses a pair
that disagrees. A `Kind` column therefore printed a word the band beside it already implied, and
twice over for a card. What dropping it buys is eleven columns of `Account`, which is most of what
`Tax` spends; `a_cash_row_names_its_band_rather_than_its_kind` and
`a_credit_row_names_credit_once_rather_than_twice` are what hold the reading up. `Row::kind`
survives the column, since the `Interest` cell still asks which kind it is drawing for.

**The one `Min` column is a budget, and an empty screen's message is what it is spent against.**
`Account` takes what `accounts::widths`' fixed columns leave, and the Accounts screen draws its
account-less message as a table cell *in* that column — the only one wide enough to hold a
sentence. So every column added to the screen shortens the sentence the empty state is allowed to
be, and because a clipped cell draws no ellipsis the screen goes on looking like a screen that
finished its sentence: adding `Tax` cut `run mm import` off the end of it and left the two tests
asking after particular words both passing. `the_empty_message_is_drawn_whole` is what refuses that
trade rather than letting it pass unseen, and `accounts::EMPTY` is where the budget it leaves is
written down. A screen whose placeholder no longer fits pays for the column in the message, gives
back a column that was saying something twice, or does not add the column — `Tax` did the first two
in that order, and the message is a comma shorter for the two the trade came up short by.

**A drawn cell is read at its own header's column, never as one string with its neighbour.** Every
column but `Account` is a `Constraint::Length`, so a column one character short draws no ellipsis:
it slides every column right of it one place left. A cell that no longer starts under its header is
therefore exactly that truncation — and stated that way the drawn-row tests above go on holding
whatever the screen grows or drops to the left of the columns they name.

**A key that blocks the event loop announces itself one frame early.** `mix::refresh` is the only
one — nothing in this crate is async, so `g`/`G` freeze the app for as long as SEC takes. The key
handler therefore sets the status and hands the work to the loop as an `app::Deferred`, which runs
it straight after the draw: the sentence reaches the screen before the loop stops answering.
`App::run_deferred` restarts the status clock afterwards, since a result inheriting a clock started
before a half-minute fetch would expire on the frame it appeared in. The screen is still frozen
throughout — `mm mixes` remains the route that does not tie the screen up — and what this buys is
only that it says so rather than looking like a keystroke nothing answered. The two answers that
involve no fetch, an unset SEC contact and an empty ticker list, are given in the handler and
deferred to nothing.

## Invariants worth knowing before editing a screen

- **A paste types only where a key would reach a buffer, and is dropped everywhere else.**
  `App::on_paste` gates on `Topic::takes_editing_keys` and the Help panel, then dispatches the
  paste's characters — trimmed, line breaks dropped — as one action. A screen reads a character as
  a command, so a paste typed there would switch screens on its digits; the worksheet's two digit
  focuses read everything else as an operator, so a paste there keeps only its digits.
- **No screen formats a `Cents` itself.** Every figure a screen draws goes through `tui::amount`,
  `amount_in`, `whole_amount`, `money_span`, `money_text` or `whole_money_span` — or, where it
  lands in prose rather than a cell, through `demo::figure`/`whole_figure` directly. Two reasons,
  and the second is why the rule is absolute: which side of zero wears a color is one decision
  rather than one per screen, and `mm --demo` scrambles every absolute figure's digits at the four
  of those that reach a `Cents` — `amount_in`, `whole_amount`, `money_text` and `whole_money_span`,
  `amount` being `amount_in`'s natural spelling and `money_span` `money_text`'s colored one. A `format!("{cents}")` written
  at a call site is outside both — it draws an uncolored figure, and it publishes a real balance to
  whoever the app is being demonstrated to. `crate::demo` is where the mask lives and what it looks
  like; it sits at the crate root rather than here because `transfer::diagnose` writes the plug's
  figure into the prose this screen draws, and because the refusals `goal` and `db` build — an
  ambiguous Checking band, a duplicate account code, a taxed goal with no rate on record — are
  drawn verbatim by the Planning screen or the status line and are masked where the sentence is
  built.
  - **A `Field` holding an amount keeps the real text and is masked on the way out.** The buffer is
    what commits, so `demo::typed` is applied where the field becomes a `Label` — in each form's
    `display(field)` — and never to what `Field::given` was handed. That is what lets a demo be
    driven rather than only watched: what is typed still parses.
  - **A refusal that quotes a field back is a second way out, and `parse_whole_amount`'s is the one
    that had to be masked.** It fires only on text that *already parsed* as money — cents in a
    whole-dollar field — so what it names is a real figure every time, and a form's amount field is
    prefilled from the row it opened on. `parse_amount`'s own error is safe unmasked for the
    opposite reason: it fires only on text no reading of which is a figure.
  - **A one-field `ValueForm` does not know what it is collecting, so its caller says.**
    `ValueForm::money` is the amount and `ValueForm::new` the plain figure, because the Planning
    screen edits a pay-period count and a split percentage through the same modal it edits a target
    through. `planning::Target::is_money` is what picks between them, and it is the other half of
    `Target::write`'s match: a target is money exactly when its arm parses with `parse_amount`.
  - **`search::searchable_amount` is a match key, not a figure, and is never masked.** A needle is
    matched against the amount itself rather than against what the screen drew, so `mm --demo`
    narrows a list by amount exactly as an ordinary run does; masking it would turn every row's key
    into the mask and leave the owner unable to find anything mid-demonstration. The needle stays
    visible for the same reason — it is a query being typed, not a figure off a row.
  - **Percentages, dates and counts are never masked; a name is.** A percentage is a shape rather
    than a sum — it is what makes the Funds and Planning screens worth demonstrating at all — a
    scrambled date is not a date, and a count over a list of rows the reader can see would read as
    a rendering fault. A name reaches the mask the way a figure does, through `demo::text` rather
    than through the four functions above: it lands in a `Label` or a `Cell` directly, with no
    `Cents` to format first.
    A scrambled figure and a pseudonym are each as wide as what they replace — a figure keeps its
    digit count and its punctuation, a pseudonym keeps the name's own length — so a demo draws in
    exactly the widths an ordinary run lays out, and moves no column.
    - **A string that is part vocabulary and part name is masked in halves, not whole.**
      `account_label::Account`'s widened `Everyday — Cash` is the case: the name is the owner's and
      the kind is the app's, so the kind is held in its own field and joined on *after*
      `render_with` has masked the text. Concatenating first and masking the result is what turns
      `Cash` into a pseudoword, since the mask scrambles every alphanumeric run it is handed and
      has no way to tell which of them the owner typed.
    - **The allocation and goal-transfer forms' amount fields are the fields whose text may be
      either**, so they are the `display(field)`s that ask before masking. `/12` is a count and stays; a typed figure goes
      through `demo::typed`. `form::is_share` is the question, beside the `parse_share` that answers
      it for real, so the two cannot come to disagree about what a divisor looks like. Masking it
      too would leave that field with no feedback at all — what it divides is on the line below and
      scrambled, and `resolved_share` puts the answer beside it scrambled — so `/12` and `/2` would
      read the same right up to Enter.
  - **The net is one test per screen and two sweeps, and both sweeps assert something *arrived*.**
    `a_demo_leaves_no_figure_on_any_screen` walks all ten screens with the mask on and asserts none
    of the fixture's own figures reach the buffer; `a_demo_leaves_no_figure_on_any_form_a_row_opens`
    presses every key that opens a form or a worksheet over a row carrying a figure and asserts the
    same of the modal. The second is not redundant: a screen sweep draws only screens, and a form
    prefills from the row it opens on, so a form is where a real figure is *most* likely to reach
    the screen. `BillField::Amount` was the one amount field this feature first missed, and only the
    form sweep sees it.
    A fixture figure directly before a `%` is not a leak — it spells a share, which the mask
    leaves, as screen 8's one-account `100.00%` does — and `draws_figure` is where the screen
    sweep skips it.
    - **An absence check over an empty table passes for free**, which is the failure mode both
      sweeps are built against. The screen sweep runs on `app_with_two_rows_on_every_list` rather
      than `app` — which has no funds, no recurring goals and no recurring transactions — and
      asserts the mask *appears* on every screen but Accounts, the one screen that draws no figure.
      The form sweep asserts `modal.is_some()` before it looks at the buffer, because a key that
      finds nothing to open on leaves the screen as it was: `('2', 'r')` needs the account filter
      `r` reconciles against, and `('6', 'e')`/`('6', 'd')` need a holding under the cursor, which
      is why those two route to `app_with_two_rows_on_every_list` rather than `planning_app`.
  - **Text is masked where it becomes a `Label` or a `Cell`, never where a screen builds its rows.**
    A form prefills from the row a screen is holding, so a pseudonym written into view state is a
    pseudonym `Enter` would commit. `App::open_goal_edit` is the example: it hands `GoalForm` the
    selected row's own name, and the mask is applied only in `display(GoalField::Name)`, never to
    what the row handed the form. The same two-sweep shape the figures use holds this shut:
    `a_demo_leaves_no_name_on_any_screen` walks all ten screens with the mask on and asserts none
    of the fixture's own names reach the buffer, and `a_demo_leaves_no_name_on_any_form_a_row_opens`
    presses every key that opens a form or a worksheet over a row carrying a name and asserts the
    same of the modal. `a_demo_draws_a_pseudonym_in_a_name_field_and_commits_the_name` pins the two
    halves against each other directly: the field draws a pseudonym and `commit` still returns the
    row's real name.
- **Every editable Planning constant is a `Target` variant**, which owns both its `Key<T>` and how
  its text parses — the same construction as `gate::Gate`. Never write a Planning key at a call
  site. The enum lives in `plan_rows` and the half that is this screen's — how each arm's text
  parses, and where it is written — is an `impl` here: which row *is* which constant is a fact
  about the waterfall, and a screen that paired them again would be pairing them a second time. A row's `Editable` says which of the two kinds of edit `e` opens on it — a constant into a
  field, a destination into a list of goals — and the cursor skips every row carrying neither.
- **Some destination rows are read-only, and for reasons that differ.** The plug has no key to
  point anywhere. Retirement and Investment hold an *account* id, and unset there means the
  money leaves the tracked system, which is how they are meant to stand. And Roth and Emergency Fund
  borrow `gate::Gate`'s key — deliberately, so a line and its gate cannot name two different goals —
  which means writing it is never only a destination change: `plan::compute_from_db` reads the same
  key as that gate's remaining shortfall, so a pick there would decide whether the gate fires and
  re-route four other lines' amounts. The Gates block is where that is done: `e` on a gate's row
  opens the same list, over the same key. A destination row must not become a second, quieter door
  to it.
- **A date field is `form::DateField`, and that is where every rule about one lives.** The text and
  the reading of it are one value, because a date is the one field whose meaning depends on *when*
  it is being typed — the `M/D` shorthand needs a `today` to resolve against — and a bare `Field`
  beside `finance-utils`' `tui::date::parse` is two halves a form has to keep in step itself;
  `DateField::parse` is that call over the field's own text. Every date in the app
  is one: both ledger forms, the allocation, goal and close-out forms, the worksheet, both dates on
  a recurring transaction, and `t`'s confirmation. A new form asks for a `DateField` rather than
  assembling one.
- **`←`/`→` step a date a day at a time, wherever there is a date, `Shift` with them a week, and
  `[`/`]` a month.**
  The Overview scrub, the worksheet's date, both dates on a recurring transaction, and the date
  every form and confirm dialog opens on all answer the same keys the same way — the reflex is
  "nudge the date", not "nudge the date on the screens that happen to have wired it". On a form the
  arrows arrive through `FormFields::choice`, which reads **the field under the caret** and is the
  one place all three readings are written: a text field moves the caret a character, a date steps
  a day, a selector cycles. A selector typed into — `Focused::Filter`, `t`'s and `c`'s `To` on Savings, one
  `goal_form::DestinationPick` behind both so the two cannot search differently — is
  still a selector to the arrows: the typing narrows the list, `FormFields::refilter` re-narrows
  it after every changed keystroke, and the arrows cycle what is left. A form says which kind it
  has focused, once, in
  `FormFields::focused` — an arrow pressed on the date must never move the account beside it, and
  a form that answered "which kind of field is this?" in two places would answer it differently in
  two places. **The draw asks the same method**: `FormFields::caret` is a provided default over
  `focused`, which is what makes every `render_*` take its form by `&mut` for a draw that changes
  nothing. Four rules hold the date's meaning together:
  - **A field that does not parse as a date is left exactly as typed.** The arrows nudge a date that
    is already there; they do not conjure one. That is what keeps them off a half-typed date, and
    off the two empty fields that mean something in their own right — an undated goal, and a
    recurring transaction with no horizon, which is the paycheck. Seeding either from an arrow press
    would date a goal, or end a rule that does not end, with a keystroke that reads as an adjustment.
  - **A step counts as the user's own**, the same as a keystroke: `DateField::step` writes through
    `Field::retype`, so a date arrived at by pressing an arrow is not a prefill an accepted
    suggestion may overwrite. `Field::fill` is the untouched counterpart, which is what a
    suggestion uses.
  - **The typing never goes away.** A date field stays free text — the arrows are the nudge, not the
    only way in — which is why `-` still types on the worksheet's date focus and why every date is
    still parsed at commit rather than only ever assembled by arrow.
  - **One step type, so a modifier cannot mean a week on one handler and nothing on the next.**
    `form::Step` carries an amount *and the unit it counts*, and hands a selector `direction()`
    alone; the week step itself is finance-utils' `Step::NEXT_WEEK`, and `tui::WEEK` is what the
    rest of the app counts a week in; and `app::week_step` and `app::month_step`
    are how the three handlers that answer a step key themselves — the Overview scrub, the
    worksheet, and `t`'s confirmation — read the modifier and the brackets. A selector steps **one**
    choice under `Shift` rather than none: it has no week to move, and a modified arrow the terminal
    delivers and the app drops is a dead key with nothing on screen to say why.
    - **The unit is why a step is not a number of days**, which `form::Step` and `Step::apply` say
      between them: a month is 28 to 31 of them depending on where it is stepped from.
  - **`[`/`]` reach a date *field*, and only a field.** The bracket is an ordinary character
    everywhere else — a description may hold one — so `FormFields::step_month` reports whether there
    was a date under the caret and the handler types the key when there was not. That is the whole
    difference from `choice`, which every kind of field answers. The Overview scrub is deliberately
    outside this: it is a scrub rather than a field, and `[`/`]` on a *screen* already step that
    screen's month filter, so a footer there reading `[ ] month` beside no filter at all would be
    the one thing worse than the key doing nothing.
- **Every text box in the app is a `text::TextBuffer`, and the caret is the buffer's.** A form's
  `form::Field` is that buffer plus "has the user touched this"; a `search::SearchBox` is the same
  buffer plus "is the box open". Both answer one dispatcher, `text::edit_key`, which is to text
  what `cursor::scroll_key` is to a list: `Ctrl`+`W` deletes a word in a form field, in a `/` box
  and on the worksheet's date because it is written once rather than in each of them.
  - **`Ctrl` means editing text and nothing else, anywhere in the app.** `Ctrl`+`A`/`E` to the ends
    of the line, `Ctrl`+`B`/`F` a character, `Ctrl`+`W` the word before the caret, `Ctrl`+`U`/`K`
    back to the start or on to the end, `Ctrl`+`D` (and `Delete`) the character under it. A `Ctrl`
    combination nobody has bound is **dropped rather than typed**: as a bare `KeyCode::Char` it
    would otherwise arrive in the buffer as its own letter, which is what `Ctrl`+`C` used to do.
    That rule is also why the worksheet's operators — `s`, `w`, `z` — are guarded against it: a
    hand reaching for "delete the last word" must not spread the pot.
  - **A modified character stops at `App::dispatch` wherever there is no caret to edit**, which is
    the same rule read from the other end: `text::is_bare` says whether a press is the character it
    appears to be, and `help::Topic::takes_editing_keys` says whether this context has a buffer for
    it. Where it does not — a screen, a confirm dialog, the picker, the destination chooser with
    its box shut — the combination is dropped before any handler sees it. Without that the drop
    inside `edit_key` covers only the boxes, and every screen goes on reading the bare letter: on
    Savings `Ctrl`+`F` is the `f` that writes `goal.favorite`, and `Ctrl`+`D` raises a delete. It is
    the confirm dialogs' second exception to "any key but `y` cancels", beside `?`: a modifier the
    app does not bind is not a keystroke it received.
  - **`Alt` is deliberately unbound, and unbound means dropped.** macOS sends `Option` as `Meta`
    only where the terminal has been told to, so `Alt`+`B` is a word-motion that silently does
    nothing on the machine this app is used from. `Ctrl`+`B`/`F` are the motions instead. `Shift`
    is the one modifier a typed character may carry, since it is how a capital arrives at all.
  - **`text::edit_key` says what it did, and the box acts on that.** `Changed` is what re-asks for a
    form's suggestions and re-narrows a search box's list; `Moved` is a motion, or a kill with
    nothing left to kill, and must do neither — a caret dragged back across a needle leaves every
    row where it was. `Ignored` is a key that was never ours, and the caller decides what it means.
  - **The arrows are not in `edit_key`,** because in a form they belong to the date and the
    selector as well. The caller that knows a text field has the focus is the one that may read
    them as the caret, which is `FormFields::choice` in a form and `search_key` in a box that has
    neither a date nor a selector to share them with.
- **The caret is reverse video over the character it is on, and it is `widget::value_spans` that
  puts it there.** A block *over* a character rather than a bar *between* two of them: a bar costs
  a column, so the value shifted right of the caret every time the caret moved through it and the
  field read as though a space had been typed into it. `value_spans` splits the one span the caret
  falls in and patches `widget::caret_style()` onto that character, keeping the span's own style
  underneath — so an account keeps its colour with the caret in the middle of it, swapped into the
  background. Every box goes through it: a form's field, every search footer, the destination
  title, and the worksheet's date.
  - **At the end of a line the caret sits on the space past it,** which is the one place it costs a
    column, and where a terminal's own cursor sits too. A **selector** draws it there always: its
    text is the choice rather than a buffer, and so does the worksheet's **amount**, a figure
    digits are pushed onto and rubbed off the end of.
  - **The offset is honoured only where the text on screen *is* the text in the buffer.**
    `form::Caret` carries both, and where they differ the caret goes to the end. That is what keeps
    it out of a **figure `--demo` has scrambled**, where a caret sitting inside it would count the
    digits back out even though the count lands in bounds — and out of a **name `--demo` has
    replaced with a pseudonym**, which `Caret::offset` sends to the end for the same reason, since
    a name field is a buffer like any other and `display` masks it on the way out. Comparing the
    text rather than its length is what makes it airtight — a scrambled figure and a pseudonym are
    each as wide as what they replace, so a length check alone would place the caret inside every
    figure and every name a demo draws.
  - **A search box draws its caret only while it is open.** `SearchBox::caret` is `None` once
    `Enter` has left the filter narrowing the list, because a kept filter takes no keystrokes. The
    ledger title is the one echo that never carries a caret even so: the box itself is in the
    footer there, and two carets on one screen would leave it ambiguous which is taking the typing.
    The destination chooser and the link list have no footer, so each title *is* the box and does
    carry one — which is why `Chooser::title` and `Linker::title` return a `Line` where every other
    title is a `String` or a `Label`.
    `App::footer` returns one for the same reason. Being the only place the box can be drawn is
    also why that title shows it **as soon as it opens**, empty: `/` on a title that waited for the
    first character would leave the screen unchanged, and the `Esc` closing the box after it would
    look like a second key that does nothing.

- **A form with autocomplete puts its description ahead of its amount.** Accepting a suggestion
  fills the amount, so an amount sitting *before* the description meant tabbing through a field the
  suggestion was about to write anyway — and tabbing off the description now lands on the figure
  that arrived with it, which is the one worth checking. `TxnField::ORDER` and
  `TransferField::ORDER` are both tab order and render order, so the screen and the hand cannot
  disagree.
- **A suggestion never moves an account the ledger's filter named.** `txn::autocomplete` returns a
  description, an amount and the account the matched row was written to, and `TxnForm` takes the
  last two only where the hand has said nothing. An account that arrived from the `Tab` filter has
  been said: entering rows from one account's ledger is a statement about where they land, so the
  suggestion brings its description and its amount and leaves the selector alone, exactly as it
  already leaves an amount that was typed. `All` names no account, so there the selector is a bare
  default and the suggestion's own account is the better guess. The account half of that rule is
  `form::AccountChoice` — the selector and the "has the hand said anything yet" flag as one value,
  so the two forms that carry one cannot come to answer it differently. `TransferForm` takes no
  account from a suggestion at all — a one-sided row's account says nothing about which side of a transfer
  it belongs on.
- **Suggestions prefer the rows the form is entering for.** `AccountChoice::scope` is the one
  answer: the chosen account once the hand or the filter has said one, else the kind every offered
  account shares, else nothing — so `All` on a ledger still prefers its own kind, and the recurring
  form, which offers both kinds, prefers nothing until an account is picked. `txn::autocomplete`
  ranks by the nearest tier a description reaches -- the account, then its kind, then anywhere --
  and fills from its latest row there, so `Interest` brings this account's figure rather than
  whichever account earned last, and never a figure signed for the other kind while one of this
  kind exists; descriptions only used further out follow rather than vanish.
- **A form's prefilled fields lead, and it opens on the first field the hand has to fill.** Those
  are two rules, and on `TxnForm` they point at different fields: the account arrives from the
  ledger's own filter and the date from the last row added, so `TxnField::ORDER` runs
  `Account, Date, Description, Amount` — two defaults to scan, then two fields to type — while the
  form opens focused on `Description`, which is `ORDER[2]`. A form that opened on a field it had
  already answered would cost two `Tab`s before the first character, every time. `Shift`+`Tab`
  reaches the defaults on the rounds where one of them is wrong.
  **`TxnForm` and `AllocationForm` are the forms both rules hold on, and the other three each keep
  one.** `AllocField::ORDER` runs `Date, Amount, Note` and opens on `ORDER[1]`: the date is
  prefilled and leads, and the amount is the first thing the hand has to fill — `a` is pressed in
  runs, so a `Tab` before the first digit is a keystroke charged on every row. It opens there
  **whichever subject it has**: the correction `e` builds on the history screen arrives with every
  field prefilled, so the second rule has nothing to point at, and the amount is what a correction
  is about — the rows most worth correcting are the ones the import and the interest postings
  wrote, which is the same fact that gives that subject its `Precision::Cents` reading.
  The rules are worth stating anyway — they are what a new form is designed against — but a reader
  checking one against `ORDER` will find the exemptions, so they are named here rather than left
  to be rediscovered as bugs:
  - `RecurringTxnField::ORDER` runs `Description, Amount, Account, Cadence, Anchor, Horizon` and
    opens on `ORDER[0]`, so the second rule holds and the first does not: the prefilled `Account`
    and `Anchor` sit *after* the typed `Amount`. What leads on `TxnForm` are two prefills that
    arrived **answered** — a filter the owner set, a day they last worked on — while this form's
    account is index 0 of a list nothing chose and its anchor is today because a form has to open
    somewhere. Leading with those would put two fields still to be decided ahead of the two that
    say what the rule *is*, which is the cost the first rule exists to avoid rather than a case
    of it.
  - `TransferField::ORDER` opens on `Date`, which is prefilled, so the first rule holds and the
    second does not. `t` and `p` are pressed once or twice a sitting where `a` is pressed in runs,
    and every other field is either prefilled from the kind (`Transfer`, `CC1 Payment`) or a pick
    from a list, so there is no run of typing for an opening `Tab` to be measured against — and
    the date, arriving from `App::entry_date`, is the guess on the form worth seeing. `a` answers
    the same hazard the other way, by naming the date in its confirmation, because there the
    keystroke is charged on every row.
  - `CloseField::ORDER` runs `Date, Destination` and opens on `ORDER[1]`, so the first rule holds
    and the second does not — not because there is nothing to type, but because the *decision* is
    the destination. A close-out is a goal ending on the day it is being ended, so the prefilled
    date leads and is right nearly every time, while `To` is the field the form exists to ask:
    which sibling the balance moves to, or whether it goes back to unallocated. Opening there is
    what makes `c` `←`/`→` `Enter` rather than `c` `Tab` `←`/`→` `Enter`, and the date is one
    `Shift`+`Tab` away on the rounds it is wrong.
- **`a`, `t` and `p` on a ledger open on the date the last row *added* this session was written
  for.** `App::entry_date` is view state beside `adhoc`, and says at its declaration what `None`
  means and why one field serves both ledgers and all three keys. Entering a statement is a run of
  rows landing on the same few days, so the day the last one was written for is a better guess than
  today. **Only an add writes it**: `e` is a correction to a row already written rather than a
  statement about the day being worked on, and a fix to something months back that dragged the next
  new row there with it would be worse than no memory at all. `App::entry_field` is the one place
  the fallback to today is written, so two forms cannot open on different answers.
  - **`p` defers to the card's own cycle first.** A card paid before opens on a month after its
    last payment, rolled off a weekend (`transfer::next_payments`), and follows `To` until the
    date is touched, the way the `<CODE> Payment` prefill does; only a card never paid falls back
    to `App::entry_field`. A card is paid once a cycle, so its last payment is a better guess than
    the day the statement sitting happens to be on.
  - **The confirmation names the date, whatever it is.** The form opens on `Description` rather
    than on the date, so a row can be written without a keystroke ever visiting the date field,
    and the status line is the only place the day it landed on appears — which matters most
    exactly when the prefill is stale and the ledger's own month window is showing somewhere else
    entirely, so the row is not on screen to contradict it. Unconditionally, because a line that
    spoke up only when the date was surprising is a line the eye learns to skip on the rounds it
    says nothing.
  - **The day a form opens on and the day its `M/D` shorthand resolves against are two different
    facts**, which is why `TxnForm::add` and `Worksheet::on` take an already-built `DateField`
    rather than a day to open on. What goes wrong with two adjacent `NaiveDate` parameters is
    `TxnForm::add`'s to say.

- **`t` and `p` open their `From` on the account the owner named on screen 0, and `t` opens its
  `To` off it.** `default_source::Source` is the pair of `setting` keys; `App::open_transfer` and
  `open_payment` read one each. Two keys rather than one, because paying a card and moving savings
  are separate decisions — and separate keys are also what lets one account answer for both.
  - **The `To` adjustment belongs to `t` alone**, and is the bug the whole thing started as: `t`'s
    destination list is *every* account, so both selectors at the head of their lists opened the
    form on a transfer from an account to itself — the one pair `TransferForm::commit` refuses. `p`
    needs no such step: its two lists are disjoint by kind, so no card it opens on can be the cash
    account paying it.
  - **`p` on the Credit ledger opens its `To` on the card the ledger is filtered to**, for the
    reason `a` opens on it: a payment misfiled to the head of the list is a plausible slip in exactly
    the workflow `Tab` exists for. The Cash ledger's filter names a cash account and reaches neither
    selector.
  - **An unset key and one naming an account that is gone are the same state**: `opening_index`
    falls back to the head of the list. This is a prefill rather than a resolution — nothing is
    spent on the answer, and the owner can see which account the selector landed on before pressing
    Enter — so the root `AGENTS.md`'s rule about dangling keys does not reach it. Refusing to open
    would also be a refusal to open the form the owner uses most, over a setting corrected two
    screens away.
- **One form backs `t` and `p`, and `TransferForm::title` is what says which one is open.** They
  write different things — a transfer is money moving between accounts the owner holds, a payment
  is cash settling a card — and a modal titled `Transfer` over a `CC1 Payment` description tells
  the owner they pressed the wrong key, at the point where they still can. The title lives on the
  form beside `TransferKind` rather than at the render call, so a third caller cannot open it under
  a title that describes neither.
- **The app reads two modifiers, and each means one thing.** `Shift` on `←`/`→` is always the same
  nudge with a bigger step, and on `↑`/`↓` it moves the row the cursor is on rather than the cursor
  — `Move::from_key` reads it, ahead of `cursor::scroll_key`, which matches the bare arrow and would
  otherwise take the press as a scroll. The nudge is on the key that already means "move this", rather than a second letter for
  one action, and it reaches every date rather than only the Overview's — a horizon several paydays
  out is the plausible question on the scrub, and a bill three weeks off is the same question on a
  form. A week is the step that reaches the middle of the fortnightly paycheck cycle in one press
  and the cycle after in two. **Shift and not Ctrl on the arrows**: macOS claims `Ctrl`+arrow for
  its own spaces, and a key the terminal never receives is a key that does nothing with nothing on
  screen to say why.
  `Ctrl` always means **editing the text under the caret**, and never anything else — see the
  editing-keys invariant below. Nothing reads `Alt`.
- **A date is typed as `YYYY-MM-DD` or as the `M/D` shorthand, and every rule about either is
  `form::DateField`'s.** Which year the shorthand takes is `parse_shorthand`'s to say, and how the
  two spellings share one field is `DateField::display`'s.
- **A date field entering something new opens on today, and the ones that do not each say why.**
  `DateField::today` is the default and most fields take it. The exceptions:
  - The three forms that write a ledger row — `a`, `t` and `p` — open on `App::entry_date` through
    `App::entry_field`, which is today until a row has been added this session. The bullet above is
    the whole of why.
  - A new goal's `Goal Date` opens on the first of the next month, through `GoalForm::opening_date`:
    a goal date is a *deadline*, and today is never one.
  - `t`'s confirmation opens two business days out, through `calc::business_day::add(today, 2)`:
    the rows it writes are dated for when the transfers *land* rather than for when the plan was
    read. `business_day::add` skips weekends and deliberately carries no holiday calendar, which
    is the other half of why this date is editable at all.
  - The worksheets `t` queues behind that confirmation open on the date it wrote, through
    `Worksheet::on`: an allocation is that transfer read from the container's side, so the two
    carry one date, and a sheet left on today would credit the goals days before the cash reaches
    them. It is the *confirmed* date rather than the two-business-day default, since the owner may
    step it before committing. `A` and `i` open a worksheet of their own and stay on today, which
    is what they are entering.
  - A recurring transaction's `End` field opens blank, because blank is a supported state — a rule
    that does not end — and `parse_opt` is what reads it back.
  - The cadence selector opens on `monthly` rather than on `Cadence::ALL[0]`. A two-option selector
    has no neutral setting, so it opens on the commoner answer: nearly every recurring transaction
    is monthly, and the biweekly one is the paycheck, entered once.

  A field **editing** an existing row is not an exception and takes `DateField::given`: it opens on
  that row's own date, which is what editing one means. `given` marks it touched for the same
  reason `Field::given` does — a real date the owner can see and did not ask to change.
- **The Overview scrub is the one thing a key changes on another screen.** `←`/`→` and `Esc` move
  `App::adhoc`, and Planning reads that same date: `Excess (Actual)` is the checking balance at it,
  and so is every figure below. `App::move_adhoc`, which both go through, therefore reloads both
  screens, and `t` and `p` act on the
  scrubbed plan, since a confirmation or a pin quoting a different day than the rows above it is
  the failure this exists to prevent. Overview marks the scrub on its column header; Planning has no
  header to mark, so `build` puts the date in the `Excess (Actual)` extra column, `*`-suffixed, and
  only when `View::scrubbed_adhoc` is `Some`. `App` decides whether the plan is scrubbed — the
  screen only renders what it is handed.
  **The drift the press reports is a status message**, written by `App::move_adhoc` and expiring with
  every other one. It says what the press did rather than what the screen is, so a scrub left
  standing while its columns are read costs the Overview's keys for four seconds rather than for
  as long as it stands; the `*` is what carries the state after the message has gone. Landing back
  on the baseline reports that instead of a `+0d` drift, since an arrow that undoes a scrub is
  still an arrow that did something.
  **`Esc` is the scrub's `clear`**, back onto the baseline in one press however far the arrows
  went, and it reports the same `back to Paycheck-Eve` an arrow landing there does. Unscrubbed it
  says nothing, since no date moved, and the footer names it only while a scrub stands — through
  `footer_without`, as `P unpin` is named only while a pin does. It is the one `Esc clear` drawn after a screen's own keys
  rather than among the shared filters ahead of them: the Overview narrows nothing, so the key is
  the scrub's way back and sits after the arrows it undoes.
- **`p` always pins, and `P` is the only way out of a pin.** The pin freezes `excess_used` so the
  waterfall holds still while a payday's legs are entered — transfers land *before* the ad-hoc
  date, so each leg entered collapses `Excess (Actual)` with the rest still to go, which is the
  whole reason the pin exists (see `src/calc/AGENTS.md`). `App::pin` and `App::unpin` each say why
  theirs is not a toggle, why the two keys move together, and why only one of them is refused
  without a live view. What belongs here is the vocabulary: the capital is the *inverse* of `p`
  rather than the usual "same verb, wider object", and it is named on the footer only while
  something is pinned, through `footer_without`, though the key is live either way and says
  "nothing pinned" rather than failing silently. The status line says `re-pinned` rather than
  `pinned`, so a press that replaced a pin does not read as one that made the first.
  - **`e` on `Excess (Used)` pins too, and it is the only way to pin a figure nothing computed.**
    `p` freezes the floored actual; the row takes an arbitrary one. That is the sheet's hand-typed
    `Excess (Fixed)` cell, back as a row — the need it answers is the payday whose excess the owner
    knows better than the balance does. It is a `Target` like every other constant on the screen, so
    it goes through the one `Target::write`, which is what keeps both pin keys moving together here
    as well. Whole dollars, refused below zero, and an empty field does not parse — so the row can
    create or replace a pin and never clear one.
- **Planning leads with the transfers, not with the sheet's first row.** The rows `t` would write
  head the screen, the Biweekly Expenses line sits under them, and `Planning!C1:G41` follows
  underneath that, Target and Buffer first. Both of the first two are answers rather than working,
  which is what puts them above the blocks that produced them. That order is
  `plan_rows::rows` and not this file's: the report's Planning tab draws the same list, and
  `build` here only spends it in a terminal's units — the indent from `Row::depth`, the tint, the
  bold, and the `Editable` the cursor stops on. The Destinations block is appended after it, and is
  the one block the page has no counterpart for. The transfers are
  what the owner acts on, and everything below them is the working that produced them — so a
  trusted plan is read without scrolling, and a doubted figure is chased downwards from the total
  that looked wrong. When the plan does not resolve, `unresolved` and its message take the block's
  place at the top rather than sitting where nothing but a scroll would reach them.
  - **The Split block answers `←`/`→`, `a` and `d` for the split profile**, and nowhere else on
    the screen does: with the cursor on the Split heading or one of the three percentages,
    `←`/`→` switches the active profile, `a` adds one and `d` deletes the one showing, where on
    any other row `a` and `d` add and delete bills. `Target::in_split_block` is the one statement
    of which rows those are. The heading is a cursor stop for `e` to rename the profile, and the
    `◀ ▶` either side of the name is this medium's alone — the page has no key to switch with. A switch is
    live, not a preview: the waterfall, `t` and the report all read the active profile.
  - **`e` is the one edit key on Planning.** On a bill it opens the full `BillForm` — label,
    amount and category — because a bill's label and category live nowhere else on the screen;
    there is no `E`.
  - **A plan with nothing to transfer is not an unresolved one**, and does not take that label.
    Every line zero is what a payday whose excess is nothing produces, now that the fixed bills are
    capped by it — there is no goal in the wrong container, nothing for `Enter` to explain, and
    `transfer::plan` refuses for a reason that is not a failure. `transfer::NOTHING_TO_TRANSFER` is
    the named sentence the screen tells the two apart by, the same construction `goal::NO_TAX_RATE`
    uses and for the same reason: two modules have to agree on one string.
  - **One thing reaches a transfer line's own cell, and two more foot the block.** The heading is
    a heading and nothing else: the transfers never total more than the excess, so there is no
    longer anything for it to say. Every cell is silent unless something is wrong, and all three
    figures are a `Δ` in the same column and the same red.
    - **On the line: what the excess cut short of it**, from `Plan::shortfall` — in practice one
      of the two fixed bills on a payday too small to cover both. The figure the line *moves*
      stays plain: it is right, and the gap beside it is what is not. A cut line that leaves as a
      **withdrawal** carries no `Δ` at all — it is one line under a head that repeats its own
      figure — and `report::html::planning` draws it the same way, for the reason
      `transfer::unmet_asks` is one statement rather than two: two sinks disagreeing about the one
      condition the owner reads either of them for is worse than whichever answer they settle on.
      What that line lost is in `Shortfall` below.
    - **`Unmet Asks`**, when `transfer::spread_asks` comes to more than the plug: `calc::fit` is
      about to scale every goal to the same fraction of what it asked, and nothing else on the
      screen says so — the Goals line's own figure is right either way, and each goal's `$/Pay` is
      a column on Savings. `transfer::unmet_asks` is the one statement of when that gap exists,
      because the report draws it too, and it takes **`lines.goals` rather than the transfer row**:
      `transfer::plan` skips a line at zero, so a plug of nothing has no Goals row for a cell to
      hang off, and that is the payday whose goals are worst served.
    - **`Shortfall`**, whenever the excess cut anything at all: `Plan::shortfall`'s whole total,
      and the sum of every per-line cell above it.
    - **Both footers are pushed outside the block's own `match`, and that is the point of them** —
      `plan_rows::rows` is where that happens and says which payday each exists for. Each is
      absent rather than zero on an ordinary payday, for the reason a silent cell is silent. And
      it is why `App::planning_view` reads `View::spread_ask_total` on its own rather than through
      `transfer::plan`: asks chained to that call are zero on exactly the payday `Unmet Asks` was
      put outside the `match` to reach, and the row would be silent there whatever the block did.
- **Red on the Destinations block means this plan will not run.** `style::Tone::Negative`, through
  `Landing::breaks_the_plan`: an ambiguous plug, a plug with nowhere to spread, a key naming a row
  that is gone. An unset line is drawn plain — the money leaves the tracked system, which is how
  Retirement and Investment are meant to stand and how Future Housing stands when principal is paid
  outside it.
- **Which side of zero wears a color is the column's, not the app's.** `palette::Sense` is the two
  answers — `Natural`, where positive is money held, and `Debt`, where positive is money owed —
  re-exported as `style::Sense`, and `palette::amount` and `style::delta_color_of` are the one
  place each is spent. Why the Credit ledger's Amount column is the one `Debt` column is on
  `palette::Sense`, and why `amount_color` keeps a bare spelling where a delta does not is on
  `style::amount_color`; `Sense::of_ledger` is the one function that answers which ledger runs
  which way, and spells its `Kind` arms out rather than leaning on a `_`.
  - **`Debt` reaches the rows and nothing else on the screen.** `Today` and `Target` stay
    `Natural`, through `tui::money_span`, and `ledger::title_line` says what that costs — an
    overpaid card draws a red `Today` over a green payment row, and the Overview draws the same
    card a third way again, `overview::load` being the one reader that negates credit. Three
    readings of one account is the price of coloring only what moves, and it is a price rather
    than an oversight.
  - **The Recurring Transactions screen takes its sense per row**, because it is the one table
    that mixes both kinds in a single Amount column and no screen-wide sense can serve it.
    `recurring_txn::Row::sense` comes off the row's own account through `Sense::of_ledger`, so a
    credit rule's `-200.00` draws green there exactly as it does on the Credit ledger. A rule on
    an account that is gone has no kind to ask and draws `Natural`.
  - **The report's Credit tab follows the rows.** `report::html::ledger` reads the same
    `Sense::of_ledger` and `palette::amount`, so a card paid down is green on the page as on the
    screen. The page has no `Today`, `Target` or `Δ`, so the rows are all of the rule it has to
    carry.
- **A tinted cell colors its characters, never its padding and never its indent.** `tui::tinted`
  is the one place that happens, and says at its own definition what a `Cell::style` does instead;
  `account_cell`, `money_cell`, `savings::percent`, Planning's three
  columns and `widget::field_line_tinted` all go through it or its rule. **A `Cell::style` carrying
  an `fg` anywhere under `src/tui/` is this bug**, and the sweep is one line:
  `grep -rn '.style(Style::default().fg(' src/tui/` should match nothing outside `mod.rs` and
  `style.rs`.
  - **A `Row::style` is the exception, and it is a different thing rather than the same bug
    tolerated.** The rule above is about a *cell* coloring the column it sits in; a row style is
    the row's base, which every cell then patches over, so it is the one place a color may cover
    padding — and covering the padding is the whole point where what is marked is the row.
    `ledger`'s `future` dim and `savings`'s favorite band are the two, and both reach their style
    through `style` rather than naming a `Color`, so the sweep above still finds nothing.
  - **The colors these tests read back are at a *column*, not a byte offset**, which is what
    `tui::column_of` is for. Its definition says what `str::find` gets wrong here and why the
    mistake passes rather than fails.
- **An account is one color everywhere, and the owner picks it.** `account.color` is an
  `AccountColor` — a name in a `TEXT` column with the schema's `CHECK` behind it, the same
  construction as `kind`, `grp` and `interest_policy`, so that reordering a palette array cannot
  repaint a database. `style::palette` is what a name looks like, and `ratatui::style::Color` stays
  named in `style` alone. **Unset is a real state and the common one**: `style::account_color`
  falls back to the shade the id derives, so a freshly imported database is already
  distinguishable and the field is an override rather than a step the owner has to complete. That
  is also what `—` on the selector writes back.
- **An account cannot reach a screen without its color, and that is a property of the types
  rather than a rule to remember.** An account's text is reachable only through
  `account_label::Account::render_with`, which hands the resolved color with it;
  `tui::account_label::account_cell` and `label_line` are this directory's only sinks, and
  `report::html` is the other one in the crate. One layer down, `db::account::AccountName` and
  `AccountCode` have no `Display`, so an account cannot become a `String` on the way to a
  `format!` either.
  - **Which of the three an account reaches a screen through is a property of the *cell*, not of
    the screen.** `Account::named` for a column with room, `Account::coded` where the other
    columns pin the row down already, `Account::labelled` for the three form selectors, which
    have a whole field's width. Each says at its own definition which callers it is for and what
    it does about an account still named after its own code; `Account::distinctly` is the one rule
    the last two widen by when their own spelling names more than one account in the list they
    were handed, and `UNIQUE (code, kind)` is why that fallback can always separate them.
  - **The transfer form spells both selectors against the union of their two lists, never against
    the list each selects from.** `TransferForm::spelling` is that union and the only list
    `display` hands `Account::labelled`; what goes wrong without it is stated on the field. This
    is the one gap `Account::distinctly` cannot see from where it stands — the collision set is
    whatever list it is given, and here neither list is the set the owner is reading.
  - **A widened label's kind never reaches the mask.** `Cash` and `Credit` are the app's own
    vocabulary, and `demo::mask::text` scrambles every alphanumeric run it is handed — so a kind
    concatenated into `Account`'s `text` would draw as a pseudoword beside the name, leaving the
    widened label saying no more than the code it replaced. `Account` holds the kind in its own
    field instead and `render_with` masks the text and appends the kind after, which is the same
    split `planning/confirm.rs` makes when it draws a `Withdrawal` row's label around `demo::text`.
  - **`Label` is what lets a title carry a tint.** A title cannot be a `String` and be colored,
    and it cannot be a ratatui `Line` because view-state types hold no ratatui. So it is a
    sequence of plain runs and `Account`s: `Savings::title`, `Ledger::title`, `Picker::title`,
    `Worksheet::title`, the new-goal title and `ValueForm::title` (the one `Modal::Value`,
    whichever `ValueTarget` opened it) all return one, and `label_line` turns one into spans. `text`
    and `account` only ever append; `prepend` is the one way to put plain text ahead of a label
    built elsewhere, which is what lets `ValueForm::title` keep its "Edit " prefix in front of a
    label that may already carry a colored account segment.
  - **Every `display(field)` returns a `Label`**, including the fields that name no account. One
    shape per form rather than one for the account fields and one for the rest. The Accounts
    screen's `Color` field is the exception and still goes through `field_line_tinted`: its tint
    says what `Teal` looks like, not which account this is.
  - **The status line is deliberately uncolored.** It is transient prose rather than a place a
    reader looks to identify an account.
  - **Eighteen account displays are outside this guarantee, and this is the entire list**, checked
    by grepping every `crate::demo::text` call site in the crate and reading each one for what it
    draws. None of them goes through `Account`, so none carries its color — a picker column with
    nowhere to put a tint, a form field that is a `Field`'s buffer like any other, a row tinted by
    another mechanism, or a string built for prose rather than a cell — but each reaches the mask
    on its own, through a direct call to `demo::text`. The Savings `Unallocated` footer is not
    among them: it names a container, which is the one thing a reader reads that line to find, so
    it draws each one through `Savings::container_account` and `label_line` like every other
    account on the screen:
    - **The destination picker's `Offered.container`**, built in `app/planning.rs`'s
      `open_destination` and drawn by `destination.rs`'s `render`: an uncolored account display in
      a picker column, masked through `demo::text` where the `Choice` beside it becomes a `Cell`,
      not where `Offered` is built. That is the view-state rule above rather than an exception to
      it: `Offered` becomes a `Choice`, whose `name` is what the `/` filter matches against, so a
      pseudonym written in at either step would leave the owner unable to find a row
      mid-demonstration. The goal name in the same row masks at the same call for the same reason.
    - **`AllocationForm`'s `container_name: String`**, in `goal_form.rs`, drawn into the Allocation
      modal's body by `unallocated_line` through `demo::text`. It reads through
      `Savings::account_name`, whose two callers both fill this one field: `open_allocate`'s
      prefill, and `open_history`, which carries the name into `History` so that modal's `e`
      builds the same form without going back to the Savings rows.
    - **The payday confirmation's destination column**, in `planning/confirm.rs`'s `render_transfers`:
      `transfer::Row::Transfer`'s own `name`, drawn as the left half of a plain `TextLine` because
      the modal is a preview of the ledger rows rather than a table. `transfer::plan` carries that
      name unmasked, so it reaches `demo::text` here, at the one draw. It names the destination
      only: the rows themselves are written under `transfer::TRANSFER_DESCRIPTION`. The transfers
      block on the screen behind the modal is the other consumer and is not among these: it
      reaches the same name through `plan_rows::RowLabel::Account`, so its colour and its mask
      both come from `Account`.
    - **`transfer::Container`'s `String` name, in the Planning screen's Destinations block.** Those
      rows tint an account through `planning::Tint` (below) rather than through
      `account_label::Account`: `wiring` already has the account row in hand, and `Account` would
      only look it up again for the same color. Every `Landing` arm masks its own name through
      `demo::text` before `Tint` ever sees it — `Goal`, `Account` and `Spread` each mask the
      account or container they name, and `Ambiguous` masks the whole list of containers the same
      way, since a list overflowing past two names is counted rather than named and has nothing
      left to color. The block *above* them is not among these — a transfer's head reaches its
      label through `plan_rows::RowLabel::Account`, so its name comes with its color like every
      other account display.
    - **The Accounts screen's `Code` column**, built in `app/accounts.rs` and drawn by `accounts.rs`
      as a bare `Cell` through `demo::text`. Deliberately plain rather than missed: the next cell
      along that row is `account_cell`, which names the same account in color, so the row already
      says which account it is and tinting the code as well would say it twice.
    - **`AccountField::Name` and `AccountField::Code`**, the Accounts screen's own add/edit form,
      masked through `demo::text` the way any other field's `display` masks its buffer — a form
      field has no account row beside it to tint against, only the text it is holding.
    - **The reconcile confirmation's status line**, in `app/ledger.rs`'s `commit_reconcile`: the
      account's name is masked through `demo::text` into the status prose, the same reasoning that
      leaves the status line uncolored everywhere else.
    - **The Accounts screen's own add and save confirmations**, in `app/accounts.rs`'s
      `commit_new_account` and `commit_account`: each writes `"{name} added"` or `"{name} saved"`
      to the status line with the name masked through `demo::text`, the same reasoning as the
      reconcile line above — it is prose, not a place a reader looks to identify an account by
      color.
    - **`TransferField::Description`'s payment prefill.** `refresh_payment_description` fills the
      buffer with the card's own code (`"CC1 Payment"`); `display` masks the whole string through
      `demo::text` rather than picking the code back out to tint on its own.
    - **The same-account transfer refusal**, in `TransferForm::commit`: the source account's code
      is named in the error text through `demo::text`, because the message is prose rather than a
      cell.
    - **`spread_container`'s ambiguous-plug refusal**, in `src/transfer.rs`: `container_names`
      masks each container's name through `demo::text` before `ambiguous_plug` joins them into the
      `bail!`'s prose. This is the refusal raised where the plug is priced for an actual transfer.
    - **`transfer::diagnose`'s own ambiguous-plug prose**, drawn into the Planning screen whether or
      not a transfer is being attempted: the containers named in `"...has nowhere single to go"`
      are masked through `demo::text` at the point `diagnose` builds that line, and
      `unclaimed_by_container`, which lists what sits in each one, masks every container's name
      through `demo::text` the same way. A second, independent call from `spread_container`'s own
      refusal above — the two read the same containers but are two draws in two functions, not one.
    - **`account::checking`'s ambiguous-band refusal**, in `src/db/account.rs`: the Planning screen
      draws it in place of the plan, so the accounts sitting in the Checking band are named to a
      viewer as prose. Masked where the sentence is built, because two callers would otherwise
      rewrite one message.
    - **`account::insert`'s duplicate-code refusal**, in the same file: `App::on_key` puts it on
      the status line verbatim, and typing a code that already exists is an ordinary thing to do
      on the Accounts screen. The code is quoted as the database holds it, masked on the way.
    - **`account::set_tax_treatment`'s wrong-kind refusal**, in the same file again: only an
      investment account carries a treatment, and the account that is not one is named on the
      status line as prose, masked on the line that reads it.
    - **The Funds delete confirmation's label**, in `app/funds.rs`'s `open_delete_holding`: the
      holding's account is named beside its ticker and balance, masked through `demo::text` into
      the confirmation's prose, the same reasoning as the reconcile line above.
    - **`holding::insert`'s two refusals**, in `src/db/holding.rs`: an account that is not an
      investment one cannot hold a fund, and a ticker the account already holds is a typo. Both
      name the account on the Funds screen's status line verbatim, masked on the line that reads
      it.
    - **`holding::update`'s two refusals**, in the same file: the same pair reached from a move,
      where the destination is the account named.
  - **`as_str` is the escape for text, and it is pinned.** `AccountName::as_str` serves the uses
    that are not displays — a description prefill, a search filter folding case, a form seeding
    its editable field — and `nothing_that_draws_an_account_reads_its_name_as_bare_text` lists
    them with a reason each. It also carries the two displays from the list above that reach
    their text the same way — the destination picker's `Offered.container` and the Accounts
    screen's `Code` column — so the sanctioned list is wider than "not a display" and says so
    entry by entry. A source scan rather than a type, because the property is "nobody reached for
    the escape hatch", which no signature can state — and it is purely textual, so a reflow that
    hid an escape behind a local variable would pass it just the same. **It reads five roots, not
    just this directory**: `src/account_label.rs`, which owns `Account` and whose constructors are
    the one sanctioned place the text is read; `src/tui/`; `src/report/`, the second sink, which
    would otherwise be free to flatten an account into a `format!`; `src/transfer.rs`, which
    names accounts in `diagnose`'s prose and carries the name and the color apart on
    `Wiring`'s `Container` and the `Row::Transfer` beside it; and `src/db/`, whose own refusals —
    `account::checking`'s ambiguous Checking band, `account::insert`'s duplicate code,
    `account::set_tax_treatment`'s wrong kind, and `holding`'s wrong-kind and duplicate-ticker
    pair on both of its writers — are drawn
    verbatim by the Planning screen or the status line, so a name read there reaches a viewer with
    no color and, unless it is masked on the line that reads it, no pseudonym either. Entries are
    keyed by the path below `src/`, since `tui/ledger.rs` and `report/html/ledger.rs` are two
    different files and a sanctioned line in one must not excuse the same text in the other. The same test's second
    clause pins `Label::plain_text`, the escape for a `Label` rather than an `AccountName`: it
    flattens whatever accounts a label carries and is meant for wording assertions, never a draw.
- **Every Planning row that names an account is tinted by it, and the tone outranks the tint.** A
  `Row` carries **one** `Tint`, which says which of its three cells holds the name — the label for
  a transfer, which heads its own account; the value for the two account-backed destination lines;
  the extra for a goal's container or the plug's. One field rather than one per column because a
  row naming *two* accounts is not a state this screen has, and making that unrepresentable is
  cheaper than checking it. Red carries an *instruction* where a tint only says which account, so
  `render` reads the tone first; `Row::extra_tone` is a second field for the same reason and says
  so at its declaration. Two states carry no tint at all, each because nothing single is named: an
  ambiguous plug and a withdrawal. The lines *under* a transfer are plain too — the account is said
  once, at the head of the group it heads.
- **A section of one band draws no band subtotals.** The Overview stacks accounts in bands
  (`account::Group`) inside sections (`account::Kind`): cash breaks into Checking and Savings,
  credit does not break at all. A single band's subtotal and its section's total are the same
  number under two names, so `Section::breaks_down` suppresses the band row — which is why credit
  shows one `Credit` line and not two. Band order is `account::Group::ALL`, fixed, not the order
  accounts come back in: an unplaced account sorts last and taking the scan order would let it
  split its own band in two. A subtotal is set apart by weight alone — every label starts in the
  same column, and the subtotals are the only bold rows. Blank rows separate sections, not bands.
- **The Accounts screen has `a` and `e` and no `d`, and the two ask disjoint questions.** An
  account's place among its kind is neither's: `Shift`+`↑`/`↓` moves it on the list, through the
  same `Move` Savings moves a goal with and `account::reorder`, and the cursor follows it by id. Deleting
  an account would orphan every transaction, goal and recurring rule pointing at it, and the next
  import would put a sheet's account straight back — so there is no `d`, and a code typed wrongly is
  corrected by renaming around it rather than by starting over. `a` asks the code, the kind and the
  name — the two an account cannot be given afterwards, plus the one it needs to draw as a row —
  and `e` asks what the sheet does not say. Both forms also ask the tax treatment, for an investment
  account only: `a`'s reason is that the schema's paired `CHECK` refuses that kind's row without one,
  and there is no moment between insert and a second write at which the row could exist half
  finished, so the field is conditional on the kind selector rather than always asked and sometimes
  ignored. `e`'s is that a mis-pick at creation would otherwise be uncorrectable short of
  hand-editing the database — the same reason `Interest` and `Savings` are conditional on
  `Kind::Cash` below: the column means something for exactly one kind, and only that kind is asked
  about it. **`Default` is the one column two kinds answer**, each in its own terms: on a cash
  account it is which money forms open their `From` there, and on an investment account it is
  whether the Planning `Investment` line buys into it — `key::INVESTMENT_ACCOUNT`, drawn as
  `investment`. One column rather than two because it is one question, what this account is the
  default answer for, and no row has both halves to say; `Default`'s width is measured over both
  sets of labels, so the longer one still decides it. Which fields each shows, and why the split falls there, are `AccountForm::fields`' to
  state, including why an edit form's length depends on the kind: no count is written down here,
  because there is no one number to write.
  - **The `Tax` column draws what those two fields write, and `—` where the kind can hold
    nothing.** Headed the word the Funds screen heads its own with, and spelled out of
    `TaxTreatment::label` there too, so one account's treatment reads the same on the screen that
    sets it and the screen that groups holdings by it. The dash is the idiom `Interest` already
    gives a card and `Savings` an account that is no container: the field is unrepresentable on
    that row rather than unanswered, which is the `Option` on `accounts::Row::tax` reading the
    schema's paired `CHECK` back. It sits after `Savings`, at the end of the run of columns that
    mean something for one kind and draw a dash for the rest, rather than beside the `Band` that
    decides which kind it is — the three read down as a group that way, and `Default` stays last
    where its own long cell has always been. The cell itself is `tui::tax_treatment_cell`, shared
    with the Funds screen's column of the same name, so the screen that *sets* a treatment and the
    screen that groups holdings by one cannot come to spell it two ways.
    **What the column order is, is `the_columns_are_drawn_in_one_order`'s to hold**, over
    `ends_in_order` rather than a `contains` per header: the order is stated in three places that
    have to agree — `widths`, the header row and the cells — and a reordering that moves two of
    the three draws every cell of one column under another column's heading, which is a wrong
    answer rather than a missing one.
  - **The `Savings` field is the one thing on this screen an import *reads*.** Every other field is
    a placement the import leaves alone; this one gates it, because the sheet names its two blocks
    by position and carries no account code, so until both are pointed at a container `mm import`
    writes the accounts and stops. What that means for the import is the root `AGENTS.md`'s to say
    and what a block *is* is `savings_block::Block`'s.
  - **A rename has to reach the screens holding their own account list.** `Ledger` and `Savings`
    each cache a `Vec<Account>`, so a name changed here would not appear on either until a restart
    without `App::reload_accounts`, and `Ledger::set_accounts` carries the `Tab` filter across by
    **id** rather than by index, since this screen can reorder. `App::reload` runs it ahead of every
    screen that copies out of that list, and says at the call why the order is load-bearing.

- **Only Recurring Transactions' row and a filtered ledger's title show an account code.** Every
  other account display — Overview, both ledgers' rows, Savings, and the worksheet and picker
  titles — shows `account.name`, through `Account::named`. Screen 9's `Acct` column goes through
  `Account::coded` because its other columns already pin a row down exactly, so the code alone is
  enough to say which account it belongs to, and that much detail reads better tight than padded;
  the ledger title goes through `Account::coded` too, for the other reason a code beats a name — a
  title is a chain of filter terms, and the code is the tighter one. Widening a name column is
  still paid for out of another column on the same screen, so the width tests are the guard — see
  *How wide a screen is* above.
  - **Which is why screen 9's `Acct` column is the one column in the app whose width is derived
    from its own content.** A code is not the only thing it holds: this is the one list that mixes
    both kinds, so a code both kinds hold falls back to `Everyday — Cash`, and a width chosen for
    a code would truncate exactly the label that exists to say more than one. `RecurringTxns::acct_width`
    is that derivation — the widest label drawn, or `ACCT_HEADER`, whichever is longer. A
    recurring transfer draws both of its accounts there as `CHK → SAV`, which is the other label
    a fixed width would cut. `Description`
    is still the screen's one `Constraint::Min`, so the widening is paid for there and out of
    nothing else, and `a_widened_account_column_is_drawn_whole_at_the_minimum_width` is what holds
    that up at `MIN_WIDTH`.
    - **What bounds it is `account_label::NAME_CAP`, and the name is what gives way rather than the
      kind.** A name is owner-entered and bounded by nothing, so a long enough one would outgrow
      the slack `Description` has to give and be truncated — from the right, taking the kind, which
      is the whole of what the widening adds and would leave the two rows sharing a prefix again.
      So the name half elides with a `…` instead and the suffix is whole however long the name is.
      That is the one place in the app where a cell shortens its own text rather than letting the
      column do it, and it is because this cell is the only one whose *last* characters are what it
      is drawn for.
- **A ledger row may have no description, and `description::render` is what draws one that does
  not.** A cash withdrawal, or a card charge whose merchant is on the receipt and nowhere worth
  retyping, is worth having for its amount alone — so `TxnForm::commit` accepts a blank, and a form
  that refused one would only be worked around by typing a placeholder worse than the blank. It
  draws as `—`, the same mark every other absence in the app draws: an account with no color, a
  fund with no percentage, a recurring transaction with no horizon. Three callers here, and they
  are the three places a description is put in front of a human on a screen — the ledger's
  `Description` column, the status line a write reports on, and the label on the delete
  confirmation. The last two are not cosmetic: a status line reading `added  42.50 on …` has a gap
  between two spaces where a figure looks to have failed to render, and a delete confirmation is
  the one irreversible question on the screen, whose label is the whole of what identifies the row
  being taken away.
  - **It is `crate::description`, not a helper in `tui`, because the report draws the same rows.**
    A screen and a page disagreeing about what a description-less row looks like is what one shared
    rule prevents — the same split `crate::palette` makes for color.
  - **The `/` filter is deliberately not a caller.** `Matcher` matches the stored text, so typing an
    em dash finds nothing rather than sweeping up every unnamed row — the same split as
    `search::searchable_amount`, which matches the figure rather than what the screen drew.
  - **A blank is stored as `""`, never as whitespace.** `commit` trims before it stores, so nothing
    downstream has to ask whether a description is empty or merely looks it. `txn::autocomplete`
    needs no guard of its own for the same reason a suggestion never appears over an empty field:
    `refresh_suggestions` clears the popup when the field is blank, and a `LIKE 'prefix%'` over a
    non-empty prefix cannot match `""`. An unnamed row is therefore never suggested onto a later one.
  - **The transfer and recurring-transaction forms still refuse a blank, and that asymmetry is the
    point.** A transfer writes both its legs from one description, and a pair of unnamed rows in two
    different accounts is the one shape that cannot be read back out of the ledger later; a
    recurring rule's description is copied onto every row it generates and is that rule's only
    identity on screen 9. Both arrive prefilled, so refusing costs nothing that was typed.
- **A right-aligned column takes a right-aligned header**, through `tui::right_header` — one
  decision in `mod.rs` rather than each screen deciding for itself. Left over right, a
  header sits at the far side of its column from every figure in it and reads as a label for the
  column beside it. Which columns are right-aligned is not guessable from the header list, so each
  screen's `the_right_aligned_headers_end_where_their_own_columns_do` measures the drawn header
  against a drawn data row. `Last` on screen 9 is the standing exception: its cells go through that
  screen's own `optional`, which does not right-align, so its header does not either.
- **Some screens drop the cents, all through `Cents::to_whole_dollars`.** Savings, Planning, and
  Funds render whole dollars; the digits are dropped rather than rounded, truncating toward zero, so
  `200.99` and `-200.99` read as the same figure under opposite signs. (`to_whole_dollars` alone
  would leave a sub-dollar negative reading `-0`, which Planning draws and Savings does not: a
  figure whose color is chosen from its own truncation goes through `demo::truncated_figure`, which
  takes the cents off the `Cents` rather than off the string, so the figure and the color agree and
  the cell draws a plain `0`.) **The cents come off past the demo's key, never before it** — which
  is why that truncation lives in `demo` and not at the call site. A figure's scrambled digits are
  keyed on the amount handed to the mask, so a caller truncating on its own way in would draw whole
  dollars unrelated to the ones the same amount draws where it is quoted in full: a container
  $2,500.17 unallocated would foot the Savings screen with one figure and open its allocation form
  on another. `whole_amount` and the `Unallocated` footer therefore hand `truncated_figure` the
  amount with its cents on and spend `trunc_to_dollar` only on the color. Not
  `floor_to_dollar`'s direction, which is for *computing* a transfer —
  these screens only render what is already there. All are display only, but they part ways past
  that: on Savings and Planning the `edit` prefill keeps the stored cents *and* the commit path
  accepts it back, so opening a constant and pressing Enter cannot quietly round it. Funds' `e`
  prefill keeps the stored cents too, but its commit path truncates them to a whole dollar —
  `HoldingForm::commit` says why a balance is the one typed figure rounded rather than refused —
  so opening such a holding and pressing Enter drops the cents the screen was already not drawing. Planning keeps one footer at
  full precision — its pin drift, because sub-dollar drift is the only thing that line exists to
  show. Savings' `Unallocated` footer drops the cents like every column above it, for a reason of
  its own: sub-dollar drift there is what a container sits at for months, so the line reads `0` and
  says there is nothing to place. It goes through `savings::unallocated` rather than
  `to_whole_dollars` directly because the report's `Unallocated` row has to show the same
  remainder — one function so the two sinks cannot drift. Funds has no such footer at all: nothing
  on the screen reconciles at full precision, so there is nothing for one to show.
- **Every figure a goal carries is typed in whole dollars.** A goal's target, a recurring goal's
  base, and the allocations booked against them all parse through `form::parse_whole_amount`, which
  *refuses* cents rather than flooring them — `1800.5` typed for `1800.50` is a typo, and booking
  $1,800 for it hides the slip in a figure that looks deliberate. An edit prefills the stored
  figure with its cents, for the reason `GoalForm::new` gives. The cents a goal
  drifts by therefore come only from interest and rounding, and they collect in the container's
  unallocated remainder — which is the figure the Savings footer reports, through
  `savings::unallocated`. The worksheet is not part of this: its lines are prefilled by `per_paycheck` and
  `pro_rata`, not typed.
  - **A correction on the history screen reads its amount at `form::Precision::Cents` where `a`
    reads at `WholeDollars`.** The rows most worth correcting are the ones the import and the
    interest postings wrote, and those carry the cents `parse_whole_amount` refuses — a modal that
    would not save the figure it had just prefilled would refuse exactly the rows it exists for.
    `a` keeps the stricter reading, because cents typed into a whole-dollar field are a typo while
    cents already on a row are arithmetic. One parameter rather than two functions, the shape
    `reading::Reading` already makes for the goal readers.
- **The history modal edits every row it lists, including the ones no person typed.** A row written
  by a payday batch, by an interest posting or by the `Import` batch is as editable as one `a`
  wrote: an allocation is a figure the owner entered whatever wrote it down, and a history that
  refused the rows most likely to be wrong would not do its job. Two consequences neither screen
  shows:
  - Allocations carry no `edited` flag, so `U` still deletes a whole batch including a row corrected
    inside it. The window is narrow — `U` reaches only the most recent non-`Import` batch — but a
    correction made and then undone goes with the batch it was in.
  - The `manual` interest prefill rescales the container's last `Interest` batch, so correcting a
    row in one moves the weights the next posting opens with. That is the wanted behaviour, simply
    not obvious from the row being edited.
- **The history form edits the date, the amount and the note, and offers no way to re-point a row.**
  Moving one within a container would be defensible and across containers would not — no cash moved
  between the accounts, the boundary `goal::move_value` already refuses to cross — and a fourth
  field that can only ever move a row halfway is worth less than the rule. A misdirected allocation
  is deleted here and re-entered with `a` on the right goal.
- **The worksheet has no Note field, and that is the difference between it and `AllocationForm`.**
  `a` books one row a person is thinking about, so it asks what to say about it; `A` and `i` book a
  dozen at once, and a note typed once over all of them can only say what the sheet already knows.
  So the description is `BatchKind::note`, passed by `commit_worksheet` — one write path for both
  keys, which is what stops the two from coming to describe themselves differently.
- **The worksheet's cursor and its focus are two marks, not one.** `> ` is where the line cursor
  sits and is drawn whatever has focus, since the scroll keys move it from the amount and date
  fields too. The reversed bar is the *focus*, and it belongs to `Focus::Lines` alone: every
  worksheet opens on the amount, and a bar on the first goal there reads as that goal being what
  the next digit edits, which the digits contradict. The marker stays either way — its
  width is reserved on every row, so dropping it would slide all three columns two cells sideways
  as focus moved.
- **The line operators are live from the amount focus, and only the date types them.** The amount
  field takes digits and drops every other character, so gating `Space`, `*`, `-`, `z`, `s`, `w`
  and `/` on `Focus::Lines` made them dead keys on the worksheet as it opens — the footer naming
  them the whole time. The date is a text field where `-` is a character and `s` must not spread
  mid-edit, so it is the one focus that still types them. The bar not being drawn is not a problem
  here: `> ` marks the line an operator lands on under every focus, which is exactly why it
  outlives the bar.
- **A tick means "this posting funds this goal", and it takes three keys to say so.** `z`
  (`zero_untargeted`) clears every *visible* line the selection does not cover, which is what frees
  the pot; `s` then divides the remaining equally over the ticked lines, and `w`
  (`spread_by_weight`) divides it in the proportions they were prefilled with. `z` is the one
  operator that reads as the *complement* of the selection, and deliberately so — the alternative
  is ticking the goals you are not funding, then re-picking the ones you are before you can split.
  All three stop at the filter for the reason `targeted` does: a line off screen is not a line an
  operator may move.
- **`w`'s weights are the amounts the lines *opened* with, not the ones they hold.** `WorksheetLine`
  keeps a `weight` written by `new` and by `set_lines` — the per-paycheck ask on a payday sheet, the
  policy's share on an interest one — so a line `z` has just zeroed still weighs what the prefill
  said it was worth. That is the whole reason `w` earns a key beside `s`: it reproduces the opening
  split over a subset, where `s` divides equally and `/N` divides the pot. `interest_prefill` is
  therefore consulted once, at open, and never re-run from the sheet — the worksheet stays a pure
  function over numbers and never reaches for the policy or the database itself.
- **`/N` is one arithmetic in three places, and `tui::share_of` is that place.** The worksheet
  divides its posted amount across the targeted lines; the allocation form divides the container's
  unallocated remainder; the goal-transfer form `t` opens divides the source goal's balance. Same
  pot and same divisor must give the same figure whichever screen it is typed on, so all three go
  through the one function, which floors to a whole dollar and refuses a
  non-positive divisor, and both readings of the digits go through `form::parse_divisor`. Where
  they differ is how the divisor is *typed*: the two forms' amounts are one type, `form::ShareField`,
  a text field in which `parse_share` tells a fraction from a figure, while the worksheet has no
  field to type into — digits there edit lines — so it collects the digits after `/` itself and
  re-divides on each. That is what lets `/2` divide the instant the `2` lands and `/12` still be
  reachable: `Worksheet::divide` *sets* the targeted lines rather than adding to them, so the last
  digit's answer is the only one left. The divisor ends at the first key that is not a digit, which
  then means what it always does — except `Esc`, which only finishes the divisor, since the
  division is already on the lines and a key pressed to say "that's the number" must not throw the
  sheet away. A `/N`
  amount floors its cents where a *typed* `12.50` is refused, and the two are not in tension: cents
  typed into a whole-dollar field are a typo, cents left over from a division are arithmetic, and
  they stay in the remainder where the footer reports them.
- **The allocation form carries the pot and the key that divides it, because nothing else can.**
  The remainder is on the Savings screen *behind* the modal, and `/N` has no room in the help table
  `Topic::Form` shares with the forms that do not offer it — a `/N` entry there would advertise it
  on the bill, value, goal, close-out and recurring-goal-entry forms. So the form draws its own
  line naming the container and its remainder, at full precision as the Savings footer does, and
  annotates the amount with what a `/N` resolves to. The remainder is snapshotted at open: the
  form writes once and closes, and nothing can move the figure while it is up. The goal-transfer
  form draws the same line — the key and its pot, the source goal's balance — rather than naming
  the key in a title already wider than the form, and the amount carries the same `= …`
  annotation.
- **The Savings list is two blocks, and only the first one is the owner's to arrange.** Undated
  goals lead, in `goal.sort` order; dated goals follow, soonest first. The two halves are arranged by
  different things — a deadline decides a goal's place for it, and a goal with none is placed by
  hand — so `goal::list` and `all_with_balances` state it as one `ORDER BY` and every screen reading
  them gets the same list. Among the dated goals `sort` survives only as a tiebreak between two
  falling on the same day, which is what keeps an arrangement made in the undated block from
  reaching in and reordering a deadline.
  - **`Shift`+`↑`/`↓` move a goal one place, through `goal::reorder`, which takes a position.**
    The same bargain `account::reorder` makes with a kind, and the same key the Accounts screen
    moves one with: `Move::within` is the arithmetic both share, over the block each `reorder`
    renumbers — the container's undated goals here, not the rows on screen, since the two have to
    be counting the same list.
  - **The cursor is put back by id, not by index.** The rows moved under it, so an index would
    leave the selection on whichever goal took the vacated place and the next press would move
    that one instead. `Savings::select_goal` and `Accounts::select_account` are each that.
  - **Two refusals, each with a message.** A dated goal has no manual order to move in, and a kept
    search hides part of the block being reordered — a move would then be one place in a list the
    owner cannot see. Both say so rather than doing nothing quietly, because a key that sometimes
    silently declines is a key nobody trusts. Reaching either end of the block is the third case
    and is a genuine no-op: `Move::within` returns `None` there, and the block simply has no
    further place.
- **A favorited goal is drawn as a band and moved nowhere.** `f` on Savings toggles
  `goal.favorite`, and `render` gives that row `style::favorite()` plus a bold. Standing out and
  coming first are different requests, so `refilter` and the `all_with_balances` order never read
  the flag: a marked goal in another container is still filtered out by `Tab`, and a marked goal
  outside the month is still dropped by `[`/`]`.
  - **The band is a background, so it carries its own foreground.** `FAVORITE_BG` alone would be
    the terminal's default text on a fixed band — readable under one theme and invisible under the
    other — so `style::favorite()` is the pair, and it is a `Style` rather than two constants
    precisely so no screen can take half of it.
  - **The band sits at an end of the range, and the light end is the end with room.** Every color
    that lands *on* it — the account palette, the funding ramp, a negative figure — is a mid-tone
    chosen to read against a *terminal's* background rather than against this one, so a band among
    them is a band that hides one. That leaves two places to put it, and they are not equally
    good. Below everything, the tightest neighbour is `NEGATIVE` at luma 77 and the band clears it
    by eight; above everything, the tightest is the ramp's halfway yellow at 172 and the band at
    218 clears it by forty-five. So the band is pale and its foreground near-black, and what a
    future softening has to argue with is that yellow rather than the red. The temptation both
    ends resist is the same: a genuinely mid-tone band, around luma 95 or 140, is what the eye
    asks for and what the `%` column cannot survive — it would erase the ramp on exactly the goals
    that column exists for.
  - **A cast, not a hue.** A flat grey reads as dirt beside the saturated colors around it, so the
    band is cool — but its channels spread 12 where the flattest entry in `palette` spreads 70, and
    the test measures against the palette rather than a number, so what counts as desaturated is
    said by the colors the band could hide rather than by whoever last edited it. Both this and
    the ceiling above are pinned in `style`'s tests, and both bite: a hued band and a mid-tone one
    each fail one of them.
  - **The bold is not decoration; it is what survives the cursor.** `row_highlight_style`'s
    `REVERSED` is patched over the row after its cells draw, and it swaps the band's two halves —
    so a marked row under the cursor would otherwise be indistinguishable from any other cursor
    row. `REVERSED` leaves an independent modifier alone, which is what keeps the mark readable on
    the one row the owner is always sitting on.
  - **The toggle re-reads rather than writing the row in hand.** `App::toggle_favorite` writes
    through `goal::set_favorite` and then calls `reload_savings`: the row is a copy of what the
    query returned, and updating the copy instead is how a screen starts disagreeing with the
    table under it. It costs nothing here — every goal is already loaded for the reconciliation
    line — and the cursor keeps its index, because nothing reorders.
- **The `Unallocated` footer is a figure and nothing else — no marker, and no cents.** Each
  container's remainder goes through `savings::unallocated`, which drops the cents truncating
  toward zero, and one container has sat a few cents out for months: truncated, that line reads
  `0` and says what the old `✓` said, without a second glyph saying it again. What survives is a
  whole-dollar figure, which is money to place by hand. The container is drawn through
  `Savings::container_account` in its own color, and the figure through `style::amount_color`, so
  a container allocated past what it holds reads red — and because the truncation happens *before*
  the color is chosen, sub-dollar drift below zero draws a plain `0` rather than a red `-0`. The
  report's `Unallocated` row is the same rule through the same function; its container is the
  `<h3>` above the table, colored there.
- **The goal form's three `bool`s are selectors, not typed fields.** `Floating`, `Taxed` and
  `Interest` are flipped with `←`/`→` and ignore keystrokes, because a `bool` the owner is spelling out one
  letter at a time can sit at `n`, `no`, or `nope` and mean nothing in between. `Interest` is on
  the form at all because eligibility is a *policy* rather than a fact about the goal: the importer
  sets the opening value from `Planning!J7`'s forced-zero weight, and whether a bucket keeps
  sitting out every interest posting after that is the owner's call — under either policy, since
  `interest_prefill` filters a `manual` container's copied posting to the eligible set before
  rescaling it. `n` opens it eligible, which is what every goal the sheet ever had is. Nothing else
  about a posting is editable here: the split itself is the worksheet's, and this only decides who
  gets weighed in it.
- **`Taxed` is a field of the goal, and the Target field holds the base.** The flag is stored in
  `goal.taxed` and `crate::goal::target` derives the figure from it on every read, so a goal saved
  at `1,000` taxed reopens holding `1,000` with the selector still on — flipping it off is how it
  is untaxed, and nothing can tax a taxed figure twice. What makes the derived figure visible
  before Enter is the note beside the field: `form::tax_note` is the one sentence both this form's
  `Target` and the Recurring Goals form's `Base` draw past the caret, and it says at its own
  definition when it is empty.
  - **The Target field's label stays `Target`, not `Base`.** `Base` would match the other form
    exactly, but this field is the goal's target for every goal that is not taxed, which is most of
    them, and the note is what disambiguates the ones that are.
  - **The rate is read when the form opens, not when it commits**, because the note has to be
    drawable on every keystroke. A database with no rate still opens the form, draws no note, and
    still **refuses a taxed goal** on commit with `goal::NO_TAX_RATE` — the form is the one place
    that can ask before there is a goal to be broken by the absence. The Recurring Goals form asks
    nothing about the rate at all: an entry writes no goal, so that refusal falls to
    `App::commit_picker`.
- **`Floating` takes the Target and the Taxed fields off the form rather than blanking them.** A
  floating goal is funded to whatever it holds — `goal.floating`, read first by
  `crate::goal::target` — so a target and a tax on it describe nothing, and `GoalForm::fields` is
  what Tab walks and what `render_goal` draws: `Name`, `Goal Date`, `Floating`, `Interest`, `Note`.
  It sits after the Date and beside `Taxed` because the two say what the Target above them means,
  and because a goal that *has* a target is still typed name, target, date. `Note` survives the flag
  because it describes the goal rather than its target.
  - **What those two fields hold is suspended, not erased.** The commit writes the base the
    unreachable field still carries and the `taxed` flag beside it, so flipping `Floating` back off
    reopens the goal on the figure it was funded towards. The field cannot always be *read* back —
    an imported base carries whatever cents the sheet had, and `parse_whole_amount` refuses those —
    so `GoalForm` keeps the base it opened on and an unparseable field falls back to that rather
    than to zero, which would erase the figure on an edit that never touched it. A goal typed from
    scratch opened on nothing, which is zero.
  - **A floating goal is not refused for want of a tax rate.** `goal::NO_TAX_RATE` guards a stored
    base that something will spend; nothing spends this one while the flag is on, which is the same
    reading `crate::goal::target` makes when a row carries both flags.
  - **The Savings row states the hundred rather than dividing for it.** `current / current` is
    `0 / 0` on an empty floating goal, and `savings::percent_complete` rightly refuses a
    non-positive target — so `savings::rows` sets `Some(Percent(100))` for a floating goal and the
    ramp draws it green whatever it holds. The Goal column is the balance, and the report's Savings
    tab reads the same rows.
- **`$/Pay` divides a runway by the paychecks left, and they arrive per reload.**
  `Savings::set_goals` takes a `calc::Paydays` beside its goals — the paycheck rule's schedule, or
  the cadence count when nothing is flagged — the way
  `RecurringGoals::set_entries` takes the count beside the tax rate and for the same reason: the
  count is `Target::PeriodsPerYear` on the Planning screen, whose commit reloads this one, and a copy held
  on the screen would leave the column quoting the cadence the app opened with; `P`, `e` and `d` on
  the recurring transactions and every payday worksheet commit move the schedule's half, and all of
  them reload. `App` holds no copy either -- `App::paydays` reads it. The days between two paydays are
  `calc::period_days` of that count rather than a setting of their own; see the root `AGENTS.md`.
- **A filter narrows what is *looked at*, never where value may go.** The Savings title above
  counts the visible rows because that is the question it asks; the destination lists `c` and `t`
  offer are the opposite call. Both open through `App::selected_goal_with_siblings`, which reads
  the container's other open goals out of the database rather than off the screen — one read, so
  the two openers cannot come to disagree about which goals those are. On the close-out form a
  narrowed read would quietly hide a destination; on the transfer form it is worse, since a
  container whose siblings are all filtered out looks like a container holding no other open goal,
  and the form refuses to open at all. `a_search_does_not_narrow_where_a_close_out_may_move_value`
  and its transfer twin are what hold it up.
- **The Savings title foots the `$/Pay` column, and the figure follows every filter** — `Savings ·
  Rainy Day · Aug 2026 · /a · $14/paycheck`, so `Tab`, `[`/`]` and `/` all move it. That is the
  opposite call the Recurring Goals title below makes, and `Savings::title` is where the two are
  told apart. It sits last, past the needle, where the ledgers put their `Today`, `Target` and `Δ`.
- **The Recurring Goals title totals the year rather than counting the rows.** Unfiltered it names
  what each cadence comes to and what that costs a payday — `Recurring Goals · All · $1,240
  Annually ($48/paycheck) · $96 Biennially ($2/paycheck)` — over every entry, and a cadence nothing
  is filed under is left out rather than drawn as a zero. The figures are of *derived targets*, so
  a taxed entry counts at what it costs at the register, and the reading is tolerant: a rate the
  import has not written yet leaves that entry at its base rather than taking the title down, the
  same call `App::reload_savings` makes for the same reason. **Either filter drops them, and the
  row count with them** — a total over the visible rows answers a question nobody asked, and one
  over all of them beside a filter hiding most of them is worse. `RecurringGoals::set_entries`
  derives them where the entries arrive rather than in `title`, because the spread through
  `calc::per_paycheck_over_years` can fail on a nonsense `PAY_PERIODS_PER_YEAR` and a border title
  has no way to report it. **The rate and that pay-period count are both arguments to that call,
  not fields on the screen**, for the reason each modal re-reads the rate when it opens: they are
  the owner's settings, and either can move under the screen -- the rate re-imported, the count
  typed into `Target::PeriodsPerYear` on Planning, whose commit reloads this screen along with
  every other. A count held from startup would go on dividing by the figure the app opened with
  while the Planning waterfall and every other per-paycheck figure used the new one.
- **Creating one goal and creating goals from recurring entries are different keys on different
  screens.** `n` on Savings is a goal typed from scratch — `a` there is the allocation the screen is
  mostly used for, so the add takes another letter. `s` on Recurring Goals opens the picker: goals
  created *from* the entries that screen lists. Both land in the container the Savings screen's
  `Tab` names, which is the app's one answer to "which container" — screen 6's entries carry none.
  A goal's container is chosen once and never again, so `n`'s border names the one it is about to
  use, the way `Picker` and `Worksheet` name theirs: under the `Tab` filter's All the screen's own
  title says only `Savings · All`, and `default_container` has quietly picked the first. The form
  carries that account id rather than re-reading it at commit, so the write cannot land somewhere
  the border did not say it would.
  The screen's filters — the month and a kept `/` search alike — **preselect rather than narrow**:
  `s` ticks exactly the rows the screen is showing, read off the screen rather than re-filtered, so
  the picker cannot disagree with what was on screen. The ticked entries are also sorted
  to the top, since a tick alone is easy to miss in a list dozens long, but every entry is still
  listed below them — a filter is a starting point the list can be scrolled out of, not a cage. An
  entry that already has an open goal is left unticked and sinks with the rest, because the annual
  reseed is what the ticks are for. Unticked is not refused — goal names are not unique and a second
  open goal is legitimate, so `Space` still adds it. The ticked group being first is also the order
  the goals are created in, and so the order they land in the container. Inside each group the list
  runs by the date each goal would take, drawn as month and year: the catalog's own order says
  nothing about when anything falls due, and a month already past this year lands two calendars
  out. The date is computed once, when the picker opens, and is the date the commit writes.
- **`l` on Recurring Goals links an entry to a goal that was not created from it** — every goal an
  import writes, and every one `n` types — so it counts in `Open`, sinks out of `s`'s preselection,
  and answers `goal::has_goal_dated_in_year`. `tui::link` is the list, read through
  `goal::linkable`: every container's open goals no entry claims, since a link moves no money and
  so has no container to stay inside, and the entry's own open links beside them. Each row
  carries its goal's month and the title the entry's, because two entries can share a name and
  so can their rounds, and the month is what tells them apart.
  - **The list opens where a reflexive `Enter` is safe, or undoable.** The entry's existing links
    come first, marked, and `Enter` on one does nothing; then the goals whose names contain the
    entry's — those in its month above those that are not. That lift is a hint and nothing more:
    what `Enter` stores is the id under the cursor, so name matching still decides nothing outside
    import.
  - **`u` takes a link back**, and the list stays up for the right goal to be linked next. Without
    it a wrong link would be permanent, and `recurring_goal::delete`, which counts every open goal
    referencing the entry, would refuse the entry until the goal was closed.
  - **Neither write touches another entry's link or a closed goal.** `goal::link_recurring_goal`
    and `goal::unlink_recurring_goal` each say so in their `WHERE`: re-pointing a goal would
    quietly take a round away from the entry it names, and a closed goal is a round already
    through.
- **A created goal is dated for the year ahead, not the next occurrence.** `picker::goal_date`
  starts from `next_occurrence` — the first of the entry's month, this year while that month has
  not ended — and steps a year past it, because creating goals is a reseed rather than a
  catch-up. Counting from the occurrence rather than from the calendar is what puts a month
  already gone this year two calendars out: March, reseeded in August 2026, next occurs in March
  2027 and so lands in 2028.
  `Biennial` steps two years instead when `goal::has_goal_dated_in_year` says the entry already has
  this year's round — every two years means the year between is skipped rather than filled. Closed
  goals count there: a round that has been through and been closed out has still been through.
- **Savings and Recurring Goals share one month filter; the ledgers deliberately do not.**
  `tui::month::MonthCycle<M>` is the All ↔ month state machine both screens want, generic over what
  a month *is* because their domains differ: Recurring Goals filters a bare month of the year,
  Savings a `YearMonth` (a `goal_date` carries a year, so December 2026 and December 2027 are
  different filters). Both screens open on **All**, so `[` and `]` *start* the filter and enter at
  today's month; both wrap at the ends; `Esc` returns to All and the next step re-enters at today's
  month rather than a remembered one — no state crosses the All filter. Neither re-queries: both
  screens already hold every row.
  - **On Savings `Esc` clears the container filter too**, because that screen narrows two ways and
    the key is one way out of either. A screen showing a `Tab` filter and a `[`/`]` filter side by
    side in one title asks the owner to work out *which* of the two is hiding the goal they are
    looking for before they can widen it, and `Esc` clearing only one of them is exactly the
    "one action wearing two letters" the key vocabulary exists to avoid. A **kept** search goes
    first rather than with them: while the box is open `Esc` is the box's, the one
    `search::search_key` answers on every screen that has one, and once `Enter` has left the box
    the needle is still narrowing the list — `search::escape_kept_filter` clears it before these
    two. That is the same order on all seven `/` screens, so Savings is not the odd one out either
    way.
  - **A goal with no date belongs to no month**, so any month filter drops it and All is the only
    place it appears. That is what the filter is *for*, not an edge case.
  - **The cycle is the span, not the set of months that have rows.** Recurring Goals steps all
    twelve months; Savings steps every month from its earliest `goal_date` to its latest, empty ones
    included, so stepping never skips.
  - **`MonthCycle` stores the selected month, not a position in the cycle.** Savings rebuilds its
    cycle on every reload; an index would silently come to mean a different month. A rebuild that
    lost the selected month falls back to All.
  - **The entry month is clamped into the cycle.** Every goal being dated next year is a filter that
    should still open somewhere real, so `Savings::rebuild_months` clamps today to the nearer end of
    the span. `MonthCycle`'s contract is that `entry` is one of `months`.
  - The `[`/`]` on the Recurring Goal *form's* Month selector is a field, not a filter — it has no
    All to fall out of — so it stays `recurring_goal::wrapped_month`.
- **The ledger title's total is a balance at today, and the window does not bound it.** `Tab` is the
  one key that moves it: All is `txn::balance_at_by_kind`, one account is `txn::balance_at`, both
  quoted at today — which is what makes it the same figure as the Overview's To-Date column, and the
  reason it is not a sum over `Ledger::rows`. `[`, `]` and `/` therefore leave it alone, and the
  future-dated rows on screen are outside it. `Today` in the title is not decoration: `Aug 2026` sits
  two terms to its left, and a bare figure there reads as a total of the month on show. It goes last
  in the chain so the filter terms stay contiguous and the figure sits in one place whether or not a
  search is running. Rendered **as stored**, so Credit's is debt-positive like the column above it —
  the Overview is still the one screen that negates. It is also the app's **one figure carrying a
  `$`**, through `tui::money_span`: a column under a right-aligned `Amount` header is already
  unmistakably money and a `$` on every row is noise, but a lone figure in a title sits in prose
  where nothing else says what it is. The sign goes outside it, `-$42.00`. `App` queries it and hands it over through
  `Ledger::set_total`, the same division of labour `set_rows` has, so the screen holds no `Db`; the
  title is composed in `render` as spans rather than in `Ledger::title`, which stays the filter
  chain, because only a span can carry `style::amount_color`.
- **The reconciliation target sits beside that total, and dies with the process.** `r` asks for the
  balance a statement says the filtered account holds; the border then reads
  `Today $1,160.00 · Target $1,200.00 · Δ -$40.00`, which is the question the owner is answering
  read left to right — what do I have, what should I have, how far off am I. It lives in
  `Ledger::targets`, keyed by `AccountId` rather than by the filter's position, so it survives the
  `Tab` cycle, the month steps and a search; nothing about it reaches the database, because the
  figure is a bank's screen read off while rows are being typed and it stops meaning anything once
  the typing is done. **Only under an account filter**: All quotes the whole kind's balance, which
  no statement names, so `r` there says so in the status line rather than opening a form over a
  figure it cannot check. The delta is `Today − Target` on **both** ledgers — Credit renders as
  stored like every other figure on it — but the *colors* turn over with the screen's
  `style::Sense`, through `style::delta_color_of` rather than `amount_color_of`. Above the target is
  money the Cash ledger had not counted and debt the Credit ledger had not counted, which are
  opposite pieces of news, and **both directions are worth a color here where only one is in a
  column of amounts**: an amount above zero is the ordinary case, and a delta either side of its
  target is an answer. Sent through `amount_color_of` instead, a Cash surplus would sit in the same
  no-color as every other positive number and a Credit deficit in the same no-color as every other
  charge. Zero renders as a `✓`: a state to see at a glance, where
  `$0.00` is a figure to compare with the two beside it. **It carries a trailing space**, because
  the delta is the title's last term and the title is drawn flush into the block's top border: it
  is the one thing that border ever meets that is not a digit, and a mark set against a `─` run
  reads as one shape with it rather than as an answer. The form is the same `ValueForm` Planning's
  `e` uses; an empty field clears the target, and `Esc` means what it means everywhere else — leave
  the figure alone. With no target the border is exactly what it always was.
- **Cash and Credit share one month, and it is a window, not a `MonthCycle`.** The ledgers' window
  is a one-or-two month span clamped to the data's range and pushed down into the SQL, so they have
  no All to clear to: "no filter" there would be every transaction ever. `Esc` therefore returns the
  window to the one the screen opens on, `Window::containing(today)` — which is why the footer word
  shared with the other two screens is `clear` rather than `all`, a state the window has no way to
  reach; what `Esc` clears *to* is the panel's to say. `[`, `]`, and `Esc` all step the active ledger and then go through
  `App::sync_month`, which copies the resulting window onto the other and re-anchors both cursors —
  so `2` and `3` always compare the same weeks. It re-queries both ledgers, because a synced window
  over stale rows shows one month's rows under another's heading. Anything that must reach both
  goes through `App::ledgers_mut`, which iterates the pair rather than naming `cash` and `credit`
  in two lines one of which is later forgotten.
  - **`Esc` clears the account filter too**, in the same press, for the reason it does on Savings:
    the screen narrows two ways and shows both in one title, so clearing only the window would
    leave the owner to work out which of the two is still hiding the row they are looking for.
    `Ledger::clear_filters` is the pair, so a screen cannot come to clear one of them and not the
    other. **Only the window crosses to the other ledger.** The account belongs to one of them the
    way the needle does — Cash's accounts are not Credit's — so it is cleared on its own, and
    `sync_month` copies nothing but the window across.
- **The `/` box is one box, and `refilter` is where a screen says what narrowing means.** A screen
  implements `search::Search` by handing over its `SearchBox`; the methods over it and the keys
  `search::search_key` answers are written once, so `Esc` abandons a filter and `Enter` keeps it
  identically everywhere. Every mutation calls the screen's `refilter` hook, which is what stops a
  screen from filtering in one place and forgetting to in another — it is a **required** method,
  so a screen that narrowed nothing could not compile.
  The worksheet is the one screen that overrides anything else: `/` is two keys there, so opening
  the box also spends the pending slash that `/N` would have used.
- **`Esc` clears a kept filter before it means anything else**, through `search::escape_kept_filter`
  in each of the seven screens' own `Esc` arms. `Enter` leaves the box and keeps the needle, so
  without this the only way back to the whole list is to open the box again and close it the other
  way -- the one route nothing on screen suggests. It is the vocabulary's "innermost thing" read
  literally: the needle first, then the screen's own filter (a ledger's account and window, Savings'
  container and month together) or, on a modal, the modal itself. A kept filter is therefore two `Esc` presses away from discarding a
  worksheet rather than one. The needle belongs to one screen where a ledger window belongs to
  both, so clearing Cash's filter leaves Credit's alone — `sync_month` is only on the other half of
  the branch.
- **A needle matches a row's text *and* the figures the row is about**, and what that means is
  `search::Matcher` rather than four `contains` calls — it and `search::searchable_amount` say at
  their definitions how a figure is compared. What each screen decides is which figures it hands
  over, and the seven answers differ:
  - Savings offers **Current and Goal**. `%` and `$/Pay` are derived from those two and are
    deliberately withheld — a needle reaching a readout narrows through a column nobody was
    searching — and the goal date has `[`/`]` already.
  - The worksheet offers the amount the line **currently holds**, not its prefill: that column is
    typed into, and a filter quoting a figure the screen has stopped showing is a filter over
    stale rows.
  - A ledger offers the amount **as stored**, so Credit's debt-positive figures match the column
    above them.
  - Recurring Goals offers the **base**. The month is `[`/`]`'s already, and the `Open` column is a
    tally of the goals made from an entry rather than a figure the entry carries.
  - The destination chooser offers none. What is being chosen is a goal by identity, and the
    amount that will land on it is the waterfall's rather than the goal's.
  - Funds offers none either, the same call as the destination chooser and for a related reason: a
    needle matches the ticker and the account a holding sits in, both text, and the balance beside
    them is not what a search over *which fund* is about.
  - The link list offers none, for the destination chooser's reason: what is being chosen is a
    goal by identity, and a link moves no money.
- **Every `/` screen filters in memory, the Ledger included.** Its rows come out of SQL, but
  `txn::Filter` carries no needle: the window and the account filter bound the fetch before
  anything is typed, so the rows in hand are the only rows a needle could ever reach. Narrowing
  them in `Ledger::refilter` is what lets the rule be `Matcher`'s once instead of restated as a
  `LIKE` clause with nothing holding the two statements together — and a keystroke costs no query.
  This is sound only while the window bounds the fetch; a ledger that ever showed *all* rows would
  want the needle back in the query.
- **The scroll keys are documented nowhere, on purpose.** `↑`/`↓`,
  `PgUp`/`PgDn` and `Home`/`End` reach every `cursor::Scroll` implementor
  through one `cursor::scroll_key` call, so they mean the same thing on every
  list and no footer or Help topic names them. That is a promise rather than an
  observation, and `the_scroll_keys_work_on_every_list_in_the_app` is what holds
  it up — a new list screen that forgets its `scroll_key` call breaks
  undocumented keys, with nothing on screen to say they ever worked. The
  Overview is the one screen where they do nothing, and it holds no list.
- **A list scrolls only when the cursor runs out of room, and the draw is what decides it.**
  `cursor::viewport_offset` is the one rule and says at its definition what the margin is for and
  where it gives way. What is worth holding before touching a screen is the shape around it:
  - **A row the cursor cannot reach is still the view's to reach.** Planning is the one screen
    whose rows are not all selectable, so a rule that only ever followed the cursor would leave the
    transfers above it, and the rows past its last editable one, scrolled off for the rest of the
    session. `Scroll::context_row` and `Scroll::tail_row` are the two halves that say otherwise,
    and Planning is the one screen that overrides either.
  - **The rule needs where the last draw left the list, and the draw is the only place the height
    is known** — so both come back out of it as a `cursor::Viewport`, which `record_viewport`
    writes to the cursor beside the page height. One rule, in one function, resolved once per
    frame: a screen keeping a scroll offset of its own would be a second answer to the same
    question. `table_state` is where every list reaches it, and every list but the worksheet
    reaches *that* through `tui::render_table`, which keeps a new screen on the rule by
    construction.
  - **That a list scrolls at all is said on the border, and nowhere else.** The scroll keys are
    undocumented on purpose, so a ledger of four hundred rows looks like a ledger of twenty until
    the cursor runs off the bottom; `tui::render_scrollbar` is the thumb that says otherwise, and
    it is drawn only when there are rows the viewport does not hold — an unbroken border means the
    list is all on screen. It takes no column of its own, because `tui::scroll_track` puts it on a
    border the screen was already drawing: the column immediately past the rows, which is a titled
    list's own block and a bare one's caller's, and which is why neither `Chrome` needs to say
    where its border is. What the rows do give up is the `tui::GUTTER` between them and it, in
    *How wide a screen is*. The worksheet asks for both by hand, being the one list that draws its
    own table.

- **Every list is drawn by `tui::render_table`, and its `Chrome` is what the rows pay for.** The
  reversed highlight and the `> ` marker are written once, because they are what a cursor has to
  look like everywhere for the hand to read it as one cursor — a screen picking its own marker
  costs the same reflex the key vocabulary above exists to protect. `Chrome` is the frame around
  them: `Chrome::titled` for a screen in a bordered block of its own, `Chrome::bare` for a chooser
  handed an area someone else has already inset, and `.header(…)` wherever the columns are
  labelled — three lists go without one: Planning, whose rows label themselves, and the two
  choosers, whose one column needs no name. It answers in one place what seven screens were each
  subtracting for themselves: a border takes two of the area's lines before a data row is drawn,
  and a header takes `HEADER_LINES` more. That constant is set on the header row rather than read
  off it, because ratatui charges a row's margins to the table and hands back no reader for them —
  a header quietly taking two lines would leave the arithmetic a line short, and the cursor would
  be offered a row that was never drawn.
  - **`drawn` is not always `rows.len()`.** It is how many rows the *cursor* may travel over:
    Accounts does not count the placeholder it draws in place of an empty list, which is not a row
    anything may select.
  - **The worksheet is the one list that draws its own table**, because its highlight answers to
    the focus rather than to the cursor — the bar belongs to `Focus::Lines` alone while the marker
    stays under every focus, which is the invariant above about its two marks. Passing a highlight
    style would make it a parameter nine callers write identically.
  - **What stays at the call sites is what each screen decides for itself**: its `widths`, which
    *How wide a screen is* budgets per screen, and the bolding of its own header. The Overview is
    outside all of this — it holds no list and no cursor, so it has no `Scroll` to hand over.

- **Every form is drawn by `widget::render_fields`**, which owns the centered `FORM_WIDTH` box, the
  border and its title, and the arithmetic that makes a form's height its own lines; the callers
  only build the lines.
  - **Every form built over a field enum builds those lines through `widget::field_stack`**, which
    is one `field_line` per field in the order the form walks them, the caret on whichever is
    focused, and a note past the value of whichever carry one. What a render still writes is only
    what its own form has: which fields (`form.fields()` where the list is variable), how it spells
    one, and the extra line `a` pushes past its stack. Three renders stand outside it, for two
    reasons. The Accounts screen's has the enum and still cannot map over it: its `Color` field
    draws through `widget::field_line_tinted`, so that render is a `match` per field. `ValueForm`
    and `t`'s transfer confirmation have no field enum to walk at all -- one holds a single `Entry`,
    and the other is a preview of the ledger rows with one date field under them.
- **Every confirmation is one dialog, and `Modal::Confirm`'s `action` is what tells them apart.**
  `d` and `U` open the same 64×5 box over the same lines — the row as its screen describes it, a
  blank, and the verb. What differs is carried by the `Confirm` variant: the border's question, the
  verb `y` reads as, the write itself, and how a cancel reads. It is a variant rather than a boxed
  closure so the write stays an exhaustive match — a new dialog cannot be added without saying all
  four. The write runs while the modal is still up, so a refusal that reaches the status line
  (`recurring_goal::delete` while an open goal still references the entry) leaves the question on screen
  with the reason under it.
- **Every single-field edit is one modal too, and `Modal::Value`'s `ValueTarget` is what tells those
  apart.** Planning's `e` and a ledger's `r` both open the same one-line box over the same
  `ValueForm`, and the only thing that differs between them is where `Enter` writes. A variant per
  screen carrying an identical form would spell that difference
  out in `fields_mut`, in `topic`, in `render` and in `modal_key` — four places, three of which have
  nothing to say about it. It is a variant rather than a closure for the reason `Confirm` is: a
  third figure edited this way cannot be added without saying what commits it.
- **`?` opens Help; `F1` does too, and is the only way in where `?` is a
  character.** `help::Topic::takes_typed_chars` is that list: the form topics
  and the search boxes. The worksheet is deliberately not one of them —
  everywhere but its date focus drops all but digits, which is also why its
  table qualifies the shared `EDITING` entry rather than taking it whole:
  the panel may not advertise eight keys that do nothing on the focus the
  worksheet opens on. (`takes_editing_keys` is the wider list beside it, and
  every topic in this one is in that one.) The panel is drawn
  last in `App::render` and its handler runs first in `App::dispatch`, so it
  sits above a modal and swallows every key it does not use; `q` must not quit
  out from under it. Running before the modal check is also what gives the
  confirm dialogs their one exception to "any key but `y` cancels". Adding a key
  to a handler means adding it to its `Topic`'s table, which
  `every_key_a_screen_handler_matches_appears_in_its_table` and
  `every_key_a_modal_handler_matches_appears_in_its_table` enforce.
- **Screen 9 shows the next and last dates a recurring transaction reaches, not the dates its
  rule names.** `recurring_txn::last_owned_dates` is `MAX(txn.date)` over the rows it owns and
  `next_owned_dates` is `MIN(txn.date)` over those dated today or later, beside the `Rows` count
  from the same source — so both columns are `—` until the first `g`, `Last` is the number `x`
  moves, and `Next` is where a corrected row actually landed rather than where the schedule put
  it. The list is ordered by `Next`, soonest first, and a recurring transaction with nothing
  ahead of it sorts after every one that has. The end date stays editable in the `e` form: a cap the owner sets belongs with the rest of
  the fields, not in a table of what the schedule has actually produced.
  **The two date fields are labelled `Start` and `End`**, over the columns `anchor_date` and
  `horizon`. `End` is the load-bearing rename: two different bounds would otherwise share one word,
  since `recurring_txn.horizon` is where the *rule* stops while `key::RECURRING_TXN_HORIZON_MONTHS`
  is how far ahead a run *generates*. Generation takes the lesser of the two, so a row's end date
  only ever cuts a run short and never lengthens one — and a field carrying the window's own name
  read as though it did, which is the reading `x` exists to answer. `Start` follows it because the
  pair is read together and `Anchor` names the mechanism rather than the question the owner is
  answering; it is still `anchor_date`, the date the cadence counts from, which may sit in the past
  while generation begins at today. The list carries neither: its `Next` and `Last` are what the
  ledger holds, not what the form asks.
- **A holding is one row, and `e` edits all of it: account, ticker and balance.** There is no `E`
  beside it, the same as a bill on Planning — one form asks for the fields together. Nothing on this
  screen moves money — there is no `t` — and nothing reconciles a balance against a statement —
  there is no `r`. A holding does link to an account, through `account_id`; what it does not link
  to is a goal or a transaction, and its balance is always typed, never imported — `holding` and
  `fund_mix` are in `PRESERVED_TABLES` because the workbook carries neither.
  **What is *not* typed is what the fund is made of, nor what it is called**: `g`/`G` fetch both
  from the fund's latest filing, and what they feed — `Fund`, `Stock%` and the summary above the
  list — is drawn from `fund_mix` rather than from anything the form asks for.
- **The list's columns are Account, Ticker, Fund, Balance, Stock%, Tax.** `Tax` is the holding account's
  `tax_treatment` in the Accounts screen's own wording, so one account reads the same on both
  screens. What the list does *not* carry is a mix bar or a filing-date column: a fourteen-glyph
  bar restated the `Stock%` in the next column over, and the date a composition was read from is
  one fact about the fetch rather than one per holding — a column of it repeats the same day down
  the whole list. The fund's *name* is the opposite case and earns its column: it differs per row,
  and it is the one thing on the screen that says what a ticker actually is.
  **`Fund` is `genInfo/seriesName`, and it is the one column in the app whose width is neither
  measured nor chosen but simply everything the row can spare.** Every other label column comes
  off a closed set and is sized from it, the way `accounts::widths` sizes its five; a fund name
  comes off a filing. `fund::FUND_NAME_WIDTH` is forty-eight, which is what the five fixed columns
  and the chrome leave at `MIN_WIDTH` once `Account`'s own `Constraint::Min` has claimed its
  twenty, and `the_longest_fund_name_a_filing_carries_is_drawn_whole_at_the_minimum_width` is what
  holds the arithmetic to a drawn row.
  Wide rather than narrow because of *where* a fund name carries its meaning: `… Target Retirement
  2045 Fund` differs from the row above it in the year, four characters from the end, so any cut
  short of the whole draws a column of rows that all read alike — the one thing this column exists
  not to do. The issuer's own name leads every one of those rows and is the least informative word
  in it; dropping it would let the column be narrow, and the words that do the dropping are
  institutions the repository may not name, so the screen pays in width instead.
  `src/fund_label.rs` says the same from the other end.
  It can still truncate, on a longer name or a narrower terminal, and this is the column where that
  is affordable: left-aligned prose loses its tail where a right-aligned figure loses its leading
  digits. `Ticker` beside it is the row's identity and is never cut — which matters twice over,
  because `seriesName` names a *series* and two share classes of one fund carry the same name.
  **`fund_label::short` is what the column draws**, at the crate root rather than in this module
  because the report's holdings table is the obvious second reader and a name shortened two ways
  reads as two funds. Two rules, and the stored name is untouched by either, so both are a redraw
  rather than a refetch:
  - **A trailing `Fund` is dropped.** Every row in the column is a fund and the column is headed
    `Fund`, so the word carries nothing while costing five characters at the end — which is where
    a fund name keeps what distinguishes it, the year in `… Target Retirement 2045` being the part
    a cut takes first. A whole word only, and only at the end: `Growth Funds` keeps its letters,
    and a fund actually named `Fund` keeps its name, a blank cell saying less than a redundant one.
  - **Shouting is undone, and nothing else is.** A name carrying any lowercase letter is left
    exactly as filed — its author has already made every decision a title-caser could disagree
    with. Inside one that shouts, runs of three letters or fewer stay as they are, `S&p 500` being
    a worse answer than `S&P 500`.
  The `/` search reaches the column, alongside the ticker and the account: a column a reader can
  see and cannot search reads as broken, and `bond` finding every bond fund is the needle neither
  of the other two makes possible.
  **The border carries the total of the holdings on screen**, in whole dollars through
  `tui::whole_money_span`, last in the chain where the ledgers put their `Today` — the figure sits
  in one place whether or not a search is running, and a title quoting cents over a column of
  `whole_amount`s would be the one figure on the screen at another precision. It is composed in
  `fund::title_line` rather than in `Funds::title`, the ledgers' split and for their reason: a
  `Label` colors account segments and nothing else, and a money figure takes
  `style::amount_color`.
  **It is a sum over the rows, where the ledger's total pointedly is not.** A ledger's rows are a
  window onto a dated account, so its balance is a `SUM(cents) WHERE date <= today` that `App`
  queries and no window may narrow. A holding carries one typed, undated balance and nothing sums
  them anywhere else — an investment account is banded off the Overview precisely so no such sum
  reaches Net — so here the rows *are* the figure, and it narrows with `Tab` and `/` exactly as
  the allocation panel above it does. `Funds::total` is where that is said.
  **The date is in the border too, as `Funds · … · as of <date> · $<total>`**, and it is the *oldest*
  filing behind the rows on screen: every figure the panel above states is as current as its
  stalest input, so the newest would claim a freshness the portfolio does not have. `Funds::as_of`
  is where that is derived, over the filtered rows the way the summary is, and a holding with no
  filing at all makes it no older — what such a holding costs the reading is
  `Allocation::coverage`, already in the panel's own title. Nothing on screen means no stamp: a
  border reading `as of —` would draw a question as an answer. It sits *before* the total rather
  than after it: a date following a balance reads as the day that balance was struck, and nothing
  in this app makes that claim about a typed holding — the stamp is about the filings the panel
  above was computed from. The report's holdings table keeps
  its own per-holding `As of` column, that reader being away from the app and unable to press `g`.
  **`Stock%` is a whole number**, through `BasisPoints::whole_percent`, where the panel above
  spends two decimals. A summary share is read *against* the target beside it, where a point is a
  real gap; this column is read *down*, and the hundredths in it are the filing's own rounding
  rather than anything the owner acts on. Both spellings are on `BasisPoints` for that type's own
  reason — one share rendered two ways by two screens would read as two allocations.
