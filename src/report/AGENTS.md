# report — the standing HTML report

The page is **a static shell, one JSON payload and one script**, and it is read offline on a phone.
Almost everything below follows from those two facts: where a decision is allowed to be made, how
owner text gets onto the page, and why the file is renamed onto its name rather than written to it.
The shell and the atomic write are `finance-utils`', and the minifier it calls is `rust-utils`'
`html::minify`.

`src/tui/AGENTS.md` is the companion for the screens the page mirrors — where the two disagree
about a figure, one of them is wrong.

## Invariants

- **Rust decides; the script lays out.** A figure's sign and tone, the funding colour, whole-dollar
  truncation, the waterfall's rows and depths, the allocation's Δ and bar widths, a chart's
  coordinates: all settled in `view` and the tab modules, from the same `palette`, `account_label`
  and `plan_rows` the screens read. Every figure reaches the payload as the text it is drawn as, so
  there is no second money formatter to drift from `Cents`' `Display`. What `report.js` decides is
  only placement, so a payload test (against `html::page_view`) is a test of the page's content.
  A charting library is the one thing on an offline page that could fail to arrive, which is why
  even the bars and charts are computed here.
- **The payload is safe inside a `<script>` by one rule: every `<` is written `<`**
  (`finance-utils`' `script_json`). The script inserts owner text through `textContent` only; the one
  `innerHTML` is a chart's SVG, whose only text `html::retirement` escapes.
  `owner_text_cannot_end_the_payload` and `minification_keeps_the_payload_and_the_renderer` hold the
  rule before and after the minifier.
- **The payload is shaped for size** — arrays over objects for repeated rows, short keys, unset
  fields omitted, each account once in `Page::accounts`. The ledgers are nearly the whole page.
- **A tone is a class, with one exception.** `view::tokens_css` emits the palette as custom
  properties with a class each; a goal's funding `%` is a `#rrggbb`, because the ramp is continuous
  and has no class to name. Dark mode re-inks a mark by redefining its token, never by a second rule
  per element; `TOTAL` follows the shell's `--fg`, since black on a dark ground is no line at all.
  **A mid-tone is a mark, not an ink**: the ramp, `pos` and `mid` fill a meter as they are, and as
  text are mixed toward the scheme's ink (`--keep`, `--toward`) to stay readable on either ground.
- **A stacked row has no header, so each cell says what it is.** Where a phone folds a row onto two
  lines the header is hidden and the stylesheet adds the word ("of", "Due", "tax-free"); the wide
  layout shows the header and drops the words. A new column needs both.
- **Width decides a row's shape; the pointer decides its height.** The two switches are independent,
  so every iPad gets touch-sized rows, single-line wherever it is wide enough. The narrow tab menu is
  at the top, never along the bottom edge, where a phone sync app's own toolbar answers taps.
- **Each table is a class, and a row is its own grid placed by `nth-child`**, so a column's meaning
  lives in one CSS rule. Because each row sizes its own grid, any column a reader scans down has a
  fixed width; content-sized columns are left only where nothing has to line up.
- **The page opens on the Overview and remembers nothing**, so the page a phone opens is always the
  one it was written as.
- **The report is written on quit, and never under `--demo`.** `write_if_enabled` returns before it
  queries anything when the mask is on, and **that skip is the whole guard**: figures go to the page
  off `Cents` directly, but names go through the same masking `Account` and `description::render`
  the screens use, so a page written under the mask would pair real figures with pseudonymous names.
  `mm report` refuses `--demo` rather than ignoring it, since no subcommand installs the mask. Dates
  come from `projection::dates`, never `App::adhoc`: the scrub is a hypothetical a report cannot
  name.
- **An unset `[report]` section answers the quit path's question, not the subcommand's**, which is
  why `--dir` can stand in for it and why `mm report` is not gated by `is_due`. A quit that changed
  nothing does not rewrite the day's page, because `dir` names a synced folder and every rename is an
  upload and a download.
- **The ledgers and every goal history carry `report::HISTORY_MONTHS` behind the current month and
  every future one**, where the cut is argued; older is the screen's. A history sums what is older
  into one `Earlier` line rather than dropping it, so the total still lands on the balance. The month
  `<select>` opens on today's month, or on `All months` when it has no rows yet, since an empty
  selection draws no reason for being empty.
- **The Overview is one table on the page, where it is three on the screen**: a header labels only
  the rows under it, so split per section only the first would be dated.
- **The Planning tab draws `plan_rows::rows` and decides nothing about it.** `Row::depth` is spent as
  an indent a level at a time, and a counted row's marker is a class rather than a glyph — which is
  why `Row::counts_as_expense` is a flag. The third column mixes units and has no header, so each
  figure in it carries its own. A `Kind::Blank` becomes `gap` on the row below it.
- **Funds is a spelling of its screen, and so is Retirement below its plan.** Funds' class order is `Class::ALL`, which
  is the order of `palette::CLASSES` and so of the `--c{n}` tokens; the summary's rows carry a
  swatch, and are the bar's only key, where the screen tints its labels instead. The accounts are stacked sections, since a page
  has no `Tab`, and each is folded shut on every load, so its heading carries its value. The Retirement charts span the whole history (no key to move a window), and the
  hover readout is the payload's figures snapped to the nearest month — the script places, it does
  not compute.
- **Columns dropped for a phone are ones the screen still answers**: Funds' tax columns and
  `Stock%`, Savings' `$/Pay` — figures spent at the screen rather than read off the page. The
  filing date is one line at the foot of Funds, the oldest across every account, as the screen's
  title states it.
- **The report is renamed onto its name, never written to it**, or a sync client uploads a
  half-written page that a phone shows ending mid-table. The temporary file sits in the same
  directory (no cross-filesystem rename), carries the pid (an `mm report --dir` can overlap a quit),
  and is removed on any failure.
- **The page is minified on the way to the disk, not on the way out of `html`**, so the page-level
  tests assert against what `html` built rather than against the minifier. The minifier is aggressive,
  so `minification_keeps_the_payload_and_the_renderer` is what proves the payload still parses back
  to the same view beside a working script. It also strips comment lines without parsing the
  script, so no line of `report.js` inside a multi-line template literal or block comment may start
  with `//`; `html::minify` documents the rest of its limits.
