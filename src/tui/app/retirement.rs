//! Screen 8: the spending plan, and the savings behind it. Nothing on it is
//! selectable, so it has no cursor and no scroll keys; what the keys move
//! is the view, the plan's target age and the charts' window.

use super::App;
use crate::db::retirement_plan;
use crate::db::setting::{self, key};
use crate::tui::modal::Modal;
use crate::tui::retirement::{RetirementForm, View, Window, WindowForm};
use anyhow::{Result, ensure};
use chrono::{Datelike, Local};
use ratatui::crossterm::event::{KeyCode, KeyEvent};

impl App {
    pub(super) fn retirement_key(&mut self, event: KeyEvent) -> Result<()> {
        let extent = crate::balance_history::extent(&self.history);
        let window = self.chart_window;
        if event.code == KeyCode::Char('v') {
            self.retirement_view = self.retirement_view.other();
            return Ok(());
        }
        // The window's keys move charts the plan does not draw, so each view
        // answers only its own.
        if self.retirement_view == View::Plan && event.code != KeyCode::Char('e') {
            match event.code {
                KeyCode::Left => self.step_target(-1),
                KeyCode::Right => self.step_target(1),
                KeyCode::Esc => self.retirement_target = None,
                _ => {}
            }
            return Ok(());
        }
        match (event.code, extent) {
            (KeyCode::Char('e'), _) => {
                self.modal = Some(Modal::Retirement(RetirementForm::new(
                    self.today,
                    setting::get(&self.db, key::BIRTH_DATE)?,
                    // Today's dollars, not the table's: a save stamps the
                    // amounts with today's year.
                    self.retirement.plan.as_ref(),
                )));
            }
            (KeyCode::Char('w'), _) => {
                let shown = extent.map(|extent| window.bounds(extent));
                self.modal = Some(Modal::ChartWindow(WindowForm::new(self.today, shown)));
            }
            (KeyCode::Char('['), Some(extent)) => self.chart_window = window.step_start(-1, extent),
            (KeyCode::Char(']'), Some(extent)) => self.chart_window = window.step_start(1, extent),
            (KeyCode::Char('{'), Some(extent)) => self.chart_window = window.step_end(-1, extent),
            (KeyCode::Char('}'), Some(extent)) => self.chart_window = window.step_end(1, extent),
            (KeyCode::Esc, _) => self.chart_window = Window::default(),
            _ => {}
        }
        Ok(())
    }

    fn step_target(&mut self, step: i64) {
        let (Some(projection), Some(plan)) = (self.retirement.projection(), &self.retirement.plan)
        else {
            return;
        };
        let from = projection.clamp(self.retirement_target.unwrap_or(plan.target_age));
        self.retirement_target = Some(projection.clamp(from + step));
    }

    /// With nothing recorded there is no history to hold the window inside,
    /// so it opens on the whole of it -- the only window there is.
    pub(super) fn commit_chart_window(&mut self) -> Result<()> {
        let Some(Modal::ChartWindow(form)) = &self.modal else {
            return Ok(());
        };
        let (start, end) = form.commit()?;
        self.chart_window = match crate::balance_history::extent(&self.history) {
            Some(extent) => Window::within(start, end, extent),
            None => Window::default(),
        };
        self.close_modal();
        Ok(())
    }

    /// The birth date and the plan in one transaction, so a refusal of the second cannot
    /// leave the first written.
    pub(super) fn commit_retirement_form(&mut self) -> Result<()> {
        let Some(Modal::Retirement(form)) = &self.modal else {
            return Ok(());
        };
        let (birth, plan) = form.commit()?;
        // Only `--today` gets here. The plan's year never moves back, so the
        // amounts would stay raised to this one until it arrived.
        ensure!(
            plan.is_none() || self.today.year() <= Local::now().year(),
            "a plan saved now would keep later prices: it is not yet {}",
            self.today.year()
        );
        let aim = |plan: &Option<retirement_plan::Plan>| plan.as_ref().map(|p| p.target_age);
        let retargeted = aim(&plan) != aim(&self.retirement.plan);
        self.db.transaction(|db| {
            match &plan {
                Some(plan) => retirement_plan::set(db, plan)?,
                None => retirement_plan::clear(db)?,
            }
            match birth {
                Some(b) => setting::set(db, key::BIRTH_DATE, b)?,
                None => setting::clear(db, key::BIRTH_DATE)?,
            }
            Ok(())
        })?;
        // An age just saved is the one to read the plan against, not one
        // stepped to before it.
        if retargeted {
            self.retirement_target = None;
        }
        self.status = "retirement saved".to_string();
        self.close_modal();
        // A full reload rather than this screen's: the birth date is also
        // what the Funds screen's target is set by.
        self.reload()
    }
}

#[cfg(test)]
mod tests {
    use crate::db::account::{self, Kind, TaxTreatment};
    use crate::db::holding;
    use crate::db::retirement_plan;
    use crate::db::setting::{self, key};
    use crate::money::Cents;
    use crate::rate::BasisPoints;
    use crate::spending_plan::Assumption;
    use crate::test_support::day;
    use crate::test_support::walk_until;
    use crate::tui::app::App;
    use crate::tui::app::test_support::*;
    use crate::tui::modal::Modal;
    use crate::tui::retirement::RetirementField;
    use chrono::Datelike;
    use ratatui::crossterm::event::KeyCode;

    /// Thirty-seven, $330,000 saved and none of it tax-free, with a plan.
    fn retirement_app() -> App {
        let mut app = app();
        let ret = account::insert(
            &app.db,
            "RET",
            "Long Haul",
            Kind::Investment,
            0,
            Some(TaxTreatment::TaxDeferred),
        )
        .unwrap();
        account::set_retirement(&app.db, ret, true).unwrap();
        holding::insert(&app.db, ret, "TDF45", Cents::from_dollars(330_000)).unwrap();
        let birth = today().with_year(today().year() - 37).unwrap();
        setting::set(&app.db, key::BIRTH_DATE, birth).unwrap();
        retirement_plan::set(&app.db, &crate::test_support::retirement_plan()).unwrap();
        app.reload().unwrap();
        app
    }

    /// The savings view, which is where the charts and their keys are.
    fn open_savings(app: &mut App) {
        press(app, KeyCode::Char('8'));
        press(app, KeyCode::Char('v'));
    }

    /// The boxes are the page's sections, by the page's names.
    #[test]
    fn eight_opens_on_the_plan_and_every_section_the_page_has() {
        let mut app = retirement_app();
        press(&mut app, KeyCode::Char('8'));
        let screen = drawn_at(&mut app, CHART_HEIGHT);
        let p = app.retirement.projection().unwrap();
        for words in [
            format!("Savings cover the plan: From age {}", p.earliest.unwrap()),
            "Retiring at a target age: ‹ 60 ›".into(),
            "Needed today to be on track".into(),
            "Spending behind the plan".into(),
            "By age".into(),
            "First-year withdrawal, with tax".into(),
            "Needed and projected by age".into(),
            "Returns are not guaranteed.".into(),
        ] {
            assert!(screen.contains(&words), "no {words}:\n{screen}");
        }
        let needed = crate::demo::whole_figure(crate::spending_plan::whole(p.needed_today(60)));
        assert!(screen.contains(&needed), "no {needed}:\n{screen}");
    }

    #[test]
    fn a_plan_savings_never_cover_says_so_in_the_pages_words() {
        let mut app = retirement_app();
        let plan = retirement_plan::Plan {
            everyday: Cents::from_dollars(9_000_000),
            ..crate::test_support::retirement_plan()
        };
        retirement_plan::set(&app.db, &plan).unwrap();
        app.reload().unwrap();
        press(&mut app, KeyCode::Char('8'));
        let screen = drawn(&mut app);
        assert!(screen.contains("Not reached"), "{screen}");
        assert!(screen.contains("Projected savings stay"), "{screen}");
    }

    /// Cut short, a right-aligned figure loses its leading digits and reads as
    /// a smaller one.
    #[test]
    fn the_plans_largest_figures_are_whole_at_the_minimum_width() {
        let mut app = retirement_app();
        let largest = Cents::from_dollars(crate::spending_plan::LARGEST);
        let plan = retirement_plan::Plan {
            everyday: largest,
            mortgage: largest,
            health_pre65: largest,
            health_65plus: largest,
            savings_outside: largest,
            return_working: BasisPoints::ONE,
            ..crate::test_support::retirement_plan()
        };
        retirement_plan::set(&app.db, &plan).unwrap();
        app.reload().unwrap();
        press(&mut app, KeyCode::Char('8'));
        // Today, when nothing saved since has closed the gap.
        for _ in 0..60 {
            press(&mut app, KeyCode::Left);
        }
        let screen = drawn_at(&mut app, CHART_HEIGHT);
        let figure = format!("${}", crate::demo::whole_figure(largest));
        let on = |label: &str| {
            let line = screen.lines().find(|l| l.contains(label));
            line.unwrap_or_else(|| panic!("no {label}:\n{screen}"))
                .matches(&figure)
                .count()
        };
        assert!(screen.contains(&format!("Short {figure}")), "{screen}");
        // One row across the covering box, the target's and the spending's.
        assert_eq!(on("Living costs"), 4, "{screen}");
        assert_eq!(on("│45 "), 5, "{screen}");
    }

    #[test]
    fn the_arrows_step_the_target_age_and_esc_brings_back_the_plans_own() {
        let mut app = retirement_app();
        press(&mut app, KeyCode::Char('8'));
        press(&mut app, KeyCode::Right);
        let screen = drawn(&mut app);
        assert!(screen.contains("‹ 61 ›"), "{screen}");
        assert!(screen.contains("Needed at 61"), "{screen}");
        press(&mut app, KeyCode::Esc);
        press(&mut app, KeyCode::Left);
        assert!(drawn(&mut app).contains("‹ 59 ›"));
        for _ in 0..60 {
            press(&mut app, KeyCode::Left);
        }
        assert!(drawn(&mut app).contains("‹ 37 ›"), "stepped past today");
        assert_eq!(
            retirement_plan::get(&app.db).unwrap(),
            Some(crate::test_support::retirement_plan())
        );
    }

    #[test]
    fn a_target_age_saved_in_the_form_replaces_the_one_stepped_to() {
        let mut app = retirement_app();
        press(&mut app, KeyCode::Char('8'));
        press(&mut app, KeyCode::Right);
        press(&mut app, KeyCode::Char('e'));
        press(&mut app, KeyCode::Enter);
        assert!(app.modal.is_none(), "the form stayed open: {}", app.status);
        let screen = drawn(&mut app);
        assert!(
            screen.contains("‹ 61 ›"),
            "an untouched age moved:\n{screen}"
        );

        press(&mut app, KeyCode::Char('e'));
        let target = RetirementField::Plan(Assumption::TargetAge);
        walk_until!(
            matches!(&app.modal, Some(Modal::Retirement(f)) if f.focus == target),
            press(&mut app, KeyCode::Tab)
        );
        ctrl_press(&mut app, 'u');
        type_str(&mut app, "55");
        press(&mut app, KeyCode::Enter);
        assert!(app.modal.is_none(), "the form stayed open: {}", app.status);
        let screen = drawn(&mut app);
        assert!(screen.contains("‹ 55 ›"), "{screen}");
    }

    #[test]
    fn v_shows_the_savings_behind_the_plan() {
        let mut app = retirement_app();
        open_savings(&mut app);
        let screen = drawn(&mut app);
        assert!(screen.contains("Age 37"), "{screen}");
        assert!(screen.contains("Accounts: $330,000"), "{screen}");
        assert!(screen.contains("Now (37)"), "{screen}");
        assert!(
            !screen.contains("By 35"),
            "a passed milestone is drawn:\n{screen}"
        );
        for title in [
            "Tax-free",
            "Tax-free by age",
            "Accounts",
            "Cash balances over time",
        ] {
            assert!(
                screen.lines().any(|l| l.contains('┌') && l.contains(title)),
                "no {title} box:\n{screen}"
            );
        }
    }

    /// The terminal height the charts are held to: the boxes above them take
    /// a fixed share and the charts get what is left, so at the 24 rows
    /// `drawn` uses there is none.
    const CHART_HEIGHT: u16 = 40;

    /// The fixture's ledger runs into last month, so the cash chart spans
    /// two months; the fund was recorded only today, so its chart spans one.
    #[test]
    fn the_charts_draw_cash_and_investment_history_and_leave_credit_out() {
        let mut app = retirement_app();
        crate::balance_history::take(&app.db, today()).unwrap();
        app.reload().unwrap();
        open_savings(&mut app);
        let screen = drawn_at(&mut app, CHART_HEIGHT);
        for title in ["Cash balances over time", "Investment balances over time"] {
            assert!(
                screen.lines().any(|l| l.contains('┌') && l.contains(title)),
                "no {title} chart:\n{screen}"
            );
        }
        for name in ["Everyday", "Rainy Day", "Long Haul", "Total"] {
            assert!(screen.contains(name), "{name} has no line:\n{screen}");
        }
        assert!(screen.contains("Aug 2026"), "{screen}");
        for card in ["Card One", "Card Two"] {
            assert!(!screen.contains(card), "{card} was charted:\n{screen}");
        }
    }

    /// The fixture's ledger plus Everyday rows in March and May, so the
    /// history runs March through August.
    fn charted_app() -> App {
        let mut app = retirement_app();
        let everyday = account::by_code(&app.db, "CHK", Kind::Cash)
            .unwrap()
            .unwrap()
            .id;
        write(&app.db, everyday, day(2026, 3, 10), 50_000, "Paycheck");
        write(&app.db, everyday, day(2026, 5, 10), 50_000, "Paycheck");
        crate::balance_history::take(&app.db, today()).unwrap();
        app.reload().unwrap();
        open_savings(&mut app);
        app
    }

    #[test]
    fn brackets_move_the_charts_start_and_esc_brings_back_the_whole_history() {
        let mut app = charted_app();
        let screen = drawn_at(&mut app, CHART_HEIGHT);
        assert!(screen.contains("Mar 2026"), "{screen}");
        assert!(!screen.contains("Charts"), "{screen}");
        press(&mut app, KeyCode::Char(']'));
        press(&mut app, KeyCode::Char(']'));
        let screen = drawn_at(&mut app, CHART_HEIGHT);
        assert!(screen.contains("Charts May 2026 – Aug 2026"), "{screen}");
        assert!(!screen.contains("Mar 2026"), "{screen}");
        press(&mut app, KeyCode::Esc);
        let screen = drawn_at(&mut app, CHART_HEIGHT);
        assert!(!screen.contains("Charts"), "{screen}");
        assert!(screen.contains("Mar 2026"), "{screen}");
    }

    /// Cash runs March through August and the fund was recorded only in
    /// August, yet both charts span March to August and top out at the
    /// fund's $330K.
    #[test]
    fn the_two_charts_share_their_months_and_their_dollars() {
        let mut app = charted_app();
        let screen = drawn_at(&mut app, CHART_HEIGHT);
        let lines: Vec<&str> = screen.lines().collect();
        let below = |title: &str| {
            let at = lines
                .iter()
                .position(|l| l.contains(title))
                .unwrap_or_else(|| panic!("no {title}:\n{screen}"));
            lines[at + 1]
        };
        let top = below("Cash balances over time");
        assert_eq!(top.matches("$330K").count(), 2, "{screen}");
        let x_labels = lines
            .iter()
            .find(|l| l.contains("Aug 2026"))
            .unwrap_or_else(|| panic!("no x axis:\n{screen}"));
        assert_eq!(x_labels.matches("Mar 2026").count(), 2, "{screen}");
    }

    #[test]
    fn braces_move_the_charts_end() {
        let mut app = charted_app();
        press(&mut app, KeyCode::Char('{'));
        let screen = drawn_at(&mut app, CHART_HEIGHT);
        assert!(screen.contains("Charts Mar 2026 – Jul 2026"), "{screen}");
        press(&mut app, KeyCode::Char('}'));
        let screen = drawn_at(&mut app, CHART_HEIGHT);
        assert!(!screen.contains("Charts"), "{screen}");
    }

    /// The investment fund was recorded only in August, so a window ending
    /// before it has history for that chart and none of it inside.
    #[test]
    fn a_chart_with_nothing_inside_the_window_says_so() {
        let mut app = charted_app();
        press(&mut app, KeyCode::Char('{'));
        let screen = drawn_at(&mut app, CHART_HEIGHT);
        assert!(
            screen.contains("Nothing recorded in this window"),
            "{screen}"
        );
    }

    #[test]
    fn w_types_the_charts_window() {
        let mut app = charted_app();
        press(&mut app, KeyCode::Char('w'));
        ctrl_press(&mut app, 'u');
        for c in "2026-04-15".chars() {
            press(&mut app, KeyCode::Char(c));
        }
        press(&mut app, KeyCode::Tab);
        ctrl_press(&mut app, 'u');
        for c in "2026-06-15".chars() {
            press(&mut app, KeyCode::Char(c));
        }
        press(&mut app, KeyCode::Enter);
        assert!(app.modal.is_none(), "the form stayed open");
        let screen = drawn_at(&mut app, CHART_HEIGHT);
        assert!(screen.contains("Charts Apr 2026 – Jun 2026"), "{screen}");
    }

    /// Saved untouched, the end is still open: it was prefilled with the
    /// month the history stops at, which is where an open edge is stored.
    #[test]
    fn w_opens_on_the_window_the_charts_are_drawing() {
        let mut app = charted_app();
        press(&mut app, KeyCode::Char(']'));
        press(&mut app, KeyCode::Char('w'));
        let screen = drawn_at(&mut app, CHART_HEIGHT);
        assert!(screen.contains("2026-04-01"), "{screen}");
        assert!(screen.contains("2026-08-31"), "{screen}");
        press(&mut app, KeyCode::Enter);
        assert!(app.modal.is_none(), "the form stayed open");
        assert_eq!(
            app.chart_window.start(),
            Some(crate::calc::Month::of(day(2026, 4, 1)))
        );
        assert_eq!(app.chart_window.end(), None);
    }

    #[test]
    fn an_end_before_the_start_is_refused_and_the_form_stays_open() {
        let mut app = charted_app();
        press(&mut app, KeyCode::Char('w'));
        ctrl_press(&mut app, 'u');
        for c in "2026-06-01".chars() {
            press(&mut app, KeyCode::Char(c));
        }
        press(&mut app, KeyCode::Tab);
        ctrl_press(&mut app, 'u');
        for c in "2026-04-01".chars() {
            press(&mut app, KeyCode::Char(c));
        }
        press(&mut app, KeyCode::Enter);
        assert!(app.modal.is_some(), "the form closed");
        assert!(
            app.status.contains("the end is before the start"),
            "{}",
            app.status
        );
    }

    #[test]
    fn with_no_history_a_chart_says_so() {
        let mut app = app();
        open_savings(&mut app);
        let screen = drawn_at(&mut app, CHART_HEIGHT);
        assert!(screen.contains("Nothing recorded yet"), "{screen}");
    }

    #[test]
    fn with_nothing_configured_the_screen_says_what_to_mark() {
        let mut app = app();
        press(&mut app, KeyCode::Char('8'));
        let screen = drawn(&mut app);
        assert!(
            screen.contains("Mark investment accounts as Retirement on the Accounts screen."),
            "{screen}"
        );
    }

    #[test]
    fn with_no_birth_date_the_screen_asks_for_one() {
        let mut app = retirement_app();
        setting::clear(&app.db, key::BIRTH_DATE).unwrap();
        app.reload().unwrap();
        press(&mut app, KeyCode::Char('8'));
        let screen = drawn(&mut app);
        assert!(
            screen.contains("Set a birth date on the Retirement screen."),
            "{screen}"
        );
        press(&mut app, KeyCode::Char('v'));
        let screen = drawn(&mut app);
        assert!(
            screen.contains("By 35"),
            "with no age every milestone is drawn:\n{screen}"
        );
    }

    #[test]
    fn with_no_plan_the_screen_asks_for_one() {
        let mut app = retirement_app();
        retirement_plan::clear(&app.db).unwrap();
        app.reload().unwrap();
        press(&mut app, KeyCode::Char('8'));
        let screen = drawn(&mut app);
        assert!(
            screen.contains("Enter a spending plan on the Retirement screen."),
            "{screen}"
        );
    }

    #[test]
    fn e_edits_the_plan_and_leaves_the_rest_of_it() {
        let mut app = retirement_app();
        press(&mut app, KeyCode::Char('8'));
        press(&mut app, KeyCode::Char('e'));
        press(&mut app, KeyCode::Tab);
        ctrl_press(&mut app, 'u');
        type_str(&mut app, "41000.29");
        press(&mut app, KeyCode::Enter);
        assert!(app.modal.is_none(), "the form stayed open: {}", app.status);
        assert_eq!(
            retirement_plan::get(&app.db).unwrap(),
            Some(retirement_plan::Plan {
                everyday: Cents(4_100_029),
                ..crate::test_support::retirement_plan()
            })
        );
    }

    #[test]
    fn a_save_in_a_later_year_keeps_the_adjustment_and_takes_it_once() {
        let mut app = retirement_app();
        let plan = retirement_plan::Plan {
            as_of_year: 2024,
            ..crate::test_support::retirement_plan()
        };
        retirement_plan::set(&app.db, &plan).unwrap();
        app.reload().unwrap();
        press(&mut app, KeyCode::Char('8'));
        press(&mut app, KeyCode::Char('e'));
        walk_until!(
            matches!(&app.modal, Some(Modal::Retirement(form))
                if form.focus == RetirementField::Plan(Assumption::TargetAge)),
            press(&mut app, KeyCode::Tab)
        );
        ctrl_press(&mut app, 'u');
        type_str(&mut app, "55");
        press(&mut app, KeyCode::Enter);
        assert!(app.modal.is_none(), "the form stayed open: {}", app.status);
        let stored = retirement_plan::get(&app.db).unwrap().unwrap();
        assert_eq!(stored.everyday, Cents::from_dollars(42_436));
        assert_eq!((stored.as_of_year, stored.target_age), (2026, 55));
        assert_eq!(app.retirement.plan, Some(stored));
    }

    /// The plan's year only moves forward, so a later one would leave the
    /// amounts too high until it arrived.
    #[test]
    fn a_plan_saved_on_a_day_in_a_later_year_than_the_real_one_is_refused() {
        let mut app = retirement_app();
        let next_year = chrono::Local::now().year() + 1;
        app.today = day(next_year, 1, 1);
        app.reload().unwrap();
        press(&mut app, KeyCode::Char('8'));
        press(&mut app, KeyCode::Char('e'));
        press(&mut app, KeyCode::Enter);
        assert!(app.modal.is_some(), "a later year's plan was accepted");
        assert!(
            app.status.contains(&format!("it is not yet {next_year}")),
            "{}",
            app.status
        );
        assert_eq!(
            retirement_plan::get(&app.db).unwrap(),
            Some(crate::test_support::retirement_plan())
        );
    }

    /// Only `--today` gets here. Stamped with the earlier year, the amounts
    /// would be raised again over years they already count.
    #[test]
    fn a_save_dated_before_the_plans_year_keeps_that_year() {
        let mut app = retirement_app();
        let plan = retirement_plan::Plan {
            as_of_year: 2030,
            ..crate::test_support::retirement_plan()
        };
        retirement_plan::set(&app.db, &plan).unwrap();
        app.reload().unwrap();
        press(&mut app, KeyCode::Char('8'));
        press(&mut app, KeyCode::Char('e'));
        press(&mut app, KeyCode::Enter);
        assert!(app.modal.is_none(), "the form stayed open: {}", app.status);
        assert_eq!(retirement_plan::get(&app.db).unwrap(), Some(plan));
    }

    /// The birth date beside it is valid, and is not written without it.
    #[test]
    fn a_plan_with_a_field_emptied_is_refused_and_the_form_stays_open() {
        let mut app = retirement_app();
        press(&mut app, KeyCode::Char('8'));
        press(&mut app, KeyCode::Char('e'));
        press(&mut app, KeyCode::Tab);
        ctrl_press(&mut app, 'u');
        press(&mut app, KeyCode::Enter);
        assert!(app.modal.is_some(), "half a plan was accepted");
        assert!(
            app.status.contains("Living costs is blank"),
            "{}",
            app.status
        );
        assert_eq!(
            retirement_plan::get(&app.db).unwrap(),
            Some(crate::test_support::retirement_plan())
        );
    }

    #[test]
    fn e_saves_a_birth_date_and_the_age_moves_with_it() {
        let mut app = retirement_app();
        press(&mut app, KeyCode::Char('8'));
        press(&mut app, KeyCode::Char('e'));
        ctrl_press(&mut app, 'u');
        let birth = today().with_year(today().year() - 41).unwrap();
        type_str(&mut app, &birth.format("%Y-%m-%d").to_string());
        press(&mut app, KeyCode::Enter);
        assert!(app.modal.is_none(), "the form stayed open: {}", app.status);
        assert_eq!(setting::get(&app.db, key::BIRTH_DATE).unwrap(), Some(birth));
        assert!(drawn(&mut app).contains("Age 41"));
    }

    /// 37 asks for 11% of the $330,000 held and none of it is tax-free, in
    /// the box and on the Now row alike; 45 asks for 15% of the same.
    #[test]
    fn a_short_tax_free_standing_is_measured_against_what_is_held() {
        let mut app = retirement_app();
        open_savings(&mut app);
        let screen = drawn(&mut app);
        assert!(screen.contains("Short $36,300"), "{screen}");
        assert!(screen.contains("0.0%"), "{screen}");
        for (age, band, short) in [
            ("Now (37)", "11.0 – 12.0%", "$36,300"),
            ("By 45", "15.0 – 20.0%", "$49,500"),
        ] {
            let row = screen.lines().find(|l| l.contains(age)).unwrap();
            assert!(row.contains(band) && row.contains(short), "{row}");
        }
    }
}
