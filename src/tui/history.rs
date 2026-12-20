//! One goal's panel: what the goal is, every allocation its balance is the sum
//! of, and how far along that puts it, with the writes that correct each.
//!
//! Nothing else on the screens reads an allocation back individually; the
//! report's Savings tab draws the same rows, read-only. They are
//! written by `a` on Savings, by every worksheet commit and by the import, and
//! before this the only way to reach one again was `U`, which deletes a whole
//! batch and only ever the most recent. A figure typed wrongly into a payday
//! four batches ago was fixed by posting an offsetting allocation beside it,
//! which leaves two rows where the owner meant one and makes the container's
//! history read as something that happened rather than as something that was
//! corrected.
//!
//! Named `History` and not `Allocations` because [`Modal::Allocation`] is
//! already the form that writes one, and two variants a letter apart would be
//! misread on sight.
//!
//! [`Modal::Allocation`]: super::modal::Modal::Allocation

use super::cursor::{Cursor, Viewport};
use super::goal_form::{AllocationForm, GoalForm};
use super::modal::Confirm;
use crate::db::goal::Allocation;
use crate::db::{AccountId, GoalId};
use crate::money::Cents;
use crate::rate::BasisPoints;
use crate::savings::Row as Goal;
use chrono::NaiveDate;
use jluszcz_finance_utils::impl_scroll;

/// The two halves of the panel, one of which has the highlight and so the keys.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(super) enum Half {
    Goal,
    Allocations,
}

/// Where the goal's editor was opened, which is where leaving it goes back to.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(super) enum Origin {
    /// `e` on the Savings screen, where an edit is one thing done in passing.
    Savings,
    /// `e` inside the panel.
    Panel,
}

/// Which of the four things the modal is doing.
///
/// The modes live inside the one type rather than as a second `Option<Modal>`
/// on `App`: nothing in the app opens a modal over a modal, and this does not
/// become the first thing that does. `Esc` then peels one layer at a time with
/// no flag anywhere saying what to return to.
pub(super) enum Mode {
    /// The panel being read, and the keys that act on the highlighted half.
    List,
    /// `e` on the goal: its fields, edited where the panel draws them.
    EditingGoal { form: GoalForm, from: Origin },
    /// `e` on an allocation: the row under the cursor, in the same form `a` on Savings writes
    /// with. Which row it writes back to is [`AllocationForm::target`]'s to
    /// say, read off the same field the border is.
    Editing(AllocationForm),
    /// `d`: the last chance to back out, drawn through the same
    /// `form::render_fields` call the top-level dialog uses. `label` is the
    /// row as this list describes it.
    Confirming { action: Confirm, label: String },
}

pub struct History {
    /// The goal as the Savings screen holds it, derived columns included, so
    /// the panel cannot quote a percentage the row behind it does not.
    goal: Goal,
    /// The name of the container the goal sits in -- carried so `e` can build
    /// its form without going back to the Savings screen. The pot that form
    /// divides is *not* carried: it is read fresh when the form opens, the way
    /// `a`'s is.
    container_name: String,
    /// The sales tax rate and the day, for the goal form.
    rate: Option<BasisPoints>,
    today: NaiveDate,
    rows: Vec<Allocation>,
    cursor: Cursor,
    half: Half,
    mode: Mode,
}

impl History {
    /// The panel opens on the **most recent** allocation. A correction is
    /// nearly always to a recent one, and a history long enough to scroll is
    /// one whose oldest row is the least likely thing being looked for.
    pub fn new(
        goal: Goal,
        container_name: &str,
        rate: Option<BasisPoints>,
        today: NaiveDate,
        rows: Vec<Allocation>,
    ) -> History {
        let mut cursor = Cursor::new();
        cursor.last(rows.len());
        History {
            goal,
            container_name: container_name.to_string(),
            rate,
            today,
            rows,
            cursor,
            half: Half::Allocations,
            mode: Mode::List,
        }
    }

    pub fn goal_id(&self) -> GoalId {
        self.goal.goal_id
    }

    pub fn goal_name(&self) -> &str {
        &self.goal.name
    }

    pub fn container(&self) -> AccountId {
        self.goal.container.id()
    }

    pub fn container_name(&self) -> &str {
        &self.container_name
    }

    /// The goal again after a write.
    pub fn set_goal(&mut self, goal: Goal) {
        self.goal = goal;
    }

    pub(super) fn half(&self) -> Half {
        self.half
    }

    pub(super) fn focus(&mut self, half: Half) {
        self.half = half;
    }

    /// Edit the goal, on fields prefilled from what is saved.
    pub(super) fn edit_goal(&mut self, from: Origin) {
        self.half = Half::Goal;
        self.mode = Mode::EditingGoal {
            form: self.saved(),
            from,
        };
    }

    /// Whether the goal's editor holds anything leaving it would lose.
    pub(super) fn has_unsaved_goal(&self) -> bool {
        matches!(&self.mode, Mode::EditingGoal { form, .. } if !form.matches(&self.saved()))
    }

    /// The goal's fields as they are saved. The same form the editor types
    /// into, so a goal reads the same before an edit as during one.
    fn saved(&self) -> GoalForm {
        GoalForm::of(&self.goal, self.rate, self.today)
    }

    /// How far along the goal is: what it holds -- the sum of the rows above,
    /// to the cent -- against the target, the percentage and the `$/Pay` its
    /// Savings row shows. The last two are left out where that row has none.
    pub fn progress(&self) -> String {
        let mut line = format!(
            "{} of {}",
            crate::demo::figure(self.total()),
            crate::demo::truncated_figure(self.goal.goal)
        );
        if let Some(percent) = self.goal.percent {
            line.push_str(&format!(" · {}%", percent.0));
        }
        if let Some(per_paycheck) = self.goal.per_paycheck {
            line.push_str(&format!(
                " · {} a paycheck",
                crate::demo::whole_figure(per_paycheck)
            ));
        }
        line
    }

    pub fn rows(&self) -> &[Allocation] {
        &self.rows
    }

    pub fn selected(&self) -> Option<&Allocation> {
        self.rows.get(self.cursor.index())
    }

    /// The rows again after a write, with the cursor clamped onto whatever
    /// list is left -- a delete takes the last row away from under it.
    pub fn set_rows(&mut self, rows: Vec<Allocation>) {
        self.rows = rows;
        self.cursor.clamp(self.rows.len());
    }

    /// What the rows come to, which *is* the goal's balance: `goal::balance`
    /// is `SUM(cents)` over exactly these rows, so an audit visibly adds up to
    /// the figure the Savings screen shows.
    pub fn total(&self) -> Cents {
        self.rows
            .iter()
            .fold(Cents::ZERO, |sum, row| sum + row.cents)
    }

    pub(super) fn mode(&self) -> &Mode {
        &self.mode
    }

    pub(super) fn mode_mut(&mut self) -> &mut Mode {
        &mut self.mode
    }

    pub(super) fn set_mode(&mut self, mode: Mode) {
        self.mode = mode;
    }

    /// One row as a confirmation dialog names it: the date, what it moved,
    /// and whatever was said about it.
    pub fn label(&self, row: &Allocation) -> String {
        format!(
            "{}  {}  {}",
            row.date,
            crate::demo::figure(row.cents),
            crate::description::render(row.note.as_deref().unwrap_or_default())
        )
    }

    pub fn title(&self) -> Label {
        if let Mode::EditingGoal { form, .. } = &self.mode {
            return form.title();
        }
        let keys = match self.half {
            Half::Goal => "e edit · ⇧↓ allocations · Esc close",
            Half::Allocations => "e edit · d delete · ⇧↑ goal · Esc close",
        };
        Label::plain(format!("{} — {keys}", crate::demo::text(&self.goal.name)))
    }
}

impl_scroll!(History, rows);

use super::form::FormFields;
use super::goal_form::{GOAL_FIELD_LINES, PANEL_WIDTH, render_goal_fields};
use super::widget::centered;
use super::{Chrome, Label, amount, label_line, render_table, right_header};
use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Margin, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::Line as TextLine;
use ratatui::widgets::{Block, Cell, Clear, Paragraph, Row};

/// The goal's fields, a rule, one row per allocation oldest first, and the
/// progress they come to. Returns the [`Viewport`] it drew: the height
/// `PageUp`/`PageDown` move by, and the row the next draw starts from.
pub(super) fn render(frame: &mut Frame, history: &mut History) -> Viewport {
    let area = centered(
        frame.area(),
        PANEL_WIDTH,
        frame.area().height.saturating_sub(4).max(12),
    );
    frame.render_widget(Clear, area);
    frame.render_widget(Block::bordered().title(label_line(&history.title())), area);
    let [goal_area, rule, rows_area, footer_area] = Layout::vertical([
        Constraint::Length(GOAL_FIELD_LINES),
        Constraint::Length(1),
        Constraint::Min(1),
        Constraint::Length(1),
    ])
    .areas(area.inner(Margin::new(1, 1)));

    match history.mode_mut() {
        Mode::EditingGoal { form, .. } => {
            let caret = form.caret();
            render_goal_fields(frame, goal_area, form, Some(caret));
        }
        _ => render_goal_fields(frame, goal_area, &history.saved(), None),
    }
    let history = &*history;
    let reading_goal = history.half == Half::Goal && matches!(history.mode, Mode::List);
    if reading_goal {
        // The cursor every list draws, over the whole half: `e` opens all of
        // these fields at once.
        frame.render_widget(
            Paragraph::new(">"),
            Rect {
                width: goal_area.width.min(1),
                height: goal_area.height.min(1),
                ..goal_area
            },
        );
        frame
            .buffer_mut()
            .set_style(goal_area, Style::default().add_modifier(Modifier::REVERSED));
    }
    // Joined to the border on both sides, so it is drawn a column past the
    // inner area each way.
    frame.render_widget(
        Paragraph::new(format!(
            "├{}┤",
            "─".repeat(usize::from(area.width.saturating_sub(2)))
        )),
        Rect {
            x: area.x,
            width: area.width,
            ..rule
        },
    );

    // An empty history draws neither a header nor columns: there is nothing
    // under them, and one full-width line says so where a placeholder squeezed
    // into a ten-wide `Date` column would be cut to `no allocat`.
    let empty = history.rows().is_empty();
    let viewport = match empty {
        true => render_table(
            frame,
            rows_area,
            history,
            Chrome::bare(),
            // `a` is named because it is the key that fills this list, and it
            // is deliberately not bound here.
            &[Constraint::Min(20)],
            vec![Row::new(vec![Cell::from(
                "  no allocations yet · a on Savings adds one",
            )])],
            // Not a row the cursor may travel over, the way the Accounts
            // screen's placeholder is not.
            0,
        ),
        false => {
            let rows: Vec<Row> = history
                .rows()
                .iter()
                .map(|row| {
                    Row::new(vec![
                        Cell::from(row.date.to_string()),
                        // The same rule the ledger's Description column reads
                        // by, rather than a second one invented here: `—` for
                        // an absent note, and the text through the demo mask.
                        Cell::from(
                            crate::description::render(row.note.as_deref().unwrap_or_default())
                                .into_owned(),
                        ),
                        amount(row.cents),
                    ])
                })
                .collect();
            let header = Row::new(vec![
                Cell::from("Date"),
                Cell::from("Note"),
                right_header("Amount"),
            ])
            .style(Style::default().add_modifier(Modifier::BOLD));
            // The ledger's, minus the column this list does not have: `Note`
            // takes the single `Constraint::Min`, as `Description` does there.
            let widths = [
                Constraint::Length(10),
                Constraint::Min(20),
                Constraint::Length(14),
            ];
            render_table(
                frame,
                rows_area,
                history,
                Chrome::bare()
                    .header(header)
                    .resting(history.half == Half::Goal),
                &widths,
                rows,
                history.rows().len(),
            )
        }
    };

    frame.render_widget(
        Paragraph::new(TextLine::from(format!("  {}", history.progress()))),
        footer_area,
    );

    viewport
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::account_label::Account;
    use crate::db::AllocationId;
    use crate::rate::Percent;
    use crate::test_support::{cash, day};
    use crate::tui::MIN_WIDTH;
    use crate::tui::cursor::Scroll;
    use chrono::NaiveDate;

    fn row(id: i64, date: NaiveDate, cents: i64, note: Option<&str>) -> Allocation {
        Allocation {
            id: AllocationId(id),
            goal_id: GoalId(1),
            date,
            cents: Cents(cents),
            note: note.map(str::to_string),
        }
    }

    fn goal(name: &str, note: Option<&str>) -> Goal {
        Goal {
            goal_id: GoalId(1),
            container: Account::named(&[cash(2, "SAV")], AccountId(2)),
            name: name.to_string(),
            current: Cents(55_000),
            goal: Cents(200_000),
            base: Cents(200_000),
            taxed: false,
            floating: false,
            percent: Some(Percent(28)),
            goal_date: Some(day(2027, 6, 1)),
            expired: false,
            per_paycheck: Some(Cents(7_000)),
            interest_eligible: true,
            favorite: false,
            note: note.map(str::to_string),
        }
    }

    fn panel(goal: Goal, rows: Vec<Allocation>) -> History {
        History::new(
            goal,
            "Rainy Day",
            Some(BasisPoints(625)),
            day(2026, 5, 15),
            rows,
        )
    }

    fn history() -> History {
        panel(
            goal("Vacation 2027", None),
            vec![
                row(1, day(2026, 1, 15), 25_000, Some("opening")),
                row(2, day(2026, 3, 4), 40_000, None),
                row(3, day(2026, 5, 1), -10_000, Some("deposit refunded")),
            ],
        )
    }

    /// Every rendered line of the fixture, at the width the screens are laid
    /// out for.
    fn drawn(history: &mut History) -> Vec<String> {
        use jluszcz_finance_utils::tui::testing::draw_buffer;

        let buffer = draw_buffer(MIN_WIDTH, 20, |frame| {
            render(frame, history);
        });
        (0..20)
            .map(|y| (0..MIN_WIDTH).map(|x| buffer[(x, y)].symbol()).collect())
            .collect()
    }

    /// A correction is nearly always to a recent allocation, and a history
    /// long enough to scroll is one whose oldest row is the least likely
    /// thing being looked for.
    #[test]
    fn the_cursor_opens_on_the_most_recent_row() {
        assert_eq!(
            history().selected().map(|row| row.id),
            Some(AllocationId(3))
        );
    }

    #[test]
    fn a_history_with_no_rows_selects_nothing() {
        let empty = panel(goal("Couch", None), Vec::new());
        assert_eq!(empty.selected(), None);
    }

    /// The total *is* the goal's balance -- `goal::balance` is `SUM(cents)`
    /// over exactly these rows -- so an audit visibly adds up to the figure
    /// the Savings screen shows.
    #[test]
    fn the_total_is_the_sum_of_every_row_signs_included() {
        assert_eq!(history().total(), Cents(55_000));
    }

    /// A delete takes the last row out from under the cursor, so the rows
    /// arriving again have to bring it back inside the list.
    #[test]
    fn reloading_shorter_rows_clamps_the_cursor_onto_them() {
        let mut history = history();
        assert_eq!(history.selected_index(), 2);
        history.set_rows(vec![row(1, day(2026, 1, 15), 25_000, Some("opening"))]);
        assert_eq!(history.selected_index(), 0);
        assert_eq!(history.total(), Cents(25_000));
    }

    /// The widest plausible row at `MIN_WIDTH`: both fixed columns are whole,
    /// and the negative amount keeps its sign -- a right-aligned cell loses
    /// its *leading* characters when it is one column short, which for a
    /// figure is a wrong number rather than a visible ellipsis.
    #[test]
    fn the_fixed_columns_are_whole_at_the_minimum_width() {
        let mut widest = panel(
            goal("Vacation 2027", None),
            vec![row(1, day(2026, 12, 31), -123_456_789, Some("a note"))],
        );
        let text = drawn(&mut widest).join("\n");
        assert!(text.contains("2026-12-31"), "{text}");
        assert!(text.contains("-1,234,567.89"), "{text}");
        assert!(text.contains("a note"), "{text}");
    }

    /// A note is `Option<String>` and draws through `description::render`,
    /// the same rule the ledger's Description column reads by.
    #[test]
    fn a_row_with_no_note_draws_an_em_dash() {
        let text = drawn(&mut history()).join("\n");
        assert!(text.contains("—"), "{text}");
        assert!(text.contains("opening"), "{text}");
    }

    /// The same fixture with something said about the goal itself.
    fn annotated() -> History {
        panel(
            goal("Vacation 2027", Some("book flights by March")),
            vec![row(1, day(2026, 1, 15), 25_000, Some("opening"))],
        )
    }

    #[test]
    fn a_goals_note_is_drawn_above_the_rows() {
        let lines = drawn(&mut annotated());
        let note = lines
            .iter()
            .position(|l| l.contains("book flights by March"))
            .unwrap_or_else(|| panic!("the note is not drawn: {lines:#?}"));
        let header = lines
            .iter()
            .position(|l| l.contains("Amount"))
            .unwrap_or_else(|| panic!("the table header is not drawn: {lines:#?}"));
        assert!(note < header, "the note is below the rows: {lines:#?}");
    }

    /// The second reader of [`crate::goal::NOTE_LIMIT`]: the line is drawn
    /// without wrapping, so a note the limit allows has to fit it whole.
    #[test]
    fn a_note_at_the_limit_is_drawn_whole_above_the_rows() {
        let long = "x".repeat(crate::goal::NOTE_LIMIT);
        let mut history = panel(
            goal("Vacation 2027", Some(&long)),
            vec![row(1, day(2026, 1, 15), 25_000, None)],
        );

        let text = drawn(&mut history).join("\n");
        assert!(text.contains(&long), "the note is cut short: {text}");
    }

    #[test]
    fn the_panel_foots_with_the_total_against_the_target() {
        let text = drawn(&mut history()).join("\n");
        assert!(
            text.contains("550.00 of 2,000 · 28% · 70 a paycheck"),
            "{text}"
        );
    }

    /// What the Savings row draws an em dash for, the sentence leaves out.
    #[test]
    fn progress_leaves_out_what_the_goal_has_none_of() {
        let history = panel(
            Goal {
                percent: None,
                per_paycheck: None,
                ..goal("Couch", None)
            },
            Vec::new(),
        );
        assert_eq!(history.progress(), "0.00 of 2,000");
    }

    /// A goal with no allocations says so rather than drawing an empty box --
    /// and names the key that fills the list, which is deliberately not one
    /// of this modal's own.
    #[test]
    fn a_goal_with_no_allocations_says_so() {
        let text = drawn(&mut panel(goal("Couch", None), Vec::new())).join("\n");
        assert!(text.contains("no allocations yet"), "{text}");
    }

    /// Opening the editor moves nothing: the fields are typed into where they
    /// were read, and the allocations stay under them.
    #[test]
    fn editing_the_goal_moves_nothing_below_the_border() {
        let mut history = annotated();
        history.focus(Half::Goal);
        let read = drawn(&mut history);
        history.edit_goal(Origin::Panel);
        let edited = drawn(&mut history);

        let border = read.iter().position(|l| l.contains("┌")).unwrap();
        for (read, edited) in read.iter().zip(&edited).skip(border + 1) {
            assert_eq!(read.replace("│>", "│ "), *edited);
        }
    }

    /// A floating goal has no target and nothing to tax, and each leaves its
    /// place empty rather than pulling the fields below it up.
    #[test]
    fn a_floating_goal_leaves_its_target_and_tax_blank_in_place() {
        let fixed = drawn(&mut history());
        let floating = drawn(&mut panel(
            Goal {
                floating: true,
                ..goal("Vacation 2027", None)
            },
            Vec::new(),
        ));
        let line = |lines: &[String], label: &str| lines.iter().position(|l| l.contains(label));

        assert!(line(&fixed, "Target").is_some() && line(&fixed, "Taxed").is_some());
        assert_eq!(line(&floating, "Target"), None);
        assert_eq!(line(&floating, "Taxed"), None);
        for label in ["Goal Date", "Interest"] {
            assert_eq!(line(&fixed, label), line(&floating, label), "{label}");
        }
    }

    /// The two columns share a line, so the widest figures the left one holds
    /// have to stop short of the right one.
    #[test]
    fn the_widest_target_and_its_tax_note_clear_the_flags() {
        let text = drawn(&mut panel(
            Goal {
                base: Cents(123_456_700),
                taxed: true,
                ..goal("Vacation 2027", None)
            },
            Vec::new(),
        ))
        .join("\n");
        assert!(text.contains("1,234,567.00"), "{text}");
        assert!(text.contains("w/ tax)"), "{text}");
        assert!(text.contains("Taxed  yes"), "{text}");
    }

    /// A terminal too short for the panel cuts it rather than panicking on a
    /// rectangle that runs off the buffer.
    #[test]
    fn a_terminal_too_short_for_the_panel_still_draws() {
        use jluszcz_finance_utils::tui::testing::draw_buffer;

        for height in 1..14 {
            for half in [Half::Goal, Half::Allocations] {
                let mut history = history();
                history.focus(half);
                draw_buffer(MIN_WIDTH, height, |frame| {
                    render(frame, &mut history);
                });
            }
        }
    }

    /// Exactly one half is marked, and it is the one `e` acts on.
    #[test]
    fn the_marker_is_on_the_highlighted_half_alone() {
        let mut history = history();
        for (half, marked) in [(Half::Allocations, "2026-05-01"), (Half::Goal, "Name")] {
            history.focus(half);
            let lines = drawn(&mut history);
            let markers: Vec<&String> = lines.iter().filter(|l| l.contains("│>")).collect();
            assert_eq!(markers.len(), 1, "{lines:#?}");
            assert!(markers[0].contains(marked), "{lines:#?}");
        }
    }

    /// The border is the one thing on screen naming the goal these rows
    /// belong to.
    #[test]
    fn the_border_names_the_goal_and_the_keys_that_act_on_a_row() {
        let text = drawn(&mut history()).join("\n");
        assert!(text.contains("Vacation 2027"), "{text}");
        assert!(text.contains("e edit"), "{text}");
        assert!(text.contains("d delete"), "{text}");
    }

    /// The goal name is the owner's own word for it, and this border is the
    /// one place a goal's history names it.
    #[cfg(feature = "demo")]
    #[test]
    fn a_demo_scrambles_the_goal_name_and_every_figure() {
        crate::demo::install_with_salt(7);
        let text = drawn(&mut history()).join("\n");

        assert!(
            !text.contains("Vacation 2027"),
            "the goal name survived: {text}"
        );
        assert!(
            text.contains(&crate::demo::text("Vacation 2027").to_string()),
            "no scrambled goal name found: {text}"
        );
        assert!(!text.contains("250.00"), "an amount survived: {text}");
        assert!(!text.contains("opening"), "a note survived: {text}");
        // An absence is not something to hide, and the dates are not figures.
        assert!(text.contains("—"), "{text}");
        assert!(text.contains("2026-01-15"), "{text}");
    }

    /// The goal's note is the owner's own prose, the way its name is.
    #[cfg(feature = "demo")]
    #[test]
    fn a_demo_scrambles_the_goals_own_note() {
        crate::demo::install_with_salt(7);
        let text = drawn(&mut annotated()).join("\n");

        assert!(
            !text.contains("book flights by March"),
            "the note survived: {text}"
        );
        assert!(
            text.contains(&crate::demo::text("book flights by March").to_string()),
            "no scrambled note found: {text}"
        );
    }
}
