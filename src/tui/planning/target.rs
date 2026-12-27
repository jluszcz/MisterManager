//! The edit side of the Planning constants: what a typed value must be
//! before it may become one, and where each one lands.
//!
//! [`Target`] is the constant a row *is* -- `plan_rows` owns it, since the
//! report reads the same list -- and its `write` is this screen's alone: the
//! page has no editor to reach it from.

use crate::db::setting::{self, key};
use crate::db::{Db, split_profile};
use crate::money::Cents;
use crate::tui::form::{parse_amount, parse_percent, parse_whole_amount};
use anyhow::{Context, Result, bail, ensure};
use chrono::NaiveDate;

pub use crate::plan_rows::Target;

/// The figure the whole waterfall then runs off.
///
/// Whole dollars, because `excess_used` is a whole-dollar figure however it is
/// arrived at -- `p` floors the live actual, and `compute` floors it again when
/// nothing is pinned. The drift line under the plan reads the cents that floor
/// drops, so a pin carrying cents of its own would have it quoting a difference
/// that is not one.
///
/// Refused below zero: `excess_actual` is clamped there and `p` can only ever
/// pin its floor, so no other path produces a negative pin -- and one typed
/// here would drive every line below it off a figure that means nothing. Zero
/// itself is an ordinary payday, and holding the waterfall at it is exactly
/// what a pin is for.
///
/// Text, because that is the shape this writer takes.
/// [`crate::plan::check_pinned_excess`] holds the same two bounds on the
/// stored figure, which is the shape an import writes.
fn parse_pinned_excess(raw: &str) -> Result<Cents> {
    let cents = parse_whole_amount(raw)?;
    ensure!(
        cents >= Cents::ZERO,
        "excess cannot be negative: {}",
        crate::demo::typed(raw.trim())
    );
    Ok(cents)
}

/// A count of pay periods.
///
/// Refused at zero or below, with the text in the message. The `.max(1)`
/// clamps in `calc` stay as the backstop for a database that already holds a
/// nonsense value; this is the half that tells the user.
fn parse_periods(raw: &str) -> Result<i64> {
    let text = raw.trim();
    let value: i64 = text
        .parse()
        .with_context(|| format!("not a whole number of pay periods: {text:?}"))?;
    crate::plan::check_periods_per_year(value)?;
    Ok(value)
}

/// One of the waterfall's amounts, refused below zero under the name `what`.
fn parse_claim(what: &str, raw: &str) -> Result<Cents> {
    let cents = parse_amount(raw)?;
    crate::plan::check_amount(what, cents)?;
    Ok(cents)
}

/// What Goals gets over its asks. A blank is a profile that puts the splits
/// first, which zero is not.
fn parse_overhead(raw: &str) -> Result<Option<Cents>> {
    if raw.trim().is_empty() {
        return Ok(None);
    }
    let cents = parse_whole_amount(raw)?;
    crate::plan::check_amount("the overhead", cents)?;
    Ok(Some(cents))
}

impl Target {
    /// Parse `raw` as this constant expects it and store it.
    ///
    /// The only place a Planning constant is written.
    ///
    /// `today` is the date a pin is stamped with, and the one an overhead's
    /// goals are priced on before it is taken: dating the figure belongs beside
    /// writing it rather than at the call site. Every other arm ignores it.
    pub fn write(self, db: &Db, today: NaiveDate, raw: &str) -> Result<()> {
        match self {
            Target::Target => {
                setting::set(db, key::PLANNING_TARGET, parse_claim("the target", raw)?)
            }
            Target::Buffer => {
                setting::set(db, key::PLANNING_BUFFER, parse_claim("the buffer", raw)?)
            }
            Target::PeriodsPerYear => {
                setting::set(db, key::PAY_PERIODS_PER_YEAR, parse_periods(raw)?)
            }
            Target::BillPaymentCap => setting::set(
                db,
                key::BILL_PAYMENT_CAP,
                parse_claim("the bill payment cap", raw)?,
            ),
            Target::BillPaymentPct => setting::set(db, key::BILL_PAYMENT_PCT, parse_percent(raw)?),
            Target::MomAndDadAnnual => setting::set(
                db,
                key::MOM_AND_DAD_ANNUAL,
                parse_claim("the annual commitment", raw)?,
            ),
            Target::GoalsFloor => {
                setting::set(db, key::GOALS_FLOOR, parse_claim("the goals floor", raw)?)
            }
            Target::PinnedExcess => crate::plan::pin(db, parse_pinned_excess(raw)?, today),
            // `e` on a bill opens the bill's own form, which writes the whole
            // row through `bill::update`; no one-field editor reaches here.
            Target::Bill(_) => bail!("a bill is edited through its form"),
            Target::Split(_) => bail!("a split is edited through its form"),
            Target::GoalsSplit => bail!("the Goals share is computed, not stored"),
            Target::GoalsOverhead => {
                let overhead = parse_overhead(raw)?;
                crate::plan::ensure_plannable(db, overhead, today)?;
                split_profile::set_goals_overhead(db, split_profile::active(db)?.id, overhead)
            }
            // Its name: the goal it fills is chosen from a list, not typed.
            Target::Gate(gate) => crate::gate::rename(db, gate, raw),
            Target::SplitProfile => split_profile::rename(db, split_profile::active(db)?.id, raw),
        }
    }

    /// Whether this constant is an amount of money.
    ///
    /// The other half of [`Target::write`]'s match, and written out beside it
    /// for that reason: a target is money exactly when its `write` arm parses
    /// a [`Cents`]. What reads it is the edit modal, which has one
    /// field and no idea what is in it -- a percentage and a count of pay
    /// periods go through the same form, and a demo must scramble the target's
    /// digits without scrambling those.
    pub fn is_money(self) -> bool {
        match self {
            Target::Target
            | Target::Buffer
            | Target::BillPaymentCap
            | Target::MomAndDadAnnual
            | Target::GoalsFloor
            | Target::GoalsOverhead
            | Target::PinnedExcess
            | Target::Bill(_) => true,
            Target::PeriodsPerYear
            | Target::BillPaymentPct
            | Target::Split(_)
            | Target::GoalsSplit
            | Target::Gate(_)
            | Target::SplitProfile => false,
        }
    }

    /// Whether this row belongs to the Split block, where `←`/`→` switch
    /// profile and `a` and `d` act on the profile or on its splits.
    pub fn in_split_block(self) -> bool {
        matches!(
            self,
            Target::SplitProfile | Target::Split(_) | Target::GoalsSplit | Target::GoalsOverhead
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::db;
    use crate::db::BillId;
    use crate::db::bill::Category;
    use crate::db::setting::{self, key};
    use crate::money::Cents;

    use crate::rate::BasisPoints;
    use crate::test_support::day;

    use crate::db::{SplitId, split};
    use crate::test_support::split_named;
    use crate::tui::planning::test_support::*;
    use crate::tui::planning::{Editable, Planning};

    fn bill_payment_pct(db: &Db) -> Option<BasisPoints> {
        setting::get(db, key::BILL_PAYMENT_PCT).unwrap()
    }

    #[test]
    fn a_split_and_the_goals_share_are_not_written_as_a_value() {
        let db = db::open_in_memory().unwrap();
        let id = split_named(&db, "Retirement");
        for target in [Target::Split(id), Target::GoalsSplit] {
            assert!(target.write(&db, day(2026, 8, 14), "45").is_err());
        }
        let profile = split_profile::active(&db).unwrap().id;
        let held = split::shares(&db, profile).unwrap();
        assert_eq!(held[1].1, BasisPoints(2_000));
    }

    #[test]
    fn writing_the_profile_target_renames_the_active_profile() {
        let db = db::open_in_memory().unwrap();
        Target::SplitProfile
            .write(&db, day(2026, 8, 14), " Contributing ")
            .unwrap();
        assert_eq!(split_profile::active(&db).unwrap().name, "Contributing");
        assert!(!Target::SplitProfile.is_money());
    }

    #[test]
    fn an_overhead_is_typed_as_whole_dollars_and_cleared_by_a_blank() {
        let db = db::open_in_memory().unwrap();
        let today = day(2026, 8, 14);
        let held = || split_profile::active(&db).unwrap().goals_overhead;
        for (raw, stored) in [
            ("200", Some(Cents::from_dollars(200))),
            ("0", Some(Cents::ZERO)),
            ("  ", None),
        ] {
            Target::GoalsOverhead.write(&db, today, raw).unwrap();
            assert_eq!(held(), stored, "{raw:?}");
        }
        for raw in ["-5", "200.50", "lots"] {
            assert!(
                Target::GoalsOverhead.write(&db, today, raw).is_err(),
                "{raw:?}"
            );
            assert_eq!(held(), None, "{raw:?}");
        }
    }

    #[test]
    fn only_the_profile_the_splits_and_goals_are_in_the_split_block() {
        for t in [
            Target::SplitProfile,
            Target::Split(SplitId(1)),
            Target::GoalsSplit,
            Target::GoalsOverhead,
        ] {
            assert!(t.in_split_block(), "{t:?}");
        }
        for t in [
            Target::BillPaymentPct,
            Target::GoalsFloor,
            Target::Bill(BillId(1)),
        ] {
            assert!(!t.in_split_block(), "{t:?}");
        }
    }

    #[test]
    fn each_target_writes_its_own_setting() {
        let db = db::open_in_memory().unwrap();
        Target::Target
            .write(&db, day(2026, 8, 14), "1,000")
            .unwrap();
        Target::Buffer
            .write(&db, day(2026, 8, 14), "$2,000.50")
            .unwrap();
        Target::PeriodsPerYear
            .write(&db, day(2026, 8, 14), "24")
            .unwrap();
        Target::BillPaymentCap
            .write(&db, day(2026, 8, 14), "3000")
            .unwrap();
        Target::BillPaymentPct
            .write(&db, day(2026, 8, 14), "60")
            .unwrap();
        Target::MomAndDadAnnual
            .write(&db, day(2026, 8, 14), "4000")
            .unwrap();
        Target::GoalsFloor
            .write(&db, day(2026, 8, 14), "500")
            .unwrap();

        let cents = |k| setting::get(&db, k).unwrap().unwrap();
        let share = |k| setting::get(&db, k).unwrap().unwrap();
        assert_eq!(cents(key::PLANNING_TARGET), Cents::from_dollars(1_000));
        assert_eq!(cents(key::PLANNING_BUFFER), Cents(200_050));
        assert_eq!(
            setting::get(&db, key::PAY_PERIODS_PER_YEAR).unwrap(),
            Some(24)
        );
        assert_eq!(cents(key::BILL_PAYMENT_CAP), Cents::from_dollars(3_000));
        assert_eq!(share(key::BILL_PAYMENT_PCT), BasisPoints(6_000));
        assert_eq!(cents(key::MOM_AND_DAD_ANNUAL), Cents::from_dollars(4_000));
        assert_eq!(cents(key::GOALS_FLOOR), Cents::from_dollars(500));
    }

    #[test]
    fn a_bill_target_is_edited_through_its_form_rather_than_written_as_a_value() {
        let db = db::open_in_memory().unwrap();
        let id = crate::db::bill::insert(
            &db,
            &crate::db::bill::NewBill {
                label: "Mortgage".to_string(),
                cents: Cents::from_dollars(1_200),
                category: Category::Housing,
                sort: 0,
            },
        )
        .unwrap();

        let err = Target::Bill(id)
            .write(&db, day(2026, 8, 14), "3,100")
            .unwrap_err();

        assert!(err.to_string().contains("form"), "{err}");
        let found = crate::db::bill::get(&db, id).unwrap();
        assert_eq!(found.cents, Cents::from_dollars(1_200));
    }

    /// `Excess (Used)` runs off the pin when there is one, so the row opens
    /// on the pin rather than on the live excess behind it.
    #[test]
    fn the_excess_used_row_opens_on_the_pin() {
        let mut planning = Planning::new();
        planning
            .set_view(view(Some(Cents::from_dollars(12_000)), None))
            .unwrap();

        let r = row(&planning, "Excess (Used)");
        assert_eq!(r.editable, Some(Editable::Constant(Target::PinnedExcess)));
        assert_eq!(r.edit, "12,000.00");
    }

    /// Unpinned there is no pin to open on. Typing over the figure is what
    /// makes the first pin, so it starts from the one `p` would freeze: the
    /// live excess floored.
    #[test]
    fn an_unpinned_excess_used_row_opens_on_the_floored_actual() {
        let mut planning = Planning::new();
        planning.set_view(view(None, None)).unwrap();

        let r = row(&planning, "Excess (Used)");
        assert_eq!(r.editable, Some(Editable::Constant(Target::PinnedExcess)));
        assert_eq!(r.edit, "17,500.00");
    }

    /// The sheet's hand-typed `Excess (Fixed)` cell, back as a row. Both pin
    /// keys move together here for the reason they do under `p`: a date with
    /// no amount would render a line about a plan that is not pinned.
    #[test]
    fn a_typed_excess_pins_the_figure_and_dates_it() {
        let db = db::open_in_memory().unwrap();

        Target::PinnedExcess
            .write(&db, day(2026, 8, 14), "12,000")
            .unwrap();

        assert_eq!(
            setting::get(&db, key::PINNED_EXCESS).unwrap(),
            Some(Cents::from_dollars(12_000))
        );
        assert_eq!(
            setting::get(&db, key::PINNED_AT).unwrap(),
            Some(day(2026, 8, 14))
        );
    }

    /// `excess_used` is a whole-dollar figure however it is arrived at: `p`
    /// floors the actual, and `compute` floors it again when nothing is
    /// pinned. The drift line reads the cents that floor drops, so a pin
    /// carrying cents of its own would have it quoting a difference that is
    /// not one.
    #[test]
    fn a_typed_excess_must_land_on_a_whole_dollar() {
        let db = db::open_in_memory().unwrap();

        let err = Target::PinnedExcess
            .write(&db, day(2026, 8, 14), "12,000.50")
            .unwrap_err();

        assert!(err.to_string().contains("whole number of dollars"), "{err}");
        assert_eq!(setting::get(&db, key::PINNED_EXCESS).unwrap(), None);
        assert_eq!(setting::get(&db, key::PINNED_AT).unwrap(), None);
    }

    /// `excess_actual` is clamped at zero and `p` can only ever pin its
    /// floor, so no other path produces a negative pin -- and one typed here
    /// would drive every line below it off a figure that means nothing.
    #[test]
    fn a_negative_typed_excess_is_refused() {
        let db = db::open_in_memory().unwrap();

        let err = Target::PinnedExcess
            .write(&db, day(2026, 8, 14), "-500")
            .unwrap_err();

        assert!(err.to_string().contains("-500"), "{err}");
        assert_eq!(setting::get(&db, key::PINNED_EXCESS).unwrap(), None);
        assert_eq!(setting::get(&db, key::PINNED_AT).unwrap(), None);
    }

    /// A payday whose excess is nothing is an ordinary payday, and holding
    /// the waterfall at it is what the pin is for.
    #[test]
    fn a_typed_excess_of_zero_is_pinned_like_any_other() {
        let db = db::open_in_memory().unwrap();

        Target::PinnedExcess
            .write(&db, day(2026, 8, 14), "0")
            .unwrap();

        assert_eq!(
            setting::get(&db, key::PINNED_EXCESS).unwrap(),
            Some(Cents::ZERO)
        );
    }

    /// The constants typed as amounts, less the pin, whose own rule is
    /// tighter.
    const AMOUNTS: [(Target, setting::Key<Cents>); 5] = [
        (Target::Target, key::PLANNING_TARGET),
        (Target::Buffer, key::PLANNING_BUFFER),
        (Target::BillPaymentCap, key::BILL_PAYMENT_CAP),
        (Target::MomAndDadAnnual, key::MOM_AND_DAD_ANNUAL),
        (Target::GoalsFloor, key::GOALS_FLOOR),
    ];

    #[test]
    fn a_negative_typed_amount_is_refused_and_writes_nothing() {
        for (target, key) in AMOUNTS {
            let db = db::open_in_memory().unwrap();

            let Err(err) = target.write(&db, day(2026, 8, 14), "-1200") else {
                panic!("{target:?} took a negative amount");
            };

            let err = err.to_string();
            assert!(err.contains("cannot be negative"), "{err}");
            assert!(err.contains("-1,200.00"), "{err}");
            assert_eq!(setting::get(&db, key).unwrap(), None, "{target:?}");
        }
    }

    #[test]
    fn a_typed_amount_of_zero_is_written() {
        for (target, key) in AMOUNTS {
            let db = db::open_in_memory().unwrap();
            target.write(&db, day(2026, 8, 14), "0").unwrap();
            assert_eq!(
                setting::get(&db, key).unwrap(),
                Some(Cents::ZERO),
                "{target:?}"
            );
        }
    }

    #[test]
    fn a_percentage_takes_a_bare_number_or_a_trailing_sign_and_nothing_else() {
        let db = db::open_in_memory().unwrap();
        Target::BillPaymentPct
            .write(&db, day(2026, 8, 14), " 15% ")
            .unwrap();
        assert_eq!(bill_payment_pct(&db), Some(BasisPoints(1_500)));

        for junk in ["fifteen", "", "%", ".", "1.2.3", "1e2", "+5", "-"] {
            assert!(
                Target::BillPaymentPct
                    .write(&db, day(2026, 8, 14), junk)
                    .is_err(),
                "{junk:?} was accepted"
            );
        }
    }

    /// `5` after the point is fifty hundredths and `05` is five, and a point
    /// with nothing before it is a fraction of one percent -- typed as a
    /// percentage, so `0.35` is 0.35% and draws back as exactly that.
    #[test]
    fn a_fraction_is_read_to_the_hundredth_it_was_typed_at() {
        let db = db::open_in_memory().unwrap();
        for (raw, expected) in [
            ("12.5", 1_250),
            ("12.05", 1_205),
            ("12.", 1_200),
            (".5", 50),
            ("0.35", 35),
            ("100.00", 10_000),
        ] {
            Target::BillPaymentPct
                .write(&db, day(2026, 8, 14), raw)
                .unwrap();
            assert_eq!(
                setting::get(&db, key::BILL_PAYMENT_PCT).unwrap(),
                Some(BasisPoints(expected)),
                "{raw:?}"
            );
        }
    }

    /// A hundredth is the finest a share is stored at, and rounding a third
    /// decimal away would store a split nobody typed.
    #[test]
    fn a_third_decimal_is_refused_rather_than_rounded() {
        let db = db::open_in_memory().unwrap();
        let err = Target::BillPaymentPct
            .write(&db, day(2026, 8, 14), "10.125")
            .unwrap_err();
        assert!(err.to_string().contains("10.125"), "{err}");
        assert_eq!(bill_payment_pct(&db), None, "unchanged");
    }

    /// `BasisPoints::of` does not clamp, so a percentage outside `0..=100` would
    /// write a negative or over-100 allocation straight into the waterfall
    /// with no error at any layer downstream.
    #[test]
    fn a_percentage_outside_zero_to_one_hundred_is_refused() {
        let db = db::open_in_memory().unwrap();
        let err = Target::BillPaymentPct
            .write(&db, day(2026, 8, 14), "-15")
            .unwrap_err();
        assert!(err.to_string().contains("-15"), "{err}");
        assert!(
            Target::BillPaymentPct
                .write(&db, day(2026, 8, 14), "101")
                .is_err()
        );
        assert_eq!(bill_payment_pct(&db), None, "unchanged");
    }

    /// The `.max(1)` clamps downstream are the backstop; the form is where a
    /// nonsense count should be refused with a message that names it.
    #[test]
    fn a_non_positive_pay_period_count_is_refused() {
        let db = db::open_in_memory().unwrap();
        let err = Target::PeriodsPerYear
            .write(&db, day(2026, 8, 14), "0")
            .unwrap_err();
        assert!(err.to_string().contains('0'), "{err}");
        assert!(
            Target::PeriodsPerYear
                .write(&db, day(2026, 8, 14), "-4")
                .is_err()
        );
        assert!(
            Target::PeriodsPerYear
                .write(&db, day(2026, 8, 14), "26.5")
                .is_err()
        );
        assert_eq!(setting::get(&db, key::PAY_PERIODS_PER_YEAR).unwrap(), None);
    }

    /// A target is money exactly when its `write` arm parses an amount. The
    /// two matches are written out separately, so nothing but this holds them
    /// together -- and getting it wrong either publishes a figure in a demo
    /// or scrambles a percentage that was never private.
    #[test]
    fn a_money_target_is_the_one_whose_write_parses_an_amount() {
        for target in [
            Target::Target,
            Target::Buffer,
            Target::BillPaymentCap,
            Target::MomAndDadAnnual,
            Target::GoalsFloor,
            Target::GoalsOverhead,
            Target::PinnedExcess,
            Target::Bill(BillId(1)),
        ] {
            assert!(target.is_money(), "{target:?} writes an amount");
        }
        for target in [
            Target::PeriodsPerYear,
            Target::BillPaymentPct,
            Target::Split(SplitId(1)),
            Target::GoalsSplit,
        ] {
            assert!(!target.is_money(), "{target:?} writes no amount");
        }
    }
}
