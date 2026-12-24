use super::cursor::{Cursor, Viewport};
use super::month::{MonthCycle, YearMonth};
use super::search::{Search, SearchBox};
use crate::calc::Paydays;
use crate::db::account::Account;
use crate::db::{AccountId, GoalId};
use crate::goal::Funding;
use crate::money::Cents;
use crate::rate::Percent;
use crate::savings::Row;
use anyhow::Result;
use chrono::NaiveDate;
use jluszcz_finance_utils::impl_scroll;

/// The Savings screen's view state: one flat list of every open goal, which
/// container it is filtered to, and where the cursor sits.
///
/// Holds no `Db` and no ratatui, exactly as `Ledger` does not: `App` runs the
/// queries and hands the results in.
pub struct Savings {
    accounts: Vec<Account>,
    containers: Vec<AccountId>,
    /// `None` is the All filter. Deliberately an id and not an index into
    /// `containers`, which `App` re-queries on every reload.
    container: Option<AccountId>,
    excess: Vec<(AccountId, Cents)>,
    /// What each container owes checking, beside its remainder rather than
    /// in it: that money is not there to allocate.
    owed: Vec<(AccountId, Cents)>,
    all: Vec<Row>,
    /// The months `[` and `]` cycle through: every month the dated goals
    /// span, rebuilt whenever the goals are.
    month: MonthCycle<YearMonth>,
    /// `F`: only the goals `f` has marked.
    favorites_only: bool,
    /// Indices into `all` that survive the container filter, the month, the
    /// favorites filter, and the search.
    visible: Vec<usize>,
    search: SearchBox,
    cursor: Cursor,
    today: NaiveDate,
}

impl Savings {
    pub fn new(accounts: Vec<Account>, today: NaiveDate) -> Savings {
        Savings {
            accounts,
            containers: Vec::new(),
            container: None,
            excess: Vec::new(),
            owed: Vec::new(),
            all: Vec::new(),
            month: MonthCycle::new(Vec::new(), YearMonth::of(today)),
            favorites_only: false,
            visible: Vec::new(),
            search: SearchBox::new(),
            cursor: Cursor::new(),
            today,
        }
    }

    /// Take every open goal, in `goal::all_with_balances` order, and build the
    /// derived columns once.
    ///
    /// Every column that asks "how far along is this goal" reads `target`, so
    /// a taxed goal is measured against what the item costs at the register.
    ///
    /// `paydays` arrives with the goals rather than being held on the type,
    /// the way the cadence reaches `RecurringGoals::set_entries`: the paycheck
    /// rule, the payday batches and the cadence setting all change inside a
    /// session, and a copy taken at startup would leave `$/Pay` dividing by a
    /// runway the rest of the app had moved off.
    pub fn set_goals(&mut self, goals: Vec<Funding>, paydays: Paydays) -> Result<()> {
        self.all = crate::savings::rows(goals, &self.accounts, self.today, paydays)?;
        self.rebuild_months();
        self.refilter();
        Ok(())
    }

    /// Take a refreshed account list, for the names the rows carry.
    ///
    /// The container filter is an id rather than an index, so nothing here
    /// has to be carried across -- unlike the ledgers', which is a position.
    /// The rows cache their container's name, so `App` re-sets the goals
    /// after this rather than the other way round.
    pub fn set_accounts(&mut self, accounts: Vec<Account>) {
        self.accounts = accounts;
    }

    pub fn set_containers(&mut self, containers: Vec<AccountId>) {
        self.containers = containers;
        self.refilter();
    }

    pub fn set_excess(&mut self, excess: Vec<(AccountId, Cents)>) {
        self.excess = excess;
    }

    pub fn excess(&self) -> &[(AccountId, Cents)] {
        &self.excess
    }

    pub fn set_owed(&mut self, owed: Vec<(AccountId, Cents)>) {
        self.owed = owed;
    }

    pub fn owed_by(&self, container: AccountId) -> Cents {
        self.owed
            .iter()
            .find(|(id, _)| *id == container)
            .map_or(Cents::ZERO, |(_, cents)| *cents)
    }

    /// A container as the `Unallocated` footer names it: colored, like every
    /// other account this screen draws.
    ///
    /// Not `account_name` below, which is bare text: the footer is the one
    /// line on the screen that says which container a remainder belongs to,
    /// and the column that says the same thing about a goal is colored two
    /// rows above it.
    pub fn container_account(&self, id: AccountId) -> super::Account {
        super::Account::named(&self.accounts, id)
    }

    /// The container's name as text, for the two callers that cannot take an
    /// `Account`, both of them filling `AllocationForm`'s `container_name`,
    /// which draws into the Allocation modal's body: `App::open_allocate`'s
    /// prefill, and `App::open_history`, which hands the name to `History` so
    /// that modal's `e` can build the same form without going back to the
    /// Savings rows. It is a residual, listed with its reason in
    /// `src/tui/AGENTS.md`'s account-color section -- `AllocationForm` is
    /// outside this guarantee.
    pub fn account_name(&self, id: AccountId) -> &str {
        self.accounts
            .iter()
            .find(|a| a.id == id)
            .map_or("?", |a| a.name.as_str())
    }

    /// `Tab`: All -> each container in `goal::containers` order -> All.
    pub fn next_container(&mut self) {
        self.container = match self.container {
            None => self.containers.first().copied(),
            Some(current) => match self.containers.iter().position(|id| *id == current) {
                Some(i) if i + 1 < self.containers.len() => Some(self.containers[i + 1]),
                _ => None,
            },
        };
        self.refilter();
    }

    /// `BackTab`: the same cycle the other way -- All -> the last container
    /// in `goal::containers` order -> its predecessor -> All.
    pub fn previous_container(&mut self) {
        self.container = match self.container {
            None => self.containers.last().copied(),
            Some(current) => match self.containers.iter().position(|id| *id == current) {
                Some(i) if i > 0 => Some(self.containers[i - 1]),
                _ => None,
            },
        };
        self.refilter();
    }

    pub fn selected_container(&self) -> Option<AccountId> {
        self.container
    }

    /// The months `[` and `]` step through: every month from the earliest
    /// `goal_date` to the latest, and where a step out of All enters.
    ///
    /// Empty months are kept, so the cycle is one unbroken calendar rather
    /// than a list that skips. Stepping enters at today's month, or at
    /// whichever end of the span is nearer when today falls outside it --
    /// every goal being dated next year is a filter that should still open
    /// somewhere real. No dated goals at all leaves the cycle empty, and an
    /// empty cycle cannot be stepped out of All.
    fn rebuild_months(&mut self) {
        let dated = || self.all.iter().filter_map(|row| row.goal_date);
        let today = YearMonth::of(self.today);
        let (Some(first), Some(last)) = (dated().min(), dated().max()) else {
            self.month.set_months(Vec::new(), today);
            return;
        };
        let (first, last) = (YearMonth::of(first), YearMonth::of(last));
        self.month
            .set_months(YearMonth::range(first, last), today.clamp(first, last));
    }

    /// `]`: forward a month, the last dated month wrapping to the first.
    pub fn next_month(&mut self) {
        self.month.next();
        self.refilter();
    }

    /// `[`: back a month, the first dated month wrapping to the last.
    pub fn previous_month(&mut self) {
        self.month.previous();
        self.refilter();
    }

    /// `F`: narrow to the marked goals, or widen back out of them.
    pub fn toggle_favorites_only(&mut self) {
        self.favorites_only = !self.favorites_only;
        self.refilter();
    }

    pub fn favorites_only(&self) -> bool {
        self.favorites_only
    }

    /// `Esc`: show every goal again, undated ones included -- every filter
    /// at once, whichever of them is set. The screen narrows three ways and
    /// the title shows them side by side, so one key that clears whatever is
    /// there is a reflex where "Esc means month, Tab back around to All"
    /// asks the owner to remember which of them narrowed the list they are
    /// looking at.
    pub fn clear_filters(&mut self) {
        self.container = None;
        self.month.clear();
        self.favorites_only = false;
        self.refilter();
    }

    pub fn selected_month(&self) -> Option<YearMonth> {
        self.month.selected()
    }

    /// The container a new goal or a worksheet defaults to: the `Tab` filter,
    /// or the first container when it is All.
    pub fn default_container(&self) -> Option<AccountId> {
        self.container.or_else(|| self.containers.first().copied())
    }

    pub fn rows(&self) -> Vec<&Row> {
        self.visible.iter().map(|i| &self.all[*i]).collect()
    }

    pub fn selected(&self) -> Option<&Row> {
        self.visible.get(self.cursor.index()).map(|i| &self.all[*i])
    }

    /// Whether the selected goal's container holds another open goal to move
    /// value to -- over every goal, since a filter hides none of them from `t`.
    pub fn selected_has_sibling(&self) -> bool {
        self.selected().is_some_and(|row| {
            self.all.iter().any(|other| {
                other.goal_id != row.goal_id && other.container.id() == row.container.id()
            })
        })
    }

    /// Whether the selected goal has a place to move in: only an undated goal
    /// is ordered by hand, and only over a list no search is narrowing.
    pub fn selected_is_movable(&self) -> bool {
        self.search().is_empty() && self.selected().is_some_and(|row| row.goal_date.is_none())
    }

    /// A goal by id, whether or not the filters leave it on screen: the goal
    /// panel edits the very fields they narrow by, so its own goal can leave
    /// the visible rows while it is open.
    pub fn goal(&self, id: GoalId) -> Option<&Row> {
        self.all.iter().find(|row| row.goal_id == id)
    }

    /// Put the cursor on a goal by id, leaving it where it is if the goal is
    /// not among the visible rows.
    ///
    /// By id and not by index, for the one caller that needs it: `Shift`+`↑`/`↓`
    /// reorder the rows under the cursor, so the index it held before the
    /// move names a different goal after it.
    pub fn select_goal(&mut self, id: GoalId) {
        if let Some(index) = self.visible.iter().position(|i| self.all[*i].goal_id == id) {
            self.cursor.select(index);
        }
    }

    /// The container, the month, the favorites, the needle -- and what the goals still
    /// showing come to each payday.
    ///
    /// **The figure follows every filter**, which is the opposite call the
    /// Recurring Goals title makes and for the opposite reason: there a total
    /// is a fact about the whole year, here it answers "what do *these* goals
    /// cost me a paycheck", and narrowing to a container or a month is asking
    /// that of the container or the month. It is the `$/Pay` column footed,
    /// so it counts exactly what the column shows -- an undated goal has no
    /// runway and a met one needs nothing, and neither carries a figure.
    ///
    /// Omitted rather than drawn as `$0` when no visible goal carries one at
    /// all, for the reason the column draws an em dash instead of a zero.
    pub fn title(&self) -> Label {
        let mut title = match self.container {
            None => Label::plain("Savings · All"),
            Some(id) => {
                Label::plain("Savings · ").account(super::Account::named(&self.accounts, id))
            }
        };
        if let Some(month) = self.month.selected() {
            title = title.text(format!(" · {}", month.label()));
        }
        if self.favorites_only {
            title = title.text(" · Favorites");
        }
        if !self.search().is_empty() {
            title = title.text(format!(" · /{}", self.search()));
        }
        let per_paycheck: Cents = self.rows().iter().filter_map(|r| r.per_paycheck).sum();
        if per_paycheck != Cents::ZERO {
            title = title.text(format!(
                " · ${}/paycheck",
                crate::demo::whole_figure(per_paycheck)
            ));
        }
        title
    }
}

impl Search for Savings {
    fn search_box(&self) -> &SearchBox {
        &self.search
    }

    fn search_box_mut(&mut self) -> &mut SearchBox {
        &mut self.search
    }

    /// The container filter, the month, the favorites, and the search, in one
    /// pass — so the four cannot narrow to different lists. Also the hook
    /// `Tab`, `[`/`]` and `F` call when they move.
    ///
    /// A row answers to its name and to the two figures it is *about*. `%` and
    /// `$/Pay` are derived from those two and are deliberately not offered:
    /// a needle reaching a readout would narrow through a column nobody was
    /// searching. The date is not offered either — `[`/`]` is its filter.
    fn refilter(&mut self) {
        let matcher = self.matcher();
        let container = self.container;
        let month = self.month.selected();
        let favorites_only = self.favorites_only;
        self.visible = self
            .all
            .iter()
            .enumerate()
            .filter(|(_, row)| container.is_none_or(|id| row.container.id() == id))
            // A goal with no date belongs to no month, so a month filter
            // drops it: All is the only place it can be seen.
            .filter(|(_, row)| month.is_none_or(|m| row.goal_date.is_some_and(|d| m.contains(d))))
            .filter(|(_, row)| !favorites_only || row.favorite)
            .filter(|(_, row)| matcher.matches(&row.name, &[row.current, row.goal]))
            .map(|(i, _)| i)
            .collect();
        self.cursor.clamp(self.visible.len());
    }
}

impl_scroll!(Savings, visible);

use super::{Chrome, Label, account_cell, label_line, render_table, right_header, whole_amount};
use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line as TextLine, Span};
use ratatui::widgets::{Block, Cell, Paragraph, Row as TableRow};

/// A right-aligned cell, or an em dash where the sheet leaves the cell blank.
fn optional(text: Option<String>) -> Cell<'static> {
    Cell::from(TextLine::from(text.unwrap_or_else(|| "—".to_string())).right_aligned())
}

/// How funded a goal is, on [`super::style::percent_color`]'s ramp.
///
/// A goal with no positive target has no percentage to place on the ramp, so
/// it stays the plain em dash rather than being colored as if it were at zero.
fn percent(percent: Option<Percent>) -> Cell<'static> {
    match percent {
        Some(p) => super::tinted(
            TextLine::from(format!("{}%", p.0)).right_aligned(),
            Some(super::style::percent_color(p)),
        ),
        None => optional(None),
    }
}

/// The goal date, marked when the goal is past it and still short.
fn goal_date(row: &Row) -> Option<String> {
    row.goal_date
        .map(|d| format!("{d}{}", if row.expired { "!" } else { "" }))
}

/// One flat list of every open goal, with the container reconciliation below.
///
/// Every money figure here is whole dollars: the table's columns through
/// [`super::whole_amount`], and the reconciliation through
/// [`crate::savings::unallocated`]. A container can sit a few cents out for
/// months, and that drift is a digit of noise beside balances in the
/// thousands -- a footer reading `0` is the footer saying there is nothing
/// there worth placing by hand.
///
/// Returns the [`Viewport`] it drew — the height `PageUp` and `PageDown` move
/// by, and the row the next draw starts from — which `App` records on the
/// `Savings`.
pub(super) fn render(frame: &mut Frame, area: Rect, savings: &Savings) -> Viewport {
    let [table_area, footer_area] =
        Layout::vertical([Constraint::Min(1), Constraint::Length(3)]).areas(area);

    // The band is the *row's* style rather than any cell's, which is the one
    // place a color may cover padding: it is the row that is marked, so a
    // band stopping at the last glyph of each column would read as seven
    // marks. Every cell patches over it, so the account tint and the funding
    // ramp are untouched -- and the bold is what survives the cursor's
    // `REVERSED`, which swaps the band's two halves away.
    let band = super::style::favorite().add_modifier(Modifier::BOLD);
    let rows: Vec<TableRow> = savings
        .rows()
        .iter()
        .map(|r| {
            TableRow::new(vec![
                account_cell(&r.container),
                Cell::from(crate::demo::text(&r.name).into_owned()),
                whole_amount(r.current),
                whole_amount(r.goal),
                percent(r.percent),
                optional(goal_date(r)),
                optional(r.per_paycheck.map(crate::demo::whole_figure)),
            ])
            .style(if r.favorite { band } else { Style::default() })
        })
        .collect();

    // Every column but the two names is right-aligned, so every header but
    // those two is too.
    let header = TableRow::new(vec![
        Cell::from("Account"),
        Cell::from("Goal"),
        right_header("Current"),
        right_header("Goal"),
        right_header("%"),
        right_header("Goal Date"),
        right_header("$/Pay"),
    ])
    .style(Style::default().add_modifier(Modifier::BOLD));
    // `Account` holds the longest container name (`Brokerage`) and a gap.
    // The money columns pay for most of it out of padding they never used --
    // a whole-dollar amount runs to ten characters -- and `Goal` gives up the
    // last one. `Goal Date` cannot help: it is a ten-character date plus the
    // overdue marker.
    let widths = [
        Constraint::Length(11),
        Constraint::Min(17),
        Constraint::Length(10),
        Constraint::Length(10),
        Constraint::Length(4),
        Constraint::Length(11),
        Constraint::Length(7),
    ];
    let viewport = render_table(
        frame,
        table_area,
        savings,
        Chrome::titled(label_line(&savings.title())).header(header),
        &widths,
        rows,
        savings.rows().len(),
    );

    let mut spans: Vec<Span<'static>> = Vec::new();
    for (id, excess) in savings.excess() {
        if !spans.is_empty() {
            spans.push(Span::raw(" · "));
        }
        // The color is chosen from the truncated figure, so the sign it reads
        // and the sign the reader reads are the same one: a container sitting
        // at -$0.23 shows a plain `0`, not a red `-0`. The figure itself keeps
        // its cents until `truncated_figure`, which drops them past the key a
        // demo scrambles on -- truncating first would draw a remainder
        // unrelated to the one the same figure draws in full.
        let whole = crate::savings::unallocated(*excess);
        spans.extend(label_line(&Label::default().account(savings.container_account(*id))).spans);
        spans.push(Span::raw(" "));
        spans.push(Span::styled(
            crate::demo::truncated_figure(*excess),
            match super::style::amount_color(whole) {
                Some(color) => Style::default().fg(color),
                None => Style::default(),
            },
        ));
        let owed = savings.owed_by(*id);
        // Whole dollars, as the figure is drawn: cents alone would read `0`.
        if owed.trunc_to_dollar() != Cents::ZERO {
            spans.push(Span::raw(format!(
                " ({} {})",
                crate::demo::truncated_figure(owed),
                crate::transfer::BACK_TO_CHECKING
            )));
        }
    }
    frame.render_widget(
        Paragraph::new(TextLine::from(spans)).block(Block::bordered().title("Unallocated")),
        footer_area,
    );

    viewport
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::GoalId;
    use crate::db::goal::Goal;
    use crate::goal::Funding;
    use crate::test_support::{cash, day};
    use crate::tui::MIN_WIDTH;
    use crate::tui::cursor::Scroll;
    use crate::tui::form::backspace_key;

    fn today() -> NaiveDate {
        day(2026, 8, 12)
    }

    fn accounts() -> Vec<Account> {
        vec![cash(1, "SAV"), cash(2, "BKR")]
    }

    /// `id` doubles as the sort key, so goals arrive in the order
    /// `all_with_balances` would return them.
    fn goal(
        id: i64,
        container: i64,
        name: &str,
        current: i64,
        target: i64,
        date: Option<NaiveDate>,
    ) -> Funding {
        Funding {
            goal: Goal {
                id: GoalId(id),
                name: name.to_string(),
                container_account_id: AccountId(container),
                base_cents: Cents(target),
                goal_date: date,
                recurring_goal_id: None,
                interest_eligible: true,
                closed: false,
                sort: id,
                favorite: false,
                taxed: false,
                floating: false,
                note: None,
            },
            current: Cents(current),
            target: Cents(target),
        }
    }

    /// The four rows of the design's screen mock, at its own today.
    fn savings() -> Savings {
        let mut savings = Savings::new(accounts(), today());
        savings.set_containers(vec![AccountId(1), AccountId(2)]);
        savings
            .set_goals(
                vec![
                    goal(1, 1, "Bill Payments", 1_300_000, 1_500_000, None),
                    goal(2, 1, "Apple Watch", 48_500, 50_000, Some(day(2026, 9, 1))),
                    goal(3, 1, "Dropbox", 0, 15_000, Some(day(2026, 9, 1))),
                    goal(4, 2, "Emergency Savings", 10_600_195, 10_000_000, None),
                ],
                Paydays::Cadence(26),
            )
            .unwrap();
        savings.set_excess(vec![(AccountId(1), Cents(23)), (AccountId(2), Cents::ZERO)]);
        savings
    }

    fn names(savings: &Savings) -> Vec<&str> {
        savings.rows().iter().map(|r| r.name.as_str()).collect()
    }

    /// Goals whose dates span August to October 2026, with today inside the
    /// span and one undated goal in each container.
    fn dated() -> Savings {
        let mut savings = Savings::new(accounts(), today());
        savings.set_containers(vec![AccountId(1), AccountId(2)]);
        savings
            .set_goals(
                vec![
                    goal(1, 1, "Bill Payments", 1_200_000, 1_500_000, None),
                    goal(2, 1, "Apple Watch", 49_100, 50_500, Some(day(2026, 8, 20))),
                    goal(3, 1, "Dropbox", 0, 12_800, Some(day(2026, 9, 1))),
                    goal(
                        4,
                        2,
                        "Emergency Savings",
                        10_600_195,
                        10_000_000,
                        Some(day(2026, 10, 15)),
                    ),
                    goal(5, 2, "Lego", 5_000, 20_000, Some(day(2026, 8, 3))),
                ],
                Paydays::Cadence(26),
            )
            .unwrap();
        savings
    }

    fn month(year: i32, month: u32) -> YearMonth {
        YearMonth::of(day(year, month, 1))
    }

    #[test]
    fn the_screen_opens_on_every_month() {
        assert_eq!(dated().selected_month(), None);
    }

    #[test]
    fn the_first_step_filters_to_todays_month() {
        let mut savings = dated();
        savings.next_month();
        assert_eq!(savings.selected_month(), Some(month(2026, 8)));
    }

    #[test]
    fn stepping_back_out_of_all_lands_on_the_same_month_as_stepping_forward() {
        let mut savings = dated();
        savings.previous_month();
        assert_eq!(savings.selected_month(), Some(month(2026, 8)));
    }

    /// The whole point of the filter: a goal with no date has no month to be
    /// shown under, so All is the only place it appears.
    #[test]
    fn a_goal_with_no_date_shows_only_in_all() {
        let mut savings = dated();
        assert!(names(&savings).contains(&"Bill Payments"));
        for _ in 0..3 {
            savings.next_month();
            assert!(!names(&savings).contains(&"Bill Payments"));
        }
    }

    #[test]
    fn a_month_shows_the_goals_dated_within_it() {
        let mut savings = dated();
        savings.next_month();
        assert_eq!(names(&savings), vec!["Apple Watch", "Lego"]);
    }

    /// The cycle is the span the dated goals cover, empty months included --
    /// not the set of months that happen to hold a goal.
    #[test]
    fn stepping_past_the_last_dated_month_wraps_to_the_first() {
        let mut savings = dated();
        for _ in 0..3 {
            savings.next_month();
        }
        assert_eq!(savings.selected_month(), Some(month(2026, 10)));
        savings.next_month();
        assert_eq!(savings.selected_month(), Some(month(2026, 8)));
    }

    #[test]
    fn stepping_before_the_first_dated_month_wraps_to_the_last() {
        let mut savings = dated();
        savings.next_month();
        savings.previous_month();
        assert_eq!(savings.selected_month(), Some(month(2026, 10)));
    }

    #[test]
    fn esc_shows_every_goal_again() {
        let mut savings = dated();
        savings.next_month();
        savings.clear_filters();
        assert_eq!(savings.selected_month(), None);
        assert_eq!(names(&savings).len(), 5);
    }

    /// The screen narrows two ways, and `Esc` is the one key out of either.
    #[test]
    fn esc_clears_the_container_filter() {
        let mut savings = dated();
        savings.next_container();
        assert_eq!(savings.selected_container(), Some(AccountId(1)));
        savings.clear_filters();
        assert_eq!(savings.selected_container(), None);
        assert_eq!(names(&savings).len(), 5);
    }

    #[test]
    fn esc_clears_the_container_and_the_month_in_one_press() {
        let mut savings = dated();
        savings.next_container();
        savings.next_month();
        assert_eq!(savings.selected_container(), Some(AccountId(1)));
        assert_eq!(savings.selected_month(), Some(month(2026, 8)));
        savings.clear_filters();
        assert_eq!(savings.selected_container(), None);
        assert_eq!(savings.selected_month(), None);
        assert_eq!(names(&savings).len(), 5);
    }

    /// `Esc` clears what the two filters narrowed and leaves the search
    /// alone: the box has its own `Esc`, and it is the same box the ledgers
    /// and the worksheet use.
    #[test]
    fn esc_leaves_the_search_alone() {
        let mut savings = dated();
        for c in "lego".chars() {
            savings.push_search(c);
        }
        savings.next_container();
        savings.clear_filters();
        assert_eq!(savings.search(), "lego");
        assert_eq!(names(&savings), vec!["Lego"]);
    }

    #[test]
    fn the_favorites_filter_narrows_with_the_other_filters_and_names_itself() {
        let mut goals = vec![
            goal(1, 1, "Bill Payments", 0, 10_000, None),
            goal(2, 1, "Apple Watch", 0, 10_000, None),
            goal(3, 2, "Lego", 0, 10_000, None),
        ];
        goals[1].goal.favorite = true;
        goals[2].goal.favorite = true;
        let mut savings = Savings::new(accounts(), today());
        savings.set_containers(vec![AccountId(1), AccountId(2)]);
        savings.set_goals(goals, Paydays::Cadence(26)).unwrap();

        savings.toggle_favorites_only();
        assert_eq!(names(&savings), vec!["Apple Watch", "Lego"]);
        assert!(savings.title().plain_text().contains("Favorites"));

        savings.next_container();
        assert_eq!(names(&savings), vec!["Apple Watch"]);

        savings.clear_filters();
        assert!(!savings.favorites_only());
        assert_eq!(names(&savings).len(), 3);
    }

    #[test]
    fn a_step_after_esc_re_enters_at_todays_month_not_the_one_left_behind() {
        let mut savings = dated();
        savings.next_month();
        savings.next_month();
        savings.clear_filters();
        savings.next_month();
        assert_eq!(savings.selected_month(), Some(month(2026, 8)));
    }

    /// Today is August 2026 and nothing is dated before September, so there
    /// is no August in the cycle to enter at.
    #[test]
    fn the_first_step_enters_at_the_nearest_month_when_today_is_outside_the_span() {
        let mut savings = savings();
        savings.next_month();
        assert_eq!(savings.selected_month(), Some(month(2026, 9)));
    }

    #[test]
    fn with_no_dated_goals_the_month_never_leaves_all() {
        let mut savings = Savings::new(accounts(), today());
        savings.set_containers(vec![AccountId(1)]);
        savings
            .set_goals(
                vec![goal(1, 1, "Bill Payments", 1_200_000, 1_500_000, None)],
                Paydays::Cadence(26),
            )
            .unwrap();
        savings.next_month();
        assert_eq!(savings.selected_month(), None);
        assert_eq!(names(&savings), vec!["Bill Payments"]);
    }

    #[test]
    fn the_month_narrows_within_the_container_filter() {
        let mut savings = dated();
        savings.next_container();
        savings.next_month();
        assert_eq!(names(&savings), vec!["Apple Watch"]);
    }

    #[test]
    fn the_month_narrows_within_the_search() {
        let mut savings = dated();
        for c in "lego".chars() {
            savings.push_search(c);
        }
        savings.next_month();
        assert_eq!(names(&savings), vec!["Lego"]);
    }

    /// The container slot already spells "All", so a second one beside it
    /// would read as a bug rather than as a filter that is off.
    #[test]
    fn the_title_names_the_month_only_once_one_is_selected() {
        let mut savings = dated();
        assert_eq!(
            savings.title().plain_text(),
            "Savings \u{b7} All \u{b7} $228/paycheck"
        );
        savings.next_month();
        assert_eq!(
            savings.title().plain_text(),
            "Savings \u{b7} All \u{b7} Aug 2026 \u{b7} $164/paycheck"
        );
    }

    #[test]
    fn tab_cycles_all_then_each_container_then_back_to_all() {
        let mut savings = savings();
        assert_eq!(savings.selected_container(), None);
        assert_eq!(names(&savings).len(), 4);

        savings.next_container();
        assert_eq!(savings.selected_container(), Some(AccountId(1)));
        assert_eq!(names(&savings), ["Bill Payments", "Apple Watch", "Dropbox"]);

        savings.next_container();
        assert_eq!(savings.selected_container(), Some(AccountId(2)));
        assert_eq!(names(&savings), ["Emergency Savings"]);

        savings.next_container();
        assert_eq!(savings.selected_container(), None, "Tab must return to All");
    }

    #[test]
    fn back_tab_cycles_all_then_each_container_in_reverse() {
        let mut savings = savings();

        savings.previous_container();
        assert_eq!(savings.selected_container(), Some(AccountId(2)));
        assert_eq!(names(&savings), ["Emergency Savings"]);

        savings.previous_container();
        assert_eq!(savings.selected_container(), Some(AccountId(1)));
        assert_eq!(names(&savings), ["Bill Payments", "Apple Watch", "Dropbox"]);

        savings.previous_container();
        assert_eq!(
            savings.selected_container(),
            None,
            "BackTab must return to All"
        );
        assert_eq!(names(&savings).len(), 4);
    }

    /// The two directions are one cycle, not two: whatever `Tab` reached,
    /// `BackTab` undoes.
    #[test]
    fn back_tab_undoes_a_tab_from_anywhere_in_the_container_cycle() {
        let mut savings = savings();
        for _ in 0..3 {
            let before = savings.selected_container();
            savings.next_container();
            savings.previous_container();
            assert_eq!(savings.selected_container(), before);
            savings.next_container();
        }
    }

    /// The containers come from the data on every reload. Storing the filter
    /// as an index would silently point at a different container if the list
    /// changed underneath it.
    #[test]
    fn a_container_filter_survives_the_container_list_being_requeried() {
        let mut savings = savings();
        savings.next_container();
        savings.next_container();
        assert_eq!(savings.selected_container(), Some(AccountId(2)));

        savings.set_containers(vec![AccountId(1), AccountId(2)]);
        assert_eq!(savings.selected_container(), Some(AccountId(2)));
        assert_eq!(names(&savings), ["Emergency Savings"]);
    }

    #[test]
    fn search_matches_names_case_insensitively_and_narrows_the_list() {
        let mut savings = savings();
        savings.begin_search();
        for c in "APP".chars() {
            savings.push_search(c);
        }
        assert_eq!(names(&savings), ["Apple Watch"]);

        savings.edit_search(backspace_key());
        savings.edit_search(backspace_key());
        savings.edit_search(backspace_key());
        assert_eq!(names(&savings).len(), 4);
    }

    /// The figure the row is *at*, typed without the separators the column
    /// draws.
    #[test]
    fn search_matches_a_goals_current_balance() {
        let mut savings = savings();
        savings.begin_search();
        for c in "485".chars() {
            savings.push_search(c);
        }
        assert_eq!(names(&savings), ["Apple Watch"]);
    }

    #[test]
    fn search_matches_a_goals_target() {
        let mut savings = savings();
        savings.begin_search();
        for c in "150.00".chars() {
            savings.push_search(c);
        }
        assert_eq!(names(&savings), ["Dropbox"]);
    }

    /// `%` and `$/Pay` are readouts derived from the two figures beside them,
    /// and a needle reaching them would hit rows through a column the owner
    /// was not searching. Apple Watch sits at 97%; nothing answers to it.
    #[test]
    fn search_does_not_reach_the_derived_columns() {
        let mut savings = savings();
        savings.begin_search();
        for c in "97".chars() {
            savings.push_search(c);
        }
        assert!(names(&savings).is_empty());
    }

    /// A selection left past the end would make `a`, `c` and `e` operate on
    /// nothing -- or, worse, on whatever later lands at that index.
    #[test]
    fn a_shrinking_filter_moves_the_selection_into_bounds() {
        let mut savings = savings();
        savings.select_last();
        assert_eq!(savings.selected().unwrap().name, "Emergency Savings");

        savings.begin_search();
        for c in "Dropbox".chars() {
            savings.push_search(c);
        }
        assert_eq!(savings.selected_index(), 0);
        assert_eq!(savings.selected().unwrap().name, "Dropbox");
    }

    #[test]
    fn an_empty_result_has_nothing_selected() {
        let mut savings = savings();
        savings.begin_search();
        for c in "zzz".chars() {
            savings.push_search(c);
        }
        assert!(savings.rows().is_empty());
        assert!(savings.selected().is_none());
    }

    /// Drawn at `MIN_WIDTH`, the narrowest terminal this screen is laid out
    /// for. The column widths must leave the right-aligned `Goal Date` cell
    /// room for a full `YYYY-MM-DD` (plus the `!` marker on an expired goal) -- a
    /// right-aligned cell that gets truncated loses its *leading* characters,
    /// so a shortfall here silently turns `2026-11-27` into a wrong year
    /// rather than an obviously-broken string.
    /// A demo scrambles the money and the goal name, and nothing else: the
    /// `%` column is a shape rather than a sum, and a goal's date is already
    /// the owner's own word for it.
    #[cfg(feature = "demo")]
    #[test]
    fn a_demo_scrambles_the_figures_and_keeps_the_percentages() {
        use jluszcz_finance_utils::tui::testing::draw_buffer;

        crate::demo::install_with_salt(7);
        let mut savings = savings();
        // A whole-dollar remainder, since the fixture's sub-dollar one is
        // truncated to `0` before the scramble ever sees it -- a footer
        // showing the fixture's own drift would pass this test by arithmetic
        // rather than by being scrambled.
        savings.set_excess(vec![(AccountId(1), Cents(250_000))]);
        let buffer = draw_buffer(MIN_WIDTH, 12, |frame| {
            render(frame, frame.area(), &savings);
        });
        let text: String = buffer.content.iter().map(|cell| cell.symbol()).collect();

        assert!(!text.contains("13,000"), "a balance survived: {text}");
        assert!(!text.contains("15,000"), "a target survived: {text}");
        assert!(
            !text.contains("2,500"),
            "the unallocated footer survived: {text}"
        );
        assert!(
            text.contains(&crate::demo::whole_figure(Cents(1_300_000))),
            "no scrambled balance found: {text}"
        );
        assert!(
            text.contains(&crate::demo::whole_figure(Cents(1_500_000))),
            "no scrambled target found: {text}"
        );
        assert!(
            text.contains(&crate::demo::whole_figure(Cents(250_000))),
            "no scrambled footer found: {text}"
        );
        assert!(text.contains("106%"), "the percentages must stay: {text}");
        assert!(
            !text.contains("Apple Watch"),
            "a goal name survived: {text}"
        );
        assert!(
            text.contains(&crate::demo::text("Apple Watch").to_string()),
            "no scrambled goal name found: {text}"
        );
        assert!(
            text.contains("2026-09-01"),
            "the goal dates must stay: {text}"
        );
    }

    /// One amount is one scrambled amount whatever precision it is drawn at.
    /// This screen drops the cents from every figure on it, and the cents are
    /// dropped *past* the key a demo scrambles on -- so a balance carrying
    /// them draws the dollars the ledger's own full figure draws, not a
    /// second figure keyed on the truncation. Asserted against
    /// `demo::figure`, the sink that keeps them, rather than against
    /// `whole_figure`, which would agree with itself however it was keyed.
    #[cfg(feature = "demo")]
    #[test]
    fn a_demo_draws_whole_dollars_as_the_full_figures_own_dollars() {
        use jluszcz_finance_utils::tui::testing::draw_buffer;

        crate::demo::install_with_salt(7);
        let mut savings = savings();
        savings.set_excess(vec![(AccountId(1), Cents(250_017))]);
        let buffer = draw_buffer(MIN_WIDTH, 12, |frame| {
            render(frame, frame.area(), &savings);
        });
        let text: String = buffer.content.iter().map(|cell| cell.symbol()).collect();

        // The fixture's Emergency Savings sits at $106,001.95.
        let dollars = |cents| {
            crate::demo::figure(cents)
                .split('.')
                .next()
                .unwrap()
                .to_string()
        };
        let balance = dollars(Cents(10_600_195));
        assert!(
            text.contains(&balance),
            "the balance column drew something other than {balance}: {text}"
        );
        let excess = dollars(Cents(250_017));
        assert!(
            text.contains(&excess),
            "the unallocated footer drew something other than {excess}: {text}"
        );
    }

    /// A needle is matched against the stored text, not against what the
    /// screen drew: a demo narrows a list by the owner's own vocabulary,
    /// exactly as it does by a real amount.
    #[cfg(feature = "demo")]
    #[test]
    fn a_demo_still_finds_a_goal_by_its_real_name() {
        crate::demo::install_with_salt(7);
        let mut savings = savings();
        savings.begin_search();
        for c in "Apple".chars() {
            savings.push_search(c);
        }
        assert_eq!(names(&savings), ["Apple Watch"]);
    }

    #[test]
    fn the_goal_date_column_is_not_truncated_at_the_minimum_width() {
        use jluszcz_finance_utils::tui::testing::draw_buffer;

        let mut savings = Savings::new(accounts(), today());
        savings.set_containers(vec![AccountId(1)]);
        savings
            .set_goals(
                vec![
                    goal(1, 1, "Future", 0, 10_000, Some(day(2026, 11, 27))),
                    goal(2, 1, "Late", 5_000, 10_000, Some(day(2026, 7, 1))),
                ],
                Paydays::Cadence(26),
            )
            .unwrap();

        let buffer = draw_buffer(MIN_WIDTH, 12, |frame| {
            render(frame, frame.area(), &savings);
        });

        let text: String = buffer.content.iter().map(|cell| cell.symbol()).collect();
        assert!(text.contains("2026-11-27"), "{text}");
        assert!(text.contains("2026-07-01!"), "{text}");
    }

    /// The Account column is tinted by the goal's *container*, which is the
    /// account it names. Tinting by `goal_id` -- the other id on the row --
    /// would give three goals in one container three colors and make the
    /// column say nothing.
    #[test]
    fn the_account_column_is_colored_by_the_container_not_the_goal() {
        use jluszcz_finance_utils::tui::testing::draw_buffer;

        let mut savings = Savings::new(accounts(), today());
        savings.set_containers(vec![AccountId(1), AccountId(2)]);
        savings
            .set_goals(
                vec![
                    goal(7, 1, "Lego", 0, 10_000, None),
                    goal(8, 2, "Emergency", 0, 10_000, None),
                ],
                Paydays::Cadence(26),
            )
            .unwrap();

        let buffer = draw_buffer(MIN_WIDTH, 8, |frame| {
            render(frame, frame.area(), &savings);
        });

        // Left border, then the two-column highlight symbol, then `Acct`.
        // Row 0 is the border, row 1 the header.
        assert_eq!(buffer[(3, 2)].symbol(), "R", "{:?}", buffer[(3, 2)]);
        assert_eq!(
            buffer[(3, 2)].fg,
            super::super::style::account_color(AccountId(1), None)
        );
        assert_eq!(buffer[(3, 3)].symbol(), "B", "{:?}", buffer[(3, 3)]);
        assert_eq!(
            buffer[(3, 3)].fg,
            super::super::style::account_color(AccountId(2), None)
        );
    }

    /// The ramp reaches the screen, and a goal with no percentage to place on
    /// it keeps the plain em dash -- coloring `--` would put an unfunded red
    /// on a goal that has no target rather than no money.
    #[test]
    fn the_percent_column_is_colored_by_the_funding_ramp() {
        use jluszcz_finance_utils::tui::testing::draw_buffer;
        use ratatui::style::Color;

        let mut savings = Savings::new(accounts(), today());
        savings.set_containers(vec![AccountId(1)]);
        savings
            .set_goals(
                vec![
                    goal(1, 1, "Empty", 0, 10_000, None),
                    goal(2, 1, "Funded", 10_000, 10_000, None),
                    goal(3, 1, "No target", 5_000, 0, None),
                ],
                Paydays::Cadence(26),
            )
            .unwrap();

        let buffer = draw_buffer(MIN_WIDTH, 9, |frame| {
            render(frame, frame.area(), &savings);
        });

        // The `%` sign ends each figure, so the cell before it is colored too;
        // finding the sign locates the column without restating the widths.
        let percent_sign = |y: u16| {
            (0..MIN_WIDTH)
                .find(|x| buffer[(*x, y)].symbol() == "%")
                .unwrap_or_else(|| panic!("no percent sign on row {y}"))
        };
        assert_eq!(
            buffer[(percent_sign(2), 2)].fg,
            super::super::style::percent_color(Percent::ZERO)
        );
        assert_eq!(
            buffer[(percent_sign(3), 3)].fg,
            super::super::style::percent_color(Percent::ONE_HUNDRED)
        );

        let dash = (0..MIN_WIDTH)
            .find(|x| buffer[(*x, 4)].symbol() == "—")
            .expect("the goal with no target renders an em dash");
        assert_eq!(buffer[(dash, 4)].fg, Color::Reset);
    }

    /// The same goal, marked. A helper rather than an eighth parameter on
    /// `goal`: every other test in this file is about a goal that is not
    /// favorited, and a `false` on each of them would say nothing.
    fn favorited(mut g: Funding) -> Funding {
        g.goal.favorite = true;
        g
    }

    /// The mark is a highlight and nothing else: it does not sort a goal up,
    /// and it does not survive a filter the goal itself would not.
    #[test]
    fn favoriting_a_goal_moves_it_nowhere() {
        let mut savings = Savings::new(accounts(), today());
        savings.set_containers(vec![AccountId(1), AccountId(2)]);
        savings
            .set_goals(
                vec![
                    goal(1, 1, "Bill Payments", 1_300_000, 1_500_000, None),
                    goal(2, 1, "Apple Watch", 48_500, 50_000, Some(day(2026, 9, 1))),
                    favorited(goal(3, 1, "Dropbox", 0, 15_000, Some(day(2026, 9, 1)))),
                    favorited(goal(
                        4,
                        2,
                        "Emergency Savings",
                        10_600_195,
                        10_000_000,
                        None,
                    )),
                ],
                Paydays::Cadence(26),
            )
            .unwrap();

        assert_eq!(
            names(&savings),
            vec![
                "Bill Payments",
                "Apple Watch",
                "Dropbox",
                "Emergency Savings"
            ]
        );

        savings.next_container();
        assert_eq!(
            names(&savings),
            vec!["Bill Payments", "Apple Watch", "Dropbox"],
            "a favorited goal in another container is still filtered out"
        );
    }

    /// The four-goal fixture with the third goal marked, drawn at
    /// `MIN_WIDTH`. Rows sit at `y = 2..6`, under the border and the header.
    fn banded() -> Savings {
        let mut savings = Savings::new(accounts(), today());
        savings.set_containers(vec![AccountId(1)]);
        savings
            .set_goals(
                vec![
                    goal(1, 1, "Bill Payments", 1_300_000, 1_500_000, None),
                    goal(2, 1, "Apple Watch", 48_500, 50_000, Some(day(2026, 9, 1))),
                    favorited(goal(3, 1, "Dropbox", 0, 15_000, Some(day(2026, 9, 1)))),
                ],
                Paydays::Cadence(26),
            )
            .unwrap();
        savings
    }

    /// Where a word starts on a drawn row. `column_of` and not `str::find`:
    /// the border is three bytes and one column, so a byte offset lands two
    /// columns right of the word asked for.
    fn word_at(buffer: &ratatui::buffer::Buffer, y: u16, word: &str) -> u16 {
        let line: String = (0..MIN_WIDTH).map(|x| buffer[(x, y)].symbol()).collect();
        super::super::column_of(&line, word)
    }

    fn band_buffer(savings: &Savings) -> ratatui::buffer::Buffer {
        use jluszcz_finance_utils::tui::testing::draw_buffer;

        draw_buffer(MIN_WIDTH, 9, |frame| {
            render(frame, frame.area(), savings);
        })
    }

    /// A band, not a tint: it runs the row's whole width, padding and gaps
    /// included, which is exactly what a cell-level color may never do.
    ///
    /// The row's whole width is a column short of the right border, which is
    /// `tui::GUTTER` -- the space the scroll indicator is read against. A
    /// band stopping there is the band running the row rather than the band
    /// falling short: what it may not do is leave a gap *inside* the row.
    #[test]
    fn a_favorited_row_is_banded_across_its_whole_width() {
        let buffer = band_buffer(&banded());
        // Inside the two borders. Row 4 is the third goal.
        for x in 1..MIN_WIDTH - 1 - super::super::GUTTER {
            assert_eq!(
                buffer[(x, 4)].bg,
                super::super::style::FAVORITE_BG,
                "column {x}: {:?}",
                buffer[(x, 4)]
            );
        }
    }

    /// A band on every row is a band nobody reads. Row 3 is the unmarked
    /// goal directly above the marked one.
    #[test]
    fn an_unfavorited_row_carries_no_band() {
        use ratatui::style::Color;

        let buffer = band_buffer(&banded());
        for x in 1..MIN_WIDTH - 1 {
            assert_eq!(
                buffer[(x, 3)].bg,
                Color::Reset,
                "column {x}: {:?}",
                buffer[(x, 3)]
            );
        }
    }

    /// The band is the row's base style and every cell patches over it, so
    /// the account tint and the funding ramp are unchanged by it -- the row
    /// still says which account and how funded, in the colors it always did.
    #[test]
    fn the_band_leaves_the_cell_colors_on_top_of_it() {
        let buffer = band_buffer(&banded());
        // Left border, then the two-column highlight symbol, then `Acct`.
        assert_eq!(buffer[(3, 4)].symbol(), "R", "{:?}", buffer[(3, 4)]);
        assert_eq!(
            buffer[(3, 4)].fg,
            super::super::style::account_color(AccountId(1), None)
        );

        let percent_sign = (0..MIN_WIDTH)
            .find(|x| buffer[(*x, 4)].symbol() == "%")
            .expect("the marked goal shows a percentage");
        assert_eq!(
            buffer[(percent_sign, 4)].fg,
            super::super::style::percent_color(Percent::ZERO)
        );
    }

    /// A cell the band alone colors takes the band's own foreground, or the
    /// row would be the terminal's default text on a fixed background --
    /// readable under one theme and invisible under the other.
    #[test]
    fn a_banded_cell_with_no_color_of_its_own_takes_the_bands_foreground() {
        let buffer = band_buffer(&banded());
        let name = word_at(&buffer, 4, "Dropbox");
        assert_eq!(buffer[(name, 4)].fg, super::super::style::FAVORITE_FG);
    }

    /// The cursor's `REVERSED` is patched over the row after its cells draw,
    /// so it swaps the band's two halves and a marked row under the cursor
    /// would otherwise be indistinguishable from any other cursor row. The
    /// bold is what survives the swap and keeps the mark readable there.
    #[test]
    fn a_favorited_row_under_the_cursor_is_still_marked() {
        let mut savings = banded();
        savings.select_last();
        let buffer = band_buffer(&savings);

        let cell = &buffer[(word_at(&buffer, 4, "Dropbox"), 4)];
        assert!(cell.modifier.contains(Modifier::REVERSED), "{cell:?}");
        assert!(cell.modifier.contains(Modifier::BOLD), "{cell:?}");
    }

    /// Every rendered line of the four-goal fixture, inside the border.
    fn drawn(savings: &Savings) -> Vec<String> {
        use jluszcz_finance_utils::tui::testing::draw_buffer;

        let buffer = draw_buffer(MIN_WIDTH, 12, |frame| {
            render(frame, frame.area(), savings);
        });
        (0..12)
            .map(|y| (0..MIN_WIDTH).map(|x| buffer[(x, y)].symbol()).collect())
            .collect()
    }

    /// Both ends of the widest row survive `MIN_WIDTH`: the longest container
    /// name in the `Account` column, and the longest goal name beside it.
    /// The `Account` column was paid for out of the money columns' padding,
    /// so this is the test that catches taking one character too many.
    #[test]
    fn the_widest_account_and_goal_names_are_whole_at_the_minimum_width() {
        let text = drawn(&savings()).join("\n");
        assert!(text.contains("Brokerage"), "{text}");
        assert!(text.contains("Emergency Savings"), "{text}");
    }

    /// A right-aligned column's header belongs over its own figures. Left
    /// over right, `Current` sat at the far side of a ten-wide column from
    /// every number in it, reading as a label for the goal name beside it.
    ///
    /// The Apple Watch row is the one with a figure in all five right-aligned
    /// columns, so it is the row every header is measured against.
    #[test]
    fn every_right_aligned_header_ends_where_its_own_column_does() {
        let lines = drawn(&savings());
        let header = super::super::ends_in_order(
            &lines[1],
            &[
                "Account",
                "Goal",
                "Current",
                "Goal",
                "%",
                "Goal Date",
                "$/Pay",
            ],
        );
        let row = super::super::ends_in_order(
            &lines[3],
            &[
                "Rainy Day",
                "Apple Watch",
                "485",
                "500",
                "97%",
                "2026-09-01",
                "8",
            ],
        );
        // The two name columns are left-aligned; the five after them are not.
        assert_eq!(
            header[2..],
            row[2..],
            "header {:?}\nrow    {:?}",
            lines[1],
            lines[3]
        );
    }

    /// Current, Goal and `$/Pay` drop the cents rather than rounding: the
    /// 13,000.00 balance reads 13,000 and the 106,001.95 one reads 106,001.
    #[test]
    fn the_money_columns_are_whole_dollars() {
        let text = drawn(&savings()).join("\n");
        assert!(text.contains("13,000"), "{text}");
        assert!(text.contains("106,001"), "{text}");
        assert!(!text.contains("13,000.00"), "{text}");
        assert!(!text.contains("106,001.95"), "{text}");
    }

    /// The footer drops its cents like every other figure on the screen, so
    /// the $0.23 a container sits at for months reads as the nothing it is.
    /// A remainder worth placing by hand is a whole-dollar figure, and that
    /// is what survives.
    #[test]
    fn the_unallocated_footer_truncates_sub_dollar_drift_to_nothing() {
        let text = drawn(&savings()).join("\n");
        assert!(text.contains("Rainy Day 0"), "{text}");
        assert!(!text.contains("0.23"), "the drift survived: {text}");
    }

    /// The cents go; the dollars do not.
    #[test]
    fn a_whole_dollar_remainder_reaches_the_footer_intact() {
        let mut savings = savings();
        savings.set_excess(vec![(AccountId(1), Cents(250_023))]);
        let text = drawn(&savings).join("\n");
        assert!(text.contains("Rainy Day 2,500"), "{text}");
    }

    #[test]
    fn the_footer_names_what_a_container_owes_checking_only_when_it_owes_a_dollar() {
        let mut savings = savings();
        savings.set_owed(vec![
            (AccountId(1), Cents(15_000)),
            (AccountId(2), Cents(23)),
        ]);
        let text = drawn(&savings).join("\n");
        assert!(
            text.contains("Rainy Day 0 (150 Back to Checking)"),
            "{text}"
        );
        assert_eq!(text.matches("Back to Checking").count(), 1, "{text}");
    }

    #[cfg(feature = "demo")]
    #[test]
    fn a_demo_scrambles_what_is_owed_and_keeps_the_words() {
        crate::demo::install_with_salt(7);
        let mut savings = savings();
        savings.set_owed(vec![(AccountId(1), Cents(15_000))]);
        let text = drawn(&savings).join("\n");
        let masked = crate::demo::truncated_figure(Cents(15_000));
        assert_ne!(masked, "150");
        assert!(
            text.contains(&format!("({masked} Back to Checking)")),
            "{text}"
        );
    }

    /// A marker saying "this container is within a dollar" would repeat the
    /// figure: a reconciled container reads `0`, and anything else reads as
    /// the amount it is out by.
    #[test]
    fn the_unallocated_footer_carries_no_marker() {
        let text = drawn(&savings()).join("\n");
        for marker in ["✓", "!"] {
            assert!(!text.contains(marker), "{marker} survived: {text}");
        }
    }

    /// The container is an account, and it is colored like every other
    /// account this screen names -- the `Account` column above says the same
    /// thing about a goal in the same color.
    #[test]
    fn the_unallocated_footer_colors_its_account_names() {
        let buffer = footer_buffer(&savings());
        let row = footer_row(&buffer);
        // `R` opens `Rainy Day` and `B` opens `Brokerage`; each is the first
        // of its letter on the line.
        let at = |needle: &str| {
            (0..MIN_WIDTH)
                .find(|x| buffer[(*x, row)].symbol() == needle)
                .map(|x| buffer[(x, row)].fg)
                .unwrap_or_else(|| panic!("no {needle} on the footer line"))
        };
        assert_eq!(
            at("R"),
            super::super::style::account_color(AccountId(1), None)
        );
        assert_eq!(
            at("B"),
            super::super::style::account_color(AccountId(2), None)
        );
    }

    /// A container allocated past what it holds is a real state -- a goal
    /// closed out to a figure the cash does not cover -- and it reads red,
    /// the color a negative takes on every other screen.
    #[test]
    fn a_negative_remainder_is_red_and_a_positive_one_is_not() {
        let mut savings = savings();
        savings.set_excess(vec![
            (AccountId(1), Cents(-250_000)),
            (AccountId(2), Cents(250_000)),
        ]);
        let buffer = footer_buffer(&savings);
        let row = footer_row(&buffer);
        let digit = |from: u16| {
            (from..MIN_WIDTH)
                .find(|x| buffer[(*x, row)].symbol() == "2")
                .expect("a figure on the footer line")
        };
        let negative = digit(0);
        assert_eq!(buffer[(negative, row)].fg, super::super::style::NEGATIVE);
        let positive = digit(negative + 1);
        assert_eq!(buffer[(positive, row)].fg, ratatui::style::Color::Reset);
    }

    /// Sub-dollar drift below zero loses its sign with its cents, so the
    /// figure and the color say the same thing: nothing is out.
    #[test]
    fn a_sub_dollar_negative_remainder_is_neither_signed_nor_red() {
        let mut savings = savings();
        savings.set_excess(vec![(AccountId(1), Cents(-23))]);
        let buffer = footer_buffer(&savings);
        let row = footer_row(&buffer);
        let zero = (0..MIN_WIDTH)
            .find(|x| buffer[(*x, row)].symbol() == "0")
            .expect("the truncated remainder");
        assert_eq!(buffer[(zero, row)].fg, ratatui::style::Color::Reset);
        let line: String = (0..MIN_WIDTH).map(|x| buffer[(x, row)].symbol()).collect();
        assert!(!line.contains("-0"), "{line}");
    }

    /// A goal's balance drops its cents before its color is chosen, exactly
    /// as the footer beneath it does. The cents a container collects land on
    /// its goals as well -- an interest share, an imported correction -- and
    /// a row the screen shows as `0` must not be painted as a debt.
    #[test]
    fn a_sub_dollar_negative_balance_is_neither_signed_nor_red() {
        let mut savings = savings();
        savings
            .set_goals(
                vec![goal(3, 1, "Dropbox", -23, 15_000, None)],
                Paydays::Cadence(26),
            )
            .unwrap();
        let buffer = band_buffer(&savings);
        // The `Current` column's figure: the first `0` past a name holding
        // no digit of its own.
        let zero = (0..MIN_WIDTH)
            .find(|x| buffer[(*x, 2)].symbol() == "0")
            .expect("the truncated balance");
        assert_eq!(buffer[(zero, 2)].fg, ratatui::style::Color::Reset);
        let line: String = (0..MIN_WIDTH).map(|x| buffer[(x, 2)].symbol()).collect();
        assert!(!line.contains("-0"), "{line}");
    }

    /// The drawn buffer, for the tests that read the footer's colors back
    /// rather than its text.
    fn footer_buffer(savings: &Savings) -> ratatui::buffer::Buffer {
        use jluszcz_finance_utils::tui::testing::draw_buffer;

        draw_buffer(MIN_WIDTH, 12, |frame| {
            render(frame, frame.area(), savings);
        })
    }

    /// The footer's one line of text, found by its border title rather than
    /// counted from the top -- the table above it owns every other row, and
    /// how tall that table is is not this test's business.
    fn footer_row(buffer: &ratatui::buffer::Buffer) -> u16 {
        let line = |y: u16| -> String { (0..MIN_WIDTH).map(|x| buffer[(x, y)].symbol()).collect() };
        (0..12)
            .find(|y| line(*y).contains("Unallocated"))
            .expect("the Unallocated footer")
            + 1
    }

    #[test]
    fn the_title_names_the_container_filter_and_the_search() {
        let mut savings = savings();
        assert_eq!(savings.title().plain_text(), "Savings · All · $83/paycheck");
        savings.next_container();
        assert_eq!(
            savings.title().plain_text(),
            "Savings · Rainy Day · $83/paycheck"
        );
        savings.begin_search();
        savings.push_search('D');
        assert_eq!(
            savings.title().plain_text(),
            "Savings · Rainy Day · /D · $75/paycheck"
        );
    }

    /// The `$/Pay` column footed, and it follows every filter -- narrowing to
    /// a container is asking what *that* container costs a payday.
    ///
    /// `Apple Watch` asks $8 and `Dropbox` $75 against the same date; the
    /// other two carry no figure at all, one undated and one already met.
    #[test]
    fn the_title_foots_the_per_paycheck_column_over_the_visible_rows() {
        let mut savings = savings();
        assert_eq!(savings.title().plain_text(), "Savings · All · $83/paycheck");

        savings.begin_search();
        savings.push_search('D');
        assert_eq!(names(&savings), vec!["Dropbox"]);
        assert_eq!(
            savings.title().plain_text(),
            "Savings · All · /D · $75/paycheck"
        );
    }

    /// The figure sits last in the title, past the filters, so a border that
    /// ran out of room would truncate the one thing on the line that is a
    /// figure. Every filter on at once, which is the widest this title gets.
    #[test]
    fn the_whole_title_fits_the_minimum_width() {
        use jluszcz_finance_utils::tui::testing::draw_buffer;

        let mut savings = dated();
        savings.next_container();
        savings.next_month();
        savings.begin_search();
        savings.push_search('a');
        let title = savings.title().plain_text();
        assert_eq!(title, "Savings · Rainy Day · Aug 2026 · /a · $14/paycheck");

        let buffer = draw_buffer(MIN_WIDTH, 12, |frame| {
            render(frame, frame.area(), &savings);
        });
        let border: String = (0..MIN_WIDTH).map(|x| buffer[(x, 0)].symbol()).collect();
        assert!(border.contains(&title), "{border}");
    }

    /// An undated goal and a met one contribute nothing, so a filter leaving
    /// only those says nothing rather than `$0/paycheck` -- the same call the
    /// column makes when it draws an em dash instead of a zero.
    #[test]
    fn a_filter_leaving_no_goal_asking_for_anything_drops_the_figure() {
        let mut savings = savings();
        savings.next_container();
        savings.next_container();
        assert_eq!(names(&savings), vec!["Emergency Savings"]);
        assert_eq!(savings.title().plain_text(), "Savings · Brokerage");
    }

    /// The container in the title is the same account the Account column
    /// names, so it is the same color there too -- a title is where a reader
    /// looks to find out which container they are in.
    #[test]
    fn the_savings_title_names_its_container_as_an_account() {
        let mut savings = Savings::new(accounts(), today());
        savings.set_containers(vec![AccountId(1), AccountId(2)]);
        savings.next_container();
        let title = savings.title();
        assert_eq!(title.plain_text(), "Savings · Rainy Day");
        assert_eq!(title.accounts().len(), 1);
        assert_eq!(title.accounts()[0].id(), AccountId(1));
    }

    /// `All` is not an account and takes no color: coloring it would make the
    /// unfiltered screen look like it was filtered to something.
    #[test]
    fn the_unfiltered_savings_title_names_no_account() {
        let savings = Savings::new(accounts(), today());
        assert_eq!(savings.title().plain_text(), "Savings · All");
        assert!(savings.title().accounts().is_empty());
    }
}
