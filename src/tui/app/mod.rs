//! `App` -- the one state the whole application is drawn from, and the
//! dispatch that decides which screen a keystroke reaches.
//!
//! The screens' handlers live one module per screen beside this one, as
//! `impl App` blocks of their own: a screen owns its keys, its `open_*`
//! forms, its `commit_*` writes and its `reload_*`, and nothing else names
//! them. What stays here is what is *about the app* rather than about a
//! screen -- the struct itself, `dispatch`, `render`, `footer`, `reload`,
//! and the modal and form plumbing every screen borrows.
//!
//! **The exhaustive `match self.screen` blocks are the point of keeping them
//! here.** A tenth screen has to be answered in each one before the crate
//! compiles, which is a guarantee a trait object per screen would give up --
//! so the split is by file, never by dyn.

use super::accounts::{self as accounts_screen, Accounts};
use super::autocomplete::Autocomplete;
use super::cursor::Scroll;
use super::form::Step;
use super::fund::{self as fund_screen, Funds};
use super::help::{self, Help, Topic};
use super::history::Mode as HistoryMode;
use super::ledger::{self as ledger_screen, Ledger};
use super::modal::{self, Confirm, Modal, ValueTarget};
use super::planning::{self as planning_screen, Planning};
use super::recurring_goal::{self as recurring_goal_screen, RecurringGoals};
use super::recurring_txn::{self as recurring_txn_screen, RecurringTxns};
use super::retirement as retirement_screen;
use super::savings::{self as savings_screen, Savings};
use super::search::{self, Search};
use super::text::{self, Edit};
use super::{Account, Label, destination, overview};
use crate::db::account::{self, Kind};
use crate::db::setting::{self, key};
use crate::db::{AccountId, Db, GoalId, txn};
use crate::money::Cents;
use crate::overview::Overview;
use crate::projection::{self, Dates};
use anyhow::{Context, Result};
use chrono::{Datelike, NaiveDate};
use jluszcz_finance_utils::tui::chrome;
use ratatui::Frame;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::text::{Line as TextLine, Span};
use std::time::{Duration, Instant};

mod accounts;
mod funds;
mod history;
mod ledger;
mod planning;
mod recurring;
mod retirement;
mod savings;
#[cfg(test)]
mod test_support;
mod worksheet;

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
enum Screen {
    Overview = 0,
    Cash = 1,
    Credit = 2,
    Savings = 3,
    Planning = 4,
    RecurringGoals = 5,
    Funds = 6,
    Retirement = 7,
    RecurringTxns = 8,
    Accounts = 9,
}

impl Screen {
    /// Every screen, in the order the tab bar draws them.
    ///
    /// That order is the discriminants', because the bar selects the current
    /// tab by `self.screen as usize` -- a list in any other order would
    /// highlight the wrong label.
    const ALL: [Screen; 10] = [
        Screen::Overview,
        Screen::Cash,
        Screen::Credit,
        Screen::Savings,
        Screen::Planning,
        Screen::RecurringGoals,
        Screen::Funds,
        Screen::Retirement,
        Screen::RecurringTxns,
        Screen::Accounts,
    ];

    /// What the tab bar calls this screen, digit included.
    ///
    /// Abbreviated on purpose. The bar is a row of shortcuts, not a set of
    /// headings: spelled out, "6 Recurring Goals" and "9 Recurring Txns"
    /// spend fourteen columns restating what the screen's own title and
    /// footer say the moment it is opened.
    ///
    /// Beside the discriminants for `from_key`'s reason, and because a label
    /// written out at the one call site that draws it is checked by nothing:
    /// a screen added to the enum without one is a compile error here.
    fn tab_label(self) -> &'static str {
        match self {
            Screen::Overview => "1 Overview",
            Screen::Cash => "2 Cash",
            Screen::Credit => "3 Credit",
            Screen::Savings => "4 Savings",
            Screen::Planning => "5 Planning",
            Screen::RecurringGoals => "6 Goals",
            Screen::Funds => "7 Funds",
            Screen::Retirement => "8 Retirement",
            Screen::RecurringTxns => "9 Txns",
            Screen::Accounts => "0 Accounts",
        }
    }

    /// The screen a top-row digit switches to, or `None` for any other key.
    ///
    /// Beside the discriminants because it is the other half of the same
    /// fact: the tab bar selects by `self.screen as usize` and labels each tab
    /// with the digit that reaches it, so the digit and the discriminant have
    /// to agree. Written out rather than derived from the digit's value so
    /// that a screen inserted in the middle is one edit here and not an
    /// arithmetic puzzle -- and so `0` can come last, where it sits on the
    /// keyboard.
    fn from_key(c: char) -> Option<Screen> {
        Some(match c {
            '1' => Screen::Overview,
            '2' => Screen::Cash,
            '3' => Screen::Credit,
            '4' => Screen::Savings,
            '5' => Screen::Planning,
            '6' => Screen::RecurringGoals,
            '7' => Screen::Funds,
            '8' => Screen::Retirement,
            '9' => Screen::RecurringTxns,
            '0' => Screen::Accounts,
            _ => return None,
        })
    }
}

/// Which way `Shift`+`↑`/`↓` move the selected row in a hand-kept order: a
/// goal among its container's undated goals on Savings, an account among the
/// accounts of its kind on Accounts, and on Planning a gate, a split or a bill
/// among its category's.
///
/// A direction rather than a signed delta because the two ends are not
/// symmetric arithmetic: the top of the block and the bottom are each a place
/// there is nothing beyond, and [`Move::within`] returning `None` there is
/// what lets the caller stop before it writes rather than after it clamps.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
enum Move {
    Up,
    Down,
}

impl Move {
    /// The move `key` asks for, or `None` for every other key.
    ///
    /// Read ahead of `cursor::scroll_key`, which matches the bare arrow and
    /// ignores the modifier: asked second, this would never see the press.
    fn from_key(key: KeyEvent) -> Option<Move> {
        if !key.modifiers.contains(KeyModifiers::SHIFT) {
            return None;
        }
        match key.code {
            KeyCode::Up => Some(Move::Up),
            KeyCode::Down => Some(Move::Down),
            _ => None,
        }
    }

    /// The position `id` moves to within `block` -- the rows its `reorder`
    /// renumbers, in their stored order -- or `None` when the move would leave
    /// the block.
    ///
    /// The block is the caller's to read, and it has to be the list the write
    /// renumbers rather than the rows on screen, or the position handed to
    /// `reorder` counts a different list than the one it is applied to.
    fn within<T: PartialEq>(self, block: &[T], id: T) -> Result<Option<usize>> {
        let from = block
            .iter()
            .position(|row| *row == id)
            .context("the selected row is missing from the block it is ordered in")?;
        Ok(match self {
            Move::Up => from.checked_sub(1),
            Move::Down => (from + 1 < block.len()).then_some(from + 1),
        })
    }
}

/// Which step an arrow press stands for: `week` while `Shift` is held, `day`
/// otherwise.
///
/// The three handlers that answer an arrow themselves -- the Overview scrub,
/// the worksheet, and `t`'s confirmation -- read the modifier through this
/// rather than each testing it, so `Shift` cannot come to mean a week on two
/// of them and nothing on the third. `form_key` inlines the same test because
/// it already holds the answer for the `Tab` arms beside it.
fn week_step(key: KeyEvent, week: Step, day: Step) -> Step {
    if key.modifiers.contains(KeyModifiers::SHIFT) {
        week
    } else {
        day
    }
}

/// `[` and `]`, which step a date a month back and forward wherever one is
/// being typed. `None` for every other key.
///
/// A month is too far for a modifier on the arrows to reach: `Shift` is
/// already the week, and a second modifier would be a chord where every other
/// nudge in the app is a single press. `[`/`]` is the month the whole app
/// already steps -- a screen's filter there, a date field's own month here --
/// so the hand reaching for it does not have to know which of the two it is
/// looking at.
///
/// Read through `text::is_bare` for the reason `App::dispatch` is: `Ctrl`
/// means editing text everywhere in the app, and a modifier nothing binds
/// must not fall through to the bare key's meaning.
fn month_step(key: KeyEvent) -> Option<Step> {
    if !text::is_bare(key) {
        return None;
    }
    match key.code {
        KeyCode::Char('[') => Some(Step::PREVIOUS_MONTH),
        KeyCode::Char(']') => Some(Step::NEXT_MONTH),
        _ => None,
    }
}

/// How long a status message holds the footer before the screen's own keys
/// come back.
///
/// Long enough to read a written-transfer count or a parse error, short enough
/// that the keys are back before the next thing is typed. The event loop
/// checks for expiry every quarter second, so the fade lands within that of
/// this.
pub const STATUS_TTL: Duration = Duration::from_secs(4);

/// What a key that acts on a row says when the screen has no row under the
/// cursor. Written once so every screen refuses in the same words -- an
/// empty list is the same state whichever list it is.
const NOTHING_SELECTED: &str = "nothing selected";

/// One queued worksheet.
struct WorksheetPrefill {
    container: AccountId,
    /// The date its transfer was written for.
    date: NaiveDate,
    pot: Cents,
    /// What each line opens at.
    shares: Vec<(GoalId, Cents)>,
    /// What `w` divides by. Apart from `shares` because a short plug opens
    /// some goals at zero, and those still weigh what they asked.
    weights: Vec<(GoalId, Cents)>,
}

/// The whole application: which screen is showing, what was last queried, and
/// what the status line says.
///
/// Owns the `Db` and re-queries after every write, caching the result until
/// the next one. Deliberately dumb: at 1,600 rows a year nothing cleverer
/// earns its complexity, and a stale cache is the one bug class here that
/// would be genuinely hard to see.
pub struct App {
    db: Db,
    /// Rows dated after this render dim on the Cash and Credit ledgers.
    today: NaiveDate,
    /// The three projection dates as stored. `adhoc` below is the scrubbed
    /// view of the middle one, which `App::dates` re-derives Month-End from.
    dates: Dates,
    /// The scrubbed ad-hoc date. **View state**: restarting discards it, and
    /// there is nothing that commits it -- moving the baseline means editing
    /// the paycheck recurring transaction.
    adhoc: NaiveDate,
    /// The date the last row *added* this session was written for, which is
    /// what the next `a`, `t` or `p` opens on. **View state**, like `adhoc`:
    /// restarting is what returns the form to today.
    ///
    /// `None` is "nothing added yet" rather than a date, so today stays the
    /// answer for the first row of a session without a second rule saying so.
    /// One field for both ledgers and all three keys: it records the day
    /// being entered for, which a statement, the card rows on it, and the
    /// payment settling them all share.
    entry_date: Option<NaiveDate>,
    screen: Screen,
    overview: Overview,
    cash: Ledger,
    credit: Ledger,
    savings: Savings,
    planning: Planning,
    funds: Funds,
    recurring_txn: RecurringTxns,
    recurring_goal: RecurringGoals,
    accounts: Accounts,
    retirement: crate::retirement::Retirement,
    /// The Retirement screen's charts: every account's month-by-month
    /// balances.
    history: crate::balance_history::History,
    /// The months those charts are drawn across. View state, like the
    /// Overview's scrub, and kept across a reload: an edge left open follows
    /// the history as it grows.
    chart_window: retirement_screen::Window,
    /// Which half of the report's tab the Retirement screen shows, and the
    /// age its plan is read against where the owner has stepped off the
    /// plan's own. View state, like the window above.
    retirement_view: retirement_screen::View,
    retirement_target: Option<i64>,
    /// The `[sec] contact` line from the config file, or `None` when the
    /// section is absent. Carried rather than read per press because it is a
    /// fact about the run, the same standing as `today` -- and because
    /// `config` is not a module `tui` otherwise names, so a second read site
    /// would have to name it too.
    sec_contact: Option<String>,
    /// The suggestion list under whichever form is open. Lives on `App`
    /// rather than on the forms because `App` owns the `Db` the query needs.
    popup: Autocomplete,
    modal: Option<Modal>,
    /// Worksheets waiting to open, in order, after a payday's transfers are
    /// written. Each is a container, the date its transfer was written for,
    /// its pot, and the shares it opens with.
    ///
    /// A queue rather than one modal because a payday funds two containers
    /// and a worksheet is scoped to one: the second opens as the first
    /// closes, whether the first was committed or cancelled.
    pending_worksheets: Vec<WorksheetPrefill>,
    /// The open Help panel, drawn above everything including a modal.
    help: Option<Help>,
    status: String,
    /// When the current status message stops being shown, or `None` when
    /// there is none. Set by [`App::start_status_clock`], from whatever the
    /// handler left in `status` -- the fifty-odd places that write a message
    /// do not each have to remember to start its clock.
    status_until: Option<Instant>,
    /// Work a key asked for that must not start until the frame announcing
    /// it is on screen -- see [`App::run_deferred`].
    deferred: Option<Deferred>,
    quit: bool,
}

/// Work a key press hands to the event loop rather than doing itself.
///
/// One variant, and the shape exists for what that variant is: `mix::refresh`
/// blocks the loop for as long as its fetches take, nothing in this crate
/// being async. A key that starts one gets no frame out until it is over, so
/// a status line set beside it would first reach the screen next to the
/// result it is no longer describing -- the keystroke looks unanswered for
/// however long SEC takes.
///
/// Deferring by exactly one frame is what puts the sentence on screen first:
/// the loop draws, runs this, and draws again. The screen is still frozen for
/// the duration; what this buys is that it says so.
enum Deferred {
    /// Every ticker `g` or `G` asked to refresh, already checked for a
    /// configured contact and never empty -- both of those are answers the
    /// announcing key gives immediately, with nothing to defer.
    RefreshMixes(Vec<String>),
}

/// How far either side of the transfer date `t` looks for a payday it has
/// already written, in business days.
///
/// Wide enough to reach the day a run being corrected landed on -- a re-run
/// is rarely more than a day or two later -- and narrow enough that it
/// cannot reach the payday before this one, which is ten business days back.
const DUPLICATE_SCAN_DAYS: i64 = 2;

/// Add `amount` to whatever `goal` is already down for.
///
/// Two Planning lines may name one goal -- `open_destination` offers
/// every open goal, claimed or not -- and `transfer::plan` merges such
/// lines into a single transfer. A second entry under the same id would
/// be dropped by `Worksheet::set_lines`, which resolves each of its
/// one-per-goal lines by the first match, leaving the sheet short by the
/// second line and that difference indistinguishable from the remainder
/// `calc::fit` leaves unallocated on purpose.
fn add_share(shares: &mut Vec<(GoalId, Cents)>, goal: GoalId, amount: Cents) {
    match shares.iter_mut().find(|(id, _)| *id == goal) {
        Some((_, c)) => *c += amount,
        None => shares.push((goal, amount)),
    }
}

/// The footer a screen shows while its `/` box is open: the needle with the
/// caret on it, and what the two keys leaving the box do.
///
/// One function for every screen-level box, for the reason `search_key`
/// answers them all: a box that said this in its own words could come to say
/// something else.
fn search_footer(target: &impl Search) -> TextLine<'static> {
    let mut spans = vec![Span::raw("/")];
    spans.extend(search::search_spans(target));
    spans.push(Span::raw("  · Enter to keep · Esc to clear"));
    TextLine::from(spans)
}

impl App {
    /// The pay cadence, read rather than held.
    ///
    /// Every per-paycheck figure in the app divides by it -- the Savings
    /// screen's `$/Pay`, the Recurring Goals title, both payday prefills --
    /// and it is editable on the Planning screen, whose commit reloads all of
    /// them. A copy on `App` would be a copy taken at startup, and the screens
    /// reading it would go on quoting the old cadence for the rest of the
    /// session while the waterfall used the new one.
    ///
    /// `crate::calc::period_days` is the other half of the same setting: this
    /// is the count, and that is the days between two of them.
    pub(super) fn periods_per_year(&self) -> Result<i64> {
        setting::get_or(&self.db, key::PAY_PERIODS_PER_YEAR, 26)
    }

    /// What `$/Pay` counts a runway in, read per reload for the reason the
    /// count above is: `p`, `e` and `d` on the recurring transactions move the
    /// paycheck, and all three reload.
    pub(super) fn paydays(&self) -> Result<crate::calc::Paydays> {
        crate::recurring_txn::paydays(&self.db, self.today, self.periods_per_year()?)
    }

    pub fn new(db: Db, today: NaiveDate, sec_contact: Option<String>) -> Result<App> {
        let dates = projection::dates(&db, today)?;
        let range = txn::date_range(&db)?;
        let mut app = App {
            overview: Overview::load(&db, dates)?,
            cash: Ledger::new(
                Kind::Cash,
                account::list_by_kind(&db, Kind::Cash)?,
                range,
                today,
            ),
            credit: Ledger::new(
                Kind::Credit,
                account::list_by_kind(&db, Kind::Credit)?,
                range,
                today,
            ),
            savings: Savings::new(account::list(&db)?, today),
            planning: Planning::new(),
            funds: Funds::new(),
            recurring_txn: RecurringTxns::new(account::list(&db)?),
            recurring_goal: RecurringGoals::new(i64::from(today.month())),
            accounts: Accounts::new(),
            retirement: crate::retirement::Retirement::default(),
            history: crate::balance_history::History::default(),
            chart_window: retirement_screen::Window::default(),
            retirement_view: retirement_screen::View::default(),
            retirement_target: None,
            sec_contact,
            db,
            today,
            dates,
            adhoc: dates.adhoc,
            entry_date: None,
            screen: Screen::Overview,
            popup: Autocomplete::default(),
            modal: None,
            pending_worksheets: Vec::new(),
            help: None,
            status: String::new(),
            status_until: None,
            deferred: None,
            quit: false,
        };
        app.reload()?;
        app.cash.select_at_or_before(today);
        app.credit.select_at_or_before(today);
        Ok(app)
    }

    /// Give the database back at the end of the run. Consuming rather than
    /// borrowing: the application is over, and a borrow would keep it alive.
    pub fn into_db(self) -> Db {
        self.db
    }

    /// Hand work to the loop, to run once the frame announcing it is drawn.
    fn defer(&mut self, work: Deferred) {
        self.deferred = Some(work);
    }

    /// Whether a key left work for the loop to run after the next draw.
    #[cfg(test)]
    pub fn has_deferred(&self) -> bool {
        self.deferred.is_some()
    }

    /// Start the clock on whatever `status` now holds.
    ///
    /// A message under an open modal keeps the footer until a key takes it
    /// away. It is there to qualify the question the modal is asking -- the
    /// duplicate rows a payday would land on top of, the field a form
    /// refused -- and the modal does not repeat it, so a message that faded
    /// out from under an unanswered question would leave the answer to be
    /// given without it. Under a modal the next key press is exactly what
    /// is being waited for, which is what makes the timeout unnecessary
    /// there rather than merely unwanted.
    fn start_status_clock(&mut self) {
        self.status_until =
            (!self.status.is_empty() && self.modal.is_none()).then(|| Instant::now() + STATUS_TTL);
    }

    /// Say [`NOTHING_SELECTED`] and do nothing else -- what a key acting on a
    /// row does when there is none.
    ///
    /// `Ok(())` rather than an error: an empty list is an ordinary state, not
    /// a failure to report. The handlers that call it are the ones a key press
    /// reaches directly, so the whole refusal is `return
    /// self.nothing_selected();` -- the handful that answer with `()` set
    /// [`NOTHING_SELECTED`] themselves rather than grow a `Result` to say the
    /// same thing.
    fn nothing_selected(&mut self) -> Result<()> {
        self.status = NOTHING_SELECTED.to_string();
        Ok(())
    }

    fn expire_status_at(&mut self, now: Instant) -> bool {
        let expired = self.status_until.is_some_and(|until| now >= until);
        if expired {
            self.status.clear();
            self.status_until = None;
        }
        expired
    }

    fn dispatch(&mut self, key: KeyEvent) -> Result<()> {
        if self.help.is_some() {
            self.help_key(key);
            return Ok(());
        }
        // Before the modal check, which is what gives the confirm dialogs their
        // one exception to "any key but y cancels".
        let topic = self.topic();
        if key.code == KeyCode::F(1)
            || (key.code == KeyCode::Char('?') && !topic.takes_typed_chars())
        {
            // Help is a key that is not a digit, so it finishes a divisor the
            // way every other one does -- or the digit typed after closing
            // help would divide again rather than edit the line it was for.
            if let Some(Modal::Worksheet(sheet)) = &mut self.modal {
                sheet.end_divisor();
            }
            self.help = Some(Help::new(topic));
            return Ok(());
        }
        // `Ctrl` means editing the text under the caret, and `Alt` means
        // nothing at all -- so where there is no caret, a modified character
        // is dropped rather than read as the bare letter it arrives as. A
        // hand reaching for `Ctrl`+`F` a beat after `Esc` closed a form must
        // not find the `f` that toggles a favorite, and `Ctrl`+`D` must not
        // raise the delete a `Ctrl`+`U` was meant to unmake. Where there *is*
        // a caret, `text::edit_key` is what drops the combinations it has no
        // binding for.
        if matches!(key.code, KeyCode::Char(_))
            && !text::is_bare(key)
            && !topic.takes_editing_keys()
        {
            return Ok(());
        }
        if self.modal.is_some() {
            return self.modal_key(key);
        }
        // Every box narrows a list already in memory, so a keystroke is the
        // screen's own `refilter` and nothing else -- no re-query, and no
        // handler of its own.
        match self.screen {
            Screen::Cash | Screen::Credit if self.ledger().is_searching() => {
                search::search_key(self.ledger_mut(), key);
                return Ok(());
            }
            Screen::Savings if self.savings.is_searching() => {
                search::search_key(&mut self.savings, key);
                return Ok(());
            }
            Screen::RecurringGoals if self.recurring_goal.is_searching() => {
                search::search_key(&mut self.recurring_goal, key);
                return Ok(());
            }
            Screen::Funds if self.funds.is_searching() => {
                search::search_key(&mut self.funds, key);
                return Ok(());
            }
            Screen::RecurringTxns if self.recurring_txn.is_searching() => {
                search::search_key(&mut self.recurring_txn, key);
                return Ok(());
            }
            _ => {}
        }
        match key.code {
            KeyCode::Char('q') => {
                self.quit = true;
                return Ok(());
            }
            KeyCode::Char(c) => {
                if let Some(screen) = Screen::from_key(c) {
                    self.screen = screen;
                    return Ok(());
                }
            }
            _ => {}
        }
        match self.screen {
            Screen::Overview => self.overview_key(key),
            Screen::Savings => self.savings_key(key),
            Screen::Planning => self.planning_key(key),
            Screen::Funds => self.funds_key(key),
            Screen::RecurringTxns => self.recurring_txn_key(key),
            Screen::RecurringGoals => self.recurring_goal_key(key),
            Screen::Accounts => self.accounts_key(key),
            Screen::Retirement => self.retirement_key(key),
            _ => self.ledger_key(key),
        }
    }

    fn overview_key(&mut self, key: KeyEvent) -> Result<()> {
        // Shift is the same nudge, a week at a time. `←`/`→` step a date a
        // day wherever there is one, and this is the one date in the app
        // that is *scrubbed* rather than typed -- a horizon several paydays
        // out is a plausible question here, and nowhere else, so the bigger
        // step is a modifier on the key that already means "move this date"
        // rather than a second letter for the same action.
        match key.code {
            KeyCode::Left => self.scrub(week_step(key, Step::PREVIOUS_WEEK, Step::PREVIOUS))?,
            KeyCode::Right => self.scrub(week_step(key, Step::NEXT_WEEK, Step::NEXT))?,
            // A press with no scrub to undo says nothing: "back to
            // Paycheck-Eve" would report a move that did not happen.
            KeyCode::Esc if self.scrubbed_days() != 0 => self.move_adhoc(self.dates.adhoc)?,
            _ => {}
        }
        Ok(())
    }

    /// Move the Paycheck-Eve date without touching the paycheck recurring
    /// transaction. To-Date is derived from today and cannot scrub; Month-End
    /// is derived from this date and moves with it.
    fn scrub(&mut self, step: Step) -> Result<()> {
        let adhoc = step
            .apply(self.adhoc)
            .context("the ad-hoc date ran off the end of the calendar")?;
        self.move_adhoc(adhoc)
    }

    /// Put the Paycheck-Eve view on `adhoc` -- a step from `scrub`, or the
    /// baseline itself from `Esc` -- and reload every screen quoting it.
    fn move_adhoc(&mut self, adhoc: NaiveDate) -> Result<()> {
        self.adhoc = adhoc;
        self.reload_overview()?;
        // The drift is what the press did, so it is a message rather than a
        // property of the screen: it takes `STATUS_TTL` from `on_key` like
        // every other one and gives the Overview's keys back. A scrub is
        // meant to be left standing while the columns are read, and a footer
        // that reported it for that whole time would cost the keys for as
        // long as the question is open. What outlives the message is the `*`
        // on the column header, which is drawn from the scrub itself.
        self.status = match self.scrubbed_days() {
            0 => "back to Paycheck-Eve".to_string(),
            drift => format!("scrubbed {drift:+}d"),
        };
        // The Overview is not the only screen quoting a balance at this date:
        // Planning's `Excess (Actual)` is the checking balance there, and the
        // payday `t` writes is computed from it -- and the Funds screen's
        // recommendation spends the Fund source's line of that payday.
        self.reload_planning()?;
        self.reload_investment()
    }

    fn dates(&self) -> Dates {
        self.dates.with_adhoc(self.adhoc)
    }

    fn reload_overview(&mut self) -> Result<()> {
        self.overview = Overview::load(&self.db, self.dates())?;
        Ok(())
    }

    /// Re-query everything after a write, a filter change, or a scrub.
    fn reload(&mut self) -> Result<()> {
        // Derived from the paycheck recurring transaction, so `p`, `e` and `d`
        // all move it. The scrub is an offset from the baseline, so it moves
        // with it rather than being silently reinterpreted against a new one.
        let previous = self.dates.adhoc;
        let offset = self.adhoc - previous;
        self.dates = projection::dates(&self.db, self.today)?;
        self.adhoc = self
            .dates
            .adhoc
            .checked_add_signed(offset)
            .context("the ad-hoc date ran off the end of the calendar")?;
        self.reload_overview()?;
        // Ahead of every screen that holds its own copy of the list: a Savings
        // row caches its container's name at `set_goals` time, and a ledger's
        // `filter` reads whichever accounts it was last handed.
        self.reload_accounts()?;
        // Ahead of the queries below, so a window clamped against the range is
        // clamped against the one this reload found rather than the one the
        // last one did. `Ledger::filter` reads no range today; the ordering is
        // what keeps that from being the reason this works.
        let range = txn::date_range(&self.db)?;
        for ledger in self.ledgers_mut() {
            ledger.set_date_range(range);
        }
        // Both ledgers, always. Two passes rather than one because the queries
        // take the shared borrow `ledger_total` needs and the writes take the
        // mutable one `ledgers_mut` hands out -- but two passes over the pair,
        // not a block per ledger that the next thing a refresh sets would have
        // to be added to twice.
        let mut refreshed = Vec::with_capacity(2);
        for ledger in self.ledgers() {
            refreshed.push((
                txn::list(&self.db, &ledger.filter())?,
                self.ledger_total(ledger)?,
            ));
        }
        for (ledger, (rows, total)) in self.ledgers_mut().into_iter().zip(refreshed) {
            ledger.set_rows(rows);
            ledger.set_total(total);
        }
        self.reload_savings()?;
        self.reload_planning()?;
        self.reload_funds()?;
        // Today rather than `self.adhoc`: a holding's balance carries no
        // date, so there is nothing for a scrub to move.
        self.retirement = crate::retirement::load(&self.db, self.today)?;
        self.history = crate::balance_history::load(&self.db, self.today)?;
        self.reload_recurring_txns()?;
        self.reload_recurring_goals()?;
        Ok(())
    }

    /// Re-query after a change that replaced the visible rows wholesale — a
    /// slid window or a switched account — and put the cursor back on today.
    ///
    /// A plain [`App::reload`] keeps the cursor where it is, which is what a
    /// write wants and what a new row set cannot honor: the old index means
    /// nothing against rows the user has not seen.
    fn reload_and_anchor(&mut self) -> Result<()> {
        self.reload()?;
        let today = self.today;
        self.ledger_mut().select_at_or_before(today);
        Ok(())
    }

    /// Put both ledgers on the month the active one just stepped to.
    ///
    /// `[` and `]` are one control over a month Cash and Credit share, so
    /// switching between `2` and `3` compares the same weeks rather than
    /// whichever month each screen was last left on. Both cursors re-anchor,
    /// since the rows moved out from under each of them.
    ///
    /// **View state only**: nothing persists it, and both ledgers reopen on
    /// the window around today.
    fn sync_month(&mut self) -> Result<()> {
        let window = self.ledger().window();
        for ledger in self.ledgers_mut() {
            ledger.set_window(window);
        }
        self.reload()?;
        let today = self.today;
        for ledger in self.ledgers_mut() {
            ledger.select_at_or_before(today);
        }
        Ok(())
    }

    /// How far the view has been scrubbed from the derived Paycheck-Eve date.
    ///
    /// **View state only**: restarting discards it. There is nothing to save
    /// -- the baseline is derived from the paycheck recurring transaction, and
    /// moving it means editing the recurring transaction.
    fn scrubbed_days(&self) -> i64 {
        (self.adhoc - self.dates.adhoc).num_days()
    }

    /// The status line, or the current screen's keys.
    ///
    /// Joined from `help::Topic` rather than written here, so a key cannot
    /// appear in the footer with one name and in the Help panel with another.
    /// The search boxes stay hand-written because they are not key lists: each
    /// echoes what has been typed.
    ///
    /// A `match` over the screen, guarded the way [`App::topic`] is, so a ninth
    /// screen is a compile error here rather than a footer that silently reads
    /// as the ledger's.
    fn footer(&self) -> TextLine<'static> {
        if !self.status.is_empty() {
            return TextLine::from(self.status.clone());
        }
        match self.screen {
            Screen::Cash | Screen::Credit if self.ledger().is_searching() => {
                search_footer(self.ledger())
            }
            Screen::Savings if self.savings.is_searching() => search_footer(&self.savings),
            Screen::Funds if self.funds.is_searching() => search_footer(&self.funds),
            Screen::RecurringGoals if self.recurring_goal.is_searching() => {
                search_footer(&self.recurring_goal)
            }
            Screen::RecurringTxns if self.recurring_txn.is_searching() => {
                search_footer(&self.recurring_txn)
            }
            Screen::Overview
            | Screen::Cash
            | Screen::Credit
            | Screen::Savings
            | Screen::Planning
            | Screen::Funds
            | Screen::RecurringTxns
            | Screen::RecurringGoals
            | Screen::Accounts
            | Screen::Retirement => {
                TextLine::from(self.screen_topic().footer_without(&self.idle_keys()))
            }
        }
    }

    /// The current screen's keys that would do nothing, or be refused, where
    /// the cursor and the view state stand -- which the footer leaves out.
    ///
    /// This decides only what is offered, never what a key does: the handlers
    /// answer every press themselves, most with a reason it did nothing. Read
    /// from what the screens already hold, since the footer is composed on
    /// every draw.
    fn idle_keys(&self) -> Vec<&'static str> {
        let live: Vec<(&'static str, bool)> = match self.screen {
            Screen::Overview => vec![("Esc", self.scrubbed_days() != 0)],
            Screen::Cash | Screen::Credit => vec![
                ("e", self.ledger().selected().is_some()),
                ("d", self.ledger().selected().is_some()),
                ("t", self.screen == Screen::Cash),
                ("p", self.screen == Screen::Credit),
                ("r", self.ledger().selected_account().is_some()),
            ],
            Screen::Savings => vec![
                ("p", self.savings.selected().is_some()),
                ("e", self.savings.selected().is_some()),
                ("c", self.savings.selected().is_some()),
                ("f", self.savings.selected().is_some()),
                ("Enter", self.savings.selected().is_some()),
                ("t", self.savings.selected_has_sibling()),
                ("⇧↑↓", self.savings.selected_is_movable()),
            ],
            Screen::Planning => {
                let target = self.planning.selected_target();
                let in_split = target.is_some_and(planning_screen::Target::in_split_block);
                let bill = matches!(target, Some(planning_screen::Target::Bill(_)));
                let goals = matches!(
                    target,
                    Some(
                        planning_screen::Target::GoalsSplit
                            | planning_screen::Target::GoalsOverhead
                    )
                );
                let drawn = self.planning.message().is_none();
                vec![
                    ("e", self.planning.selected_editable().is_some()),
                    ("t", drawn),
                    ("p", drawn),
                    ("P", self.planning.is_pinned()),
                    ("Enter", !self.planning.transfer_detail().is_empty()),
                    ("d", bill || (in_split && !goals)),
                    (
                        "f",
                        bill || target.is_some_and(|t| t.counts_as_expense_key().is_some()),
                    ),
                    (
                        "←/→",
                        in_split || matches!(target, Some(planning_screen::Target::Gate(_))),
                    ),
                    (
                        "⇧↑↓",
                        bill || matches!(
                            target,
                            Some(
                                planning_screen::Target::Gate(_)
                                    | planning_screen::Target::Split(_)
                            )
                        ),
                    ),
                ]
            }
            Screen::RecurringTxns => {
                let row = self.recurring_txn.selected();
                vec![
                    ("Esc", !self.recurring_txn.search().is_empty()),
                    ("e", row.is_some()),
                    ("d", row.is_some()),
                    ("g", row.is_some()),
                    (
                        "p",
                        row.is_some_and(|row| row.to.is_none() && !row.is_paycheck),
                    ),
                ]
            }
            Screen::RecurringGoals => {
                let row = self.recurring_goal.selected();
                vec![
                    ("e", row.is_some()),
                    ("l", row.is_some()),
                    ("d", row.is_some_and(|row| row.open_goals == 0)),
                ]
            }
            Screen::Funds => vec![
                ("e", self.funds.selected().is_some()),
                ("d", self.funds.selected().is_some()),
                ("g", self.funds.selected().is_some()),
                ("i", self.funds.investment_account().is_some()),
            ],
            Screen::Accounts => vec![
                ("e", self.accounts.selected().is_some()),
                ("c", self.accounts.selected().is_some()),
                ("⇧↑↓", self.accounts.selected().is_some()),
            ],
            Screen::Retirement => vec![],
        };
        live.iter()
            .filter(|(_, live)| !live)
            .map(|(key, _)| *key)
            .collect()
    }

    /// The app-wide keys, drawn against the footer's right edge -- or nothing,
    /// wherever they would be a lie.
    ///
    /// Three things withhold them, and the first two are the same rule: show
    /// them only where `dispatch` answers them. `Topic::answers_app_wide_keys`
    /// is that rule, and `App::topic` is what resolves the context, so a modal
    /// and the screen-level search boxes are covered by one question
    /// rather than a list of screens re-derived here. The open Help panel is
    /// the third: it is not a `Topic` -- `dispatch` returns into `help_key`
    /// above everything, which takes Esc and the scroll keys and drops the
    /// rest -- so it is asked about separately.
    ///
    /// A status message withholds them too, for a different reason: it borrows
    /// the whole line for `STATUS_TTL` and gives it back, and a line half
    /// message and half key list reads as neither.
    fn footer_chrome(&self) -> String {
        let live = self.help.is_none() && self.topic().answers_app_wide_keys();
        match self.status.is_empty() && live {
            true => help::chrome(),
            false => String::new(),
        }
    }

    fn kind(&self) -> Kind {
        match self.screen {
            Screen::Credit => Kind::Credit,
            _ => Kind::Cash,
        }
    }

    /// The keys that are live right now.
    ///
    /// A modal wins over the screen it is drawn on, because a modal takes
    /// every key -- which is why the modal's own answer is [`Modal::topic`]
    /// and this only asks it. Below that, the `is_searching` checks come
    /// first for the same reason: while a search box is up, the screen's own
    /// operators are not reachable.
    fn topic(&self) -> Topic {
        if let Some(modal) = &self.modal {
            return modal.topic();
        }
        self.screen_topic()
    }

    /// The topic of the screen itself, whatever modal is drawn over it: what
    /// [`App::footer`] goes on naming underneath one.
    fn screen_topic(&self) -> Topic {
        match self.screen {
            Screen::Overview => Topic::Overview,
            Screen::Cash | Screen::Credit if self.ledger().is_searching() => Topic::LedgerSearch,
            Screen::Cash | Screen::Credit => Topic::Ledger,
            Screen::Savings if self.savings.is_searching() => Topic::SavingsSearch,
            Screen::Savings => Topic::Savings,
            Screen::Planning => Topic::Planning,
            Screen::Funds if self.funds.is_searching() => Topic::FundsSearch,
            Screen::Funds => Topic::Funds,
            Screen::RecurringTxns if self.recurring_txn.is_searching() => {
                Topic::RecurringTxnsSearch
            }
            Screen::RecurringTxns => Topic::RecurringTxns,
            Screen::RecurringGoals if self.recurring_goal.is_searching() => {
                Topic::RecurringGoalsSearch
            }
            Screen::RecurringGoals => Topic::RecurringGoals,
            Screen::Accounts => Topic::Accounts,
            Screen::Retirement => match self.retirement_view {
                retirement_screen::View::Plan => Topic::RetirementPlan,
                retirement_screen::View::Savings => Topic::Retirement,
            },
        }
    }

    /// Every key while the panel is up, including the ones it ignores.
    ///
    /// Returns nothing because nothing here can fail: the panel reads a static
    /// table and touches no database.
    fn help_key(&mut self, key: KeyEvent) {
        let Some(help) = &mut self.help else {
            return;
        };
        let page = i32::from(help.page());
        match key.code {
            KeyCode::Esc | KeyCode::Char('?') | KeyCode::F(1) => self.help = None,
            KeyCode::Up => help.scroll(-1),
            KeyCode::Down => help.scroll(1),
            KeyCode::PageUp => help.scroll(-page),
            KeyCode::PageDown => help.scroll(page),
            KeyCode::Home => help.top(),
            KeyCode::End => help.bottom(),
            _ => {}
        }
    }

    fn close_modal(&mut self) {
        self.modal = None;
        self.popup.clear();
    }

    /// Any key but `y` cancels, and the dialog closes either way.
    ///
    /// The write runs while the modal is still up, so a refusal --
    /// `recurring_goal::delete` while an open goal still references the entry --
    /// leaves the question on screen with the reason under it, rather than
    /// closing the dialog on an error the owner has not read yet.
    fn confirm_key(&mut self, key: KeyEvent, action: Confirm) -> Result<()> {
        if key.code != KeyCode::Char('y') {
            self.close_modal();
            self.status = action.cancelled().to_string();
            return Ok(());
        }
        let status = action.commit(&self.db)?;
        self.close_modal();
        self.status = status;
        self.reload()
    }

    /// Which handler answers the open modal's keys.
    ///
    /// The one match over `Modal` that is not in [`super::modal`]: every arm
    /// is a call into a handler on `App`, so it sits beside those rather than
    /// beside the enum.
    fn modal_key(&mut self, key: KeyEvent) -> Result<()> {
        match self.modal {
            None => Ok(()),
            Some(Modal::Confirm { action, .. }) => self.confirm_key(key, action),
            Some(Modal::Txn(_)) => self.form_key(key, App::commit_txn_form),
            Some(Modal::Transfer(_)) => self.form_key(key, App::commit_transfer_form),
            Some(Modal::Allocation(_)) => self.form_key(key, App::commit_allocation),
            Some(Modal::Goal(_)) => self.form_key(key, App::commit_goal),
            Some(Modal::CloseOut(_)) => self.form_key(key, App::commit_close_out),
            Some(Modal::GoalTransfer(_)) => self.form_key(key, App::commit_goal_transfer),
            Some(Modal::Worksheet(_)) => self.worksheet_key(key),
            Some(Modal::Picker(_)) => self.picker_key(key),
            Some(Modal::Destination(_)) => self.destination_key(key),
            Some(Modal::Link(_)) => self.link_key(key),
            Some(Modal::FundSource(_)) => self.fund_source_key(key),
            Some(Modal::Details(..)) => {
                if key.code == KeyCode::Esc {
                    self.close_modal();
                }
                Ok(())
            }
            // One modal over two screens, so which handler answers it is a
            // question about what is being edited rather than about the
            // modal, and the arm asks `ValueTarget` instead of `Modal`.
            Some(Modal::Value(target, _)) => self.form_key(
                key,
                match target {
                    ValueTarget::Planning(_) => App::commit_value,
                    ValueTarget::NewSplitProfile => App::commit_new_split_profile,
                    ValueTarget::Reconcile(_) => App::commit_reconcile,
                    ValueTarget::InvestmentAmount => App::commit_investment_amount,
                },
            ),
            Some(Modal::Bill(_)) => self.form_key(key, App::commit_bill),
            Some(Modal::Split(_)) => self.form_key(key, App::commit_split),
            Some(Modal::RecurringTxn(_)) => self.form_key(key, App::commit_recurring_txn),
            Some(Modal::ExtendRecurringTxns(_)) => {
                self.form_key(key, App::commit_extend_recurring_txns)
            }
            Some(Modal::RecurringGoalEntry(_)) => self.form_key(key, App::commit_recurring_goal),
            Some(Modal::Account(_)) => self.form_key(key, App::commit_account),
            Some(Modal::Holding(_)) => self.form_key(key, App::commit_holding_form),
            Some(Modal::Retirement(_)) => self.form_key(key, App::commit_retirement_form),
            Some(Modal::ChartWindow(_)) => self.form_key(key, App::commit_chart_window),
            // Four modes over one modal, so the dispatch is one arm with three
            // guards rather than four variants: `Esc` then peels one layer at
            // a time with no flag on `App` saying what to return to.
            Some(Modal::History(ref history))
                if matches!(history.mode(), HistoryMode::Editing(_)) =>
            {
                self.history_edit_key(key)
            }
            Some(Modal::History(ref history))
                if matches!(history.mode(), HistoryMode::EditingGoal { .. }) =>
            {
                self.history_goal_key(key)
            }
            Some(Modal::History(ref history))
                if matches!(history.mode(), HistoryMode::Confirming { .. }) =>
            {
                self.history_confirm_key(key)
            }
            Some(Modal::History(_)) => self.history_key(key),
            Some(Modal::PlanTransfers(_)) => {
                match key.code {
                    KeyCode::Esc => {
                        self.close_modal();
                        self.status = "cancelled".to_string();
                    }
                    KeyCode::Enter => self.commit_plan_transfers()?,
                    KeyCode::Left => {
                        if let Some(Modal::PlanTransfers(c)) = &mut self.modal {
                            c.step_date(week_step(key, Step::PREVIOUS_WEEK, Step::PREVIOUS));
                        }
                    }
                    KeyCode::Right => {
                        if let Some(Modal::PlanTransfers(c)) = &mut self.modal {
                            c.step_date(week_step(key, Step::NEXT_WEEK, Step::NEXT));
                        }
                    }
                    // The date is a text field, and the editing keys reach it
                    // here as they do in every form -- `[`/`]` included, which
                    // this dialog can take unconditionally because the date is
                    // the only thing in it.
                    _ => {
                        if let Some(Modal::PlanTransfers(confirm)) = &mut self.modal {
                            match month_step(key) {
                                Some(step) => confirm.step_date(step),
                                None => {
                                    confirm.edit(key);
                                }
                            }
                        }
                    }
                }
                Ok(())
            }
        }
    }

    /// `↑`/`↓` select and `Enter` or `Tab` accepts, but only while the popup
    /// has rows on screen — otherwise `Tab` moves fields and `Enter` commits.
    ///
    /// Gated on what the last draw fitted, not on the list being non-empty: a
    /// popup clipped off the bottom of a short terminal must not capture the
    /// `Enter` its form's title bar advertises as "save".
    ///
    /// Returns whether the key was consumed by the popup.
    fn popup_key(&mut self, key: KeyEvent) -> bool {
        if self.popup.visible() == 0 {
            return false;
        }
        match key.code {
            KeyCode::Up => self.popup.previous(),
            KeyCode::Down => self.popup.next(),
            KeyCode::Enter | KeyCode::Tab => {
                if let (Some(fields), Some(hit)) = (
                    self.modal.as_mut().and_then(Modal::fields_mut),
                    self.popup.selected(),
                ) {
                    fields.apply_suggestion(hit);
                }
                self.popup.clear();
            }
            _ => return false,
        }
        true
    }

    /// Every field form's keys. `commit` is what `Enter` runs, which is the
    /// only part that differs between them.
    ///
    /// `Esc` with the popup up dismisses the popup and keeps the form;
    /// otherwise it reaches the modal below and discards everything typed.
    /// Gated on `visible` rather than `is_open` for the same reason
    /// `popup_key` is: a popup whose rows were all clipped away captures no
    /// keys, so `Esc` must still close the modal there.
    fn form_key(&mut self, key: KeyEvent, commit: fn(&mut App) -> Result<()>) -> Result<()> {
        if self.popup.visible() > 0 && key.code == KeyCode::Esc {
            self.popup.clear();
            return Ok(());
        }
        if key.code == KeyCode::Esc {
            self.close_modal();
            return Ok(());
        }
        if self.popup_key(key) {
            return Ok(());
        }
        if key.code == KeyCode::Enter {
            return commit(self);
        }
        let Some(fields) = self.modal.as_mut().and_then(Modal::fields_mut) else {
            return Ok(());
        };
        // Shift is the same nudge with a bigger step, on the key that already
        // means "move this", rather than a second key for one action. A
        // selector has no week to move and takes the direction alone, which is
        // `Step`'s to decide rather than this handler's.
        let week = key.modifiers.contains(KeyModifiers::SHIFT);
        let mut edited = false;
        match key.code {
            KeyCode::Tab => fields.next_field(),
            KeyCode::BackTab => fields.previous_field(),
            KeyCode::Left => fields.choice(if week {
                Step::PREVIOUS_WEEK
            } else {
                Step::PREVIOUS
            }),
            KeyCode::Right => fields.choice(if week { Step::NEXT_WEEK } else { Step::NEXT }),
            // Everything a text field answers -- the character itself, and
            // the `Ctrl` editing keys -- in one place, so a suggestion is
            // re-asked for on the presses that changed the text and no other.
            //
            // `[`/`]` come through here rather than as arms of their own,
            // because whether they are a key at all is the form's answer: a
            // date under the caret steps a month, and every other field takes
            // the bracket as the character it is.
            _ => {
                if !month_step(key).is_some_and(|step| fields.step_month(step)) {
                    edited = fields.edit(key) == Edit::Changed;
                }
            }
        }
        if edited {
            self.refresh_suggestions()?;
        } else if key.code == KeyCode::Tab || key.code == KeyCode::BackTab {
            self.popup.clear();
        }
        Ok(())
    }
}

impl jluszcz_finance_utils::tui::app::App for App {
    fn should_quit(&self) -> bool {
        self.quit
    }

    /// A failed write renders in the status line and the app keeps running:
    /// losing an hour of navigation because a date did not parse is not
    /// acceptable.
    fn on_key(&mut self, key: KeyEvent) {
        self.status.clear();
        if let Err(err) = self.dispatch(key) {
            self.status = format!("{err:#}");
        }
        self.start_status_clock();
    }

    /// Type a paste into whatever holds a caret, and drop it anywhere else: a
    /// screen reads a character as a command, and a pasted `$1,000.00` would
    /// switch screens on its digits.
    ///
    /// The worksheet's two digit focuses read every other character as an
    /// operator -- `-` clears the selection, `s` spreads the pot, and the `/`
    /// in a pasted `10/28` divides by the `2` after it -- so there the paste
    /// is cut to its digits, which is all those focuses ever type. The paste
    /// is one action rather than a run of presses: the status is cleared once,
    /// and the first refusal stops it and stays on screen rather than being
    /// wiped by the next character.
    fn on_paste(&mut self, text: String) {
        if self.help.is_some() || !self.topic().takes_editing_keys() {
            return;
        }
        let digits_only = matches!(
            &self.modal,
            Some(Modal::Worksheet(sheet))
                if !sheet.is_searching() && sheet.focus() != super::worksheet::Focus::Date
        );
        self.status.clear();
        for key in jluszcz_finance_utils::tui::app::paste_keys(&text) {
            if digits_only && !matches!(key.code, KeyCode::Char(c) if c.is_ascii_digit()) {
                continue;
            }
            if let Err(err) = self.dispatch(key) {
                self.status = format!("{err:#}");
                break;
            }
        }
        self.start_status_clock();
    }

    /// Run that work, and report it the way a key press reports its own.
    ///
    /// Called by the event loop immediately after the draw, which is the
    /// whole point -- see [`Deferred`] for what the one frame between the
    /// keystroke and the work buys. The status clock restarts here rather
    /// than running from the announcement: the fetch can block for half a
    /// minute, and a result inheriting a clock started before it would expire
    /// on the frame it appeared in.
    fn run_deferred(&mut self) -> bool {
        let Some(work) = self.deferred.take() else {
            return false;
        };
        let result = match work {
            Deferred::RefreshMixes(tickers) => self.refresh_mixes(&tickers),
        };
        if let Err(err) = result {
            self.status = format!("{err:#}");
        }
        self.start_status_clock();
        true
    }

    /// Drop a status message that has outlived [`STATUS_TTL`], and say
    /// whether one was dropped.
    ///
    /// Called by the event loop rather than by `footer`, which only reads:
    /// the message is gone from the app, not merely hidden, so the next thing
    /// to consult `status` sees what the footer shows. A key press clears it
    /// sooner -- this is only what happens when none arrives.
    ///
    /// The answer is what the loop redraws on: an expiry is the one thing
    /// that changes the footer with no event behind it, so a loop that drew
    /// only on events would leave a faded message on screen until the next
    /// keystroke.
    fn expire_status(&mut self) -> bool {
        self.expire_status_at(Instant::now())
    }

    fn render(&mut self, frame: &mut Frame) {
        let [tab_area, body, footer] = chrome::layout(frame.area());
        chrome::render_tabs(
            frame,
            tab_area,
            Screen::ALL.map(Screen::tab_label),
            self.screen as usize,
        );

        match self.screen {
            Screen::Overview => {
                overview::render(frame, body, &self.overview, self.scrubbed_days() != 0)
            }
            // The viewport comes back out of the draw -- its height, so
            // `PageUp` and `PageDown` move by a screenful, and the row it
            // started at, so the next draw carries on from where this one left
            // the list. The autocomplete popup's drawn-row count comes back
            // the same way below.
            Screen::Cash | Screen::Credit => {
                let viewport = ledger_screen::render(frame, body, self.ledger(), self.today);
                self.ledger_mut().record_viewport(viewport);
            }
            Screen::Savings => {
                let viewport = savings_screen::render(frame, body, &self.savings);
                self.savings.record_viewport(viewport);
            }
            Screen::Planning => {
                let viewport = planning_screen::render(frame, body, &self.planning);
                self.planning.record_viewport(viewport);
            }
            Screen::Funds => {
                let viewport = fund_screen::render(frame, body, &self.funds);
                self.funds.record_viewport(viewport);
            }
            Screen::RecurringTxns => {
                let viewport = recurring_txn_screen::render(frame, body, &self.recurring_txn);
                self.recurring_txn.record_viewport(viewport);
            }
            Screen::RecurringGoals => {
                let viewport = recurring_goal_screen::render(frame, body, &self.recurring_goal);
                self.recurring_goal.record_viewport(viewport);
            }
            Screen::Accounts => {
                let viewport = accounts_screen::render(frame, body, &self.accounts);
                self.accounts.record_viewport(viewport);
            }
            Screen::Retirement => retirement_screen::render(
                frame,
                body,
                &self.retirement,
                &self.history,
                self.chart_window,
                self.retirement_view,
                self.retirement_target,
            ),
        }

        chrome::render_footer(frame, footer, self.footer(), &self.footer_chrome());

        // Runs before the next key is read, which is what keeps the popup's
        // cursor off a row this draw clipped away.
        let drawn = modal::render(frame, &mut self.modal, &self.popup);
        self.popup.set_visible(drawn);

        // Last, so the panel is above the modal rather than under it. The
        // extent comes back out of the draw for the same reason the worksheet's
        // page height does: only the draw knows how many rows a wrap produced.
        if let Some(help) = &mut self.help {
            let (lines, page) = help::render(frame, help);
            help.set_extent(lines, page);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::{self, account, goal, holding, recurring_goal, recurring_txn};
    use crate::money::Cents;
    #[cfg(feature = "demo")]
    use crate::plan_line::Line;
    use crate::test_support::{day, walk_until};
    use crate::tui::app::test_support::*;
    use crate::tui::cursor::Scroll;
    #[cfg(feature = "demo")]
    use crate::tui::goal_form::GoalTransferField;
    use crate::tui::help::{self, Topic};
    #[cfg(feature = "demo")]
    use crate::tui::history::Mode;
    use crate::tui::ledger_form::TxnField;
    #[cfg(feature = "demo")]
    use crate::tui::modal::ValueTarget;
    use crate::tui::modal::{Confirm, Modal};
    #[cfg(feature = "demo")]
    use crate::tui::planning::{Editable, Target};
    use crate::tui::search::Search;
    use crate::tui::{MIN_WIDTH, worksheet as worksheet_screen};
    use jluszcz_finance_utils::tui::app::App as _;
    use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    use std::time::Instant;

    /// The character the footer draws its caret on, which is the `/` box's.
    fn footer_caret(app: &App) -> String {
        use ratatui::style::Modifier;

        app.footer()
            .spans
            .iter()
            .filter(|s| s.style.add_modifier.contains(Modifier::REVERSED))
            .map(|s| s.content.as_ref())
            .collect()
    }

    /// The footer is the screen's keys, and a message borrows it rather than
    /// owning it: once it has been up long enough to read, the keys come
    /// back without the owner having to press anything to dismiss it.
    #[test]
    fn a_status_message_gives_the_footer_back_once_it_has_outlived_its_ttl() {
        let mut app = app();
        press(&mut app, KeyCode::Char('4'));
        press(&mut app, KeyCode::Char('U'));
        let keys = Topic::Savings.footer();
        assert_ne!(footer(&app), keys);

        app.expire_status_at(Instant::now() + STATUS_TTL);

        assert_eq!(app.status, "");
        assert_eq!(footer(&app), keys);
    }

    #[test]
    fn a_status_message_holds_the_footer_until_its_ttl_is_up() {
        let mut app = app();
        press(&mut app, KeyCode::Char('4'));
        press(&mut app, KeyCode::Char('U'));

        app.expire_status_at(Instant::now());

        assert!(app.status.contains("nothing to undo"), "{}", app.status);
    }

    /// The event loop redraws on this answer and on nothing else the clock
    /// can offer, so an expiry that reported nothing would leave a faded
    /// message on the footer until the next keystroke -- and an idle app
    /// reporting one every tick would be the unconditional draw back again.
    #[test]
    fn only_the_tick_that_drops_a_message_reports_a_change() {
        let mut app = app();
        press(&mut app, KeyCode::Char('4'));
        press(&mut app, KeyCode::Char('U'));

        assert!(!app.expire_status_at(Instant::now()), "not up yet");
        assert!(
            app.expire_status_at(Instant::now() + STATUS_TTL),
            "the message was dropped"
        );
        assert!(
            !app.expire_status_at(Instant::now() + STATUS_TTL),
            "nothing left to drop"
        );
    }

    /// A form's refusal is the only account of why it stayed open -- the
    /// modal does not repeat it -- so it holds the footer for as long as the
    /// question does.
    #[test]
    fn a_message_under_an_open_modal_does_not_fade() {
        let mut app = app();
        press(&mut app, KeyCode::Char('4'));
        press(&mut app, KeyCode::Char('p'));
        type_str(&mut app, "/0");
        press(&mut app, KeyCode::Enter);
        assert!(app.modal.is_some(), "the form must stay open");

        app.expire_status_at(Instant::now() + STATUS_TTL * 10);

        assert!(app.status.contains("divide by 0"), "{}", app.status);
    }

    /// The clock starts on the message, not on the key: a key that says
    /// nothing must not leave the previous message's deadline behind for the
    /// next expiry to act on.
    #[test]
    fn a_key_that_says_nothing_leaves_no_deadline_behind() {
        let mut app = app();
        press(&mut app, KeyCode::Char('4'));
        press(&mut app, KeyCode::Char('U'));
        press(&mut app, KeyCode::Char('1'));

        assert_eq!(app.status, "");
        assert!(app.status_until.is_none());
    }

    /// A week per press, both ways, and the drift the footer reports counts
    /// in days rather than presses.
    #[test]
    fn shift_and_an_arrow_scrub_the_overview_a_week_at_a_time() {
        let mut app = app();
        let baseline = app.dates.adhoc;

        shift_press(&mut app, KeyCode::Right);
        assert_eq!(app.adhoc, baseline + chrono::Duration::days(7));
        assert_eq!(app.scrubbed_days(), 7);

        shift_press(&mut app, KeyCode::Left);
        assert_eq!(app.adhoc, baseline);
        assert_eq!(app.scrubbed_days(), 0);

        shift_press(&mut app, KeyCode::Left);
        assert_eq!(app.adhoc, baseline - chrono::Duration::days(7));
        assert_eq!(app.scrubbed_days(), -7);
    }

    /// The unmodified arrow is untouched: one is a nudge and the other a
    /// bigger nudge, and they compose because both move the same date.
    #[test]
    fn a_plain_arrow_still_scrubs_a_single_day() {
        let mut app = app();
        let baseline = app.dates.adhoc;

        press(&mut app, KeyCode::Right);
        shift_press(&mut app, KeyCode::Right);
        assert_eq!(app.adhoc, baseline + chrono::Duration::days(8));
        assert_eq!(app.scrubbed_days(), 8);
    }

    /// Month-End is derived from the ad-hoc date, so a scrub that carries the
    /// eve into September carries the column with it. Left on today's month it
    /// would name 9/1 -- a third column quoting an earlier date than the second.
    #[test]
    fn scrubbing_the_eve_past_a_month_boundary_moves_month_end_too() {
        let mut app = app();
        assert_eq!(app.overview.dates.month_end, day(2026, 9, 1));

        shift_press(&mut app, KeyCode::Right);
        shift_press(&mut app, KeyCode::Right);
        shift_press(&mut app, KeyCode::Right);

        assert_eq!(app.adhoc, day(2026, 9, 5));
        assert_eq!(app.overview.dates.month_end, day(2026, 10, 1));
    }

    /// The week scrub is the day scrub with a bigger step, so it reaches
    /// Planning the same way: `Excess (Actual)` is the checking balance at
    /// this date, and a screen quoting a different day than the column the
    /// owner just moved is the failure the shared `App::adhoc` prevents.
    #[test]
    fn a_week_scrub_moves_the_date_planning_quotes_too() {
        let mut app = planning_app_with_a_row_after_today();
        let before = app.planning.excess_actual();

        // One press clears the 18th, where the fixture's Rent lands.
        shift_press(&mut app, KeyCode::Right);
        assert_eq!(app.adhoc, day(2026, 8, 22));

        assert_eq!(app.planning.excess_actual(), before - Cents(1_000_000));
    }

    /// The scrub is view state and always was; with `ADHOC_DATE` retired
    /// there is nothing left for `Enter` to save.
    #[test]
    fn scrubbing_moves_only_the_view_and_enter_saves_nothing() {
        let mut app = app();
        press(&mut app, KeyCode::Right);
        press(&mut app, KeyCode::Right);
        assert_eq!(app.scrubbed_days(), 2);
        assert_eq!(app.adhoc, app.dates.adhoc + chrono::Duration::days(2));

        press(&mut app, KeyCode::Enter);

        assert_eq!(app.scrubbed_days(), 2, "Enter must not reset the scrub");
        assert_eq!(app.status, "");
    }

    /// Scrubbing back onto the baseline is still a press that did something,
    /// and `scrubbed +0d` is a drift that is not one. Saying where the date
    /// landed is what an arrow that undoes a scrub has to report.
    #[test]
    fn scrubbing_back_onto_the_baseline_says_where_the_date_landed() {
        let mut app = app();

        shift_press(&mut app, KeyCode::Right);
        shift_press(&mut app, KeyCode::Left);

        assert_eq!(app.scrubbed_days(), 0);
        assert_eq!(app.status, "back to Paycheck-Eve");
    }

    /// The drift reports the press that moved the date; it is not a property
    /// of the screen. So it borrows the footer the way every other message
    /// does and hands the Overview's keys back on its own -- a scrub left
    /// standing must not cost the keys for as long as it stands. What says
    /// the view is still off the baseline is the `*` on the column header,
    /// which is drawn from the scrub itself rather than from the message.
    #[test]
    fn the_scrub_drift_gives_the_footer_back_once_it_has_outlived_its_ttl() {
        let mut app = app();
        let keys = Topic::Overview.footer();

        shift_press(&mut app, KeyCode::Right);
        assert_eq!(footer(&app), "scrubbed +7d");

        app.expire_status_at(Instant::now() + STATUS_TTL);

        assert_eq!(footer(&app), keys);
        assert_eq!(app.scrubbed_days(), 7, "the message faded, not the scrub");
    }

    /// `Esc` backs out of the scrub whatever its size, rather than making the
    /// owner count arrows back. Far enough to carry Month-End into the next
    /// month and Planning past the fixture's Rent, so every column and screen
    /// the scrub moved has to come back with it.
    #[test]
    fn esc_puts_a_scrubbed_overview_back_on_paycheck_eve() {
        let mut app = planning_app_with_a_row_after_today();
        let before = app.planning.excess_actual();
        let dates = app.overview.dates;
        for _ in 0..3 {
            shift_press(&mut app, KeyCode::Right);
        }
        press(&mut app, KeyCode::Right);
        assert_eq!(app.scrubbed_days(), 22);
        assert_ne!(app.overview.dates.month_end, dates.month_end);
        assert_ne!(app.planning.excess_actual(), before);

        press(&mut app, KeyCode::Esc);

        assert_eq!(app.scrubbed_days(), 0);
        assert_eq!(app.overview.dates, dates);
        assert_eq!(app.planning.excess_actual(), before);
        assert_eq!(app.status, "back to Paycheck-Eve");
    }

    /// With nothing scrubbed there is nothing to report: the date did not move.
    #[test]
    fn esc_on_an_unscrubbed_overview_says_nothing() {
        let mut app = app();

        press(&mut app, KeyCode::Esc);

        assert_eq!(app.scrubbed_days(), 0);
        assert_eq!(app.status, "");
    }

    /// The derived date is the baseline the marker and the counter compare
    /// against, so an unscrubbed Overview reports no drift.
    #[test]
    fn an_unscrubbed_overview_shows_no_drift_against_the_derived_date() {
        let app = app();
        assert_eq!(app.scrubbed_days(), 0);
    }

    /// The tab that goes first when the bar overflows is the last one — so a
    /// longer label loses navigation rather than looking cramped. Asserting
    /// the last tab is fully drawn is what keeps that from happening quietly.
    #[test]
    fn every_tab_fits_the_minimum_width() {
        use jluszcz_finance_utils::tui::testing::draw_buffer;

        let mut app = app();
        let buffer = draw_buffer(MIN_WIDTH, 24, |frame| app.render(frame));

        let bar: String = (0..MIN_WIDTH).map(|x| buffer[(x, 0)].symbol()).collect();
        for tab in Screen::ALL.map(Screen::tab_label) {
            assert!(bar.contains(tab), "{tab:?} is cut off: {bar:?}");
        }
    }

    /// The bar highlights the current tab by `self.screen as usize`, so a
    /// screen out of discriminant order in `ALL` would draw one label and
    /// underline another. The match is exhaustive, so a tenth screen stops
    /// this compiling until it is listed and counted here too.
    #[test]
    fn every_screen_is_listed_in_discriminant_order() {
        for (i, screen) in Screen::ALL.into_iter().enumerate() {
            match screen {
                Screen::Overview
                | Screen::Cash
                | Screen::Credit
                | Screen::Savings
                | Screen::Planning
                | Screen::Funds
                | Screen::RecurringGoals
                | Screen::RecurringTxns
                | Screen::Accounts
                | Screen::Retirement => {}
            }
            assert_eq!(screen as usize, i, "{screen:?} is out of order in ALL");
        }
        assert_eq!(Screen::ALL.len(), 10);
    }

    /// The net under the whole application: every screen, drawn in a demo,
    /// with none of the fixture's own figures anywhere in the buffer. A new
    /// screen, or a new `format!` that formats a `Cents` itself instead of
    /// asking `tui::demo`, fails here rather than on a shared terminal.
    ///
    /// The fixture is the one with rows on every list, because an absence
    /// check over an empty table passes for free: `app()` has no recurring
    /// goals and no recurring transactions, which left two of the nine
    /// screens drawing nothing to catch. What holds that shut is the guard
    /// beside it, and it is asked of the **real** draw: a screen must be
    /// shown to have drawn one of these figures before being asked not to draw
    /// it scrambled. Asking it of the scrambled draw instead -- that the two
    /// differ -- says nothing, because every screen also masks the names on
    /// it, so the two would differ on a screen whose figures had stopped being
    /// masked entirely. Accounts is the one screen exempt: it draws a name, a
    /// band and a position and no figure at all.
    #[cfg(feature = "demo")]
    #[test]
    fn a_demo_leaves_no_figure_on_any_screen() {
        // A row's text is built once, when the screen loads, not redrawn per
        // frame -- so the two apps below have to load every screen under
        // their own demo state rather than sharing one app and flipping the
        // salt between draws of it.
        crate::demo::install(false);
        let mut real_app = app_with_two_rows_on_every_list();
        let reals: Vec<String> = "12345678v90"
            .chars()
            .map(|screen| {
                press(&mut real_app, KeyCode::Char(screen));
                drawn(&mut real_app)
            })
            .collect();

        crate::demo::install_with_salt(7);
        let mut app = app_with_two_rows_on_every_list();
        for (screen, real) in "12345678v90".chars().zip(reals) {
            press(&mut app, KeyCode::Char(screen));
            let scrambled = drawn(&mut app);
            for figure in DEMO_FIXTURE_FIGURES {
                assert!(
                    !draws_figure(&scrambled, figure),
                    "{figure} survived on screen {screen}:\n{scrambled}"
                );
            }
            assert!(
                screen == '0' || DEMO_FIXTURE_FIGURES.iter().any(|f| draws_figure(&real, f)),
                "screen {screen} drew none of the fixture's figures, so the check above passed for free:\n{real}"
            );
        }
    }

    /// Whether `figure` is drawn as an amount -- anywhere but directly before
    /// a `%`. A share is a shape rather than a sum and the mask leaves it be,
    /// so a fixture figure that happens to spell a share -- `100.00` beside
    /// the one retirement account's `100.00%` -- is not a leak.
    #[cfg(feature = "demo")]
    fn draws_figure(drawn: &str, figure: &str) -> bool {
        drawn
            .match_indices(figure)
            .any(|(at, _)| !drawn[at + figure.len()..].starts_with('%'))
    }

    /// Every figure `app_with_two_rows_on_every_list` puts in the database, as
    /// the screens would print it unscrambled. One list rather than one per
    /// sweep, so a row added to that fixture is covered by both.
    #[cfg(feature = "demo")]
    const DEMO_FIXTURE_FIGURES: [&str; 13] = [
        "1,000", "1,200", "14.99", "25.99", "15,000", "10,000", "100.00", "128", "9,000",
        // Screen 8 at 37: $13,000 saved, and 11% of it asked for tax-free.
        "13,000", "1,430",
        // Its plan: living costs, and a year's total with $12,000 of mortgage
        // and $6,000 of healthcare.
        "50,000", "68,000",
    ];

    /// Every name and description `app_with_two_rows_on_every_list` puts in the
    /// database, as an ordinary run would print it.
    ///
    /// `Paycheck` and `Transfer` are deliberately absent: each is also one of
    /// the app's own words -- a Planning row, a form title -- so an absence
    /// check on either would fail on vocabulary rather than on a leak.
    #[cfg(feature = "demo")]
    const DEMO_FIXTURE_NAMES: [&str; 18] = [
        "Everyday",
        "Rainy Day",
        "Card One",
        "Card Two",
        "CHK",
        "SAV",
        "CC1",
        "CC2",
        "Whole Foods",
        "Rent",
        "Movies",
        "Batteries",
        "Vacation 2027",
        "Couch",
        "Utilities",
        "Gym",
        "Holdings",
        "USM",
    ];

    /// The net for names, and the Accounts screen is in it: it draws no figure
    /// at all, which is exactly why the figure sweep exempts it and this one
    /// must not.
    ///
    /// A fixed salt rather than a drawn one, so a failure is reproducible and a
    /// pseudonym cannot collide its way to a pass on one run in a thousand.
    #[cfg(feature = "demo")]
    #[test]
    fn a_demo_leaves_no_name_on_any_screen() {
        crate::demo::install_with_salt(7);
        let mut app = app_with_two_rows_on_every_list();
        for screen in "12345678v90".chars() {
            press(&mut app, KeyCode::Char(screen));
            let drawn = drawn(&mut app);
            for name in DEMO_FIXTURE_NAMES {
                assert!(
                    !drawn.contains(name),
                    "{name} survived on screen {screen}:\n{drawn}"
                );
            }
        }
    }

    /// The other half of the sweep above: an absence check passes for free over
    /// a screen that drew nothing, so every screen must be shown to have drawn
    /// a pseudonym for an account it holds.
    ///
    /// Screen 6, Recurring Goals, is not in the sweep: a recurring goal has no
    /// account column at all, so no account name, real or masked, is ever on
    /// that screen -- an absence check there would pass on the strength of a
    /// screen that never had anything to hide. And the set checked against is
    /// every one of the fixture's four cash/credit accounts, in the name a
    /// screen names it under and the code one names it under -- Credit never
    /// draws the checking account and Savings never draws either card, so a
    /// check pinned to one account would fail on a screen that is masking
    /// correctly, and Recurring Transactions draws a code where the rest draw
    /// a name.
    #[cfg(feature = "demo")]
    #[test]
    fn every_screen_draws_the_pseudonym_of_an_account_it_holds() {
        crate::demo::install_with_salt(7);
        let mut app = app_with_two_rows_on_every_list();
        let pseudonyms: Vec<String> = [
            "Everyday",
            "Rainy Day",
            "Card One",
            "Card Two",
            "CHK",
            "SAV",
            "CC1",
            "CC2",
        ]
        .into_iter()
        .map(|name| crate::demo::text(name).to_string())
        .collect();
        for screen in "123490".chars() {
            press(&mut app, KeyCode::Char(screen));
            let drawn = drawn(&mut app);
            assert!(
                pseudonyms.iter().any(|p| drawn.contains(p)),
                "screen {screen} named no account, so the sweep passed for free:\n{drawn}"
            );
        }
    }

    /// A write reports what it wrote on the status line, which sits in the
    /// footer of whatever screen is open -- both the amount and the
    /// description it landed under.
    #[cfg(feature = "demo")]
    #[test]
    fn a_demo_scrambles_the_amount_a_written_row_reports() {
        crate::demo::install_with_salt(7);
        let mut app = app();
        press(&mut app, KeyCode::Char('2'));
        press(&mut app, KeyCode::Char('a'));
        focus(&mut app, TxnField::Amount);
        type_str(&mut app, "76.54");
        focus(&mut app, TxnField::Description);
        type_str(&mut app, "Hardware");
        press(&mut app, KeyCode::Enter);

        assert!(!app.status.contains("76.54"), "{}", app.status);
        assert!(
            app.status.contains(&crate::demo::figure(Cents(7_654))),
            "{}",
            app.status
        );
        assert!(!app.status.contains("Hardware"), "{}", app.status);
        assert!(
            app.status
                .contains(&crate::demo::text("Hardware").to_string()),
            "{}",
            app.status
        );
    }

    /// The transfer form's write reports through the same seam
    /// `commit_txn_form`'s does: a transfer's description lands in the same
    /// `txn.description` column as an ordinary row's, and it is owner-typed
    /// rather than fixed to the `Transfer` prefill.
    #[cfg(feature = "demo")]
    #[test]
    fn a_demo_scrambles_a_transfers_own_description_on_the_status_line() {
        crate::demo::install_with_salt(7);
        let mut app = app();
        press(&mut app, KeyCode::Char('2'));
        press(&mut app, KeyCode::Char('t'));
        press(&mut app, KeyCode::Tab);
        press(&mut app, KeyCode::Tab);
        press(&mut app, KeyCode::Right);
        press(&mut app, KeyCode::Tab);
        ctrl_press(&mut app, 'a');
        ctrl_press(&mut app, 'k');
        type_str(&mut app, "Nest Egg");
        press(&mut app, KeyCode::Tab);
        type_str(&mut app, "50");
        press(&mut app, KeyCode::Enter);

        assert!(!app.status.contains("Nest Egg"), "{}", app.status);
        assert!(
            app.status
                .contains(&crate::demo::text("Nest Egg").to_string()),
            "{}",
            app.status
        );
    }

    /// A confirmation names the row it is about to delete, and what makes a
    /// ledger row recognisable is its amount. The modal is drawn over the
    /// screen, so a figure that survives here survives in the middle of the
    /// terminal.
    ///
    /// A fixed salt rather than a drawn one, for the reason the name sweeps
    /// use one: a scrambled figure can land on `200.00` by chance, and a test
    /// whose answer changes run to run is one nobody can reproduce.
    #[cfg(feature = "demo")]
    #[test]
    fn a_demo_leaves_no_figure_on_a_delete_confirmation() {
        crate::demo::install_with_salt(7);
        let mut app = app();
        press(&mut app, KeyCode::Char('2'));
        press(&mut app, KeyCode::Char('d'));

        let drawn = drawn(&mut app);
        assert!(drawn.contains("Delete"), "no confirmation opened:\n{drawn}");
        // Every ledger row behind the modal is scrambled already, so the only
        // thing that can put this figure on screen is the label itself.
        assert!(!drawn.contains("200.00"), "the amount survived:\n{drawn}");
        assert!(drawn.contains("2026-08-12"), "the date must stay:\n{drawn}");
    }

    /// The database a swept modal opens over, and the owner's words and
    /// figures in it.
    #[cfg(feature = "demo")]
    #[derive(Copy, Clone)]
    enum DemoFixture {
        /// `planning_app`: the bills, the splits and the goals behind the
        /// waterfall, and no recurring goal or holding.
        Planning,
        /// `ambiguous_app`: the same, with a plan whose transfers do not
        /// resolve.
        Unresolved,
        /// `app_with_two_rows_on_every_list`: the catalog, the holdings and
        /// the salary `planning_app` has none of.
        EveryList,
    }

    #[cfg(feature = "demo")]
    impl DemoFixture {
        fn app(self) -> App {
            match self {
                DemoFixture::Planning => planning_app(),
                DemoFixture::Unresolved => ambiguous_app(),
                DemoFixture::EveryList => app_with_two_rows_on_every_list(),
            }
        }

        /// The names no draw over this fixture may show, on the modal or on
        /// the screen behind it.
        ///
        /// `Mortgage` and `HOA` are absent from `planning_app`'s: screen 5
        /// draws the app's own heading `Mortgage + HOA` (`src/plan_rows.rs`, a
        /// literal, never masked) behind the modal, so an absence check on
        /// either would fail on vocabulary rather than on a leak -- the same
        /// reason `Paycheck` and `Transfer` are absent from
        /// `DEMO_FIXTURE_NAMES`. `Housing` and `Mom & Dad` are goals in the
        /// fixture too, and are absent because each is also in a Planning
        /// line's own word -- `Current Housing` and `Mom & Dad`
        /// (`plan_line::Names`). `Roth IRA` has no such collision: the gate's
        /// own word is the shorter `Gate::Roth.label()`, `"Roth"`. A modal
        /// drawing one of the absent names has it checked by its own
        /// [`DemoModal::names`] instead.
        fn names(self) -> &'static [&'static str] {
            match self {
                DemoFixture::Planning | DemoFixture::Unresolved => &[
                    "Everyday",
                    "Rainy Day",
                    "Brokerage",
                    "Coworking",
                    "Bill Payments",
                    "Roth IRA",
                    "Home Down Payment",
                    "Emergency Savings",
                    "Dropbox",
                ],
                DemoFixture::EveryList => &DEMO_FIXTURE_NAMES,
            }
        }

        fn figures(self) -> &'static [&'static str] {
            match self {
                DemoFixture::Planning | DemoFixture::Unresolved => {
                    &["1,200", "300.00", "1,000", "50,000", "5,000"]
                }
                DemoFixture::EveryList => &DEMO_FIXTURE_FIGURES,
            }
        }
    }

    /// One modal the demo sweeps open, and what of the owner's it draws.
    #[cfg(feature = "demo")]
    struct DemoModal {
        fixture: DemoFixture,
        screen: char,
        /// What has to happen between reaching the screen and pressing `key`:
        /// usually the cursor walked to a row `key` opens on.
        place: fn(&mut App),
        key: KeyCode,
        /// The [`modal_name`] this opens.
        opens: &'static str,
        /// What an ordinary run draws inside the modal's own border, and a
        /// demo must not. Empty where the modal opens with nothing of the
        /// owner's in it.
        names: &'static [&'static str],
        figures: &'static [&'static str],
        /// Whether `place` scrolled Planning down to the waterfall, whose
        /// `Bill Payments` row is the app's own word and also a goal's name.
        over_the_waterfall: bool,
    }

    #[cfg(feature = "demo")]
    impl DemoModal {
        /// The fixture's names, less `Bill Payments` where Planning's own row
        /// of that name is in view.
        fn frame_names(&self) -> Vec<&'static str> {
            let names = self.fixture.names().iter().copied();
            names
                .filter(|name| !self.over_the_waterfall || *name != "Bill Payments")
                .collect()
        }

        fn frame_figures(&self) -> Vec<&'static str> {
            self.fixture.figures().to_vec()
        }

        fn open(&self) -> App {
            let mut app = self.fixture.app();
            press(&mut app, KeyCode::Char(self.screen));
            (self.place)(&mut app);
            press(&mut app, self.key);
            let opened = app.modal.as_ref().map(modal_name);
            assert_eq!(
                opened,
                Some(self.opens),
                "{:?} on screen {} opened the wrong thing: {}",
                self.key,
                self.screen,
                app.status
            );
            app
        }
    }

    /// Which modal is open, told apart as finely as [`DEMO_MODALS`] lists them.
    ///
    /// Exhaustive, so a new modal does not compile until it is named here --
    /// and a modal named here that can draw a name or a figure owes
    /// [`DEMO_MODALS`] an entry.
    #[cfg(feature = "demo")]
    fn modal_name(modal: &Modal) -> &'static str {
        match modal {
            Modal::Txn(_) => "transaction",
            Modal::Transfer(_) => "transfer",
            Modal::Allocation(_) => "allocation",
            Modal::Goal(_) => "goal",
            Modal::CloseOut(_) => "close out",
            Modal::GoalTransfer(_) => "goal transfer",
            Modal::Worksheet(_) => "worksheet",
            Modal::Picker(_) => "picker",
            Modal::Confirm { action, .. } => action.title(),
            Modal::Value(target, _) => match target {
                ValueTarget::Planning(Target::SplitProfile) => "split profile name",
                ValueTarget::Planning(Target::Gate(_)) => "gate name",
                ValueTarget::Planning(_) => "planning constant",
                ValueTarget::NewSplitProfile => "new split profile",
                ValueTarget::Reconcile(_) => "reconcile",
                ValueTarget::InvestmentAmount => "investment amount",
            },
            Modal::Bill(_) => "bill",
            Modal::Split(_) => "split",
            Modal::RecurringTxn(_) => "recurring transaction",
            Modal::ExtendRecurringTxns(_) => "extend",
            Modal::Destination(_) => "destination",
            Modal::Link(_) => "link",
            Modal::FundSource(_) => "fund source",
            Modal::Details(title, _) => title,
            Modal::RecurringGoalEntry(_) => "recurring goal",
            Modal::PlanTransfers(_) => "payday",
            Modal::Account(_) => "account",
            Modal::History(history) => match history.mode() {
                Mode::List => "goal panel",
                Mode::Editing(_) => "goal panel, editing an allocation",
                Mode::EditingGoal { .. } => "goal panel, editing the goal",
                Mode::Confirming { .. } => "goal panel, deleting an allocation",
            },
            Modal::Holding(_) => "holding",
            Modal::Retirement(_) => "retirement",
            Modal::ChartWindow(_) => "chart window",
        }
    }

    #[cfg(feature = "demo")]
    fn stay(_: &mut App) {}

    #[cfg(feature = "demo")]
    fn onto_a_bill(app: &mut App) {
        select_first_bill(app);
    }

    #[cfg(feature = "demo")]
    fn onto_a_split(app: &mut App) {
        walk_until!(
            matches!(app.planning.selected_target(), Some(Target::Split(_))),
            press(app, KeyCode::Down)
        );
    }

    #[cfg(feature = "demo")]
    fn onto_the_split_heading(app: &mut App) {
        walk_until!(
            app.planning.selected_target() == Some(Target::SplitProfile),
            press(app, KeyCode::Down)
        );
    }

    /// The last profile left cannot be deleted, so `d` needs a second.
    #[cfg(feature = "demo")]
    fn onto_a_second_split_profile(app: &mut App) {
        onto_the_split_heading(app);
        press(app, KeyCode::Char('a'));
        type_str(app, "Lean Year");
        press(app, KeyCode::Enter);
        press(app, KeyCode::Home);
        onto_the_split_heading(app);
    }

    #[cfg(feature = "demo")]
    fn onto_the_goals_floor(app: &mut App) {
        setting::set(&app.db, key::GOALS_FLOOR, Cents::from_dollars(1_200)).unwrap();
        app.reload().unwrap();
        walk_until!(
            app.planning.selected_target() == Some(Target::GoalsFloor),
            press(app, KeyCode::Down)
        );
    }

    #[cfg(feature = "demo")]
    fn onto_an_overhead(app: &mut App) {
        let profile = crate::db::split_profile::active(&app.db).unwrap().id;
        let overhead = Some(Cents::from_dollars(1_200));
        crate::db::split_profile::set_goals_overhead(&app.db, profile, overhead).unwrap();
        app.reload().unwrap();
        walk_until!(
            app.planning.selected_target() == Some(Target::GoalsOverhead),
            press(app, KeyCode::Down)
        );
    }

    #[cfg(feature = "demo")]
    fn onto_a_destination(app: &mut App) {
        walk_until!(
            matches!(
                app.planning.selected_editable(),
                Some(Editable::Destination(_))
            ),
            press(app, KeyCode::Down)
        );
    }

    #[cfg(feature = "demo")]
    fn into_a_gates_goals(app: &mut App) {
        walk_until!(
            matches!(app.planning.selected_target(), Some(Target::Gate(_))),
            press(app, KeyCode::Down)
        );
        press(app, KeyCode::Char('e'));
    }

    /// `r` reconciles the one account a ledger is narrowed to, and a ledger
    /// opens on `All`.
    #[cfg(feature = "demo")]
    fn onto_one_account(app: &mut App) {
        press(app, KeyCode::Tab);
    }

    /// The same, with a target already set for `r` to open on.
    #[cfg(feature = "demo")]
    fn onto_an_account_with_a_target(app: &mut App) {
        onto_one_account(app);
        press(app, KeyCode::Char('r'));
        type_str(app, "1200");
        press(app, KeyCode::Enter);
    }

    /// The cash leg of a card payment out of the Bill Payments goal's
    /// container, whose form also draws the card's leg.
    #[cfg(feature = "demo")]
    fn onto_a_card_payment(app: &mut App) {
        let id = |code, kind| account::by_code(&app.db, code, kind).unwrap().unwrap().id;
        let savings = id("SAV", account::Kind::Cash);
        let card = id("CC1", account::Kind::Credit);
        let bills = goal::list(&app.db, savings).unwrap()[0].id;
        setting::set(&app.db, destination_key(Line::Bills), bills).unwrap();
        let on = day(2026, 8, 14);
        crate::transfer::pay_card(&app.db, savings, card, on, Cents(1_000), "CC1 Payment").unwrap();
        app.reload().unwrap();
        press(app, KeyCode::Home);
        walk_until!(
            app.cash
                .selected()
                .is_some_and(|row| row.description == "CC1 Payment"),
            press(app, KeyCode::Down)
        );
    }

    #[cfg(feature = "demo")]
    fn after_typing_an_investment(app: &mut App) {
        let broker = account::by_code(&app.db, "BRK", account::Kind::Investment)
            .unwrap()
            .unwrap()
            .id;
        setting::set(&app.db, key::INVESTMENT_ACCOUNT, broker).unwrap();
        app.reload().unwrap();
        press(app, KeyCode::Char('i'));
        type_str(app, "1200");
        press(app, KeyCode::Enter);
    }

    /// A history is the rows of the goal under the cursor, and Savings opens
    /// on one that has none -- an empty list draws no figure. `Roth IRA`
    /// carries the fixture's allocation.
    #[cfg(feature = "demo")]
    fn onto_a_funded_goal(app: &mut App) {
        walk_until!(
            app.savings
                .selected()
                .is_some_and(|row| row.name == "Roth IRA"),
            press(app, KeyCode::Down)
        );
    }

    /// A goal carrying a note of its own over an allocation carrying another.
    #[cfg(feature = "demo")]
    fn onto_a_noted_goal(app: &mut App) {
        let savings = account::by_code(&app.db, "SAV", account::Kind::Cash)
            .unwrap()
            .unwrap()
            .id;
        let id = goal::insert(
            &app.db,
            &goal::NewGoal {
                name: "Train Trip".to_string(),
                container_account_id: savings,
                base_cents: Cents::from_dollars(1_000),
                goal_date: None,
                recurring_goal_id: None,
                interest_eligible: true,
                sort: 9,
                taxed: false,
                floating: false,
                note: Some("Window seat".to_string()),
            },
        )
        .unwrap();
        let on = day(2026, 8, 1);
        let note = Some("Found coins");
        goal::insert_allocation(&app.db, id, on, Cents::from_dollars(300), note, None).unwrap();
        app.reload().unwrap();
        walk_until!(
            app.savings.selected().is_some_and(|row| row.goal_id == id),
            press(app, KeyCode::Down)
        );
    }

    #[cfg(feature = "demo")]
    fn into_a_history(app: &mut App) {
        onto_a_funded_goal(app);
        press(app, KeyCode::Enter);
    }

    #[cfg(feature = "demo")]
    fn after_a_goal_transfer(app: &mut App) {
        press(app, KeyCode::Char('t'));
        type_str(app, "128");
        press(app, KeyCode::Enter);
    }

    #[cfg(feature = "demo")]
    fn after_a_transfer_lowering_its_target(app: &mut App) {
        press(app, KeyCode::Char('t'));
        type_str(app, "128");
        walk_until!(
            matches!(&app.modal, Some(Modal::GoalTransfer(f)) if f.focus == GoalTransferField::LowerTarget),
            press(app, KeyCode::Tab)
        );
        press(app, KeyCode::Right);
        press(app, KeyCode::Enter);
    }

    /// `i` divides what the container holds past its goals, which is nothing
    /// until a row lands there.
    #[cfg(feature = "demo")]
    fn after_interest_lands(app: &mut App) {
        let savings = account::by_code(&app.db, "SAV", account::Kind::Cash)
            .unwrap()
            .unwrap()
            .id;
        write(&app.db, savings, day(2026, 8, 15), 1_100_000, "Interest");
        app.reload().unwrap();
    }

    #[cfg(feature = "demo")]
    fn after_closing_a_goal(app: &mut App) {
        press(app, KeyCode::Char('c'));
        press(app, KeyCode::Enter);
    }

    /// Every modal that can draw one of the owner's words or figures.
    ///
    /// One list for both sweeps. Every modal that can draw one of the owner's
    /// words can draw one of the owner's figures beside it, and two lists free
    /// to drift apart are two chances for a modal to be opened by one sweep
    /// and not the other.
    ///
    /// Several of these are not forms, and are here because a modal is a modal
    /// to a viewer: the payday confirmation names the destination account
    /// every transfer lands in and is the last thing drawn before real money
    /// moves, and the pickers and lists are catalogs by name.
    ///
    /// Four are left out because they open blank or on dates alone: a new
    /// account, a new split profile, `X` on Recurring Transactions and `w` on
    /// Retirement.
    #[cfg(feature = "demo")]
    #[rustfmt::skip]
    const DEMO_MODALS: &[DemoModal] = {
        use DemoFixture::*;
        use KeyCode::{Char, Enter};

        const fn m(
            (fixture, screen, place, key): (DemoFixture, char, fn(&mut App), KeyCode),
            opens: &'static str,
            names: &'static [&'static str],
            figures: &'static [&'static str],
        ) -> DemoModal {
            DemoModal { fixture, screen, place, key, opens, names, figures, over_the_waterfall: false }
        }

        const fn over_the_waterfall(modal: DemoModal) -> DemoModal {
            DemoModal { over_the_waterfall: true, ..modal }
        }

        &[
            m((Planning, '2', stay, Char('a')), "transaction", &["Everyday"], &[]),
            m((EveryList, '2', stay, Char('e')), "transaction", &["Rainy Day"], &["200.00"]),
            m((EveryList, '3', stay, Char('d')), "Delete this transaction?", &["Batteries"], &["25.99"]),
            m((EveryList, '2', onto_a_card_payment, Char('e')), "transaction", &["Rainy Day", "Card One"], &["10.00"]),
            m((Planning, '2', onto_one_account, Char('r')), "reconcile", &["Everyday"], &[]),
            m((Planning, '2', onto_an_account_with_a_target, Char('r')), "reconcile", &["Everyday"], &["1,200"]),
            m((Planning, '2', stay, Char('t')), "transfer", &["Everyday", "Rainy Day"], &[]),
            m((EveryList, '3', stay, Char('p')), "transfer", &["Everyday", "Card One"], &[]),
            m((Planning, '4', stay, Char('e')), "goal panel, editing the goal", &["Bill Payments"], &["1,000"]),
            m((Planning, '4', stay, Char('p')), "allocation", &["Bill Payments", "Rainy Day"], &["1,000"]),
            m((EveryList, '4', stay, Char('P')), "worksheet", &["Rainy Day", "Couch", "Vacation 2027"], &["500.00"]),
            m((EveryList, '4', after_interest_lands, Char('i')), "worksheet", &["Rainy Day", "Couch"], &["950.00"]),
            m((Planning, '4', stay, Char('a')), "goal", &["Rainy Day"], &[]),
            m((EveryList, '4', stay, Char('c')), "close out", &["Couch"], &["250.00"]),
            m((EveryList, '4', stay, Char('t')), "goal transfer", &["Couch", "Vacation 2027"], &["250.00"]),
            m((Planning, '4', onto_a_funded_goal, Enter), "goal panel", &["Roth IRA"], &["1,000"]),
            m((Planning, '4', onto_a_noted_goal, Enter), "goal panel", &["Window seat", "Found coins"], &["300.00"]),
            m((Planning, '4', into_a_history, Char('e')), "goal panel, editing an allocation", &["Roth IRA"], &["1,000"]),
            m((Planning, '4', into_a_history, Char('d')), "goal panel, deleting an allocation", &["Roth IRA"], &["1,000"]),
            m((EveryList, '4', after_a_goal_transfer, Char('U')), "Undo this batch?", &[], &["128.00"]),
            m((EveryList, '4', after_a_transfer_lowering_its_target, Char('U')), "Undo this batch?", &[], &["base +128.00"]),
            m((EveryList, '4', after_closing_a_goal, Char('U')), "Undo this batch?", &["Couch"], &["250.00"]),
            m((Planning, '5', onto_a_bill, Char('e')), "bill", &["Mortgage"], &["1,200"]),
            m((Planning, '5', onto_a_bill, Char('a')), "bill", &[], &[]),
            m((Planning, '5', onto_a_bill, Char('d')), "Delete this bill?", &["Mortgage"], &["1,200"]),
            m((Planning, '5', stay, Char('t')), "payday", &["Rainy Day", "Brokerage", "Retirement"], &["2,955", "22,571"]),
            over_the_waterfall(m((Planning, '5', onto_a_split, Char('a')), "split", &[], &[])),
            over_the_waterfall(m((Planning, '5', onto_a_split, Char('e')), "split", &["Future Housing"], &[])),
            over_the_waterfall(m((Planning, '5', onto_a_split, Char('d')), "Delete this split?", &["Future Housing"], &[])),
            over_the_waterfall(m((Planning, '5', onto_a_second_split_profile, Char('e')), "split profile name", &["Lean Year"], &[])),
            over_the_waterfall(m((Planning, '5', onto_a_second_split_profile, Char('d')), "Delete this split profile?", &["Lean Year", "Future Housing"], &[])),
            over_the_waterfall(m((Planning, '5', onto_the_goals_floor, Char('e')), "planning constant", &[], &["1,200"])),
            over_the_waterfall(m((Planning, '5', onto_an_overhead, Char('e')), "planning constant", &[], &["1,200"])),
            over_the_waterfall(m((Planning, '5', onto_a_destination, Char('e')), "destination", &["Bill Payments", "Mom & Dad", "Rainy Day"], &[])),
            m((Planning, '5', into_a_gates_goals, Char('e')), "gate name", &["Emergency Fund"], &[]),
            m((Unresolved, '5', stay, Enter), "Transfers unresolved", &["Sabbatical", "Rainy Day"], &["12,635.00"]),
            m((EveryList, '6', stay, Char('a')), "recurring goal", &[], &[]),
            m((EveryList, '6', stay, Char('e')), "recurring goal", &["Gym"], &["128"]),
            m((EveryList, '6', stay, Char('d')), "Delete this recurring goal?", &["Gym"], &["128"]),
            m((EveryList, '6', stay, Char('s')), "picker", &["Utilities", "Gym", "Rainy Day"], &["128"]),
            m((EveryList, '6', stay, Char('l')), "link", &["Gym", "Couch", "Vacation 2027", "Rainy Day"], &[]),
            m((EveryList, '7', stay, Char('a')), "holding", &["Holdings"], &[]),
            m((EveryList, '7', stay, Char('e')), "holding", &["Holdings", "USM"], &["9,000"]),
            m((EveryList, '7', stay, Char('d')), "Delete this holding?", &["Holdings", "USM"], &["9,000"]),
            m((EveryList, '7', stay, Char('s')), "fund source", &["Future Housing"], &[]),
            m((EveryList, '7', after_typing_an_investment, Char('i')), "investment amount", &[], &["1,200"]),
            m((EveryList, '8', stay, Char('e')), "retirement", &[], &["50,000"]),
            m((EveryList, '9', stay, Char('a')), "recurring transaction", &["Everyday"], &[]),
            m((EveryList, '9', stay, Char('e')), "recurring transaction", &["Utilities", "Everyday"], &["100.00"]),
            m((EveryList, '9', stay, Char('d')), "Delete this recurring transaction?", &["Utilities"], &["100.00"]),
            m((Planning, '0', stay, Char('e')), "account", &["Everyday"], &[]),
            m((Planning, '0', stay, Char('c')), "Cannot archive this account", &["Everyday"], &[]),
        ]
    };

    /// Open every modal twice, as an ordinary run draws it and as a demo does,
    /// and hold the demo to two things: the whole frame shows none of the
    /// fixture's words, and the modal shows none of its own.
    ///
    /// The ordinary draw is what gives the second its meaning. An absence
    /// check passes for free over a modal that never held the word, so each
    /// entry's `own` words must be shown to reach the modal first -- the modal
    /// alone, since the screen behind draws many of the same ones.
    #[cfg(feature = "demo")]
    fn sweep_modals(
        own: fn(&DemoModal) -> &'static [&'static str],
        frame: fn(&DemoModal) -> Vec<&'static str>,
        draws: fn(&str, &str) -> bool,
    ) {
        for modal in DEMO_MODALS {
            let at = format!("{:?} on screen {}", modal.key, modal.screen);

            // The two are opened apart because a row and a confirmation's
            // label are masked when they are built, not when they are drawn.
            crate::demo::install(false);
            let real = drawn_modal(&mut modal.open());
            crate::demo::install_with_salt(7);
            let mut app = modal.open();
            let masked = drawn_modal(&mut app);
            for word in own(modal) {
                assert!(
                    draws(&real, word),
                    "{at} never drew {word}, so its absence would mean nothing:\n{real}"
                );
                assert!(!draws(&masked, word), "{word} survived {at}:\n{masked}");
            }

            let whole = drawn(&mut app);
            for word in frame(modal) {
                assert!(!draws(&whole, word), "{word} survived {at}:\n{whole}");
            }
        }
    }

    /// The same net one layer in: every key that opens a form or a worksheet
    /// over a row that carries a figure, with the scramble on and none of the
    /// fixture's figures reaching the buffer.
    ///
    /// The screen sweep above cannot see any of this -- it only ever draws
    /// screens. A form prefills from the row it opens on, so a form is where a
    /// real figure is most likely to reach the screen, not least.
    ///
    /// A fixed salt rather than a drawn one, for the reason the name sweeps
    /// use one: a scrambled figure can land on `1,000` as easily as a
    /// pseudonym can land on a name, and a sweep whose answer changes run to
    /// run is one nobody can reproduce.
    #[cfg(feature = "demo")]
    #[test]
    fn a_demo_leaves_no_figure_on_any_form_a_row_opens() {
        sweep_modals(
            |modal| modal.figures,
            DemoModal::frame_figures,
            draws_figure,
        );
    }

    /// The name sweep one layer in, over the same modals and for the same
    /// reason: a form prefills from the row it opens on.
    #[cfg(feature = "demo")]
    #[test]
    fn a_demo_leaves_no_name_on_any_form_a_row_opens() {
        sweep_modals(
            |modal| modal.names,
            DemoModal::frame_names,
            |drawn, name| drawn.contains(name),
        );
    }

    /// The one thing a demo must never do: reach a write.
    ///
    /// `App::open_goal_edit` prefills the form from the *row the screen is
    /// holding*, so a pseudonym written into view state is a pseudonym `Enter`
    /// commits. The field draws one and the buffer holds the name.
    #[cfg(feature = "demo")]
    #[test]
    fn a_demo_draws_a_pseudonym_in_a_name_field_and_commits_the_name() {
        use crate::tui::goal_form::GoalField;

        crate::demo::install_with_salt(7);
        let mut app = app();
        press(&mut app, KeyCode::Char('4'));
        // The undated goal, `Couch`, leads the container; `Vacation 2027` is
        // dated and follows it.
        press(&mut app, KeyCode::Down);
        press(&mut app, KeyCode::Char('e'));
        let form = open_goal_form(&app);
        let drawn = form.display(GoalField::Name).plain_text();
        assert_ne!(drawn, "Vacation 2027");
        assert_eq!(drawn.chars().count(), "Vacation 2027".chars().count());
        assert_eq!(form.commit().unwrap().name, "Vacation 2027");
    }

    /// A status line is on screen as surely as a column is, and this one
    /// quotes the figure that was just typed back at the owner -- and names
    /// the account it was typed for, bypassing `Account`, so the mask has to
    /// be applied at the call site rather than inherited from a colored
    /// display.
    #[cfg(feature = "demo")]
    #[test]
    fn a_demo_scrambles_the_target_a_reconciliation_reports() {
        crate::demo::install_with_salt(7);
        let mut app = app();
        press(&mut app, KeyCode::Char('2'));
        press(&mut app, KeyCode::Tab);
        press(&mut app, KeyCode::Char('r'));
        type_str(&mut app, "1200");
        press(&mut app, KeyCode::Enter);

        assert!(!app.status.contains("1,200"), "{}", app.status);
        assert!(
            app.status
                .contains(&crate::demo::figure(Cents::from_dollars(1_200))),
            "{}",
            app.status
        );
        assert!(!app.status.contains("Everyday"), "{}", app.status);
        assert!(
            app.status
                .contains(&crate::demo::text("Everyday").to_string()),
            "{}",
            app.status
        );

        // The buffer still holds the real figure: reopening and pressing
        // Enter must not write the scrambled one back.
        press(&mut app, KeyCode::Char('r'));
        let Some(Modal::Value(ValueTarget::Reconcile(_), form)) = &app.modal else {
            panic!("r must reopen the form: {:?}", app.status);
        };
        assert_eq!(form.value(), "1,200.00");
    }

    /// The whole footer line as it is drawn: the screen's own keys, the gap,
    /// and the app-wide keys against the right edge. `App::footer` is only
    /// the left half now, so a width test that measured it alone would stop
    /// seeing the twenty columns the chrome holds.
    fn footer_line(app: &App) -> String {
        [footer(app), app.footer_chrome()].join(" · ")
    }

    /// The footer row as the terminal receives it, trailing spaces and all.
    fn footer_row(app: &mut App) -> String {
        use jluszcz_finance_utils::tui::testing::draw_buffer;

        let buffer = draw_buffer(MIN_WIDTH, 24, |frame| app.render(frame));
        (0..MIN_WIDTH).map(|x| buffer[(x, 23)].symbol()).collect()
    }

    /// `0-9 screens · q quit` ends the line rather than following the last key
    /// the screen names, so the two keys every screen answers are found in one
    /// place whatever the screen in front of them costs.
    #[test]
    fn the_app_wide_keys_sit_against_the_right_edge_of_every_screen() {
        let mut app = app();
        for screen in ['1', '2', '3', '4', '5', '7', '6', '9', '0', '8'] {
            press(&mut app, KeyCode::Char(screen));
            // A screen key can leave a status message, which takes the line.
            press(&mut app, KeyCode::Down);
            let row = footer_row(&mut app);
            assert!(
                row.ends_with("0-9 screens · q quit"),
                "screen {screen}: {row:?}"
            );
            assert!(
                row.contains("  0-9 screens"),
                "screen {screen} has no gap before the chrome: {row:?}"
            );
        }
    }

    /// A search box must not advertise `1-9`: a digit typed there is part of
    /// the needle -- 1234 finds a row of $1,234.56 -- and naming a screen
    /// switch beside a box that answers digits with text is the one place the
    /// chrome would be a lie.
    #[test]
    fn a_search_box_shows_no_app_wide_keys() {
        let mut app = app();
        for screen in ['2', '3', '4'] {
            press(&mut app, KeyCode::Char(screen));
            press(&mut app, KeyCode::Char('/'));
            assert_eq!(app.footer_chrome(), "", "screen {screen}");
            let row = footer_row(&mut app);
            assert!(!row.contains("0-9 screens"), "screen {screen}: {row:?}");
            press(&mut app, KeyCode::Esc);
            assert_eq!(app.footer_chrome(), help::chrome(), "screen {screen}");
        }
    }

    /// The chrome may only be shown where `App::dispatch` actually answers
    /// those keys, and it answers neither under a modal: the `modal_key`
    /// return sits above the `q` and `1-9` arms, so every form, confirm,
    /// worksheet, picker and chooser makes both of them dead. The footer row
    /// is drawn before the popup and no popup covers it, so a chrome that
    /// stayed would be read off a line the modal is sitting on top of.
    #[test]
    fn no_modal_shows_the_app_wide_keys() {
        let mut app = app();
        press(&mut app, KeyCode::Char('4'));
        press(&mut app, KeyCode::Char('P'));
        assert!(app.modal.is_some());
        assert_eq!(app.footer_chrome(), "");
        assert!(!footer_row(&mut app).contains("0-9 screens"));
    }

    /// The worksheet and the destination chooser host the app's other two
    /// search boxes, and a digit typed in either goes into the needle -- in
    /// the worksheet's case `/` then a digit is a whole other key, the one
    /// that takes 1/N of the pot.
    #[test]
    fn a_modal_hosted_search_box_shows_no_app_wide_keys() {
        let mut app = app();
        press(&mut app, KeyCode::Char('4'));
        press(&mut app, KeyCode::Char('P'));
        press(&mut app, KeyCode::Tab);
        press(&mut app, KeyCode::Tab);
        press(&mut app, KeyCode::Char('/'));
        press(&mut app, KeyCode::Char('C'));
        assert!(worksheet(&app).is_searching());
        assert_eq!(app.footer_chrome(), "");
        assert!(!footer_row(&mut app).contains("0-9 screens"));
    }

    /// The panel is the third context whose keys `dispatch` answers ahead of
    /// the app-wide ones -- it takes Esc and the scroll keys and drops the
    /// rest, so `q` there quits nothing.
    #[test]
    fn the_open_help_panel_shows_no_app_wide_keys() {
        let mut app = app();
        press(&mut app, KeyCode::Char('2'));
        press(&mut app, KeyCode::Char('?'));
        assert!(app.help.is_some());
        assert_eq!(app.footer_chrome(), "");
        assert!(!footer_row(&mut app).contains("0-9 screens"));
    }

    /// A status message borrows the whole line for `STATUS_TTL` and gives it
    /// back. Half a message and half a key list reads as neither, and the keys
    /// are live either way.
    #[test]
    fn a_status_message_takes_the_whole_footer_line() {
        let mut app = planning_app();
        press(&mut app, KeyCode::Char('5'));
        press(&mut app, KeyCode::Char('p'));
        assert!(!app.status.is_empty());
        assert_eq!(app.footer_chrome(), "");
        assert!(!footer_row(&mut app).contains("0-9 screens"));

        // The next key clears the message, and the keys come back with it.
        press(&mut app, KeyCode::Down);
        assert_eq!(app.footer_chrome(), help::chrome());
    }

    /// Nothing pinned the Planning footer's width before, and it drifted
    /// fifteen columns past the width it was laid out for without anyone
    /// noticing. `p unpin` is two
    /// characters longer than `p pin`, so both states have to be checked --
    /// the longer one is the one that can silently push the line over.
    #[test]
    fn the_planning_footers_key_hints_fit_the_minimum_width_in_both_pin_states() {
        let mut app = planning_app();
        press(&mut app, KeyCode::Char('5'));
        let unpinned = footer_line(&app);
        assert!(
            unpinned.chars().count() <= usize::from(MIN_WIDTH),
            "{} ({})",
            unpinned,
            unpinned.chars().count()
        );

        press(&mut app, KeyCode::Char('p'));
        // `p` leaves a "pinned ..." message in the status line, which
        // `footer` shows ahead of the key hints -- a harmless no-op key
        // clears it without touching the pin, so the hint line underneath is
        // what gets measured.
        press(&mut app, KeyCode::Down);
        let pinned = footer_line(&app);
        assert!(pinned.contains("unpin"), "{pinned}");
        assert!(
            pinned.chars().count() <= usize::from(MIN_WIDTH),
            "{} ({})",
            pinned,
            pinned.chars().count()
        );
    }

    /// The ledger footer is the second widest of the eight -- Savings is the
    /// one closest to the edge -- and grouping the money keys under one word is what
    /// bought it room for the app-wide keys. Cash stands for both:
    /// the Credit footer differs by one letter inside that group.
    #[test]
    fn the_ledger_footers_key_hints_fit_the_minimum_width() {
        let mut app = app();
        press(&mut app, KeyCode::Char('2'));
        // An account filter is what `r reconcile` needs, and the widest line.
        press(&mut app, KeyCode::Tab);
        let footer = footer_line(&app);
        assert!(footer.contains("r reconcile"), "{footer}");
        assert!(
            footer.chars().count() <= usize::from(MIN_WIDTH),
            "{} ({})",
            footer,
            footer.chars().count()
        );
    }

    /// A key nothing advertises is a key nobody presses.
    #[test]
    fn the_savings_footer_advertises_the_month_keys() {
        let mut app = app();
        press(&mut app, KeyCode::Char('4'));
        assert!(footer(&app).contains("[ ] month"));
        assert!(footer(&app).contains("Esc clear"));
    }

    /// The ledgers answer Esc with the rest of them, under the word every
    /// screen with a filter uses. What it clears *to* differs -- today's
    /// window here, All on Savings -- and that is the panel's to say.
    #[test]
    fn the_ledger_footer_advertises_esc_as_clearing() {
        let mut app = app();
        press(&mut app, KeyCode::Char('2'));
        assert!(footer(&app).contains("Esc clear"));
    }

    /// Press a screen key and read the footer it produces.
    ///
    /// `App::footer` returns the status line when one is set, so the press has to
    /// be the last thing that happened.
    fn footer_of(app: &mut App, screen: char) -> String {
        press(app, KeyCode::Char(screen));
        footer(app)
    }

    /// The eight footers as they read, with Planning's leading `↑/↓ constant`
    /// deliberately absent: the six scroll keys are uniform across every list,
    /// so no footer names them. The app-wide keys are absent too -- they are
    /// `help::chrome`, drawn against the right edge rather than joined onto
    /// the end of these. Every line here is user-visible and must survive byte
    /// for byte.
    #[test]
    fn every_screen_footer_reads_as_it_always_has() {
        let mut app = app();
        assert_eq!(footer_of(&mut app, '1'), "←/→ scrub · ⇧←→ week");
        assert_eq!(
            footer_of(&mut app, '2'),
            "Tab acct · [ ] month · Esc clear · / search · a/t money · e edit · d delete"
        );
        assert_eq!(
            footer_of(&mut app, '3'),
            "Tab acct · [ ] month · Esc clear · / search · a/p money · e edit · d delete"
        );
        assert_eq!(
            footer_of(&mut app, '4'),
            "Tab acct · [ ] month · Esc clear · / search · p/P/i/t money · U undo · a/e/c/f/F/Enter/⇧↑↓ goal"
        );
        assert_eq!(
            footer_of(&mut app, '5'),
            "e edit · a add · t transfers · p pin · Enter why"
        );
        assert_eq!(
            footer_of(&mut app, '7'),
            "Tab acct · Esc clear · / search · a holding · G all · s source"
        );
        assert_eq!(
            footer_of(&mut app, '6'),
            "[ ] month · Esc clear · / search · a add · s savings"
        );
        assert_eq!(
            footer_of(&mut app, '9'),
            "/ search · a add · G all · X extend"
        );
    }

    /// `Esc` clears a scrub, so the footer names it only while there is one to
    /// clear -- the reasoning `P unpin` follows for a pin.
    #[test]
    fn the_overview_footer_offers_esc_only_while_the_date_is_scrubbed() {
        let mut app = app();
        assert_eq!(footer(&app), "←/→ scrub · ⇧←→ week");

        press(&mut app, KeyCode::Right);
        app.expire_status_at(Instant::now() + STATUS_TTL);
        assert_eq!(footer(&app), "←/→ scrub · ⇧←→ week · Esc clear");

        press(&mut app, KeyCode::Esc);
        app.expire_status_at(Instant::now() + STATUS_TTL);
        assert_eq!(footer(&app), "←/→ scrub · ⇧←→ week");
    }

    #[test]
    fn the_planning_footer_names_only_the_keys_the_selected_row_answers() {
        use crate::tui::planning::Target;
        let mut app = planning_app();
        press(&mut app, KeyCode::Char('5'));
        let split = crate::test_support::split_named(&app.db, "Investment");
        for (target, keys) in [
            (Target::SplitProfile, " · d delete · ←/→ switch"),
            (Target::Split(split), " · d delete · ←/→ switch · ⇧↑↓ move"),
            (Target::GoalsSplit, " · ←/→ switch"),
            (Target::GoalsOverhead, " · f expense · ←/→ switch"),
            (
                Target::Gate(crate::gate::Gate::Roth),
                " · ←/→ switch · ⇧↑↓ move",
            ),
            (Target::GoalsFloor, " · f expense"),
            (Target::Buffer, ""),
        ] {
            // Each of the two is drawn only by the profile it belongs to.
            let overhead = (target == Target::GoalsOverhead).then_some(Cents::ZERO);
            let profile = crate::db::split_profile::active(&app.db).unwrap().id;
            crate::db::split_profile::set_goals_overhead(&app.db, profile, overhead).unwrap();
            app.reload().unwrap();
            press(&mut app, KeyCode::Home);
            walk_until!(
                app.planning.selected_target() == Some(target),
                press(&mut app, KeyCode::Down)
            );
            let footer = footer(&app);
            assert_eq!(
                footer,
                format!("e edit · a add · t transfers · p pin{keys}"),
                "{target:?}"
            );
        }
        press(&mut app, KeyCode::Home);
        select_first_bill(&mut app);
        assert!(footer(&app).ends_with(" · p pin · d delete · f expense · ⇧↑↓ move"));
    }

    #[test]
    fn a_footer_goes_on_naming_the_screens_keys_under_a_modal() {
        let mut app = app();
        press(&mut app, KeyCode::Char('2'));
        let before = footer(&app);
        press(&mut app, KeyCode::Char('a'));
        assert!(app.modal.is_some());
        assert_eq!(footer(&app), before);
    }

    /// Every row in both pin states, since the keys a footer names depend on
    /// the row under the cursor.
    #[test]
    fn the_planning_footer_fits_the_minimum_width_on_every_row() {
        let mut app = planning_app();
        press(&mut app, KeyCode::Char('5'));
        for _ in 0..2 {
            press(&mut app, KeyCode::Home);
            for _ in 0..app.planning.rows().len() {
                let line = footer_line(&app);
                assert!(line.chars().count() <= usize::from(MIN_WIDTH), "{line}");
                press(&mut app, KeyCode::Down);
            }
            press(&mut app, KeyCode::Char('p'));
        }
    }

    #[test]
    fn the_planning_footer_offers_why_only_while_the_transfers_are_unresolved() {
        let mut app = planning_app();
        press(&mut app, KeyCode::Char('5'));
        assert!(app.planning.transfer_detail().is_empty());
        assert!(!footer(&app).contains("Enter why"));

        let key = destination_key(crate::plan_line::Line::MomAndDad);
        setting::set(&app.db, key, crate::db::GoalId(999)).unwrap();
        app.reload().unwrap();
        assert!(!app.planning.transfer_detail().is_empty());
        assert!(footer(&app).contains("Enter why"));
    }

    #[test]
    fn the_ledger_footer_offers_to_reconcile_only_under_an_account_filter() {
        let mut app = app();
        press(&mut app, KeyCode::Char('2'));
        assert!(!footer(&app).contains("r reconcile"));
        press(&mut app, KeyCode::Tab);
        assert!(footer(&app).ends_with(" · r reconcile"));
    }

    #[test]
    fn the_savings_footer_offers_to_move_only_an_undated_goal_outside_a_search() {
        let mut app = app();
        press(&mut app, KeyCode::Char('4'));
        // The undated goals lead, so the cursor opens on one.
        press(&mut app, KeyCode::Home);
        assert!(
            footer(&app).ends_with("F/Enter/⇧↑↓ goal"),
            "{}",
            footer(&app)
        );
        press(&mut app, KeyCode::End);
        assert!(footer(&app).ends_with("F/Enter goal"), "{}", footer(&app));

        press(&mut app, KeyCode::Char('/'));
        press(&mut app, KeyCode::Char('C'));
        press(&mut app, KeyCode::Enter);
        press(&mut app, KeyCode::Home);
        assert!(footer(&app).ends_with("F/Enter goal"), "{}", footer(&app));
    }

    #[test]
    fn the_savings_footer_offers_a_transfer_only_beside_another_open_goal() {
        let mut app = app();
        press(&mut app, KeyCode::Char('4'));
        assert!(footer(&app).contains("p/P/i/t money"));

        let couch = app
            .savings
            .rows()
            .iter()
            .find(|row| row.name == "Couch")
            .unwrap()
            .goal_id;
        goal::move_value(&app.db, couch, None, today()).unwrap();
        app.reload().unwrap();
        assert!(footer(&app).contains("p/P/i money"), "{}", footer(&app));
    }

    /// `Esc` there clears a search and nothing else.
    #[test]
    fn the_recurring_footer_offers_esc_only_while_a_search_is_kept() {
        let mut app = app();
        press(&mut app, KeyCode::Char('9'));
        assert!(!footer(&app).contains("Esc"), "{}", footer(&app));

        press(&mut app, KeyCode::Char('/'));
        type_str(&mut app, "gym");
        press(&mut app, KeyCode::Enter);
        assert!(
            footer(&app).starts_with("Esc clear · / search"),
            "{}",
            footer(&app)
        );
    }

    #[test]
    fn the_recurring_footer_offers_paycheck_only_on_a_row_that_is_no_transfer() {
        use crate::db::recurring_txn::{self, Cadence, NewRecurringTxn};
        let mut app = app();
        let checking = account::by_code(&app.db, "CHK", Kind::Cash)
            .unwrap()
            .unwrap()
            .id;
        let savings = account::by_code(&app.db, "SAV", Kind::Cash)
            .unwrap()
            .unwrap()
            .id;
        for (to, offered) in [(None, true), (Some(savings), false)] {
            let id = recurring_txn::insert(
                &app.db,
                &NewRecurringTxn {
                    description: "Payday".to_string(),
                    cents: Cents(100),
                    account_id: checking,
                    to_account_id: to,
                    cadence: Cadence::Biweekly,
                    anchor_date: today(),
                    horizon: None,
                },
            )
            .unwrap();
            app.reload().unwrap();
            press(&mut app, KeyCode::Char('9'));
            assert_eq!(footer(&app).contains("p paycheck"), offered);
            recurring_txn::delete(&app.db, id).unwrap();
        }
    }

    #[test]
    fn the_recurring_footer_offers_paycheck_only_until_the_row_carries_the_mark() {
        let mut app = app();
        let checking = account::by_code(&app.db, "CHK", Kind::Cash)
            .unwrap()
            .unwrap()
            .id;
        let id = recurring_txn::insert(
            &app.db,
            &recurring_txn::NewRecurringTxn {
                description: "Payday".to_string(),
                cents: Cents(100),
                account_id: checking,
                to_account_id: None,
                cadence: recurring_txn::Cadence::Biweekly,
                anchor_date: today(),
                horizon: None,
            },
        )
        .unwrap();
        recurring_txn::set_paycheck(&app.db, id).unwrap();
        app.reload().unwrap();
        press(&mut app, KeyCode::Char('9'));
        assert!(!footer(&app).contains("p paycheck"), "{}", footer(&app));
    }

    #[test]
    fn the_savings_footer_offers_no_row_key_when_a_search_leaves_no_row() {
        let mut app = app();
        press(&mut app, KeyCode::Char('4'));
        press(&mut app, KeyCode::Char('/'));
        for c in "zzzz".chars() {
            press(&mut app, KeyCode::Char(c));
        }
        press(&mut app, KeyCode::Enter);
        assert!(app.savings.selected().is_none());
        assert!(
            footer(&app).ends_with("P/i money · U undo · a/F goal"),
            "{}",
            footer(&app)
        );
    }

    #[test]
    fn the_planning_footer_offers_only_add_while_the_plan_cannot_be_drawn() {
        let mut app = planning_app();
        press(&mut app, KeyCode::Char('5'));
        app.planning.set_unavailable("no plan".to_string());
        assert_eq!(footer(&app), "a add");
    }

    #[test]
    fn the_recurring_goal_footer_offers_delete_only_where_no_open_goal_refuses_it() {
        let mut app = app();
        let entry = db::recurring_goal::insert(
            &app.db,
            &db::recurring_goal::NewEntry {
                name: "Insurance".to_string(),
                month: 3,
                base_cents: Cents(10_000),
                taxed: false,
                cadence: db::recurring_goal::Cadence::Annual,
            },
        )
        .unwrap();
        app.reload().unwrap();
        press(&mut app, KeyCode::Char('6'));
        assert!(footer(&app).ends_with(" · d delete"), "{}", footer(&app));

        let couch = app.savings.rows()[0].goal_id;
        goal::link_recurring_goal(&app.db, couch, entry).unwrap();
        app.reload().unwrap();
        assert!(!footer(&app).contains("d delete"), "{}", footer(&app));
    }

    /// The pin is the one footer entry whose word changes with state. The table
    /// carries "pin"; this is what turns it into "unpin", and nothing else in the
    /// line may be touched on the way.
    #[test]
    fn the_planning_footer_offers_unpin_only_once_a_plan_is_pinned() {
        let mut app = app();
        press(&mut app, KeyCode::Char('5'));
        let unpinned = footer(&app);
        assert!(unpinned.contains("p pin"), "{unpinned}");
        assert!(
            !unpinned.contains("P unpin"),
            "offers to clear a pin that is not there: {unpinned}"
        );

        press(&mut app, KeyCode::Char('p'));
        press(&mut app, KeyCode::Char('5'));
        let pinned = footer(&app);
        assert_eq!(
            pinned,
            unpinned.replacen("p pin", "p pin · P unpin", 1),
            "{pinned}"
        );
    }

    #[test]
    fn question_mark_opens_the_panel_on_every_screen() {
        for (key, topic) in [
            ('1', Topic::Overview),
            ('2', Topic::Ledger),
            ('3', Topic::Ledger),
            ('4', Topic::Savings),
            ('5', Topic::Planning),
            ('7', Topic::Funds),
            ('6', Topic::RecurringGoals),
            ('9', Topic::RecurringTxns),
        ] {
            let mut app = app();
            press(&mut app, KeyCode::Char(key));
            press(&mut app, KeyCode::Char('?'));
            assert!(
                open_on(&app, topic),
                "screen {key} opened {:?}",
                app.help.as_ref().map(|h| h.topic())
            );
        }
    }

    #[test]
    fn esc_closes_the_panel_and_leaves_the_screen_where_it_was() {
        let mut app = app();
        press(&mut app, KeyCode::Char('4'));
        press(&mut app, KeyCode::Char('?'));
        press(&mut app, KeyCode::Esc);

        assert!(app.help.is_none());
        assert_eq!(app.screen, Screen::Savings);
    }

    /// A panel that `q` quits out of, or that `3` navigates away from, loses your
    /// place for a keystroke that was almost certainly meant for the screen behind
    /// it.
    #[test]
    fn the_open_panel_swallows_every_key_it_does_not_use() {
        let mut app = app();
        press(&mut app, KeyCode::Char('4'));
        press(&mut app, KeyCode::Char('?'));

        press(&mut app, KeyCode::Char('q'));
        press(&mut app, KeyCode::Char('3'));
        press(&mut app, KeyCode::Char('a'));

        assert!(!app.should_quit());
        assert_eq!(app.screen, Screen::Savings);
        assert!(app.help.is_some());
        assert!(app.modal.is_none(), "a swallowed key opened a form");
    }

    /// The panel's scroll keys, each against what the draw put on screen: a
    /// panel longer than its page is the only one they can be seen to move.
    #[test]
    fn the_scroll_keys_move_the_open_panel_and_stop_at_its_ends() {
        let mut app = app();
        press(&mut app, KeyCode::Char('4'));
        press(&mut app, KeyCode::Char('?'));
        let top = drawn(&mut app);
        let offset = |app: &App| app.help.as_ref().expect("the panel is open").offset();
        let page = app.help.as_ref().unwrap().page();
        assert_eq!(offset(&app), 0);

        press(&mut app, KeyCode::End);
        let end = offset(&app);
        assert!(end > page + 1, "{end} lines past a page of {page}");
        assert_ne!(drawn(&mut app), top, "End drew the same lines");
        for key in [KeyCode::Down, KeyCode::PageDown] {
            press(&mut app, key);
            assert_eq!(offset(&app), end, "{key:?} ran past the last line");
        }

        press(&mut app, KeyCode::Up);
        assert_eq!(offset(&app), end - 1);
        press(&mut app, KeyCode::PageUp);
        assert_eq!(offset(&app), end - 1 - page);

        press(&mut app, KeyCode::Home);
        assert_eq!(offset(&app), 0);
        assert_eq!(drawn(&mut app), top);
        for key in [KeyCode::Up, KeyCode::PageUp] {
            press(&mut app, key);
            assert_eq!(offset(&app), 0, "{key:?} ran past the first line");
        }

        press(&mut app, KeyCode::Down);
        assert_eq!(offset(&app), 1);
        press(&mut app, KeyCode::PageDown);
        assert_eq!(offset(&app), 1 + page);
    }

    /// The box has to show where the next keystroke lands, or `Ctrl`+`A` is
    /// a key with nothing on screen to say what it did.
    #[test]
    fn a_search_box_draws_its_caret_where_the_caret_is() {
        let mut app = app();
        press(&mut app, KeyCode::Char('2'));
        press(&mut app, KeyCode::Char('/'));
        type_str(&mut app, "rent");
        ctrl_press(&mut app, 'a');

        assert!(footer(&app).starts_with("/rent"), "{}", footer(&app));
        assert_eq!(footer_caret(&app), "r");
    }

    /// The footer is the box; the title only reports what the list is
    /// narrowed to. Two carets on one screen would leave the box ambiguous,
    /// so the echo in the title carries none even while the box is open.
    ///
    /// At the end of the needle the caret sits on the space past it, which is
    /// the one place it costs a column.
    #[test]
    fn the_title_echoes_the_needle_without_a_caret() {
        let mut app = app();
        press(&mut app, KeyCode::Char('2'));
        press(&mut app, KeyCode::Char('/'));
        type_str(&mut app, "rent");

        let title = app.ledger().title().plain_text();
        assert!(title.ends_with("/rent"), "{title}");
        assert!(footer(&app).starts_with("/rent "), "{}", footer(&app));
        assert_eq!(footer_caret(&app), " ");
    }

    /// A search box is a text field, and a search may legitimately be for a
    /// question mark.
    #[test]
    fn a_search_box_types_a_question_mark_and_opens_the_panel_only_on_f1() {
        let mut app = app();
        press(&mut app, KeyCode::Char('2'));
        press(&mut app, KeyCode::Char('/'));
        type_str(&mut app, "?");

        assert!(app.help.is_none());
        assert_eq!(app.ledger().search(), "?");

        press(&mut app, KeyCode::F(1));
        assert!(open_on(&app, Topic::LedgerSearch));
    }

    /// `?` is a character in a form, so F1 is the way in. Both halves matter: the
    /// typed one must reach the field, and F1 must not.
    #[test]
    fn a_form_types_a_question_mark_and_opens_the_panel_only_on_f1() {
        let mut app = app();
        press(&mut app, KeyCode::Char('2'));
        press(&mut app, KeyCode::Char('a'));
        focus(&mut app, TxnField::Description);
        type_str(&mut app, "why?");

        assert!(app.help.is_none(), "? opened the panel instead of typing");
        assert_eq!(form(&app).description(), "why?");

        press(&mut app, KeyCode::F(1));
        assert!(open_on(&app, Topic::SuggestForm));
    }

    /// `Ctrl` means editing the text under the caret, so on a screen -- where
    /// there is no caret -- it must reach nothing at all.
    ///
    /// The hazard is a hand reaching for `Ctrl`+`F` a beat after `Esc` closed
    /// a form: as a bare `Char` it is the `f` that marks a goal, and the
    /// write would be in the database before anything on screen said so.
    #[test]
    fn a_ctrl_letter_reaches_no_screen_operator() {
        let mut app = app();
        press(&mut app, KeyCode::Char('4'));

        ctrl_press(&mut app, 'f');
        assert_eq!(
            savings_favorites(&app),
            vec![false, false],
            "Ctrl+F marked a goal"
        );

        for c in ['a', 'e', 'c', 'p', 'i', 'P', 'U'] {
            ctrl_press(&mut app, c);
            assert!(app.modal.is_none(), "Ctrl+{c} opened a modal");
        }
    }

    /// The same rule over the keys `dispatch` answers itself, which are the
    /// ones live on every screen at once: `Ctrl`+`Q` is a hand short of the
    /// quit that discards nothing but is still not what was asked for.
    #[test]
    fn a_ctrl_letter_reaches_none_of_the_app_wide_keys() {
        let mut app = app();
        press(&mut app, KeyCode::Char('4'));

        ctrl_press(&mut app, 'q');
        assert!(!app.should_quit(), "Ctrl+Q quit the app");

        ctrl_press(&mut app, '2');
        ctrl_press(&mut app, '7');
        assert_eq!(app.screen, Screen::Savings, "a Ctrl+digit switched screens");
    }

    /// `Alt` is bound nowhere, and an unbound modifier is dropped for the
    /// reason a `Ctrl` is -- on a screen as in a buffer. `Alt`+`F` is the
    /// word motion a hand that has just learned `Ctrl`+`F` reaches for next.
    #[test]
    fn an_alt_letter_reaches_no_screen_operator() {
        let mut app = app();
        press(&mut app, KeyCode::Char('4'));

        app.on_key(KeyEvent::new(KeyCode::Char('f'), KeyModifiers::ALT));

        assert_eq!(
            savings_favorites(&app),
            vec![false, false],
            "Alt+F marked a goal"
        );
    }

    /// The confirm dialogs' second carve-out from "any key but `y` cancels",
    /// beside the `?` above: a modified character is not a key the app reads
    /// anywhere, so it neither commits the delete nor throws it away. `d` and
    /// `y` sit a finger apart, and the row a `Ctrl`+`Y` deleted would have no
    /// undo.
    #[test]
    fn a_ctrl_y_neither_commits_a_confirm_dialog_nor_cancels_it() {
        let mut app = app();
        press(&mut app, KeyCode::Char('2'));
        press(&mut app, KeyCode::Char('d'));

        ctrl_press(&mut app, 'y');

        assert_eq!(
            descriptions(&app.cash),
            ["Paycheck", "Whole Foods", "Transfer", "Rent"]
        );
        assert!(
            matches!(
                app.modal,
                Some(Modal::Confirm {
                    action: Confirm::DeleteTxn(_),
                    ..
                })
            ),
            "the dialog is gone"
        );
    }

    /// The `Ctrl` editing keys, in the box they are hardest to get right: a
    /// form field, where the same arrow that moves this caret steps a date
    /// one field away.
    #[test]
    fn ctrl_a_puts_the_next_keystroke_at_the_start_of_a_form_field() {
        let mut app = app();
        press(&mut app, KeyCode::Char('2'));
        press(&mut app, KeyCode::Char('a'));
        focus(&mut app, TxnField::Description);
        type_str(&mut app, "grocery");
        ctrl_press(&mut app, 'a');
        type_str(&mut app, "big ");

        assert_eq!(form(&app).description(), "big grocery");
    }

    #[test]
    fn ctrl_w_deletes_the_word_before_the_caret_in_a_form_field() {
        let mut app = app();
        press(&mut app, KeyCode::Char('2'));
        press(&mut app, KeyCode::Char('a'));
        focus(&mut app, TxnField::Description);
        type_str(&mut app, "weekly grocery run");
        ctrl_press(&mut app, 'w');

        assert_eq!(form(&app).description(), "weekly grocery ");
    }

    /// A `Ctrl` nobody has bound must not arrive as its bare letter, or
    /// `Ctrl`+`C` would type a `c` into whatever field has the focus.
    #[test]
    fn a_ctrl_letter_with_no_binding_does_not_type_its_letter_into_a_form() {
        let mut app = app();
        press(&mut app, KeyCode::Char('2'));
        press(&mut app, KeyCode::Char('a'));
        focus(&mut app, TxnField::Description);
        type_str(&mut app, "rent");
        ctrl_press(&mut app, 'c');

        assert_eq!(form(&app).description(), "rent");
    }

    /// `←`/`→` act on the field under the caret: a text field moves the
    /// caret, where a date field steps a day and a selector cycles.
    #[test]
    fn an_arrow_moves_the_caret_in_a_text_field() {
        let mut app = app();
        press(&mut app, KeyCode::Char('2'));
        press(&mut app, KeyCode::Char('a'));
        focus(&mut app, TxnField::Description);
        type_str(&mut app, "rent");
        press(&mut app, KeyCode::Left);
        press(&mut app, KeyCode::Left);
        type_str(&mut app, "!");

        assert_eq!(form(&app).description(), "re!nt");
    }

    #[test]
    fn ctrl_w_deletes_the_word_before_the_caret_in_a_search_box() {
        let mut app = app();
        press(&mut app, KeyCode::Char('2'));
        press(&mut app, KeyCode::Char('/'));
        type_str(&mut app, "weekly grocery run");
        ctrl_press(&mut app, 'w');

        assert_eq!(app.ledger().search(), "weekly grocery ");
    }

    /// A search box has no date and no selector, so the arrows are the
    /// caret's there with nothing to share them with.
    #[test]
    fn an_arrow_moves_the_caret_in_a_search_box() {
        let mut app = app();
        press(&mut app, KeyCode::Char('2'));
        press(&mut app, KeyCode::Char('/'));
        type_str(&mut app, "rent");
        press(&mut app, KeyCode::Left);
        type_str(&mut app, "!");

        assert_eq!(app.ledger().search(), "ren!t");
    }

    /// The worksheet is not a text field: two of its three focuses drop everything
    /// but digits, and the third is a date. It has more keys to explain than any
    /// other context, so `?` reaches them directly -- from every focus, since the
    /// topic does not depend on which one is active.
    #[test]
    fn the_worksheet_opens_the_panel_on_a_plain_question_mark_from_every_focus() {
        for tabs in 0..3 {
            let mut app = app();
            press(&mut app, KeyCode::Char('4'));
            press(&mut app, KeyCode::Char('P'));
            assert!(
                matches!(app.modal, Some(Modal::Worksheet(_))),
                "no worksheet opened"
            );
            for _ in 0..tabs {
                press(&mut app, KeyCode::Tab);
            }

            press(&mut app, KeyCode::Char('?'));
            assert!(open_on(&app, Topic::Worksheet), "after {tabs} tabs");
        }
    }

    /// `/` waits for the next key to decide between a fraction and a filter, so
    /// that key is data either way.
    #[test]
    fn a_worksheet_waiting_on_a_slash_types_the_question_mark_into_a_filter() {
        let mut app = app();
        press(&mut app, KeyCode::Char('4'));
        press(&mut app, KeyCode::Char('P'));
        // `/` is the slash operator only with the line list focused. On Amount
        // it is a typed character that is not a digit, and so dropped; on Date
        // it lands in the date.
        press(&mut app, KeyCode::Tab);
        press(&mut app, KeyCode::Tab);
        press(&mut app, KeyCode::Char('/'));
        press(&mut app, KeyCode::Char('?'));

        assert!(
            app.help.is_none(),
            "? opened the panel instead of filtering"
        );
        let sheet = worksheet(&app);
        assert_eq!(sheet.search(), "?");
    }

    /// The confirm dialogs cancel on any key but `y`. `?` is the one carve-out: a
    /// question mark that silently threw away a pending delete would be a worse
    /// surprise than an exception in the rule.
    #[test]
    fn question_mark_on_a_confirm_dialog_opens_help_without_cancelling() {
        let mut app = app();
        press(&mut app, KeyCode::Char('2'));
        press(&mut app, KeyCode::Char('d'));
        assert!(matches!(
            app.modal,
            Some(Modal::Confirm {
                action: Confirm::DeleteTxn(_),
                ..
            })
        ));

        press(&mut app, KeyCode::Char('?'));
        assert!(open_on(&app, Topic::Confirm));

        press(&mut app, KeyCode::Esc);
        assert!(app.help.is_none());
        assert!(
            matches!(
                app.modal,
                Some(Modal::Confirm {
                    action: Confirm::DeleteTxn(_),
                    ..
                })
            ),
            "Esc closed the dialog as well as the panel"
        );
    }

    /// Opened over a form, the panel describes the form -- what is live -- rather
    /// than the screen it is drawn over.
    #[test]
    fn the_panel_describes_the_modal_not_the_screen_behind_it() {
        let mut app = app();
        press(&mut app, KeyCode::Char('4'));
        press(&mut app, KeyCode::Char('p'));
        press(&mut app, KeyCode::F(1));

        assert!(open_on(&app, Topic::Form));
    }

    /// Every key a screen handler matches on must appear in that screen's table,
    /// and every key a table names must be one a handler matches.
    ///
    /// Written by reading the `match` arms of `overview_key`, `ledger_key`,
    /// `savings_key`, `planning_key`, `funds_key`, `recurring_txn_key` and
    /// `recurring_goal_key`. Nothing but this test ties the two together --
    /// the same guarantee the schema's `CHECK` lists have -- so a key added
    /// to a handler must be added here and to its table.
    ///
    /// `q` and `1`-`8` are absent because no screen handler matches them:
    /// `dispatch` answers them for all eight screens at once, and
    /// `the_app_wide_keys_work_from_every_screen` is what holds them up.
    #[test]
    fn every_key_a_screen_handler_matches_appears_in_its_table() {
        let handlers: [(Topic, &[&str]); 10] = [
            (Topic::Overview, &["←/→", "⇧←→", "Esc"]),
            (
                Topic::Ledger,
                &[
                    "[ ]", "Esc", "Tab", "BackTab", "/", "r", "a", "t", "p", "e", "d",
                ],
            ),
            (
                Topic::Savings,
                &[
                    "Tab",
                    "BackTab",
                    "[ ]",
                    "Esc",
                    "/",
                    "a",
                    "p",
                    "P",
                    "i",
                    "t",
                    "e",
                    "c",
                    "d",
                    "⇧↑↓",
                    "f",
                    "F",
                    "U",
                    "Enter",
                ],
            ),
            (
                Topic::Planning,
                &["e", "a", "d", "←/→", "⇧↑↓", "t", "f", "Enter", "p", "P"],
            ),
            (
                Topic::Funds,
                &[
                    "Tab", "BackTab", "Esc", "/", "a", "e", "d", "g", "G", "s", "i",
                ],
            ),
            (
                Topic::RecurringTxns,
                &["Esc", "/", "a", "e", "d", "g", "G", "X", "p"],
            ),
            (
                Topic::RecurringGoals,
                &["[ ]", "Esc", "/", "a", "e", "d", "s", "l"],
            ),
            (Topic::Accounts, &["a", "e", "c", "d", "⇧↑↓"]),
            (Topic::RetirementPlan, &["←/→", "Esc", "v", "e"]),
            (Topic::Retirement, &["[ ]", "{ }", "w", "Esc", "v", "e"]),
        ];
        assert_documented(&handlers);
    }

    /// `q` and `1`-`9` are app-wide chrome: `dispatch` matches them above every
    /// screen handler, so they reach the same effect from all ten screens and
    /// no table repeats them. Delete either arm and the keys do nothing while
    /// nine footers still offer them -- which is what this catches.
    #[test]
    fn the_app_wide_keys_work_from_every_screen() {
        let screens: [(char, Screen); 10] = [
            ('1', Screen::Overview),
            ('2', Screen::Cash),
            ('3', Screen::Credit),
            ('4', Screen::Savings),
            ('5', Screen::Planning),
            ('7', Screen::Funds),
            ('6', Screen::RecurringGoals),
            ('9', Screen::RecurringTxns),
            ('0', Screen::Accounts),
            ('8', Screen::Retirement),
        ];
        let mut roaming = app();
        for (from, _) in screens {
            for (to, screen) in screens {
                press(&mut roaming, KeyCode::Char(from));
                press(&mut roaming, KeyCode::Char(to));
                assert_eq!(roaming.screen, screen, "{from} then {to}");
            }
        }
        for (from, _) in screens {
            let mut app = app();
            press(&mut app, KeyCode::Char(from));
            assert!(!app.should_quit(), "screen {from} quit on its own");
            press(&mut app, KeyCode::Char('q'));
            assert!(app.should_quit(), "q does not quit from screen {from}");
        }
    }

    /// The tab bar highlights by `Screen as usize` and labels each tab with the
    /// digit that reaches it, so the digit and the discriminant are one fact
    /// stated in two places. A screen inserted without renumbering the other
    /// half highlights the wrong tab, which nothing else here would catch.
    #[test]
    fn each_screen_key_selects_the_tab_the_bar_labels_with_it() {
        for (index, digit) in "1234567890".chars().enumerate() {
            let screen = Screen::from_key(digit).expect("no screen for a tab-bar digit");
            assert_eq!(screen as usize, index, "key {digit}");
        }
        assert_eq!(Screen::from_key('a'), None);
    }

    /// The same check for the contexts a screen key cannot reach: the two modals
    /// with a cursor, the confirm dialogs, the two field forms, the four
    /// search boxes, and the transfer-confirmation dialog.
    ///
    /// Written by reading the `match` arms of `worksheet_key`, `picker_key`,
    /// `destination_key`, `history_key`, `form_key` -- with `popup_key`, which it
    /// delegates to -- `modal_key`'s confirm arms and its `Modal::PlanTransfers`
    /// arm, and the four `search::search_key` calls: the three branches `dispatch` opens
    /// with and the one `destination_key` does. Three families of arm are
    /// deliberately not listed:
    ///
    /// - the six scroll keys, which `cursor::scroll_key` answers uniformly on
    ///   every list and no table names;
    /// - the `KeyCode::Char(c)` catch-alls that type into a field, which are what
    ///   a form or a search box is *for* rather than keys with names. The
    ///   worksheet's `KeyCode::Backspace` arm joins this family too, narrowly:
    ///   typing a digit into an amount and backspacing one out of it are the
    ///   same text-editing mechanics as typing into a form or a search box, and
    ///   the panel does not spend a row on either. Backspace keeps its own
    ///   entry everywhere else it appears -- the two field-form topics, the
    ///   four search topics, and the transfer confirmation -- where it is a
    ///   named, explained key rather than typing. The `Ctrl` editing keys those
    ///   same catch-alls now carry into `text::edit_key` *are* listed, under
    ///   `help::EDITING`'s one key string: eight keys nobody would guess from
    ///   watching a character appear;
    /// - `?` and `F1`, which `dispatch` answers before any of these handlers see
    ///   them. A table names the one that is surprising: `F1` where `?` would be
    ///   typed instead, and `?` on the confirm dialogs, where every other key
    ///   cancels.
    #[test]
    fn every_key_a_modal_handler_matches_appears_in_its_table() {
        let handlers: [(Topic, &[&str]); 18] = [
            (
                Topic::Worksheet,
                &[
                    "Ctrl+A/E/B/F/W/U/K/D",
                    "Tab",
                    "BackTab",
                    "←/→",
                    "⇧←→",
                    "[ ]",
                    "Space",
                    "*",
                    "-",
                    "z",
                    "s",
                    "w",
                    "/N",
                    "Enter",
                    "Esc",
                ],
            ),
            (Topic::Picker, &["/", "Space", "Enter", "Esc"]),
            (Topic::Destination, &["/", "Enter", "Esc", "e"]),
            (Topic::Link, &["/", "Enter", "Esc", "u"]),
            (Topic::FundSource, &["Enter", "Esc"]),
            (
                Topic::LinkSearch,
                &["Ctrl+A/E/B/F/W/U/K/D", "Enter", "Esc", "Backspace", "F1"],
            ),
            (
                Topic::PickerSearch,
                &["Ctrl+A/E/B/F/W/U/K/D", "Enter", "Esc", "Backspace", "F1"],
            ),
            (
                Topic::RecurringTxnsSearch,
                &["Ctrl+A/E/B/F/W/U/K/D", "Enter", "Esc", "Backspace", "F1"],
            ),
            (
                Topic::DestinationSearch,
                &["Ctrl+A/E/B/F/W/U/K/D", "Enter", "Esc", "Backspace", "F1"],
            ),
            (Topic::Confirm, &["y", "any", "?"]),
            (Topic::History, &["⇧↑↓", "e", "d", "Esc"]),
            (
                Topic::Form,
                &[
                    "Ctrl+A/E/B/F/W/U/K/D",
                    "Tab",
                    "BackTab",
                    "Backspace",
                    "←/→",
                    "⇧←→",
                    "[ ]",
                    "Enter",
                    "Esc",
                    "F1",
                ],
            ),
            (
                Topic::SuggestForm,
                &[
                    "Ctrl+A/E/B/F/W/U/K/D",
                    "Tab",
                    "BackTab",
                    "Backspace",
                    "↑/↓",
                    "←/→",
                    "⇧←→",
                    "[ ]",
                    "Enter",
                    "Esc",
                    "F1",
                ],
            ),
            (
                Topic::LedgerSearch,
                &["Ctrl+A/E/B/F/W/U/K/D", "Enter", "Esc", "Backspace", "F1"],
            ),
            (
                Topic::SavingsSearch,
                &["Ctrl+A/E/B/F/W/U/K/D", "Enter", "Esc", "Backspace", "F1"],
            ),
            (
                Topic::RecurringGoalsSearch,
                &["Ctrl+A/E/B/F/W/U/K/D", "Enter", "Esc", "Backspace", "F1"],
            ),
            (
                Topic::WorksheetSearch,
                &["Ctrl+A/E/B/F/W/U/K/D", "Enter", "Esc", "Backspace", "F1"],
            ),
            (
                Topic::PlanTransfers,
                &[
                    "Ctrl+A/E/B/F/W/U/K/D",
                    "Esc",
                    "←/→",
                    "⇧←→",
                    "[ ]",
                    "Enter",
                    "Backspace",
                ],
            ),
        ];
        assert_documented(&handlers);
    }

    /// Both directions, for each topic: a handled key its table omits, and a
    /// documented key no handler matches.
    fn assert_documented(handlers: &[(Topic, &[&str])]) {
        for (topic, matched) in handlers {
            let named: Vec<&str> = topic.keys().iter().map(|e| e.key).collect();
            for key in *matched {
                assert!(
                    named.contains(key),
                    "{topic:?} handles {key:?} but does not explain it"
                );
            }
            for key in &named {
                assert!(
                    matched.contains(key),
                    "{topic:?} explains {key:?} but no handler matches it"
                );
            }
        }
    }

    /// The six scroll keys appear in no table, no footer and no panel, because they
    /// mean the same thing on every list in the app. That is a promise, and this is
    /// what holds it up: the moment a new list forgets its `cursor::scroll_key`
    /// call, undocumented keys stop working with nothing on screen to say they ever
    /// did.
    ///
    /// The Overview is absent on purpose. It holds no list -- only a fixed stack of
    /// bands and subtotals -- so there is no cursor to move.
    #[test]
    fn the_scroll_keys_work_on_every_list_in_the_app() {
        /// A screen key, and the cursor that screen scrolls.
        type ScreenCursor = (char, fn(&App) -> usize);

        let screens: [ScreenCursor; 7] = [
            ('2', |app| app.cash.selected_index()),
            ('3', |app| app.credit.selected_index()),
            ('4', |app| app.savings.selected_index()),
            ('5', |app| app.planning.selected_index()),
            ('7', |app| app.funds.selected_index()),
            ('6', |app| app.recurring_goal.selected_index()),
            ('9', |app| app.recurring_txn.selected_index()),
        ];
        for (key, index) in screens {
            let mut app = app_with_two_rows_on_every_list();
            press(&mut app, KeyCode::Char(key));
            press(&mut app, KeyCode::Home);
            let first = index(&app);
            press(&mut app, KeyCode::End);
            let last = index(&app);
            press(&mut app, KeyCode::Home);
            assert_eq!(index(&app), first, "Home does not work on screen {key}");
            assert!(
                last > first,
                "End does not work on screen {key}: {first} -> {last}"
            );
            press(&mut app, KeyCode::Down);
            press(&mut app, KeyCode::Up);
            assert_eq!(index(&app), first, "↑/↓ do not work on screen {key}");
        }
    }

    /// Two rows on all seven lists, which is what makes the test above mean
    /// anything: over a list of one row `End` lands where `Home` did, so a
    /// screen that never calls `cursor::scroll_key` would pass just as well as
    /// one that does. `app()` already fills the two ledgers, Savings and
    /// Planning; the two recurring screens and Funds start empty and are
    /// filled here -- `app()` itself holds no investment account, which is
    /// what leaves Funds empty in every other fixture in this file.
    ///
    /// Filling Funds is also what gives the demo sweeps below a figure and a
    /// name on screen 7 to check for.
    fn app_with_two_rows_on_every_list() -> App {
        let mut app = app();
        let broker = account::insert(
            &app.db,
            "BRK",
            "Holdings",
            account::Kind::Investment,
            0,
            Some(account::TaxTreatment::Taxable),
        )
        .unwrap();
        holding::insert(&app.db, broker, "USM", Cents::from_dollars(9_000)).unwrap();
        holding::insert(&app.db, broker, "USB", Cents::from_dollars(4_000)).unwrap();
        account::set_retirement(&app.db, broker, true).unwrap();
        let plan = crate::db::retirement_plan::Plan {
            everyday: Cents::from_dollars(50_000),
            ..crate::test_support::retirement_plan()
        };
        crate::db::retirement_plan::set(&app.db, &plan).unwrap();
        // Derived from the fixture's day, for `app_with_mixes`' reason. An age
        // is what puts screen 8's tax-free target and its shortfall on the
        // screen for the sweeps to check.
        let birth = today().with_year(today().year() - 37).unwrap();
        setting::set(&app.db, key::BIRTH_DATE, birth).unwrap();
        let checking = account::list(&app.db).unwrap()[0].id;
        for (name, day_of_month) in [("Utilities", 1), ("Gym", 15)] {
            recurring_txn::insert(
                &app.db,
                &recurring_txn::NewRecurringTxn {
                    description: name.to_string(),
                    cents: Cents::from_dollars(-100),
                    account_id: checking,
                    to_account_id: None,
                    cadence: recurring_txn::Cadence::Monthly,
                    anchor_date: day(2026, 8, day_of_month),
                    horizon: None,
                },
            )
            .unwrap();
            recurring_goal::insert(
                &app.db,
                &recurring_goal::NewEntry {
                    name: name.to_string(),
                    month: 9,
                    base_cents: Cents::from_dollars(128),
                    taxed: false,
                    cadence: recurring_goal::Cadence::Annual,
                },
            )
            .unwrap();
        }
        app.reload().unwrap();
        app
    }

    /// `←`/`→` mean the same thing on every date field the app has: step it a
    /// day. On a form they arrive through the shared choice keys, which is
    /// what makes the account selector beside them the thing they must not
    /// touch.
    #[test]
    fn the_arrow_keys_step_a_forms_date_field_by_a_day() {
        let mut app = app();
        press(&mut app, KeyCode::Char('2'));
        press(&mut app, KeyCode::Char('a'));
        focus(&mut app, TxnField::Date);

        press(&mut app, KeyCode::Right);
        assert_eq!(
            form(&app).display(TxnField::Date).plain_text(),
            "2026-08-16"
        );
        press(&mut app, KeyCode::Left);
        press(&mut app, KeyCode::Left);
        assert_eq!(
            form(&app).display(TxnField::Date).plain_text(),
            "2026-08-14"
        );
        assert_eq!(
            form(&app).display(TxnField::Account).plain_text(),
            "CHK — Everyday",
            "the account selector sits on its own field"
        );
    }

    /// The worksheet answers its own keys rather than going through
    /// `form_key`, so its date needs the arrows wiring separately -- and the
    /// two focuses that take digits must stay untouched by them.
    #[test]
    fn the_arrow_keys_step_the_worksheet_date_by_a_day() {
        let mut app = app();
        press(&mut app, KeyCode::Char('4'));
        press(&mut app, KeyCode::Char('P'));
        press(&mut app, KeyCode::Tab);

        press(&mut app, KeyCode::Right);
        let sheet = worksheet(&app);
        assert_eq!(sheet.focus(), worksheet_screen::Focus::Date);
        assert_eq!(sheet.date_text(), "2026-08-16");

        press(&mut app, KeyCode::Left);
        press(&mut app, KeyCode::Left);
        let sheet = worksheet(&app);
        assert_eq!(sheet.date_text(), "2026-08-14");
    }

    /// `t`'s confirmation is one date field, and it is the date every payday
    /// transfer is stamped with.
    #[test]
    fn the_arrow_keys_step_the_transfer_confirmations_date_by_a_day() {
        let mut app = planning_app();
        press(&mut app, KeyCode::Char('5'));
        press(&mut app, KeyCode::Char('t'));

        press(&mut app, KeyCode::Right);
        let confirm = plan_transfers(&app);
        let stepped = confirm.commit().unwrap();

        press(&mut app, KeyCode::Left);
        press(&mut app, KeyCode::Left);
        let confirm = plan_transfers(&app);
        assert_eq!(
            confirm.commit().unwrap(),
            stepped - chrono::TimeDelta::days(2)
        );
    }

    /// Shift with an arrow is the same nudge with a bigger step wherever
    /// there is a date, not a scrub-only trick. On a form it arrives through
    /// the shared `form_key`, so this pins the one handler that answers every
    /// field-driven modal in the app.
    #[test]
    fn shift_and_an_arrow_step_a_forms_date_a_week() {
        let mut app = app();
        press(&mut app, KeyCode::Char('2'));
        press(&mut app, KeyCode::Char('a'));
        focus(&mut app, TxnField::Date);

        shift_press(&mut app, KeyCode::Right);
        assert_eq!(
            form(&app).display(TxnField::Date).plain_text(),
            "2026-08-22"
        );

        shift_press(&mut app, KeyCode::Left);
        shift_press(&mut app, KeyCode::Left);
        assert_eq!(
            form(&app).display(TxnField::Date).plain_text(),
            "2026-08-08"
        );
    }

    /// A selector has no week to move, so Shift moves it one choice rather
    /// than nothing: a modified arrow the terminal delivers and the app drops
    /// is a dead key with nothing on screen to say why.
    #[test]
    fn shift_and_an_arrow_move_a_selector_one_choice() {
        let mut app = app();
        press(&mut app, KeyCode::Char('2'));
        press(&mut app, KeyCode::Char('a'));
        focus(&mut app, TxnField::Account);

        let first = form(&app).display(TxnField::Account).plain_text();
        shift_press(&mut app, KeyCode::Right);
        let second = form(&app).display(TxnField::Account).plain_text();
        shift_press(&mut app, KeyCode::Left);

        assert_ne!(first, second);
        assert_eq!(form(&app).display(TxnField::Account).plain_text(), first);
    }

    /// The worksheet answers its own keys rather than going through
    /// `form_key`, so its date takes the modifier separately.
    #[test]
    fn shift_and_an_arrow_step_the_worksheet_date_a_week() {
        let mut app = app();
        press(&mut app, KeyCode::Char('4'));
        press(&mut app, KeyCode::Char('P'));
        press(&mut app, KeyCode::Tab);

        shift_press(&mut app, KeyCode::Right);
        let sheet = worksheet(&app);
        assert_eq!(sheet.date_text(), "2026-08-22");

        shift_press(&mut app, KeyCode::Left);
        shift_press(&mut app, KeyCode::Left);
        let sheet = worksheet(&app);
        assert_eq!(sheet.date_text(), "2026-08-08");
    }

    /// `t`'s confirmation answers its own keys too, and its date is the one
    /// every payday transfer is stamped with.
    #[test]
    fn shift_and_an_arrow_step_the_transfer_confirmations_date_a_week() {
        let mut app = planning_app();
        press(&mut app, KeyCode::Char('5'));
        press(&mut app, KeyCode::Char('t'));

        let confirm = plan_transfers(&app);
        let opened = confirm.commit().unwrap();

        shift_press(&mut app, KeyCode::Right);
        let confirm = plan_transfers(&app);
        assert_eq!(
            confirm.commit().unwrap(),
            opened + chrono::TimeDelta::days(7)
        );
    }
}
