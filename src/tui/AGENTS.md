# tui — one keyboard across every screen

There is no mouse and no command line: every action in the app is one keystroke, and the owner uses
every screen in a sitting. What that buys is reflexes — the hand that knows `d` deletes the
selected thing does not stop to read the footer — and reflexes are built across screens, not within
one. So the rule the screens are held to runs in one direction: **the same action takes the same
key.** Moving money is `t` wherever a screen offers it.

The converse does not follow, and holding to it would cost more than it buys. A key is only ever
pressed on one screen, so a letter may mean unrelated things on two of them: `p` pays a card on the
ledgers and pins a plan on Planning, and no reflex is caught between them. What breaks a reflex is
the opposite — one action wearing two letters. Reaching for a fresh key because the obvious one is
"not quite the same thing" is how that happens: the distinction is real to whoever writes the screen
and invisible to whoever presses the key.

**What belongs in this file is what spans screens.** A rule enforced at one item is written on that
item and named here, never restated.

## The vocabulary a new screen picks from

| Key | Means |
|---|---|
| `a` / `e` / `d` | add, edit, delete — the selected row, or the thing the screen is about |
| `t` | move money from one place to another: between accounts on Cash and on Planning (on Credit, a card payment, the same as `p`), between two goals of one container on Savings |
| `p` | pay: a card on Credit, into the selected goal on Savings. Unrelatedly, pin a plan on Planning and mark the paycheck on Recurring Txns |
| `P` | open a whole payday on Savings, unpin a plan on Planning |
| `f` | the owner's own mark on the selected row: a favorite on Savings, a biweekly expense on Planning |
| `F` | narrow to the rows `f` has marked, on Savings |
| `r` | reconcile the ledgers' filtered account against a statement |
| `[` / `]` | step a month: the filter a screen narrows by, or the date a field holds |
| `←` / `→` | move the caret in a text field, step a date a day, or cycle the focused selector; on a screen, the Overview's scrub and the Planning Split block's profile and a gate's on/off |
| `Shift`+`←` / `→` | the same nudge, a week at a time on a date; one choice on a selector |
| `Shift`+`↑` / `↓` | move the selected row one place in an order kept by hand; in the goal panel, which has no such order, move between its halves |
| `Ctrl`+a letter | edit the text under the caret, in every box in the app |
| `Esc` | back out of the innermost thing: a form, a search box, a filter, the scrub, the panel |
| `Tab` / `BackTab` | cycle the screen's filter, or move between fields in a form |
| `/` | filter by typing — and, where a screen has a pot to divide, `/N` takes 1/N of it |
| `Enter` | open a list's choice, or the long form of something the screen only had a cell for |
| `0`-`9`, `q`, `?`/`F1` | switch screens, quit, open Help — answered in `App::dispatch` above every screen, so no screen table names them |

A capital is the same verb on a wider or a second object: `P` opens a whole payday where `p` pays
into one goal, `G` regenerates every recurring transaction where `g` regenerates one, and `X` extends
them all, a capital though there is no `x`. On
Funds `g`/`G` refresh one fund's or every fund's composition. `G` on Funds means every ticker any
holding names, not the rows the filters left standing (`app::funds::refresh_every_mix`).

A new screen takes what it needs from that list before inventing a letter, and invents one only for
an action with no relative anywhere else — or when the obvious key is already spoken for on that
screen. Either way the divergence is written down *here*, not in that key's `help::Entry` detail:
the panel answers "what does this key do", and `help::tests::no_panel_entry_runs_longer_than_a_glance`
holds the split up. The divergences so far:

- **`t` and `p` open one form on each ledger** — a transfer on Cash, a payment on Credit — so neither
  key is dead on either, and `App::idle_keys` has each footer name the one that says which. The cost
  is that a card is paid from Credit alone: Cash's form is `txn::insert_transfer`, which spends
  nothing from the Bill Payments goal, and its title says so while `To` is a card.
- **`l` links a recurring-goal entry to an existing goal** — no relative elsewhere.
- **`i` on Funds overrides the Fund source's amount** — *investment*; `e` is the selected holding's,
  and `i` on Savings (interest) is an unrelated action on another screen.
- **`s` on Funds chooses the Fund source** — *source*. It is a setting of the screen, not of a
  holding, so `e` is not free for it, and it works with no holding and no investment account.
- **`v` switches Retirement's view** — no relative elsewhere; `Tab` is a filter or a field.
- **`{`/`}` step the end of Retirement's chart window** where `[`/`]` step its start — the month keys
  shifted for the window's other edge. **`w` types both edges**; `E` would read as the full form of
  what `e` edits rather than a second object.
- **`P` is the inverse of `p` on Planning**, not "the same verb, wider" — see the pin below.
- **There is no `E`** anywhere: a bill on Planning and a holding on Funds each open one form over all
  their fields.
- **`d` on Accounts and on Savings only names `c`**, and is in no footer. A goal is ended, since its
  value has to go somewhere; deleting an account would orphan every row pointing at it, and the next
  import would put a sheet's account straight back. `c` archives instead, the letter that closes a
  goal, and the same press brings the account back.
- **No move key on Funds**: a fund's place within its account is entry order, not an arrangement
  worth making, and the accounts follow the order set on Accounts.

**A `detail` quotes a single-character key it names** — `'a'`, `'s'` — because a bare one reads as
the word it also is ("opening on the same date a does"). Nothing can enforce this.

**`Enter` opens the long form, and is deliberately unbound inside it.** On Planning it opens the full
account of an unresolved plan (a screen key, because making that row selectable would park the
cursor where `e` does nothing); on Savings, the selected goal's panel. While the
panel is being read `Enter` stays unbound, because it would commit the editor a keystroke away — one
key that opens in one mode and commits in the next is exactly the reflex-breaking case.

**Savings' `e` and `Enter` open one panel** (`history::History`), `e` already editing the goal's
fields and `Enter` on the newest allocation. Inside it `e` and `d` act on the highlighted half alone,
and leaving an editor goes back to where it was opened (`history::Origin`), so a quick `e` from
Savings costs no extra `Esc`. The panel re-reads its goal by id (`Savings::goal`), never off the
visible rows: the fields it edits are the ones the screen filters by.

## What the footers and the panel share

`help` owns both, so a key cannot be called one thing in a footer and another in the panel. The
scroll keys are in neither: `cursor::scroll_key` answers them identically on every list, and
`the_scroll_keys_work_on_every_list_in_the_app` is what keeps that promise. The help panel's own
border is the exception, naming `↑/↓` beside the scrollbar while some of it is cut off: it has no
cursor to say the arrows move anything, and it is where an owner looks for a key.

- **The app-wide chrome (`0-9 screens · q quit`) is one string drawn against the right edge**, so the
  half ratatui truncates on a narrow terminal is the screen's own keys, never `q quit`. It is shown
  only where `dispatch` actually answers those keys (`Topic::answers_app_wide_keys`) — not under a
  modal, where a digit is part of a needle and `q` cancels a confirm.
- **The shared filter keys lead every footer that has them, in one order, under one word each**
  (`help::FILTERS`, reached through `help::filter_entry`), so a filter over the same thing cannot be
  called two names. The shared word is `clear` because `Esc` genuinely clears to different places,
  and the panel is where that difference belongs. Exceptions: the Overview's `Esc` (it clears a
  scrub, and follows the arrows it undoes) and Retirement's window keys.
- **A footer must fit `MIN_WIDTH`**, because ratatui truncates from the right with nothing on screen
  to say a key went missing. The first lever is `Label::Shared` — several keys under one word naming
  what they act on (`a/t/p money`); the second is a shorter word (`acct`). Neither drops a key: a key
  nothing advertises is a key nobody presses. Savings' and the ledgers' footers have spent both
  levers already.
- **A footer names only the keys that would do something where the cursor stands**
  (`App::idle_keys`); the panel keeps every key. Contextual keys go last so moving the cursor
  reflows as little as possible. A refusal only the database can decide is not asked for, since a
  footer is composed on every draw.
- **`Shift` is printed `⇧`**, and the arrows under it drop their slash (`⇧↑↓`), because inside a
  `Shared` run the slash is what separates keys.
- **Adding a key to a handler means adding it to its `Topic`'s table**, which
  `every_key_a_screen_handler_matches_appears_in_its_table` and its modal twin enforce.

A status message borrows the footer and gives it back after `app::STATUS_TTL`, or at the next key.
The clock starts in one place, `on_key`, and not at all while a modal is open — a message under a
modal qualifies the question it asks, and the next key is the answer being waited for.
`App::expire_status` is called by the event loop, not by `footer`, which only reads.

**The draw is owed rather than unconditional**: a key press, a resize, or `expire_status` dropping a
message earns a frame, and an idle tick does not. A key press earns one without asking what the app
did with it — a missed frame is a stale screen, so over-approximating is the safe side. The redraw
decision and the dispatch both ask `is_press`, so they widen together.

## Layout of the module

- **`app/` is one `impl App` file per screen and per modal with handlers of its own; `app/mod.rs`
  keeps what is about the application.** **The exhaustive `match self.screen` blocks stay in
  `mod.rs` deliberately** — a new screen has to be answered in each before the crate compiles,
  which is the guarantee a trait object per screen would trade away. Split by file, never by `dyn`.
- **`modal` is the layer over a screen**; `app` keeps the `Option<Modal>` and `modal_key`, whose
  arms all call handlers `app` owns. Everything else about adding a modal is one file.
- **View-state types hold no ratatui; render functions only draw.** What every screen shares lives
  in `tui/mod.rs`, not in whichever screen needed it first.
- **`style` is where a `ratatui::style::Color` is decided, and nowhere else.** Helpers that carry a
  decision to a cell name it as the re-exported `style::Color`, so every mention is visibly routed
  through the module that owns the choice.
- **Shared widgets come from `finance-utils`**: `cursor` (`tui::cursor`) and the `/` box and its
  `Matcher` (`tui::search`). `search.rs` here adds only `search_spans`.
- **Screen order is the payday's order.** Recurring Goals (6) sits before Funds (7) so the screens a
  payday is worked from sit together; Retirement (8) sits beside Funds because both read the
  investment accounts; Accounts is `0`, last in the bar, because that is where the key is and it is
  visited least. The tab bar abbreviates screens six and nine (`6 Goals`, `9 Txns`); they title
  themselves in full when opened.

## How wide a screen is

`tui::MIN_WIDTH` is the narrowest terminal the screens are laid out for. Every screen is held to it
by a width test, and **a test writes `MIN_WIDTH` and never the number**, so a retarget is a one-line
edit. A test pinning a cell by absolute position derives it from `MIN_WIDTH` too.

- **Fixed columns take a `Constraint::Length` sized for their true content, and exactly one column
  takes a `Constraint::Min`**, which absorbs everything a wider terminal has. No screen carries a
  second layout. `tui::GUTTER` comes out of that column too, holding the rows off the scrollbar.
- **A right-aligned cell that gets truncated loses its *leading* characters** — a date one column
  short reads as a wrong year, and a money column one short reads as a smaller figure, with no
  ellipsis. That is why the width tests exist, and why widening one column is paid for out of
  another on the same screen rather than out of the terminal.
- **A column holding one of a closed set of labels takes its width from that set**, through
  `tui::label_width` over the enum's `ALL` — never a number. A hardcoded width silently cuts a label
  that still reads as a word (`Investme`). Check it against `widths()`, not against a drawn table: a
  `contains` check passes on a cut cell wherever another column spells the same word whole.
  `label_width` and `tui::tax_labels` live in `mod.rs` because Accounts and Funds both draw a column
  off them.
- **A drawn cell is read at its own header's column.** With every other column a `Length`, a column
  one short slides everything right of it one place left, so "this cell starts under its header" is
  exactly the truncation check, and it keeps holding whatever the screen grows to the left.
- **The `Min` column is a budget, and an empty screen's message is spent against it.** Accounts
  draws its empty-state sentence in that column, so every column added shortens the sentence — and a
  clipped cell draws no ellipsis. `the_empty_message_is_drawn_whole` refuses that trade.
- **A right-aligned column takes a right-aligned header**, through `tui::right_header`; each screen's
  `the_right_aligned_headers_end_where_their_own_columns_do` measures it, since which columns are
  right-aligned is not guessable from the header list.
- **The Funds allocation bars spend a fixed count of cells, never a share of the column**; a segment
  is a background (so its share can be written inside it, only where a column of padding fits either
  side); a treatment holding nothing gets no bar, and `Total` is drawn only where more than one
  treatment is left, since otherwise it *is* that bar. **The bars carry no legend — the class labels
  in the table above are tinted instead**; the report keeps its legend and plain labels. Either way
  a class is named in its colour exactly once. `palette`'s tests keep a class colour from reading as
  the negative colour and keep ink legible on each.
- **Screen 9's `Acct` column is the one column whose width is derived from its own content**
  (`RecurringTxns::acct_width`), because it mixes both kinds and so may draw a widened
  `Everyday — Cash` or a `CHK → SAV` transfer. A long name elides with `…` *before* the kind
  (`account_label::NAME_CAP`), because the kind is the part the widening exists for.
- **Funds' `Fund` column is everything the row can spare** (`fund::FUND_NAME_WIDTH`), because a fund
  name carries its distinguishing part at the end (`… 2045`) and an issuer prefix may not be
  stripped (see the root file). `Ticker` is the row's identity and is never cut.

**A key that blocks the event loop announces itself one frame early.** `mix::refresh` is the only one
— nothing here is async — so `g`/`G` set the status and hand the work to the loop as an
`app::Deferred`, which runs after the draw. `App::run_deferred` restarts the status clock afterwards,
or a result would expire on the frame it appeared in.

## Editing text, dates and forms

- **Every text box is a `text::TextBuffer`, and `text::edit_key` is its one dispatcher**, so a
  binding works in every form field, `/` box and the worksheet's date at once. `edit_key` reports
  `Changed`, `Moved` or `Ignored`; only `Changed` may re-ask for suggestions or re-narrow a list.
  The arrows are not in it, because in a form they also belong to the date and the selector.
- **`Ctrl` means editing text and nothing else, anywhere.** An unbound `Ctrl` combination is
  **dropped rather than typed** (it would otherwise arrive as its own letter), which is also why the
  worksheet's operators `s`, `w`, `z` are guarded against it. **Where there is no caret,
  `App::dispatch` drops a modified character before any handler sees it** (`text::is_bare`,
  `Topic::takes_editing_keys`) — otherwise `Ctrl`+`D` on Savings would raise a delete. That makes a
  modifier the confirm dialogs' second exception to "any key but `y` cancels", beside `?`.
- **`Alt` is unbound, and unbound means dropped.** macOS sends `Option` as `Meta` only where the
  terminal is told to. **`Shift`, not `Ctrl`, on the arrows**: macOS claims `Ctrl`+arrow for Spaces,
  and a key the terminal never receives does nothing with nothing on screen to say why.
- **A paste types only where a key would reach a buffer**, as one action; on a screen it would
  switch screens on its digits.
- **The caret is reverse video over a character** (`widget::value_spans`), not a bar between two —
  a bar costs a column and shifts the text as it moves. At the end of a line it sits on the space
  past it. **The offset is honoured only where the drawn text *is* the buffer** (`form::Caret`);
  under `--demo` a scrambled figure or pseudonym is the same width, so only a text comparison keeps
  the caret out of it. A search box draws its caret only while open, and the ledger title never
  does, since the box is in the footer there.
- **A date field is `form::DateField`, and every rule about one lives there** — the `M/D`
  shorthand, which year it takes, how the spellings share a field. A new form asks for a
  `DateField` rather than assembling one.
- **`←`/`→` step a date a day, `Shift` a week, `[`/`]` a month, wherever there is a date.** In a
  form the arrows go through `FormFields::choice`, the one place all three readings of an arrow
  (caret, date, selector) are written, over `FormFields::focused`, which the draw asks too. A
  selector you can type into still cycles with the arrows. Rules:
  - A field that does not parse as a date is left as typed — the arrows must not date an undated
    goal or end a paycheck rule.
  - A step counts as the user's own (`Field::retype`), so a suggestion may not overwrite it.
  - A date stays free text, parsed at commit.
  - `form::Step` carries an amount and its unit, because a month is not a number of days.
  - `[`/`]` reach a date *field* only; elsewhere the bracket is an ordinary character, so
    `FormFields::step_month` reports whether it stepped.
- **A date field entering something new opens on today**, with these exceptions:
  - `a` and the money form on a ledger open on the date the last row *added* this session was written for
    (`App::entry_date`) — entering a statement is a run of rows on a few days. Only an add writes it.
    A payment defers to the card's own cycle first (`transfer::next_payments`). **The confirmation always
    names the date**, because the form opens past the date field and a stale prefill is otherwise
    invisible.
  - A new goal's date opens on the first of next month: a goal date is a deadline.
  - `t`'s payday confirmation opens two business days out (no holiday calendar, which is part of why
    it is editable), and the worksheets queued behind it open on the date it *confirmed*.
  - A recurring transaction's `End` opens blank, a supported state; the cadence opens on `monthly`.
  - An *edit* opens on the row's own date, marked touched.
  The day a form opens on and the day its shorthand resolves against are different facts, which is
  why `TxnForm::add` and `Worksheet::on` take a built `DateField`.
- **A form's prefilled fields lead, and it opens on the first field the hand has to fill.** `TxnForm`
  and `AllocationForm` keep both rules. The exceptions are deliberate: `RecurringTxnField` puts its
  unchosen account and anchor after the amount; `TransferField` opens on its date because `t`/`p` are
  pressed once a sitting and the date is the guess worth seeing; `CloseField` opens on `To` because
  the destination is the decision.
- **A form with autocomplete puts its description ahead of its amount**, since accepting a
  suggestion fills the amount. **A suggestion never moves an account the hand or the ledger's filter
  named** (`form::AccountChoice`); under `All` the suggestion's account is the better guess. Suggestions
  rank by account, then kind, then anywhere (`AccountChoice::scope`). `TransferForm` takes no account
  from a suggestion.
- **`t` and `p` open `From` on `default_source::Source`'s account, and `t` opens `To` off it** so it
  never opens on a transfer to itself. A payment opens `To` on the filtered card. An
  unset or gone key falls back to the head of the list — a prefill, not a resolution.
  `TransferForm::title` says which of the two is open.
- **Every form draws through `widget::render_fields`, and every form over a field enum through
  `widget::field_stack`.** The Accounts form (its tinted `Color` field), `ValueForm` and `t`'s
  confirmation are outside the second, and the goal
  form outside both: it is drawn in two columns, inside the goal panel and alone for `a`.
- **Every confirmation is `Modal::Confirm`, and every single-field edit is `Modal::Value`**; the
  variant (`action`, `ValueTarget`) carries what differs. Variants rather than closures so the write
  stays an exhaustive match. A confirm's write runs while it is still up, so a refusal leaves the
  question on screen with the reason under it.
- **`?` opens Help; `F1` is the way in where `?` is a character** (`Topic::takes_typed_chars`). The
  panel is drawn last and handled first, so it sits above a modal and swallows every key; `q` must
  not quit out from under it.

## Lists and search

- **Every list is drawn by `tui::render_table`**, so the highlight and the `> ` marker look the same
  everywhere. Its `Chrome` answers in one place what a list loses to its frame — border lines, and
  `HEADER_LINES`, which is set on the header row rather than read off it because ratatui hands back
  no reader for a row's margins. **The worksheet is the one list that draws its own table**: its bar
  follows focus while its marker follows the cursor.
- **A list scrolls only when the cursor runs out of room, and the draw decides it**
  (`cursor::table_state`, recorded per frame as a `cursor::Viewport`). No screen keeps a scroll
  offset of its own. Planning, whose rows are not all selectable, overrides `context_row` and
  `tail_row`. **That a list scrolls at all is said only by the border's scrollbar**, drawn only when
  rows are off screen.
- **The `/` box is one implementation; `refilter` is where a screen says what narrowing means.** It
  is a required method, so a screen cannot forget to narrow. **`Esc` clears a kept filter before it
  means anything else** (`search::escape_kept_filter`), on every `/` screen.
- **A needle matches a row's text and the figures the row is about** (`search::Matcher`,
  `searchable_amount`), and each screen chooses which figures: never a derived readout (it narrows
  through a column nobody searched), the worksheet's *current* amount, a ledger's amount as stored,
  and none on the destination chooser, link list and Funds, where a row is chosen by identity.
- **Every `/` screen filters in memory, the ledgers included**, which is sound only while the
  ledger's month window bounds the fetch. A ledger that ever showed all rows would want the needle
  back in the query.
- **Savings and Recurring Goals share `month::MonthCycle`; the ledgers deliberately do not.** The
  cycle opens on All, enters at today's month, wraps, and remembers nothing across All. It stores the
  selected *month*, not an index, since Savings rebuilds the cycle per reload. The cycle is the whole
  span, empty months included. A goal with no date belongs to no month. **The ledgers' month is a
  window** with no All (that would be every transaction ever), shared by both ledgers through
  `App::sync_month`; `App::ledgers_mut` is how anything reaches both.
- **`Esc` on a screen that narrows two ways clears both** — container and month on Savings, account
  and window on a ledger — because clearing one leaves the owner to work out which is hiding the
  row. Only the window crosses between ledgers.
- **A filter narrows what is looked at, never where value may go.** `c` and `t` on Savings read the
  container's siblings from the database (`App::selected_goal_with_siblings`), not off the screen.
  The recurring-goal picker's `s` is the converse: the screen's filters *preselect* rather than
  narrow.

## Figures and `--demo`

- **No screen formats a `Cents` itself.** Every figure goes through `tui::amount`, `amount_in`,
  `whole_amount`, `money_span`, `money_text` or `whole_money_span`, or `demo::figure` in prose,
  because which side of zero wears a colour is one decision, and because `--demo` scrambles digits
  there. A `format!("{cents}")` at a call site publishes a real balance to whoever is watching.
- **Some screens drop the cents** (Savings, Planning, Funds), truncating toward zero, and **the cents
  come off past the demo's key, never before it** (`demo::truncated_figure`) — otherwise one amount
  would scramble to two unrelated figures. Edits prefill the stored cents; Funds' commit truncates a
  balance (`HoldingForm::commit` says why). Planning's pin drift keeps full precision because
  sub-dollar drift is what it shows. **The ledger title's balance is the app's one figure with a
  `$`**, since a lone figure in prose has nothing else saying it is money.
- **Every figure a goal carries is typed in whole dollars**, through `parse_whole_amount`, which
  *refuses* cents rather than flooring them — a typo is not a deliberate figure. A correction on the
  history screen reads at `Precision::Cents`, because the rows worth correcting were written by the
  import and interest postings. A `/N` result floors where typed cents are refused: leftover cents
  are arithmetic, and stay in the remainder.
- **`/N` is one arithmetic in three places**, `tui::share_of` — the worksheet, the allocation form
  and the goal-transfer form — so the same pot and divisor give the same figure. On the worksheet
  `Worksheet::divide` *sets* the lines on each digit, which is what lets `/2` divide at once and `/12`
  still be reachable.
- **Masking rules:**
  - A `Field` keeps the real text and is masked in `display(field)`, so a demo can be driven: what
    is typed still parses. **Text is masked where it becomes a `Label` or `Cell`, never in view
    state**, since a form prefills from the row and a pseudonym there is one `Enter` would commit.
  - A refusal quoting a field back is a second way out; `parse_whole_amount`'s is masked.
  - A `ValueForm` does not know what it collects, so its caller says (`ValueForm::money`,
    `Target::is_money`).
  - `search::searchable_amount` is a match key and is never masked, nor is the needle.
  - Percentages, dates and counts are never masked; a name is, through `demo::text`. A masked value
    keeps its width, so a demo moves no column.
  - A string that is part vocabulary and part name is masked in halves — `Account` holds the kind
    apart and appends it after masking, or `Cash` would become a pseudoword.
  - The allocation and goal-transfer amount fields ask `form::is_share` first: `/12` is a count.
  - The refusals `goal` and `db` build are masked where the sentence is built, because a screen
    prints them verbatim; `crate::demo` sits at the crate root for that reason.
- **The net is two sweeps each for figures and names, and both assert something *arrived*** — a
  screen sweep (`a_demo_leaves_no_figure_on_any_screen`, `…_no_name_…`) and a form sweep over every
  key that opens a form on a row, since a form prefills from the row and is where a real figure most
  likely leaks. An absence check over an empty table passes for free, so the screen sweep runs on
  `app_with_two_rows_on_every_list` and the form sweep first draws each modal unmasked, to see the
  word it will look for. **A modal that can draw a name or a figure owes `DEMO_MODALS`
  (`app/mod.rs`) an entry**; nothing enforces it.

## Colour

- **Which side of zero wears a colour is the column's, not the app's.** `palette::Sense` is
  `Natural` or `Debt`, and `Sense::of_ledger` is the one answer to which ledger runs which way.
  `Debt` reaches the Credit ledger's rows and nothing else on that screen, so one overpaid card reads
  three ways across `Today`, a row and the Overview — the price of colouring only what moves.
  Screen 9 takes its sense per row because it mixes both kinds. The report's Credit tab reads the
  same functions.
- **A reconciliation delta is coloured both ways** (`style::delta_color_of`): above target is
  different news on the two ledgers, and either side of target is an answer, where a positive amount
  is merely ordinary. Zero is a `✓`, with a trailing space so it does not read as part of the border.
- **A tinted cell colours its characters, never its padding or indent** (`tui::tinted`). A
  `Cell::style` carrying an `fg` anywhere under `src/tui/` is this bug:
  `grep -rn '.style(Style::default().fg(' src/tui/` should match nothing outside `mod.rs` and
  `style.rs`. A `Row::style` is different — the row's base, which may cover padding (the ledger's
  future dim, the Savings favorite band). Tests read colours back at a *column*
  (`tui::column_of`), not a byte offset.
- **Red on Planning's Destinations block means this plan will not run** (`Landing::breaks_the_plan`).
  An unset line is plain: leaving the tracked system is how some lines are meant to stand. **Every
  Planning row that names an account is tinted by it, and the tone outranks the tint**; a `Row`
  carries one `Tint` because a row naming two accounts is not a state the screen has.
- **The favorite band is a pale cast at the light end of the range**, because every colour that lands
  on it is a mid-tone chosen against a terminal's background; the light end clears the funding
  ramp's yellow by far more than the dark end clears `NEGATIVE`. A mid-tone band would erase the `%`
  column. `style`'s tests pin both the lightness and the desaturation against the palette. **The bold
  is what survives the cursor**, since `REVERSED` swaps the band's halves.

## Account color

- **An account cannot reach a screen without its colour, by type.** Its text is reachable only
  through `account_label::Account::render_with`, which hands the colour with it;
  `account_cell`, `label_line` and `account_series` are this directory's sinks and `report::html` the
  crate's other. `AccountName`/`AccountCode` have no `Display`.
- **Which constructor is a property of the cell**: `Account::named` where there is room,
  `Account::coded` where the row is pinned down already (screen 9's `Acct`, a filtered ledger's
  title), `Account::labelled` for form selectors. `Account::distinctly` widens a spelling that names
  more than one account in its list. **The transfer form spells both selectors against the union of
  their lists** (`TransferForm::spelling`), the one collision set `distinctly` cannot see.
- **`Label` is what lets a title carry a tint**, since view state holds no ratatui. Every
  `display(field)` returns one; the Accounts form's `Color` field is the exception (its tint is the
  colour being chosen, not the account).
- **The status line is deliberately uncoloured**: transient prose, not a place to identify an account.
- **`as_str` is the escape hatch, and it is pinned.** `nothing_that_draws_an_account_reads_its_name_as_bare_text`
  scans `src/account_label.rs`, `src/tui/`, `src/report/`, `src/transfer.rs` and `src/db/`, keyed by
  path below `src/`, and lists every sanctioned use with a reason. It also pins `Label::plain_text`,
  which is for wording assertions, never a draw.
- **The residual list.** These account displays bypass `Account` — so carry no colour — and each
  reaches the mask through its own `demo::text` call. It is the entire list; grep `crate::demo::text`
  to check it.
  - The destination picker's `Offered.container` (`app/planning.rs`), masked where the `Choice`
    becomes a `Cell`, because the `/` filter matches the unmasked name.
  - `AllocationForm`'s `container_name` (`goal_form.rs`), filled through `Savings::account_name`.
  - The payday confirmation's destination column (`planning/confirm.rs`).
  - `transfer::Container`'s name on Planning's Destinations block, tinted through `planning::Tint`
    because `wiring` already holds the colour.
  - The Accounts screen's `Code` column — plain on purpose, since the next cell names the account in
    colour.
  - The Accounts form's `Name` and `Code` fields.
  - The reconcile status line, and the Accounts screen's added/saved and archived/back status lines.
  - The heading of the panel listing why an account cannot be archived (`app/accounts.rs`).
  - `TransferField::Description`'s `<CODE> Payment` prefill.
  - `TransferForm::commit`'s same-account refusal.
  - `spread_container`'s and `transfer::diagnose`'s ambiguous-plug prose (two separate draws).
  - `account::checking`'s ambiguous-band, `account::insert`'s duplicate-code,
    `account::set_tax_treatment`'s wrong-kind, and `account::ensure_open`'s and `archive::archive`'s
    archiving refusals.
  - The Funds delete confirmation's label.
  - `holding::insert`'s and `holding::update`'s wrong-kind and duplicate-ticker refusals.
- **A rename has to reach the screens that cache an account list** — `App::reload_accounts`, run
  first in `App::reload`; `Ledger::set_accounts` carries the `Tab` filter across by id, since
  Accounts can reorder.

## Screen invariants

### Overview and Planning

- **The Overview scrub is the one thing a key changes on another screen.** `App::move_adhoc` reloads
  the Overview and Planning together, and `t`/`p` act on the scrubbed plan. Planning has no header,
  so it marks a scrub in the `Excess (Actual)` extra column. The drift is a status message saying
  what the press did; the `*` carries the state after it fades. `Esc` returns to the baseline.
- **A section of one band draws no band subtotal** (`Section::breaks_down`) — it would be the
  section's total under a second name. Band order is `Group::ALL`, not query order.
- **`p` always pins and `P` is the only way out** — not a toggle, so a press replaces a stale pin
  rather than clearing it (`re-pinned`). `App::pin`/`unpin` say the rest. **`e` on `Excess (Used)`
  pins too**, an arbitrary figure, through the one `Target::write`; it can create or replace a pin
  and never clear one.
- **Planning leads with the transfers**, then the Biweekly Expenses line, then the sheet's rows —
  answers before working, so a trusted plan is read without scrolling. An unresolved plan's message
  takes the block's place at the top.
- **A plan with nothing to transfer is not an unresolved one** — `transfer::NOTHING_TO_TRANSFER` is
  the shared sentence the screen tells them apart by.
- **Shortfalls**: a cut line carries a red `Δ` in its own cell (none if it leaves as a withdrawal,
  the same as the report); `Unmet Asks` and `Shortfall` foot the block outside the `match` a failure
  empties, and are absent rather than zero on an ordinary payday. `App::planning_view` reads
  `spread_ask_total` on its own, not through `transfer::plan`.
- **Some destination rows are read-only.** The plug has no destination of its own; Roth and
  Emergency Fund share their gate's key, so a pick there would decide the gate — it is changed from
  the Gates block, and a destination row must not become a quieter second door to it.
- **Only a split is offered accounts in the destination list**, because a fixed line and a gate are
  keys holding a goal. The accounts are the open cash ones outside the Checking band, plus whichever
  the split already names, so that the list can open on it.
- **In the Split block `a`, `e` and `d` act on the row's own thing** (`Target::in_split_block`): the
  profile on the heading, a split on the rows under it; everywhere else on the screen `a`/`d` act on
  bills. `←`/`→` switch profile from every row of the block, and a switch is live, not a preview.
  **The Goals row is always selectable**, because with no splits left it is the only row to add one
  from. Its figure is computed, so `e` there edits the profile's overhead, as it does on the Overhead
  row a goals-first profile draws; Goals leads the block in such a profile and ends it in any other. Planning neither shows nor sets the Fund source; only the
  confirmation for deleting it says so.

### Ledgers

- **The ledger title's total is a balance at today** (`txn::balance_at`), the Overview's To-Date
  figure — not a sum over the rows, so the window, `[`/`]` and `/` leave it alone. Rendered as
  stored, so Credit's is debt-positive.
- **The reconciliation target lives in `Ledger::targets` by account id and dies with the process** —
  it is a figure read off a bank's screen while typing. Only under an account filter: no statement
  names a whole kind's balance.
- **A ledger row may have no description**, drawn as `—` by `crate::description` (shared with the
  report). The `/` filter matches stored text, so `—` finds nothing. A blank is stored as `""`, never
  whitespace. **Transfers and recurring rules still refuse a blank**: an unnamed pair across two
  accounts cannot be read back, and a rule's description is its only identity.

### Savings and goals

- **The Savings list is two blocks** (see the root file); `Shift`+`↑`/`↓` move an undated goal
  through `goal::reorder` by position, sharing `Move::within` with Accounts. **The cursor is put back
  by id.** A dated goal, or a kept search hiding part of the block, is refused with a message — a
  key that silently declines is a key nobody trusts.
- **A favorite is drawn as a band and moved nowhere**: filters and order never read the flag. The
  toggle re-reads the table rather than patching the row in hand.
- **The `Unallocated` footer is a whole-dollar figure and nothing else**, through
  `savings::unallocated`, shared with the report. Truncated before colouring, so drift below zero is
  a plain `0`.
- **The goal form's `bool`s are selectors**, so they cannot sit at a half-typed `no`. `Interest` is
  on the form because eligibility is a policy, not a sheet fact.
- **`Taxed` is a field of the goal, and the Target field holds the base**; `form::tax_note` shows
  the derived figure. The label stays `Target` because for most goals it is one. The rate is read
  when the form opens (the note draws per keystroke), and a taxed goal with no rate is refused at
  commit.
- **`Floating` takes Target and Taxed off the form**, leaving their places empty so nothing shifts:
  their values are suspended and written back, so turning it off restores the goal. An unparseable base falls back
  to the one the form opened on. The Savings row states `100%` rather than dividing `0 / 0`.
- **`$/Pay` and the Recurring Goals totals take the pay cadence as an argument per reload**, never a
  field (see the root file).
- **The Savings title foots `$/Pay` over the visible rows; the Recurring Goals title totals the year
  over all rows and is dropped under any filter** — a total over all rows beside a filter hiding
  most of them answers nothing. The totals are computed in `set_entries`, because the spread can
  fail and a border title cannot report it.
- **A goal's container is chosen once and never again**, so `a`'s border names it and the form
  carries the id rather than re-reading it at commit.
- **The picker (`s`) ticks what the screen shows and lists everything**, ticked first; an entry with
  an open goal is unticked but not refused, since a second open goal is legitimate. A created goal is
  dated a year past the next occurrence (a reseed, not a catch-up); `Biennial` skips a year when this
  year's round already exists, closed rounds counting. **Its `/` narrows the view and not the ticks**:
  `Enter` creates a ticked entry the search hides, which is why the border counts them.
- **`l` links an entry to a goal it did not create**, offering goals from every container (a link
  moves no money). Existing links come first and `Enter` on one does nothing, so a reflexive `Enter`
  is safe; `u` undoes. Name similarity only orders the list — what is stored is the id.

### Allocation history and the worksheet

- **The goal panel edits every allocation it lists, including those no person typed**, and carries its
  modes inside one type so `Esc` peels one layer at a time. Two consequences nothing shows:
  allocations carry no `edited` flag, so `U` deletes a corrected row with its batch; and correcting
  an `Interest` row moves the weights the next `manual` prefill opens with. **It offers no way to
  re-point a row** — across containers would cross the `move_value` boundary.
- **The worksheet has no Note field**: one write path for `P` and `i`, described by `BatchKind::note`.
- **The worksheet's cursor and focus are two marks**: `> ` is the line cursor under every focus; the
  reversed bar is `Focus::Lines` only, since a bar on a goal while digits go to the amount reads
  wrong.
- **The line operators are live from the amount focus**; only the date focus types them as text.
- **`z` zeroes the visible lines the selection does not cover, `s` spreads equally over the ticked
  ones, `w` by the weights they *opened* with** — so `w` reproduces the prefill's split over a
  subset after `z`. A payday line weighs its ask, not its amount, because a short plug opens some
  goals at zero. All three stop at the filter. `interest_prefill` is consulted once, at open; the
  worksheet never reaches for the policy or the database itself.
- **The allocation form draws its own pot line** (container and remainder, snapshotted at open),
  because `/N` cannot be in the help table it shares with forms that do not offer it.

### Recurring transactions, Funds, Accounts

- **Screen 9 shows the dates a rule's rows actually reached** (`Next`, `Last`), not the dates its
  rule names, ordered by `Next`. **The form's dates are `Start` and `End`**, not `anchor_date` and
  `horizon`: `End` keeps a row's cap from sharing a word with the generation window it can only cut
  short.
- **A holding's composition and fund name are fetched, never typed.** The list has no mix bar and no
  filing-date column (one restated `Stock%`, the other repeated one fact down every row).
  **`Stock%` is a whole number** where the summary uses two decimals: it is read down, not against
  a target. **The Funds border totals the rows on screen** — unlike a ledger, the rows *are* the
  figure — and stamps the *oldest* filing behind them, before the total so it is not read as the
  day the balance was struck. The search reaches the fund name.
- **The allocation summary and the recommendation are drawn only while no filter narrows the rows**
  (the recommendation, `Funds::recommendation`), because they are judged against the whole
  portfolio. `i`'s override is view state, marked `*`; `Esc` drops it last, and
  choosing another Fund source drops it too.
- **Accounts has no `Kind` column**: `Band` is total over the kind. **`Default` is the one column two
  kinds answer** (money-form source for cash, `INVESTMENT_ACCOUNT` for investment). **Tax treatment is
  asked only for an investment account**, on both forms, because the schema refuses that row
  without one and a mis-pick must be correctable. The `Savings` field is the one thing on the screen
  an import reads. `AccountForm::fields` says which fields show for which kind.
- **Retirement is the report's tab in two views, `v` between them**: the plan, then the savings behind
  it. Section names, labels and column heads match the page's, most of them read from
  `crate::spending_plan`; a section added to either belongs on both. The page lists the
  Assumptions, which here are the `e` form. The view and the target age `←`/`→` step are view state; `e` edits the stored age.
- **Retirement's chart window and `Total` lines are view state over
  `balance_history::Charts`**, which the report draws too; the screen decides only glyphs and the
  window. A `Total` line is drawn in the terminal's own foreground, since black vanishes on a dark
  theme.
